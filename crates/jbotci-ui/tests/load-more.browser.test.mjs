// Browser tests for Load more: the results on screen must stay on screen.
//
// A recorder runs from before the click. It watches every animation frame
// and every MutationObserver batch, and it fails if an old card or row is
// removed or hidden, if the button is replaced, or if the pane scrolls by
// itself. A matching final screenshot cannot prove any of this.
//
// Serve a debug web build and set JBOTCI_TEST_URL to the root of the
// application, with the base path if it has one. Install playwright-core,
// or set JBOTCI_PLAYWRIGHT_MODULE to its module path. Set
// JBOTCI_TEST_BROWSER (chromium, firefox or webkit) and, if needed,
// JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { fileError, noPackValue, staleValue, statusValue } from "./embedding-replies.mjs";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const WAIT = { timeout: 120000 };
const APP_PANE = '[data-app-scroll="main"]';
const BOOK_PANE = '[data-cukta-scroll="main"]';
const GIMFIHI_START =
  "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat";

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE
      ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE }
      : {}),
  });
}

const COUNTING_WORKER_CLIENT = `
import * as original from "./worker-client.js?original";
export const jbotciWorkerClientAssetPin = original.jbotciWorkerClientAssetPin;
export function createWorkerClient(options) {
  const client = original.createWorkerClient(options);
  return {
    ...client,
    request(channel, payload) {
      if (options.label === "compute") globalThis.__compute?.requests.push(JSON.parse(payload).type);
      return client.request(channel, payload);
    },
  };
}
`;

// Holds or fails compute replies, as in cukta-first-open.browser.test.mjs.
const CONTROL_COMPUTE_REPLIES = () => {
  const NativeWorker = window.Worker;
  const compute = {
    mode: sessionStorage.getItem("hold-jvozba-reply") ? "hold" : "pass",
    error: null,
    held: [],
    delivered: 0,
    ended: [], posts: [], workers: 0,
    requests: [],
  };
  compute.flush = (error) => {
    if (compute.held.length !== 1) throw Error("expected one held page");
    compute.release(compute.held[0].id, error);
  };
  compute.release = (id, error) => {
    const index = compute.held.findIndex(reply => reply.id === id);
    if (index < 0) throw Error("unknown page " + id);
    compute.held.splice(index, 1)[0].settle(error);
  };
  window.__compute = compute;
  window.Worker = class extends NativeWorker {
    constructor(url, options) {
      super(url, options);
      this.number = ++compute.workers;
      this.isCompute = String(url).includes("compute-worker");
      this.waiting = new Map();
      this.recordedEnd = false;
      if (this.isCompute) {
        this.addEventListener("error", event => this.recordEnd(`error: ${event.message || "worker error"}`, true));
        this.addEventListener("messageerror", () => this.recordEnd("messageerror", true));
      }
    }

    recordEnd(way, error = false) {
      // An idle spare can be pruned safely; only lost work or a worker error is a failure.
      if (!this.recordedEnd && (error || this.waiting.size > 0)) {
        compute.ended.push({ worker: this.number, waiting: [...this.waiting.values()], way });
        this.recordedEnd = true;
      }
    }

    terminate() {
      if (this.isCompute) this.recordEnd("terminate");
      return super.terminate();
    }

    postMessage(message, ...rest) {
      if (this.isCompute && message.requestJson) {
        const request = { id: message.id, type: JSON.parse(message.requestJson).type };
        compute.posts.push({ ...request, worker: this.number });
        this.waiting.set(message.id, request);
      }
      try {
        return super.postMessage(message, ...rest);
      } catch (error) {
        if (this.isCompute) this.recordEnd(`postMessage error: ${error}`, true);
        throw error;
      }
    }

    set onmessage(handler) {
      super.onmessage = (event) => {
        if (!this.isCompute) {
          handler(event);
          return;
        }
        if (event.data?.kind === "ready") {
          if (event.data.ok === false) this.recordEnd(`startup error: ${event.data.error}`, true);
          handler(event);
          return;
        }
        if (event.data?.fatal) this.recordEnd(`fatal: ${event.data.error}`, true);
        const settle = (lateError) => {
          this.waiting.delete(event.data.id);
          compute.delivered += 1;
          const error = lateError ?? (compute.mode === "fail" ? compute.error : null);
          if (error) handler({ data: { id: event.data.id, ok: false, error } });
          else handler(event);
        };
        if (compute.mode === "hold") compute.held.push({ id: event.data.id, settle });
        else settle();
      };
    }
  };
};


// Answers the embedding worker's searches in place, with fixed hits, as
// the embedding worker tests do. WebGPU is present, so the app picks its
// model without any setup.
const INSTALL_EMBEDDING = () => {
  try {
    Object.defineProperty(navigator, "gpu", {
      configurable: true,
      get: () => ({
        requestAdapter: () =>
          Promise.resolve({ features: { has: (name) => name === "shader-f16" } }),
      }),
    });
  } catch {
    // A locked navigator.gpu must not stop the page.
  }
  const post = Worker.prototype.postMessage;
  const state = { calls: [], held: new Map() };
  window.__emb = state;
  Worker.prototype.postMessage = function interceptEmbeddingWorker(msg, ...rest) {
    const payload = msg && msg.payload;
    if (!payload || !payload.modelCatalog || !["search", "status", "remove", "setup"].includes(msg.type)) {
      return post.call(this, msg, ...rest);
    }
    state.calls.push({
      modelKey: payload.modelKey,
      id: msg.id,
      type: msg.type,
      corpusId: payload.corpusId ?? null,
      query: payload.query ?? null,
      limit: payload.limit ?? null,
    });
    state.held.set(msg.id, this);
  };
};

async function openMeaning(browser, path) {
  const context = await browser.newContext({
    viewport: { width: 980, height: 560 },
    serviceWorkers: "block",
  });
  await context.route(/\/worker-client\.js$/, route =>
    route.fulfill({ contentType: "text/javascript", body: COUNTING_WORKER_CLIENT }));
  await context.addInitScript(CONTROL_COMPUTE_REPLIES);
  await context.addInitScript(INSTALL_EMBEDDING);
  const page = await context.newPage();
  await page.goto(new URL(`${basePath}${path}`, appUrl).href, WAIT);
  return { context, page };
}

function hitList(count) {
  return Array.from({ length: count }, (_, id) => ({ id, score: 1 }));
}

async function waitSearch(page, index) {
  await page.waitForFunction(
    (index) => window.__emb.calls.length > index,
    index,
    WAIT,
  );
  return page.evaluate((index) => window.__emb.calls[index], index);
}

async function releaseSearch(page, index, spec) {
  await page.evaluate(
    ({ index, spec }) => {
      const call = window.__emb.calls[index];
      const worker = window.__emb.held.get(call.id);
      window.__emb.held.delete(call.id);
      if (!call || !worker) throw new Error(`missing held search ${index}`);
      const data = spec.error
        ? { id: call.id, ok: false, retryWithWasm: false, error: spec.error }
        : {
            id: call.id,
            ok: true,
            value: call.type === "search" ? (spec.value.error ? spec.value : { voteFilterProbe: null, ...spec.value }) : {
              ...spec.value,
              selectedModelKey: call.modelKey,
              effectiveModelKey: spec.value.effectiveModelKey ?? call.modelKey,
            },
          };
      worker.dispatchEvent(new MessageEvent("message", { data }));
    },
    { index, spec },
  );
}

async function computeRequests(page, type) {
  return page.evaluate(
    (type) => window.__compute.requests.filter((request) => request === type).length,
    type,
  );
}

async function searchCount(page) {
  return page.evaluate(() => window.__emb.calls.length);
}

// The recorder itself. It keeps direct references to the old cards or rows
// and to the button, then checks them on every frame and mutation batch.
const START_RECORDER = ({ cardSelector, paneSelector }) => {
  const cards = [...document.querySelectorAll(cardSelector)];
  const button = document.querySelector("button.load-more-link");
  const pane = document.querySelector(paneSelector);
  const record = {
    cards,
    button,
    pane,
    scrollTop: pane ? pane.scrollTop : window.scrollY,
    violations: [],
    frames: 0,
    counts: [cards.length],
    dispatches: window.__compute.requests.length,
    ended: window.__compute.ended.length,
  };
  const top = card => card.getBoundingClientRect().top + (pane ? pane.scrollTop : window.scrollY);
  const positions = cards.map(top);
  const nodes = new Set(cards);
  for (const card of cards) {
    const walker = document.createTreeWalker(card, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) nodes.add(walker.currentNode);
  }
  const mark = document.querySelector("mark.page-find-hit.is-active");
  const check = (where) => {
    if (record.violations.length) return;
    if (mark && (!mark.matches(".is-active") || !mark.isConnected))
      record.violations.push("lost active mark");
    if (record.selection && window.getSelection().toString() !== record.selection)
      record.violations.push("lost selection");
    record.frames += 1;
    const count = document.querySelectorAll(cardSelector).length;
    if (record.counts.at(-1) !== count) record.counts.push(count);
    if (record.counts.length > 2 || count < cards.length) record.violations.push("counts " + record.counts);
    if (window.__compute.ended.length !== record.ended)
      record.violations.push("worker ended: " + JSON.stringify(window.__compute.ended.slice(record.ended)));
    for (const [index, card] of cards.entries()) {
      if (!card.getClientRects().length || getComputedStyle(card).visibility !== "visible" ||
          Math.abs(top(card) - positions[index]) > 0.5)
        record.violations.push(where + ": hidden or moved row " + index);
      if (!card.isConnected) {
        record.violations.push(`${where}: old result ${index} was removed`);
      }
    }
    if (button && !button.isConnected && !(record.last && count === record.last)) {
      record.violations.push(`${where}: the Load more button was removed`);
    }
    const now = pane ? pane.scrollTop : window.scrollY;
    if (record.expectedScroll === undefined && now !== record.scrollTop) {
      record.violations.push(`${where}: scroll moved from ${record.scrollTop} to ${now}`);
    }
    if (record.expectedScroll !== undefined) record.scrollTop = now;
  };
  record.check = check;
  const observer = new MutationObserver(changes => {
    for (const change of changes) {
      if (change.type === "characterData" && nodes.has(change.target) &&
          change.oldValue !== change.target.data) record.violations.push("changed text");
      for (const removed of change.removedNodes)
        if ((removed.contains(button) && !record.last) || [...nodes].some(node => removed.contains(node)))
          record.violations.push("removed subtree");
    }
    check("mutation");
  });
  observer.observe(document.body, { childList: true, subtree: true, attributes: true, characterDataOldValue: true });
  record.observer = observer;
  const loop = () => {
    check("frame");
    record.raf = requestAnimationFrame(loop);
  };
  record.raf = requestAnimationFrame(loop);
  window.__loadMore = record;
  return { count: cards.length, scrollTop: record.scrollTop };
};

async function open(browser, path) {
  const context = await browser.newContext({
    viewport: { width: 980, height: 560 },
    serviceWorkers: "block",
  });
  await context.route(/\/worker-client\.js$/, route =>
    route.fulfill({ contentType: "text/javascript", body: COUNTING_WORKER_CLIENT }));
  await context.addInitScript(CONTROL_COMPUTE_REPLIES);
  const page = await context.newPage();
  await page.goto(new URL(`${basePath}${path}`, appUrl).href, WAIT);
  return { context, page };
}

async function startRecorder(page, cardSelector, paneSelector) {
  await page.evaluate(START_RECORDER, { cardSelector, paneSelector });
}

async function recorderViolations(page) {
  await page.waitForTimeout(1050);
  return page.evaluate(() => {
    const record = window.__loadMore;

    record.check("final");
    if (record.counts.length === 2 && !record.retried) {
      const dispatched = window.__compute.requests.slice(record.dispatches);
      if (dispatched.length !== 1) record.violations.push("page requests " + dispatched);
    }
    return record.violations;
  });
}

// Put the button on screen before the recorder starts, as the spec's
// setup requires, so the click itself needs no scroll.
async function showButton(page) {
  // A late font can resize the old rows even without a click.
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await page.locator("button.load-more-link").evaluate((button) => {
    button.scrollIntoView({ block: "center" });
  });
  await page.waitForTimeout(250);
}

async function hold(page) {
  await page.evaluate(() => (window.__compute.mode = "hold"));
}

async function answer(page) {
  await page.evaluate(() => {
    window.__compute.mode = "pass";
    window.__compute.flush();
  });
}

async function endedWorkers(page) {
  return page.evaluate(() => window.__compute.ended);
}

for (const action of ["drag", "focus"]) {
  test(`${engine}: jvozba ${action} survives dictionary results arriving`, { skip: !appUrl }, async () => {
    const browser = await launch();
    let context;
    try {
      const opened = await open(browser, "/vlacku/klama");
      context = opened.context;
      const page = opened.page;
      await page.setViewportSize({ width: 1366, height: 850 });
      await page.locator(".dictionary-result-card, .result-card").first().waitFor(WAIT);
      await page.locator("[data-jvozba-toggle='1']").click();
      await page.locator("button.dictionary-headword-link.dictionary-jvozba-highlighted-word", { hasText: /^klama$/ }).first().click();
      await page.locator("button[aria-label='Add rafsi kla from klama']").first().click();
      await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
      await page.evaluate(() => sessionStorage.setItem("hold-jvozba-reply", "1"));
      await page.reload();
      await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      await page.evaluate(() => {
        sessionStorage.removeItem("hold-jvozba-reply");
        window.__writes = 0;
        const set = Storage.prototype.setItem;
        Storage.prototype.setItem = function (key, value) {
          if (key === "jbotci.vlacku.jvozba.items.v1") window.__writes++;
          return set.call(this, key, value);
        };
        window.__dragSource = document.querySelector("[data-jvozba-item-index='0']");
      });
      if (action === "focus") {
        await page.locator("[data-jvozba-item-index='1'] button[aria-label='Move item earlier']").focus();
      } else {
        const first = await page.locator("[data-jvozba-item-index='0'] .dictionary-jvozba-pane-item-row").boundingBox();
        const second = await page.locator("[data-jvozba-item-index='1'] .dictionary-jvozba-pane-item-row").boundingBox();
        await page.mouse.move(first.x + first.width / 2, first.y + first.height / 2);
        await page.mouse.down();
        await page.mouse.move(second.x + second.width / 2, second.y + second.height / 2, { steps: 12 });
        await page.locator("li.is-drop-after[data-jvozba-item-index='1']").waitFor(WAIT);
      }
      await answer(page);
      await page.locator(".dictionary-result-card, .result-card").first().waitFor(WAIT);
      if (action === "focus") {
        assert.equal(await page.locator("[data-jvozba-item-index='1'] button[aria-label='Move item earlier']").evaluate(el => el === document.activeElement), true);
      } else {
        assert.equal(await page.evaluate(() => window.__dragSource.isConnected), true, "the dragged item must stay mounted");
        await page.mouse.up();
        await page.waitForFunction(() => !document.querySelector(".is-dragging, .is-drop-before, .is-drop-after"), null, { timeout: 10000 });
        assert.equal(await page.evaluate(() => window.__writes), 1);
        assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem("jbotci.vlacku.jvozba.items.v1")).map(x => x.value)), ["kla", "klama"]);
      }
    } finally {
      await context?.close();
      await browser.close();
    }
  });
}

test(`${engine}: Load more keeps the dictionary cards on screen`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  try {
    const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
    await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
    assert.equal(await page.locator(".dictionary-results .result-card").count(), 10);
    await hold(page);
    await showButton(page);
    await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
    await page.locator("button.load-more-link").click();
    // A second click and a keyboard activation do nothing while it loads.
    await page.locator("button.load-more-link").click({ force: true });
    await page.locator("button.load-more-link").press("Enter");
    assert.equal(
      await page.locator("button.load-more-link").getAttribute("aria-disabled"),
      "true",
    );
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    await answer(page);
    await page.locator(".dictionary-results .result-card").nth(19).waitFor(WAIT);
    assert.equal(await page.locator(".dictionary-results .result-card").count(), 20);
    assert.deepEqual(await recorderViolations(page), []);
    assert.deepEqual(await endedWorkers(page), []);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: Load more keeps the book cards and the scroll on screen`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(
      browser,
      "/cukta/search?mode=valsi&q=lojban&count=10",
    );
    await page.locator(".cll-search-results .cll-search-result-card").nth(9).waitFor(WAIT);
    await hold(page);
    await showButton(page);
    await startRecorder(page, ".cll-search-results .cll-search-result-card", BOOK_PANE);
    await page.locator("button.load-more-link").click();
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    await answer(page);
    await page.locator(".cll-search-results .cll-search-result-card").nth(19).waitFor(WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: Load more keeps the gimfihi rows on screen`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(browser, GIMFIHI_START);
    await page.locator(".gimfihi-results-table tbody tr").nth(19).waitFor(WAIT);
    await hold(page);
    await showButton(page);
    await startRecorder(page, ".gimfihi-results-table tbody tr", APP_PANE);
    await page.locator("button.load-more-link").click();
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    await answer(page);
    await page.locator(".gimfihi-results-table tbody tr").nth(39).waitFor(WAIT);
    assert.equal(await page.locator(".gimfihi-results-table tbody tr").count(), 40);
    assert.deepEqual(await recorderViolations(page), []);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: a failed Load more keeps the cards and retries in place`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
    await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
    await page.evaluate(() => {
      window.__compute.mode = "fail";
      window.__compute.error = "offline";
    });
    await showButton(page);
    await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
    await page.locator("button.load-more-link").click();
    await page.locator(".load-more-error").waitFor(WAIT);
    assert.match(await page.locator(".load-more-error").innerText(), /offline/);
    assert.equal(await page.locator(".dictionary-results .result-card").count(), 10);
    assert.equal(new URL(page.url()).searchParams.get("count"), "10");
    assert.deepEqual(await recorderViolations(page), []);
    await page.evaluate(() => (window.__compute.mode = "pass"));
    await page.locator("button.load-more-link").click();
    await page.locator(".dictionary-results .result-card").nth(19).waitFor(WAIT);
    assert.equal(await page.locator(".dictionary-results .result-card").count(), 20);
    await context.close();
  } finally {
    await browser.close();
  }
});

async function manualScroll(page, paneSelector, delta) {
  await page.evaluate(
    ({ paneSelector, delta }) => {
      const record = window.__loadMore;
      record.expectedScroll = true;
      document.querySelector(paneSelector).scrollTop += delta;
    },
    { paneSelector, delta },
  );
  await page.waitForTimeout(200);
  await page.evaluate(() => {
    const record = window.__loadMore;
    delete record.expectedScroll;
    record.scrollTop = record.pane ? record.pane.scrollTop : window.scrollY;
  });
}

test(`${engine}: Load more keeps the rafsi and sound cards on screen`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    for (const path of [
      "/vlacku?mode=rafsi&q=*&count=10",
      "/vlacku?mode=sound&q=klama&count=10",
    ]) {
      const { context, page } = await open(browser, path);
      await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 10, path);
      await hold(page);
      await showButton(page);
      await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
      await page.locator("button.load-more-link").click();
      await page.locator("button.load-more-link").click({ force: true });
      await page.locator("button.load-more-link").press("Enter");
      assert.equal(
        await page.locator("button.load-more-link").getAttribute("aria-disabled"),
        "true",
        path,
      );
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      assert.deepEqual(await recorderViolations(page), [], path);
      await answer(page);
      await page.locator(".dictionary-results .result-card").nth(19).waitFor(WAIT);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 20, path);
      assert.deepEqual(await recorderViolations(page), [], path);
      assert.deepEqual(await endedWorkers(page), [], path);
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: a dictionary meaning Load more waits for its search, then sends one page`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // Slow search first, then a slow page.
    {
      const { context, page } = await openMeaning(browser, "/vlacku?mode=smuni&q=test&count=10");
      const first = await waitSearch(page, 0);
      assert.equal(first.limit, 11);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
      const pagesBefore = await computeRequests(page, "vlacku-semantic-page");
      await hold(page);
      await showButton(page);
      await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
      await page.locator("button.load-more-link").click();
      await page.locator("button.load-more-link").click({ force: true });
      await page.locator("button.load-more-link").press("Enter");
      assert.equal(
        await page.locator("button.load-more-link").getAttribute("aria-disabled"),
        "true",
      );
      const expansion = await waitSearch(page, 1);
      assert.equal(expansion.limit, 21);
      // No page request and no ended worker while the search is held.
      assert.equal(await computeRequests(page, "vlacku-semantic-page"), pagesBefore);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 10);
      assert.deepEqual(await recorderViolations(page), []);
      await releaseSearch(page, 1, { value: { hits: hitList(21), message: null } });
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      assert.deepEqual(await recorderViolations(page), []);
      await answer(page);
      await page.locator(".dictionary-results .result-card").nth(19).waitFor(WAIT);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 20);
      assert.deepEqual(await recorderViolations(page), []);
      assert.equal(await searchCount(page), 2);
      assert.equal(await computeRequests(page, "vlacku-semantic-page"), pagesBefore + 1);
      assert.deepEqual(await endedWorkers(page), []);
      await context.close();
    }
    // Slow page first: the search answers at once, the page waits.
    {
      const { context, page } = await openMeaning(browser, "/vlacku?mode=smuni&q=test&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
      await hold(page);
      await showButton(page);
      await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
      await page.locator("button.load-more-link").click();
      const expansion = await waitSearch(page, 1);
      assert.equal(expansion.limit, 21);
      await releaseSearch(page, 1, { value: { hits: hitList(21), message: null } });
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      await page.waitForTimeout(400);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 10);
      assert.deepEqual(await recorderViolations(page), []);
      await answer(page);
      await page.locator(".dictionary-results .result-card").nth(19).waitFor(WAIT);
      assert.deepEqual(await recorderViolations(page), []);
      assert.deepEqual(await endedWorkers(page), []);
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: a book meaning Load more waits for its search, then sends one page`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await openMeaning(browser, "/cukta/search?q=first&count=10");
    const first = await waitSearch(page, 0);
    assert.equal(first.limit, 11);
    await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
    await page.locator(".cll-search-results .cll-search-result-card").nth(9).waitFor(WAIT);
    const pagesBefore = await computeRequests(page, "cukta-semantic-page");
    await hold(page);
    await showButton(page);
    await startRecorder(page, ".cll-search-results .cll-search-result-card", BOOK_PANE);
    await page.locator("button.load-more-link").click();
    await page.locator("button.load-more-link").click({ force: true });
    await page.locator("button.load-more-link").press("Enter");
    assert.equal(
      await page.locator("button.load-more-link").getAttribute("aria-disabled"),
      "true",
    );
    const expansion = await waitSearch(page, 1);
    assert.equal(expansion.limit, 21);
    assert.equal(await computeRequests(page, "cukta-semantic-page"), pagesBefore);
    assert.equal(await page.locator(".cll-search-results .cll-search-result-card").count(), 10);
    assert.deepEqual(await recorderViolations(page), []);
    await releaseSearch(page, 1, { value: { hits: hitList(21), message: null } });
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    await answer(page);
    await page.locator(".cll-search-results .cll-search-result-card").nth(19).waitFor(WAIT);
    assert.equal(await page.locator(".cll-search-results .cll-search-result-card").count(), 20);
    assert.deepEqual(await recorderViolations(page), []);
    assert.equal(await searchCount(page), 2);
    assert.equal(await computeRequests(page, "cukta-semantic-page"), pagesBefore + 1);
    assert.deepEqual(await endedWorkers(page), []);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: meaning Load more ends at the last hit and refuses a swapped reply`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // Only thirteen hits in total: the button goes away at 13.
    {
      const { context, page } = await openMeaning(browser, "/vlacku?mode=smuni&q=test&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
      await showButton(page);
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 1);
      await releaseSearch(page, 1, { value: { hits: hitList(13), message: null } });
      await page.locator(".dictionary-results .result-card").nth(12).waitFor(WAIT);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 13);
      assert.equal(await page.locator("button.load-more-link").count(), 0);
      await context.close();
    }
    // The first two hits swap places: the old ten stay, with the error.
    {
      const { context, page } = await openMeaning(browser, "/cukta/search?q=first&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      await page.locator(".cll-search-results .cll-search-result-card").nth(9).waitFor(WAIT);
      await showButton(page);
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 1);
      const swapped = hitList(21);
      [swapped[0], swapped[1]] = [swapped[1], swapped[0]];
      await releaseSearch(page, 1, { value: { hits: swapped, message: null } });
      await page.locator(".load-more-error").waitFor(WAIT);
      assert.match(await page.locator(".load-more-error").innerText(), /Results changed\. Search again\./);
      assert.equal(await page.locator(".cll-search-results .cll-search-result-card").count(), 10);
      assert.equal(new URL(page.url()).searchParams.get("count"), "10");
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: meaning Load more keeps its cards when the search or the page fails`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // The search fails with stale data: linked advice, no page request.
    {
      const { context, page } = await openMeaning(browser, "/vlacku?mode=smuni&q=test&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      await page.locator(".dictionary-results .result-card").nth(9).waitFor(WAIT);
      const pagesBefore = await computeRequests(page, "vlacku-semantic-page");
      await showButton(page);
      await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 1);
      await releaseSearch(page, 1, {
        value: staleValue(),
      });
      await page.locator(".load-more-error").waitFor(WAIT);
      assert.match(await page.locator(".load-more-error").innerText(), /Settings/);
      assert.equal(await computeRequests(page, "vlacku-semantic-page"), pagesBefore);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 10);
      assert.deepEqual(await recorderViolations(page), []);
      // One more click tries again and succeeds.
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 2);
      await releaseSearch(page, 2, { value: { hits: hitList(21), message: null } });
      await page.locator(".dictionary-results .result-card").nth(19).waitFor(WAIT);
      assert.equal(await page.locator(".dictionary-results .result-card").count(), 20);
      await context.close();
    }
    // The page fails: the old cards stay and the retry reaches 20.
    {
      const { context, page } = await openMeaning(browser, "/cukta/search?q=first&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      await page.locator(".cll-search-results .cll-search-result-card").nth(9).waitFor(WAIT);
      await hold(page);
      await showButton(page);
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 1);
      await releaseSearch(page, 1, { value: { hits: hitList(21), message: null } });
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      await page.evaluate(() => {
        window.__compute.mode = "fail";
        window.__compute.error = "offline";
        window.__compute.flush();
      });
      await page.locator(".load-more-error").waitFor(WAIT);
      assert.match(await page.locator(".load-more-error").innerText(), /offline/);
      assert.equal(await page.locator(".cll-search-results .cll-search-result-card").count(), 10);
      await page.evaluate(() => (window.__compute.mode = "pass"));
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 2);
      await releaseSearch(page, 2, { value: { hits: hitList(21), message: null } });
      await page.locator(".cll-search-results .cll-search-result-card").nth(19).waitFor(WAIT);
      assert.equal(await page.locator(".cll-search-results .cll-search-result-card").count(), 20);
      assert.deepEqual(await endedWorkers(page), []);
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: Load more keeps the selection, the active Find mark and a hand scroll`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
    const cards = page.locator(".dictionary-results .result-card");
    await cards.nth(9).waitFor(WAIT);
    // Make the first headword the active Page Find result.
    const headword = await cards.nth(0).locator("h2").innerText();
    await page.locator(".page-find-input").fill(headword.trim());
    await page.locator(".page-find-next").click();
    await page.locator("mark.page-find-hit.is-active").waitFor(WAIT);
    const activeBefore = await page.evaluate(() => {
      const mark = document.querySelector("mark.page-find-hit.is-active");
      return { text: mark.textContent, index: mark.getAttribute("data-page-find-match-index") };
    });
    await hold(page);
    await showButton(page);
    await startRecorder(page, ".dictionary-results .result-card", APP_PANE);
    // Keyboard activation from the focused button. The text range is set
    // after the pointer and focus defaults, as the spec prescribes, so the
    // selection the reader made is the one the expansion must keep.
    await page.locator("button.load-more-link").focus();
    await page.evaluate(() => {
      const heading = document.querySelector(".dictionary-results .result-card h2");
      const range = document.createRange();
      range.selectNodeContents(heading);
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      window.__loadMore.selection = selection.toString();
    });
    assert.notEqual(await page.evaluate(() => window.getSelection().toString()), "");
    await page.keyboard.press("Enter");
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    // The reader scrolls by hand during the wait; the page must follow the
    // reader, never the other way round.
    await manualScroll(page, APP_PANE, 150);
    assert.deepEqual(await recorderViolations(page), []);
    // The open detail of this list is its dictionary tooltip. Open it on
    // the first card while the reply is held; it must stay open on the
    // same card. (No card or row in any of the seven lists renders an
    // image or a details element; the tooltip and the gimfihi pressed
    // button below are the disclosure states these lists have.)
    const linkedCard = cards.filter({ has: page.locator("a.dictionary-word-link") }).first();
    await page.evaluate(() => window.__loadMore.expectedScroll = true);
    await linkedCard.locator("a.dictionary-word-link").first().hover();
    await page.locator('.rich-dictionary-tooltip[data-dictionary-tooltip-active="true"]').waitFor({ state: "visible", timeout: WAIT.timeout });
    await page.evaluate(() => { window.__loadMore.scrollTop = window.__loadMore.pane.scrollTop; delete window.__loadMore.expectedScroll; });
    const tooltipText = await page.locator('.rich-dictionary-tooltip[data-dictionary-tooltip-active="true"]').innerText();
    await answer(page);
    await cards.nth(19).waitFor(WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    // The tooltip is still open, with the same text.
    assert.equal(await page.locator('.rich-dictionary-tooltip[data-dictionary-tooltip-active="true"]').innerText(), tooltipText);
    // The selection and the active mark are still on the same occurrence.
    assert.equal(
      await page.evaluate(() => window.getSelection().toString()),
      await cards.nth(0).locator("h2").innerText(),
    );
    const activeAfter = await page.evaluate(() => {
      const mark = document.querySelector("mark.page-find-hit.is-active");
      return mark
        ? { text: mark.textContent, index: mark.getAttribute("data-page-find-match-index") }
        : null;
    });
    assert.deepEqual(activeAfter, activeBefore);
    assert.ok(await page.evaluate(() => document.activeElement === window.__loadMore.button));
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: gimfihi keeps the highlighted row in place on Load more`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // klato and glato rank first for these sources; katmo ranks fourth,
    // so at count 3 it is the highlighted row beyond the window.
    const { context, page } = await open(browser, `${GIMFIHI_START}&count=3&highlight=katmo`);
    const rows = page.locator(".gimfihi-results-table tbody tr");
    await rows.nth(3).waitFor(WAIT);
    assert.equal(await rows.count(), 4);
    const wordsBefore = await rows.allInnerTexts();
    assert.match(wordsBefore[3], /katmo/);
    const katmoButton = rows.nth(3).locator("button.gimfihi-candidate-button");
    assert.equal(await katmoButton.getAttribute("aria-pressed"), "true");
    await hold(page);
    await showButton(page);
    await startRecorder(page, ".gimfihi-results-table tbody tr", APP_PANE);
    await page.locator("button.load-more-link").click();
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    await answer(page);
    await rows.nth(5).waitFor(WAIT);
    const wordsAfter = await rows.allInnerTexts();
    assert.equal(wordsAfter.length, 6);
    // The ranked rows and the highlight keep their places; the new rows append.
    assert.deepEqual(wordsAfter.slice(0, 4), wordsBefore);
    assert.equal(wordsAfter.filter((text) => /katmo/.test(text)).length, 1);
    assert.equal(
      await rows.nth(3).locator("button.gimfihi-candidate-button").getAttribute("aria-pressed"),
      "true",
    );
    assert.deepEqual(await recorderViolations(page), []);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: the book by words does not jump from a scrolled position`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(
      browser,
      "/cukta/search?mode=valsi&q=lojban&count=10",
    );
    const cards = page.locator(".cll-search-results .cll-search-result-card");
    await cards.nth(9).waitFor(WAIT);
    await hold(page);
    // The position the spec trials used.
    await page.evaluate(() => document.fonts.ready.then(() => true));
    await page.locator(BOOK_PANE).evaluate((pane) => (pane.scrollTop = 1189));
    await page.waitForTimeout(250);
    // WebKit reports the position within a pixel of the one that was set.
    const settled = await page.locator(BOOK_PANE).evaluate((pane) => pane.scrollTop);
    assert.ok(Math.abs(settled - 1189) <= 1, `settled at ${settled}`);
    await startRecorder(page, ".cll-search-results .cll-search-result-card", BOOK_PANE);
    await page.locator("button.load-more-link").focus();
    await page.locator("button.load-more-link").press("Enter");
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    await page.waitForTimeout(400);
    assert.deepEqual(await recorderViolations(page), []);
    await answer(page);
    await cards.nth(19).waitFor(WAIT);
    assert.deepEqual(await recorderViolations(page), []);
    const after = await page.locator(BOOK_PANE).evaluate((pane) => pane.scrollTop);
    assert.ok(Math.abs(after - 1189) <= 1, `ended at ${after}`);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: focus moved during the wait stays where the reader put it`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
    const cards = page.locator(".dictionary-results .result-card");
    await cards.nth(9).waitFor(WAIT);
    await hold(page);
    await showButton(page);
    await page.locator("button.load-more-link").focus();
    await page.locator("button.load-more-link").press("Enter");
    await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
    await page.locator(".page-find-input").focus();
    await answer(page);
    await cards.nth(19).waitFor(WAIT);
    assert.equal(
      await page.evaluate(() => document.activeElement?.className ?? ""),
      "page-find-input",
    );
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: Page Find steps into an added row and keeps its mark in the book and gimfihi`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // Into an added row (dictionary).
    {
      const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
      const cards = page.locator(".dictionary-results .result-card");
      await cards.nth(9).waitFor(WAIT);
      await page.locator("button.load-more-link").click();
      await cards.nth(19).waitFor(WAIT);
      const word = (await cards.nth(19).locator("h2").innerText()).trim();
      await page.locator(".page-find-input").fill(word);
      await page.locator(".page-find-next").click();
      await page.locator("mark.page-find-hit.is-active").waitFor(WAIT);
      const cardIndex = await page.evaluate(() => {
        const mark = document.querySelector("mark.page-find-hit.is-active");
        const card = mark?.closest(".result-card");
        return [...document.querySelectorAll(".dictionary-results .result-card")].indexOf(card);
      });
      assert.ok(cardIndex >= 10, `active mark in card ${cardIndex}`);
      await context.close();
    }
    // Retention in the book: the active occurrence stays the same card.
    {
      const { context, page } = await open(browser, "/cukta/search?mode=valsi&q=lojban&count=10");
      const cards = page.locator(".cll-search-results .cll-search-result-card");
      await cards.nth(9).waitFor(WAIT);
      const label = (await cards.nth(0).locator(".cll-search-result-title").innerText()).trim();
      await page.locator(".page-find-input").fill(label);
      await page.locator(".page-find-next").click();
      await page.locator("mark.page-find-hit.is-active").waitFor(WAIT);
      const before = await page.evaluate(() => {
        const mark = document.querySelector("mark.page-find-hit.is-active");
        return {
          text: mark.textContent,
          index: mark.getAttribute("data-page-find-match-index"),
        };
      });
      await page.locator("button.load-more-link").click();
      await cards.nth(19).waitFor(WAIT);
      const after = await page.evaluate(() => {
        const mark = document.querySelector("mark.page-find-hit.is-active");
        return mark
          ? { text: mark.textContent, index: mark.getAttribute("data-page-find-match-index") }
          : null;
      });
      assert.deepEqual(after, before);
      await context.close();
    }
    // Retention in gimfihi, where the summary match disappears: "2" is in
    // the summary and in the scores; two steps land on the first row, and
    // after expansion the mark is still on that row with its new number.
    {
      const { context, page } = await open(browser, GIMFIHI_START);
      const rows = page.locator(".gimfihi-results-table tbody tr");
      await rows.nth(19).waitFor(WAIT);
      await page.locator(".page-find-input").fill("2");
      await page.locator(".page-find-next").click();
      await page.locator(".page-find-next").click();
      await page.locator("mark.page-find-hit.is-active").waitFor(WAIT);
      const rowText = () =>
        page.evaluate(() => {
          const mark = document.querySelector("mark.page-find-hit.is-active");
          const row = mark?.closest("tr");
          return row ? row.textContent.split("\t")[0] : null;
        });
      const before = await rowText();
      await page.locator("button.load-more-link").click();
      await rows.nth(39).waitFor(WAIT);
      assert.equal(await rowText(), before);
      assert.ok(await page.locator("mark.page-find-hit.is-active").count() >= 1);
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: gimfihi Load more uses the submitted sources, then the cache`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    const { context, page } = await open(browser, GIMFIHI_START);
    const rows = page.locator(".gimfihi-results-table tbody tr");
    await rows.nth(19).waitFor(WAIT);
    // Select glato, then edit the first draft source without submitting it.
    const glatoRow = rows.filter({ hasText: "glato" }).first();
    await glatoRow.locator("button.gimfihi-candidate-button").click();
    assert.equal(
      await glatoRow.locator("button.gimfihi-candidate-button").getAttribute("aria-pressed"),
      "true",
    );
    const firstSource = page.locator("tr.gimfihi-source-row").nth(0);
    await firstSource.locator("input.gimfihi-word-input").fill("cukta");
    await firstSource.locator("input.gimfihi-weight-number").fill("401");
    const requests = () =>
      page.evaluate(() => window.__compute.requests.filter((type) => type === "gimfihi-page").length);
    const before = await requests();
    await page.locator("button.load-more-link").click();
    await rows.nth(39).waitFor(WAIT);
    assert.equal(await requests(), before + 1);
    assert.equal(await glatoRow.locator("button.gimfihi-candidate-button").getAttribute("aria-pressed"), "true");
    assert.equal(await firstSource.locator("input.gimfihi-word-input").inputValue(), "cukta");
    assert.equal(await firstSource.locator("input.gimfihi-weight-number").inputValue(), "401");
    // Back, then Load more again: a cache hit sends no request.
    await page.goBack();
    await rows.nth(19).waitFor(WAIT);
    await page.locator("button.load-more-link").click();
    await rows.nth(39).waitFor(WAIT);
    assert.equal(await requests(), before + 1);
    await context.close();
  } finally {
    await browser.close();
  }
});

test(`${engine}: leaving for Settings during the wait, and failures on gimfihi and book meaning`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // Leave for Settings before the held reply; the button works on return.
    {
      const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
      const cards = page.locator(".dictionary-results .result-card");
      await cards.nth(9).waitFor(WAIT);
      await hold(page);
      await showButton(page);
      await page.locator("button.load-more-link").click();
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      await page.locator('a[href$="/settings"]').first().click();
      await page.locator(".settings-page").waitFor(WAIT);
      await answer(page);
      await page.goBack();
      await cards.nth(9).waitFor(WAIT);
      assert.equal(await page.locator("button.load-more-link").getAttribute("aria-disabled"), null);
      await page.locator("button.load-more-link").click();
      await cards.nth(19).waitFor(WAIT);
      assert.equal(await cards.count(), 20);
      await context.close();
    }
    // Offline page failure on gimfihi: rows stay, retry reaches 40.
    {
      const { context, page } = await open(browser, GIMFIHI_START);
      const rows = page.locator(".gimfihi-results-table tbody tr");
      await rows.nth(19).waitFor(WAIT);
      await page.evaluate(() => {
        window.__compute.mode = "fail";
        window.__compute.error = "offline";
      });
      await page.locator("button.load-more-link").click();
      await page.locator(".load-more-error").waitFor(WAIT);
      assert.equal(await rows.count(), 20);
      await page.evaluate(() => (window.__compute.mode = "pass"));
      await page.locator("button.load-more-link").click();
      await rows.nth(39).waitFor(WAIT);
      assert.equal(await rows.count(), 40);
      await context.close();
    }
    // Stale-code failure on book meaning: linked advice, then retry.
    {
      const { context, page } = await openMeaning(browser, "/cukta/search?q=first&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      const cards = page.locator(".cll-search-results .cll-search-result-card");
      await cards.nth(9).waitFor(WAIT);
      await showButton(page);
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 1);
      await releaseSearch(page, 1, {
        value: staleValue(),
      });
      await page.locator(".load-more-error").waitFor(WAIT);
      assert.match(await page.locator(".load-more-error").innerText(), /Settings/);
      assert.equal(await cards.count(), 10);
      await page.locator("button.load-more-link").click();
      await waitSearch(page, 2);
      await releaseSearch(page, 2, { value: { hits: hitList(21), message: null } });
      await cards.nth(19).waitFor(WAIT);
      assert.equal(await cards.count(), 20);
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: typing over a list keeps it until the reply, and Generate hides old candidates`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    // Vlacku word: held reply keeps the old cards; offline replaces them.
    {
      const { context, page } = await open(browser, "/vlacku?q=%2F.*%2F&count=10");
      const cards = page.locator(".dictionary-results .result-card");
      await cards.nth(9).waitFor(WAIT);
      await hold(page);
      await page.locator("input.query-input").fill("klama");
      await page.waitForTimeout(1400);
      assert.equal(await cards.count(), 10);
      // The old cards have no working Load more for the new query.
      assert.equal(await page.locator("button.load-more-link").count(), 0);
      await page.evaluate(() => {
        window.__compute.mode = "fail";
        window.__compute.error = "offline";
        window.__compute.flush();
      });
      await page.waitForFunction(
        () => document.querySelectorAll(".dictionary-results .result-card").length === 0,
        null,
        WAIT,
      );
      assert.match(await page.locator(".dictionary-error, .spa-error, .dictionary-empty").first().innerText(), /offline/);
      await context.close();
    }
    // Book meaning: the held search keeps the old cards.
    {
      const { context, page } = await openMeaning(browser, "/cukta/search?q=first&count=10");
      await waitSearch(page, 0);
      await releaseSearch(page, 0, { value: { hits: hitList(11), message: null } });
      const cards = page.locator(".cll-search-results .cll-search-result-card");
      await cards.nth(9).waitFor(WAIT);
      await page.locator('input[aria-label="CLL search query"]').fill("klama");
      await waitSearch(page, 1);
      await page.waitForTimeout(400);
      assert.equal(await cards.count(), 10);
      await releaseSearch(page, 1, { error: "offline" });
      await page.waitForFunction(
        () => document.querySelectorAll(".cll-search-results .cll-search-result-card").length === 0,
        null,
        WAIT,
      );
      await context.close();
    }
    // Book word: the same, over the book search.
    {
      const { context, page } = await open(browser, "/cukta/search?mode=valsi&q=lojban&count=10");
      const cards = page.locator(".cll-search-results .cll-search-result-card");
      await cards.nth(9).waitFor(WAIT);
      await hold(page);
      await page.locator('input[aria-label="CLL search query"]').fill("klama");
      await page.waitForTimeout(1400);
      assert.equal(await cards.count(), 10);
      assert.equal(await page.locator("button.load-more-link").count(), 0);
      await page.evaluate(() => {
        window.__compute.mode = "fail";
        window.__compute.error = "offline";
        window.__compute.flush();
      });
      await page.waitForFunction(
        () => document.querySelectorAll(".cll-search-results .cll-search-result-card").length === 0,
        null,
        WAIT,
      );
      await context.close();
    }
    // Generate on edited sources: Loading with zero rows.
    {
      const { context, page } = await open(browser, GIMFIHI_START);
      const rows = page.locator(".gimfihi-results-table tbody tr");
      await rows.nth(19).waitFor(WAIT);
      const firstSource = page.locator("tr.gimfihi-source-row").nth(0);
      await firstSource.locator("input.gimfihi-word-input").fill("cukta");
      await firstSource.locator("input.gimfihi-weight-number").fill("401");
      await hold(page);
      await page.locator("button.gimfihi-generate-button").click();
      await page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
      assert.equal(await rows.count(), 0);
      assert.match(await page.locator(".gimfihi-page").innerText(), /Loading gismu candidates/);
      await answer(page);
      await rows.nth(0).waitFor(WAIT);
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

const dictionary = ".dictionary-results .result-card";
const book = ".cll-search-results .cll-search-result-card";
const candidates = ".gimfihi-results-table tbody tr";
const meanings = [
  ["/vlacku?mode=smuni&q=test&count=10", dictionary],
  ["/cukta/search?q=first&count=10", book],
  ["/vlacku?mode=smuni&q=test%20&count=10", dictionary],
];
const hits = (count, offset = 0) => ({
  value: { hits: hitList(count).map(hit => ({ ...hit, id: hit.id + offset })), message: null },
});

function scenario(name, run) {
  test(engine + ": " + name, { skip: !appUrl }, async () => {
    const browser = await launch();
    try {
      await run(browser);
    } finally {
      await browser.close();
    }
  });
}

async function initialMeaning(browser, path, selector) {
  const { page } = await openMeaning(browser, path);
  await waitSearch(page, 0);
  await releaseSearch(page, 0, hits(11));
  await page.locator(selector).nth(9).waitFor(WAIT);
  return page;
}

for (const [path, selector] of meanings) {
  scenario("replace meaning with klama " + path, async browser => {
    const page = await initialMeaning(browser, path, selector);
    const before = await page.evaluate(() => window.__compute.requests.length);
    await page.locator(selector === book ? 'input[aria-label="CLL search query"]' : "input.query-input").fill("klama");
    assert.equal((await waitSearch(page, 1)).query, "klama");
    await page.waitForTimeout(1100);
    assert.equal(await page.locator(selector).count(), 10);
    assert.equal(await page.locator(".load-more-link").count(), 0);
    assert.equal(await page.evaluate(() => window.__compute.requests.length), before);
    assert.deepEqual(await endedWorkers(page), []);
    await releaseSearch(page, 1, { error: "offline" });
    await page.getByText(/offline/).first().waitFor();
    assert.equal(await page.locator(selector).count(), 0);
  });

  for (const stage of ["hits", "page"]) for (const error of [false, true]) {
    scenario(`fallback during ${stage} before late ${error ? "error" : "success"} ${path}`, async browser => {
      const page = await initialMeaning(browser, path, selector);
      const cards = page.locator(selector);
      const button = page.locator("button.load-more-link");
      await page.locator('a[href$="/settings"]').first().click();
      const large = "f2llm-v2-330m-q4-896";
      const small = "f2llm-v2-80m-q4-320";
      assert.equal((await waitSearch(page, 1)).type, "status");
      await releaseSearch(page, 1, { value: statusValue("ready", "verified-current", "verified-current") });
      await page.getByText("Using cached vector pack with local query embeddings.", { exact: true }).waitFor();
      await page.locator(".embeddings-settings .settings-actions").first().getByRole("button", { name: "Remove", exact: true }).click();
      await page.getByRole("dialog").getByRole("button", { name: "Remove", exact: true }).click();
      assert.equal((await waitSearch(page, 2)).type, "remove");
      await page.goBack();
      assert.equal((await waitSearch(page, 3)).modelKey, large);
      await releaseSearch(page, 3, hits(11));
      await button.waitFor();
      const url = page.url();
      const first = await cards.first().innerText();
      await button.click();
      assert.equal((await waitSearch(page, 4)).modelKey, large);
      let id;
      if (stage === "page") {
        await hold(page);
        await releaseSearch(page, 4, hits(21));
        await page.waitForFunction(() => window.__compute.held.length === 1);
        id = await page.evaluate(() => {
          window.__compute.mode = "pass";
          return window.__compute.held[0].id;
        });
      }
      await releaseSearch(page, 2, { value: statusValue("ready", "verified-current", "verified-current", {
        webGpuAvailable: false, effectiveModelKey: small,
      }) });
      assert.equal((await waitSearch(page, 5)).modelKey, small);
      await releaseSearch(page, 5, hits(11, 20));
      await page.waitForFunction(({ selector, first }) => {
        const rows = document.querySelectorAll(selector);
        return rows.length === 10 && rows[0].innerText !== first;
      }, { selector, first });
      const current = await cards.allInnerTexts();
      if (stage === "hits") await releaseSearch(page, 4, error ? { error: "offline" } : hits(21));
      else await page.evaluate(({ id, error }) => window.__compute.release(id, error ? "offline" : null), { id, error });
      await page.waitForTimeout(1100);
      assert.deepEqual(await cards.allInnerTexts(), current);
      assert.equal(page.url(), url);
      assert.equal(await page.locator(".load-more-error").count(), 0);
      assert.equal(await button.getAttribute("aria-disabled"), null);
      await button.click();
      assert.equal((await waitSearch(page, 6)).modelKey, small);
      await releaseSearch(page, 6, hits(21, 20));
      await cards.nth(19).waitFor();
    });
  }
}

for (const generate of [false, true]) {
  scenario("Find stays clear after " + (generate ? "Generate" : "Back"), async browser => {
    const { page } = await open(browser, generate ? GIMFIHI_START : "/vlacku?q=klama");
    const rows = page.locator(generate ? candidates : dictionary);
    await rows.first().waitFor(WAIT);
    await page.locator(".page-find-input").fill(generate ? "klato" : "a");
    await page.locator(".page-find-next").click();
    const mark = page.locator("mark.page-find-hit.is-active");
    await mark.waitFor();
    if (generate) {
      await page.locator("input.gimfihi-weight-number").first().fill("348");
      await hold(page);
      await page.locator("button.gimfihi-generate-button").click();
      await page.waitForFunction(() => window.__compute.held.length === 1);
      assert.equal(await mark.count(), 0);
      await answer(page);
    } else {
      await page.locator("input.query-input").fill("prami");
      await page.waitForURL(url => url.pathname.endsWith("/vlacku/prami"));
      await page.waitForFunction(() => document.querySelector(".result-card h2")?.textContent === "prami");
      assert.equal(await mark.count(), 0);
      await page.goBack();
    }
    await page.waitForFunction(generate => generate
      ? document.querySelector(".gimfihi-candidate-button")?.textContent === "klato"
      : document.querySelector(".result-card h2")?.textContent === "klama", generate);
    assert.equal(await mark.count(), 0);
  });
}

for (const end of [false, true]) for (const focus of ["heading", "Find", "button"]) {
  scenario(`focus on ${focus} through 10 to ${end ? 13 : 20}`, async browser => {
    const page = await initialMeaning(browser, ...meanings[0]);
    const button = page.locator("button.load-more-link");
    await showButton(page);
    await button.focus();
    await page.keyboard.press("Enter");
    await waitSearch(page, 1);
    if (focus === "heading") {
      // Click the plain text in the heading. The word itself is a link.
      await page.locator(dictionary + " .dictionary-headword-ipa").last().click();
      assert.ok(await page.evaluate(() => document.activeElement === document.body));
    }
    if (focus === "Find") await page.locator(".page-find-input").focus();
    if (focus === "button") assert.ok(await button.evaluate(node => node === document.activeElement));
    await page.evaluate(() => window.previousFocus = document.activeElement);
    const scroll = await page.locator(APP_PANE).evaluate(node => node.scrollTop);
    await releaseSearch(page, 1, hits(end ? 13 : 21));
    await page.locator(dictionary).nth(end ? 12 : 19).waitFor();
    await page.waitForTimeout(1100);
    assert.ok(await page.evaluate(removed =>
      document.activeElement === (removed ? document.body : window.previousFocus), end && focus === "button"));
    assert.equal(await page.locator(APP_PANE).evaluate(node => node.scrollTop), scroll);
  });
}

for (const [path, selector] of [
  ...meanings,
  ["/vlacku?q=%2F.*%2F&count=10", dictionary],
  ["/vlacku?mode=rafsi&q=*&count=10", dictionary],
  ["/vlacku?mode=sound&q=klama&count=10", dictionary],
  ["/cukta/search?mode=valsi&q=lojban&count=10", book],
  [GIMFIHI_START, candidates],
]) {
  scenario("page failure, retry and late reply on " + path, async browser => {
    const meaning = meanings.some(([url]) => url === path);
    const page = meaning ? await initialMeaning(browser, path, selector) : (await open(browser, path)).page;
    const count = selector === candidates ? 20 : 10;
    const rows = page.locator(selector);
    await rows.nth(count - 1).waitFor(WAIT);
    const button = page.locator("button.load-more-link");
    const alert = page.locator(".load-more-error[role=alert]");
    const requests = () => page.evaluate(() => window.__compute.requests.length);
    const expand = async index => {
      await hold(page);
      await button.press("Enter");
      if (meaning) {
        await waitSearch(page, index);
        await releaseSearch(page, index, hits(index === 3 ? 41 : 21));
      }
      await page.waitForFunction(() => window.__compute.held.length === 1);
      return page.evaluate(() => window.__compute.held[0].id);
    };
    await showButton(page);
    const url = page.url();
    await startRecorder(page, selector, selector === book ? BOOK_PANE : APP_PANE);
    const before = await requests();
    const failed = await expand(1);
    assert.equal(await button.getAttribute("aria-disabled"), "true");
    await button.click({ force: true });
    await button.press("Enter");
    if (selector === candidates) {
      await rows.first().locator("button").first().evaluate(node => node.click());
    }
    await page.waitForTimeout(1050);
    assert.equal(await requests(), before + 1);
    assert.equal(page.url(), url);
    assert.equal(await button.getAttribute("aria-disabled"), "true");
    await page.evaluate(id => window.__compute.release(id, "offline"), failed);
    await alert.waitFor();
    assert.equal(await alert.count(), 1);
    assert.match(await alert.innerText(), /offline/);
    assert.equal(await rows.count(), count);
    assert.equal(page.url(), url);
    assert.deepEqual(await recorderViolations(page), []);
    await page.evaluate(() => window.__loadMore.retried = true);
    const retry = await expand(2);
    assert.equal(await alert.count(), 0);
    await page.evaluate(id => window.__compute.release(id), retry);
    await rows.nth(2 * count - 1).waitFor();
    assert.deepEqual(await recorderViolations(page), []);
    assert.equal(await requests(), before + 2);
    await showButton(page);
    const late = await expand(3);
    await page.locator('a[href$="/settings"]').first().click();
    await page.locator(".settings-page").waitFor();
    await page.evaluate(id => window.__compute.release(id, "offline"), late);
    await page.waitForTimeout(1100);
    assert.equal(await alert.count(), 0);
    assert.match(page.url(), /\/settings/);
  });
}

for (const stage of ["hits", "page"]) {
  scenario("restart after Back during " + stage, async browser => {
    const page = await initialMeaning(browser, ...meanings[0]);
    const button = page.locator("button.load-more-link");
    await button.click();
    await waitSearch(page, 1);
    if (stage === "page") {
      await hold(page);
      await releaseSearch(page, 1, hits(21));
      await page.waitForFunction(() => window.__compute.held.length === 1);
      await page.evaluate(() => window.__compute.mode = "pass");
    }
    await page.locator('a[href$="/settings"]').first().click();
    await page.locator(".settings-page").waitFor();
    await waitSearch(page, 2);
    await page.goBack();
    await waitSearch(page, 3);
    await releaseSearch(page, 3, hits(11));
    await page.locator("button.load-more-link:not([aria-disabled])").click();
    await waitSearch(page, 4);
    if (stage === "page") await answer(page);
    else await releaseSearch(page, 1, hits(21));
    await page.waitForTimeout(1100);
    assert.equal(await page.locator(dictionary).count(), 10);
    assert.equal(await button.getAttribute("aria-disabled"), "true");
    await releaseSearch(page, 4, hits(21));
    await page.locator(dictionary).nth(19).waitFor();
  });
}

for (const [path, selector] of meanings) {
  for (const swap of [false, true]) {
    scenario((swap ? "new ranking " : "last thirteen ") + path, async browser => {
      const page = await initialMeaning(browser, path, selector);
      const rows = page.locator(selector);
      const button = page.locator("button.load-more-link");
      const before = await page.evaluate(() => window.__compute.requests.length);
      await showButton(page);
      await startRecorder(page, selector, selector === book ? BOOK_PANE : APP_PANE);
      if (!swap) await page.evaluate(() => window.__loadMore.last = 13);
      await button.press("Enter");
      assert.equal((await waitSearch(page, 1)).limit, 21);
      const reply = hits(swap ? 21 : 13);
      if (swap) {
        const list = reply.value.hits;
        [list[0], list[1]] = [list[1], list[0]];
      }
      await releaseSearch(page, 1, reply);
      if (swap) {
        const alert = page.locator(".load-more-error");
        await alert.waitFor();
        assert.match(await alert.innerText(), /Results changed\. Search again\./);
        assert.equal(await rows.count(), 10);
        assert.equal(await button.count(), 1);
      } else {
        await rows.nth(12).waitFor();
        assert.equal(await rows.count(), 13);
        assert.equal(await button.count(), 0);
      }
      assert.deepEqual(await recorderViolations(page), []);
      assert.equal(await page.evaluate(() => window.__compute.requests.length), before + 1);
      assert.equal(await searchCount(page), 2);
      assert.equal(new URL(page.url()).searchParams.get("count"), swap ? "10" : null);
    });
  }
}

async function afterDictionaryReply(page, action) {
  const before = await page.evaluate(() => window.__compute.delivered);
  await action();
  await page.waitForFunction(n => window.__compute.delivered > n, before);
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

scenario("padded word, whitespace and padded hit", async browser => {
  const { page } = await open(browser, "/vlacku/klama");
  await page.locator(dictionary).first().waitFor();
  const input = page.locator("input.query-input");
  const type = text => afterDictionaryReply(page, () => input.fill(text));
  await type("/zzzzzzzzz/");
  assert.equal(await page.locator(".dictionary-empty").textContent(), "No matches found.");
  await type("/zzzzzzzzz/ ");
  const padded = await page.locator(".dictionary-empty").allTextContents();
  await type("   ");
  const info = await page.locator(".dictionary-info-report").count();
  await type("klama ");
  assert.equal(await input.inputValue(), "klama ");
  assert.equal(await page.locator(dictionary + " h2").first().textContent(), "klama");
  assert.deepEqual({ padded, info }, { padded: ["No matches found."], info: 1 });
});

scenario("padded vote advice offers Show all entries", async browser => {
  const { page } = await open(browser, "/vlacku?q=%2F%5Elojbangirzu%24%2F&minVotes=20");
  const action = page.getByRole("button", { name: "Show all entries" });
  await action.waitFor();
  const advice = await page.locator(".dictionary-empty").innerText();
  await afterDictionaryReply(page, () => page.locator("input.query-input").fill("/^lojbangirzu$/ "));
  assert.equal(await action.count(), 1);
  assert.equal(await page.locator(".dictionary-empty").innerText(), advice);
  await action.click();
  await page.locator(dictionary).first().waitFor();
});

async function heldCall(page, type) {
  await page.waitForFunction(type => window.__emb.calls.some(c => c.type === type && window.__emb.held.has(c.id)), type);
  return page.evaluate(type => window.__emb.calls.findIndex(c => c.type === type && window.__emb.held.has(c.id)), type);
}

for (const [kind, message, term] of [
  ["missing", "Download model and embeddings to use semantic search", "embeddings"],
  ["outdated", "Semantic search data is out of date. Open Settings and press Update.", "Update"],
  ["setup", "This search started during setup. See Settings for progress. Search again when the data is ready.", "progress"],
  ["offline", "offline", "offline"],
]) {
  scenario("padded replacement shows " + kind, async browser => {
    const page = await initialMeaning(browser, ...meanings[0]);
    if (kind === "setup") {
      await page.locator('a[href$="/settings"]').first().click();
      await releaseSearch(page, await heldCall(page, "status"), { value: statusValue("not-installed", "absent", "absent") });
      await page.getByRole("button", { name: "Download", exact: true }).click();
      await heldCall(page, "setup");
      await page.goBack();
      await releaseSearch(page, await heldCall(page, "search"), hits(11));
      await page.locator("button.load-more-link").waitFor();
    }
    await page.locator("input.query-input").fill("klama ");
    const index = await heldCall(page, "search");
    await page.waitForTimeout(1100);
    assert.equal(await page.locator(dictionary).count(), 10);
    assert.equal(await page.locator(".load-more-link").count(), 0);
    const reply = kind === "offline" ? { error: "offline" } : { value: kind === "outdated" ? staleValue() : noPackValue() };
    await afterDictionaryReply(page, () => releaseSearch(page, index, reply));
    assert.equal(await page.locator(dictionary).count(), 0);
    const notice = page.locator(".dictionary-empty");
    assert.deepEqual(await notice.allTextContents(), [message]);
    assert.equal(await notice.locator('a[href$="/settings"]').count(), kind === "offline" ? 0 : 1);
    await page.locator(".page-find-input").fill(term);
    await notice.locator("mark.page-find-hit").first().waitFor();
  });
}

test(`${engine}: empty dictionary wait shows Loading dictionary results`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  try {
    await t.test("first open while the worker is held", async () => {
      const context = await browser.newContext({
        viewport: { width: 980, height: 560 },
        serviceWorkers: "block",
      });
      await context.route(/\/worker-client\.js$/, route =>
        route.fulfill({ contentType: "text/javascript", body: COUNTING_WORKER_CLIENT }));
      await context.addInitScript(CONTROL_COMPUTE_REPLIES);
      await context.addInitScript(() => {
        window.__compute.mode = "hold";
      });
      const page = await context.newPage();
      try {
        await page.goto(new URL(`${basePath}/vlacku?q=klama`, appUrl).href, WAIT);
        await page.waitForFunction(() => window.__compute.held.length === 1, null, WAIT);
        assert.deepEqual(
          await page.locator(".dictionary-empty").allTextContents(),
          ["Loading dictionary results."],
        );
        assert.equal(await page.locator(dictionary).count(), 0);
        assert.equal(await page.locator("button.load-more-link").count(), 0);
        await answer(page);
        await page.locator(dictionary).first().waitFor(WAIT);
        assert.equal(await page.locator(".dictionary-empty").count(), 0);
      } finally {
        await context.close();
      }
    });

    await t.test("new search after a search without results", async () => {
      const { context, page } = await open(browser, "/vlacku?q=%2Fzzzzzzzzz%2F");
      try {
        await page.waitForFunction(
          () => document.querySelector(".dictionary-empty")?.textContent === "No matches found.",
          null,
          WAIT,
        );
        assert.equal(await page.locator(dictionary).count(), 0);
        await hold(page);
        const input = page.locator("input.query-input");
        await input.fill("klama");
        await input.press("Enter");
        await page.waitForFunction(() => window.__compute.held.length === 1, null, WAIT);
        assert.deepEqual(
          await page.locator(".dictionary-empty").allTextContents(),
          ["Loading dictionary results."],
        );
        assert.equal(await page.locator(dictionary).count(), 0);
        assert.equal(await page.locator("button.load-more-link").count(), 0);
        await answer(page);
        await page.locator(dictionary).first().waitFor(WAIT);
        assert.equal(await page.locator(".dictionary-empty").count(), 0);
      } finally {
        await context.close();
      }
    });
  } finally {
    await browser.close();
  }
});

for (const [path, selector] of meanings) {
  scenario("blocked storage keeps rows and links Settings on " + path, async browser => {
    const page = await initialMeaning(browser, path, selector);
    await showButton(page);
    await page.locator("button.load-more-link").press("Enter");
    await waitSearch(page, 1);
    await releaseSearch(page, 1, { value: fileError({ state: "unavailable" }) });
    const alert = page.locator(".load-more-error[role=alert]");
    await alert.waitFor(WAIT);
    assert.equal(await alert.innerText(), "This browser cannot store model files. See Settings.");
    assert.equal(await page.locator(selector).count(), 10);
    const link = alert.getByRole("link", { name: "Settings" });
    await page.getByRole("searchbox", { name: "Find on this page" }).fill("Settings");
    await link.locator(".page-find-hit").waitFor(WAIT);
    assert.equal(await searchCount(page), 2);
    assert.ok((await link.getAttribute("href")).endsWith("/settings"));
  });
}

for (const [path, selector] of meanings.slice(0, 2)) {
  const pageType = selector === dictionary ? "vlacku-semantic-page" : "cukta-semantic-page";

  scenario("refusal during setup keeps the expanded search on hold " + path, async browser => {
    const page = await initialMeaning(browser, path, selector);
    await page.locator('a[href$="/settings"]').first().click();
    await releaseSearch(page, await heldCall(page, "status"), {
      value: statusValue("ready", "verified-current", "verified-current"),
    });
    await page.getByRole("button", { name: "Update", exact: true }).click();
    await heldCall(page, "setup");
    await page.goBack();
    await releaseSearch(page, await heldCall(page, "search"), hits(11));
    await showButton(page);
    const before = await computeRequests(page, pageType);
    await page.locator("button.load-more-link").click();
    await releaseSearch(page, await heldCall(page, "search"), { value: fileError({ state: "missing" }) });
    const alert = page.locator(".load-more-error");
    await alert.waitFor(WAIT);
    assert.equal(await alert.innerText(), "This search started during setup. See Settings for progress. Search again when the data is ready.");
    assert.equal(await computeRequests(page, pageType), before);
    assert.equal(await page.locator(selector).count(), 10);
  });

  scenario("structured refusals stop before page dispatch " + path, async browser => {
    const page = await initialMeaning(browser, path, selector);
    const cards = page.locator(selector);
    const original = await cards.allInnerTexts();
    const url = page.url();
    const button = page.locator("button.load-more-link");
    const alert = page.locator(".load-more-error");
    const requests = () => computeRequests(page, pageType);
    const before = await requests();
    let index = 1;
    for (const [state, message] of [
      ["missing", "Download model and embeddings to use semantic search"],
      ["damaged", "Semantic search data is out of date. Open Settings and press Update."],
      ["unavailable", "This browser cannot store model files. See Settings."],
      ["rejected", "offline"],
    ]) {
      await button.click();
      await waitSearch(page, index);
      await releaseSearch(page, index++, state === "rejected" ? { error: "offline" }
        : { value: fileError({ state, cause: "offline" }) });
      await alert.waitFor(WAIT);
      assert.equal(await alert.innerText(), message);
      assert.equal(await requests(), before);
      assert.equal(page.url(), url);
      assert.deepEqual(await cards.allInnerTexts(), original);
    }
    const swapped = hits(21);
    [swapped.value.hits[0], swapped.value.hits[1]] = [swapped.value.hits[1], swapped.value.hits[0]];
    await button.click();
    await waitSearch(page, index);
    await releaseSearch(page, index++, swapped);
    await alert.waitFor(WAIT);
    assert.equal(await alert.innerText(), "Results changed. Search again.");
    assert.equal(await requests(), before + 1);
    await button.click();
    await waitSearch(page, index);
    await releaseSearch(page, index++, { value: fileError({ state: "check-error", cause: "offline" }) });
    await alert.waitFor(WAIT);
    assert.equal(await alert.innerText(), "Could not check model files. offline");
    assert.equal(await requests(), before + 1);
    assert.equal(page.url(), url);
    assert.deepEqual(await cards.allInnerTexts(), original);
    assert.equal(await alert.locator("a").count(), 0);
    const find = page.locator(".page-find-input");
    await find.fill("offline");
    await alert.locator(".page-find-hit").waitFor(WAIT);
    await find.fill("");
    await button.click();
    await waitSearch(page, index);
    await releaseSearch(page, index, hits(21));
    await cards.nth(19).waitFor(WAIT);
    assert.equal(await searchCount(page), index + 1);
    assert.equal(await requests(), before + 2);
  });
}
