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
        // WebKit adds one trailing newline when a range selects the contents of a <pre> block.
        const selectedText = selected.replace(/\n$/, "");
        assert.equal(selectedText, visible);
        assert.equal(selectedText.includes("\n"), false);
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
        assert.equal(withOpenCard.selected.replace(/\n$/, ""), withOpenCard.visible);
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
        // Trailing whitespace from dragging past the output block into the toolbar
        // below is allowed; any card text or toolbar text in the clipboard fails.
        assert.equal(copied.trimEnd(), visible.trimEnd());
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

async function wordCard(page, index) {
  await page.waitForFunction((index) => {
    const host = document.querySelectorAll("#gentufa-text-output [data-dictionary-tooltip-target]")[index];
    const card = document.getElementById(host.getAttribute("data-dictionary-tooltip-target"))
      .querySelector(".rich-dictionary-tooltip");
    return card.hasAttribute("data-jbotci-position-ready") && getComputedStyle(card).visibility === "visible";
  }, index);
  return page.evaluate((index) => {
    const host = document.querySelectorAll("#gentufa-text-output [data-dictionary-tooltip-target]")[index];
    const card = document.getElementById(host.getAttribute("data-dictionary-tooltip-target"))
      .querySelector(".rich-dictionary-tooltip");
    return {
      host: host.getBoundingClientRect().toJSON(),
      card: card.getBoundingClientRect().toJSON(),
      scrolls: card.scrollHeight > card.clientHeight,
    };
  }, index);
}

async function cardVisible(page, index) {
  return page.evaluate((index) => {
    const host = document.querySelectorAll("#gentufa-text-output [data-dictionary-tooltip-target]")[index];
    const card = document.getElementById(host.getAttribute("data-dictionary-tooltip-target"))
      .querySelector(".rich-dictionary-tooltip");
    return getComputedStyle(card).visibility === "visible";
  }, index);
}

async function focusOwner(page) {
  return page.evaluate(() => {
    const active = document.activeElement;
    const card = active.closest(".bracket-dictionary-tooltip-external");
    if (card) return { card: card.id };
    const host = active.closest("[data-dictionary-tooltip-target]");
    return { word: host ? Array.from(document.querySelectorAll("#gentufa-text-output [data-dictionary-tooltip-target]")).indexOf(host) : -1 };
  });
}

test("a card that does not fit either side never covers its word", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, {
        text: "mi klama le zarci",
        output: mode,
        viewport: { width: 1200, height: 430 },
      });
      try {
        const word = page.locator("#gentufa-text-output .bracket-word-link").nth(1);
        const box = await word.boundingBox();
        assert.ok(box);
        const x = box.x + box.width / 2;
        const y = box.y + box.height / 2;
        await page.mouse.move(x, y);
        const placed = await wordCard(page, 1);
        // The card's natural height fits neither side, so it scrolls.
        assert.equal(placed.scrolls, true);
        assert.ok(placed.card.bottom <= placed.host.top || placed.card.top >= placed.host.bottom);
        await page.mouse.click(x, y);
        await page.waitForURL(/\/vlacku\/klama/);
      } finally {
        await context.close();
      }
    });
  }
});

test("keyboard moves from a word into its card and back out", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, { text: "mi klaklama le zarci", output: mode });
      try {
        const cardId = await page.locator("#gentufa-text-output [data-dictionary-tooltip-target]").nth(1)
          .getAttribute("data-dictionary-tooltip-target");
        const word = page.locator("#gentufa-text-output .bracket-word-link").nth(1);
        assert.equal(await word.getAttribute("aria-describedby"), cardId);
        await word.focus();
        await wordCard(page, 1);
        if (engine === "chromium") {
          const cdp = await context.newCDPSession(page);
          const { root } = await cdp.send("DOM.getDocument");
          const { nodeId } = await cdp.send("DOM.querySelector", {
            nodeId: root.nodeId,
            selector: `[aria-describedby="${cardId}"]`,
          });
          const { nodes } = await cdp.send("Accessibility.getPartialAXTree", { nodeId, fetchRelatives: false });
          const description = nodes[0].description?.value ?? "";
          assert.ok(description.includes("klama"), description);
        }

        await page.keyboard.press("Tab");
        assert.deepEqual(await focusOwner(page), { card: cardId });
        const firstInCard = await page.evaluate(() => document.activeElement.getAttribute("href"));
        let steps = 0;
        while ((await focusOwner(page)).card === cardId) {
          assert.ok(steps++ < 100);
          await page.keyboard.press("Tab");
        }
        assert.deepEqual(await focusOwner(page), { word: 2 });

        await page.keyboard.press("Shift+Tab");
        assert.deepEqual(await focusOwner(page), { word: 1 });
        await wordCard(page, 1);
        await page.keyboard.press("Tab");
        assert.deepEqual(await focusOwner(page), { card: cardId });
        assert.equal(await page.evaluate(() => document.activeElement.getAttribute("href")), firstInCard);
        await page.keyboard.press("Shift+Tab");
        assert.deepEqual(await focusOwner(page), { word: 1 });
      } finally {
        await context.close();
      }
    });
  }
});

test("a focused word keeps its card until another card takes over", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, { text: "mi klaklama le zarci", output: mode });
      try {
        const words = page.locator("#gentufa-text-output .bracket-word-link");
        await words.nth(1).focus();
        await wordCard(page, 1);
        await words.nth(1).hover();
        await page.mouse.move(2, 2);
        await page.waitForTimeout(700);
        assert.equal(await cardVisible(page, 1), true);
        await words.nth(3).hover();
        await wordCard(page, 3);
        assert.equal(await cardVisible(page, 1), false);
      } finally {
        await context.close();
      }
    });
  }
});

test("a card that another card replaces gives focus back to its word", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    for (const [hovered, key, expected] of [[0, "Tab", 2], [3, "Shift+Tab", 0]]) {
      await t.test(`${mode} hover ${hovered} then ${key}`, async () => {
        const { context, page } = await openOutput(browser, { text: "mi klaklama le zarci", output: mode });
        try {
          const cardId = await page.locator("#gentufa-text-output [data-dictionary-tooltip-target]").nth(1)
            .getAttribute("data-dictionary-tooltip-target");
          const words = page.locator("#gentufa-text-output .bracket-word-link");
          await words.nth(1).focus();
          await wordCard(page, 1);
          await page.keyboard.press("Tab");
          assert.deepEqual(await focusOwner(page), { card: cardId });
          await words.nth(hovered).hover();
          await wordCard(page, hovered);
          assert.deepEqual(await focusOwner(page), { word: 1 });
          assert.equal(await cardVisible(page, 1), false);
          await page.keyboard.press(key);
          assert.deepEqual(await focusOwner(page), { word: expected });
        } finally {
          await context.close();
        }
      });
    }
  }
});

test("an inline block card that another card replaces gives focus back to its label", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: "mi klaklama le zarci", view: "blocks" });
  t.after(() => context.close());
  const hosts = page.locator(".block-label-tooltip.dictionary-tooltip-host");
  const withLinks = await hosts.evaluateAll((elements) => elements.findIndex(
    (host) => host.querySelector(":scope > .rich-dictionary-tooltip a[href]"),
  ));
  assert.ok(withLinks >= 0);
  const other = withLinks === 0 ? 1 : 0;
  await hosts.nth(withLinks).locator(".block-label-link").focus();
  await page.waitForFunction((index) => {
    const card = document.querySelectorAll(".block-label-tooltip.dictionary-tooltip-host")[index]
      .querySelector(":scope > .rich-dictionary-tooltip");
    return getComputedStyle(card).visibility === "visible";
  }, withLinks);
  await page.keyboard.press("Tab");
  const insideCard = () => page.evaluate((index) => {
    const host = document.querySelectorAll(".block-label-tooltip.dictionary-tooltip-host")[index];
    const card = host.querySelector(":scope > .rich-dictionary-tooltip");
    const active = document.activeElement;
    return { inCard: card.contains(active), onLabel: host.contains(active) && !card.contains(active) };
  }, withLinks);
  assert.deepEqual(await insideCard(), { inCard: true, onLabel: false });
  await hosts.nth(other).hover();
  await page.waitForTimeout(100);
  assert.deepEqual(await insideCard(), { inCard: false, onLabel: true });
});

test("the keyboard scrolls an open card that overflows and has no links", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const mode of ["groups", "plain"]) {
    await t.test(mode, async () => {
      const { context, page } = await openOutput(browser, {
        text: "mi nelci lo mlatu",
        output: mode,
        viewport: { width: 1200, height: 250 },
      });
      try {
        const cardId = await page.locator("#gentufa-text-output [data-dictionary-tooltip-target]").nth(2)
          .getAttribute("data-dictionary-tooltip-target");
        const words = page.locator("#gentufa-text-output .bracket-word-link");
        await words.nth(2).focus();
        const opened = await wordCard(page, 2);
        assert.equal(opened.scrolls, true, "the card must overflow for this test");
        const cardState = () => page.evaluate((id) => {
          const card = document.getElementById(id).querySelector(".rich-dictionary-tooltip");
          const last = card.lastElementChild.getBoundingClientRect();
          const box = card.getBoundingClientRect();
          return {
            links: card.querySelectorAll("a[href], button").length,
            focused: document.activeElement === card,
            atEnd: card.scrollTop > 0 && card.scrollTop + card.clientHeight >= card.scrollHeight - 1,
            lastVisible: last.bottom <= box.bottom + 1,
          };
        }, cardId);
        const before = await cardState();
        assert.equal(before.links, 0);
        assert.equal(before.lastVisible, false);
        await page.keyboard.press("Tab");
        assert.equal((await cardState()).focused, true);
        await page.keyboard.press("ArrowDown");
        await page.keyboard.press("End");
        await page.waitForFunction((id) => {
          const card = document.getElementById(id).querySelector(".rich-dictionary-tooltip");
          return card.scrollTop + card.clientHeight >= card.scrollHeight - 1;
        }, cardId);
        const after = await cardState();
        assert.deepEqual(after, { links: 0, focused: true, atEnd: true, lastVisible: true });
        await page.keyboard.press("Shift+Tab");
        assert.deepEqual(await focusOwner(page), { word: 2 });
        await wordCard(page, 2);
        await page.keyboard.press("Tab");
        assert.equal((await cardState()).focused, true);
        await page.keyboard.press("Tab");
        assert.deepEqual(await focusOwner(page), { word: 3 });
      } finally {
        await context.close();
      }
    });
  }
});

test("Tab skips an open card that fits and has no links", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: "mi nelci lo mlatu", output: "plain" });
  t.after(() => context.close());
  const words = page.locator("#gentufa-text-output .bracket-word-link");
  await words.nth(2).focus();
  assert.equal((await wordCard(page, 2)).scrolls, false);
  await page.keyboard.press("Tab");
  assert.deepEqual(await focusOwner(page), { word: 3 });
});

// The hover card of a word in the popup of a formula counts as inside the
// popup, so a press on it keeps the popup open. A press outside closes it.
test("a press on the card of a word in a formula popup keeps the popup open", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: "li pa fe'i re", output: "mekso" });
  t.after(() => context.close());
  await page.waitForFunction(() => document.__jbotciMeksoController === true);
  const popup = page.locator("#gentufa-text-output .mekso-popup");
  const isOpen = () => popup.evaluate((node) => !node.hidden);
  await page.locator("#gentufa-text-output .mekso-formula").click();
  assert.equal(await isOpen(), true);
  const host = popup.locator('.mekso-pane[data-mekso-tab="lojban"] [data-dictionary-tooltip-target]').first();
  const cardId = await host.getAttribute("data-dictionary-tooltip-target");
  await host.hover();
  await page.waitForFunction((id) => {
    const card = document.getElementById(id)?.querySelector(".rich-dictionary-tooltip");
    return !!card && card.hasAttribute("data-jbotci-position-ready") && getComputedStyle(card).visibility === "visible";
  }, cardId);
  const card = await page.locator(`[id="${cardId}"] .rich-dictionary-tooltip`).boundingBox();
  // A corner of the card holds no link.
  await page.mouse.move(card.x + card.width - 3, card.y + card.height - 3, { steps: 4 });
  await page.mouse.down();
  await page.mouse.up();
  assert.equal(await isOpen(), true);
  await page.locator("#gentufa-text-output").click({ position: { x: 2, y: 2 } });
  assert.equal(await isOpen(), false);
});

test("a new parse closes the open formula popup", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: "li pa fe'i re", output: "mekso" });
  t.after(() => context.close());
  await page.waitForFunction(() => document.__jbotciMeksoController === true);
  const formula = page.locator("#gentufa-text-output .mekso-formula");
  const oldLinear = await formula.getAttribute("data-mekso-linear");
  await formula.click();
  assert.equal(await page.locator("#gentufa-text-output .mekso-popup").evaluate((node) => !node.hidden), true);
  // The new text has a formula in the same place. The fill and the Enter
  // key on Parse use no pointer, so no press outside the popup closes it.
  await page.locator("#gentufa-text").fill("li re fe'i ci");
  await page.getByRole("button", { name: "Parse", exact: true }).press("Enter");
  await page.waitForFunction(
    (old) => {
      const formulas = document.querySelectorAll("#gentufa-text-output .mekso-formula");
      return formulas.length === 1 && formulas[0].dataset.meksoLinear !== old;
    },
    oldLinear,
    { timeout: 60000 },
  );
  // The controller checks the open pair once in each frame.
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const state = await page.evaluate(() => ({
    open: Array.from(document.querySelectorAll("#gentufa-text-output .mekso-popup"), (popup) => !popup.hidden),
    expanded: Array.from(document.querySelectorAll("#gentufa-text-output .mekso-formula"), (node) => node.getAttribute("aria-expanded")),
  }));
  assert.deepEqual(state, { open: [false], expanded: ["false"] });
  // The new formula opens as usual.
  await formula.click();
  assert.equal(await page.locator("#gentufa-text-output .mekso-popup").evaluate((node) => !node.hidden), true);
});

const QUADRATIC =
  "go li .abu bi'e pi'i vei xy. te'a re ve'o su'i by. bi'e pi'i xy. su'i cy. du li no gi li xy. " +
  "du li vei va'a by. ku'e su'i ja vu'u fe'a vei by. bi'e te'a re vu'u vo bi'e pi'i .abu bi'e pi'i cy. " +
  "ve'o ku'e ve'o fe'i re bi'e pi'i .abu";

// The state of formula `index` and of its popup, as the page shows them.
function meksoPairState(page, index) {
  return page.evaluate((index) => {
    const formula = document.querySelectorAll("#gentufa-text-output .mekso-formula")[index];
    const popup = document.querySelectorAll("#gentufa-text-output .mekso-popup")[index];
    const copy = popup.querySelector(":scope > .mekso-pane:not([hidden]) .mekso-copy");
    const box = (node) => {
      const rect = node.getBoundingClientRect();
      return { top: rect.top, bottom: rect.bottom };
    };
    return {
      open: !popup.hidden,
      expanded: formula.getAttribute("aria-expanded"),
      focused: document.activeElement === formula,
      formula: box(formula),
      popup: box(popup),
      copy: box(copy),
      viewport: window.innerHeight,
      // The main area of the app scrolls, not the window.
      scroll: document.querySelector("main.spa-main").scrollTop,
    };
  }, index);
}

const nextFrames = (page) =>
  page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));

for (const [width, height] of [[900, 600], [393, 650]]) {
  test(`${width} px: Escape closes the open popup after Tab takes focus out of it`, { skip: !baseUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const { context, page } = await openOutput(browser, { text: QUADRATIC, output: "mekso", viewport: { width, height } });
    t.after(() => context.close());
    await page.waitForFunction(() => document.__jbotciMeksoController === true);
    const formulas = page.locator("#gentufa-text-output .mekso-formula");

    // Tab past Copy to the next formula.
    await formulas.first().focus();
    for (const key of ["Enter", "Tab", "ArrowRight", "Tab"]) await page.keyboard.press(key);
    assert.equal(await page.evaluate(() => document.activeElement.classList.contains("mekso-copy")), true, "focus on Copy");
    const second = () => formulas.nth(1).evaluate((node) => document.activeElement === node);
    for (let step = 0; step < 12 && !(await second()); step += 1) await page.keyboard.press("Tab");
    assert.equal(await second(), true, "Tab reaches the second formula");
    assert.equal((await meksoPairState(page, 0)).open, true, "the popup stays open when focus leaves it");
    await page.keyboard.press("Escape");
    let state = await meksoPairState(page, 0);
    assert.deepEqual({ open: state.open, expanded: state.expanded, focused: state.focused }, { open: false, expanded: "false", focused: true });

    // Shift+Tab out of the formula that opened the popup.
    await page.keyboard.press("Enter");
    assert.equal((await meksoPairState(page, 0)).open, true);
    await page.keyboard.press("Shift+Tab");
    assert.equal(await formulas.first().evaluate((node) => document.activeElement !== node && !node.contains(document.activeElement)), true);
    await page.keyboard.press("Escape");
    state = await meksoPairState(page, 0);
    assert.deepEqual({ open: state.open, expanded: state.expanded, focused: state.focused }, { open: false, expanded: "false", focused: true });
  });
}

test("Escape with nothing focused closes the popup after Find replaces its formula", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: QUADRATIC, output: "mekso" });
  t.after(() => context.close());
  await page.waitForFunction(() => document.__jbotciMeksoController === true);
  const index = await page.locator("#gentufa-text-output .mekso-formula").evaluateAll((nodes) => nodes.findIndex((node) => node.dataset.meksoLinear.includes("√")));
  assert.ok(index >= 0);
  const formula = page.locator("#gentufa-text-output .mekso-formula").nth(index);
  await formula.click();
  await formula.evaluate((node) => {
    node.__beforeFind = true;
  });
  // A fill types without a press, so no press outside the popup closes it.
  await page.locator(".page-find-input").fill("𝑏");
  await page.waitForFunction((index) => document.querySelectorAll("#gentufa-text-output .mekso-formula")[index].__beforeFind !== true, index);
  await page.evaluate(() => document.activeElement.blur());
  await page.keyboard.press("Escape");
  const state = await meksoPairState(page, index);
  assert.deepEqual({ open: state.open, expanded: state.expanded, focused: state.focused }, { open: false, expanded: "false", focused: true });
});

test("Escape in Find or in a word card keeps the popup open", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: "li pa fe'i re", output: "mekso" });
  t.after(() => context.close());
  await page.waitForFunction(() => document.__jbotciMeksoController === true);
  await page.locator("#gentufa-text-output .mekso-formula").click();

  // Find clears its query on Escape and keeps the focus.
  const find = page.locator(".page-find-input");
  await find.fill("pa");
  await page.keyboard.press("Escape");
  assert.equal(await find.inputValue(), "");
  assert.equal(await find.evaluate((node) => document.activeElement === node), true);
  assert.equal((await meksoPairState(page, 0)).open, true);

  // A card in the popup keeps the focus too. The card of a cmavo fits and
  // has no links, so it takes no focus by Tab. The test focuses it as Tab
  // does for a card that overflows.
  const popup = page.locator("#gentufa-text-output .mekso-popup");
  const host = popup.locator('.mekso-pane[data-mekso-tab="lojban"] [data-dictionary-tooltip-target]').first();
  const cardId = await host.getAttribute("data-dictionary-tooltip-target");
  await host.hover();
  await page.waitForFunction((id) => {
    const card = document.getElementById(id)?.querySelector(".rich-dictionary-tooltip");
    return !!card && card.hasAttribute("data-jbotci-position-ready") && getComputedStyle(card).visibility === "visible";
  }, cardId);
  const card = page.locator(`[id="${cardId}"] .rich-dictionary-tooltip`);
  await card.evaluate((node) => {
    node.tabIndex = 0;
    node.focus();
  });
  await page.keyboard.press("Escape");
  assert.equal(await card.evaluate((node) => document.activeElement === node), true);
  assert.equal((await meksoPairState(page, 0)).open, true);
});

for (const keyboard of [false, true]) {
  test(`393 x 650 px: the MathML tab, picked by ${keyboard ? "Left" : "a click"}, shows the whole popup`, { skip: !baseUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const { context, page } = await openOutput(browser, { text: QUADRATIC, output: "mekso", viewport: { width: 393, height: 650 } });
    t.after(() => context.close());
    await page.waitForFunction(() => document.__jbotciMeksoController === true);
    const index = await page.locator("#gentufa-text-output .mekso-formula").evaluateAll((nodes) => nodes.findIndex((node) => node.dataset.meksoLinear.includes("√")));
    assert.ok(index >= 0);
    const formula = page.locator("#gentufa-text-output .mekso-formula").nth(index);
    const popup = page.locator("#gentufa-text-output .mekso-popup").nth(index);
    await formula.click();
    if (keyboard) {
      await page.keyboard.press("Tab");
      assert.equal(await popup.locator('.mekso-tab[data-mekso-tab="lojban"]').evaluate((node) => document.activeElement === node), true);
      await page.keyboard.press("ArrowLeft");
    } else {
      await popup.locator('.mekso-tab[data-mekso-tab="mathml"]').click();
    }
    await nextFrames(page);
    // Nothing in the test scrolls Copy into view before this measure. A
    // scroll moves by whole pixels, so the popup can end a fraction of a
    // pixel past the window.
    const state = await meksoPairState(page, index);
    assert.equal(await popup.locator(':scope > .mekso-pane[data-mekso-tab="mathml"]').isVisible(), true);
    assert.ok(state.popup.bottom < state.viewport + 1, `popup bottom ${state.popup.bottom} in a ${state.viewport} px window`);
    assert.ok(state.copy.top >= 0 && state.copy.bottom <= state.viewport, `Copy at ${state.copy.top}-${state.copy.bottom}`);
    assert.ok(Math.abs(state.popup.top - state.formula.bottom - 5) <= 0.5, `gap ${state.popup.top - state.formula.bottom}`);
  });
}

test("393 x 650 px: a popup that opens on a tall tab shows once, and a scroll away stays", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page } = await openOutput(browser, { text: QUADRATIC, output: "mekso", viewport: { width: 393, height: 650 } });
  t.after(() => context.close());
  await page.waitForFunction(() => document.__jbotciMeksoController === true);
  const index = await page.locator("#gentufa-text-output .mekso-formula").evaluateAll((nodes) => nodes.findIndex((node) => node.dataset.meksoLinear.includes("√")));
  assert.ok(index >= 0);
  const formula = page.locator("#gentufa-text-output .mekso-formula").nth(index);
  await formula.click();
  await page.locator("#gentufa-text-output .mekso-popup").nth(index).locator('.mekso-tab[data-mekso-tab="mathml"]').click();
  await page.keyboard.press("Escape");
  const main = page.locator("main.spa-main");
  await main.evaluate((node) => {
    node.scrollTop = 0;
  });
  await nextFrames(page);
  assert.equal(await main.evaluate((node) => node.scrollTop), 0);

  // The popup opens on MathML, the tab used last, and the page shows it.
  await formula.click();
  await nextFrames(page);
  let state = await meksoPairState(page, index);
  assert.equal(state.open, true);
  assert.ok(state.scroll > 0, "the open scrolls the page");
  assert.ok(state.copy.bottom <= state.viewport, `Copy bottom ${state.copy.bottom} in a ${state.viewport} px window`);

  // A scroll by the user, with the wheel over the formula, stays where the
  // user put it.
  const anchor = await formula.boundingBox();
  await page.mouse.move(anchor.x + anchor.width / 2, anchor.y + anchor.height / 2);
  // Firefox scrolls by fractions of a pixel, so the wheel moves past the top.
  await page.mouse.wheel(0, -(state.scroll + 100));
  await page.waitForFunction(() => document.querySelector("main.spa-main").scrollTop === 0);
  await page.waitForTimeout(500);
  state = await meksoPairState(page, index);
  assert.deepEqual({ open: state.open, scroll: state.scroll }, { open: true, scroll: 0 });
});

test("Hebrew names read right to left inside a left-to-right formula", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  for (const linear of [false, true]) {
    await t.test(linear ? "linear" : "MathML", async () => {
      const context = await browser.newContext();
      try {
        const page = await context.newPage();
        await page.addInitScript((linear) => {
          Object.defineProperty(navigator, "clipboard", {
            configurable: true,
            value: { writeText: async (text) => { window.__copied = text; } },
          });
          if (!linear) return;
          const rect = Element.prototype.getBoundingClientRect;
          Element.prototype.getBoundingClientRect = function () {
            const box = rect.call(this);
            return this.namespaceURI === "http://www.w3.org/1998/Math/MathML" ? { ...box, height: 0 } : box;
          };
        }, linear);
        const url = new URL("/gentufa", baseUrl);
        url.search = new URLSearchParams({
          text: "li .alef. bu su'i .bet. bu .i li je'o cy. ly. vy. my. .i li tei .bet. bu .xirik. bu foi tei .vav. bu .curuk. bu foi .i li tei xy. .makron. bu foi xi re .i li je'o by. re .i li je'o by. re .alef. bu .i li je'o by. gy. re lo'a xy.",
          output: "mekso", dialect: "()",
        });
        await page.goto(url.href);
        const formulas = page.locator("#gentufa-text-output .mekso-formula");
        await formulas.nth(6).waitFor({ timeout: 120000 });
        await page.waitForFunction((linear) => {
          const nodes = [...document.querySelectorAll("#gentufa-text-output .mekso-formula")];
          return nodes.length === 7 && nodes.every((n) => linear ? n.textContent === n.dataset.meksoLinear : n.querySelector("math"));
        }, linear);
        await page.evaluate(() => document.fonts.ready);
        assert.ok(await page.evaluate(() => [...document.fonts].some((f) => f.family.includes("Noto Sans Hebrew") && f.status === "loaded")));
        const positions = (index, chars) => formulas.nth(index).evaluate((node, chars) => {
          const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
          const xs = {};
          for (let text; (text = walker.nextNode());) {
            for (let i = 0; i < text.length; i++) {
              if (!chars.includes(text.data[i])) continue;
              const range = new Range();
              range.setStart(text, i);
              range.setEnd(text, i + 1);
              xs[text.data[i]] = range.getBoundingClientRect().x;
            }
          }
          return chars.split("").map((c) => xs[c]);
        }, chars);
        for (const [index, order] of [[4, "ב2"], [5, "ב2א"], [6, "גב2x"], [1, "מולש"], [0, "א+ב"]]) {
          const xs = await positions(index, order);
          t.diagnostic(JSON.stringify({ linear, order, xs }));
          assert.ok(xs.every((x, i) => Number.isFinite(x) && (!i || x > xs[i - 1])), JSON.stringify({ order, xs }));
        }
        assert.equal(await formulas.nth(2).getAttribute("data-mekso-linear"), "\u200eבִוּ\u200e");
        assert.equal(await formulas.nth(3).getAttribute("data-mekso-linear"), "x\u0304₂");
        if (!linear) {
          assert.equal(await formulas.nth(2).locator("mi").textContent(), "בִוּ");
          assert.equal(await formulas.nth(3).locator("msub mi").textContent(), "x\u0304");
        }
        const find = page.locator(".page-find-input");
        await find.focus();
        await page.keyboard.type("li ");
        await page.keyboard.insertText("א");
        await page.waitForSelector("#gentufa-text-output mark .mekso-formula");
        await page.keyboard.press("Backspace");
        await page.keyboard.insertText("א");
        await page.waitForSelector("#gentufa-text-output mark .mekso-formula");
        await formulas.nth(2).click();
        const popup = page.locator(".mekso-popup:not([hidden])");
        await popup.locator('.mekso-tab[data-mekso-tab="linear"]').click();
        await popup.locator('.mekso-pane[data-mekso-tab="linear"] .mekso-copy').click();
        await page.waitForFunction(() => window.__copied !== undefined);
        assert.equal(await page.evaluate(() => window.__copied), "\u200eבִוּ\u200e");
      } finally {
        await context.close();
      }
    });
  }
});

for (const width of [1280, 390]) {
  test(`${width} px: calculus formulas keep source words in their popups`, { skip: !baseUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const text = "li ri'o xy. boi ky. vei no bi'o pa ve'o .i li ri'o vei ri'o xy. boi ky. vei no bi'o pa ve'o ve'o zy. vei no bi'o pa ve'o .i li sa'o xy. boi ky. .i li xy. sa'o ky. .i li sa'o xy. boi ky. boi re";
    const { context, page } = await openOutput(browser, { text, output: "mekso", viewport: { width, height: 900 } });
    t.after(() => context.close());
    await page.waitForFunction(() => document.__jbotciMeksoController === true);
    const formulas = page.locator("#gentufa-text-output .mekso-formula");
    await formulas.nth(4).waitFor();
    const find = page.locator(".page-find-input");
    await find.fill("∫");
    await page.waitForSelector("#gentufa-text-output mark .mekso-formula");
    await find.fill("");
    await page.waitForFunction(() => !document.querySelector("#gentufa-text-output mark .mekso-formula"));
    for (const [index, sign, word] of [[0, "∫", "ri'o"], [1, "∫", "ri'o"], [2, "D", "sa'o"], [3, "D", "sa'o"], [4, "D", "sa'o"]]) {
      const formula = formulas.nth(index);
      assert.ok((await formula.getAttribute("aria-label")).includes(sign));
      await formula.hover();
      await formula.click();
      const popup = page.locator("#gentufa-text-output .mekso-popup").nth(index);
      await popup.waitFor();
      const source = await popup.locator('.mekso-pane[data-mekso-tab="lojban"]').innerText();
      assert.ok(source.includes(word), source);
      assert.ok(source.includes("ky"), source);
      const selected = await popup.locator('.mekso-pane[data-mekso-tab="lojban"]').evaluate((node) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        const selection = window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        const text = selection.toString();
        selection.removeAllRanges();
        return text;
      });
      assert.ok(selected.includes(word), selected);
      assert.ok(selected.includes("ky"), selected);
      const operator = popup.locator('.mekso-pane[data-mekso-tab="lojban"] [data-dictionary-tooltip-target]').filter({ hasText: word }).first();
      const cardId = await operator.getAttribute("data-dictionary-tooltip-target");
      await operator.hover();
      await page.waitForFunction((id) => {
        const card = document.getElementById(id)?.querySelector(".rich-dictionary-tooltip");
        return !!card && card.hasAttribute("data-jbotci-position-ready") && getComputedStyle(card).visibility === "visible";
      }, cardId);
      if (engine === "chromium") {
        await popup.locator('.mekso-pane[data-mekso-tab="lojban"] .mekso-copy').focus();
        await page.keyboard.press("Enter");
        const copied = await page.evaluate(() => navigator.clipboard.readText());
        assert.ok(copied.includes(word), copied);
        assert.ok(copied.includes("ky"), copied);
      }
      await page.keyboard.press("Escape");
    }
  });
}

test("calculus keeps source words in the linear fallback", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const context = await browser.newContext({ viewport: { width: 390, height: 900 } });
  t.after(() => context.close());
  const page = await context.newPage();
  await page.addInitScript(() => {
    const original = Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect = function () {
      const box = original.call(this);
      return this.namespaceURI === "http://www.w3.org/1998/Math/MathML" ? { ...box, height: 0 } : box;
    };
  });
  const url = new URL("/gentufa", baseUrl);
  url.search = new URLSearchParams({ text: "li ri'o xy. boi ky. vei no bi'o pa ve'o .i li sa'o xy. boi ky.", dialect: "()", output: "mekso" });
  await page.goto(url.href);
  const formulas = page.locator("#gentufa-text-output .mekso-formula");
  await formulas.nth(1).waitFor({ timeout: 120000 });
  await page.waitForFunction(() => [...document.querySelectorAll("#gentufa-text-output .mekso-formula")].every((node) => node.textContent === node.dataset.meksoLinear));
  assert.equal(await formulas.nth(0).getAttribute("data-mekso-linear"), "∫_(0 bi'o 1)(𝑥) d𝑘");
  assert.equal(await formulas.nth(1).getAttribute("data-mekso-linear"), "D_(𝑘)(𝑥)");
  await formulas.first().click();
  const source = await page.locator('#gentufa-text-output .mekso-popup').first().locator('.mekso-pane[data-mekso-tab="lojban"]').innerText();
  assert.ok(source.includes("ri'o") && source.includes("ky"), source);
});
