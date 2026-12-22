// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function openOutput(browser, options) {
  const { text = "mi klama", viewport = { width: 1200, height: 1000 }, ...routeOptions } = options;
  const context = await browser.newContext({ viewport });
  if (engine === "chromium") await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const page = await context.newPage();
  const url = new URL("/gentufa", baseUrl);
  url.search = new URLSearchParams({ text, dialect: "()", ...routeOptions });
  await page.goto(url.href);
  await page.waitForSelector("#gentufa-text-output", { timeout: 120000 });
  await page.evaluate(() => document.fonts.ready);
  return { context, page };
}

async function selectOutput(page) {
  return page.evaluate(() => {
    const output = document.getElementById("gentufa-text-output");
    const range = document.createRange();
    range.selectNodeContents(output);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
    return { selected: selection.toString(), visible: output.innerText };
  });
}

async function firstWordCard(page) {
  const link = page.locator("#gentufa-text-output .bracket-word-link").first();
  await link.hover();
  await page.waitForFunction(() => {
    const host = document.querySelector("#gentufa-text-output .dictionary-tooltip-host");
    const target = host?.getAttribute("data-dictionary-tooltip-target");
    const card = target
      ? document.getElementById(target)?.querySelector(".rich-dictionary-tooltip")
      : host?.querySelector(":scope > .rich-dictionary-tooltip");
    return card?.hasAttribute("data-jbotci-position-ready");
  });
  await page.waitForTimeout(100);
  return page.evaluate(() => {
    const host = document.querySelector("#gentufa-text-output .dictionary-tooltip-host");
    const target = host.getAttribute("data-dictionary-tooltip-target");
    const card = target
      ? document.getElementById(target).querySelector(".rich-dictionary-tooltip")
      : host.querySelector(":scope > .rich-dictionary-tooltip");
    const hostRect = host.getBoundingClientRect();
    const cardRect = card.getBoundingClientRect();
    return {
      side: cardRect.bottom <= hostRect.top ? "above" : cardRect.top >= hostRect.bottom ? "below" : "overlap",
      visibility: getComputedStyle(card).visibility,
      rect: cardRect.toJSON(),
      outsideOutput: !document.getElementById("gentufa-text-output").contains(card),
    };
  });
}

test("gentufa text selection and clipboard match the visible output", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain", "ipa"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, { output: mode });
      try {
        const { selected, visible } = await selectOutput(page);
        assert.equal(selected, visible);
        assert.equal(selected.includes("\n"), false);
        if (mode !== "ipa") {
          assert.equal(await page.locator("#gentufa-text-output .bracket-word-link").count(), 2);
          const hrefs = await page.locator("#gentufa-text-output .bracket-word-link").evaluateAll((links) => links.map((link) => link.getAttribute("href")));
          assert.ok(hrefs.every((href) => href?.startsWith("/vlacku/")));
        }
        if (engine === "chromium") {
          await page.keyboard.press("Control+c");
          await page.waitForTimeout(100);
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), visible);
        }
      } finally {
        await context.close();
      }
    });
  }
});

test("gentufa text cards prefer below and fall back above", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, { output: mode });
      try {
        const below = await firstWordCard(page);
        assert.equal(below.side, "below");
        assert.equal(below.visibility, "visible");
        assert.equal(below.outsideOutput, true);
        await page.mouse.move(below.rect.x + below.rect.width / 2, below.rect.y + below.rect.height / 2);
        await page.waitForTimeout(100);
        assert.equal(await page.locator(".bracket-dictionary-tooltip-external > .rich-dictionary-tooltip").first().evaluate((card) => getComputedStyle(card).visibility), "visible");
        const withOpenCard = await selectOutput(page);
        assert.equal(withOpenCard.selected, withOpenCard.visible);
        if (engine === "chromium") {
          await page.keyboard.press("Control+c");
          await page.waitForTimeout(100);
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), withOpenCard.visible);
        }
        await page.setViewportSize({ width: 1200, height: 240 });
        await page.waitForTimeout(500);
        const above = await firstWordCard(page);
        assert.equal(above.side, "above");
        assert.equal(above.visibility, "visible");
      } finally {
        await context.close();
      }
    });
  }
});

test("gentufa page find covers words and skips external cards", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, { output: mode });
      try {
        await page.locator(".page-find-input").fill("kláma");
        await page.waitForFunction(() => document.querySelector("#gentufa-text-output mark[data-page-find-match-index]"));
        const counts = await page.evaluate(() => ({
          output: document.querySelectorAll("#gentufa-text-output mark[data-page-find-match-index]").length,
          cards: document.querySelectorAll(".bracket-dictionary-tooltip-external mark[data-page-find-match-index]").length,
        }));
        assert.ok(counts.output > 0);
        assert.equal(counts.cards, 0);
      } finally {
        await context.close();
      }
    });
  }
});

const DRAG_TEXT = "zgadi fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo ka ce'u xendo je cnikansa ro lo jmive kei ta'i lo racli";

test("drag selection never opens or copies a card", { skip: !baseUrl || engine !== "chromium" }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, {
        text: DRAG_TEXT,
        output: mode,
        viewport: { width: 620, height: 900 },
      });
      try {
        const output = page.locator("#gentufa-text-output");
        const box = await output.boundingBox();
        assert.ok(box);
        const visible = await output.evaluate((element) => element.innerText);
        await page.mouse.move(box.x + 2, box.y + 2);
        await page.mouse.down();
        await page.mouse.move(box.x + 20, box.y + box.height + 4, { steps: 16 });
        const openDuringDrag = await page.locator(".bracket-dictionary-tooltip-external > .rich-dictionary-tooltip:visible").count();
        await page.mouse.up();
        await page.keyboard.press("Control+c");
        await page.waitForTimeout(100);
        const copied = await page.evaluate(() => navigator.clipboard.readText());
        assert.equal(copied, `${visible}\n`);
        assert.equal(openDuringDrag, 0);
      } finally {
        await context.close();
      }
    });
  }
});

test("an open block label card never enters the selection or the clipboard", { skip: !baseUrl || engine !== "chromium" }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { view: "blocks" });
  t.after(() => context.close());
  const host = page.locator(".block-label-tooltip.dictionary-tooltip-host").first();
  await host.hover();
  await page.waitForFunction(() => {
    const card = document.querySelector(".block-label-tooltip.dictionary-tooltip-host > .rich-dictionary-tooltip");
    return card?.hasAttribute("data-jbotci-position-ready") && getComputedStyle(card).visibility === "visible";
  });
  const definition = await page.evaluate(() => document
    .querySelector(".block-label-tooltip.dictionary-tooltip-host > .rich-dictionary-tooltip .tooltip-copy")
    ?.textContent.trim());
  const label = await host.locator(".block-label-link").innerText();
  assert.ok(definition);
  assert.ok(label);
  await page.keyboard.press("Control+a");
  await page.keyboard.press("Control+c");
  await page.waitForTimeout(100);
  const selected = await page.evaluate(() => window.getSelection().toString());
  const copied = await page.evaluate(() => navigator.clipboard.readText());
  assert.ok(copied.includes(label));
  assert.equal(selected.includes(definition), false);
  assert.equal(copied.includes(definition), false);
});
