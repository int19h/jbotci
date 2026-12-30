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
// These tests cover reading positions and index see links (#1499).
// Run cukta-page-requests.browser.test.mjs against the same debug web build.
//
// The server writes the first title and metadata. The page replaces them.
// Serve the app with jbotci-server. Set the base path when you build the server:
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
import { once } from "node:events";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import test from "node:test";
import {
  assertPaneWrites, BOOK_PANE, panePosition, paneTrace, savePanePosition,
  settleScroll, tracePaneScroll,
} from "./pane-scroll-browser.mjs";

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
  const compute = {
    mode: sessionStorage.getItem("test.hold-page-replies") ? "hold" : "pass",
    error: null,
    held: [],
    delivered: 0,
  };
  compute.flush = (error) => {
    for (const settle of compute.held.splice(0)) settle(error);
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
        const settle = (lateError) => {
          compute.delivered += 1;
          const error = lateError ?? (compute.mode === "fail" ? compute.error : null);
          if (error) handler({ data: { id: event.data.id, ok: false, error } });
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

async function withCukta(browser, body, viewport = { width: 1280, height: 900 }) {
  const context = await browser.newContext({ viewport, serviceWorkers: "block" });
  await context.addInitScript(tracePaneScroll);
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

const A = "/cukta/section/section-pretty-school-groupings";
const B = "/cukta/section/section-simple-sumti-kinds";
const EXAMPLE = "/cukta/section/section-mi-series";

async function heading(cukta, number) {
  const title = cukta.section().locator("h1").filter({ hasText: new RegExp(`^${number.replace(".", "\\.")}\\.`) });
  await title.waitFor(WAIT);
  return title.textContent();
}

function nextWithoutScrolling(page) {
  return page.locator(`.cll-section-pager a[href="${basePath}${B}"]`).evaluate((a) => a.click());
}

async function holdOnReload(page) {
  await page.evaluate(() => sessionStorage.setItem("test.hold-page-replies", "yes"));
  await page.reload();
  await page.evaluate(() => sessionStorage.removeItem("test.hold-page-replies"));
}

test(`${engine}: the book restores only the destination pane`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  for (const width of [1280, 390]) {
    await t.test(`reload waits for the section at width ${width}`, async () => {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        await cukta.open(A);
        const title = await heading(cukta, "5.16");
        // With no saved value the first visit starts at the top.
        assert.equal(await panePosition(page, BOOK_PANE), 0);
        await savePanePosition(page, BOOK_PANE, 1500);
        await holdOnReload(page);
        await cukta.waitForHeldReply();
        await settleScroll(page);
        const early = await paneTrace(page);
        await cukta.answer();
        await heading(cukta, "5.16");
        await settleScroll(page);
        assert.equal(await panePosition(page, BOOK_PANE), 1500);
        assert.ok(!early.some((event) => event.kind === "write" || event.kind === "window" && event.y === 1500), early);
        assertPaneWrites(await paneTrace(page), BOOK_PANE, [{ y: 1500, heading: title, path: basePath + A }]);
      }, { width, height: 800 });
    });
  }

  await t.test("the initial example fragment wins over zero, and Back uses the saved position", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      const path = `${EXAMPLE}#c7e2d1`;
      const key = `jbotci.scroll.${basePath}${EXAMPLE}`;
      await cukta.open("/settings");
      await page.evaluate((key) => sessionStorage.setItem(key, "0"), key);
      await cukta.open(path);
      await page.locator("#c7e2d1 .cll-example-title").filter({ hasText: /^Example 7\.5$/ }).waitFor(WAIT);
      await page.evaluate(() => document.fonts.ready);
      await settleScroll(page);
      const geometry = await page.locator("#c7e2d1").evaluate((example) => {
        const pane = example.closest("[data-cukta-scroll]");
        const offset = example.getBoundingClientRect().top - pane.getBoundingClientRect().top;
        return {
          offset,
          margin: parseFloat(getComputedStyle(example).scrollMarginTop),
          y: pane.scrollTop,
          maximum: pane.scrollHeight - pane.clientHeight,
        };
      });
      const target = geometry.y + geometry.offset - geometry.margin;
      const expected = Math.min(geometry.maximum, Math.max(0, Math.round(target)));
      const trace = await paneTrace(page);
      const diagnostic = JSON.stringify({ geometry, expected, trace });
      assert.ok(Math.abs(geometry.y - expected) <= 1, diagnostic);
      assert.ok(geometry.y > 0, diagnostic);
      assert.ok(!trace.some((event) => event.kind === "read" && event.key === key), diagnostic);
      assert.equal(trace.filter((event) => event.kind === "write" && event.pane === "book").length, 1, diagnostic);
      const title = await heading(cukta, "7.2");
      await savePanePosition(page, BOOK_PANE, 300);
      await page.locator(`a[href="${basePath}/settings"]:visible`).first().click();
      await page.locator(".settings-page").waitFor(WAIT);
      const beforeBack = (await paneTrace(page)).length;
      await page.goBack();
      // The old article is visible while the new request waits. An answer
      // to another request can arrive before the book page is ready.
      await page.waitForFunction(
        ({ start, path }) => window.__paneScroll.slice(start).some((event) =>
          event.kind === "write" && event.pane === "book" && event.path === path && event.y === 300),
        { start: beforeBack, path: basePath + path }, WAIT,
      );
      await settleScroll(page);
      assert.equal(await panePosition(page, BOOK_PANE), 300);
      assertPaneWrites(await paneTrace(page, beforeBack), BOOK_PANE, [{ y: 300, heading: title, path: basePath + path }]);
    });
  });

  await t.test("Next and history wait for the matching section", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open(A);
      const titleA = await heading(cukta, "5.16");
      const keyA = await savePanePosition(page, BOOK_PANE, 1500);
      await page.evaluate((key) => sessionStorage.setItem(key, "300"), `jbotci.scroll.${basePath}${B}`);
      const start = (await paneTrace(page)).length;
      await cukta.hold();
      await nextWithoutScrolling(page);
      await cukta.waitForHeldReply();
      await settleScroll(page);
      const heldNextY = await panePosition(page, BOOK_PANE);
      await cukta.answer();
      const titleB = await heading(cukta, "6.1");
      await settleScroll(page);
      assert.equal(await panePosition(page, BOOK_PANE), 0);

      await savePanePosition(page, BOOK_PANE, 300);
      const back = (await paneTrace(page)).length;
      await cukta.hold();
      await page.goBack();
      await cukta.waitForHeldReply();
      await page.locator("[data-cukta-toc-scroll]").evaluate((pane) => { pane.scrollTop = 200; });
      await settleScroll(page);
      await cukta.answer();
      await heading(cukta, "5.16");
      await settleScroll(page);
      const savedBack = await panePosition(page, BOOK_PANE);
      await page.goForward();
      await heading(cukta, "6.1");
      await settleScroll(page);

      assert.equal(heldNextY, 1500);
      assert.equal(savedBack, 1500);
      assert.equal(await panePosition(page, BOOK_PANE), 300);
      const trace = await paneTrace(page, start);
      assertPaneWrites(trace, BOOK_PANE, [
        { y: 0, heading: titleB, path: basePath + B },
        { y: 300, heading: titleB, path: basePath + B },
        { y: 1500, heading: titleA, path: basePath + A },
        { y: 300, heading: titleB, path: basePath + B },
      ]);
      assert.ok(!(await paneTrace(page, back)).some((event) => event.kind === "save" && event.key === keyA && event.heading === titleB));
    }, { width: 1280, height: 800 });
  });

  for (const outcome of ["Forward", "Settings", "worker error", "late worker error"]) {
    await t.test(`a pending Back cannot scroll after ${outcome}`, async () => {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        await cukta.open(A);
        await heading(cukta, "5.16");
        const keyA = await savePanePosition(page, BOOK_PANE, 1500);
        await nextWithoutScrolling(page);
        await heading(cukta, "6.1");
        await savePanePosition(page, BOOK_PANE, 300);
        await cukta.hold();
        await page.goBack();
        await cukta.waitForHeldReply();
        const from = (await paneTrace(page)).length;
        if (outcome === "worker error") {
          await cukta.fail("forced restore failure");
          await page.getByText("forced restore failure", { exact: true }).waitFor(WAIT);
        } else {
          await cukta.pass();
          if (outcome === "Settings") {
            await page.locator(`a[href="${basePath}/settings"]:visible`).first().click();
            await page.locator(".settings-page").waitFor(WAIT);
          } else {
            const delivered = await page.evaluate(() => window.__compute.delivered);
            await page.goForward();
            await page.waitForFunction(
              (delivered) => window.__compute.delivered > delivered, delivered, WAIT,
            );
            await heading(cukta, "6.1");
          }
          await settleScroll(page);
          const marker = (await paneTrace(page)).length;
          await page.evaluate((failure) => window.__compute.flush(failure),
            outcome === "late worker error" ? "late restore failure" : null);
          await settleScroll(page);
          assert.ok(!(await paneTrace(page, marker)).some((event) => event.kind === "write"));
          if (outcome !== "Settings") assert.equal(await panePosition(page, BOOK_PANE), 300);
        }
        await settleScroll(page);
        const events = await paneTrace(page, from);
        assert.ok(!events.some((event) => event.kind === "save" && event.key === keyA), events);
        assert.ok(!events.some((event) => event.kind === "write" && event.path === basePath + A), events);
        if (outcome === "worker error") {
          await cukta.pass();
          await page.goForward();
          await heading(cukta, "6.1");
          await page.goBack();
          await heading(cukta, "5.16");
          await settleScroll(page);
          assert.equal(await panePosition(page, BOOK_PANE), 1500);
        }
      }, { width: 1280, height: 800 });
    });
  }

  await t.test("word search restores on the final cards", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      const path = "/cukta/search?mode=valsi&q=lojban&count=10";
      await cukta.open(path);
      const card = page.locator(".cll-search-result-card").first();
      await card.waitFor(WAIT);
      await savePanePosition(page, BOOK_PANE, 600);
      await holdOnReload(page);
      await cukta.waitForHeldReply();
      await settleScroll(page);
      const early = await paneTrace(page);
      await cukta.answer();
      await card.waitFor(WAIT);
      await settleScroll(page);
      assert.equal(await panePosition(page, BOOK_PANE), 600);
      assert.ok(!early.some((event) => (event.kind === "write" || event.kind === "window") && event.y === 600), early);
    });
  });
});

test(`${engine}: history loads a fresh book document at the saved position`, { skip: !appUrl }, async (t) => {
  const server = createServer((_, response) => {
    response.writeHead(200, { "Content-Type": "text/html" });
    response.end("<!doctype html><title>Other site</title>");
  });
  server.listen(0, "127.0.0.1");
  t.after(() => new Promise((done) => server.close(done)));
  await once(server, "listening");
  const away = `http://127.0.0.1:${server.address().port}/`;
  const browser = await launch();
  t.after(() => browser.close());
  const path = basePath + EXAMPLE + "#c7e2d1";
  const bookUrl = new URL(path, appUrl).href;
  const key = `jbotci.scroll.${basePath}${EXAMPLE}`;

  for (const [name, forward, saved] of [
    ["Back with a saved position", false, 1200],
    ["Forward with a saved position", true, 1000],
    ["Back with a saved zero", false, 0],
    ["Back with a missing key", false, null],
  ]) {
    await t.test(name, async () => {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        await page.addInitScript(({ bookUrl, key }) => {
          if (location.href !== bookUrl) return;
          window.__bookEntryScroll = sessionStorage.getItem(key);
          addEventListener("pageshow", (event) => { window.__bookPageResumed = event.persisted; });
          // Ask the browser to discard the document when leaving it.
          addEventListener("unload", () => {});
        }, { bookUrl, key });
        if (forward) await page.goto(away);
        await cukta.open(EXAMPLE + "#c7e2d1");
        const title = await heading(cukta, "7.2");
        await page.waitForFunction(() => window.__paneScroll.some(
          (event) => event.kind === "write" && event.pane === "book" && event.y > 0,
        ), null, WAIT);
        await settleScroll(page);
        if (saved === null) await page.evaluate((key) => sessionStorage.removeItem(key), key);
        else await savePanePosition(page, BOOK_PANE, saved);
        const departure = await page.evaluate(() => performance.timeOrigin);

        if (forward) await page.goBack({ ...WAIT, waitUntil: "commit" });
        else await page.goto(away);
        assert.equal(page.url(), away);
        if (forward) await page.goForward({ ...WAIT, waitUntil: "commit" });
        else await page.goBack({ ...WAIT, waitUntil: "commit" });
        await page.waitForURL(bookUrl, { ...WAIT, waitUntil: "commit" });
        await page.waitForFunction(() => typeof window.__bookPageResumed === "boolean", null, WAIT);
        const arrival = await page.evaluate(() => ({
          document: performance.timeOrigin,
          type: performance.getEntriesByType("navigation")[0]?.type,
          resumed: window.__bookPageResumed,
          saved: window.__bookEntryScroll,
        }));
        assert.notEqual(arrival.document, departure);
        assert.equal(arrival.type, "back_forward");
        assert.equal(arrival.resumed, false);
        assert.equal(arrival.saved, saved === null ? null : String(saved));

        await heading(cukta, "7.2");
        await page.waitForFunction(() => window.__paneScroll.some(
          (event) => event.kind === "write" && event.pane === "book",
        ), null, WAIT);
        await settleScroll(page);
        assertPaneWrites(await paneTrace(page), BOOK_PANE, [{ y: saved ?? 0, heading: title, path }]);
        assert.equal(await panePosition(page, BOOK_PANE), saved ?? 0);
      });
    });
  }
});

test(`${engine}: a reader can take over while the example waits for fonts`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  await withCukta(browser, async (cukta) => {
    const { page } = cukta;
    await cukta.open(`${EXAMPLE}#c7e2d1`);
    await page.locator("#c7e2d1 .cll-example-title").waitFor(WAIT);
    await page.addInitScript(() => {
      const fonts = document.fonts;
      let release;
      const pending = new Promise((resolve) => { release = resolve; });
      let held = true;
      window.__releaseBookFonts = () => { held = false; release(); };
      window.__actualBookFontsReady = () => fonts.ready;
      Object.defineProperty(document, "fonts", {
        get: () => ({
          get status() { return held ? "loading" : fonts.status; },
          get ready() { return held ? pending : fonts.ready; },
        }),
      });
    });
    await page.reload();
    await page.locator("#c7e2d1 .cll-example-title").waitFor(WAIT);
    await page.evaluate(() => window.__actualBookFontsReady());
    await settleScroll(page);
    assertPaneWrites(await paneTrace(page), BOOK_PANE, []);
    await savePanePosition(page, BOOK_PANE, 400);
    await settleScroll(page);
    await savePanePosition(page, BOOK_PANE, 450);
    const afterReader = (await paneTrace(page)).length;
    await page.evaluate(() => window.__releaseBookFonts());
    await settleScroll(page);
    assert.equal(await panePosition(page, BOOK_PANE), 450);
    assertPaneWrites((await paneTrace(page)).slice(afterReader), BOOK_PANE, []);
  });
});

async function indexGroups(cukta) {
  const { page } = cukta;
  const row = (key) => page.locator(".cll-index-entry").filter({
    has: page.locator(".cll-index-key").filter({ hasText: new RegExp(`^${key}$`) }),
  });
  const groups = row("groups");
  const see = row("masses").locator("a.cll-index-see-target");
  await see.waitFor(WAIT);
  const hash = `#${await groups.getAttribute("id")}`;
  assert.equal(hash, "#cll-index-entry-1746");
  assert.equal(await see.getAttribute("href"), hash);
  assert.equal(await page.locator(`.cll-index-entry${hash}`).count(), 1);
  return { groups, hash, see };
}

async function requireGroupsAtTop(page, groups, hash) {
  await page.waitForFunction((hash) => {
    if (location.hash !== hash) return false;
    const row = document.getElementById(hash.slice(1));
    const pane = row?.closest("[data-cukta-scroll]");
    if (!pane) return false;
    return Math.abs(row.getBoundingClientRect().top - pane.getBoundingClientRect().top) <= 1;
  }, hash, WAIT);
  await settleScroll(page);
  const rect = await groups.evaluate((row) => {
    const { top, bottom } = row.getBoundingClientRect();
    const pane = row.closest("[data-cukta-scroll]").getBoundingClientRect();
    return { top, bottom, paneTop: pane.top, paneBottom: pane.bottom };
  });
  assert.ok(Math.abs(rect.top - rect.paneTop) <= 1 && rect.bottom <= rect.paneBottom, JSON.stringify(rect));
}

async function centerMasses(page, see) {
  await see.evaluate((link) => link.scrollIntoView({ block: "center" }));
  const y = await panePosition(page, BOOK_PANE);
  assert.ok(y > 0);
  const key = `jbotci.scroll.${basePath}/cukta/index`;
  await page.waitForFunction(
    ({ key, y }) => sessionStorage.getItem(key) === String(y), { key, y }, WAIT,
  );
  return key;
}

test(`${engine}: an index see link keeps its target at the top`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  for (const action of ["fresh click", "saved click", "Enter", "repeated hash"]) {
    await t.test(action, async () => {
      await withCukta(browser, async (cukta) => {
        const { page } = cukta;
        await cukta.open("/cukta/index");
        const { groups, hash, see } = await indexGroups(cukta);
        let key = `jbotci.scroll.${basePath}/cukta/index`;
        if (action === "repeated hash") {
          await see.evaluate((link) => link.click());
          await page.waitForFunction((hash) => location.hash === hash, hash, WAIT);
          await settleScroll(page);
        }
        if (action !== "fresh click") {
          key = await centerMasses(page, see);
        }
        if (action === "Enter") await see.focus();
        const length = await page.evaluate(() => history.length);
        const from = (await paneTrace(page)).length;
        if (action === "Enter") {
          await see.press("Enter");
        } else {
          await see.evaluate((link) => link.click());
        }
        await requireGroupsAtTop(page, groups, hash);
        assert.equal(new URL(page.url()).pathname, `${basePath}/cukta/index`);
        assert.equal(await page.evaluate(() => history.length), length + (action === "repeated hash" ? 0 : 1));
        const events = await paneTrace(page, from);
        const reads = events.filter((event) => event.kind === "read" && event.key === key);
        assert.deepEqual(reads, []);
        const writes = events.filter((event) => event.kind === "write" && event.pane === "book");
        assert.deepEqual(writes.map(({ path, y }) => ({ path, y })), [{
          path: `${basePath}/cukta/index${hash}`,
          y: await panePosition(page, BOOK_PANE),
        }]);
        assert.equal(await cukta.readsOnThePage(), 0);
      });
    });
  }

  await t.test("the direct anchor and its history entry use different choices", async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open("/cukta/index#cll-index-entry-1746");
      const { groups, hash } = await indexGroups(cukta);
      await requireGroupsAtTop(page, groups, hash);
      const position = await panePosition(page, BOOK_PANE);
      assert.ok(position > 0);
      const key = `jbotci.scroll.${basePath}/cukta/index`;
      await page.waitForFunction(
        ({ key, position }) => sessionStorage.getItem(key) === String(position), { key, position }, WAIT,
      );
      await groups.getByRole("link", { name: /6\.3/ }).first().click();
      await heading(cukta, "6.3");
      await page.goBack();
      await groups.waitFor(WAIT);
      await settleScroll(page);
      assert.equal(new URL(page.url()).hash, hash);
      assert.equal(await panePosition(page, BOOK_PANE), position);
      await page.goForward();
      await heading(cukta, "6.3");
    });
  });

  await t.test("Ctrl-click opens the same anchor in a new tab", { skip: engine !== "chromium" }, async () => {
    await withCukta(browser, async (cukta) => {
      const { page } = cukta;
      await cukta.open("/cukta/index");
      const { hash, see } = await indexGroups(cukta);
      await centerMasses(page, see);
      const y = await panePosition(page, BOOK_PANE);
      const url = page.url();
      const popup = page.context().waitForEvent("page", WAIT);
      await see.click({ modifiers: ["Control"] });
      const next = await popup;
      try {
        const other = new CuktaPage(next);
        const { groups } = await indexGroups(other);
        await requireGroupsAtTop(next, groups, hash);
        assert.equal(new URL(next.url()).pathname, `${basePath}/cukta/index`);
        assert.equal(page.url(), url);
        assert.equal(await panePosition(page, BOOK_PANE), y);
      } finally {
        await next.close();
      }
    });
  });
});
