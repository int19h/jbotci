// Browser tests for a CLL page whose text only the compute worker has.
//
// The page thread must never read the book, because the first read imports
// the whole book and blocks the page (#1491). A test build counts the reads
// in each Wasm instance:
//
//   dx build --web -p jbotci-app --features web-cll-site-probe-tests \
//     --inject-loading-scripts false --base-path jbotci
//
// Serve that build and set JBOTCI_TEST_URL to its root, with the base path if
// it has one. Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its
// module path. Set JBOTCI_TEST_BROWSER (chromium, firefox or webkit) and, if
// needed, JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const LOADING = "Loading CLL page.";
const PROVISIONAL_TITLE = "jbotci CLL";
const CHAPTER_TITLE = "The Contemporary Lojban Language - Chapter";
const WAIT = { timeout: 120000 };

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

// Runs in the page before the app. `__compute.mode` says what happens to a
// reply of a compute worker: it passes, it waits in `__compute.held`, or a
// failure arrives in its place. A held reply still arrives after the app ends
// its worker, as a reply that was already on its way does.
//
// The app can ask twice for one page, for example when it learns about WebGPU
// after the first request. It then ignores the first reply. So a test settles
// all held replies and the later ones in the same way.
const CONTROL_COMPUTE_REPLIES = () => {
  const NativeWorker = window.Worker;
  const compute = { mode: "pass", error: null, held: [] };
  compute.flush = () => {
    for (const settle of compute.held.splice(0)) settle();
  };
  window.__compute = compute;
  window.Worker = class extends NativeWorker {
    constructor(url, options) {
      super(url, options);
      this.isCompute = String(url).includes("compute-worker");
    }

    set onmessage(handler) {
      super.onmessage = (event) => {
        if (!this.isCompute || event.data?.kind === "ready") {
          handler(event);
          return;
        }
        const settle = () => {
          if (compute.mode === "fail") handler({ data: { id: event.data.id, ok: false, error: compute.error } });
          else handler(event);
        };
        if (compute.mode === "hold") compute.held.push(settle);
        else settle();
      };
    }
  };
};

class CuktaPage {
  constructor(page) {
    this.page = page;
  }

  async open(path) {
    await this.page.goto(new URL(`${basePath}${path}`, appUrl).href);
  }

  section() {
    return this.page.locator("article.cll-section-content");
  }

  // From now on, each reply waits.
  async hold() {
    await this.page.evaluate(() => (window.__compute.mode = "hold"));
  }

  // From now on, each reply passes. The held ones still wait.
  async pass() {
    await this.page.evaluate(() => (window.__compute.mode = "pass"));
  }

  async waitForHeldReply() {
    await this.page.waitForFunction(() => window.__compute.held.length > 0, null, WAIT);
  }

  // The held replies and each later one arrive.
  async answer() {
    await this.page.evaluate(() => {
      window.__compute.mode = "pass";
      window.__compute.flush();
    });
  }

  // `error` arrives in place of the held replies and of each later one.
  async fail(error) {
    await this.page.evaluate((error) => {
      Object.assign(window.__compute, { mode: "fail", error });
      window.__compute.flush();
    }, error);
  }

  // The reads of the book in the Wasm instance of the page. The app module is
  // already loaded, so the import gives the running instance.
  async readsOnThePage() {
    return this.page.evaluate(async () => {
      const app = await import(window.JBOTCI_WEB_BOOTSTRAP.mainModuleUrl);
      return app.jbotciCllSiteAccessCount();
    });
  }

  // The reads of the book in the compute workers that still run.
  async readsInTheWorkers() {
    const moduleUrl = await this.page.evaluate(() => window.JBOTCI_WEB_BOOTSTRAP.mainModuleUrl);
    let reads = 0;
    for (const worker of this.page.workers()) {
      if (!worker.url().includes("compute-worker")) continue;
      reads += await worker.evaluate(async (moduleUrl) => {
        const app = await import(moduleUrl);
        return app.jbotciCllSiteAccessCount();
      }, moduleUrl);
    }
    return reads;
  }

  async waitForTitle(prefix) {
    await this.page.waitForFunction((prefix) => document.title.startsWith(prefix), prefix, WAIT);
  }

  // The table of contents stays while the next page loads.
  async clickContents(path) {
    await this.page.locator(`.cll-toc-scroll a[href="${basePath}${path}"]`).first().click();
  }

  // Whether the element with `id` is in the viewport.
  async waitUntilInView(id) {
    await this.page.waitForFunction((id) => {
      const rect = document.getElementById(id)?.getBoundingClientRect();
      return rect && rect.bottom > 0 && rect.top < window.innerHeight;
    }, id, WAIT);
  }
}

async function withCukta(browser, body) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  await context.addInitScript(CONTROL_COMPUTE_REPLIES);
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

// The page draws, and it takes input, while the reply waits.
async function checkWaitingPage(cukta) {
  const { page } = cukta;
  await page.locator(".spa-error", { hasText: LOADING }).waitFor(WAIT);
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  const find = page.locator(".page-find-input");
  await find.fill("CLL");
  await page.waitForFunction(() => document.querySelector(".page-find-count")?.textContent === "1/1", null, WAIT);
  await find.fill("");
  assert.equal(await cukta.section().count(), 0);
  assert.equal(await cukta.readsOnThePage(), 0, "the waiting page reads the book");
}

test(`${engine}: a CLL page opens without the book on the page thread`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  await t.test("a direct visit paints and takes input while the worker loads the book", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await page.addInitScript(() => (window.__compute.mode = "hold"));
      await cukta.open("/cukta/section/section-what-is-lojban");
      await checkWaitingPage(cukta);
      assert.equal(await page.title(), PROVISIONAL_TITLE);
      await cukta.waitForHeldReply();
      await cukta.answer();
      await cukta.section().waitFor(WAIT);
      await cukta.waitForTitle(`${CHAPTER_TITLE} 1.`);
      assert.equal(await cukta.readsOnThePage(), 0, "the page reads the book");
      assert.ok((await cukta.readsInTheWorkers()) > 0, "the count sees the read in the worker");
    });
  });

  await t.test("the title that the server sent stands until the answer or a failure", async () => {
    const path = `${basePath}/cukta/section/section-what-is-lojban`;
    for (const failure of [null, "forced failure"]) {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        await page.addInitScript(() => (window.__compute.mode = "hold"));
        const canonical = new URL(path, appUrl).href;
        await page.route(canonical, async (route) => {
          const response = await route.fetch();
          const html = (await response.text())
            .replace(/<title>[^<]*<\/title>/, "<title>Title from the server</title>")
            .replace("</head>", `<link data-jbotci-meta="1" rel="canonical" href="${canonical}"></head>`);
          await route.fulfill({ response, body: html });
        });
        await cukta.open("/cukta/section/section-what-is-lojban");
        await checkWaitingPage(cukta);
        assert.equal(await page.title(), "Title from the server");
        await cukta.waitForHeldReply();
        if (failure === null) await cukta.answer();
        else await cukta.fail(failure);
        await cukta.waitForTitle(failure === null ? `${CHAPTER_TITLE} 1.` : PROVISIONAL_TITLE);
      });
    }
  });

  await t.test("a first open from another page paints while the worker loads the book", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open("/settings");
      await page.locator(".settings-page").waitFor(WAIT);
      await cukta.hold();
      await page.locator(`nav a[href^="${basePath}/cukta"]`).first().click();
      await checkWaitingPage(cukta);
      await cukta.waitForHeldReply();
      await cukta.answer();
      await cukta.section().waitFor(WAIT);
      await cukta.waitForTitle(`${CHAPTER_TITLE} 1.`);
      assert.equal(await cukta.readsOnThePage(), 0);
    });
  });

  await t.test("examples, links, the index, search and scripts come from the reply", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      // A direct visit to an example scrolls to it.
      await cukta.open("/cukta/section/section-mi-series#c7e2d1");
      const example = page.locator("figure#c7e2d1");
      await example.waitFor(WAIT);
      assert.equal(await example.locator(".cll-example-title").innerText(), "Example 7.5");
      await cukta.waitUntilInView("c7e2d1");
      // Another script draws the same example.
      const latin = await example.innerText();
      await page.locator('button[aria-label="Cyrillic orthography"]:visible').first().click();
      await page.waitForFunction((latin) => document.getElementById("c7e2d1").innerText !== latin, latin, WAIT);
      assert.match(await example.innerText(), /\p{Script=Cyrillic}/u);
      await page.locator('button[aria-label="Latin orthography"]:visible').first().click();
      await page.waitForFunction((latin) => document.getElementById("c7e2d1").innerText === latin, latin, WAIT);

      // A link that names an example by its old ID.
      await cukta.open("/cukta/section/section-sets");
      await cukta.section().waitFor(WAIT);
      const alias = page.locator(`article a[href="${basePath}/cukta/section/section-sets#c6e4d5"]`).first();
      await alias.click();
      await cukta.waitUntilInView("c6e4d5");

      // The first section of a chapter shows the text before it.
      await cukta.open("/cukta/section/section-bridi");
      await page.locator(".cll-chapter-prelude img").first().waitFor(WAIT);

      // A reference that the book does not have shows the first section, and
      // its title says so.
      await cukta.open("/cukta/section/no-such-section");
      await cukta.section().waitFor(WAIT);
      await cukta.waitForTitle("jbotci CLL - missing section");

      await cukta.open("/cukta/index");
      const see = page.locator("a.cll-index-see-target").first();
      await see.waitFor(WAIT);
      const href = await see.getAttribute("href");
      assert.equal(await page.locator(`.cll-index-entry${href}`).count(), 1, href);
      await see.click();
      await page.waitForFunction((href) => window.location.hash === href, href, WAIT);

      await cukta.open("/cukta/search?mode=valsi&q=klama");
      await page.locator(".cll-search-result-title a").first().waitFor(WAIT);
      assert.equal(await cukta.readsOnThePage(), 0);
    });
  });

  await t.test("a late answer for another section changes nothing", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open("/cukta/section/section-bridi");
      await cukta.section().waitFor(WAIT);
      await cukta.waitForTitle(`${CHAPTER_TITLE} 2.`);
      // Section A of chapter 1, whose answer waits.
      await cukta.hold();
      await cukta.clickContents("/cukta/section/section-what-is-lojban");
      await cukta.waitForHeldReply();
      // The page of chapter 2 stays, and its title does not name chapter 1.
      assert.equal(await page.title(), PROVISIONAL_TITLE);
      assert.match(await cukta.section().locator("h1").innerText(), /^2\.1\./);
      // Section B of chapter 7.
      await cukta.pass();
      const target = await page
        .locator(".cll-toc-tree > li:nth-child(7) > .cll-toc-row > a")
        .getAttribute("href");
      await cukta.clickContents(target.slice(basePath.length));
      await cukta.waitForTitle(`${CHAPTER_TITLE} 7.`);
      const shown = () =>
        page.evaluate(() => ({
          title: document.title,
          canonical: document.querySelector("link[rel=canonical][data-jbotci-meta]").href,
          content: document.querySelector("article.cll-section-content").innerHTML,
          scroll: document.querySelector("[data-app-scroll]").scrollTop + window.scrollY,
        }));
      assert.match(await cukta.section().locator("h1").innerText(), /^7\.1\./);
      await page.locator(".cll-section-pager").scrollIntoViewIfNeeded();
      await page.waitForTimeout(500);
      const before = await shown();
      await cukta.answer();
      await page.waitForTimeout(500);
      assert.deepEqual(await shown(), before);
      assert.ok(before.canonical.endsWith(target), before.canonical);
    });
  });

  await t.test("a failed and a cancelled request leave no title, and a new request works", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      const visitSettings = async () => {
        await page.locator(`a[href="${basePath}/settings"]:visible`).first().click();
        await page.locator(".settings-page").waitFor(WAIT);
      };
      const visitCukta = () => page.locator(`nav a[href^="${basePath}/cukta"]`).first().click();

      await cukta.open("/cukta/section/section-bridi");
      await cukta.section().waitFor(WAIT);
      await cukta.waitForTitle(`${CHAPTER_TITLE} 2.`);
      await cukta.hold();
      await cukta.clickContents("/cukta/section/section-what-is-lojban");
      await cukta.waitForHeldReply();
      await cukta.fail("forced failure");
      await page.locator(".spa-error", { hasText: "forced failure" }).waitFor(WAIT);
      await page.waitForTimeout(300);
      assert.equal(await page.title(), PROVISIONAL_TITLE);
      assert.equal(await cukta.section().count(), 0);

      // The next request waits, and the visit to another page cancels it.
      await visitSettings();
      await cukta.hold();
      await visitCukta();
      await cukta.waitForHeldReply();
      await visitSettings();
      assert.equal(await page.title(), "Settings");
      await cukta.answer();
      await page.waitForTimeout(300);
      assert.equal(await page.title(), "Settings");

      await visitCukta();
      await cukta.waitForTitle(`${CHAPTER_TITLE} 1.`);
      assert.match(await cukta.section().locator("h1").innerText(), /^1\.1\./);
      assert.equal(await cukta.readsOnThePage(), 0);
    });
  });
});
