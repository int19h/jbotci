// Browser tests for the requests that a CLL page sends to the compute workers.
//
// The first request that a worker answers for the book imports the whole book.
// A cancelled request ends its worker, and the next worker then imports the
// book again (#1498). So each step in the book must send one request, and the
// same worker must answer each step.
//
// Serve a debug web build and set JBOTCI_TEST_URL to the root of the
// application, with the base path if it has one. A release build puts the
// worker client in the application file, and these tests cannot count there.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER (chromium, firefox or webkit) and, if needed,
// JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { BOOK_PANE, panePosition, paneTrace, savePanePosition, settleScroll, tracePaneScroll } from "./pane-scroll-browser.mjs";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const FIRST_SECTION = "/cukta/section/section-what-is-lojban";
const STEPS = 6;
const WAIT = { timeout: 120000 };

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

// Runs in the page before the app. It logs what the compute workers get and
// answer, holds the answer about WebGPU, and answers the semantic search in
// place of the embedding worker.
const WATCH_WORKERS = ({ holdPending } = {}) => {
  const watch = {
    requests: [], posts: [], replies: [], ended: [], lost: [], searches: [],
    pendingIds: new Set(), held: new Map(),
  };
  window.__watch = watch;
  const adapter = new Promise((resolve) => (watch.answerWebGpu = () => resolve({ features: new Set(["shader-f16"]) })));
  Object.defineProperty(navigator, "gpu", { configurable: true, get: () => ({ requestAdapter: () => adapter }) });

  const NativeWorker = window.Worker;
  let workers = 0;
  window.Worker = class extends NativeWorker {
    constructor(url, options) {
      super(url, options);
      this.number = ++workers;
      this.isCompute = String(url).includes("compute-worker");
      if (this.isCompute) {
        this.addEventListener("message", (event) => {
          const { data } = event;
          if (watch.pendingIds.delete(data?.id)) {
            event.stopImmediatePropagation();
            watch.held.set(data.id, () => this.dispatchEvent(new MessageEvent("message", { data })));
            return;
          }
          if (data?.kind !== "ready") watch.replies.push({ worker: this.number, id: data.id });
        });
      }
    }

    postMessage(message, ...rest) {
      if (this.isCompute && message.requestJson) {
        const request = JSON.parse(message.requestJson);
        watch.posts.push({ worker: this.number, id: message.id, type: request.type });
        if (holdPending && request.type === "cukta-semantic-page" && request.loading) {
          watch.pendingIds.add(message.id);
        }
      }
      if (!this.isCompute && message.type === "search") {
        const answer = (reply) => this.onmessage({ data: { id: message.id, ...reply } });
        watch.searches.push({ query: message.payload.query, answer });
        return;
      }
      super.postMessage(message, ...rest);
    }

    terminate() {
      if (this.isCompute) {
        watch.ended.push(this.number);
        if (watch.posts.some(post => post.worker === this.number && !watch.replies.some(reply => reply.id === post.id)))
          watch.lost.push(this.number);
      }
      super.terminate();
    }
  };
};

// Takes the place of `worker-client.js`. It logs each request at the call. A
// log of the messages to the workers would miss a request that the app
// cancels before its worker is ready.
const COUNTING_WORKER_CLIENT = `
import * as original from "./worker-client.js?original";
export const jbotciWorkerClientAssetPin = original.jbotciWorkerClientAssetPin;
export function createWorkerClient(options) {
  const client = original.createWorkerClient(options);
  return {
    ...client,
    request(channel, payload) {
      if (options.label === "compute") globalThis.__watch?.requests.push(JSON.parse(payload).type);
      return client.request(channel, payload);
    },
  };
}
`;

class CuktaPage {
  constructor(page) {
    this.page = page;
  }

  async open(path) {
    await this.page.goto(new URL(`${basePath}${path}`, appUrl).href);
  }

  heading() {
    return this.page.locator("article.cll-section-content h1");
  }

  // Waits until no request is open. The app starts a second request in the
  // same turn as the first one or after a new value of its state, so it would
  // start well within the pause.
  async settle() {
    await this.page.waitForTimeout(300);
    await this.page.waitForFunction(() => {
      const { posts, replies, ended } = window.__watch;
      return posts.every((post) => ended.includes(post.worker) || replies.some((reply) => reply.id === post.id));
    }, null, WAIT);
    await this.page.waitForTimeout(300);
  }

  async answerWebGpu() {
    await this.page.evaluate(() => window.__watch.answerWebGpu());
    await this.settle();
  }

  // What happened since the last call: the requests for pages of the book,
  // the workers that got them, and the compute workers that the app ended.
  async news() {
    return this.page.evaluate(() => {
      const { requests, posts, lost: ended } = window.__watch;
      const ofTheBook = (type) => type.startsWith("cukta-");
      const news = {
        requests: requests.splice(0).filter(ofTheBook),
        workers: [...new Set(posts.filter((post) => ofTheBook(post.type) && !post.seen).map((post) => post.worker))],
        ended: ended.slice(window.__watch.endedSeen ?? 0),
      };
      for (const post of posts) post.seen = true;
      window.__watch.endedSeen = ended.length;
      return news;
    });
  }

  async next() {
    const old = await this.heading().innerText();
    await this.page.locator(".cll-section-pager-link-next").click();
    await this.page.waitForFunction((old) => {
      const heading = document.querySelector("article.cll-section-content h1");
      return heading && heading.innerText !== old;
    }, old, WAIT);
  }

  // The embedding search with this query, once the app has sent it.
  async waitForSearch(query) {
    await this.page.waitForFunction((query) => window.__watch.searches.some((search) => search.query === query), query, WAIT);
  }

  async answerSearch(query, reply) {
    await this.page.evaluate(({ query, reply }) => {
      window.__watch.searches.findLast((search) => search.query === query).answer(reply);
    }, { query, reply });
  }

  message() {
    return this.page.locator(".cll-search-message");
  }

  cards() {
    return this.page.locator(".cll-search-result-card");
  }
}

async function withCukta(browser, body, options = {}) {
  const viewport = options.viewport ?? { width: 1280, height: 900 };
  const context = await browser.newContext({ viewport, serviceWorkers: "block" });
  await context.addInitScript(WATCH_WORKERS, options);
  await context.addInitScript(tracePaneScroll);
  await context.route(/\/worker-client\.js$/, (route) =>
    route.fulfill({ contentType: "text/javascript", body: COUNTING_WORKER_CLIENT }));
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await body(new CuktaPage(page));
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
  }
}

const hits = (...ids) => ({ ok: true, value: { hits: ids.map((id) => ({ id, score: 1 })), message: null } });

test(`${engine}: a CLL page asks the compute worker once`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  await t.test("the answer about WebGPU and each settled step keep the worker that holds the book", async () => {
    await withCukta(browser, async (cukta) => {
      await cukta.open(FIRST_SECTION);
      await cukta.heading().waitFor(WAIT);
      await cukta.settle();
      const first = await cukta.news();
      assert.deepEqual(first.requests, ["cukta-page"]);
      assert.equal(first.workers.length, 1);

      // The answer arrives after the page.
      await cukta.answerWebGpu();
      assert.deepEqual(await cukta.news(), { requests: [], workers: [], ended: [] });

      for (let step = 1; step <= STEPS; step += 1) {
        await cukta.next();
        await cukta.settle();
        assert.deepEqual(
          await cukta.news(),
          { requests: ["cukta-page"], workers: first.workers, ended: [] },
          `step ${step}`,
        );
      }
    });
  });

  await t.test("the answer about WebGPU between two steps sends no request", async () => {
    await withCukta(browser, async (cukta) => {
      await cukta.open(FIRST_SECTION);
      await cukta.heading().waitFor(WAIT);
      await cukta.next();
      await cukta.settle();
      const before = await cukta.news();
      assert.deepEqual(before.requests, ["cukta-page", "cukta-page"]);
      assert.equal(before.workers.length, 1);
      await cukta.answerWebGpu();
      await cukta.next();
      await cukta.settle();
      assert.deepEqual(await cukta.news(), { requests: ["cukta-page"], workers: before.workers, ended: [] });
    });
  });

  await t.test("fast steps send one request each and end at the last section", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open(FIRST_SECTION);
      await cukta.heading().waitFor(WAIT);
      await cukta.answerWebGpu();
      await cukta.news();
      // The first sections of chapters 2 to 7. The table of contents stays
      // while a page loads. Each click is its own turn of the page.
      const last = await page.evaluate(async (steps) => {
        const chapters = [...document.querySelectorAll(".cll-toc-tree > li > .cll-toc-row > a")].slice(1, steps + 1);
        for (const link of chapters) {
          link.click();
          await new Promise((resolve) => setTimeout(resolve));
        }
        return chapters.at(-1).getAttribute("href");
      }, STEPS);
      await page.waitForFunction(() => document.querySelector("article h1")?.innerText.startsWith("7.1."), null, WAIT);
      await cukta.settle();
      assert.equal(new URL(page.url()).pathname, last);
      const fast = await cukta.news();
      assert.deepEqual(fast.requests, Array(STEPS).fill("cukta-page"));
      // The worker of the last step stays.
      await cukta.next();
      await cukta.settle();
      const settled = await cukta.news();
      assert.deepEqual(settled, { requests: ["cukta-page"], workers: [fast.workers.at(-1)], ended: [] });
    });
  });

  await t.test("a word search in the dictionary keeps the worker that holds the book", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open(FIRST_SECTION);
      await cukta.heading().waitFor(WAIT);
      await cukta.answerWebGpu();
      const { workers } = await cukta.news();
      // All tools share the workers.
      await page.locator(`nav a[href^="${basePath}/vlacku"]`).first().click();
      const query = page.locator(".vlacku-page input.query-input");
      for (const word of ["klama", "gerku"]) {
        await query.fill(word);
        await page.locator(".dictionary-results .result-card", { hasText: word }).first().waitFor(WAIT);
        await cukta.settle();
      }
      assert.deepEqual(await cukta.news(), { requests: [], workers: [], ended: [] });
      await page.locator(`nav a[href^="${basePath}/cukta"]`).first().click();
      await cukta.heading().waitFor(WAIT);
      await cukta.settle();
      assert.deepEqual(await cukta.news(), { requests: ["cukta-page"], workers, ended: [] });
    });
  });

  await t.test("a slow first meaning search keeps its pending book request open", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open("/cukta/search?q=first");
      const held = await page.waitForFunction(() => {
        const id = window.__watch.held.keys().next().value;
        return id === undefined ? null : { id };
      }, null, WAIT);
      const { id } = await held.jsonValue();
      await held.dispose();
      await page.evaluate(() => window.__watch.answerWebGpu());
      await cukta.waitForSearch("first");
      await page.locator(".sr-only").filter({ hasText: /^Working$/ }).waitFor(WAIT);
      // Hold the search past the old update delay even if the page was already busy.
      await page.waitForTimeout(150);
      const pending = await cukta.news();
      assert.deepEqual(pending.requests, ["cukta-semantic-page"]);
      assert.deepEqual(pending.ended, []);
      assert.equal(pending.workers.length, 1);

      await page.evaluate((id) => {
        const reply = window.__watch.held.get(id);
        window.__watch.held.delete(id);
        reply();
      }, id);
      await page.getByRole("searchbox", { name: "CLL search query" }).waitFor(WAIT);
      assert.equal(await cukta.cards().count(), 0);
      assert.equal(await page.getByText("No matches found.", { exact: true }).count(), 0);
      await cukta.answerSearch("first", hits(0, 1));
      await cukta.cards().nth(1).waitFor(WAIT);
      assert.equal(await cukta.cards().count(), 2);
      assert.deepEqual(await cukta.news(), {
        requests: ["cukta-semantic-page"], workers: pending.workers, ended: [],
      });
    }, { holdPending: true });
  });

  await t.test("a meaning search shows its results, its error and the results after the error", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      // First use: the search waits for the answer about WebGPU.
      await cukta.open("/cukta/search?q=first");
      const query = page.getByRole("searchbox", { name: "CLL search query" });
      await query.waitFor(WAIT);
      assert.equal(await cukta.cards().count(), 0);
      await cukta.answerWebGpu();
      await cukta.waitForSearch("first");
      await cukta.settle();
      await cukta.answerSearch("first", hits(0, 1));
      await cukta.cards().nth(1).waitFor(WAIT);
      assert.equal(await cukta.cards().count(), 2);
      assert.match(await cukta.cards().first().innerText(), /100%/);
      await cukta.settle();
      // The final page can replace a pending page that still imports the book.
      const first = await cukta.news();
      const workers = first.workers.filter((worker) => !first.ended.includes(worker));
      // The workers that hold the book answer all requests since the last check.
      // A search sends a pending page and a final page.
      const checkSameWorkers = async (name) => {
        const news = await cukta.news();
        assert.ok(news.workers.every((worker) => workers.includes(worker)), `${name}: ${news.workers}`);
        assert.deepEqual(news.ended, [], name);
        return news.requests;
      };

      await query.fill("second");
      await cukta.waitForSearch("second");
      await cukta.settle();
      await cukta.answerSearch("second", { ok: false, error: "forced failure" });
      await cukta.message().filter({ hasText: "forced failure" }).waitFor(WAIT);
      assert.equal(await cukta.cards().count(), 0);
      await cukta.settle();
      await checkSameWorkers("the search that fails");

      await query.fill("third");
      await cukta.waitForSearch("third");
      await cukta.settle();
      await cukta.answerSearch("third", hits(2));
      await cukta.cards().first().waitFor(WAIT);
      assert.equal(await cukta.cards().count(), 1);
      assert.equal(await cukta.message().count(), 0);
      await cukta.settle();
      await checkSameWorkers("the search after the error");

      // A step from the results to a section, and the steps after it.
      await page.locator(".cll-search-result-title a").first().click();
      await cukta.heading().waitFor(WAIT);
      await cukta.settle();
      assert.deepEqual(await checkSameWorkers("from the results"), ["cukta-page"]);
      await cukta.next();
      await cukta.settle();
      assert.deepEqual(await checkSameWorkers("to the next section"), ["cukta-page"]);
    });
  });
});


test(`${engine}: meaning search restores after the final cards`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  await withCukta(browser, async (cukta) => {
    const { page } = cukta;
    const path = "/cukta/search?q=first&count=10";
    const reply = hits(...Array.from({ length: 10 }, (_, id) => id));
    const showWaitingControls = async () => {
      await page.waitForFunction(() => window.__watch.held.size > 0, null, WAIT);
      await page.evaluate(() => {
        const [id, answer] = window.__watch.held.entries().next().value;
        window.__watch.held.delete(id);
        answer();
      });
      await page.getByRole("searchbox", { name: "CLL search query" }).waitFor(WAIT);
      await page.evaluate(() => window.__watch.answerWebGpu());
      await cukta.waitForSearch("first");
      assert.equal(await cukta.cards().count(), 0);
    };
    await cukta.open(path);
    await showWaitingControls();
    await cukta.answerSearch("first", reply);
    await cukta.cards().nth(9).waitFor(WAIT);
    const key = await savePanePosition(page, BOOK_PANE, 600);

    await page.reload();
    await showWaitingControls();
    await settleScroll(page);
    const early = await paneTrace(page);
    await cukta.answerSearch("first", reply);
    await cukta.cards().nth(9).waitFor(WAIT);
    await settleScroll(page);
    assert.equal(await panePosition(page, BOOK_PANE), 600);
    assert.ok(!early.some((event) => event.kind === "write" || event.kind === "read" && event.key === key), early);
  }, { holdPending: true, viewport: { width: 1280, height: 800 } });
});
