// Browser tests for page find.
//
// Set JBOTCI_TEST_URL to a served debug web build. Set
// JBOTCI_PAGE_FIND_HOST_URL to a page on the same server that loads the
// stylesheet of that build and has an empty #main element, and serve the
// wasm-bindgen output of the `browser_page_find` example (feature
// `web-page-find-tests`) under /harness/ on that server. Install
// playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path. Set
// JBOTCI_TEST_BROWSER (chromium, firefox or webkit) and, if needed,
// JBOTCI_TEST_EXECUTABLE for the browser under test.
//
// The expected results come from the fixtures and from the unmarked page:
// each case names the regions that find covers, the regions that it skips
// and the elements whose text forms one run. The leaf IDs of the product are
// never the source of an expected count or of membership. Only the keyed
// repaint case reads them, to check that a repaint keeps them the same. A
// result that crosses elements has one mark per element, all with the same
// index.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const appUrl = process.env.JBOTCI_TEST_URL;
const hostUrl = process.env.JBOTCI_PAGE_FIND_HOST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const WIDTHS = [1280, 390];

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

// Page helpers. They run in the page, so they read the DOM as it is.
const PAGE_HELPERS = () => {
  // Select `range` and send a copy event with its own clipboard data, as a
  // browser does for Ctrl+C. The result is whether a listener took over the
  // copy, and the text that it put on the clipboard.
  window.__copyRange = (range) => {
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    const start = range.startContainer;
    const target = start.nodeType === Node.ELEMENT_NODE ? start : start.parentElement;
    const clipboardData = new DataTransfer();
    const event = new ClipboardEvent("copy", { bubbles: true, cancelable: true, composed: true, clipboardData });
    target.dispatchEvent(event);
    // Firefox gives the event a copy of the data, not the object above, so
    // the listener writes to the copy that the event holds.
    return { prevented: event.defaultPrevented, text: event.clipboardData.getData("text/plain") };
  };
  window.__pageFind = {
    marks() {
      return Array.from(document.querySelectorAll("mark[data-page-find-match-index]"), (mark) => ({
        index: Number(mark.dataset.pageFindMatchIndex),
        text: mark.textContent,
        active: mark.getAttribute("aria-current") === "true",
      }));
    },
    counter() {
      return document.querySelector(".page-find-count")?.textContent ?? "";
    },
    // The eligible text of the page: one unit per run, and one unit per
    // text node outside a run. `labels` are the distinct trimmed texts of
    // the eligible text nodes.
    units(fixture) {
      const units = [];
      const labels = new Set();
      let current = null;
      for (const region of document.querySelectorAll(fixture.region)) {
        const walker = document.createTreeWalker(region, NodeFilter.SHOW_TEXT);
        for (let node = walker.nextNode(); node; node = walker.nextNode()) {
          const parent = node.parentElement;
          if (!parent || fixture.excluded.some((selector) => parent.closest(selector))) continue;
          if (!node.data) continue;
          const run = fixture.runs.length ? parent.closest(fixture.runs.join(",")) : null;
          if (run && current && current.run === run) {
            current.text += node.data;
          } else {
            current = { run, text: node.data };
            units.push(current);
          }
          if (!run) current = null;
          const label = node.data.trim();
          if (label) labels.add(label);
        }
      }
      return { units: units.map((unit) => unit.text), labels: Array.from(labels) };
    },
    // Is the active mark inside the viewport?
    activeInView() {
      const mark = document.querySelector('mark[aria-current="true"]');
      if (!mark) return false;
      const rect = mark.getBoundingClientRect();
      return rect.bottom > 0 && rect.top < window.innerHeight && rect.right > 0 && rect.left < window.innerWidth;
    },
  };
};

// The page-find fold of `text`: Unicode compatibility normalization (NFKC),
// then the lowercase form of each character. It uses the browser's own
// Unicode functions, so it checks the product fold instead of repeating it.
function pageFindFold(text) {
  return Array.from(text.normalize("NFKC"), (character) => character.toLowerCase()).join("");
}

// Non-overlapping occurrences of `query` in `text`, after the page-find fold.
function occurrences(text, query) {
  const haystack = pageFindFold(text);
  const needle = pageFindFold(query);
  let count = 0;
  for (let at = haystack.indexOf(needle); at >= 0; at = haystack.indexOf(needle, at + needle.length)) count += 1;
  return count;
}

function expectedCount(units, query) {
  return units.reduce((sum, unit) => sum + occurrences(unit, query), 0);
}

// The result indexes of the marks, with the repeated index of a crossing
// result collapsed.
function resultOrder(marks) {
  return marks.map((mark) => mark.index).filter((index, position, all) => position === 0 || all[position - 1] !== index);
}

function range(count) {
  return Array.from({ length: count }, (_, index) => index);
}

// The largest gap between a Find mark and the letter or mark beside it.
// A flex gap between those pieces is a gap inside the word.
async function markSiblingGap(locator) {
  return locator.evaluate((root) => {
    const marks = Array.from(root.querySelectorAll("mark[data-page-find-match-index]"));
    let gap = 0;
    for (const mark of marks) {
      const box = mark.getBoundingClientRect();
      for (const node of [mark.previousSibling, mark.nextSibling]) {
        if (!node) continue;
        let rect = null;
        if (node.nodeType === Node.TEXT_NODE) {
          if (node.data.length === 0) continue;
          const range = document.createRange();
          range.selectNodeContents(node);
          rect = range.getBoundingClientRect();
        } else if (node.nodeType === Node.ELEMENT_NODE) {
          rect = node.getBoundingClientRect();
        }
        if (!rect || (rect.width === 0 && rect.height === 0)) continue;
        const space = rect.left >= box.left ? rect.left - box.right : box.left - rect.right;
        if (space > gap) gap = space;
      }
    }
    return { marks: marks.length, gap };
  });
}

// One page under test. `pump` drives the renderer of the test host; the
// app runs on its own.
class FindPage {
  constructor(page, pump) {
    this.page = page;
    this.pump = pump;
  }

  async settle() {
    if (this.pump) await this.page.evaluate(() => window.__host.pump());
  }

  // Wait until `predicate(arg)` holds in the page.
  async until(predicate, arg, message) {
    const deadline = Date.now() + 30000;
    for (;;) {
      await this.settle();
      if (await this.page.evaluate(predicate, arg)) return;
      if (Date.now() > deadline) throw new Error(`timed out: ${message}`);
      await new Promise((resolve) => setTimeout(resolve, this.pump ? 5 : 20));
    }
  }

  async state() {
    return this.page.evaluate(() => ({
      counter: window.__pageFind.counter(),
      marks: window.__pageFind.marks(),
      query: document.querySelector(".page-find-input").value,
    }));
  }

  async clear() {
    await this.page.locator(".page-find-input").fill("");
    await this.until(() => window.__pageFind.counter() === "" && !document.querySelector("mark[data-page-find-match-index]"), null, "clear");
  }

  // Type `query` after clearing the old one, and wait for its counter.
  async find(query) {
    await this.clear();
    await this.page.locator(".page-find-input").fill(query);
    await this.until(() => window.__pageFind.counter() !== "", null, `counter for ${query}`);
    return this.state();
  }

  async units(fixture) {
    return this.page.evaluate((fixture) => window.__pageFind.units(fixture), fixture);
  }

  async key(key) {
    await this.page.locator(".page-find-input").press(key);
    await this.settle();
  }
}

// Check one query: its counter, its result order, the text of each result,
// and, if given, the result count, the mark indexes and the mark texts.
function checkFound(state, query, expected = {}) {
  const count = state.marks.length === 0 && state.counter === "0/0" ? 0 : Number(state.counter.split("/")[1]);
  if (expected.count !== undefined) {
    assert.equal(count, expected.count, `${query}: counter ${state.counter}${expected.where ? ` in ${expected.where}` : ""}`);
  }
  if (count === 0) {
    assert.equal(state.counter, "0/0", query);
    assert.deepEqual(state.marks, [], query);
  }
  assert.deepEqual(resultOrder(state.marks), range(count), `${query}: mark order`);
  const texts = range(count).map((index) =>
    state.marks.filter((mark) => mark.index === index).map((mark) => mark.text).join(""),
  );
  for (const text of texts) {
    if (!expected.wholeMarks) assert.equal(pageFindFold(text), pageFindFold(state.query), `${query}: marked text`);
  }
  if (expected.marks) assert.deepEqual(state.marks.map((mark) => mark.index), expected.marks, `${query}: marks`);
  if (expected.texts) assert.deepEqual(state.marks.map((mark) => mark.text), expected.texts, `${query}: mark texts`);
  return count;
}

// Every query in the sweep: each distinct label of the unmarked page, and
// the negative queries of its excluded regions. The expected count comes
// from the unmarked page.
async function sweep(findPage, fixture) {
  await findPage.clear();
  const { units, labels } = await findPage.units(fixture);
  assert.ok(labels.length > 0, `${fixture.name}: no eligible labels`);
  for (const label of labels) {
    const state = await findPage.find(label);
    const count = expectedCount(units, label);
    const where = units.filter((unit) => occurrences(unit, label) > 0).map((unit) => JSON.stringify(unit.slice(0, 60)));
    checkFound(state, label, { count, where: where.join(", ") });
  }
  assert.ok(fixture.negatives.length > 0, `${fixture.name}: no negative queries`);
  for (const { text, within } of fixture.negatives) {
    assert.equal(expectedCount(units, text), 0, `${fixture.name}: ${text} is in the eligible text`);
    // The text must be on the page, in the excluded element that the
    // fixture names, or the negative query proves nothing.
    const present = await findPage.page.evaluate(
      ([text, within]) =>
        Array.from(document.querySelectorAll(within)).some((element) =>
          `${element.textContent}${element.value ?? ""}`.includes(text),
        ),
      [text, within],
    );
    assert.ok(present, `${fixture.name}: the excluded text ${text} is in ${within}`);
    checkFound(await findPage.find(text), text, { count: 0 });
  }
  await findPage.clear();
  return labels.length;
}

// After a change made while find is active: the marks follow the result
// order, each result shows the query, and the count equals the count on
// the unmarked page.
async function checkNoObsoleteMarks(findPage, fixture, query) {
  const state = await findPage.state();
  assert.equal(state.query, query);
  const count = checkFound(state, query);
  await findPage.clear();
  const { units } = await findPage.units(fixture);
  assert.equal(count, expectedCount(units, query), `${fixture.name}: ${query} after the change`);
  await findPage.find(query);
}

// The label with the most results on the unmarked page, with at least two
// and at most 40, so that navigation has something to wrap.
async function navigationQuery(findPage, fixture) {
  const { units, labels } = await findPage.units(fixture);
  let best = null;
  for (const label of labels) {
    const count = expectedCount(units, label);
    if (count >= 2 && count <= 40 && (!best || count > best.count)) best = { label, count };
  }
  assert.ok(best, `${fixture.name}: no label has two results`);
  return best.label;
}

// Visit every result with Enter, Shift-Enter and the buttons, with wrap.
async function navigate(findPage, query) {
  const { page } = findPage;
  const found = await findPage.find(query);
  const count = checkFound(found, query);
  assert.ok(count >= 2, `${query} needs at least two results, found ${count}`);
  const expectActive = async (active, how) => {
    await findPage.until(
      (active) => {
        const marks = window.__pageFind.marks().filter((mark) => mark.active);
        return marks.length > 0 && marks.every((mark) => mark.index === active);
      },
      active,
      `${query}: ${how} to ${active}`,
    );
    assert.equal((await findPage.state()).counter, `${active + 1}/${count}`, `${query}: ${how}`);
    await findPage.until(() => window.__pageFind.activeInView(), null, `${query}: scroll to ${active}`);
  };
  for (let step = 0; step <= count; step += 1) {
    await findPage.key("Enter");
    await expectActive(step % count, "Enter");
  }
  // Enter visited every result and wrapped back to the first one.
  await findPage.key("Shift+Enter");
  await expectActive(count - 1, "Shift-Enter wrap");
  await findPage.key("Shift+Enter");
  await expectActive(count - 2, "Shift-Enter");
  await page.locator(".page-find-next").click();
  await findPage.settle();
  await expectActive(count - 1, "Next");
  await page.locator(".page-find-next").click();
  await findPage.settle();
  await expectActive(0, "Next wrap");
  await page.locator(".page-find-prev").click();
  await findPage.settle();
  await expectActive(count - 1, "Previous wrap");
  await findPage.key("Escape");
  await findPage.until(
    () => document.querySelector(".page-find-input").value === "" && window.__pageFind.marks().length === 0,
    null,
    `${query}: Escape clears`,
  );
}

async function withPage(browser, width, body) {
  const context = await browser.newContext({ viewport: { width, height: 900 } });
  await context.addInitScript(PAGE_HELPERS);
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  try {
    await body(page);
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
  }
}

// The fixtures of the real routes. `region` is where find looks, `excluded`
// are the regions that it skips, `runs` are the elements whose texts form
// one run, and `negatives` are texts that are only in excluded regions,
// each with the element that holds it.
const ROUTES = {
  settings: {
    name: "settings",
    path: "/settings",
    ready: ".settings-page",
    region: ".settings-page",
    excluded: ["input", "textarea", "select", "option", ".settings-dialect-definition-highlight", "svg", "button.theme-btn"],
    runs: [],
    negatives: [
      { text: "F2LLM v2 160M", within: ".settings-page option" },
      { text: "(+CBM)", within: ".settings-dialect-definition-highlight" },
    ],
  },
  gentufa: {
    name: "gentufa",
    path: "/gentufa?text=lo%20mlatu%20cu%20klama%20.i%20mi%20klama",
    ready: ".gentufa-result-stack .block, .gentufa-result-stack .gentufa-tree",
    region: ".gentufa-result-stack",
    excluded: [
      "input",
      "textarea",
      "select",
      "button",
      "svg",
      ".reference-marker",
      "[role=tooltip]",
      ".rich-dictionary-tooltip",
      ".view-toolbar",
      ".gentufa-toolbar-fit-probe",
      ".ref-arrow",
    ],
    runs: [],
    negatives: [
      { text: "elided compounds", within: ".gentufa-result-stack .view-toolbar" },
      { text: "separates selbri from preceding", within: ".gentufa-result-stack .rich-dictionary-tooltip" },
    ],
  },
  vlacku: {
    name: "vlacku",
    path: "/vlacku/spageti%27ykukte",
    ready: ".dictionary-result-card, .result-card",
    region: ".dictionary-results, .vlacku-results",
    excluded: [
      "input",
      "textarea",
      "select",
      "svg",
      "[role=tooltip]",
      ".rich-dictionary-tooltip",
      ".dictionary-word-inline-separator",
      ".spa-cll-math",
    ],
    runs: [],
    negatives: [
      { text: "is a restaurant/cafe/diner", within: ".rich-dictionary-tooltip" },
      { text: "≘", within: ".dictionary-word-inline-separator" },
    ],
  },
  cukta: {
    name: "cukta",
    path: "/cukta/2.1",
    ready: ".cll-main p",
    region: "main.cll-main",
    excluded: ["input", "textarea", "select", "svg", "math", "button"],
    runs: ["p", "li", "td", "th", "dd", "dt", "h1", "h2", "h3", "h4", "figcaption", "blockquote"],
    // The table of contents is outside the page that find covers.
    negatives: [
      { text: "Boring legalities", within: ".cll-toc-scroll" },
      { text: "The hills are alive with the sounds of Lojban", within: ".cll-toc-scroll" },
    ],
  },
  // The text of an example comes beside the blocks of the page, in the reply of
  // the compute worker. Find covers it as it covers the blocks.
  cuktaExamples: {
    name: "cukta examples",
    path: "/cukta/section/section-mi-series",
    ready: "figure.cll-example",
    region: "main.cll-main",
    excluded: ["input", "textarea", "select", "svg", "math", "button", "[role=tooltip]", ".rich-dictionary-tooltip", ".cll-parse-example"],
    runs: ["p", "li", "td", "th", "dd", "dt", "h1", "h2", "h3", "h4", "figcaption", "blockquote"],
    negatives: [{ text: "Parse", within: ".cll-parse-example" }],
  },
};

async function openRoute(page, route) {
  await page.goto(new URL(route.path, appUrl).href);
  await page.locator(route.ready).first().waitFor({ timeout: 120000 });
  return new FindPage(page, null);
}

test(`${engine}: page find on the real routes`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  try {
    for (const width of WIDTHS) {
      await withPage(browser, width, async (page) => {
        await t.test(`${width}: gentufa diagnostics pane`, async () => {
          await page.goto(new URL("/gentufa?text=zoi", appUrl).href);
          const toggle = page.locator(".gentufa-diagnostics-toggle");
          await toggle.waitFor({ timeout: 120000 });
          const findPage = new FindPage(page, null);
          checkFound(await findPage.find("Hide"), "Hide", { count: 1, texts: ["Hide"] });
          checkFound(await findPage.find("morphology.invalid-zoi-delimiter"), "code", { count: 1, wholeMarks: true });
          await toggle.click();
          await findPage.until(() => window.__pageFind.counter() === "0/0", null, "collapse removes the marks");
          checkFound(await findPage.state(), "morphology.invalid-zoi-delimiter", { count: 0 });
          checkFound(await findPage.find("Show"), "Show", { count: 1, texts: ["Show"] });
          await toggle.click();
          checkFound(await findPage.find("Hide"), "Hide", { count: 1, texts: ["Hide"] });
          checkFound(await findPage.find("morphology.invalid-zoi-delimiter"), "code", { count: 1, wholeMarks: true });
          // The same query, with the pane collapsed and opened again.
          await toggle.click();
          await findPage.until(() => window.__pageFind.counter() === "0/0", null, "collapse with the query");
          await toggle.click();
          await findPage.until(() => window.__pageFind.counter() === "1/1", null, "reopen with the query");
        });

        await t.test(`${width}: settings fallback dialect`, async () => {
          const findPage = await openRoute(page, ROUTES.settings);
          checkFound(await findPage.find("Definition is valid."), "valid", { count: 1, texts: ["Definition is valid."] });
          checkFound(await findPage.find("Select a dialect"), "prompt", { count: 0 });
        });

        // A partial mark in "Add dialect" stays inside one line of the button.
        await t.test(`${width}: find keeps Add dialect together`, async () => {
          const findPage = await openRoute(page, ROUTES.settings);
          const button = page.getByRole("button", { name: "Add dialect", exact: true });
          for (const query of ["dia", "d"]) {
            await findPage.find(query);
            assert.equal(await button.count(), 1, query);
            const hit = await markSiblingGap(page.locator("button.settings-dialect-add"));
            assert.ok(hit.marks > 0, `${query} marks the button`);
            assert.ok(hit.gap < 0.5, `${query} splits the label by ${hit.gap}px`);
          }
        });

        // The same mark stays inside a dictionary rafsi piece, closed and open.
        await t.test(`${width}: find keeps a rafsi piece together`, async () => {
          await page.goto(new URL("/vlacku/jbobau", appUrl).href);
          await page.locator("span.rafsi-split-left").first().waitFor({ timeout: 120000 });
          const findPage = new FindPage(page, null);
          await findPage.find("jb");
          const closed = page.locator("span.rafsi-split-left").filter({ hasText: /^jbo$/ });
          assert.equal(await closed.count(), 1);
          const closedHit = await markSiblingGap(closed);
          assert.ok(closedHit.marks > 0, "jb marks the closed rafsi");
          assert.ok(closedHit.gap < 0.5, `closed rafsi splits by ${closedHit.gap}px`);
          // The jvozba pane is absent below 981px, so a narrow page has no add button.
          if (width < 981) return;
          await page.locator("[data-jvozba-toggle]").click();
          const openButton = page.getByRole("button", { name: "Add rafsi jbó from lojbo", exact: true });
          await openButton.waitFor({ timeout: 120000 });
          await findPage.until(
            () => !!document.querySelector("button.rafsi-split-left mark[data-page-find-match-index]"),
            null,
            "the open rafsi shows the mark",
          );
          assert.equal(await openButton.count(), 1);
          const openHit = await markSiblingGap(openButton);
          assert.ok(openHit.marks > 0, "jb marks the open rafsi");
          assert.ok(openHit.gap < 0.5, `open rafsi splits by ${openHit.gap}px`);
        });

        // The 1995 cat preset shows the taken rafsi kat. A short query splits it.
        await t.test(`${width}: find keeps a taken gimfihi rafsi together`, async () => {
          const gimfihi =
            "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat";
          await page.goto(new URL(gimfihi, appUrl).href);
          const pill = page.locator("span.rafsi-split-left").filter({ hasText: /^kat$/ }).first();
          await pill.waitFor({ timeout: 120000 });
          const findPage = new FindPage(page, null);
          await findPage.find("ka");
          const hit = await markSiblingGap(pill);
          assert.ok(hit.marks > 0, "ka marks kat");
          assert.ok(hit.gap < 0.5, `kat splits by ${hit.gap}px`);
        });

        // "see " in an index cross-reference sits in a flex row with the target.
        await t.test(`${width}: find keeps an index see together`, async () => {
          await page.goto(new URL("/cukta/index", appUrl).href);
          await page.locator(".cll-index-entry").first().waitFor({ timeout: 120000 });
          const refs = page
            .locator("div.cll-index-entry")
            .filter({ has: page.locator("span.cll-index-key", { hasText: /^masses$/ }) })
            .locator("span.cll-index-refs");
          assert.equal(await refs.count(), 1);
          const findPage = new FindPage(page, null);
          await findPage.find("se");
          const hit = await markSiblingGap(refs);
          assert.ok(hit.marks > 0, "se marks the see cross-reference");
          assert.ok(hit.gap < 0.5, `see splits by ${hit.gap}px`);
        });

        await t.test(`${width}: vlacku composition`, async () => {
          const findPage = await openRoute(page, ROUTES.vlacku);
          const spageti = await findPage.find("spageti");
          checkFound(spageti, "spageti", { count: 4 });
          // Headword, surface, source, then the card of the source.
          const located = await page.evaluate(() =>
            Array.from(document.querySelectorAll("mark[data-page-find-match-index]"), (mark) => mark.parentElement.className),
          );
          assert.equal(located.length, 4, located.join(" | "));
          const hyphen = await findPage.find("'y");
          checkFound(hyphen, "'y", { count: 1 });
          const inHeadword = await page.evaluate(() => !!document.querySelector("mark[data-page-find-match-index]").closest("h2, h3, .dictionary-word, .result-word"));
          assert.ok(inHeadword, "the 'y mark is in the headword");
        });

        await t.test(`${width}: cukta index`, async () => {
          await page.goto(new URL("/cukta/index", appUrl).href);
          await page.locator(".cll-index-entry").first().waitFor({ timeout: 120000 });
          const findPage = new FindPage(page, null);
          const expected = await page.evaluate(() => {
            const text = document.querySelector(".cll-index-view").textContent.toLowerCase();
            return text.split("zbalermorna").length - 1;
          });
          assert.ok(expected > 0, "the index names zbalermorna");
          checkFound(await findPage.find("zbalermorna"), "zbalermorna", { count: expected });
        });

        for (const route of Object.values(ROUTES)) {
          await t.test(`${width}: ${route.name} navigation`, async () => {
            const findPage = await openRoute(page, route);
            await navigate(findPage, await navigationQuery(findPage, route));
          });
          if (width === WIDTHS[0]) {
            await t.test(`${width}: ${route.name} label sweep`, async () => {
              const findPage = await openRoute(page, route);
              const labels = await sweep(findPage, route);
              t.diagnostic(`${route.name}: ${labels} labels`);
            });
          }
        }

        await t.test(`${width}: route return keeps the saved query`, async () => {
          const findPage = await openRoute(page, ROUTES.settings);
          const query = await navigationQuery(findPage, ROUTES.settings);
          await findPage.find(query);
          const before = await findPage.state();
          await page.locator('a[href$="/gentufa"]').first().click();
          await page.locator(".gentufa-result-stack").waitFor({ timeout: 120000 });
          await findPage.until(() => document.querySelector(".page-find-input").value === "", null, "gentufa has its own query");
          await page.goBack();
          await page.locator(ROUTES.settings.ready).waitFor({ timeout: 120000 });
          await findPage.until((query) => document.querySelector(".page-find-input").value === query, query, "the saved query is back");
          const after = await findPage.state();
          assert.equal(after.counter.split("/")[1], before.counter.split("/")[1]);
          await checkNoObsoleteMarks(findPage, ROUTES.settings, query);
        });

        await t.test(`${width}: orthography switch and async replacement under find`, async () => {
          const findPage = await openRoute(page, ROUTES.vlacku);
          await findPage.find("spageti");
          const cyrillic = page.locator('button[aria-label="Cyrillic orthography"]:visible').first();
          if (!(await cyrillic.isVisible())) await page.locator('button[aria-controls="app-topbar-settings-menu"]:visible').first().click();
          await cyrillic.click();
          await findPage.until(() => !document.querySelector("mark[data-page-find-match-index]") || window.__pageFind.counter() !== "", null, "orthography switch");
          await checkNoObsoleteMarks(findPage, ROUTES.vlacku, "spageti");
          const latin = page.locator('button[aria-label="Latin orthography"]:visible').first();
          if (!(await latin.isVisible())) await page.locator('button[aria-controls="app-topbar-settings-menu"]:visible').first().click();
          await latin.click();
          await findPage.until(() => window.__pageFind.counter() === "1/4", null, "back to Latin");
          // A new dictionary query replaces the results while find stays.
          await page.locator(".vlacku-search-input, input[type=search]:not(.page-find-input)").first().fill("kukte");
          await page.locator(".vlacku-search-input, input[type=search]:not(.page-find-input)").first().press("Enter");
          await findPage.until(
            () => !Array.from(document.querySelectorAll(".dictionary-result-card, .result-card")).some((card) => card.textContent.includes("spageti'ykukte")),
            null,
            "the results are replaced",
          );
          await checkNoObsoleteMarks(findPage, ROUTES.vlacku, "spageti");
        });
      });
    }
  } finally {
    await browser.close();
  }
});

// A find step during the search delay of the CLL search. The form is
// outside the find view, so the step must draw the draft that the user
// typed, and the next commit must send that draft.
test(`${engine}: a find step keeps the CLL search draft`, { skip: !appUrl }, async () => {
  const browser = await launch();
  try {
    await withPage(browser, WIDTHS[0], async (page) => {
      await page.goto(new URL("/cukta/search?mode=valsi&q=klama", appUrl).href);
      await page.locator(".cll-search-result-title").first().waitFor({ timeout: 120000 });
      const findPage = new FindPage(page, null);
      assert.ok(checkFound(await findPage.find("klama"), "klama") >= 2, "klama needs two results");
      // Hold the timers of the search delay, so that a draft stays a draft
      // until the test releases it.
      await page.evaluate((delay) => {
        const nativeSet = window.setTimeout.bind(window);
        const nativeClear = window.clearTimeout.bind(window);
        const held = new Map();
        let next = 1_000_000_000;
        window.setTimeout = (callback, ms, ...rest) => {
          if (ms !== delay) return nativeSet(callback, ms, ...rest);
          next += 1;
          held.set(next, callback);
          return next;
        };
        window.clearTimeout = (id) => (held.delete(id) ? undefined : nativeClear(id));
        window.__heldSearch = {
          size: () => held.size,
          release() {
            const pending = [...held.values()];
            held.clear();
            for (const callback of pending) callback();
          },
        };
      }, 900);
      const search = page.locator('input[aria-label="CLL search query"]');
      const committedQuery = () => page.evaluate(() => new URL(window.location.href).searchParams.get("q"));
      const activeIndex = () =>
        page.evaluate(() => document.querySelector('mark[aria-current="true"]')?.dataset.pageFindMatchIndex ?? null);
      const step = async () => {
        const before = await activeIndex();
        await page.locator(".page-find-next").click();
        await findPage.until(
          (before) => (document.querySelector('mark[aria-current="true"]')?.dataset.pageFindMatchIndex ?? null) !== before,
          before,
          "the find step",
        );
      };

      // An edit, a find step, then the next edit.
      await search.fill("bang");
      assert.equal(await page.evaluate(() => window.__heldSearch.size()), 1);
      await step();
      assert.equal(await search.inputValue(), "bang", "the find step keeps the draft");
      assert.equal(await committedQuery(), "klama");
      await search.press("End");
      await search.pressSequentially("u");
      assert.equal(await search.inputValue(), "bangu");
      await page.evaluate(() => window.__heldSearch.release());
      await findPage.until(() => new URL(window.location.href).searchParams.get("q") === "bangu", null, "the commit sends the draft");

      // An edit, a find step, then a target change: the change commits the
      // draft at once.
      await findPage.until(
        () => document.querySelector(".cll-search-results")?.textContent.toLowerCase().includes("bangu") ?? false,
        null,
        "the bangu results",
      );
      // The step needs one result: it makes that result active.
      assert.ok(checkFound(await findPage.find("bangu"), "bangu") >= 1, "bangu needs a result");
      await search.fill("mlatu");
      await step();
      assert.equal(await search.inputValue(), "mlatu", "the find step keeps the draft");
      await page.locator('.cll-target-grid input[type="checkbox"]').first().click();
      await findPage.until(() => new URL(window.location.href).searchParams.get("q") === "mlatu", null, "the target change commits the draft");
      assert.equal(await search.inputValue(), "mlatu");
    });
  } finally {
    await browser.close();
  }
});

// The injected gimfi'i route, as a fixture like those of the real routes.
// The table head is chrome, and the form is outside the results.
const GIMFIHI_HOST = {
  name: "gimfihi",
  region: ".gimfihi-shell",
  excluded: ["input", "textarea", "select", "svg", "thead", ".gimfihi-form", "[role=tooltip]", ".rich-dictionary-tooltip"],
  runs: [],
  negatives: [{ text: "possible rafsi", within: ".gimfihi-results-table thead" }],
};

// Escape or Clear, and then a new query, all before the host renders. The
// sync effect then sees the same route, content and count as before, so it
// does not run again. The clear must not erase the content that the steps
// check against, or Enter and Next would never run on the new query.
async function clearAndReplaceBeforeRender(host, action) {
  checkFound(await host.find("needle"), "needle", { count: 2 });
  await host.page.evaluate((action) => {
    const input = document.querySelector(".page-find-input");
    if (action === "escape") {
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    } else {
      document.querySelector(".page-find-clear").click();
    }
    input.value = "NEEDLE";
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }, action);
  await host.settle();
  // With no active result the counter shows 1 of the count.
  await host.until(
    () => window.__pageFind.counter() === "1/2" && window.__pageFind.marks().length > 0 && !window.__pageFind.marks().some((mark) => mark.active),
    null,
    `${action}: replacement results`,
  );
  checkFound(await host.state(), "NEEDLE", { count: 2 });
  await host.key("Enter");
  await host.until(() => window.__pageFind.marks().some((mark) => mark.active), null, `${action}: Enter`);
  assert.equal((await host.state()).counter, "1/2");
  assert.deepEqual((await host.state()).marks.filter((mark) => mark.active).map((mark) => mark.index), [0]);
  await host.page.locator(".page-find-next").click();
  await host.settle();
  await host.until(() => window.__pageFind.counter() === "2/2", null, `${action}: Next`);
  assert.deepEqual((await host.state()).marks.filter((mark) => mark.active).map((mark) => mark.index), [1]);
}

// The injected cases. Each mounts one route of the test host with a page
// state, then checks literal queries.
const HOST_CASES = [
  {
    // A clear and an Enter that arrive before the page draws again. The
    // Enter handler still holds the old results. The step must not set an
    // active result on the empty query.
    case: "gimfihi-cat",
    name: "stale step after a clear",
    run: async (host) => {
      checkFound(await host.find("ta"), "ta", { count: 3 });
      await host.page.evaluate(() => {
        const input = document.querySelector(".page-find-input");
        input.value = "";
        input.dispatchEvent(new Event("input", { bubbles: true }));
        input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
        input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", shiftKey: true, bubbles: true }));
      });
      await host.settle();
      await host.until(() => window.__pageFind.counter() === "" && window.__pageFind.marks().length === 0, null, "cleared");
      // A new query starts with no active result, and a step then works.
      const found = await host.find("ta");
      checkFound(found, "ta", { count: 3 });
      assert.deepEqual(found.marks.filter((mark) => mark.active), []);
      await host.key("Enter");
      const stepped = await host.state();
      assert.deepEqual(stepped.marks.filter((mark) => mark.active).map((mark) => mark.index), [0]);
    },
  },
  {
    case: "cukta-them",
    run: async (host) => {
      checkFound(await host.find("only describes them"), "only describes them", {
        count: 1,
        marks: [0, 0, 0, 0],
        texts: ["Only ", "describes", " ", "them"],
      });
      const them = await host.find("them");
      checkFound(them, "them", { count: 1, marks: [0] });
      assert.ok(await host.page.evaluate(() => !!document.querySelector("mark[data-page-find-match-index]").closest(".cll-main a")));
      assert.ok(await host.page.evaluate(() => document.querySelector(".cll-toc-scroll").textContent.includes("them")));
      // Opening and closing the TOC changes neither result.
      for (let step = 0; step < 2; step += 1) {
        await host.page.locator(".cll-sidebar-toggle").click();
        await host.settle();
        checkFound(await host.state(), "them after a TOC toggle", { count: 1, marks: [0] });
        assert.ok(await host.page.evaluate(() => !!document.querySelector("mark[data-page-find-match-index]").closest(".cll-main a")));
      }
    },
  },
  {
    case: "cukta-ebnf",
    run: async (host) => {
      checkFound(await host.find("#"), "#", { count: 2, marks: [0, 1] });
      checkFound(await host.find("/KU#/"), "/KU#/", { count: 2, marks: [0, 1, 1, 1] });
    },
  },
  {
    case: "cukta-index",
    run: async (host) => checkFound(await host.find("needle"), "needle", { count: 2 }),
  },
  {
    case: "cukta-index",
    name: "Escape and a replacement before a render",
    run: async (host) => clearAndReplaceBeforeRender(host, "escape"),
  },
  {
    case: "cukta-index",
    name: "Clear and a replacement before a render",
    run: async (host) => clearAndReplaceBeforeRender(host, "button"),
  },
  {
    case: "cukta-search",
    run: async (host) => {
      for (const query of ["needle", "Download", "Load more"]) checkFound(await host.find(query), query, { count: 1 });
    },
  },
  {
    case: "cukta-error",
    run: async (host) => checkFound(await host.find("needle"), "needle", { count: 1 }),
  },
  {
    case: "cukta-math",
    run: async (host) => {
      checkFound(await host.find("L"), "L", { count: 0 });
      checkFound(await host.find("L score"), "L score", { count: 1, marks: [0, 0], wholeMarks: true });
    },
  },
  {
    case: "cukta-compatibility",
    run: async (host) => {
      checkFound(await host.find("x"), "x", { count: 2, texts: ["𝑥", "x"] });
      checkFound(await host.find("li x"), "li x", { count: 2, texts: ["li 𝑥", "li x"] });
      checkFound(await host.find("x2"), "x2", { count: 1, texts: ["𝑥²"] });
      checkFound(await host.find("fi"), "fi", { count: 1, texts: ["ﬁ"] });
      // A hit that covers only part of what `ﬁ` folds to marks all of it.
      checkFound(await host.find("i ab"), "i ab", { count: 1, texts: ["ﬁ ＡＢ"], wholeMarks: true });
      checkFound(await host.find("ab"), "ab", { count: 1, texts: ["ＡＢ"] });
      // The fixture's "Section heading" holds a plain `a`, so these queries
      // name the paragraph's neighbours of `á` as well.
      checkFound(await host.find("á li"), "á li", { count: 1, texts: ["á li"] });
      checkFound(await host.find("a li"), "a li", { count: 0 });
      // `ㅠ` can compose with a leading consonant, but here it composes with
      // nothing, so no mark spreads over its neighbours.
      checkFound(await host.find("안녕"), "안녕", { count: 1, texts: ["안녕"] });
      checkFound(await host.find("ㅠㅠ"), "ㅠㅠ", { count: 2, texts: ["ㅠㅠ", "ㅠㅠ"] });
      checkFound(await host.find("!"), "!", { count: 1, texts: ["!"] });
      checkFound(await host.find("가"), "가", { count: 1, texts: ["ㄱㅏ"] });
    },
  },
  {
    case: "vlacku-hidden-y",
    run: async (host) => {
      const found = await host.find("y");
      checkFound(found, "y", { count: 1, texts: ["y"] });
    },
  },
  {
    case: "vlacku-matrix",
    run: async (host) => {
      for (const [orthography, expected] of [["latin", 9], ["cyrillic", 9], ["zbalermorna", 3]]) {
        await host.page.evaluate((orthography) => window.__host.set_orthography(orthography), orthography);
        await host.settle();
        const query = await host.page.evaluate((orthography) => window.__host.lojban_text(orthography, "spageti"), orthography);
        checkFound(await host.find(query), `${orthography} spageti`, { count: expected });
        checkFound(await host.find("Download"), "Download", { count: 1 });
      }
    },
  },
  {
    case: "vlacku-card",
    run: async (host) => {
      const invalid = await host.page.evaluate(() => window.__host.invalid_card_message());
      for (const query of ["Load more", invalid, "semantic message", "visible error"]) {
        checkFound(await host.find(query), query, { count: 1 });
      }
      // The invalid card copies the votes and the definition of the first card.
      for (const query of ["+7", "definition body"]) checkFound(await host.find(query), query, { count: 2 });
      checkFound(await host.find("jvozba"), "jvozba", { count: 0 });
    },
  },
  {
    case: "vlacku-vote-filter",
    run: async (host) => checkFound(await host.find("Show all entries"), "Show all entries", { count: 1 }),
  },
  {
    case: "vlacku-loading",
    run: async (host) => {
      checkFound(await host.find("Loading dictionary results."), "loading", { count: 1 });
      for (const query of ["Load more", "semantic message", "visible error", "broda"]) {
        checkFound(await host.find(query), query, { count: 0 });
      }
    },
  },
  {
    case: "vlacku-stale",
    run: async (host) => {
      checkFound(await host.find("broda"), "broda", { count: 3 });
      // One of the three occurrences is in the linked CLL section title.
      const linkIndex = await host.page.evaluate(() => {
        const mark = document.querySelector(".dictionary-cll-link mark[data-page-find-match-index]");
        return mark ? Number(mark.dataset.pageFindMatchIndex) : -1;
      });
      assert.ok(linkIndex >= 0 && linkIndex < 3, "the CLL link is marked");
      for (let step = 0; step < 3 && (await host.state()).counter !== `${linkIndex + 1}/3`; step++) {
        await host.key("Enter");
      }
      assert.equal((await host.state()).counter, `${linkIndex + 1}/3`, "Enter reaches the CLL link");
      checkFound(await host.find("fa'onai"), "fa'onai", { count: 1 });
      for (const query of ["Load more", "Loading dictionary results.", "semantic message", "visible error"]) {
        checkFound(await host.find(query), query, { count: 0 });
      }
    },
  },
  {
    case: "gimfihi-cat",
    run: async (host) => {
      for (const query of ["cacta", "4 candidates, 3 shown", "Load more"]) checkFound(await host.find(query), query, { count: 1 });
    },
  },
  {
    case: "gimfihi-cat",
    name: "gimfihi label sweep",
    run: async (host) => {
      await sweep(host, GIMFIHI_HOST);
    },
  },
  {
    case: "gimfihi-cat",
    name: "gimfihi navigation",
    run: async (host) => {
      await navigate(host, await navigationQuery(host, GIMFIHI_HOST));
    },
  },
  {
    // Repaint one keyed row through its own signal, twice, under the same
    // query. The host does not render and the view is not built again, so
    // the leaf IDs are not assigned again. The marks stay the same DOM
    // nodes, and the active result stays in that row.
    case: "keyed-rows",
    run: async (host) => {
      checkFound(await host.find("ta"), "ta", { count: 3, marks: [0, 1, 2] });
      await host.key("Enter");
      await host.key("Enter");
      const snapshot = () =>
        host.page.evaluate(() => {
          const rows = Array.from(document.querySelectorAll(".gimfihi-results-table tbody tr"));
          return {
            counts: Array.from(window.__host.render_counts()),
            leaves: window.__host.leaf_ids(),
            repaints: rows.map((row) => row.dataset.rowRepaints),
            marks: Array.from(document.querySelectorAll("mark[data-page-find-match-index]"), (mark) => ({
              index: Number(mark.dataset.pageFindMatchIndex),
              active: mark.getAttribute("aria-current") === "true",
              row: rows.findIndex((row) => row.contains(mark)),
              same: mark.__repaintTag === Number(mark.dataset.pageFindMatchIndex),
            })),
          };
        });
      await host.page.evaluate(() => {
        for (const mark of document.querySelectorAll("mark[data-page-find-match-index]")) {
          mark.__repaintTag = Number(mark.dataset.pageFindMatchIndex);
        }
      });
      const before = await snapshot();
      assert.equal((await host.state()).counter, "2/3");
      assert.deepEqual(before.repaints, ["0", "0", "0"]);
      assert.deepEqual(before.marks.map(({ same, ...mark }) => mark), [
        { index: 0, active: false, row: 0 },
        { index: 1, active: true, row: 1 },
        { index: 2, active: false, row: 2 },
      ]);
      for (let repaint = 1; repaint <= 2; repaint += 1) {
        await host.page.evaluate(() => window.__host.repaint_row(1));
        await host.settle();
        const after = await snapshot();
        assert.deepEqual(after.repaints, ["0", String(repaint), "0"], `repaint ${repaint}: only the row repainted`);
        assert.deepEqual(after.counts, before.counts, `repaint ${repaint}: no host render and no view build`);
        assert.deepEqual(after.leaves, before.leaves, `repaint ${repaint}: leaf IDs`);
        assert.deepEqual(
          after.marks.map(({ same, ...mark }) => mark),
          before.marks.map(({ same, ...mark }) => mark),
          `repaint ${repaint}: marks`,
        );
        assert.ok(after.marks.every((mark) => mark.same), `repaint ${repaint}: the marks are the same nodes`);
      }
      // A step after the repaints still renders the host and moves the mark.
      await host.key("Enter");
      checkFound(await host.state(), "ta", { count: 3, marks: [0, 1, 2] });
      assert.equal((await host.state()).counter, "3/3");
    },
  },
  {
    // The row's own click highlights it. That writes the gimfi'i state, so
    // the view is built again: the IDs come out the same, and the marks
    // stay the same DOM nodes.
    case: "gimfihi-cat",
    name: "gimfihi highlight rebuild",
    run: async (host) => {
      const found = await host.find("ta");
      checkFound(found, "ta", { count: 3, marks: [0, 1, 2] });
      await host.key("Enter");
      await host.key("Enter");
      const snapshot = () =>
        host.page.evaluate(() => {
          const rows = Array.from(document.querySelectorAll(".gimfihi-results-table tbody tr"));
          const marks = Array.from(document.querySelectorAll("mark[data-page-find-match-index]"));
          return {
            leaves: window.__host.leaf_ids(),
            counter: window.__pageFind.counter(),
            marks: marks.map((mark) => ({
              index: Number(mark.dataset.pageFindMatchIndex),
              text: mark.textContent,
              active: mark.getAttribute("aria-current") === "true",
              row: rows.findIndex((row) => row.contains(mark)),
              same: mark.__repaintTag === Number(mark.dataset.pageFindMatchIndex),
            })),
            highlighted: rows.map((row) => row.classList.contains("is-highlighted")),
          };
        });
      await host.page.evaluate(() => {
        for (const mark of document.querySelectorAll("mark[data-page-find-match-index]")) {
          mark.__repaintTag = Number(mark.dataset.pageFindMatchIndex);
        }
      });
      const before = await snapshot();
      assert.equal(before.counter, "2/3");
      assert.deepEqual(before.highlighted, [false, false, false]);
      assert.deepEqual(
        before.marks.map(({ index, row, active }) => ({ index, row, active })),
        [
          { index: 0, row: 0, active: false },
          { index: 1, row: 1, active: true },
          { index: 2, row: 2, active: false },
        ],
      );
      for (let repaint = 0; repaint < 2; repaint += 1) {
        await host.page.locator(".gimfihi-results-table tbody tr").nth(1).locator(".gimfihi-candidate-button").click();
        await host.settle();
        const after = await snapshot();
        assert.deepEqual(after.highlighted, [false, true, false], `repaint ${repaint}`);
        assert.deepEqual(after.leaves, before.leaves, `repaint ${repaint}: leaf IDs`);
        assert.equal(after.counter, before.counter, `repaint ${repaint}: counter`);
        assert.deepEqual(
          after.marks.map(({ same, ...mark }) => mark),
          before.marks.map(({ same, ...mark }) => mark),
          `repaint ${repaint}: marks`,
        );
        assert.ok(after.marks.every((mark) => mark.same), `repaint ${repaint}: the marks are the same nodes`);
      }
    },
  },
  {
    case: "gimfihi-empty",
    run: async (host) => checkFound(await host.find("No candidates found."), "empty", { count: 1 }),
  },
  {
    case: "gimfihi-loading",
    run: async (host) => checkFound(await host.find("Loading gismu candidates."), "loading", { count: 1 }),
  },
  {
    case: "gimfihi-error",
    run: async (host) => checkFound(await host.find("the worker failed"), "error", { count: 1 }),
  },
  {
    case: "gimfihi-blank",
    run: async (host) => checkFound(await host.find("Loading gismu candidates."), "blank", { count: 0 }),
  },
  {
    case: "gimfihi-collisions",
    run: async (host) => {
      checkFound(await host.find("bro"), "bro", { count: 2, marks: [0, 1] });
      checkFound(await host.find("none"), "none", { count: 1 });
      for (const orthography of ["latin", "cyrillic", "zbalermorna"]) {
        await host.page.evaluate((orthography) => window.__host.set_orthography(orthography), orthography);
        await host.settle();
        for (const word of ["klama", "bangu", "zmadu"]) {
          const shown = await host.page.evaluate(([orthography, word]) => window.__host.lojban_text(orthography, word), [orthography, word]);
          checkFound(await host.find(shown), `${orthography} ${word}`, { count: 1 });
        }
      }
    },
  },
  {
    case: "gimfihi-collisions-hidden",
    run: async (host) => checkFound(await host.find("zmadu"), "zmadu", { count: 0 }),
  },
  {
    case: "gentufa-styled-note",
    run: async (host) => {
      checkFound(await host.find("red"), "red", { count: 2, marks: [0, 1], texts: ["red", "red"] });
      checkFound(await host.find("redred"), "redred", { count: 0 });
      await host.find("red");
      await host.page.locator(".gentufa-diagnostics-toggle").click();
      await host.until(() => window.__pageFind.counter() === "0/0", null, "collapse removes both marks");
      assert.equal((await host.state()).query, "red");
      checkFound(await host.find("expected one of:"), "hidden summary", { count: 0 });
    },
  },
  {
    case: "gentufa-outputs",
    run: async (host) => {
      const views = [
        ["blocks", "groups", true],
        ["blocks", "plain", true],
        ["blocks", "mekso", false],
        ["blocks", "ipa", true],
        ["blocks", "groups", false],
        ["tree", "groups", true],
      ];
      for (const [mode, output, glosses] of views) {
        await host.page.evaluate(([mode, output, glosses]) => window.__host.set_gentufa_view(mode, output, glosses), [mode, output, glosses]);
        await host.settle();
        const expect = {
          "bracket visible": output === "groups" ? 1 : 0,
          "ipa-visible": output === "ipa" ? 1 : 0,
          "block gloss": mode === "blocks" && glosses ? 1 : 0,
          "tree token": mode === "tree" ? 1 : 0,
          "2": output === "mekso" ? 1 : 0,
          edgeonly: 0,
        };
        for (const [query, count] of Object.entries(expect)) {
          checkFound(await host.find(query), `${mode} ${output} ${glosses} ${query}`, { count });
        }
        if (output === "mekso") {
          assert.equal(await host.page.locator(".mekso-formula math").count(), 1);
          await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
          await host.page.locator(".mekso-formula").click();
          const lojban = host.page.locator('.mekso-popup:not([hidden]) .mekso-pane[data-mekso-tab="lojban"]:not([hidden])');
          assert.equal(await lojban.count(), 1);
          assert.equal((await lojban.textContent()).trim(), "re");
          await host.page.locator(".mekso-formula").click();
          assert.equal(await host.page.locator(".mekso-popup:not([hidden])").count(), 0);
        }
      }
    },
  },
  {
    case: "gentufa-mekso-quadratic",
    run: async (host) => {
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      const formulas = host.page.locator(".mekso-formula");
      assert.equal(await formulas.count(), 6);
      const math = host.page.locator(".mekso-formula math");
      assert.equal(await math.count(), 6);
      for (let index = 0; index < 6; index += 1) {
        assert.equal(await math.nth(index).evaluate((node) => node.namespaceURI), "http://www.w3.org/1998/Math/MathML");
        const formula = formulas.nth(index);
        assert.equal(await formula.getAttribute("aria-label"), await formula.getAttribute("data-mekso-linear"));
        assert.equal(await formula.locator("math math").count(), 0);
      }
      // Find searches the linear spelling, which writes a single variable in
      // mathematical italic. The folded case below counts the hits of 𝑥.
      checkFound(await host.find("li 𝑥"), "hit crossing plain text and a formula", { count: 1, wholeMarks: true });
      await host.clear();

      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      const equals = formulas.filter({ has: host.page.locator('math mo:text-is("=")') });
      assert.equal(await equals.count(), 2);
      for (const sign of await equals.all()) {
        assert.equal(await sign.getAttribute("aria-label"), "=");
        await sign.hover();
        await sign.click();
        const words = host.page.locator('.mekso-popup:not([hidden]) .mekso-pane[data-mekso-tab="lojban"]');
        assert.equal((await words.textContent()).trim(), "du");
        await sign.click();
        assert.deepEqual(await sign.evaluate((node) => {
          const range = document.createRange();
          range.selectNodeContents(node.querySelector("mo"));
          return window.__copyRange(range);
        }), { prevented: true, text: "=" });
      }
      await host.clear();
      checkFound(await host.find("="), "find equality signs", { count: 2, wholeMarks: true });
      await host.clear();
      // Each formula sits on the text baseline with no vertical scroll range.
      for (const scroll of await formulas.evaluateAll((nodes) => nodes.map((node) => [node.scrollHeight, node.clientHeight]))) {
        assert.ok(scroll[0] <= scroll[1], JSON.stringify(scroll));
      }
      const quadratic = "𝑎 × (𝑥²) + 𝑏 × 𝑥 + 𝑐";
      const formulaIndex = await formulas.evaluateAll((nodes, text) => nodes.findIndex((node) => node.dataset.meksoLinear === text), quadratic);
      assert.ok(formulaIndex >= 0);
      const formula = formulas.nth(formulaIndex);
      const state = (index) =>
        host.page.evaluate((index) => {
          const formula = document.querySelectorAll("#gentufa-text-output .mekso-formula")[index];
          const popup = document.querySelectorAll("#gentufa-text-output .mekso-popup")[index];
          return {
            open: !popup.hidden,
            expanded: formula.getAttribute("aria-expanded"),
            tab: popup.querySelector('.mekso-tab[aria-selected="true"]').dataset.meksoTab,
            shown: Array.from(popup.querySelectorAll(".mekso-pane")).filter((pane) => !pane.hidden).map((pane) => pane.dataset.meksoTab),
          };
        }, index);
      const closed = async (index) => assert.deepEqual(await state(index).then(({ open, expanded }) => ({ open, expanded })), { open: false, expanded: "false" });
      const active = () => host.page.evaluate(() => document.activeElement?.dataset?.meksoTab ?? document.activeElement?.className ?? null);
      // Hover and focus open nothing.
      await formula.hover();
      await formula.focus();
      await new Promise((resolve) => setTimeout(resolve, 400));
      await closed(formulaIndex);
      // Enter opens the popup on the first tab of the page load, Lojban, and
      // leaving with pointer and focus keeps it open.
      await formula.press("Enter");
      assert.deepEqual(await state(formulaIndex), { open: true, expanded: "true", tab: "lojban", shown: ["lojban"] });
      await host.page.locator(".page-find-input").focus();
      await host.page.mouse.move(0, 0);
      await new Promise((resolve) => setTimeout(resolve, 400));
      assert.equal((await state(formulaIndex)).open, true);
      // Tab goes from the formula to the current tab, and the arrows switch
      // tabs and wrap around.
      await formula.focus();
      await host.page.keyboard.press("Tab");
      assert.equal(await active(), "lojban");
      for (const [key, tab] of [["ArrowRight", "linear"], ["ArrowRight", "markdown"], ["ArrowRight", "mathml"], ["ArrowRight", "lojban"], ["ArrowLeft", "mathml"]]) {
        await host.page.keyboard.press(key);
        assert.equal(await active(), tab, key);
        assert.deepEqual(await state(formulaIndex), { open: true, expanded: "true", tab, shown: [tab] });
      }
      // The MathML tab shows indented source.
      const mathml = await host.page.locator('.mekso-popup:not([hidden]) .mekso-pane[data-mekso-tab="mathml"]').textContent();
      assert.ok(mathml.startsWith('<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">\n  <'), mathml);
      assert.ok(mathml.trimEnd().endsWith("\n</math>"), mathml);
      // Escape in the popup closes it and puts focus on the formula.
      await host.page.keyboard.press("Escape");
      await closed(formulaIndex);
      assert.equal(await formula.evaluate((node) => document.activeElement === node), true);
      // Enter closes an open popup too.
      await formula.press("Enter");
      assert.equal((await state(formulaIndex)).open, true);
      await formula.press("Enter");
      await closed(formulaIndex);
      // The popup opens on the tab used last, for any formula. A click on
      // another formula moves the popup there, and a press outside closes it.
      await formulas.nth(1).click();
      assert.deepEqual(await state(1), { open: true, expanded: "true", tab: "mathml", shown: ["mathml"] });
      await formulas.nth(2).click();
      await closed(1);
      assert.deepEqual(await state(2), { open: true, expanded: "true", tab: "mathml", shown: ["mathml"] });
      await host.page.locator(".page-find-input").click();
      await closed(2);
      // A click that ends a drag selection over the formula opens nothing.
      const box = await formula.boundingBox();
      await host.page.mouse.move(box.x + 2, box.y + box.height / 2);
      await host.page.mouse.down();
      await host.page.mouse.move(box.x + box.width - 2, box.y + box.height / 2, { steps: 8 });
      await host.page.mouse.up();
      assert.equal(await host.page.evaluate(() => !window.getSelection().isCollapsed), true, "the drag selects text");
      await closed(formulaIndex);
      await host.page.evaluate(() => window.getSelection().removeAllRanges());
      await host.page.mouse.move(0, 0);

      // Ctrl+C on a selection of just the exponent copies the whole formula
      // as linear text, with or without Find marks.
      assert.equal(await formula.getAttribute("data-mekso-linear"), quadratic);
      await host.page.evaluate(() => {
        window.addEventListener("copy", (event) => {
          window.__copyRecord = { prevented: event.defaultPrevented, text: event.clipboardData?.getData("text/plain") ?? null };
        });
      });
      const copyExponent = async () => {
        await host.page.evaluate(() => {
          window.__copyRecord = undefined;
          // Ctrl+C in a focused field copies that field, so focus leaves it.
          document.activeElement?.blur();
          const expression = Array.from(document.querySelectorAll("#gentufa-text-output .mekso-formula")).find((node) => node.dataset.meksoLinear === "𝑎 × (𝑥²) + 𝑏 × 𝑥 + 𝑐");
          const exponent = expression.querySelector("msup mn:last-child").firstChild;
          const range = document.createRange();
          range.setStart(exponent, 0);
          range.setEnd(exponent, exponent.length);
          const selection = window.getSelection();
          selection.removeAllRanges();
          selection.addRange(range);
        });
        await host.page.keyboard.press("Control+C");
        await host.until(() => window.__copyRecord !== undefined, null, "copy event");
        return host.page.evaluate(() => window.__copyRecord);
      };
      assert.deepEqual(await copyExponent(), { prevented: true, text: quadratic });
      checkFound(await host.find("𝑏"), "find inside the formula", { wholeMarks: true });
      assert.deepEqual(await copyExponent(), { prevented: true, text: quadratic });
      await host.clear();

      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "plain", false));
      await host.settle();
      await host.page.evaluate(() => {
        window.__jbotciMathmlSupport = false;
        window.__originalBoundingClientRect = Element.prototype.getBoundingClientRect;
        Element.prototype.getBoundingClientRect = function () {
          const rect = window.__originalBoundingClientRect.call(this);
          if (this.namespaceURI !== "http://www.w3.org/1998/Math/MathML") return rect;
          return { ...rect, height: 0 };
        };
      });
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.until(() => {
        const formulas = Array.from(document.querySelectorAll(".mekso-formula"));
        return formulas.length === 6 && formulas.every((formula) => !formula.querySelector("math") && formula.textContent === formula.dataset.meksoLinear);
      }, null, "forced linear MathML fallback");
      await host.page.evaluate(() => {
        Element.prototype.getBoundingClientRect = window.__originalBoundingClientRect;
      });
      // In the linear fallback, a selection of one character copies the
      // whole formula too.
      assert.deepEqual(
        await host.page.evaluate(() => {
          const text = Array.from(document.querySelectorAll("#gentufa-text-output .mekso-formula")).find((node) => node.dataset.meksoLinear === "𝑎 × (𝑥²) + 𝑏 × 𝑥 + 𝑐").querySelector(".mekso-math").firstChild;
          const range = document.createRange();
          range.setStart(text, 1);
          range.setEnd(text, 2);
          return window.__copyRange(range);
        }),
        { prevented: true, text: "𝑎 × (𝑥²) + 𝑏 × 𝑥 + 𝑐" },
      );
    },
  },
  {
    case: "gentufa-mekso-division",
    run: async (host) => {
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      assert.equal(await host.page.locator(".mekso-formula").getAttribute("data-mekso-linear"), "1 ÷ 2");
      // The words before the formula, and the denominator of the fraction.
      const copy = (selection) =>
        host.page.evaluate((selection) => {
          const output = document.querySelector("#gentufa-text-output");
          const words = document.createTreeWalker(output, NodeFilter.SHOW_TEXT);
          let li = null;
          while (words.nextNode()) {
            if (words.currentNode.data.includes("li")) { li = words.currentNode; break; }
          }
          const denominator = output.querySelector(".mekso-formula mfrac > :last-child").firstChild;
          const range = document.createRange();
          if (selection === "denominator") {
            range.selectNodeContents(denominator);
          } else if (selection === "i-to-denominator") {
            range.setStart(li, li.data.indexOf("li") + 1);
            range.setEnd(denominator, denominator.length);
          } else if (selection === "output") {
            range.selectNodeContents(output);
          } else if (selection === "prose") {
            range.setStart(li, li.data.indexOf("li"));
            range.setEnd(li, li.data.indexOf("li") + 2);
          } else if (selection === "popup") {
            range.selectNodeContents(document.querySelector('.mekso-popup .mekso-pane[data-mekso-tab="lojban"]'));
          }
          return window.__copyRange(range);
        }, selection);
      assert.deepEqual(await copy("denominator"), { prevented: true, text: "1 ÷ 2" });
      assert.deepEqual(await copy("i-to-denominator"), { prevented: true, text: "i 1 ÷ 2" });
      assert.deepEqual(await copy("output"), { prevented: true, text: "li 1 ÷ 2" });
      // A selection without a formula, or inside the popup, copies as usual.
      assert.deepEqual(await copy("prose"), { prevented: false, text: "" });
      await host.page.locator(".mekso-formula").click();
      assert.equal(await host.page.locator(".mekso-formula").getAttribute("aria-expanded"), "true");
      assert.deepEqual(await copy("popup"), { prevented: false, text: "" });
      // A selection that holds the formula and its open popup copies the
      // linear text of the formula, never popup text.
      assert.deepEqual(await copy("output"), { prevented: true, text: "li 1 ÷ 2" });
      // Copy copies the text of each tab as it shows, and the icon says
      // Copied for a moment.
      await host.page.evaluate(() => {
        window.__copied = undefined;
        Object.defineProperty(navigator, "clipboard", {
          configurable: true,
          value: { writeText: async (value) => { window.__copied = value; } },
        });
      });
      for (const tab of ["lojban", "linear", "markdown", "mathml"]) {
        await host.page.locator(`.mekso-popup .mekso-tab[data-mekso-tab="${tab}"]`).click();
        const pane = host.page.locator(`.mekso-popup .mekso-pane[data-mekso-tab="${tab}"]`);
        await host.page.evaluate(() => { window.__copied = undefined; });
        await pane.locator(".mekso-copy").click();
        await host.until(() => window.__copied !== undefined, null, `Copy on ${tab}`);
        const copied = await host.page.evaluate(() => window.__copied);
        assert.equal(copied, await pane.textContent(), tab);
        assert.equal(await pane.locator(".mekso-copy").getAttribute("aria-label"), "Copied", tab);
        const expected = { lojban: "pa fe'i re", linear: "1 ÷ 2" }[tab];
        if (expected) { assert.equal(copied, expected, tab); }
        if (tab === "markdown") { assert.match(copied, /^\$[^$\n]+\$$/); }
        if (tab === "mathml") {
          assert.equal(copied, '<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">\n  <mfrac><mn>1</mn><mn>2</mn></mfrac>\n</math>');
        }
      }
      await host.until(() => document.querySelector('.mekso-popup .mekso-pane[data-mekso-tab="mathml"] .mekso-copy').getAttribute("aria-label") === "Copy", null, "the check mark goes back");
      // Find marks do not change what a selection copies.
      checkFound(await host.find("1 ÷ 2"), "the whole formula", { count: 1, wholeMarks: true });
      assert.deepEqual(await copy("denominator"), { prevented: true, text: "1 ÷ 2" });
      assert.deepEqual(await copy("i-to-denominator"), { prevented: true, text: "i 1 ÷ 2" });
      await host.clear();
    },
  },
  {
    case: "gentufa-mekso-division-named",
    name: "gentufa-mekso-division-then-named",
    run: async (host) => {
      // A division on the left of a named operation keeps its grouping in
      // every linear surface, and the picture keeps its fraction.
      const expected = "(2 ÷ 3) geĭ 4";
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      const formula = host.page.locator(".mekso-formula");
      assert.equal(await formula.count(), 1);
      assert.equal(await formula.getAttribute("data-mekso-linear"), expected);
      assert.equal(await formula.getAttribute("aria-label"), expected);
      const copy = (selection) =>
        host.page.evaluate((selection) => {
          const output = document.querySelector("#gentufa-text-output");
          const denominator = output.querySelector(".mekso-formula mfrac > :last-child");
          const walker = document.createTreeWalker(denominator, NodeFilter.SHOW_TEXT);
          const inside = walker.nextNode();
          const range = document.createRange();
          if (selection === "denominator") {
            range.selectNodeContents(inside);
          } else {
            range.selectNodeContents(output);
          }
          return window.__copyRange(range);
        }, selection);
      // A selection inside the denominator copies the whole formula once,
      // and the whole output adds the word before it.
      assert.deepEqual(await copy("denominator"), { prevented: true, text: expected });
      assert.deepEqual(await copy("output"), { prevented: true, text: `li ${expected}` });
      checkFound(await host.find(expected), "the grouped formula", { count: 1, wholeMarks: true });
      assert.deepEqual(await copy("denominator"), { prevented: true, text: expected });
      await host.clear();
      await formula.click();
      const lojban = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="lojban"]').textContent();
      assert.equal(lojban, "re fe'i ci geĭ vo");
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="linear"]').click();
      const linear = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="linear"]').textContent();
      assert.equal(linear, expected);
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="markdown"]').click();
      const markdown = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="markdown"]').textContent();
      assert.match(markdown, /^\$[^$\n]+\$$/);
      assert.ok(markdown.includes("\\frac{2}{3}"), markdown);
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="mathml"]').click();
      const mathml = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="mathml"]').textContent();
      assert.ok(mathml.startsWith('<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">'), mathml);
      assert.ok(mathml.includes("<mfrac><mn>2</mn><mn>3</mn></mfrac>"), mathml);
      // The linear fallback shows the same reading as its text.
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "plain", false));
      await host.settle();
      await host.page.evaluate(() => {
        window.__jbotciMathmlSupport = false;
        window.__originalBoundingClientRect = Element.prototype.getBoundingClientRect;
        Element.prototype.getBoundingClientRect = function () {
          const rect = window.__originalBoundingClientRect.call(this);
          if (this.namespaceURI !== "http://www.w3.org/1998/Math/MathML") return rect;
          return { ...rect, height: 0 };
        };
      });
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.until(() => {
        const formulas = Array.from(document.querySelectorAll(".mekso-formula"));
        return formulas.length === 1 && formulas.every((node) => !node.querySelector("math") && node.textContent === node.dataset.meksoLinear);
      }, null, "forced linear MathML fallback");
      assert.equal(await host.page.locator(".mekso-formula").textContent(), expected);
      await host.page.evaluate(() => {
        Element.prototype.getBoundingClientRect = window.__originalBoundingClientRect;
      });
    },
  },
  {
    case: "gentufa-mekso-named-division",
    name: "gentufa-mekso-named-in-denominator",
    run: async (host) => {
      // A named operation in a denominator keeps its grouping in every
      // linear surface, and the picture keeps its fraction.
      const expected = "2 ÷ (3 geĭ 4)";
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      const formula = host.page.locator(".mekso-formula");
      assert.equal(await formula.count(), 1);
      assert.equal(await formula.getAttribute("data-mekso-linear"), expected);
      assert.equal(await formula.getAttribute("aria-label"), expected);
      const copy = (selection) =>
        host.page.evaluate((selection) => {
          const output = document.querySelector("#gentufa-text-output");
          const denominator = output.querySelector(".mekso-formula mfrac > :last-child");
          const walker = document.createTreeWalker(denominator, NodeFilter.SHOW_TEXT);
          const inside = walker.nextNode();
          const range = document.createRange();
          if (selection === "denominator") {
            range.selectNodeContents(inside);
          } else {
            range.selectNodeContents(output);
          }
          return window.__copyRange(range);
        }, selection);
      // A selection inside the denominator copies the whole formula once,
      // and the whole output adds the word before it.
      assert.deepEqual(await copy("denominator"), { prevented: true, text: expected });
      assert.deepEqual(await copy("output"), { prevented: true, text: `li ${expected}` });
      checkFound(await host.find(expected), "the grouped formula", { count: 1, wholeMarks: true });
      assert.deepEqual(await copy("denominator"), { prevented: true, text: expected });
      await host.clear();
      await formula.click();
      const lojban = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="lojban"]').textContent();
      assert.equal(lojban, "re fe'i ci bi'e geĭ vo");
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="linear"]').click();
      const linear = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="linear"]').textContent();
      assert.equal(linear, expected);
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="markdown"]').click();
      const markdown = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="markdown"]').textContent();
      assert.match(markdown, /^\$[^$\n]+\$$/);
      assert.ok(markdown.includes("\\frac{2}{"), markdown);
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="mathml"]').click();
      const mathml = await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="mathml"]').textContent();
      assert.ok(mathml.startsWith('<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">'), mathml);
      assert.ok(mathml.includes("<mfrac>"), mathml);
      // The linear fallback shows the same reading as its text.
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "plain", false));
      await host.settle();
      await host.page.evaluate(() => {
        window.__jbotciMathmlSupport = false;
        window.__originalBoundingClientRect = Element.prototype.getBoundingClientRect;
        Element.prototype.getBoundingClientRect = function () {
          const rect = window.__originalBoundingClientRect.call(this);
          if (this.namespaceURI !== "http://www.w3.org/1998/Math/MathML") return rect;
          return { ...rect, height: 0 };
        };
      });
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.until(() => {
        const formulas = Array.from(document.querySelectorAll(".mekso-formula"));
        return formulas.length === 1 && formulas.every((node) => !node.querySelector("math") && node.textContent === node.dataset.meksoLinear);
      }, null, "forced linear MathML fallback");
      assert.equal(await host.page.locator(".mekso-formula").textContent(), expected);
      await host.page.evaluate(() => {
        Element.prototype.getBoundingClientRect = window.__originalBoundingClientRect;
      });
    },
  },
  {
    case: "gentufa-mekso-quadratic",
    name: "gentufa-mekso-folded",
    run: async (host) => {
      // Find folds compatibility variants and case (#1393), so a plain
      // query finds the mathematical italic of the linear spelling. Each
      // query finds what its italic spelling finds.
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      const formulaResults = (state) =>
        new Set(state.marks.filter((mark) => mark.inFormula).map((mark) => mark.index)).size;
      const find = async (query) => {
        const state = await host.find(query);
        state.marks = await host.page.evaluate(() =>
          Array.from(document.querySelectorAll("mark[data-page-find-match-index]"), (mark) => ({
            index: Number(mark.dataset.pageFindMatchIndex),
            text: mark.textContent,
            active: mark.getAttribute("aria-current") === "true",
            inFormula: !!mark.querySelector(".mekso-formula") || !!mark.closest(".mekso-formula"),
          })),
        );
        return state;
      };
      for (const [plain, italic, inFormulas] of [
        ["x", "𝑥", 3],
        ["X", "𝑥", 3],
        ["x2", "𝑥²", 1],
      ]) {
        const italicState = await find(italic);
        const italicCount = checkFound(italicState, italic, { wholeMarks: true });
        assert.equal(formulaResults(italicState), inFormulas, `${italic}: results inside a formula`);
        const state = await find(plain);
        checkFound(state, plain, { count: italicCount, wholeMarks: true });
        assert.equal(formulaResults(state), inFormulas, `${plain}: results inside a formula`);
      }
      // A plain query crosses the edge between the words and a formula.
      const crossing = await find("li x");
      checkFound(crossing, "li x", { count: 1, wholeMarks: true });
      assert.equal(formulaResults(crossing), 1, "li x: the result reaches into a formula");
      assert.ok(crossing.marks.some((mark) => !mark.inFormula), "li x: the result starts in the words");
      await host.clear();
    },
  },
  {
    case: "gentufa-mekso-long",
    run: async (host) => {
      await host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      assert.equal(await host.page.locator(".mekso-formula math").count(), 1);
      // The linear spelling has spaces around binary operators. Hits do not
      // overlap, so the 64 ones give 32 hits.
      checkFound(await host.find("1 + 1"), "long-chain repeated hits", { count: 32, wholeMarks: true });
      await host.clear();
      // The formula scrolls sideways in its own box, never down, and the
      // page does not get wider.
      const dimensions = await host.page.evaluate(() => {
        const formula = document.querySelector(".mekso-formula");
        return {
          viewport: window.innerWidth,
          page: document.documentElement.scrollWidth,
          scroll: [formula.scrollWidth, formula.clientWidth, formula.scrollHeight, formula.clientHeight],
        };
      });
      assert.ok(dimensions.page <= dimensions.viewport, JSON.stringify(dimensions));
      const [scrollWidth, clientWidth, scrollHeight, clientHeight] = dimensions.scroll;
      assert.ok(scrollWidth > clientWidth && scrollHeight <= clientHeight, JSON.stringify(dimensions));
      // The open popup stays inside the viewport. The last word and Copy
      // can be reached, and Copy copies the original words.
      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      await host.page.locator(".mekso-formula").focus();
      await host.page.locator(".mekso-formula").press("Enter");
      const open = await host.page.evaluate(() => {
        const popup = document.querySelector(".mekso-popup").getBoundingClientRect();
        const pane = document.querySelector('.mekso-popup .mekso-pane[data-mekso-tab="lojban"]');
        const words = Array.from(pane.querySelectorAll(".bracket-fragment"));
        const last = words[words.length - 1];
        last.scrollIntoView({ block: "nearest", inline: "nearest" });
        const word = last.getBoundingClientRect();
        const button = pane.querySelector(".mekso-copy");
        button.scrollIntoView({ block: "nearest", inline: "nearest" });
        const copy = button.getBoundingClientRect();
        return {
          viewport: window.innerWidth,
          page: document.documentElement.scrollWidth,
          popup: [popup.left, popup.right],
          word: [word.left, word.right],
          copy: [copy.left, copy.right],
          last: last.textContent.trim(),
          scrolls: pane.scrollHeight > pane.clientHeight,
          focusable: pane.tabIndex === 0,
        };
      });
      const inside = ([left, right]) => left >= 0 && right <= open.viewport;
      assert.ok(open.page <= open.viewport && inside(open.popup) && inside(open.word) && inside(open.copy), JSON.stringify(open));
      assert.equal(open.last, "pa");
      // A text that scrolls takes the keyboard focus.
      assert.equal(open.focusable, open.scrolls, JSON.stringify(open));
      await host.page.evaluate(() => {
        window.__copied = undefined;
        Object.defineProperty(navigator, "clipboard", {
          configurable: true,
          value: { writeText: async (value) => { window.__copied = value; } },
        });
      });
      await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="lojban"] .mekso-copy').click();
      await host.until(() => window.__copied !== undefined, null, "Copy");
      assert.equal(await host.page.evaluate(() => window.__copied), Array(64).fill("pa").join(" su'i "));
      assert.equal(await host.page.locator(".mekso-formula").getAttribute("aria-expanded"), "true");
      // The indented MathML of the long sum is taller than the text area,
      // so it scrolls and takes the focus.
      await host.page.locator('.mekso-popup .mekso-tab[data-mekso-tab="mathml"]').click();
      assert.equal(await host.page.locator('.mekso-popup .mekso-pane[data-mekso-tab="mathml"]').evaluate((pane) => pane.scrollHeight > pane.clientHeight && pane.tabIndex === 0), true);
    },
  },
  {
    case: "gentufa-blank",
    run: async (host) => checkFound(await host.find("lo"), "blank", { count: 0 }),
  },
  {
    case: "gentufa-error-fallback",
    run: async (host) => checkFound(await host.find("fallback needle"), "fallback", { count: 1 }),
  },
  {
    case: "settings-default",
    run: async (host) => {
      checkFound(await host.find("Definition is valid."), "valid", { count: 1 });
      checkFound(await host.find("Select a dialect"), "prompt", { count: 0 });
    },
  },
  {
    case: "settings-remove",
    run: async (host) => {
      await host.page.keyboard.press("Control+f");
      await host.settle();
      assert.equal(await host.page.evaluate(() => !!document.activeElement.closest(".settings-confirmation-card")), true);
      await host.page.locator(".settings-confirmation-card button", { hasText: "Cancel" }).click();
      await host.until(() => !document.querySelector(".settings-confirmation-card"), null, "cancel closes the dialog");
      checkFound(await host.find("Parsing"), "Parsing", { count: 1, marks: [0] });
    },
  },
  {
    case: "settings-stale",
    run: async (host) => {
      const message = await host.page.evaluate(() => window.__host.stale_dialect_message());
      checkFound(await host.find(message), "stale message", { count: 1 });
      checkFound(await host.find("Definition is valid."), "valid", { count: 0 });
    },
  },
  {
    case: "settings-mirror",
    run: async (host) => {
      // The definition text shows only in the editor and its highlight mirror.
      checkFound(await host.find("Definition is valid."), "valid", { count: 1 });
      assert.ok(await host.page.evaluate(() => document.querySelector(".settings-dialect-definition-highlight").textContent.includes("↦ lo su'u")));
      checkFound(await host.find("↦ lo su'u"), "mirror", { count: 0 });
    },
  },
];

async function mountHost(page, hostCase) {
  await page.goto(hostUrl);
  await page.evaluate(async (hostCase) => {
    const host = await import("/harness/browser_page_find.js");
    await host.default();
    window.__host = host;
    host.mount(hostCase);
    host.pump();
  }, hostCase);
  const findPage = new FindPage(page, true);
  await findPage.until(() => !!document.querySelector(".page-find-input"), null, `mount ${hostCase}`);
  return findPage;
}

test(`${engine}: page find on injected page states`, { skip: !hostUrl }, async (t) => {
  const browser = await launch();
  try {
    for (const width of WIDTHS) {
      for (const hostCase of HOST_CASES) {
        await t.test(`${width}: ${hostCase.name ?? hostCase.case}`, async () => {
          await withPage(browser, width, async (page) => {
            const host = await mountHost(page, hostCase.case);
            await hostCase.run(host);
          });
        });
      }
    }
  } finally {
    await browser.close();
  }
});

test(`${engine}: report a failure with edited text`, { skip: !hostUrl }, async () => {
  const browser = await launch();
  try {
    for (const width of WIDTHS) {
      for (const theme of ["day", "night"]) {
        await withPage(browser, width, async (page) => {
          const host = await mountHost(page, "gentufa-report-failure");
          await page.locator(".spa-shell").evaluate((shell, theme) => {
            shell.classList.remove("theme-day", "theme-night"); shell.classList.add(`theme-${theme}`);
          }, theme);
          const button = page.getByRole("button", { name: "Report this problem" });
          await button.focus(); await page.keyboard.press("Enter");
          await page.evaluate(() => window.__host.pump());
          const dialog = page.getByRole("dialog", { name: "Report this problem" });
          await dialog.waitFor();
          const field = dialog.locator("textarea");
          const report = await field.inputValue();
          assert.match(report, /^What I did:/);
          assert.match(report, /What happened:\nThe worker failed\./);
          assert.match(report, /Text:\nmi klama le zarci/);
          assert.match(report, /Page: https?:\/\//);
          assert.ok(!report.includes("GentufaWebState"));
          if (process.env.JBOTCI_REPORT_SCREENSHOT_DIR) {
            await page.screenshot({ path: `${process.env.JBOTCI_REPORT_SCREENSHOT_DIR}/gentufa-${theme}-${width}.png` });
          }
          await field.fill("Edited report: mi klama & more");
          await page.evaluate(() => window.__host.pump());
          for (const label of ["Open a GitHub issue", "Send an email"]) {
            const href = await dialog.getByRole("link", { name: label }).getAttribute("href");
            assert.equal(new URL(href).searchParams.get("body"), "Edited report: mi klama & more");
          }
          if (width === WIDTHS[0] && theme === "day" && engine === "chromium") {
            await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
            await page.evaluate(() => navigator.clipboard.writeText("known clipboard text"));
            await page.context().clearPermissions();
            await page.context().grantPermissions(["clipboard-read"]);
            await dialog.getByRole("button", { name: "Copy", exact: true }).click();
            await page.evaluate(() => window.__host.pump());
            await host.until(() => document.querySelector(".problem-report-status")?.textContent.includes("Could not copy."), null, "clipboard refusal");
            assert.equal(await page.evaluate(() => navigator.clipboard.readText()), "known clipboard text");
            assert.equal(await field.evaluate(el => el.selectionEnd - el.selectionStart), (await field.inputValue()).length);
            await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
            await dialog.getByRole("button", { name: "Copy", exact: true }).click();
            await host.until(() => document.querySelector(".problem-report-status")?.textContent === "Copied.", null, "clipboard success");
            assert.equal(await page.evaluate(() => navigator.clipboard.readText()), "Edited report: mi klama & more");
            const long = "long report ".repeat(300);
            await field.fill(long); await page.evaluate(() => window.__host.pump());
            const action = dialog.getByRole("button", { name: "Open a GitHub issue" });
            assert.equal(await dialog.getByRole("link", { name: "Open a GitHub issue" }).count(), 0);
            await action.click();
            await host.until(() => document.querySelector(".problem-report-status")?.textContent.includes("Open the form"), null, "long report copied");
            assert.equal(await page.evaluate(() => navigator.clipboard.readText()), long);
            assert.equal(await dialog.getByRole("link", { name: "Open a GitHub issue" }).count(), 1);
            await field.fill(long + " edited"); await page.evaluate(() => window.__host.pump());
            assert.equal(await dialog.getByRole("link", { name: "Open a GitHub issue" }).count(), 0);
          }
          await page.keyboard.press("Escape"); await page.evaluate(() => window.__host.pump());
          await host.until(() => document.activeElement?.classList.contains("problem-report-trigger"), null, "return focus to trigger");
        });
      }
    }
    await withPage(browser, 1280, async (page) => {
      await mountHost(page, "cukta-report-loading");
      assert.equal(await page.getByRole("button", { name: "Report this problem" }).count(), 0);
    });
    await withPage(browser, 1280, async (page) => {
      await mountHost(page, "cukta-report-failure");
      assert.equal(await page.getByRole("button", { name: "Report this problem" }).count(), 1);
    });
    await withPage(browser, 1280, async (page) => {
      const host = await mountHost(page, "gentufa-export-report");
      await page.evaluate(() => window.__host.set_gentufa_view("blocks", "groups", false));
      await host.until(() => !!document.querySelector(".blocks-svg-link button"), null, "export control");
      await page.getByRole("button", { name: "SVG", exact: true }).dispatchEvent("click");
      await host.until(() => !!document.querySelector(".blocks-svg-link .problem-report-trigger"), null, "export failed");
      await page.locator(".blocks-svg-link .problem-report-trigger").focus();
      await page.locator(".blocks-svg-link .problem-report-trigger").dispatchEvent("click");
      await host.until(() => !!document.querySelector("#problem-report-text"), null, "export report");
      assert.match(await page.locator("#problem-report-text").inputValue(), /mi klama le zarci/);
      await page.locator("#problem-report-text").fill("my unfinished explanation");
      await page.evaluate(() => window.__host.replace_gentufa());
      await host.until(() => document.querySelector(".parse-page")?.textContent.includes("do"), null, "replacement result");
      assert.equal(await page.locator(".blocks-svg-link .problem-report-trigger").count(), 0);
      assert.equal(await page.locator("#problem-report-text").inputValue(), "my unfinished explanation");
      await page.keyboard.press("Escape"); await host.settle();
      await host.until(() => document.activeElement?.classList.contains("spa-main"), null, "return focus to page");
    });
    if (process.env.JBOTCI_REPORT_SCREENSHOT_DIR) {
      await withPage(browser, 390, async (page) => {
        await mountHost(page, "settings-remove");
        await page.locator(".settings-confirmation-card").waitFor();
        await page.screenshot({ path: `${process.env.JBOTCI_REPORT_SCREENSHOT_DIR}/existing-dialog-390.png` });
      });
    }
    await withPage(browser, 390, async (page) => {
      await mountHost(page, "settings-stale");
      await page.getByRole("button", { name: "Report this problem" }).click();
      await page.evaluate(() => window.__host.pump());
      const dialog = page.getByRole("dialog", { name: "Report this problem" });
      await dialog.waitFor();
      assert.match(await dialog.locator("textarea").inputValue(), /^What I did or saw:/);
      if (process.env.JBOTCI_REPORT_SCREENSHOT_DIR) {
        await page.screenshot({ path: `${process.env.JBOTCI_REPORT_SCREENSHOT_DIR}/settings-390.png` });
      }
    });
  } finally { await browser.close(); }
});

// A tap on a formula opens its popup, a tap on Copy copies the original
// words while the popup stays open, and a tap outside closes it.
test(`${engine}: a tap opens the popup of a formula`, { skip: !hostUrl }, async () => {
  const browser = await launch();
  try {
    const context = await browser.newContext({ viewport: { width: 390, height: 900 }, hasTouch: true });
    await context.addInitScript(PAGE_HELPERS);
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    try {
      const host = await mountHost(page, "gentufa-mekso-division");
      await page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      await page.evaluate(() => {
        window.__copied = undefined;
        Object.defineProperty(navigator, "clipboard", {
          configurable: true,
          value: { writeText: async (value) => { window.__copied = value; } },
        });
      });
      const popup = page.locator(".mekso-popup");
      const isOpen = () => popup.evaluate((node) => !node.hidden);
      await page.locator(".mekso-formula").tap();
      assert.equal(await isOpen(), true);
      await page.locator('.mekso-pane[data-mekso-tab="lojban"] .mekso-copy').tap();
      await host.until(() => window.__copied !== undefined, null, "Copy");
      assert.equal(await page.evaluate(() => window.__copied), "pa fe'i re");
      assert.equal(await isOpen(), true);
      await page.locator(".page-find-input").tap();
      assert.equal(await isOpen(), false);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  } finally {
    await browser.close();
  }
});

// An open popup keeps its place while it stays open: it stands under its
// formula, and when the width changes it moves back inside the viewport less
// the 16px gutters. The move never changes its state or focus.
test(`${engine}: an open formula popup stays inside the viewport when the width changes`, { skip: !hostUrl }, async (t) => {
  const browser = await launch();
  const margin = 16;
  // Two animation frames: the shell places the open popup once per frame.
  const frames = (page) => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const resize = async (page, width) => {
    await page.setViewportSize({ width, height: 900 });
    await frames(page);
  };
  const box = (page, index) =>
    page.evaluate((index) => {
      const formula = document.querySelectorAll("#gentufa-text-output .mekso-formula")[index];
      const popup = document.querySelectorAll("#gentufa-text-output .mekso-popup")[index];
      const anchor = formula.getBoundingClientRect();
      const rect = popup.getBoundingClientRect();
      return {
        open: !popup.hidden,
        expanded: formula.getAttribute("aria-expanded"),
        left: rect.left,
        right: rect.right,
        top: rect.top,
        anchorLeft: anchor.left,
        anchorBottom: anchor.bottom,
        viewport: document.documentElement.clientWidth,
        page: document.documentElement.scrollWidth,
      };
    }, index);
  const placed = (box, label) => {
    assert.ok(
      box.open && box.left >= margin - 1 && box.right <= box.viewport - margin + 1 && box.page <= box.viewport,
      `${label}: ${JSON.stringify(box)}`,
    );
    // Under the formula, and left-aligned with it when there is room.
    assert.ok(Math.abs(box.top - box.anchorBottom - 5) <= 1, `${label}: ${JSON.stringify(box)}`);
    const room = box.anchorLeft >= margin && box.anchorLeft + (box.right - box.left) <= box.viewport - margin;
    if (room) { assert.ok(Math.abs(box.left - box.anchorLeft) <= 1, `${label}: ${JSON.stringify(box)}`); }
  };
  // The first word, the last word and Copy of the Lojban tab each scroll
  // into view inside the viewport.
  const reachable = (page, index) =>
    page.evaluate((index) => {
      const popup = document.querySelectorAll("#gentufa-text-output .mekso-popup")[index];
      const pane = popup.querySelector('.mekso-pane[data-mekso-tab="lojban"]');
      // Not every word is a link, so the words are the text of the tab.
      const texts = [];
      const walker = document.createTreeWalker(pane, NodeFilter.SHOW_TEXT);
      while (walker.nextNode()) {
        if (walker.currentNode.data.trim()) { texts.push(walker.currentNode); }
      }
      const first = texts[0];
      const last = texts[texts.length - 1];
      const visible = (node) => {
        const element = node.nodeType === Node.TEXT_NODE ? node.parentElement : node;
        element.scrollIntoView({ block: "nearest", inline: "nearest" });
        let rect = element.getBoundingClientRect();
        if (node.nodeType === Node.TEXT_NODE) {
          const range = document.createRange();
          range.selectNodeContents(node);
          rect = range.getBoundingClientRect();
        }
        return rect.left >= 0 && rect.right <= document.documentElement.clientWidth && rect.top >= 0 && rect.bottom <= window.innerHeight;
      };
      return {
        first: first.data.trim().split(/\s+/)[0],
        last: last.data.trim().split(/\s+/).pop(),
        reachable: [visible(first), visible(last), visible(pane.querySelector(".mekso-copy"))],
      };
    }, index);
  const stubClipboard = (page) =>
    page.evaluate(() => {
      window.__copied = undefined;
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { writeText: async (value) => { window.__copied = value; } },
      });
    });
  const withHost = async (width, hostCase, body) => {
    const context = await browser.newContext({ viewport: { width, height: 900 } });
    await context.addInitScript(PAGE_HELPERS);
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    try {
      const host = await mountHost(page, hostCase);
      await page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
      await host.settle();
      await host.until(() => document.__jbotciMeksoController === true, null, "formula controller");
      await body(page, host);
      assert.deepEqual(errors, []);
    } finally {
      await context.close();
    }
  };
  const lojbanCopy = (page, index) =>
    page.locator("#gentufa-text-output .mekso-popup").nth(index).locator('.mekso-pane[data-mekso-tab="lojban"] .mekso-copy');
  // The solution formula stands for these words, as plain writes them.
  const fourthWords =
    "veĭ va'a by ku'e su'i ja vu'u fe'a veĭ by bi'e te'a re vu'u vo bi'e pi'i .a bu bi'e pi'i cy ve'o ku'e ve'o fe'i re bi'e pi'i .a bu";
  try {
    await t.test("an open popup follows 520, 900 and 390 px", async () => {
      await withHost(520, "gentufa-mekso-quadratic", async (page, host) => {
        const index = await page.locator("#gentufa-text-output .mekso-formula").evaluateAll((nodes) => nodes.findIndex((node) => node.dataset.meksoLinear.includes("√")));
        assert.ok(index >= 0);
        const formula = page.locator("#gentufa-text-output .mekso-formula").nth(index);
        await formula.focus();
        await formula.press("Enter");
        await frames(page);
        placed(await box(page, index), "520");
        await resize(page, 900);
        placed(await box(page, index), "900");
        await resize(page, 390);
        const narrow = await box(page, index);
        placed(narrow, "390");
        assert.equal(narrow.expanded, "true");
        assert.deepEqual(await reachable(page, index), { first: "veĭ", last: "bu", reachable: [true, true, true] });
        await stubClipboard(page);
        await lojbanCopy(page, index).click();
        await host.until(() => window.__copied !== undefined, null, "Copy");
        assert.equal(await page.evaluate(() => window.__copied), fourthWords);
        assert.equal((await box(page, index)).open, true);
      });
    });

    await t.test("an open popup of formula 1 follows 700 to 390 px and stays open", async () => {
      await withHost(700, "gentufa-mekso-quadratic", async (page) => {
        const formula = page.locator("#gentufa-text-output .mekso-formula").first();
        await formula.click();
        await frames(page);
        placed(await box(page, 0), "700");
        await resize(page, 390);
        placed(await box(page, 0), "390");
        // Focus and pointer leave, and the popup stays open.
        await page.locator(".page-find-input").focus();
        await page.mouse.move(0, 0);
        await new Promise((resolve) => setTimeout(resolve, 400));
        const open = await box(page, 0);
        placed(open, "after leaving");
        assert.equal(open.expanded, "true");
      });
    });

    for (const fallback of [false, true]) {
      await t.test(`Escape after a reflow with Find keeps the popup closed${fallback ? " in the linear fallback" : ""}`, async () => {
        await withHost(520, "gentufa-mekso-quadratic", async (page, host) => {
          const index = await page.locator("#gentufa-text-output .mekso-formula").evaluateAll((nodes) => nodes.findIndex((node) => node.dataset.meksoLinear.includes("√")));
          assert.ok(index >= 0);
          if (fallback) {
            await page.evaluate(() => window.__host.set_gentufa_view("blocks", "plain", false));
            await host.settle();
            await page.evaluate(() => {
              window.__jbotciMathmlSupport = false;
              window.__originalBoundingClientRect = Element.prototype.getBoundingClientRect;
              Element.prototype.getBoundingClientRect = function () {
                const rect = window.__originalBoundingClientRect.call(this);
                if (this.namespaceURI !== "http://www.w3.org/1998/Math/MathML") return rect;
                return { ...rect, height: 0 };
              };
            });
            await page.evaluate(() => window.__host.set_gentufa_view("blocks", "mekso", false));
            await host.until(() => {
              const formulas = Array.from(document.querySelectorAll(".mekso-formula"));
              return formulas.length === 6 && formulas.every((formula) => !formula.querySelector("math") && formula.textContent === formula.dataset.meksoLinear);
            }, null, "forced linear MathML fallback");
            await page.evaluate(() => {
              Element.prototype.getBoundingClientRect = window.__originalBoundingClientRect;
            });
          }
          const formula = page.locator("#gentufa-text-output .mekso-formula").nth(index);
          await formula.focus();
          await formula.press("Enter");
          assert.equal((await box(page, index)).open, true);
          // Find marks reflow the text while the popup is open.
          checkFound(await host.find("𝑏"), "find while the popup is open", { wholeMarks: true });
          await resize(page, 900);
          placed(await box(page, index), "reflow with Find");
          await lojbanCopy(page, index).focus();
          await page.keyboard.press("Escape");
          const focused = () => formula.evaluate((node) => document.activeElement === node);
          assert.equal(await focused(), true);
          await resize(page, 390);
          await new Promise((resolve) => setTimeout(resolve, 400));
          assert.deepEqual(await box(page, index).then(({ open, expanded }) => ({ open, expanded })), { open: false, expanded: "false" });
          assert.equal(await focused(), true);
          await host.clear();
        });
      });
    }

    await t.test("a new popup element for the open pair shows the tab used last", async () => {
      await withHost(900, "gentufa-mekso-quadratic", async (page, host) => {
        const index = await page.locator("#gentufa-text-output .mekso-formula").evaluateAll((nodes) => nodes.findIndex((node) => node.dataset.meksoLinear.includes("√")));
        assert.ok(index >= 0);
        await page.locator("#gentufa-text-output .mekso-formula").nth(index).click();
        const popup = page.locator("#gentufa-text-output .mekso-popup").nth(index);
        await popup.locator('.mekso-tab[data-mekso-tab="markdown"]').click();
        // Find marks give the formula a new element, but no render of this
        // host gives the popup one. So the test puts a new popup element in
        // place, as a render does: hidden, on the first tab.
        checkFound(await host.find("𝑏"), "find while the popup is open", { wholeMarks: true });
        await popup.evaluate((node) => {
          const fresh = node.cloneNode(true);
          fresh.hidden = true;
          fresh.querySelectorAll(":scope > .mekso-tabs > .mekso-tab").forEach((tab, index) => {
            tab.setAttribute("aria-selected", index === 0 ? "true" : "false");
            tab.tabIndex = index === 0 ? 0 : -1;
          });
          fresh.querySelectorAll(":scope > .mekso-pane").forEach((pane, index) => {
            pane.hidden = index !== 0;
          });
          fresh.__fresh = true;
          node.replaceWith(fresh);
        });
        await frames(page);
        const state = await popup.evaluate((node) => ({
          fresh: node.__fresh === true,
          open: !node.hidden,
          selected: Array.from(node.querySelectorAll(":scope > .mekso-tabs > .mekso-tab"))
            .filter((tab) => tab.getAttribute("aria-selected") === "true")
            .map((tab) => tab.dataset.meksoTab),
          shown: Array.from(node.querySelectorAll(":scope > .mekso-pane"))
            .filter((pane) => !pane.hidden)
            .map((pane) => pane.dataset.meksoTab),
        }));
        assert.deepEqual(state, { fresh: true, open: true, selected: ["markdown"], shown: ["markdown"] });
        assert.equal((await box(page, index)).expanded, "true");
      });
    });

    await t.test("an open long chain follows 390 and 700 px", async () => {
      await withHost(390, "gentufa-mekso-long", async (page, host) => {
        const formula = page.locator("#gentufa-text-output .mekso-formula");
        await formula.focus();
        await formula.press("Enter");
        await frames(page);
        placed(await box(page, 0), "390");
        await resize(page, 700);
        placed(await box(page, 0), "700");
        await resize(page, 390);
        placed(await box(page, 0), "390 again");
        assert.deepEqual(await reachable(page, 0), { first: "pa", last: "pa", reachable: [true, true, true] });
        await stubClipboard(page);
        await lojbanCopy(page, 0).click();
        await host.until(() => window.__copied !== undefined, null, "Copy");
        assert.equal(await page.evaluate(() => window.__copied), Array(64).fill("pa").join(" su'i "));
        assert.equal((await box(page, 0)).open, true);
      });
    });
  } finally {
    await browser.close();
  }
});

// A step asks for a scroll, and its timer fires. Then a signal of the page
// changes, and the host runs the scroll task before it draws the new view.
// The index memo still holds the old view then, so the scroll must read the
// view memo itself, or it scrolls to a mark of a view that is about to go.
test(`${engine}: a queued scroll is dropped after a pending view change`, { skip: !hostUrl }, async (t) => {
  const cases = [
    {
      name: "diagnostics pane",
      case: "gentufa-styled-note",
      query: "red",
      change: async (host) => host.page.locator(".gentufa-diagnostics-toggle").click(),
    },
    {
      name: "orthography",
      case: "vlacku-matrix",
      query: "spageti",
      change: async (host) => host.page.evaluate(() => window.__host.set_orthography("cyrillic")),
    },
    {
      name: "result output",
      case: "gentufa-outputs",
      query: "bracket visible",
      change: async (host) => host.page.evaluate(() => window.__host.set_gentufa_view("blocks", "plain", true)),
    },
  ];
  const browser = await launch();
  try {
    for (const hostCase of cases) {
      await t.test(hostCase.name, async () => {
        await withPage(browser, WIDTHS[0], async (page) => {
          const host = await mountHost(page, hostCase.case);
          await host.find(hostCase.query);
          await page.evaluate(() => {
            const timers = new Map();
            let next = 1;
            window.setTimeout = (callback) => {
              const id = next++;
              timers.set(id, callback);
              return id;
            };
            window.clearTimeout = (id) => timers.delete(id);
            window.__fire = () => {
              const pending = [...timers.values()];
              timers.clear();
              for (const callback of pending) callback();
            };
            window.__flush = () => {
              while (timers.size) {
                const pending = [...timers.entries()];
                timers.clear();
                for (const [, callback] of pending) callback();
                window.__host.pump();
              }
            };
            window.__scrolls = [];
            Element.prototype.scrollIntoView = function () {
              window.__scrolls.push(Number(this.dataset.pageFindMatchIndex));
            };
          });
          const builds = await page.evaluate(() => window.__host.render_counts()[1]);
          await host.key("Enter");
          await page.evaluate(() => window.__fire());
          await hostCase.change(host);
          // Render the changed page only after the scroll timer fires.
          await host.settle();
          assert.deepEqual(await page.evaluate(() => {
            window.__flush();
            return window.__scrolls.splice(0);
          }), []);
          assert.ok(await page.evaluate((before) => window.__host.render_counts()[1] > before, builds), "the view changed");
        });
      });
    }
  } finally {
    await browser.close();
  }
});


// A signal of the page changes, and Enter comes before the host draws the
// new view. The control still holds the result set of the old view.
// With other content, that set is stale. This case shows what the reader
// sees: no stale active mark, and the next step starts from no result. It
// cannot show the step check itself, because the sync effect clears a stale
// step before any render draws it. The unit test
// `a_page_find_step_runs_only_in_the_current_result_set` pins that check.
// With the same content in a new view, the set is still current, so the
// step must run. That case fails if the check is too strict.
test(`${engine}: a step checks a pending view change`, { skip: !hostUrl }, async (t) => {
  const browser = await launch();
  const activeMarks = async (host) => (await host.state()).marks.filter((mark) => mark.active).map((mark) => mark.index);
  try {
    await t.test("other content", async () => {
      await withPage(browser, WIDTHS[0], async (page) => {
        const host = await mountHost(page, "gentufa-styled-note");
        checkFound(await host.find("red"), "red", { count: 2 });
        await page.locator(".gentufa-diagnostics-toggle").click();
        await page.locator(".page-find-input").press("Enter");
        await host.until(() => window.__pageFind.counter() === "0/0", null, "collapse removes both marks");
        assert.deepEqual(await activeMarks(host), []);
        // No stale active mark shows, and the next step starts from no result.
        await page.locator(".gentufa-diagnostics-toggle").click();
        // With no active result the counter shows 1 of the count.
        await host.until(
          () => window.__pageFind.counter() === "1/2" && window.__pageFind.marks().length > 0 && !window.__pageFind.marks().some((mark) => mark.active),
          null,
          "expand shows both marks, none active",
        );
        await host.key("Enter");
        await host.until(() => window.__pageFind.marks().some((mark) => mark.active), null, "Enter after expand");
        assert.equal((await host.state()).counter, "1/2");
        assert.deepEqual(await activeMarks(host), [0]);
      });
    });
    await t.test("same content", async () => {
      await withPage(browser, WIDTHS[0], async (page) => {
        const host = await mountHost(page, "vlacku-matrix");
        await page.evaluate(() => window.__host.set_orthography("latin"));
        await host.settle();
        checkFound(await host.find("spageti"), "spageti", { count: 9 });
        const builds = await page.evaluate(() => window.__host.render_counts()[1]);
        await page.evaluate(() => window.__host.set_orthography("latin"));
        await page.locator(".page-find-input").press("Enter");
        await host.until(() => window.__pageFind.marks().some((mark) => mark.active), null, "Enter on the rebuilt view");
        assert.equal((await host.state()).counter, "1/9");
        assert.deepEqual(await activeMarks(host), [0]);
        assert.ok(await page.evaluate((before) => window.__host.render_counts()[1] > before, builds), "the view was built again");
      });
    });
  } finally {
    await browser.close();
  }
});

test(`${engine}: a scroll runs only for the presentation that asked for it`, { skip: !hostUrl }, async () => {
  const browser = await launch();
  try {
    await withPage(browser, WIDTHS[0], async (page) => {
      const host = await mountHost(page, "cukta-index");
      await host.find("needle");
      // From here on the test runs the timers itself, so a scroll waits in
      // the queue until the test flushes it.
      await page.evaluate(() => {
        const timers = new Map();
        let next = 1;
        window.setTimeout = (callback) => {
          const id = next++;
          timers.set(id, callback);
          return id;
        };
        window.clearTimeout = (id) => timers.delete(id);
        // Run the timers that are due, but not the renderer.
        window.__fire = () => {
          const pending = [...timers.values()];
          timers.clear();
          for (const callback of pending) callback();
        };
        window.__flush = () => {
          while (timers.size) {
            const pending = [...timers.entries()];
            timers.clear();
            for (const [, callback] of pending) callback();
            window.__host.pump();
          }
        };
        window.__scrolls = [];
        Element.prototype.scrollIntoView = function () {
          window.__scrolls.push(Number(this.dataset.pageFindMatchIndex));
        };
      });
      const step = async (key) => {
        await page.locator(".page-find-input").press(key);
        await page.evaluate(() => window.__host.pump());
      };
      const flush = () => page.evaluate(() => {
        window.__flush();
        return window.__scrolls.splice(0);
      });

      // One step: one scroll to its result.
      await step("Enter");
      assert.deepEqual(await flush(), [0]);
      // A second step before the first scroll runs: only the second scrolls.
      await step("Enter");
      await step("Enter");
      assert.deepEqual(await flush(), [0]);
      // Steps that wrap back to the result of the first step, each with a
      // render. Only the newest request scrolls, though the first one names
      // the same mark.
      const count = Number((await page.evaluate(() => window.__pageFind.counter())).split("/")[1]);
      for (let index = 0; index <= count; index += 1) await step("Enter");
      const active = await page.evaluate(() => Number(document.querySelector('mark[aria-current="true"]').dataset.pageFindMatchIndex));
      assert.deepEqual(await flush(), [active]);
      // Escape before the scroll runs: no scroll. The presentation that the
      // scroll checks against can still be the one of the old query.
      // The scroll timer fires, then Escape runs its handler, and the
      // renderer runs the scroll task before it draws the empty query. The
      // presentation that the task checks against is still the one of the
      // old query.
      await step("Enter");
      await page.evaluate(() => window.__fire());
      await page.locator(".page-find-input").press("Escape");
      assert.deepEqual(await flush(), []);
      await host.find("needle");
      // A new query before the scroll runs: no scroll.
      await step("Enter");
      await page.locator(".page-find-input").fill("needl");
      await page.evaluate(() => window.__host.pump());
      assert.deepEqual(await flush(), []);
    });
  } finally {
    await browser.close();
  }
});
