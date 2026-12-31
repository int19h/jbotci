// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
//
// Each row holds worker replies by request id and releases them in the order
// the case describes. A wait for the word "ready" is not the check.
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { fileError, noPackValue, staleValue, statusValue } from "./embedding-replies.mjs";

const baseUrl = process.env.JBOTCI_TEST_URL;
const origin = baseUrl ? new URL(baseUrl).origin : "";
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const MODEL_330 = "f2llm-v2-330m-q4-896";
const MODEL_160 = "f2llm-v2-160m-q4-640";
const MODEL_80 = "f2llm-v2-80m-q4-320";
const OUTDATED = "Semantic search data is out of date. Open Settings and press Update.";
const UPDATE_ADVICE = "Semantic search data is out of date. Press Update.";
const DURING_SETUP = "This search started during setup. See Settings for progress. Search again when the data is ready.";
const WORKING = ".sr-only";
const basePath = baseUrl ? new URL(baseUrl).pathname.replace(/\/+$/, "") : "";
const DOWNLOAD_MESSAGE = "Download model and embeddings to use semantic search";
const DICTIONARY_READY = "Dictionary ready. The CLL pack for this version is not available.";
const CLL_READY = "The dictionary pack for this version is not available. CLL ready.";
const VLACKU_QUERY = "geologist";
const CUKTA_QUERY = "announce which dialect a text is written in";

const BLOCKED = "This browser cannot store model files. See Settings.";
const BLOCKED_DETAIL = "This browser cannot store model files. Allow site storage or use another browser for semantic search.";
const MISSING_DETAIL = "Model files are missing. Press Download.";
const REPLACE_DETAIL = "Model files need to be replaced. Press Update.";

// Run the worker's durable check in a separate realm with the browser's cache.
async function evictFixture(page) {
  const script = await readFile(new URL("../assets/embedding-worker.js", import.meta.url), "utf8");
  const probe = async () => {
    const base = new URL(self.location.href).origin + "/fixture";
    const spec = { modelKey: "fixture", dimensions: 2, maxSequenceLength: 512,
      customRuntime: { runtime: "gpu", version: "1", artifactBaseUrl: base } };
    const bytes = new TextEncoder().encode("abc");
    const digest = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)),
      b => b.toString(16).padStart(2, "0")).join("");
    const manifest = { schema_version: 1, runtime: "gpu", model_key: "fixture", artifact_version: "1",
      model: { hidden_size: 2 }, source_revision: "rev", max_sequence_length: 512, q4_onnx_sha256: digest,
      tokenizer: { url: "tokenizer", byte_length: 3, canonical_json_sha256: digest },
      tensors: { weight: { kind: "f32", data: { byte_length: 3, chunks: [
        { url: "chunk", byte_offset: 0, byte_length: 3, sha256: digest },
      ] } } } };
    self.fetch = async req => {
      if (req.url !== base + "/manifest.json") throw new Error("unexpected fetch " + req.url);
      return Response.json(manifest);
    };
    const cache = await caches.open("jbotci-f2llm-models-v1");
    for (const path of ["tokenizer", "chunk"]) await cache.put(base + "/" + path, new Response(bytes));
    const check = () => checkModelFiles(spec, { modelIdentity: { modelRevision: "rev", modelSha256: digest } }, null);
    const intact = await check();
    if (intact.state !== "ready") throw new Error(JSON.stringify(intact));
    await cache.delete(base + "/chunk");
    self.postMessage(await check());
  };
  // Give the module a normal same-origin URL so the worker has site storage.
  const url = origin + "/assets/embedding-storage-probe.js";
  await page.context().route(url, route => route.fulfill({
    contentType: "text/javascript",
    body: script + "\n(" + probe.toString() + ")().catch(e => self.postMessage(String(e)));",
  }));
  return page.evaluate(async url => {
    const worker = new Worker(url, { type: "module" });
    try {
      return await new Promise((resolve, reject) => {
        worker.onmessage = event => resolve(event.data);
        worker.onerror = event => reject(new Error(event.message || "Storage probe failed to start"));
      });
    } finally { worker.terminate(); }
  }, url);
}

function installEmbeddingHook(options) {
  const modelKey = options && typeof options === "object" ? options.modelKey : options;
  const webgpu = !(options && typeof options === "object" && options.webgpu === false);
  const holdAdapter = Boolean(options && typeof options === "object" && options.holdAdapter);
  let releaseAdapter = () => {};
  const adapterGate = new Promise((resolve) => {
    releaseAdapter = resolve;
  });
  const gpu = webgpu
    ? {
        requestAdapter() {
          if (!holdAdapter) {
            return Promise.resolve({
              features: { has: (name) => name === "shader-f16" },
            });
          }
          return adapterGate;
        },
      }
    : undefined;
  try {
    Object.defineProperty(navigator, "gpu", {
      configurable: true,
      get: () => gpu,
    });
  } catch (_) {
    // A locked navigator.gpu must not stop the page. The old build never reads it.
  }
  if (modelKey) {
    localStorage.setItem("jbotci.embedding-model.v1", modelKey);
  }
  window.__embReleaseAdapter = (adapter) => releaseAdapter(adapter);
  const post = Worker.prototype.postMessage;
  const state = { calls: [], held: [], released: [] };
  window.__emb = state;
  Worker.prototype.postMessage = function interceptEmbeddingWorker(msg, ...rest) {
    const type = msg && msg.type;
    const catalog = msg && msg.payload && msg.payload.modelCatalog;
    if (!catalog || !["setup", "status", "search", "remove"].includes(type)) {
      return post.call(this, msg, ...rest);
    }
    const payload = msg.payload;
    state.calls.push({
      id: msg.id,
      type,
      corpusId: payload.corpusId ?? null,
      query: payload.query ?? null,
      limit: payload.limit ?? null,
      kindFiltersJson: payload.kindFiltersJson ?? null,
      entryEligibilityJson: payload.entryEligibilityJson ?? null,
      setupActive: Object.prototype.hasOwnProperty.call(payload, "setupActive")
        ? payload.setupActive
        : null,
      modelKey: payload.modelKey ?? null,
    });
    state.held.push(this);
  };
}

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function openApp(browser, path, modelKey = null, options = {}) {
  const context = await browser.newContext({
    viewport: { width: 1400, height: 900 },
    serviceWorkers: "block",
  });
  await context.route("**/*", (route) => {
    if (route.request().url().startsWith(origin)) {
      return route.continue();
    }
    return route.abort();
  });
  await context.addInitScript(installEmbeddingHook, {
    modelKey,
    webgpu: options.webgpu !== false,
    holdAdapter: options.holdAdapter === true,
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.setDefaultTimeout(SHORT);
  await page.goto(new URL(basePath + path, origin).href, {
    waitUntil: "domcontentloaded",
    timeout: STARTUP_WAIT,
  });
  await page.locator(".app-topbar").waitFor({ timeout: STARTUP_WAIT });
  return { context, page, errors };
}

function hitsValue() {
  return { hits: [{ id: 0, score: 1 }], voteFilterProbe: null, message: null };
}

async function release(page, index, spec) {
  await page.evaluate(({ index, spec }) => {
    const call = window.__emb.calls[index];
    const worker = window.__emb.held[index];
    if (!call || !worker) {
      throw new Error(`missing held reply ${index}`);
    }
    if (window.__emb.released[index]) {
      throw new Error(`reply ${index} was already released`);
    }
    let data;
    if (spec.error) {
      data = { id: call.id, ok: false, retryWithWasm: false, error: spec.error };
      if (spec.modelFiles) data.modelFiles = spec.modelFiles;
      if (spec.fatal === true) {
        data.fatal = true;
      }
    } else {
      const value = {
        effectiveModelKey: call.modelKey,
      };
      for (const [key, item] of Object.entries(spec.value || {})) {
        if (item !== undefined) value[key] = item;
      }
      if (call.setupActive) value.modelFiles = null;
      value.selectedModelKey = call.modelKey;
      data = { id: call.id, ok: true, value: call.type === "search" ? spec.value : value };
    }
    window.__emb.released[index] = true;
    worker.dispatchEvent(new MessageEvent("message", { data }));
  }, { index, spec });
}

async function waitCall(page, {
  type, after = 0, modelKey, setupActive, timeout = after === 0 ? STARTUP_WAIT : SHORT,
}) {
  const filter = { type, after, modelKey, setupActive };
  const handle = await page.waitForFunction(({ type, after, modelKey, setupActive }) => {
    const index = window.__emb.calls.findIndex((call, index) =>
      index >= after && call.type === type
      && (modelKey === undefined || call.modelKey === modelKey)
      && (setupActive === undefined || call.setupActive === setupActive));
    return index < 0 ? null : { ...window.__emb.calls[index], index };
  }, filter, { timeout }).catch(async (error) => {
    const calls = await page.evaluate(() =>
      window.__emb.calls.map(({ id, type, modelKey, setupActive }) =>
        ({ id, type, modelKey, setupActive })));
    throw new Error(`No worker request for ${JSON.stringify(filter)}. Observed ${JSON.stringify(calls)}`, {
      cause: error,
    });
  });
  const match = await handle.jsonValue();
  await handle.dispose();
  return match;
}

async function counts(page) {
  return page.evaluate(() => {
    const calls = window.__emb.calls;
    const count = (type) => calls.filter((call) => call.type === type).length;
    return {
      setup: count("setup"),
      status: count("status"),
      search: count("search"),
      remove: count("remove"),
      total: calls.length,
    };
  });
}

async function readSettings(page) {
  await page.locator(".embeddings-settings").waitFor();
  return page.evaluate(() => {
    const root = document.querySelector(".embeddings-settings");
    const actions = root.querySelector(".settings-actions");
    const select = root.querySelector("select.settings-select");
    return {
      detail: root.querySelector("p.settings-help-text")?.textContent.trim() ?? "",
      status: root.querySelector(".settings-kv-value")?.textContent.trim() ?? "",
      progress: root.querySelector(".settings-progress-label")?.textContent.trim() ?? "",
      selectValue: select?.value ?? "",
      selectDisabled: Boolean(select?.disabled),
      buttons: [...actions.querySelectorAll("button")].map((button) => ({
        text: button.textContent.trim(),
        disabled: button.disabled,
      })),
      stored: localStorage.getItem("jbotci.embedding-model.v1"),
    };
  });
}

function assertControls(snapshot, enabled) {
  assert.deepEqual(snapshot.buttons.map((button) => button.text), ["Download", "Update", "Remove"]);
  for (const button of snapshot.buttons) {
    assert.equal(button.disabled, !enabled, button.text);
  }
  assert.equal(snapshot.selectDisabled, !enabled);
}

async function openSettings(browser, { modelKey = null, holdEntry = false } = {}) {
  const opened = await openApp(browser, "/settings", modelKey);
  const entry = await waitCall(opened.page, { type: "status", modelKey: modelKey ?? MODEL_330, setupActive: false });
  if (!holdEntry) {
    await release(opened.page, entry.index, {
      value: statusValue("not-installed", "absent", "absent", { webGpuAvailable: true }),
    });
    await opened.page.getByText(FRESH, { exact: true }).waitFor();
  }
  return { ...opened, entry };
}

async function renderTurn(page) {
  await page.evaluate(() => new Promise((resolve) =>
    requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

async function callCount(page) {
  return page.evaluate(() => window.__emb.calls.length);
}

async function callsSince(page, after) {
  return page.evaluate((after) => window.__emb.calls.slice(after).map((call) => call.type), after);
}

async function assertNotice(page, selector, text, label) {
  const notice = page.locator(selector).filter({ hasText: text });
  await notice.waitFor({ timeout: SHORT });
  assert.equal(await notice.innerText(), text);
  assert.equal(await notice.locator("a").count(), label ? 1 : 0);
  if (label) {
    const link = notice.getByRole("link", { name: label, exact: true });
    assert.equal(await link.getAttribute("href"), basePath + "/settings");
  }
  return notice;
}

async function working(page) {
  await page.locator(WORKING).filter({ hasText: /^Working$/ }).waitFor({ timeout: SHORT });
  // The page can already be busy while the search starts.
  await page.waitForTimeout(150);
}

async function leaveForSettings(page) {
  const mode = await page.evaluate(() => {
    const existing = document.querySelector("a.app-topbar-settings-all");
    if (existing) {
      existing.click();
      return "all";
    }
    const toggle = document.querySelector('button[aria-label="Settings"]');
    if (toggle) {
      toggle.click();
      return "toggle";
    }
    const link = document.querySelector('a[aria-label="Settings"]');
    if (link) {
      link.click();
      return "gear";
    }
    return "missing";
  });
  assert.notEqual(mode, "missing");
  if (mode === "toggle") {
    await page.locator("a.app-topbar-settings-all").evaluate((node) => node.click());
  }
  await page.locator(".embeddings-settings").waitFor();
}

const FRESH = "No browser embedding index is installed.";
const READY = "Using cached vector pack with local query embeddings.";
const REMOVED = "F2LLM v2 80M model files and vector index were removed.";
const REMOVED_LARGE = "F2LLM v2 330M model files and vector index were removed.";
const DICTIONARY_PATH = `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`;
const CLL_PATH = `/cukta/search?q=${encodeURIComponent(CUKTA_QUERY)}`;
const STARTUP_WAIT = 60000;
const SHORT = 12000;

function readyValue(dictionary, cll, extra = {}) {
  return statusValue("ready", dictionary, cll, {
    webGpuAvailable: true,
    ...extra,
  });
}

async function goBackToSearch(page, label) {
  await page.goBack({ waitUntil: "domcontentloaded" });
  await page.getByRole("searchbox", { name: label }).waitFor();
}

async function fireDisabled(page, selector) {
  await page.locator(selector).first().evaluate((node) => {
    node.disabled = false;
    node.click();
  });
}

test("Remove dialog keeps keyboard focus and returns it on close", { skip: !baseUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const { context, page, entry } = await openSettings(browser);
    try {
      const opener = page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true });
      const dialog = page.getByRole("dialog", { name: "Remove embedding model" });
      const cancel = dialog.getByRole("button", { name: "Cancel", exact: true });
      const remove = dialog.getByRole("button", { name: "Remove", exact: true });
      const focused = (locator) => locator.evaluate((element) => element === document.activeElement);
      await opener.focus();
      await page.evaluate(() => {
        window.__modalFocusEscapes = [];
        document.addEventListener("focusin", (event) => {
          if (!event.target.closest("dialog:modal")) window.__modalFocusEscapes.push(event.target.id || event.target.tagName);
        });
      });
      await page.keyboard.press("Enter");
      await page.keyboard.press("Shift+Tab");
      await dialog.waitFor();
      await page.waitForFunction(() => document.querySelector("dialog:modal"));
      assert.deepEqual(await page.evaluate(() => window.__modalFocusEscapes), []);
      await cancel.focus();
      await page.waitForFunction(() => document.activeElement?.textContent.trim() === "Cancel");
      assert.equal(await focused(cancel), true);
      assert.equal(await dialog.evaluate((element) => element.matches(":modal")), true);
      await dialog.locator("p").click();
      await page.keyboard.press("Shift+Tab");
      assert.equal(await dialog.evaluate((element) => document.activeElement === document.body || element.contains(document.activeElement)), true);
      for (const shortcut of ["Control+f", "Meta+f"]) {
        await page.keyboard.press(shortcut);
        assert.equal(await dialog.evaluate((element) => document.activeElement === document.body || element.contains(document.activeElement)), true);
      }
      await page.mouse.click(10, 10);
      assert.equal(await dialog.isVisible(), true);
      assert.equal(await dialog.evaluate((element) => document.activeElement === document.body || element.contains(document.activeElement)), true);
      await cancel.focus();
      await page.keyboard.press("Tab");
      await page.waitForFunction(() => document.activeElement?.id === "settings-remove-confirm");
      assert.equal(await focused(remove), true);
      await page.keyboard.press("Shift+Tab");
      await page.waitForFunction(() => document.activeElement?.id === "settings-remove-cancel");
      assert.equal(await focused(cancel), true);
      await page.keyboard.press("Shift+Tab");
      assert.equal(await dialog.evaluate((element) => document.activeElement === document.body || element.contains(document.activeElement)), true);
      await remove.focus();
      await page.keyboard.press("Tab");
      assert.equal(await dialog.evaluate((element) => document.activeElement === document.body || element.contains(document.activeElement)), true);
      await cancel.focus();
      await dialog.evaluate((element) => {
        window.__nativeCloseEvents = [];
        for (const name of ["cancel", "close"]) element.addEventListener(name, () => window.__nativeCloseEvents.push(name));
      });
      await page.keyboard.press("Escape");
      await dialog.waitFor({ state: "detached" });
      await page.waitForFunction(() => window.__nativeCloseEvents.includes("close"));
      assert.deepEqual(await page.evaluate(() => window.__nativeCloseEvents), ["cancel", "close"]);
      await page.waitForFunction(() => document.activeElement?.textContent.trim() === "Remove");
      assert.equal(await focused(opener), true);
      await page.keyboard.press("Enter");
      await dialog.waitFor();
      await page.waitForFunction(() => document.activeElement?.textContent.trim() === "Cancel");
      await page.keyboard.press("Enter");
      await dialog.waitFor({ state: "detached" });
      await page.waitForFunction(() => document.activeElement?.textContent.trim() === "Remove");
      assert.equal(await focused(opener), true);
      await page.keyboard.press("Enter");
      await dialog.waitFor();
      await page.waitForFunction(() => document.activeElement?.textContent.trim() === "Cancel");
      await page.keyboard.press("Tab");
      await page.waitForFunction(() => document.activeElement?.id === "settings-remove-confirm");
      await page.keyboard.press("Enter");
      const first = await waitCall(page, { type: "remove", after: entry.index + 1 });
      const status = page.getByRole("region", { name: /^Semantic search status:/ });
      await page.waitForFunction(() => document.activeElement?.id === "settings-embedding-status");
      assert.match(await status.getAttribute("aria-label"), /Semantic search status:/);
      assert.equal(await opener.isDisabled(), true);
      await release(page, first.index, { value: statusValue("not-installed", "absent", "absent", { removed: "F2LLM v2 330M", webGpuAvailable: true }) });
      await page.getByText(REMOVED_LARGE, { exact: true }).waitFor();
      assert.equal(await focused(status), true);
      await opener.focus();
      await page.keyboard.press("Enter");
      await dialog.waitFor();
      await page.waitForFunction(() => document.activeElement?.id === "settings-remove-cancel");
      await page.keyboard.press("Tab");
      await page.waitForFunction(() => document.activeElement?.id === "settings-remove-confirm");
      await page.keyboard.press("Enter");
      const second = await waitCall(page, { type: "remove", after: first.index + 1 });
      await page.waitForFunction(() => document.activeElement?.id === "settings-embedding-status");
      await release(page, second.index, { error: "Removal interrupted." });
      const follow = await waitCall(page, { type: "status", after: second.index + 1, setupActive: false });
      await release(page, follow.index, { value: readyValue("verified-current", "verified-current") });
      await page.getByText("Removal interrupted.", { exact: true }).waitFor();
      assert.equal(await focused(status), true);
    } finally { await context.close(); }
  });


test("a failed status refresh dismisses the removal question onto status", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, entry } = await openSettings(browser, { holdEntry: true });
  try {
    const opener = page.locator(".embeddings-settings .settings-actions").first()
      .getByRole("button", { name: "Remove", exact: true });
    await page.waitForFunction(() => {
      const button = document.querySelector("#settings-remove");
      return button && !button.disabled;
    });
    await opener.focus();
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Remove embedding model" });
    await dialog.waitFor();
    await page.waitForFunction(() => document.activeElement?.id === "settings-remove-cancel");
    await release(page, entry.index, { error: "Status refresh interrupted." });
    await dialog.waitFor({ state: "detached" });
    await page.waitForFunction(() => document.activeElement?.id === "settings-embedding-status");
    const status = page.getByRole("region", { name: /Status refresh interrupted/ });
    assert.equal(await status.count(), 1);
    assert.equal((await callsSince(page, entry.index + 1)).includes("remove"), false);
  } finally {
    await context.close();
  }
});

test("a model fallback dismisses the removal question onto status", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, entry } = await openSettings(browser, { modelKey: MODEL_330, holdEntry: true });
  try {
    const opener = page.locator("#settings-remove");
    await page.waitForFunction(() => document.querySelector("#settings-remove") && !document.querySelector("#settings-remove").disabled);
    await opener.focus();
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Remove embedding model" });
    await dialog.waitFor();
    await page.waitForFunction(() => document.activeElement?.id === "settings-remove-cancel");
    await release(page, entry.index, { value: statusValue("not-installed", "absent", "absent", { webGpuAvailable: false, effectiveModelKey: MODEL_80 }) });
    await dialog.waitFor({ state: "detached" });
    await page.waitForFunction(() => document.activeElement?.id === "settings-embedding-status");
    assert.equal(await page.locator("select.settings-select").inputValue(), MODEL_80);
    assert.equal((await callsSince(page, entry.index + 1)).includes("remove"), false);
  } finally {
    await context.close();
  }
});

test("embedding setup replies stay in order", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());


  await t.test("model files override partial success and clear on selection", async () => {
    const { context, page, entry } = await openSettings(browser, { modelKey: MODEL_330, holdEntry: true });
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.addStyleTag({ content: "html { font-size: 150% !important }" });
      const partial = readyValue("verified-current", "absent");
      await release(page, entry.index, { value: { ...partial, modelFiles: { state: "unavailable" } } });
      await page.getByText(BLOCKED_DETAIL, { exact: true }).waitFor({ timeout: SHORT });
      const snapshot = await readSettings(page);
      assert.deepEqual(snapshot.buttons.map(button => button.disabled), [true, true, false]);
      assert.equal(snapshot.selectDisabled, false);
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      const before = await callCount(page);
      for (const n of [1, 2]) await fireDisabled(page, `.embeddings-settings .settings-actions button:nth-child(${n})`);
      await page.locator("select.settings-select").selectOption(MODEL_160);
      const next = await waitCall(page, { type: "status", after: before, modelKey: MODEL_160 });
      assert.deepEqual(await callsSince(page, before), ["status"]);
      assert.equal(await page.getByText(BLOCKED_DETAIL).count(), 0);
      await release(page, next.index, { value: { ...partial, modelFiles: { state: "damaged" } } });
      await page.getByText(REPLACE_DETAIL, { exact: true }).waitFor({ timeout: SHORT });
      assertControls(await readSettings(page), true);
    } finally { await context.close(); }
  });

  await t.test("failed manual write keeps the denial through the final status and late poll", async () => {
    const { context, page } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true, after: setup.index });
      await release(page, setup.index, { error: "write denied", modelFiles: { state: "unavailable", cause: "write denied" } });
      const final = await waitCall(page, { type: "status", setupActive: false, after: setup.index });
      await release(page, final.index, { value: {
        ...readyValue("verified-current", "absent"),
        lastSetupFailure: "write denied", lastSetupModelFiles: { state: "unavailable" },
      } });
      await page.getByText(BLOCKED_DETAIL, { exact: true }).waitFor({ timeout: SHORT });
      await release(page, poll.index, { value: readyValue("verified-current", "verified-current") });
      await renderTurn(page);
      assert.equal((await readSettings(page)).detail, BLOCKED_DETAIL);
      await page.getByText("The last download failed: write denied", { exact: true }).waitFor();
      assert.equal(await page.evaluate(() => window.__emb.calls.filter(c => c.type === "status" && !c.setupActive).length), 2);
    } finally { await context.close(); }
  });

  await t.test("a manifest error shows the cause without blocking retry", async () => {
    const { context, page, entry } = await openSettings(browser, { holdEntry: true });
    try {
      await release(page, entry.index, { value: {
        ...readyValue("verified-current", "verified-current"), modelFiles: { state: "check-error", cause: "offline" },
      } });
      await page.getByText("Could not check model files. offline", { exact: true }).waitFor({ timeout: SHORT });
      assertControls(await readSettings(page), true);
      await page.locator(`nav a[href^="${basePath}/vlacku"]`).first().click();
      const before = await callCount(page);
      await leaveForSettings(page);
      const refresh = await waitCall(page, { type: "status", after: before, setupActive: false });
      await release(page, refresh.index, { value: readyValue("verified-current", "verified-current") });
      await page.getByText(READY, { exact: true }).waitFor({ timeout: SHORT });
      assert.equal((await readSettings(page)).status, "ready");
      assert.equal(await page.getByText(/Could not check model files/).count(), 0);
    } finally { await context.close(); }
  });

  await t.test("a late poll does not revive Download or Update", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true });
      const pending = await readSettings(page);
      assert.equal(pending.progress, "Embedding setup");
      assertControls(pending, false);
      await release(page, setup.index, {
        value: statusValue("ready", "verified-current", "verified-current"),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      const finished = await readSettings(page);
      assert.equal(finished.status, "ready");
      assert.equal(finished.detail, READY);
      assertControls(finished, true);
      const before = await counts(page);
      await release(page, poll.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await renderTurn(page);
      const after = await readSettings(page);
      assert.equal(after.status, "ready");
      assert.equal(after.detail, READY);
      assert.equal(after.selectValue, finished.selectValue);
      assert.equal(after.stored, finished.stored);
      assertControls(after, true);
      const later = await counts(page);
      assert.equal(later.status, before.status);
      assert.equal(later.setup, before.setup);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a status error stays visible after a failed Update and its late poll", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true });
      await release(page, setup.index, { error: "offline" });
      const follow = await waitCall(page, { type: "status", after: poll.index + 1, setupActive: false });
      await release(page, follow.index, { error: "status failed" });
      await page.getByText("The last download failed: offline", { exact: true }).waitFor();
      const failed = await readSettings(page);
      assert.equal(failed.status, "unavailable");
      assert.equal(failed.detail, "status failed");
      assertControls(failed, true);
      const before = await counts(page);
      await release(page, poll.index, {
        value: statusValue("ready", "verified-current", "verified-current"),
      });
      await renderTurn(page);
      const after = await readSettings(page);
      assert.equal(after.status, "unavailable");
      assert.equal(after.detail, "status failed");
      assertControls(after, true);
      const later = await counts(page);
      assert.equal(later.status, before.status);
      assert.equal(later.setup, before.setup);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("Working clears after the last manual setup poll ends", async () => {
    const { context, page } = await openSettings(browser);
    try {
      const before = await callCount(page);
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", after: before, modelKey: MODEL_330 });
      const poll = await waitCall(page, { type: "status", after: setup.index + 1, modelKey: MODEL_330, setupActive: true });
      const activity = page.locator(WORKING).filter({ hasText: /^Working$/ });
      await activity.waitFor();
      const value = readyValue("verified-current", "verified-current");
      await release(page, setup.index, { value });
      await page.getByText(READY, { exact: true }).waitFor();
      assert.equal(await activity.isVisible(), true);
      await release(page, poll.index, { value });
      await activity.waitFor({ state: "hidden" });
      assert.deepEqual(await callsSince(page, before), ["setup", "status"]);
    } finally {
      await context.close();
    }
  });

  await t.test("a good status reply with no failure clears an earlier Download error", async () => {
    const { context, page } = await openSettings(browser);
    try {
      const before = await callCount(page);
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", after: before, modelKey: MODEL_330 });
      await release(page, setup.index, { error: "Could not read remote catalog: HTTP 503." });
      const follow = await waitCall(page, {
        type: "status",
        after: setup.index + 1,
        modelKey: MODEL_330,
        setupActive: false,
      });
      const detail = "Using cached vector pack with local query embeddings.";
      await release(page, follow.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          lastSetupFailure: null,
        }),
      });
      await page.getByText(detail, { exact: true }).waitFor();
      assert.equal((await readSettings(page)).status, "ready");
      assert.equal(await page.getByText(/^The last download failed:/).count(), 0);
    } finally {
      await context.close();
    }
  });

  for (const order of ["before", "after"]) {
    await t.test(`an old poll cannot change the model ${order} the next Update starts`, async () => {
      const { context, page, errors } = await openSettings(browser);
      try {
        await page.getByRole("button", { name: "Download", exact: true }).click();
        const first = await waitCall(page, { type: "setup" });
        const poll = await waitCall(page, { type: "status", setupActive: true });
        await release(page, first.index, {
          value: statusValue("ready", "verified-current", "verified-current", {
            webGpuAvailable: true,
          }),
        });
        await page.getByText(READY, { exact: true }).waitFor();
        const model = await readSettings(page);
        const latePoll = {
          value: statusValue("not-installed", "absent", "absent", {
            webGpuAvailable: false,
            effectiveModelKey: MODEL_80,
          }),
        };
        if (order === "before") {
          await release(page, poll.index, latePoll);
          await renderTurn(page);
        }
        const before = await callCount(page);
        await page.getByRole("button", { name: "Update", exact: true }).click();
        const second = await waitCall(page, { type: "setup", after: before, modelKey: MODEL_330 });
        if (order === "after") {
          await release(page, poll.index, latePoll);
          await renderTurn(page);
        }
        const during = await readSettings(page);
        assert.equal(during.selectValue, model.selectValue);
        assert.equal(during.stored, model.stored);
        assert.notEqual(during.selectValue, MODEL_80);
        assertControls(during, false);
        assert.equal((await counts(page)).setup, 2);
        await release(page, second.index, {
          value: statusValue("ready", "verified-current", "verified-current", {
            webGpuAvailable: true,
          }),
        });
        await page.getByText(READY, { exact: true }).waitFor();
        const done = await readSettings(page);
        assert.equal(done.detail, READY);
        assert.equal(done.selectValue, model.selectValue);
        assert.equal(done.stored, model.stored);
        assertControls(done, true);
        assert.deepEqual(errors, []);
      } finally {
        await context.close();
      }
    });
  }

  await t.test("failed Remove keeps its cause after a healthy status", async () => {
    const { context, page, entry } = await openSettings(browser, { holdEntry: true });
    try {
      const installed = readyValue("verified-current", "verified-current");
      await release(page, entry.index, { value: installed });
      await page.getByText(READY, { exact: true }).waitFor();
      await confirmRemove(page);
      const remove = await waitCall(page, { type: "remove", after: entry.index + 1 });
      await release(page, remove.index, { error: "Removal interrupted." });
      const check = await waitCall(page, { type: "status", after: remove.index + 1, setupActive: false });
      await release(page, check.index, { value: installed });
      await page.getByText("Removal interrupted.", { exact: true }).waitFor();
      const result = await readSettings(page);
      assert.equal(result.status, "error");
      assertControls(result, true);
      assert.equal(await page.getByText(BLOCKED_DETAIL).count(), 0);
      assert.deepEqual(await callsSince(page, remove.index), ["remove", "status"]);
    } finally { await context.close(); }
  });

  await t.test("an old poll cannot change the model during Remove", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true });
      await release(page, setup.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: true,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      const model = await readSettings(page);
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", after: poll.index + 1 });
      const between = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: poll.index + 1, end: remove.index });
      assert.deepEqual(between, []);
      const before = await counts(page);
      await release(page, poll.index, {
        value: statusValue("not-installed", "absent", "absent", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await renderTurn(page);
      const during = await readSettings(page);
      assert.equal(during.selectValue, model.selectValue);
      assert.equal(during.stored, model.stored);
      assertControls(during, false);
      const mid = await counts(page);
      assert.equal(mid.setup, before.setup);
      assert.equal(mid.remove, 1);
      await release(page, remove.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 330M",
          webGpuAvailable: true,
        }),
      });
      await page.getByText("not-installed", { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.status, "not-installed");
      assert.equal(done.detail, REMOVED_LARGE);
      assert.equal(done.selectValue, model.selectValue);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("Download stays busy when an old refresh is released", async () => {
    const { context, page, errors, entry } = await openSettings(browser, {
      modelKey: MODEL_330,
      holdEntry: true,
    });
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const busy = await readSettings(page);
      assert.equal(busy.detail, "Downloading model and preparing the embedding index.");
      assert.equal(busy.progress, "Embedding setup");
      assert.equal(busy.selectValue, MODEL_330);
      assertControls(busy, false);
      await release(page, entry.index, { error: "old refresh failed" });
      await renderTurn(page);
      const still = await readSettings(page);
      assert.equal(still.detail, "Downloading model and preparing the embedding index.");
      assert.equal(still.selectValue, MODEL_330);
      assert.equal(still.stored, MODEL_330);
      assertControls(still, false);
      await release(page, setup.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: true,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.detail, READY);
      assert.equal(done.selectValue, MODEL_330);
      assert.equal(done.stored, MODEL_330);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a browser without WebGPU searches with the small model", async () => {
    const { context, page, errors } = await openApp(
      browser, DICTIONARY_PATH, null, { webgpu: false },
    );
    try {
      const first = await waitCall(page, { type: "search", modelKey: MODEL_80 });
      await working(page);
      await release(page, first.index, { value: staleValue() });
      await assertNotice(page, ".dictionary-empty", OUTDATED, "Settings");
      assert.deepEqual(await callsSince(page, 0), ["search"]);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("manual Download and Update name the one ready pack", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      const cases = [
        ["Download", "verified-current", "absent", DICTIONARY_READY],
        ["Download", "verified-current", "stale", DICTIONARY_READY],
        ["Update", "absent", "verified-current", CLL_READY],
        ["Update", "stale", "verified-current", CLL_READY],
      ];
      let after = 0;
      for (const [button, dictionary, cll, sentence] of cases) {
        await page.getByRole("button", { name: button, exact: true }).click();
        const setup = await waitCall(page, { type: "setup", after });
        const busy = await readSettings(page);
        assert.equal(busy.progress, "Embedding setup");
        assertControls(busy, false);
        await release(page, setup.index, {
          value: statusValue("ready", dictionary, cll),
        });
        await page.getByText(sentence, { exact: true }).waitFor();
        const done = await readSettings(page);
        assert.equal(done.detail, sentence);
        assert.equal(done.detail.includes(READY), false);
        assertControls(done, true);
        after = setup.index + 1;
      }
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("settings stays busy until an away update finishes", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      const beforeEntry = await callCount(page);
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", after: beforeEntry, modelKey: MODEL_330, setupActive: false });
      await release(page, entry.index, {
        value: statusValue("not-installed", "absent", "absent", { webGpuAvailable: true }),
      });
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      await goBackToSearch(page, "Dictionary query");
      await leaveForSettings(page);
      const busy = await readSettings(page);
      assertControls(busy, false);
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      await page.waitForFunction(() => {
        const button = document.querySelector(".embeddings-settings .settings-actions button");
        return button && button.disabled === false;
      }, undefined, { timeout: SHORT });
      const done = await readSettings(page);
      assertControls(done, true);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a removal started in settings finishes after Back", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      const beforeEntry = await callCount(page);
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", after: beforeEntry, modelKey: MODEL_330, setupActive: false });
      await release(page, entry.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: true,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", timeout: SHORT });
      const beforeRemove = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: entry.index + 1, end: remove.index });
      assert.deepEqual(beforeRemove, []);
      await goBackToSearch(page, "Dictionary query");
      await release(page, remove.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 330M",
          webGpuAvailable: true,
        }),
      });
      await leaveForSettings(page);
      const again = await waitCall(page, { type: "status", after: remove.index + 1, modelKey: MODEL_330, setupActive: false });
      const shown = await readSettings(page);
      assertControls(shown, true);
      await release(page, again.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 330M",
          webGpuAvailable: true,
        }),
      });
      await page.getByText(REMOVED_LARGE, { exact: true }).waitFor();
      assert.equal((await counts(page)).remove, 1);
      assert.equal((await counts(page)).setup, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a model refresh started in settings finishes after Back", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      const beforeEntry = await callCount(page);
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", after: beforeEntry, modelKey: MODEL_330, setupActive: false });
      await release(page, entry.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: true,
        }),
      });
      await page.locator("select.settings-select").selectOption(MODEL_160);
      const refresh = await waitCall(page, { type: "status", after: entry.index + 1, modelKey: MODEL_160, setupActive: false });
      await goBackToSearch(page, "Dictionary query");
      await release(page, refresh.index, {
        value: statusValue("not-installed", "absent", "absent", {
          webGpuAvailable: true,
        }),
      });
      await leaveForSettings(page);
      const again = await waitCall(page, { type: "status", after: refresh.index + 1, modelKey: MODEL_160, setupActive: false });
      const shown = await readSettings(page);
      assertControls(shown, true);
      assert.equal(shown.selectValue, MODEL_160);
      await release(page, again.index, {
        value: statusValue("not-installed", "absent", "absent", {
          webGpuAvailable: true,
        }),
      });
      assert.equal((await counts(page)).setup, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("discovery blocks embedding actions until the adapter answers", async () => {
    const { context, page, errors } = await openApp(browser, "/settings", MODEL_330, { holdAdapter: true });
    try {
      await page.locator("select.settings-select").waitFor();
      assert.equal(await page.locator("select.settings-select").isDisabled(), true);
      assert.equal(await page.getByRole("button", { name: "Download", exact: true }).isDisabled(), true);
      assert.equal(await page.getByRole("button", { name: "Update", exact: true }).isDisabled(), true);
      assert.equal(await page.getByRole("button", { name: "Remove", exact: true }).isDisabled(), true);
      await page.locator("select.settings-select").evaluate((node, key) => {
        node.disabled = false;
        node.value = key;
        node.dispatchEvent(new Event("change", { bubbles: true }));
      }, MODEL_160);
      await fireDisabled(page, ".embeddings-settings .settings-actions button");
      await page.locator(".embeddings-settings .settings-actions button").nth(1).evaluate((node) => {
        node.disabled = false;
        node.click();
      });
      await page.locator(".embeddings-settings .settings-actions button").nth(2).evaluate((node) => {
        node.disabled = false;
        node.click();
      });
      await renderTurn(page);
      assert.equal(await page.getByRole("dialog").count(), 0);
      assert.equal((await counts(page)).total, 0);
      await page.evaluate(() => window.__embReleaseAdapter(null));
      const refresh = await waitCall(page, { type: "status", timeout: SHORT });
      assert.equal(refresh.modelKey, MODEL_80);
      await release(page, refresh.index, {
        value: statusValue("needs-update", "stale", "stale", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(UPDATE_ADVICE, { exact: true }).waitFor();
      assertControls(await readSettings(page), true);
      assert.deepEqual(await callsSince(page, 0), ["status"]);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a mismatched removal shows the active model status", async () => {
    const { context, page, errors, entry } = await openSettings(browser, { modelKey: MODEL_330 });
    try {
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("heading", { name: "Remove F2LLM v2 330M" }).waitFor();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", timeout: SHORT });
      assert.equal(remove.modelKey, MODEL_330);
      const beforeRemove = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: entry.index + 1, end: remove.index });
      assert.deepEqual(beforeRemove, []);
      await release(page, remove.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      assert.equal(await page.getByRole("dialog").count(), 0);
      const shown = await readSettings(page);
      assert.equal(shown.status, "ready");
      assert.equal(shown.detail, READY);
      assert.equal(shown.selectValue, MODEL_80);
      assert.equal(shown.stored, MODEL_80);
      assertControls(shown, true);
      const options = await page.locator("select.settings-select option").evaluateAll((nodes) => {
        return nodes.map((node) => ({ value: node.value, disabled: node.disabled }));
      });
      assert.equal(options.find((option) => option.value === MODEL_330).disabled, true);
      assert.equal(options.find((option) => option.value === MODEL_160).disabled, true);
      assert.equal(options.find((option) => option.value === MODEL_80).disabled, false);
      assert.equal((await counts(page)).status, 1);
      assert.equal((await counts(page)).remove, 1);
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("heading", { name: "Remove F2LLM v2 80M" }).waitFor();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const second = await waitCall(page, { type: "remove", after: remove.index + 1, timeout: SHORT });
      assert.equal(second.modelKey, MODEL_80);
      const between = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: remove.index + 1, end: second.index });
      assert.deepEqual(between, []);
      await release(page, second.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 80M",
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(REMOVED, { exact: true }).waitFor();
      const removed = await readSettings(page);
      assert.equal(removed.status, "not-installed");
      assert.equal(removed.detail, REMOVED);
      assert.equal(removed.selectValue, MODEL_80);
      assert.equal(removed.stored, MODEL_80);
      assert.equal(await page.getByRole("dialog").count(), 0);
      assert.equal((await counts(page)).status, 1);
      assert.equal((await counts(page)).remove, 2);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a status fallback sends the named 80M model", async () => {
    const { context, page, errors, entry } = await openSettings(browser, {
      modelKey: MODEL_330,
      holdEntry: true,
    });
    try {
      assert.equal(entry.modelKey, MODEL_330);
      await release(page, entry.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      const named = await readSettings(page);
      assert.equal(named.selectValue, MODEL_80);
      assert.equal(named.stored, MODEL_80);
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("heading", { name: "Remove F2LLM v2 80M" }).waitFor();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", after: entry.index + 1, timeout: SHORT });
      assert.equal(remove.modelKey, MODEL_80);
      const beforeRemove = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: entry.index + 1, end: remove.index });
      assert.deepEqual(beforeRemove, []);
      await release(page, remove.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 80M",
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(REMOVED, { exact: true }).waitFor();
      assert.equal((await counts(page)).status, 1);
      assert.equal((await counts(page)).remove, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a 160M status fallback sends the named 80M model", async () => {
    const { context, page, errors, entry } = await openSettings(browser, {
      modelKey: MODEL_160,
      holdEntry: true,
    });
    try {
      assert.equal(entry.modelKey, MODEL_160);
      await release(page, entry.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      const named = await readSettings(page);
      assert.equal(named.selectValue, MODEL_80);
      assert.equal(named.stored, MODEL_80);
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("heading", { name: "Remove F2LLM v2 80M" }).waitFor();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", after: entry.index + 1, timeout: SHORT });
      assert.equal(remove.modelKey, MODEL_80);
      const beforeRemove = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: entry.index + 1, end: remove.index });
      assert.deepEqual(beforeRemove, []);
      await release(page, remove.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 80M",
          webGpuAvailable: true,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(REMOVED, { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.selectValue, MODEL_80);
      assert.equal(done.stored, MODEL_80);
      assert.equal((await counts(page)).status, 1);
      assert.equal((await counts(page)).remove, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a setup fallback sends the named 80M model", async () => {
    const { context, page, errors } = await openSettings(browser, { modelKey: MODEL_330 });
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.modelKey, MODEL_330);
      await release(page, setup.index, {
        value: statusValue("ready", "verified-current", "verified-current", {
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(READY, { exact: true }).waitFor();
      const named = await readSettings(page);
      assert.equal(named.selectValue, MODEL_80);
      assert.equal(named.stored, MODEL_80);
      await renderTurn(page);
      const mark = await page.evaluate(() => window.__emb.calls.length);
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("heading", { name: "Remove F2LLM v2 80M" }).waitFor();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", after: mark, timeout: SHORT });
      assert.equal(remove.modelKey, MODEL_80);
      const beforeRemove = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: mark, end: remove.index });
      assert.deepEqual(beforeRemove, []);
      await release(page, remove.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 80M",
          webGpuAvailable: false,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(REMOVED, { exact: true }).waitFor();
      assert.equal((await counts(page)).remove, 1);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a removal confirmed during refresh finishes after Back", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      const beforeRefresh = await callCount(page);
      await leaveForSettings(page);
      const refresh = await waitCall(page, { type: "status", after: beforeRefresh, modelKey: MODEL_330, setupActive: false });
      assert.equal(refresh.modelKey, MODEL_330);
      await page.locator(".embeddings-settings .settings-actions").first()
        .getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("heading", { name: "Remove F2LLM v2 330M" }).waitFor();
      await page.getByRole("dialog", { name: "Remove embedding model" })
        .getByRole("button", { name: "Remove", exact: true }).click();
      const remove = await waitCall(page, { type: "remove", after: refresh.index + 1, timeout: SHORT });
      assert.equal(remove.modelKey, MODEL_330);
      const beforeRemove = await page.evaluate(({ start, end }) => {
        return window.__emb.calls.slice(start, end).map((call) => call.type);
      }, { start: refresh.index + 1, end: remove.index });
      assert.deepEqual(beforeRemove, []);
      await goBackToSearch(page, "Dictionary query");
      await release(page, refresh.index, {
        value: statusValue("needs-update", "stale", "stale", {
          webGpuAvailable: true,
        }),
      });
      await release(page, remove.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 330M",
          webGpuAvailable: true,
        }),
      });
      await renderTurn(page);
      assert.equal((await counts(page)).setup, 0);
      const beforeReturn = await page.evaluate(() => window.__emb.calls.length);
      await leaveForSettings(page);
      const again = await waitCall(page, { type: "status", after: beforeReturn, modelKey: MODEL_330, setupActive: false });
      const shown = await readSettings(page);
      assertControls(shown, true);
      await release(page, again.index, {
        value: statusValue("not-installed", "absent", "absent", {
          removed: "F2LLM v2 330M",
          webGpuAvailable: true,
        }),
      });
      await page.getByText(REMOVED_LARGE, { exact: true }).waitFor();
      assert.equal((await counts(page)).remove, 1);
      assert.equal((await counts(page)).setup, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("lookup does not wait for embedding discovery", async () => {
    const { context, page, errors } = await openApp(browser, "/vlacku/klama", MODEL_330, { holdAdapter: true });
    try {
      await page.locator("h2.word").waitFor({ timeout: SHORT });
      assert.equal((await counts(page)).total, 0);
      await page.goto(new URL(basePath + "/cukta/section/3.1", origin).href, { waitUntil: "domcontentloaded" });
      await page.getByText("3.1. Orthography").waitFor({ timeout: SHORT });
      assert.equal((await counts(page)).total, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  for (const [name, path, message, cards, query, corpus] of [
    ["dictionary", DICTIONARY_PATH, ".dictionary-empty", ".dictionary-results .result-card", "Dictionary query", "vlacku-en"],
    ["book", CLL_PATH, ".cll-search-message", ".cll-search-result-card", "CLL search query", "cukta-cll"],
  ]) {
    for (const blocked of [true, false]) {
      await t.test(`${name} links recovery for ${blocked ? "blocked storage" : "eviction"}`, async () => {
        const { context, page } = await openApp(browser, path, MODEL_330);
        try {
          const search = await waitCall(page, { type: "search" });
          const files = blocked ? { state: "unavailable" } : await evictFixture(page);
          assert.equal(files.state, blocked ? "unavailable" : "missing", JSON.stringify(files));
          await release(page, search.index, { value: fileError(files) });
          const label = blocked ? "Settings" : "Download";
          const notice = await assertNotice(page, message, blocked ? BLOCKED : DOWNLOAD_MESSAGE, label);
          const find = page.getByRole("searchbox", { name: "Find on this page" });
          await find.fill(label);
          await notice.locator("a .page-find-hit").waitFor({ timeout: SHORT });
          await find.fill("");
          await notice.getByRole("link").click();
          const refresh = await waitCall(page, { type: "status", setupActive: false });
          await release(page, refresh.index, { value: { ...readyValue("verified-current", "verified-current"), modelFiles: files } });
          await page.getByText(blocked ? BLOCKED_DETAIL : MISSING_DETAIL, { exact: true }).waitFor({ timeout: SHORT });
          assert.deepEqual(await callsSince(page, 0), ["search", "status"]);
        } finally { await context.close(); }
      });
    }
    await t.test(`${name} stale search links to manual Update`, async () => {
      const { context, page, errors } = await openApp(browser, path, MODEL_330);
      try {
        const search = await waitCall(page, { type: "search", modelKey: MODEL_330 });
        assert.equal(search.corpusId, corpus);
        await working(page);
        await release(page, search.index, { value: staleValue() });
        const notice = await assertNotice(page, message, OUTDATED, "Settings");
        const find = page.getByRole("searchbox", { name: "Find on this page" });
        await find.fill("Settings");
        const mark = notice.locator(".page-find-hit");
        await mark.waitFor();
        assert.equal(await mark.count(), 1);
        assert.equal(await mark.innerText(), "Settings");
        await find.fill("");
        assert.equal(await page.locator(cards).count(), 0);
        assert.deepEqual(await callsSince(page, 0), ["search"]);
        const beforeSettings = await callCount(page);
        await notice.getByRole("link").click();
        const refresh = await waitCall(page, { type: "status", after: beforeSettings, modelKey: MODEL_330, setupActive: false });
        await release(page, refresh.index, { value: statusValue("needs-update", "stale", "stale") });
        await page.getByText(UPDATE_ADVICE, { exact: true }).waitFor();
        assertControls(await readSettings(page), true);
        assert.deepEqual(await callsSince(page, beforeSettings), ["status"]);
        const beforeSetup = await callCount(page);
        await page.getByRole("button", { name: "Update", exact: true }).click();
        const setup = await waitCall(page, { type: "setup", after: beforeSetup, modelKey: MODEL_330 });
        await fireDisabled(page, ".embeddings-settings .settings-actions button:nth-child(2)");
        const poll = await waitCall(page, { type: "status", after: setup.index + 1, modelKey: MODEL_330, setupActive: true });
        assert.deepEqual(await callsSince(page, beforeSetup), ["setup", "status"]);
        await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
        await page.getByText(READY, { exact: true }).waitFor();
        await release(page, poll.index, { value: readyValue("verified-current", "verified-current") });
        assert.deepEqual(errors, []);
      } finally {
        await context.close();
      }
    });

    await t.test(`${name} absence, hit and ordinary error each use one search`, async () => {
      const { context, page, errors } = await openApp(browser, path, MODEL_330);
      try {
        let search = await waitCall(page, { type: "search", modelKey: MODEL_330 });
        await working(page);
        await release(page, search.index, { value: noPackValue() });
        await assertNotice(page, message, DOWNLOAD_MESSAGE, "Download");
        assert.deepEqual(await callsSince(page, 0), ["search"]);
        for (const [text, result] of [["query", { value: hitsValue() }], ["offline query", { error: "offline" }]]) {
          const before = await callCount(page);
          await page.getByRole("searchbox", { name: query }).fill(text);
          search = await waitCall(page, { type: "search", after: before, modelKey: MODEL_330 });
          assert.equal(search.query, text);
          assert.equal(search.corpusId, corpus);
          await working(page);
          assert.equal(await page.getByText(/Checking for a semantic search update|Updating semantic search data/).count(), 0);
          await release(page, search.index, result);
          if (result.error) {
            await assertNotice(page, message, "offline", null);
          } else {
            const card = page.locator(cards).first();
            await card.waitFor();
            assert.match(await card.innerText(), /100%/);
          }
          assert.deepEqual(await callsSince(page, before), ["search"]);
        }
        assert.deepEqual(errors, []);
      } finally {
        await context.close();
      }
    });

    for (const order of ["search first", "setup first", "setup fails"]) {
      await t.test(`${name} does not replay a search started during setup when ${order}`, async () => {
        const { context, page, errors } = await openApp(browser, path, MODEL_330);
        try {
          const first = await waitCall(page, { type: "search", modelKey: MODEL_330 });
          await release(page, first.index, { value: noPackValue() });
          await assertNotice(page, message, DOWNLOAD_MESSAGE, "Download");
          const beforeEntry = await callCount(page);
          await leaveForSettings(page);
          const entry = await waitCall(page, { type: "status", after: beforeEntry, modelKey: MODEL_330, setupActive: false });
          await release(page, entry.index, { value: statusValue("not-installed", "absent", "absent") });
          await page.getByText(FRESH, { exact: true }).waitFor();
          const beforeSetup = await callCount(page);
          const action = name === "dictionary" ? "Download" : "Update";
          await page.getByRole("button", { name: action, exact: true }).click();
          const setup = await waitCall(page, { type: "setup", after: beforeSetup, modelKey: MODEL_330 });
          const poll = await waitCall(page, { type: "status", after: setup.index + 1, modelKey: MODEL_330, setupActive: true });
          const beforeBack = await callCount(page);
          await goBackToSearch(page, query);
          const search = await waitCall(page, { type: "search", after: beforeBack, modelKey: MODEL_330 });
          assert.equal(search.query, first.query);
          assert.equal(search.limit, first.limit);
          assert.equal(search.kindFiltersJson, first.kindFiltersJson);
          assert.equal(search.entryEligibilityJson, first.entryEligibilityJson);
          const value = name === "dictionary" ? noPackValue() : staleValue();
          const replySearch = async () => {
            await release(page, search.index, { value });
            await assertNotice(page, message, DURING_SETUP, "Settings");
          };
          if (order !== "setup first") await replySearch();
          await release(page, setup.index, order === "setup fails"
            ? { error: "offline" }
            : { value: readyValue("verified-current", "verified-current") });
          if (order === "setup fails") {
            const failure = await waitCall(page, { type: "status", modelKey: MODEL_330, after: search.index + 1, setupActive: false });
            await release(page, failure.index, { value: statusValue("not-installed", "absent", "absent", { lastSetupFailure: "offline" }) });
          }
          if (order === "setup first") {
            await renderTurn(page);
            assert.deepEqual(await callsSince(page, beforeBack), ["search"]);
            await replySearch();
          }
          await release(page, poll.index, { value: readyValue("verified-current", "verified-current") });
          await renderTurn(page);
          assert.deepEqual(await callsSince(page, beforeBack), order === "setup fails" ? ["search", "status"] : ["search"]);
          assert.equal((await counts(page)).setup, 1);
          if (order !== "setup fails") {
            const beforeSettings = await callCount(page);
            await leaveForSettings(page);
            const refresh = await waitCall(page, { type: "status", after: beforeSettings, modelKey: MODEL_330, setupActive: false });
            await release(page, refresh.index, { value: readyValue("verified-current", "verified-current") });
            await page.getByText(READY, { exact: true }).waitFor();
            const beforeNewSearch = await callCount(page);
            await goBackToSearch(page, query);
            const newSearch = await waitCall(page, { type: "search", after: beforeNewSearch, modelKey: MODEL_330 });
            await release(page, newSearch.index, { value: hitsValue() });
            await page.locator(cards).first().waitFor();
            assert.deepEqual(await callsSince(page, beforeNewSearch), ["search"]);
          }
          assert.deepEqual(errors, []);
        } finally {
          await context.close();
        }
      });
    }
  }

  for (const source of ["remote", "browser"]) {
    await t.test(`a stale ${source} refresh for 160M ignores the late 330M reply`, async () => {
      const { context, page, errors, entry } = await openSettings(browser, { modelKey: MODEL_330, holdEntry: true });
      try {
        const before = await callCount(page);
        await page.locator("select.settings-select").selectOption(MODEL_160);
        const status = await waitCall(page, { type: "status", after: before, modelKey: MODEL_160, setupActive: false });
        await release(page, status.index, { value: statusValue("needs-update", "stale", "stale", { source }) });
        await page.getByText(UPDATE_ADVICE, { exact: true }).waitFor();
        await release(page, entry.index, { value: { ...readyValue("verified-current", "verified-current"), modelFiles: { state: "unavailable" } } });
        await renderTurn(page);
        const settings = await readSettings(page);
        assertControls(settings, true);
        assert.equal(settings.selectValue, MODEL_160);
        assert.equal(settings.detail, UPDATE_ADVICE);
        assert.deepEqual(await callsSince(page, before), ["status"]);
        assert.deepEqual(errors, []);
      } finally {
        await context.close();
      }
    });
  }

  await t.test("a current dictionary search and a new query do not delay a partial Update", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", modelKey: MODEL_330 });
      await release(page, first.index, { value: hitsValue() });
      const card = page.locator(".dictionary-results .result-card").first();
      await card.waitFor();
      const beforeEntry = await callCount(page);
      await leaveForSettings(page);
      const refresh = await waitCall(page, { type: "status", after: beforeEntry, modelKey: MODEL_330, setupActive: false });
      const partial = statusValue("needs-update", "verified-current", "stale");
      await release(page, refresh.index, { value: partial });
      await page.getByText("Dictionary ready. Press Update for the CLL.", { exact: true }).waitFor();
      const beforeSetup = await callCount(page);
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", after: beforeSetup, modelKey: MODEL_330 });
      const poll = await waitCall(page, { type: "status", after: setup.index + 1, modelKey: MODEL_330, setupActive: true });
      const other = await context.newPage();
      try {
        await other.goto(new URL(basePath + "/settings", origin).href, { waitUntil: "domcontentloaded" });
        const otherEntry = await waitCall(other, { type: "status", modelKey: MODEL_330, setupActive: false });
        await release(other, otherEntry.index, { value: readyValue("verified-current", "verified-current") });
        const beforeSelect = await callCount(other);
        await other.locator("select.settings-select").selectOption(MODEL_160);
        const otherSelection = await waitCall(other, { type: "status", after: beforeSelect, modelKey: MODEL_160, setupActive: false });
        await release(other, otherSelection.index, { value: readyValue("verified-current", "verified-current") });
        await page.waitForFunction((key) => localStorage.getItem("jbotci.embedding-model.v1") === key, MODEL_160);
        assert.equal((await readSettings(page)).selectValue, MODEL_330);
      } finally {
        await other.close();
      }
      const beforeBack = await callCount(page);
      await goBackToSearch(page, "Dictionary query");
      const current = await waitCall(page, { type: "search", after: beforeBack, modelKey: MODEL_330 });
      await release(page, current.index, { value: hitsValue() });
      await card.waitFor();
      assert.match(await card.innerText(), /100%/);
      assert.deepEqual(await callsSince(page, beforeBack), ["search"]);
      const beforeEdit = await callCount(page);
      await page.getByRole("searchbox", { name: "Dictionary query" }).fill("at least");
      const edited = await waitCall(page, { type: "search", after: beforeEdit, modelKey: MODEL_330 });
      assert.equal(edited.query, "at least");
      await leaveForSettings(page);
      assertControls(await readSettings(page), false);
      await release(page, edited.index, { value: staleValue() });
      await release(page, setup.index, { value: partial });
      await page.getByText(DICTIONARY_READY, { exact: true }).waitFor();
      await release(page, poll.index, { value: partial });
      await renderTurn(page);
      assertControls(await readSettings(page), true);
      assert.deepEqual(await callsSince(page, beforeEdit), ["search"]);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("Settings shows the last download failure on return and reload until a new attempt", async () => {
    const { context, page, errors, entry } = await openSettings(browser, { modelKey: MODEL_330 });
    const advice = "Dictionary ready. Press Update for the CLL.";
    const reason = "interrupted download";
    const sentence = `The last download failed: ${reason}`;
    const partial = statusValue("needs-update", "verified-current", "stale", {
      lastSetupFailure: reason,
    });
    try {
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", after: entry.index + 1, modelKey: MODEL_330 });
      await release(page, setup.index, { error: reason });
      const failure = await waitCall(page, { type: "status", after: setup.index + 1, modelKey: MODEL_330, setupActive: false });
      await release(page, failure.index, { value: partial });
      await page.getByText(sentence, { exact: true }).waitFor();
      assert.equal((await readSettings(page)).detail, advice);

      await page.locator(`nav a[href^="${basePath}/vlacku"]`).first().click();
      const beforeEntry = await callCount(page);
      await leaveForSettings(page);
      const reopened = await waitCall(page, { type: "status", after: beforeEntry, modelKey: MODEL_330, setupActive: false });
      await release(page, reopened.index, { value: partial });
      await page.getByText(sentence, { exact: true }).waitFor();
      assert.equal((await readSettings(page)).detail, advice);
      assert.deepEqual(await callsSince(page, beforeEntry), ["status"]);

      await page.reload({ waitUntil: "domcontentloaded" });
      const afterReload = await waitCall(page, { type: "status", modelKey: MODEL_330, setupActive: false });
      await release(page, afterReload.index, { value: partial });
      await page.getByText(sentence, { exact: true }).waitFor();
      assert.equal((await readSettings(page)).detail, advice);
      assert.deepEqual(await callsSince(page, 0), ["status"]);

      const beforeRetry = await callCount(page);
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const retry = await waitCall(page, { type: "setup", after: beforeRetry, modelKey: MODEL_330 });
      await page.getByText(sentence, { exact: true }).waitFor({ state: "hidden" });
      await release(page, retry.index, { value: readyValue("verified-current", "verified-current") });
      await page.getByText(READY, { exact: true }).waitFor();
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  for (const installed of [true, false]) {
    const action = installed ? "Update" : "Download";
    await t.test(`a failed ${action} keeps the installed state through a cold search and retry`, async () => {
      const { context, page, errors, entry } = await openSettings(browser, {
        modelKey: MODEL_330,
        holdEntry: true,
      });
      const corpus = installed ? "verified-current" : "absent";
      const status = installed ? "ready" : "not-installed";
      const detail = installed
        ? "Using cached vector pack with local query embeddings."
        : "No browser embedding index is installed.";
      const reason = "Could not read remote catalog: HTTP 503.";
      const sentence = `The last download failed: ${reason}`;
      const failure = page.getByText(sentence, { exact: true });
      const idle = statusValue(status, corpus, corpus);
      const failed = { ...idle, lastSetupFailure: reason };
      const expectFailure = async () => {
        await failure.waitFor();
        const view = await readSettings(page);
        assert.equal(view.status, status);
        assert.equal(view.detail, detail);
        const paragraphs = await page.locator(".embeddings-settings p.settings-help-text").allTextContents();
        assert.deepEqual(paragraphs.slice(0, 2), [detail, sentence]);
        assert.equal(await failure.count(), 1);
      };
      try {
        await release(page, entry.index, { value: idle });
        await page.getByText(detail, { exact: true }).waitFor();
        const before = await callCount(page);
        await page.getByRole("button", { name: action, exact: true }).click();
        const setup = await waitCall(page, { type: "setup", after: before, modelKey: MODEL_330 });
        await release(page, setup.index, { error: reason });
        const follow = await waitCall(page, { type: "status", after: setup.index + 1, modelKey: MODEL_330, setupActive: false });
        await release(page, follow.index, { value: failed });
        await expectFailure();

        // A full document navigation starts a new app and worker before searching.
        await page.goto(new URL(basePath + DICTIONARY_PATH, origin).href, {
          waitUntil: "domcontentloaded",
          timeout: STARTUP_WAIT,
        });
        const search = await waitCall(page, { type: "search", modelKey: MODEL_330 });
        await release(page, search.index, { value: installed ? hitsValue() : noPackValue() });
        if (installed) {
          await page.locator(".dictionary-results .result-card").first().waitFor();
        } else {
          await page.getByRole("link", { name: "Download", exact: true }).waitFor();
        }
        const beforeRefresh = await callCount(page);
        await leaveForSettings(page);
        const refresh = await waitCall(page, { type: "status", after: beforeRefresh, modelKey: MODEL_330, setupActive: false });
        await release(page, refresh.index, { value: failed });
        await expectFailure();
        assert.deepEqual(await callsSince(page, 0), ["search", "status"]);

        const beforeRetry = await callCount(page);
        await page.getByRole("button", { name: action, exact: true }).click();
        const retry = await waitCall(page, { type: "setup", after: beforeRetry, modelKey: MODEL_330 });
        await failure.waitFor({ state: "hidden" });
        await release(page, retry.index, { value: readyValue("verified-current", "verified-current") });
        await page.getByText(READY, { exact: true }).waitFor();
        assert.equal(await failure.count(), 0);
        assert.deepEqual(errors, []);
      } finally {
        await context.close();
      }
    });
  }
});

async function confirmRemove(page) {
  await page.locator(".embeddings-settings .settings-actions").first()
    .getByRole("button", { name: "Remove", exact: true }).click();
  await page.getByRole("dialog", { name: "Remove embedding model" })
    .getByRole("button", { name: "Remove", exact: true }).click();
}

test("real worker reports denied site data before recommending setup", { skip: !baseUrl }, async t => {
  const drivers = createRequire(import.meta.url)(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const dir = await mkdtemp(join(tmpdir(), "embedding-profile-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await mkdir(join(dir, "Default"));
  await writeFile(join(dir, "Default", "Preferences"), JSON.stringify({
    profile: { default_content_setting_values: { cookies: 2 } },
  }));
  const context = await drivers[engine].launchPersistentContext(dir, {
    headless: true, serviceWorkers: "block",
    ...(engine === "chromium" ? { channel: "chromium" } : {}),
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  try {
    const external = [];
    await context.route("**/*", async route => {
      const url = new URL(route.request().url());
      if (url.origin !== origin) {
        external.push(url.href);
        return route.abort();
      }
      if (engine === "webkit" && url.pathname.endsWith("/embedding-worker.js")) {
        const script = await readFile(new URL("../assets/embedding-worker.js", import.meta.url), "utf8");
        return route.fulfill({ contentType: "text/javascript", body: `
          for (const key of ["indexedDB", "caches"]) Object.defineProperty(self, key, {
            get() { throw new DOMException("denied", "SecurityError"); }
          });
        ` + script });
      }
      return route.continue();
    });
    await context.addInitScript(() => {
      window.setupCalls = 0;
      const post = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, ...rest) {
        if (message?.type === "setup") window.setupCalls++;
        if (message?.payload?.modelCatalog && ["status", "search", "remove"].includes(message.type)) {
          const receive = event => {
            if (event.data.id !== message.id) return;
            this.removeEventListener("message", receive);
            if (message.type === "remove") window.removeReply = event.data;
            window.embeddingReply = event.data;
          };
          this.addEventListener("message", receive);
        }
        return post.call(this, message, ...rest);
      };
    });
    const page = await context.newPage();
    for (const [path, selector] of [[DICTIONARY_PATH, ".dictionary-empty"], [CLL_PATH, ".cll-search-message"]]) {
      await page.goto(origin + basePath + path);
      await page.waitForFunction(() => window.embeddingReply, null, { timeout: STARTUP_WAIT });
      const reply = await page.evaluate(() => window.embeddingReply);
      assert.equal(reply.value?.error?.reason, "unavailable", JSON.stringify(reply));
      await assertNotice(page, selector, BLOCKED, "Settings");
    }
    await page.goto(origin + basePath + "/settings");
    await page.waitForFunction(() => window.embeddingReply, null, { timeout: STARTUP_WAIT });
    const reply = await page.evaluate(() => window.embeddingReply);
    assert.equal(reply.value?.modelFiles?.state, "unavailable", JSON.stringify(reply));
    await page.getByText(BLOCKED_DETAIL, { exact: true }).waitFor();
    const actions = page.locator(".embeddings-settings .settings-actions").first();
    for (const label of ["Download", "Update"]) {
      assert.ok(await actions.getByRole("button", { name: label, exact: true }).isDisabled());
    }
    await confirmRemove(page);
    await page.waitForFunction(() => window.removeReply, null, { timeout: STARTUP_WAIT });
    const failure = await page.evaluate(() => window.removeReply);
    assert.equal(failure.ok, false);
    assert.ok(failure.error);
    await page.getByText(failure.error).waitFor({ timeout: SHORT });
    const detail = await page.locator(".embeddings-settings").innerText();
    assert.ok(detail.includes(BLOCKED_DETAIL), detail);
    assert.doesNotMatch(detail, /were removed|was removed/);
    for (const label of ["Download", "Update"]) {
      const button = actions.getByRole("button", { name: label, exact: true });
      assert.ok(await button.isDisabled());
      await button.evaluate(node => { node.disabled = false; node.click(); });
      await renderTurn(page);
    }
    assert.equal(await page.evaluate(() => window.setupCalls), 0);
    assert.deepEqual(external, []);
  } finally {
    await context.close();
  }
});
