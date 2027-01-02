// Serve the web build and set JBOTCI_TEST_URL. For the marked book,
// also set JBOTCI_TEST_EXPECT_CLL_MARKS=1 and JBOTCI_TEST_SCREENSHOTS.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const basePath = baseUrl ? new URL(baseUrl).pathname.replace(/\/+$/, "") : "";
const marked = process.env.JBOTCI_TEST_EXPECT_CLL_MARKS === "1";
const unmarked = process.env.JBOTCI_TEST_EXPECT_NO_CLL_MARKS === "1";
const probe = process.env.JBOTCI_TEST_EXPECT_CLL_PROBE === "1";
const screenshots = process.env.JBOTCI_TEST_SCREENSHOTS;
const WAIT = { timeout: 120000 };

async function browser() {
  const require = createRequire(import.meta.url);
  return require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core").chromium.launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function checkLinks(card) {
  const links = card.locator(":scope > .dictionary-cll-links .dictionary-cll-link");
  for (const link of await links.all()) {
    assert.match(await link.innerText(), /^CLL [0-9]+\.[0-9]+/);
    assert.match(await link.getAttribute("href"), /\/cukta\/section\//);
    assert.equal(await link.locator("a").count(), 0, "a title must not contain a link");
    if (await link.evaluate(() => matchMedia("(pointer: coarse)").matches)) {
      assert.ok((await link.boundingBox()).height >= 24, "touch target is at least 24 pixels high");
    }
  }
  assert.equal(await card.locator(":scope > .dictionary-cll-links").count(), (await links.count()) ? 1 : 0);
  return links;
}

test("dictionary section links fit and navigate", { skip: !baseUrl }, async (t) => {
  const instance = await browser();
  t.after(() => instance.close());
  if (screenshots) await mkdir(screenshots, { recursive: true });
  for (const width of [390, 1200]) for (const colorScheme of ["light", "dark"]) {
    const context = await instance.newContext({ viewport: { width, height: 844 }, colorScheme, hasTouch: width === 390 });
    try {
      const page = await context.newPage();
      for (const [word, expected] of [["broda", 1], ["jai", 3], ["lo", 6], ["nai", 8], ["zo'e", 2], ["semau", 2], ["denpa bu", 1]]) {
        await page.goto(new URL(`${basePath}/vlacku/${encodeURIComponent(word)}`, baseUrl).href);
        const card = page.locator(".dictionary-results .result-card").first();
        await card.waitFor(WAIT);
        await page.evaluate(() => document.fonts.ready);
        const links = await checkLinks(card);
        if (marked) assert.equal(await links.count(), expected, word);
        if (unmarked) assert.equal(await links.count(), 0, word);
        if (probe) {
          const reads = await page.evaluate(async () => (await import(window.JBOTCI_WEB_BOOTSTRAP.mainModuleUrl)).jbotciCllSiteAccessCount());
          assert.equal(reads, 0, "the dictionary page must not load the book");
        }
        if (marked && word === "broda") {
          assert.match(await links.first().innerText(), /^CLL 7\.5: Assignable pro-sumti and pro-bridi:/);
          assert.equal(await links.first().locator(".cited-form").count(), 2);
        }
        if (screenshots) await page.screenshot({ path: join(screenshots, `dictionary-${word.replace("'", "h")}-${width}-${colorScheme}.png`) });
        if (await links.count()) {
          const href = await links.first().getAttribute("href");
          if (width === 390) await links.first().tap();
          else { await links.first().focus(); await page.keyboard.press("Enter"); }
          await page.waitForURL((url) => url.pathname === new URL(href, baseUrl).pathname, WAIT);
        }
      }
    } finally { await context.close(); }
  }
});

test("dotted and spaced headwords keep their own links", { skip: !baseUrl }, async (t) => {
  const instance = await browser();
  t.after(() => instance.close());
  const context = await instance.newContext({ viewport: { width: 390, height: 844 } });
  try {
    const page = await context.newPage();
    for (const [word, count] of [[".abu", 4], [".ije", 3], ["denpa bu", 1], ["zo'e", 2], ["co'e", 2]]) {
      await page.goto(new URL(`${basePath}/vlacku/${encodeURIComponent(word)}`, baseUrl).href);
      const card = page.locator(".dictionary-results .result-card").first();
      await card.waitFor(WAIT);
      const links = await checkLinks(card);
      if (marked) assert.equal(await links.count(), count, word);
      if (unmarked) assert.equal(await links.count(), 0, word);
      if (marked && ["zo'e", "co'e"].includes(word)) {
        assert.match(await links.first().innerText(), /^CLL 7\.7: Indefinite pro-sumti and pro-bridi:/);
        assert.equal(await links.first().locator(".cited-form").count(), 2);
      }
    }
  } finally { await context.close(); }
});

test("word cards show the same section links", { skip: !baseUrl }, async (t) => {
  const instance = await browser();
  t.after(() => instance.close());
  if (screenshots) await mkdir(screenshots, { recursive: true });
  for (const width of [390, 1200]) for (const colorScheme of ["light", "dark"]) {
    const context = await instance.newContext({ viewport: { width, height: 844 }, colorScheme, hasTouch: width === 390 });
    try {
      const page = await context.newPage();
      const url = new URL(`${basePath}/gentufa`, baseUrl);
      url.search = new URLSearchParams({ text: "lo broda cu jai broda .i mi pu nai klama .i zo'e cu broda .i semau lo broda cu broda .i denpa bu", dialect: "()", output: "plain" });
      await page.goto(url.href);
      await page.locator("#gentufa-text-output").waitFor(WAIT);
      await page.evaluate(() => document.fonts.ready);
      for (const [word, expected] of [["broda", 1], ["jai", 3], ["lo", 6], ["nai", 8], ["zo'e", 2]]) {
        const destination = encodeURIComponent(word).replaceAll("'", "%27");
        const trigger = page.locator(`#gentufa-text-output .bracket-word-link[href$="/vlacku/${destination}"]`).first();
        await trigger.hover();
        const card = page.locator('.bracket-dictionary-tooltip-external > .rich-dictionary-tooltip[data-dictionary-tooltip-active="true"]')
          .filter({ has: page.locator(".tooltip-word", { hasText: word }) }).first();
        await card.waitFor(WAIT);
        await page.waitForFunction((element) => element.hasAttribute("data-jbotci-position-ready"), await card.elementHandle(), WAIT);
        const links = await checkLinks(card);
        if (marked) assert.equal(await links.count(), expected, word);
        if (unmarked) assert.equal(await links.count(), 0, word);
        if (screenshots) await page.screenshot({ path: join(screenshots, `word-card-${word.replace("'", "h")}-${width}-${colorScheme}.png`) });
        const rect = await card.boundingBox();
        assert.ok(rect.x >= 0 && rect.x + rect.width <= width && rect.y >= 0 && rect.y + rect.height <= 844, word);
        if (width === 390 && ["lo", "nai"].includes(word)) {
          const definition = card.locator(":scope > .tooltip-copy").first();
          assert.ok(await definition.isVisible(), `${word} definition is visible`);
          const bounds = await definition.boundingBox();
          assert.ok(bounds.y >= rect.y && bounds.y + bounds.height <= rect.y + rect.height, `${word} definition remains in the card`);
        }
        if (await links.count()) {
          await links.last().scrollIntoViewIfNeeded();
          const last = await links.last().boundingBox();
          const frame = await card.boundingBox();
          assert.ok(last.y >= frame.y - 1 && last.y + last.height <= frame.y + frame.height + 1, `last link in ${word}`);
          if (screenshots && expected === 8) await page.screenshot({ path: join(screenshots, `word-card-nai-${width}-${colorScheme}-last.png`) });
        }
      }
    } finally { await context.close(); }
  }
});

test("compound headword cards show their own links", { skip: !baseUrl }, async (t) => {
  const instance = await browser();
  t.after(() => instance.close());
  for (const word of ["denpa bu", "semau"]) for (const width of [390, 1200]) for (const colorScheme of ["light", "dark"]) {
    const context = await instance.newContext({ viewport: { width, height: 844 }, colorScheme, hasTouch: width === 390 });
    try {
      const page = await context.newPage();
      await page.goto(new URL(`${basePath}/host.html`, baseUrl).href);
      await page.evaluate(async ({ scheme, word }) => {
        const host = await import("/harness/browser_page_find.js");
        await host.default();
        host.mount(word === "semau" ? "dictionary-card-semau" : "dictionary-card-denpa");
        host.pump();
        document.querySelector(".spa-shell").classList.add("app-page", scheme === "dark" ? "theme-night" : "theme-day");
        document.querySelector(".rich-dictionary-tooltip").setAttribute("data-jbotci-position-ready", "true");
      }, { scheme: colorScheme, word });
      const host = page.locator(".dictionary-tooltip-host");
      await host.focus();
      const card = host.locator(":scope > .rich-dictionary-tooltip");
      await card.waitFor(WAIT);
      const links = await checkLinks(card);
      if (marked) assert.equal(await links.count(), word === "semau" ? 2 : 1);
      if (screenshots) await page.screenshot({ path: join(screenshots, `word-card-${word.replace(" ", "-")}-${width}-${colorScheme}.png`) });
    } finally { await context.close(); }
  }
});

test("a reference card keeps its section link available", { skip: !baseUrl }, async (t) => {
  const instance = await browser();
  t.after(() => instance.close());
  for (const touch of [false, true]) {
    const context = await instance.newContext({ viewport: { width: 390, height: 844 }, hasTouch: touch });
    try {
      const page = await context.newPage();
      const url = new URL(`${basePath}/gentufa`, baseUrl);
      url.search = new URLSearchParams({ text: "ko'a broda", dialect: "()", glosses: "true" });
      await page.goto(url.href);
      const trigger = page.locator('.blocks-grid .reference-tooltip-trigger:has([data-ref-role="reference"])').first();
      await trigger.waitFor(WAIT);
      if (touch) await trigger.tap(); else await trigger.click();
      const card = page.locator("#reference-tooltip-overlay .reference-definition-card");
      await card.waitFor(WAIT);
      await page.waitForFunction(() => document.getElementById("reference-tooltip-overlay")?.hasAttribute("data-jbotci-position-ready"), null, WAIT);
      const links = await checkLinks(card);
      if (marked) assert.equal(await links.count(), 1);
      if (unmarked) assert.equal(await links.count(), 0);
      if (screenshots) await page.screenshot({ path: join(screenshots, `reference-card-${touch ? "touch" : "mouse"}.png`) });
      if (await links.count()) {
        const href = await links.first().getAttribute("href");
        if (touch) await links.first().tap();
        else { await links.first().focus(); await page.keyboard.press("Enter"); }
        await page.waitForURL((target) => target.pathname === new URL(href, baseUrl).pathname, WAIT);
      }
    } finally { await context.close(); }
  }
});

test("a component card shows its own section links", { skip: !baseUrl }, async (t) => {
  const instance = await browser();
  t.after(() => instance.close());
  const context = await instance.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true });
  try {
    const page = await context.newPage();
    const url = new URL(`${basePath}/gentufa`, baseUrl);
    url.search = new URLSearchParams({ text: "mi klaklama", dialect: "()", glosses: "true" });
    await page.goto(url.href);
    const trigger = page.locator('.blocks-grid .reference-tooltip-trigger:has([data-ref-role="reference"])').first();
    await trigger.waitFor(WAIT);
    await trigger.tap();
    const card = page.locator("#reference-tooltip-overlay .reference-component-card").filter({ has: page.locator(".tooltip-word", { hasText: "klama" }) }).first();
    await card.waitFor(WAIT);
    await page.waitForFunction(() => document.getElementById("reference-tooltip-overlay")?.hasAttribute("data-jbotci-position-ready"), null, WAIT);
    const links = await checkLinks(card);
    if (marked || unmarked) assert.equal(await links.count(), 0);
    if (screenshots) await page.screenshot({ path: join(screenshots, "reference-component-touch.png") });
    if (await links.count()) {
      const href = await links.first().getAttribute("href");
      await links.first().tap();
      await page.waitForURL((target) => target.pathname === new URL(href, baseUrl).pathname, WAIT);
    }
  } finally { await context.close(); }
});
