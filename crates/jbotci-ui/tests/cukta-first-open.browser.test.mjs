// Browser tests for a CLL page whose text only the compute worker has.
//
// The page thread must never read the book, because the first read imports
// the whole book and blocks the page (#1491). A test build counts the reads
// in each Wasm instance:
//
//   DIOXUS_ASSET_ROOT=/jbotci dx build --web -p jbotci-app \
//     --features web-cll-site-probe-tests --inject-loading-scripts false \
//     --base-path /jbotci
//
// The tests also check the head of the document. The server writes the first
// title and metadata, and the page replaces them. So serve the build with
// jbotci-server, not with a static file server. A release build of the server
// takes its base path when it is compiled:
//
//   DIOXUS_ASSET_ROOT=/jbotci cargo build -r -p jbotci-server
//   IP=127.0.0.1 PORT=18800 DIOXUS_PUBLIC_PATH=<the public folder of the build> \
//     jbotci-server
//
// Set JBOTCI_TEST_URL to the root of the application, with the base path if it
// has one. Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its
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

  // The result is the title in the HTML of the server.
  async open(path) {
    const response = await this.page.goto(new URL(`${basePath}${path}`, appUrl).href);
    return /<title>([^<]*)<\/title>/.exec(await response.text())[1];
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

  // Waits until the head describes the page at `path`, and checks that it
  // describes nothing else: one tag of each kind, and all of them agree.
  async checkHead(path) {
    await this.page.waitForFunction(
      (url) =>
        Array.from(document.querySelectorAll("link[rel=canonical]")).some((tag) => tag.href === url)
        && Array.from(document.querySelectorAll("meta[property='og:title']")).some((tag) => tag.content === document.title),
      new URL(`${basePath}${path}`, appUrl).href,
      WAIT,
    );
    const head = await this.page.evaluate(() => {
      const tags = {};
      const selector = "link[rel=canonical], meta[name=description], meta[property^='og:'], meta[name^='twitter:']";
      for (const tag of document.querySelectorAll(selector)) {
        const key = tag.getAttribute("rel") ?? tag.getAttribute("name") ?? tag.getAttribute("property");
        (tags[key] ??= []).push(tag.href ?? tag.content);
      }
      return { title: document.title, tags };
    });
    const { title, tags } = head;
    for (const [key, values] of Object.entries(tags)) assert.equal(values.length, 1, `${path}: ${key}: ${values.join(" | ")}`);
    const value = (key) => tags[key]?.[0];
    for (const key of ["og:title", "twitter:title"]) assert.equal(value(key), title, `${path}: ${key}`);
    for (const key of ["og:description", "twitter:description"]) assert.equal(value(key), value("description"), `${path}: ${key}`);
    assert.ok(value("description"), path);
    // `href` is always absolute, and `content` is the text of the tag.
    assert.equal(new URL(value("og:url"), appUrl).href, value("canonical"), path);
    assert.equal(value("og:image"), value("twitter:image"), path);
    return { title, description: value("description") };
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
      const served = await cukta.open("/cukta/section/section-what-is-lojban");
      assert.ok(served.startsWith(`${CHAPTER_TITLE} 1.`), `the title of the server: ${served}`);
      await checkWaitingPage(cukta);
      assert.equal(await page.title(), served);
      await cukta.waitForHeldReply();
      await cukta.answer();
      await cukta.section().waitFor(WAIT);
      await cukta.waitForTitle(`${CHAPTER_TITLE} 1.`);
      assert.equal(await cukta.readsOnThePage(), 0, "the page reads the book");
      assert.ok((await cukta.readsInTheWorkers()) > 0, "the count sees the read in the worker");
    });
  });

  await t.test("the head that the server sent stands until the answer or a failure", async () => {
    const path = "/cukta/section/section-bridi";
    // A server that does not know its host writes URLs without an origin.
    for (const origin of ["absolute", "none"]) {
      for (const failure of [null, "forced failure"]) {
        await withCukta(browser, async (cukta) => {
          const { page } = cukta;
          await page.addInitScript(() => (window.__compute.mode = "hold"));
          if (origin === "none") {
            await page.route(new URL(`${basePath}${path}`, appUrl).href, async (route) => {
              const response = await route.fetch();
              const html = (await response.text()).replaceAll(new URL(appUrl).origin, "");
              await route.fulfill({ response, body: html });
            });
          }
          const served = await cukta.open(path);
          await checkWaitingPage(cukta);
          const waiting = await cukta.checkHead(path);
          assert.equal(waiting.title, served, origin);
          assert.ok(served.startsWith(`${CHAPTER_TITLE} 2.`), served);
          await cukta.waitForHeldReply();
          if (failure === null) {
            await cukta.answer();
            await cukta.section().waitFor(WAIT);
            assert.deepEqual(await cukta.checkHead(path), waiting);
          } else {
            await cukta.fail(failure);
            await page.locator(".spa-error", { hasText: failure }).waitFor(WAIT);
            await cukta.waitForTitle(PROVISIONAL_TITLE);
            const failed = await cukta.checkHead(path);
            assert.equal(failed.title, PROVISIONAL_TITLE);
            assert.doesNotMatch(failed.description, /loading/i);
          }
        });
      }
    }
  });

  await t.test("the head describes only the page on the screen", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      const first = "/cukta/section/section-what-is-lojban";
      await cukta.open(first);
      await cukta.section().waitFor(WAIT);
      const { title } = await cukta.checkHead(first);
      // Another section.
      const next = (await page.locator(".cll-section-pager-link-next").getAttribute("href")).slice(basePath.length);
      const heading = await cukta.section().locator("h1").innerText();
      await page.locator(".cll-section-pager-link-next").click();
      await page.waitForFunction((old) => document.querySelector("article h1")?.innerText !== old, heading, WAIT);
      await cukta.waitForTitle(CHAPTER_TITLE);
      await cukta.checkHead(next);
      // Another tool, and back.
      await page.locator(`a[href="${basePath}/settings"]:visible`).first().click();
      await page.locator(".settings-page").waitFor(WAIT);
      assert.equal((await cukta.checkHead("/settings")).title, "Settings");
      await page.goBack();
      await page.goBack();
      await cukta.waitForTitle(title);
      await cukta.checkHead(first);
    });

    // A direct visit to another tool, and then a step to a page of the book.
    for (const [path, ready, title] of [
      ["/vlacku/klama", ".dictionary-result-card, .result-card", "klama - jbotci vlacku"],
      ["/gentufa?text=mi+klama", ".gentufa-result-stack .block", "mi klama - jbotci gentufa"],
    ]) {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        assert.equal(await cukta.open(path), title);
        await page.locator(ready).first().waitFor(WAIT);
        assert.equal((await cukta.checkHead(path)).title, title);
        await page.locator(`nav a[href^="${basePath}/cukta"]`).first().click();
        await cukta.section().waitFor(WAIT);
        await cukta.waitForTitle(`${CHAPTER_TITLE} 1.`);
        await cukta.checkHead("/cukta/section/section-what-is-lojban");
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

  await t.test("a missing section shows the message, the start link, and the missing metadata", async () => {
    for (const path of ["/cukta/section/99.99", "/cukta/section/no-such-section"]) {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        await cukta.open(path);
        const main = page.locator(".cll-main");
        const message = main.getByText("CLL section not found.", { exact: true });
        await message.waitFor({ timeout: 15000 });
        const startLink = main.locator("a", { hasText: /^Start of the book$/ });
        await startLink.waitFor({ timeout: 15000 });

        assert.equal(await cukta.section().count(), 0, `${path}: must not render a section article`);
        assert.equal(await page.locator(".cll-section-pager").count(), 0, `${path}: must not render a pager`);
        assert.ok((await page.locator(".cll-toc-tree li").count()) > 0, `${path}: must keep the contents tree`);
        assert.equal(await page.locator(".cll-toc-node.current").count(), 0, `${path}: must select no contents item`);
        assert.equal(
          await startLink.getAttribute("href"),
          `${basePath}/cukta/section/section-what-is-lojban`,
        );

        const order = await main.evaluate(() => {
          const text = document.querySelector(".cll-main")?.innerText ?? "";
          return [text.indexOf("CLL section not found."), text.indexOf("Start of the book")];
        });
        assert.ok(order[0] >= 0 && order[1] > order[0], `${path}: message must precede start link`);

        const head = await cukta.checkHead(path);
        assert.equal(head.title, "jbotci CLL - missing section");
        assert.equal(head.description, "The requested CLL section was not found.");
        assert.equal(
          await page.locator("meta[property='og:image'], meta[name='twitter:image']").count(),
          0,
          `${path}: missing section must have no social image`,
        );

        const find = page.locator(".page-find-input");
        for (const query of ["CLL section not found.", "Start of the book"]) {
          await find.fill(query);
          await page.waitForFunction(
            () => document.querySelector(".page-find-count")?.textContent === "1/1",
            null,
            WAIT,
          );
        }
        await find.fill("");

        assert.equal(await cukta.readsOnThePage(), 0, `${path}: missing section must not read the book on page thread`);

        await startLink.click();
        await cukta.section().waitFor(WAIT);
        await page.waitForFunction(
          (target) => window.location.pathname === target,
          `${basePath}/cukta/section/section-what-is-lojban`,
          WAIT,
        );
        assert.match(await cukta.section().locator("h1").innerText(), /^1\.1\./);
        await page.waitForFunction(
          () => (document.querySelector(".cll-main")?.scrollTop ?? 0) === 0,
          null,
          WAIT,
        );
        assert.equal(await cukta.readsOnThePage(), 0);
      });
    }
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
          canonical: document.querySelector("link[rel=canonical]").href,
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
