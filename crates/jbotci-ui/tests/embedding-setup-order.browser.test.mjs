// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
//
// Each row holds worker replies by request id and releases them in the order
// the case describes. A wait for the word "ready" is not the check.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const origin = baseUrl ? new URL(baseUrl).origin : "";
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const MODEL_330 = "f2llm-v2-330m-q4-896";
const MODEL_160 = "f2llm-v2-160m-q4-640";
const MODEL_80 = "f2llm-v2-80m-q4-320";
const UPDATING = "Updating semantic search data.";
const CHECKING = "Checking for a semantic search update.";
const DOWNLOAD_MESSAGE = "Download model and embeddings to use semantic search";
const DICTIONARY_READY = "Dictionary ready. The CLL pack for this version is not available.";
const CLL_READY = "The dictionary pack for this version is not available. CLL ready.";
const VLACKU_QUERY = "geologist";
const CUKTA_QUERY = "announce which dialect a text is written in";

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
      allowBrowserLocalBuild: Object.prototype.hasOwnProperty.call(payload, "allowBrowserLocalBuild")
        ? payload.allowBrowserLocalBuild
        : null,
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
  page.setDefaultTimeout(60000);
  await page.goto(new URL(path, baseUrl).href, { waitUntil: "domcontentloaded" });
  return { context, page, errors };
}

function pack(dictionary, cll) {
  return { "vlacku-en": dictionary, "cukta-cll": cll };
}

function staleMessage(corpusId) {
  return `${corpusId} semantic search is unavailable. Update this corpus in Settings.`;
}

function staleValue(corpusId) {
  const message = staleMessage(corpusId);
  return {
    hits: [],
    message,
    error: {
      code: "embedding-index-needs-update",
      message,
      compatibilityIssue: "stale",
    },
  };
}

function hitsValue() {
  return { hits: [{ id: 0, score: 1 }], message: null };
}

function statusValue(status, detail, dictionary, cll, extra = {}) {
  return {
    status,
    detail,
    corpora: pack(dictionary, cll),
    source: extra.source ?? "remote",
    webGpuAvailable: extra.webGpuAvailable,
    selectedModelKey: extra.selectedModelKey,
    effectiveModelKey: extra.effectiveModelKey ?? extra.selectedModelKey,
    progress: extra.progress,
  };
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
      data = { id: call.id, ok: false, error: spec.error };
      if (spec.fatal === true) {
        data.fatal = true;
      }
    } else {
      const value = {
        selectedModelKey: spec.selectedModelKey || call.modelKey,
        effectiveModelKey: spec.effectiveModelKey || spec.selectedModelKey || call.modelKey,
      };
      for (const [key, item] of Object.entries(spec.value || {})) {
        if (item !== undefined) value[key] = item;
      }
      data = { id: call.id, ok: true, value };
    }
    window.__emb.released[index] = true;
    worker.dispatchEvent(new MessageEvent("message", { data }));
  }, { index, spec });
}

async function waitCall(page, { type, after = 0, setupActive, timeout = 60000 }) {
  await page.waitForFunction(({ type, after, setupActive }) => {
    return window.__emb.calls.some((call, index) => {
      if (index < after) return false;
      if (type && call.type !== type) return false;
      if (setupActive !== undefined && call.setupActive !== setupActive) return false;
      return true;
    });
  }, { type, after, setupActive }, { timeout });
  return page.evaluate(({ type, after, setupActive }) => {
    const index = window.__emb.calls.findIndex((call, callIndex) => {
      if (callIndex < after) return false;
      if (type && call.type !== type) return false;
      if (setupActive !== undefined && call.setupActive !== setupActive) return false;
      return true;
    });
    const call = window.__emb.calls[index];
    return {
      index,
      type: call.type,
      allowBrowserLocalBuild: call.allowBrowserLocalBuild,
      setupActive: call.setupActive,
      modelKey: call.modelKey,
      query: call.query,
      corpusId: call.corpusId,
    };
  }, { type, after, setupActive });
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

async function searchIdentity(page, left, right) {
  return page.evaluate(({ left, right }) => {
    const a = window.__emb.calls[left];
    const b = window.__emb.calls[right];
    return {
      corpusId: a.corpusId === b.corpusId,
      query: a.query === b.query,
      limit: a.limit === b.limit,
      kinds: a.kindFiltersJson === b.kindFiltersJson,
      eligibility: a.entryEligibilityJson === b.entryEligibilityJson,
      queryText: a.query,
      corpus: a.corpusId,
    };
  }, { left, right });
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
  const entry = await waitCall(opened.page, { type: "status" });
  if (!holdEntry) {
    await release(opened.page, entry.index, {
      value: statusValue("not-installed", "initial status", "absent", "absent", { webGpuAvailable: true }),
    });
    await opened.page.getByText("initial status", { exact: true }).waitFor();
  }
  return { ...opened, entry };
}

async function messageState(page, className) {
  return page.evaluate((className) => {
    const node = document.querySelector(`p.${className.split(" ").join(".")}`);
    return {
      text: node?.textContent.trim() ?? "",
      className: node?.className ?? "",
      links: node ? node.querySelectorAll("a").length : 0,
    };
  }, className);
}

async function releaseUnansweredStatuses(page, value) {
  const pending = await page.evaluate(() => {
    return window.__emb.calls.flatMap((call, index) => {
      if (call.type !== "status" || window.__emb.released[index]) return [];
      return [index];
    });
  });
  for (const index of pending) {
    await release(page, index, { value });
  }
}

async function activitySettled(page) {
  await page.waitForFunction(() => {
    return ![...document.querySelectorAll(".sr-only")].some((node) => node.textContent.trim() === "Working");
  });
}

async function nextCall(page, after, timeout = 60000) {
  try {
    await page.waitForFunction((after) => window.__emb.calls.length > after, after, { timeout });
  } catch (error) {
    if (String(error).includes("Timeout")) return null;
    throw error;
  }
  return page.evaluate((after) => {
    const call = window.__emb.calls[after];
    return { index: after, type: call.type, setupActive: call.setupActive };
  }, after);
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

async function runHeldUpdate(page, corpusId, { beatReply = false } = {}) {
  const className = corpusId === "vlacku-en"
    ? "dictionary-empty"
    : "dictionary-empty cll-search-message";
  const first = await waitCall(page, { type: "search" });
  assert.equal(first.corpusId, corpusId);
  if (!beatReply) {
    await release(page, first.index, { value: staleValue(corpusId) });
  }
  const status = await waitCall(page, { type: "status", after: first.index + (beatReply ? 0 : 1) });
  await page.getByText(CHECKING, { exact: true }).waitFor();
  const checking = await messageState(page, className);
  assert.equal(checking.text, CHECKING);
  assert.equal(checking.links, 0);
  await release(page, status.index, {
    value: statusValue("needs-update", "packs are old", "stale", "stale"),
  });
  const setup = await waitCall(page, { type: "setup" });
  assert.equal(setup.allowBrowserLocalBuild, false);
  await page.getByText(UPDATING, { exact: true }).waitFor();
  const updating = await messageState(page, className);
  assert.equal(updating.text, UPDATING);
  assert.equal(updating.className, className);
  assert.equal(updating.links, 0);
  assert.equal(await page.getByText("Update this corpus in Settings.").count(), 0);
  assert.equal(await page.getByText(DOWNLOAD_MESSAGE).count(), 0);
  await release(page, setup.index, {
    value: statusValue("ready", "setup finished", "verified-current", "verified-current"),
  });
  if (beatReply) {
    await release(page, first.index, { value: staleValue(corpusId) });
  }
  const retry = await waitCall(page, { type: "search", after: first.index + 1 });
  const identity = await searchIdentity(page, first.index, retry.index);
  assert.equal(identity.corpus, corpusId);
  assert.equal(identity.queryText, corpusId === "vlacku-en" ? VLACKU_QUERY : CUKTA_QUERY);
  assert.equal(identity.corpusId, true);
  assert.equal(identity.query, true);
  assert.equal(identity.limit, true);
  assert.equal(identity.kinds, true);
  assert.equal(identity.eligibility, true);
  await release(page, retry.index, { value: hitsValue() });
  const polls = await page.evaluate(() => {
    return window.__emb.calls
      .map((call, index) => ({ call, index }))
      .filter((item) => item.call.type === "status" && !window.__emb.released[item.index]);
  });
  for (const poll of polls) {
    await release(page, poll.index, {
      value: statusValue("ready", "poll", "verified-current", "verified-current", {
        progress: { kind: "setup", label: UPDATING, loaded: 1, total: 2, percent: 50 },
      }),
    });
  }
  const card = page.locator(corpusId === "vlacku-en"
    ? ".dictionary-results .result-card"
    : ".cll-search-result-card.result-card");
  await card.first().waitFor();
  assert.match(await card.first().innerText(), /100%/);
  await activitySettled(page);
  const seen = await counts(page);
  assert.equal(seen.setup, 1);
  assert.equal(seen.search, 2);
  assert.equal(await page.getByText(UPDATING, { exact: true }).count(), 0);
  assert.equal(await page.getByText(staleMessage(corpusId)).count(), 0);
}

const PACK_ABSENT = "embedding-pack-absent";
const DICTIONARY_PATH = `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`;
const CLL_PATH = `/cukta/search?q=${encodeURIComponent(CUKTA_QUERY)}`;
const SHORT = 12000;

function noPackValue() {
  return {
    hits: [],
    message: DOWNLOAD_MESSAGE,
    error: { code: PACK_ABSENT, message: DOWNLOAD_MESSAGE },
  };
}

function readyValue(dictionary, cll, extra = {}) {
  return statusValue("ready", "setup finished", dictionary, cll, {
    webGpuAvailable: true,
    ...extra,
  });
}

async function goBackToSearch(page, label) {
  await page.goBack({ waitUntil: "domcontentloaded" });
  await page.getByRole("searchbox", { name: label }).waitFor();
}

async function sentenceGone(page, text) {
  await page.waitForFunction((text) => !document.body.innerText.includes(text), text, { timeout: SHORT });
}

async function fireDisabled(page, selector) {
  await page.locator(selector).first().evaluate((node) => {
    node.disabled = false;
    node.click();
  });
}

test("embedding setup replies stay in order", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  await t.test("a late poll does not revive Download or Update", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      assert.equal(setup.allowBrowserLocalBuild, true);
      const poll = await waitCall(page, { type: "status", setupActive: true });
      const pending = await readSettings(page);
      assert.equal(pending.progress, "Embedding setup");
      assertControls(pending, false);
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current"),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const finished = await readSettings(page);
      assert.equal(finished.status, "ready");
      assert.equal(finished.detail, "setup finished");
      assertControls(finished, true);
      const before = await counts(page);
      await release(page, poll.index, {
        value: statusValue("ready", "late poll", "verified-current", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
        }),
      });
      await page.waitForTimeout(900);
      const after = await readSettings(page);
      assert.equal(after.status, "ready");
      assert.equal(after.detail, "setup finished");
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

  await t.test("a failed Update stays offline after its late poll", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true });
      await release(page, setup.index, { error: "offline" });
      const follow = await waitCall(page, { type: "status", after: poll.index + 1, setupActive: false });
      await release(page, follow.index, {
        value: statusValue("error", "status failed", "absent", "absent"),
      });
      await page.getByText("offline", { exact: true }).waitFor();
      const failed = await readSettings(page);
      assert.equal(failed.status, "error");
      assert.equal(failed.detail, "offline");
      assertControls(failed, true);
      const before = await counts(page);
      await release(page, poll.index, {
        value: statusValue("ready", "late poll", "verified-current", "verified-current"),
      });
      await page.waitForTimeout(900);
      const after = await readSettings(page);
      assert.equal(after.status, "error");
      assert.equal(after.detail, "offline");
      assertControls(after, true);
      const later = await counts(page);
      assert.equal(later.status, before.status);
      assert.equal(later.setup, before.setup);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("an old poll cannot change the model during the next Update", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const first = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true });
      await release(page, first.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current", {
          webGpuAvailable: true,
        }),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const model = await readSettings(page);
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const second = await waitCall(page, { type: "setup", after: first.index + 1 });
      const before = await counts(page);
      await release(page, poll.index, {
        value: statusValue("ready", "late poll", "absent", "absent", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
        }),
      });
      await page.waitForTimeout(400);
      const during = await readSettings(page);
      assert.equal(during.selectValue, model.selectValue);
      assert.equal(during.stored, model.stored);
      assert.notEqual(during.selectValue, MODEL_80);
      assertControls(during, false);
      const mid = await counts(page);
      assert.equal(mid.setup, before.setup);
      await release(page, second.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current", {
          webGpuAvailable: true,
          selectedModelKey: model.selectValue,
        }),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.detail, "setup finished");
      assert.equal(done.selectValue, model.selectValue);
      assert.equal(done.stored, model.stored);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("an old poll cannot change the model during Remove", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      const poll = await waitCall(page, { type: "status", setupActive: true });
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current", {
          webGpuAvailable: true,
        }),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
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
        value: statusValue("ready", "late poll", "absent", "absent", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
        }),
      });
      await page.waitForTimeout(400);
      const during = await readSettings(page);
      assert.equal(during.selectValue, model.selectValue);
      assert.equal(during.stored, model.stored);
      assertControls(during, false);
      const mid = await counts(page);
      assert.equal(mid.setup, before.setup);
      assert.equal(mid.remove, 1);
      await release(page, remove.index, {
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: model.selectValue,
        }),
      });
      await page.getByText("not-installed", { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.status, "not-installed");
      assert.equal(done.selectValue, model.selectValue);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("selecting 160M ignores the held 330M refresh", async () => {
    const { context, page, errors, entry } = await openSettings(browser, {
      modelKey: MODEL_330,
      holdEntry: true,
    });
    try {
      const select = page.locator("select.settings-select");
      await select.waitFor();
      assert.equal(await select.inputValue(), MODEL_330);
      assert.equal(await select.isDisabled(), false);
      await select.selectOption(MODEL_160);
      const next = await waitCall(page, { type: "status", after: entry.index + 1 });
      assert.equal(next.modelKey, MODEL_160);
      await release(page, next.index, {
        value: statusValue("not-installed", "160 selected", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_160,
        }),
      });
      await page.getByText("160 selected", { exact: true }).waitFor();
      await release(page, entry.index, {
        value: statusValue("ready", "old fallback", "absent", "absent", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
        }),
      });
      await page.waitForTimeout(400);
      const done = await readSettings(page);
      assert.equal(done.selectValue, MODEL_160);
      assert.equal(done.stored, MODEL_160);
      assert.equal(done.detail, "160 selected");
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("opening settings starts an update for an old remote pack", async () => {
    const { context, page, errors, entry } = await openSettings(browser, { holdEntry: true });
    try {
      await release(page, entry.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale"),
      });
      const started = await nextCall(page, entry.index + 1, 2000);
      assert.equal(started && started.type, "setup");
      const setup = await waitCall(page, { type: "setup" });
      assert.equal(setup.allowBrowserLocalBuild, false);
      const shown = await readSettings(page);
      assert.equal(shown.detail, UPDATING);
      assert.equal(shown.progress, UPDATING);
      assert.equal((await counts(page)).setup, 1);
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current"),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const done = await readSettings(page);
      assertControls(done, true);
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("selecting a model starts an update when the new status needs one", async () => {
    const { context, page, errors, entry } = await openSettings(browser, {
      modelKey: MODEL_330,
      holdEntry: true,
    });
    try {
      const select = page.locator("select.settings-select");
      await select.waitFor();
      assert.equal(await select.inputValue(), MODEL_330);
      await select.selectOption(MODEL_160);
      const next = await waitCall(page, { type: "status", after: entry.index + 1 });
      assert.equal(next.modelKey, MODEL_160);
      await release(page, next.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_160,
        }),
      });
      const started = await nextCall(page, next.index + 1, 2000);
      assert.equal(started && started.type, "setup");
      const setup = await waitCall(page, { type: "setup" });
      assert.equal(setup.allowBrowserLocalBuild, false);
      assert.equal(setup.modelKey, MODEL_160);
      await release(page, entry.index, {
        value: statusValue("needs-update", "old refresh", "stale", "stale", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).setup, 1);
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_160,
        }),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.selectValue, MODEL_160);
      assert.equal(done.stored, MODEL_160);
      assertControls(done, true);
      assert.equal((await counts(page)).setup, 1);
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
      await page.waitForTimeout(400);
      const still = await readSettings(page);
      assert.equal(still.detail, "Downloading model and preparing the embedding index.");
      assert.equal(still.selectValue, MODEL_330);
      assert.equal(still.stored, MODEL_330);
      assertControls(still, false);
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.detail, "setup finished");
      assert.equal(done.selectValue, MODEL_330);
      assert.equal(done.stored, MODEL_330);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("vlacku search waits for its own pack and searches again", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      await runHeldUpdate(page, "vlacku-en");
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("cukta search waits for its own pack and searches again", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/cukta/search?q=${encodeURIComponent(CUKTA_QUERY)}`,
    );
    try {
      await runHeldUpdate(page, "cukta-cll");
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a setup that finishes before the stale vlacku reply still retries once", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      await runHeldUpdate(page, "vlacku-en", { beatReply: true });
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a setup that finishes before the stale cukta reply still retries once", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/cukta/search?q=${encodeURIComponent(CUKTA_QUERY)}`,
    );
    try {
      await runHeldUpdate(page, "cukta-cll", { beatReply: true });
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("changing the dictionary query to at least retries that query once", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      assert.equal(first.query, VLACKU_QUERY);
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status" });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale"),
      });
      const setup = await waitCall(page, { type: "setup" });
      assert.equal(setup.allowBrowserLocalBuild, false);
      await page.getByText(UPDATING, { exact: true }).waitFor();
      await page.getByRole("searchbox", { name: "Dictionary query" }).fill("at least");
      const second = await waitCall(page, { type: "search", after: first.index + 1 });
      assert.equal(second.query, "at least");
      assert.equal((await counts(page)).setup, 1);
      await release(page, second.index, { value: staleValue("vlacku-en") });
      // Do not answer status before the setup finishes.
      // A drained status hid the second setup.
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "stale"),
      });
      await releaseUnansweredStatuses(
        page,
        statusValue("needs-update", "still old", "stale", "stale"),
      );
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).setup, 1);
      const retry = await waitCall(page, { type: "search", after: second.index + 1 });
      assert.equal(retry.query, "at least");
      const changed = await searchIdentity(page, second.index, retry.index);
      assert.equal(changed.query, true);
      assert.equal(changed.limit, true);
      assert.equal(changed.kinds, true);
      assert.equal(changed.eligibility, true);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      const seen = await counts(page);
      assert.equal(seen.search, 3);
      assert.equal(seen.setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("leaving a search does not retry it or start a second setup", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status" });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale"),
      });
      const setup = await waitCall(page, { type: "setup" });
      await page.getByText(UPDATING, { exact: true }).waitFor();
      const before = await counts(page);
      await leaveForSettings(page);
      const settings = await readSettings(page);
      assert.equal(settings.detail, UPDATING);
      assertControls(settings, false);
      const stayed = await counts(page);
      assert.equal(stayed.setup, before.setup);
      assert.equal(stayed.search, before.search);
      assert.equal(stayed.total >= before.total, true);
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "stale"),
      });
      await page.waitForTimeout(500);
      const after = await counts(page);
      assert.equal(after.setup, 1);
      assert.equal(after.search, 1);
      const done = await readSettings(page);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("an automatic setup that leaves the dictionary stale does not search again", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status" });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale"),
      });
      const setup = await waitCall(page, { type: "setup" });
      assert.equal(setup.allowBrowserLocalBuild, false);
      await release(page, setup.index, {
        value: statusValue("needs-update", "dictionary still old", "stale", "verified-current"),
      });
      await page.getByText(staleMessage("vlacku-en"), { exact: true }).waitFor();
      await releaseUnansweredStatuses(page, statusValue("needs-update", "poll", "stale", "verified-current"));
      await page.waitForTimeout(400);
      await activitySettled(page);
      const seen = await counts(page);
      assert.equal(seen.setup, 1);
      assert.equal(seen.search, 1);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a browser without WebGPU searches with the small model", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
      null,
      { webgpu: false },
    );
    try {
      const first = await waitCall(page, { type: "search" });
      assert.equal(first.modelKey, MODEL_80);
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status" });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_330,
          effectiveModelKey: MODEL_80,
        }),
      });
      const setup = await waitCall(page, { type: "setup" });
      assert.equal(setup.allowBrowserLocalBuild, false);
      assert.equal(setup.modelKey, MODEL_80);
      await release(page, setup.index, {
        value: statusValue("needs-update", "dictionary still old", "stale", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_330,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText(staleMessage("vlacku-en"), { exact: true }).waitFor();
      await releaseUnansweredStatuses(
        page,
        statusValue("needs-update", "poll", "stale", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_330,
          effectiveModelKey: MODEL_80,
        }),
      );
      await page.waitForTimeout(400);
      const seen = await counts(page);
      assert.equal(seen.search, 1);
      assert.equal(seen.setup, 1);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a browser-local stale status does not start setup", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status" });
      await release(page, status.index, {
        value: statusValue("needs-update", "local stale", "stale", "verified-current", {
          source: "browser",
        }),
      });
      await page.getByText(staleMessage("vlacku-en"), { exact: true }).waitFor();
      await releaseUnansweredStatuses(page, statusValue("needs-update", "poll", "stale", "verified-current", {
        source: "browser",
      }));
      await page.waitForTimeout(400);
      await activitySettled(page);
      const seen = await counts(page);
      assert.equal(seen.setup, 0);
      assert.equal(seen.search, 1);
      assert.equal(seen.status, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("the second stale search is final", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status" });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale"),
      });
      const setup = await waitCall(page, { type: "setup" });
      await release(page, setup.index, {
        value: statusValue("ready", "setup finished", "verified-current", "verified-current"),
      });
      const retry = await waitCall(page, { type: "search", after: first.index + 1 });
      const identity = await searchIdentity(page, first.index, retry.index);
      assert.equal(identity.eligibility, true);
      assert.equal(identity.query, true);
      await release(page, retry.index, { value: staleValue("vlacku-en") });
      await page.getByText(staleMessage("vlacku-en"), { exact: true }).waitFor();
      await releaseUnansweredStatuses(page, statusValue("ready", "poll", "verified-current", "verified-current"));
      await page.waitForTimeout(400);
      await activitySettled(page);
      const seen = await counts(page);
      assert.equal(seen.setup, 1);
      assert.equal(seen.search, 2);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("no pack shows the download message and does not start setup", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      await release(page, first.index, {
        value: { hits: [], message: DOWNLOAD_MESSAGE },
      });
      await page.getByText(DOWNLOAD_MESSAGE, { exact: false }).waitFor();
      await page.waitForTimeout(400);
      await activitySettled(page);
      const seen = await counts(page);
      assert.equal(seen.setup, 0);
      assert.equal(seen.status, 0);
      assert.equal(seen.search, 1);
      const message = await messageState(page, "dictionary-empty");
      assert.equal(message.text, DOWNLOAD_MESSAGE);
      assert.equal(message.links, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a usable dictionary does not wait for the CLL pack", async () => {
    const { context, page, errors } = await openApp(
      browser,
      `/vlacku?mode=smuni&q=${encodeURIComponent(VLACKU_QUERY)}`,
    );
    try {
      const first = await waitCall(page, { type: "search" });
      await release(page, first.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      await page.waitForTimeout(400);
      await activitySettled(page);
      const seen = await counts(page);
      assert.equal(seen.setup, 0);
      assert.equal(seen.status, 0);
      assert.equal(seen.search, 1);
      assert.match(await page.locator(".dictionary-results .result-card").first().innerText(), /100%/);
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
        assert.equal(setup.allowBrowserLocalBuild, true);
        const busy = await readSettings(page);
        assert.equal(busy.progress, "Embedding setup");
        assertControls(busy, false);
        await release(page, setup.index, {
          value: statusValue("ready", "setup finished", dictionary, cll),
        });
        await page.getByText(sentence, { exact: true }).waitFor();
        const done = await readSettings(page);
        assert.equal(done.detail, sentence);
        assert.equal(done.detail.includes("setup finished"), false);
        assertControls(done, true);
        after = setup.index + 1;
      }
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("an interrupted download keeps the dictionary sentence and the worker error", async () => {
    const { context, page, errors } = await openSettings(browser);
    try {
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup" });
      await release(page, setup.index, { error: "interrupted download" });
      const follow = await waitCall(page, { type: "status", after: setup.index + 1 });
      if (follow.setupActive === true) {
        await release(page, follow.index, {
          value: statusValue("downloading", "poll", "downloading", "downloading", {
            progress: { kind: "setup", label: "Embedding setup", loaded: 1, total: 2, percent: 40 },
          }),
        });
      }
      const status = follow.setupActive === true
        ? await waitCall(page, { type: "status", after: follow.index + 1, setupActive: false })
        : follow;
      await release(page, status.index, {
        value: statusValue("error", "old detail", "verified-current", "absent"),
      });
      const sentence = `${DICTIONARY_READY} interrupted download`;
      await page.getByText(sentence, { exact: true }).waitFor();
      const done = await readSettings(page);
      assert.equal(done.detail, sentence);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("an update started in settings finishes after Back", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("not-installed", "initial status", "absent", "absent", { webGpuAvailable: true }),
      });
      await page.getByText("initial status", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Update", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.allowBrowserLocalBuild, true);
      await goBackToSearch(page, "Dictionary query");
      const backSearch = await waitCall(page, { type: "search", after: 1, timeout: SHORT });
      assert.equal(backSearch.query, VLACKU_QUERY);
      assert.equal(backSearch.modelKey, MODEL_330);
      await release(page, backSearch.index, { value: staleValue("vlacku-en") });
      await page.getByText(UPDATING, { exact: true }).waitFor({ timeout: SHORT });
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      const retry = await waitCall(page, { type: "search", after: backSearch.index + 1, timeout: SHORT });
      const identity = await searchIdentity(page, backSearch.index, retry.index);
      assert.equal(identity.query, true);
      assert.equal(identity.limit, true);
      assert.equal(identity.kinds, true);
      assert.equal(identity.eligibility, true);
      assert.equal(retry.modelKey, MODEL_330);
      await sentenceGone(page, UPDATING);
      await sentenceGone(page, CHECKING);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      await releaseUnansweredStatuses(page, readyValue("verified-current", "verified-current"));
      await leaveForSettings(page);
      const done = await readSettings(page);
      assertControls(done, true);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("settings stays busy until an away update finishes", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("not-installed", "initial status", "absent", "absent", { webGpuAvailable: true }),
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

  await t.test("a model change in settings finishes its update after Back", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("not-installed", "initial status", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.locator("select.settings-select").selectOption(MODEL_160);
      const refresh = await waitCall(page, { type: "status", after: entry.index + 1, timeout: SHORT });
      assert.equal(refresh.modelKey, MODEL_160);
      await release(page, refresh.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_160,
        }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.allowBrowserLocalBuild, false);
      assert.equal(setup.modelKey, MODEL_160);
      await goBackToSearch(page, "Dictionary query");
      const backSearch = await waitCall(page, { type: "search", after: 1, timeout: SHORT });
      await release(page, backSearch.index, { value: staleValue("vlacku-en") });
      await release(page, setup.index, {
        value: readyValue("verified-current", "verified-current", { selectedModelKey: MODEL_160 }),
      });
      const retry = await waitCall(page, { type: "search", after: backSearch.index + 1, timeout: SHORT });
      assert.equal(retry.modelKey, MODEL_160);
      const identity = await searchIdentity(page, backSearch.index, retry.index);
      assert.equal(identity.corpusId, true);
      assert.equal(identity.query, true);
      assert.equal(identity.limit, true);
      assert.equal(identity.kinds, true);
      assert.equal(identity.eligibility, true);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      await releaseUnansweredStatuses(page, readyValue("verified-current", "verified-current", { selectedModelKey: MODEL_160 }));
      await leaveForSettings(page);
      const done = await readSettings(page);
      assertControls(done, true);
      assert.equal(done.selectValue, MODEL_160);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("an update opened with settings finishes after Back", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.allowBrowserLocalBuild, false);
      await goBackToSearch(page, "Dictionary query");
      const backSearch = await waitCall(page, { type: "search", after: 1, timeout: SHORT });
      await release(page, backSearch.index, { value: staleValue("vlacku-en") });
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      const retry = await waitCall(page, { type: "search", after: backSearch.index + 1, timeout: SHORT });
      assert.equal(retry.modelKey, MODEL_330);
      const identity = await searchIdentity(page, backSearch.index, retry.index);
      assert.equal(identity.corpusId, true);
      assert.equal(identity.query, true);
      assert.equal(identity.limit, true);
      assert.equal(identity.kinds, true);
      assert.equal(identity.eligibility, true);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      await releaseUnansweredStatuses(page, readyValue("verified-current", "verified-current"));
      await leaveForSettings(page);
      assertControls(await readSettings(page), true);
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
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("ready", "initial status", "verified-current", "verified-current", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.getByText("initial status", { exact: true }).waitFor();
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
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await leaveForSettings(page);
      const again = await waitCall(page, { type: "status", after: remove.index + 1, timeout: SHORT });
      const shown = await readSettings(page);
      assertControls(shown, true);
      await release(page, again.index, {
        value: statusValue("not-installed", "after removal", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.getByText("after removal", { exact: true }).waitFor();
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
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("ready", "initial status", "verified-current", "verified-current", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.locator("select.settings-select").selectOption(MODEL_160);
      const refresh = await waitCall(page, { type: "status", after: entry.index + 1, timeout: SHORT });
      await goBackToSearch(page, "Dictionary query");
      await release(page, refresh.index, {
        value: statusValue("not-installed", "160 selected", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_160,
        }),
      });
      await leaveForSettings(page);
      const again = await waitCall(page, { type: "status", after: refresh.index + 1, timeout: SHORT });
      const shown = await readSettings(page);
      assertControls(shown, true);
      assert.equal(shown.selectValue, MODEL_160);
      await release(page, again.index, {
        value: statusValue("not-installed", "reentry", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_160,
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
      await page.waitForTimeout(400);
      assert.equal(await page.getByRole("dialog").count(), 0);
      assert.equal((await counts(page)).total, 0);
      await page.evaluate(() => window.__embReleaseAdapter(null));
      const refresh = await waitCall(page, { type: "status", timeout: SHORT });
      assert.equal(refresh.modelKey, MODEL_80);
      await release(page, refresh.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
          effectiveModelKey: MODEL_80,
        }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.allowBrowserLocalBuild, false);
      assert.equal(setup.modelKey, MODEL_80);
      assert.equal((await counts(page)).setup, 1);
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
        value: statusValue("ready", "small model", "verified-current", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("small model", { exact: true }).waitFor();
      assert.equal(await page.getByRole("dialog").count(), 0);
      const shown = await readSettings(page);
      assert.equal(shown.status, "ready");
      assert.equal(shown.detail, "small model");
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
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("removed", { exact: true }).waitFor();
      const removed = await readSettings(page);
      assert.equal(removed.status, "not-installed");
      assert.equal(removed.detail, "removed");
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
        value: statusValue("ready", "fallback status", "verified-current", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_330,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("fallback status", { exact: true }).waitFor();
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
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("removed", { exact: true }).waitFor();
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
        value: statusValue("ready", "fallback status", "verified-current", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_160,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("fallback status", { exact: true }).waitFor();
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
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_80,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("removed", { exact: true }).waitFor();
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
        value: statusValue("ready", "setup finished", "verified-current", "verified-current", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_330,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("setup finished", { exact: true }).waitFor();
      const named = await readSettings(page);
      assert.equal(named.selectValue, MODEL_80);
      assert.equal(named.stored, MODEL_80);
      await page.waitForTimeout(500);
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
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: false,
          selectedModelKey: MODEL_80,
          effectiveModelKey: MODEL_80,
        }),
      });
      await page.getByText("removed", { exact: true }).waitFor();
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
      await leaveForSettings(page);
      const refresh = await waitCall(page, { type: "status", timeout: SHORT });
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
        value: statusValue("needs-update", "packs are old", "stale", "stale", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await release(page, remove.index, {
        value: statusValue("not-installed", "removed", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).setup, 0);
      const beforeReturn = await page.evaluate(() => window.__emb.calls.length);
      await leaveForSettings(page);
      const again = await waitCall(page, { type: "status", after: beforeReturn, timeout: SHORT });
      const shown = await readSettings(page);
      assertControls(shown, true);
      await release(page, again.index, {
        value: statusValue("not-installed", "after removal", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await page.getByText("after removal", { exact: true }).waitFor();
      assert.equal((await counts(page)).remove, 1);
      assert.equal((await counts(page)).setup, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("another tab cannot change the model of an open update", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      assert.equal(first.modelKey, MODEL_330);
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.modelKey, MODEL_330);
      const other = await context.newPage();
      other.setDefaultTimeout(SHORT);
      await other.goto(new URL("/settings", baseUrl).href, { waitUntil: "domcontentloaded" });
      const otherEntry = await waitCall(other, { type: "status", timeout: SHORT });
      await release(other, otherEntry.index, {
        value: statusValue("not-installed", "other", "absent", "absent", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
        }),
      });
      await other.locator("select.settings-select").selectOption(MODEL_160);
      await page.waitForFunction((key) => localStorage.getItem("jbotci.embedding-model.v1") === key, MODEL_160);
      await page.getByRole("searchbox", { name: "Dictionary query" }).fill("at least");
      const edited = await waitCall(page, { type: "search", after: first.index + 1, timeout: SHORT });
      assert.equal(edited.query, "at least");
      assert.equal(edited.modelKey, MODEL_330);
      await release(page, edited.index, { value: staleValue("vlacku-en") });
      const poll = await waitCall(page, { type: "status", after: setup.index + 1, setupActive: true, timeout: SHORT });
      await release(page, poll.index, {
        value: statusValue("preparing", "half", "verified-current", "stale", {
          webGpuAvailable: true,
          selectedModelKey: MODEL_330,
          progress: { kind: "setup", label: UPDATING, loaded: 1, total: 2, percent: 50 },
        }),
      });
      const retry = await waitCall(page, { type: "search", after: edited.index + 1, timeout: SHORT });
      assert.equal(retry.query, "at least");
      assert.equal(retry.modelKey, MODEL_330);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      const keys = await page.evaluate(() => window.__emb.calls.map((call) => call.modelKey));
      assert.equal(keys.includes(MODEL_160), false);
      assert.equal((await counts(page)).setup, 1);
      const searches = await page.evaluate(() => window.__emb.calls.filter((call) => call.type === "search").map((call) => call.query));
      assert.deepEqual(searches, [VLACKU_QUERY, "at least", "at least"]);
      assert.deepEqual(errors, []);
      await other.close();
    } finally {
      await context.close();
    }
  });

  await t.test("a download joined from the dictionary retries when the pack arrives", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("not-installed", "initial status", "absent", "absent", { webGpuAvailable: true }),
      });
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      await goBackToSearch(page, "Dictionary query");
      const backSearch = await waitCall(page, { type: "search", after: 1, timeout: SHORT });
      await release(page, backSearch.index, { value: noPackValue() });
      await page.getByText(UPDATING, { exact: true }).waitFor({ timeout: SHORT });
      assert.equal(await page.getByText(DOWNLOAD_MESSAGE).count(), 0);
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      const retry = await waitCall(page, { type: "search", after: backSearch.index + 1, timeout: SHORT });
      const identity = await searchIdentity(page, backSearch.index, retry.index);
      assert.equal(identity.query, true);
      await sentenceGone(page, UPDATING);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a finished download is still joined by a late missing-pack reply", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      await waitCall(page, { type: "search", timeout: SHORT });
      await leaveForSettings(page);
      const entry = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, entry.index, {
        value: statusValue("not-installed", "initial status", "absent", "absent", { webGpuAvailable: true }),
      });
      await page.getByRole("button", { name: "Download", exact: true }).click();
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      await goBackToSearch(page, "Dictionary query");
      const backSearch = await waitCall(page, { type: "search", after: 1, timeout: SHORT });
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      await release(page, backSearch.index, { value: noPackValue() });
      const retry = await waitCall(page, { type: "search", after: backSearch.index + 1, timeout: SHORT });
      assert.equal(retry.modelKey, MODEL_330);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      assert.equal(await page.getByText(DOWNLOAD_MESSAGE).count(), 0);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a missing pack without a setup keeps the download link", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await release(page, first.index, { value: noPackValue() });
      await page.getByText(DOWNLOAD_MESSAGE, { exact: false }).waitFor();
      await page.waitForTimeout(400);
      const message = await messageState(page, "dictionary-empty");
      assert.equal(message.links, 1);
      assert.equal((await counts(page)).search, 1);
      assert.equal((await counts(page)).setup, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a verified dictionary retries before setup ends", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      const poll = await waitCall(page, { type: "status", after: setup.index + 1, setupActive: true, timeout: SHORT });
      await release(page, poll.index, {
        value: statusValue("preparing", "dictionary ready", "verified-current", "stale", {
          webGpuAvailable: true,
          progress: { kind: "setup", label: UPDATING, loaded: 1, total: 2, percent: 50 },
        }),
      });
      const retry = await waitCall(page, { type: "search", after: first.index + 1, timeout: SHORT });
      assert.equal((await counts(page)).setup, 1);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      await leaveForSettings(page);
      const busy = await readSettings(page);
      assertControls(busy, false);
      await release(page, setup.index, {
        value: statusValue("error", "cll failed", "verified-current", "stale", { webGpuAvailable: true }),
      });
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).search, 2);
      const late = await waitCall(page, { type: "status", after: poll.index + 1, timeout: SHORT }).catch(() => null);
      if (late) {
        await release(page, late.index, {
          value: statusValue("preparing", "late", "verified-current", "stale", { webGpuAvailable: true }),
        });
      }
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).search, 2);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a verified CLL pack retries before setup ends", async () => {
    const { context, page, errors } = await openApp(browser, CLL_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      assert.equal(first.corpusId, "cukta-cll");
      await release(page, first.index, { value: staleValue("cukta-cll") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      const poll = await waitCall(page, { type: "status", after: setup.index + 1, setupActive: true, timeout: SHORT });
      await release(page, poll.index, {
        value: statusValue("preparing", "cll ready", "stale", "verified-current", {
          webGpuAvailable: true,
          progress: { kind: "setup", label: UPDATING, loaded: 1, total: 2, percent: 50 },
        }),
      });
      const retry = await waitCall(page, { type: "search", after: first.index + 1, timeout: SHORT });
      assert.equal(retry.corpusId, "cukta-cll");
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".cll-search-result-card.result-card").first().waitFor();
      assert.equal(await page.evaluate((index) => window.__emb.released[index] !== true, setup.index), true);
      await leaveForSettings(page);
      assertControls(await readSettings(page), false);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("leaving a joined search cancels only that search", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      await page.getByText(UPDATING, { exact: true }).waitFor({ timeout: SHORT });
      await page.getByRole("link", { name: "gentufa", exact: true }).click();
      await page.locator(".spa-gentufa-page").waitFor({ timeout: SHORT });
      await page.waitForTimeout(500);
      assert.equal((await counts(page)).search, 1);
      assert.equal((await counts(page)).setup, 1);
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).search, 1);
      await leaveForSettings(page);
      const done = await readSettings(page);
      assertControls(done, true);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a peer failure does not retry the waiting search", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      const poll = await waitCall(page, { type: "status", after: setup.index + 1, setupActive: true, timeout: SHORT });
      await release(page, poll.index, {
        value: statusValue("preparing", "cll only", "stale", "verified-current", { webGpuAvailable: true }),
      });
      await release(page, setup.index, {
        value: statusValue("needs-update", "dictionary still old", "stale", "verified-current", { webGpuAvailable: true }),
      });
      await page.getByText(staleMessage("vlacku-en"), { exact: true }).waitFor({ timeout: SHORT });
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).search, 1);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("a fatal setup failure leaves Settings idle and fails the waiting search once", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      assert.equal(setup.allowBrowserLocalBuild, false);
      await page.getByText(UPDATING, { exact: true }).waitFor({ timeout: SHORT });
      const poll = await waitCall(page, {
        type: "status",
        after: setup.index + 1,
        setupActive: true,
        timeout: SHORT,
      });
      await release(page, poll.index, {
        value: statusValue("preparing", "still old", "stale", "stale", { webGpuAvailable: true }),
      });
      await release(page, setup.index, { error: "runtime trap", fatal: true });
      await page.getByText(staleMessage("vlacku-en"), { exact: true }).waitFor({ timeout: SHORT });
      await page.waitForTimeout(400);
      assert.equal((await counts(page)).search, 1);
      assert.equal((await counts(page)).setup, 1);
      await leaveForSettings(page);
      const failed = await readSettings(page);
      assert.equal(failed.status, "error");
      assert.equal(failed.detail, "runtime trap");
      assertControls(failed, true);
      await page.waitForTimeout(400);
      const after = await readSettings(page);
      assert.equal(after.detail, "runtime trap");
      assert.equal(after.status, "error");
      assertControls(after, true);
      assert.equal((await counts(page)).search, 1);
      assert.equal((await counts(page)).setup, 1);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("checking goes away when the packs are already current", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await page.getByText(CHECKING, { exact: true }).waitFor({ timeout: SHORT });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, { value: readyValue("verified-current", "verified-current") });
      await sentenceGone(page, CHECKING);
      await sentenceGone(page, UPDATING);
      assert.equal((await counts(page)).search, 1);
      await release(page, first.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      assert.equal((await counts(page)).setup, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });

  await t.test("updating goes away when the retry search starts", async () => {
    const { context, page, errors } = await openApp(browser, DICTIONARY_PATH, MODEL_330);
    try {
      const first = await waitCall(page, { type: "search", timeout: SHORT });
      await release(page, first.index, { value: staleValue("vlacku-en") });
      const status = await waitCall(page, { type: "status", timeout: SHORT });
      await release(page, status.index, {
        value: statusValue("needs-update", "packs are old", "stale", "stale", { webGpuAvailable: true }),
      });
      const setup = await waitCall(page, { type: "setup", timeout: SHORT });
      await page.getByText(UPDATING, { exact: true }).waitFor({ timeout: SHORT });
      await release(page, setup.index, { value: readyValue("verified-current", "verified-current") });
      const retry = await waitCall(page, { type: "search", after: first.index + 1, timeout: SHORT });
      await sentenceGone(page, UPDATING);
      await sentenceGone(page, CHECKING);
      await release(page, retry.index, { value: hitsValue() });
      await page.locator(".dictionary-results .result-card").first().waitFor();
      assert.equal((await counts(page)).search, 2);
      assert.equal((await counts(page)).setup, 1);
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
      await page.goto(new URL("/cukta/section/3.1", baseUrl).href, { waitUntil: "domcontentloaded" });
      await page.getByText("3.1. Orthography").waitFor({ timeout: SHORT });
      assert.equal((await counts(page)).total, 0);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  });
});
