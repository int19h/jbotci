// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
// Set JBOTCI_TEST_SCREENSHOTS to save images of the stack before and after scrolling.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;

test("reference component cards share a bounded scroll area", { skip: !baseUrl }, async (t) => {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
  const browser = await drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  const screenshots = process.env.JBOTCI_TEST_SCREENSHOTS;
  try {
    if (screenshots) await mkdir(screenshots, { recursive: true });
    for (const fixture of [
      // Both parts of klaklama point to the same dictionary entry.
      { word: "klaklama", height: 400, cards: ["klaklama", "klama"] },
      { word: "klabajra", height: 400, cards: ["klabajra", "klama", "bajra"] },
      { word: "klabajra", height: 844, cards: ["klabajra", "klama", "bajra"] },
      { word: "klama", height: 400, cards: ["klama"] },
    ]) for (const role of ["reference", "referent"]) for (const touch of engine === "firefox" ? [false] : [false, true]) {
      const name = `${engine}-${fixture.word}-${role}-${touch ? "touch" : "mouse"}`;
      await t.test(name, async () => {
        const context = await browser.newContext({ viewport: { width: 390, height: fixture.height }, hasTouch: touch });
        try {
          const page = await context.newPage();
          const errors = [];
          page.on("pageerror", (error) => errors.push(error.message));
          const url = new URL("/gentufa", baseUrl);
          url.search = new URLSearchParams({ text: `mi ${fixture.word}`, dialect: "()", glosses: "true" });
          await page.goto(url.href);
          const label = page.locator(`.blocks-grid .reference-tooltip-trigger:has([data-ref-role="${role}"])`).first();
          await label.waitFor({ timeout: 120000 });
          await page.evaluate(() => document.fonts.ready);
          if (!touch) {
            // Hover shows only the arrows. It never opens the cards.
            await label.hover();
            await page.waitForTimeout(750);
            assert.equal(await page.locator("#reference-tooltip-overlay").count(), 0, "hover opened the cards");
            assert.ok(await page.locator(".arrow-overlay .arrow-path").count() >= 1, "hover showed no arrows");
          }
          if (touch) await label.tap(); else await label.click();
          const root = page.locator("#reference-tooltip-overlay");
          await page.waitForFunction(() => document.getElementById("reference-tooltip-overlay")?.hasAttribute("data-jbotci-position-ready"));
          const geometry = await root.evaluate((el) => ({
            rect: el.getBoundingClientRect().toJSON(),
            topbar: document.querySelector(".app-topbar").getBoundingClientRect().bottom,
            maxHeight: getComputedStyle(el).maxHeight,
          }));
          const source = await label.boundingBox();
          assert.ok(geometry.rect.top >= geometry.topbar && geometry.rect.bottom <= fixture.height);
          assert.ok(geometry.rect.left >= 0 && geometry.rect.right <= 390);
          assert.ok(geometry.rect.bottom <= source.y || geometry.rect.top >= source.y + source.height, "Stack covers its label");
          assert.notEqual(geometry.maxHeight, "none");
          assert.deepEqual(await root.locator(".tooltip-word").allTextContents(), fixture.cards);
          assert.deepEqual(await root.locator(".reference-row-target").allTextContents(), role === "reference" ? ["mi"] : []);
          if (screenshots) await page.screenshot({ path: join(screenshots, `${name}-top.png`) });
          const before = await root.evaluate((el) => ({ height: el.clientHeight, content: el.scrollHeight }));
          if (before.content > before.height) {
            const rect = await root.boundingBox();
            await page.mouse.move(rect.x + rect.width / 2, rect.y + rect.height / 2);
            await page.mouse.wheel(0, before.content);
            // Rounded scroll measurements can reach the threshold before the row is visible.
            await page.waitForFunction((el) => {
              if (el.scrollTop + el.clientHeight < el.scrollHeight - 1) return false;
              const frame = el.getBoundingClientRect();
              return [...el.querySelectorAll(".reference-resolution-tooltip")].every((row) => {
                const rect = row.getBoundingClientRect();
                return rect.top >= frame.top - 1 && rect.bottom <= frame.bottom + 1;
              });
            }, await root.elementHandle());
          }
          const reached = await root.evaluate((el) => {
            const frame = el.getBoundingClientRect();
            const last = [...el.querySelectorAll(".reference-component-card")].at(-1) || el.querySelector(".reference-definition-card");
            const rect = last.getBoundingClientRect();
            const x = rect.left + rect.width / 2;
            const y = (Math.max(rect.top, frame.top) + Math.min(rect.bottom, frame.bottom)) / 2;
            const hit = document.elementFromPoint(x, y);
            return { bottom: rect.bottom, frameBottom: frame.bottom, intersects: rect.bottom > frame.top && rect.top < frame.bottom, painted: last === hit || last.contains(hit), rows: [...el.querySelectorAll(".reference-resolution-tooltip")].map((row) => { const r = row.getBoundingClientRect(); return r.top >= frame.top - 1 && r.bottom <= frame.bottom + 1; }) };
          });
          assert.ok(reached.bottom <= reached.frameBottom + 1 && reached.intersects && reached.painted, "Last component is unreachable");
          assert.ok(reached.rows.every(Boolean), "Reference row is clipped after scrolling");
          await page.keyboard.press("Escape");
          await root.waitFor({ state: "detached" });
          await page.waitForFunction((el) => document.activeElement === el, await label.elementHandle());
          assert.deepEqual(errors, []);
          if (screenshots) {
            if (touch) await label.tap(); else await label.click();
            await label.press("ArrowDown");
            await root.press("End");
            await page.waitForTimeout(250);
            await page.screenshot({ path: join(screenshots, `${name}-bottom.png`) });
          }
        } finally { await context.close(); }
      });
    }
  } finally { await browser.close(); }
});

// The arrow overlay must follow its labels: a scroll of the page
// shell, a window resize, and (under iOS-style viewport chrome) a
// tap with a too-tall overlay box must not leave the arrows behind.
const PROBE_TEXT =
  "mi viska lo nanmu .i ri klama lo zarci .i lo zarci cu barda .i ri melbi .i mi nelci ri .i lo nanmu cu citka lo plise .i ri xamgu .i mi djica lo nu ri dunda ri mi";

async function openProbePage(t, options, extraStyle, query = {}) {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
  const browser = await drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  t.after(() => browser.close());
  const context = await browser.newContext(options);
  const page = await context.newPage();
  const url = new URL("/gentufa", baseUrl);
  url.search = new URLSearchParams({ text: PROBE_TEXT, dialect: "()", glosses: "true", ...query });
  await page.goto(url.href);
  if (extraStyle) await page.addStyleTag({ content: extraStyle });
  await page.waitForSelector(".parse-page .ref-var[data-ref-role]", { timeout: 120000 });
  await page.evaluate(() => document.fonts.ready);
  return page;
}

// Click (or tap) the lowest reference label and return the
// element handle of its rendered marker.
async function activateLowestReferenceLabel(page, touch) {
  const elements = await page.$$(".parse-page .ref-var[data-ref-role]");
  const labels = await page.$$eval(".parse-page .ref-var[data-ref-role]", (els) =>
    els.map((e, i) => {
      const r = e.getBoundingClientRect();
      return { i, role: e.dataset.refRole, top: r.top };
    }),
  );
  const source = labels.filter((l) => l.role === "reference").sort((a, b) => b.top - a.top)[0];
  assert.ok(source, "the probe text rendered no reference label");
  const el = elements[source.i];
  await el.scrollIntoViewIfNeeded();
  await page.waitForTimeout(300);
  const box = await el.boundingBox();
  assert.ok(box, "the lowest reference label has no box");
  if (touch) {
    await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
  } else {
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  }
  await page.waitForSelector("#reference-tooltip-overlay", { timeout: 30000 });
  await page.waitForTimeout(500);
}

// Assert that every drawn arrow starts on the edge of a
// highlighted reference label, on screen, not in path text.
async function assertArrowStartsOnLabelEdges(page, tolerancePx) {
  const report = await page.evaluate(() => {
    const highlighted = [
      ...document.querySelectorAll(".parse-page .ref-var.ref-highlight[data-ref-role=reference]"),
    ];
    const starts = [...document.querySelectorAll(".parse-page .arrow-overlay path.arrow-path")].map(
      (p) => {
        const pt = p.getPointAtLength(0).matrixTransform(p.getScreenCTM());
        return { x: pt.x, y: pt.y };
      },
    );
    // A start belongs to whichever highlighted label is nearest;
    // the worst start is the reported value.
    let worst = 0;
    for (const s of starts) {
      let nearest = Infinity;
      for (const r of highlighted) {
        const rect = r.getBoundingClientRect();
        const dxOut = Math.max(rect.left - s.x, 0, s.x - rect.right);
        const dyOut = Math.max(rect.top - s.y, 0, s.y - rect.bottom);
        const outside = Math.hypot(dxOut, dyOut);
        const inside = Math.min(s.x - rect.left, rect.right - s.x, s.y - rect.top, rect.bottom - s.y);
        const edgeDistance = outside > 0 ? outside : Math.max(0, inside);
        nearest = Math.min(nearest, edgeDistance);
      }
      worst = Math.max(worst, nearest);
    }
    return { highlighted: highlighted.length, starts: starts.length, worst };
  });
  assert.ok(report.highlighted >= 1, "no highlighted reference label after opening the cards");
  assert.ok(report.starts >= 1, "the open cards show no arrows");
  assert.ok(
    report.worst <= tolerancePx,
    `an arrow start sits ${report.worst}px from its label edge (allowed ${tolerancePx})`,
  );
}

test("arrows follow labels through shell scroll and resize", { skip: !baseUrl }, async (t) => {
  const page = await openProbePage(t, { viewport: { width: 1200, height: 420 } });
  await activateLowestReferenceLabel(page, false);
  await assertArrowStartsOnLabelEdges(page, 0.5);
  // Move the mouse off every label before the scroll, so no
  // pointerleave re-measurement can make this step pass: only
  // the arrow-following mechanism can keep the arrows placed.
  await page.mouse.move(5, 5);
  await page.waitForTimeout(300);
  assert.equal(
    await page.locator(".reference-tooltip-host:hover").count(),
    0,
    "a label is still hovered before the scroll",
  );
  // The page scrolls in main.spa-main, whose scroll no
  // element-level handler used to see.
  await page.evaluate(() => {
    const main = document.querySelector("main.spa-main");
    if (main) main.scrollBy(0, -30);
  });
  await page.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
  );
  await page.waitForTimeout(300);
  await assertArrowStartsOnLabelEdges(page, 0.5);
  await page.setViewportSize({ width: 1000, height: 500 });
  await page.waitForTimeout(500);
  await assertArrowStartsOnLabelEdges(page, 0.5);
});

test("arrows stay on labels under iOS-style viewport chrome", { skip: !baseUrl }, async (t) => {
  const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
  const page = await openProbePage(
    t,
    { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: engine === "chromium" },
    // Force the mismatch the iPad shows: an overlay box taller
    // than the visible viewport while the toolbar is up.
    ".parse-page .arrow-overlay { height: calc(100vh + 80px) !important; }",
  );
  await activateLowestReferenceLabel(page, true);
  await assertArrowStartsOnLabelEdges(page, 0.5);
});

const penEngine = process.env.JBOTCI_TEST_BROWSER || "chromium";
test("pen hover shows arrows and a pen tap opens the cards", {
  skip: !baseUrl || (penEngine !== "chromium" && "Pen input uses the Chromium DevTools Protocol"),
}, async () => {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[penEngine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  try {
    const context = await browser.newContext({ viewport: { width: 1200, height: 420 } });
    const page = await context.newPage();
    const url = new URL("/gentufa", baseUrl);
    url.search = new URLSearchParams({
      text: "lo prenu cu klama",
      dialect: "()",
      glosses: "true",
    });
    await page.goto(url.href);
    await page.waitForSelector(".blocks-grid .ref-var, .parse-page .ref-var", { timeout: 120000 });
    // Pick a reference label the same way the arrow tests do.
    const elements = await page.$$(".parse-page .ref-var[data-ref-role]");
    const labels = await page.$$eval(".parse-page .ref-var[data-ref-role]", (els) =>
      els.map((e, i) => {
        const r = e.getBoundingClientRect();
        return { i, role: e.dataset.refRole, top: r.top };
      }),
    );
    const source = labels.filter((l) => l.role === "reference").sort((a, b) => b.top - a.top)[0];
    assert.ok(source, "the page rendered no reference label");
    const el = elements[source.i];
    await el.scrollIntoViewIfNeeded();
    const box = await el.boundingBox();
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;
    const cdp = await context.newCDPSession(page);
    // Hover with the pen: arrows show, cards do not.
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x,
      y,
      pointerType: "pen",
    });
    await page.waitForTimeout(500);
    let state = await page.evaluate(() => ({
      highlighted: document.querySelectorAll(
        ".parse-page .ref-var.ref-highlight[data-ref-role=reference]",
      ).length,
      arrows: document.querySelectorAll(".parse-page .arrow-overlay path.arrow-path").length,
      cards: document.querySelectorAll("#reference-tooltip-overlay").length,
    }));
    assert.ok(state.highlighted >= 1, "the pen hover highlighted no label");
    assert.ok(state.arrows >= 1, "the pen hover showed no arrows");
    assert.equal(state.cards, 0, "the pen hover opened cards");
    // Tap with the pen: the cards open.
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mousePressed",
      x,
      y,
      button: "left",
      buttons: 1,
      clickCount: 1,
      pointerType: "pen",
    });
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mouseReleased",
      x,
      y,
      button: "left",
      buttons: 0,
      clickCount: 1,
      pointerType: "pen",
    });
    await page.waitForSelector("#reference-tooltip-overlay", { timeout: 30000 });
    // Move the pen away: the open cards keep their arrows, and
    // closing them leaves nothing behind.
    await page.keyboard.press("Escape");
    await page.waitForTimeout(500);
    await cdp.send("Input.dispatchMouseEvent", {
      type: "mouseMoved",
      x: 5,
      y: 5,
      pointerType: "pen",
    });
    await page.waitForTimeout(500);
    state = await page.evaluate(() => ({
      highlighted: document.querySelectorAll(
        ".parse-page .ref-var.ref-highlight[data-ref-role=reference]",
      ).length,
      arrows: document.querySelectorAll(".parse-page .arrow-overlay path.arrow-path").length,
      cards: document.querySelectorAll("#reference-tooltip-overlay").length,
    }));
    assert.equal(state.cards, 0, "the pen cards stayed open after Escape");
    assert.equal(state.highlighted, 0, "a stuck pen highlight remains");
    assert.equal(state.arrows, 0, "stuck pen arrows remain");
  } finally {
    await browser.close();
  }
});

// `ricpurdi` and `ri` both refer to `ti`, and their labels start in the same
// way. Each reference must keep its own arrow, its own card and its own label.
const IDENTITY_TEXT = "ti ricpurdi .i ri raktu do";
const IDENTITY_SOURCES = [
  { word: "ricpurdi", label: "𝑟𝑖𝑐", row: "𝑟𝑖𝑐⟨𝟣⟩→ti" },
  { word: "ri", label: "𝑟𝑖1", row: "𝑟𝑖1→ti" },
];

// Every label on the page with its word, its role and its state, and every
// arrow with the labels that its two ends touch.
function readReferences(page) {
  return page.evaluate(() => {
    const plain = (text) => text.normalize("NFD").replace(/\p{M}/gu, "").replace(/\s/gu, "");
    const elements = [...document.querySelectorAll(".parse-page .ref-var[data-ref-role]")];
    const labels = elements.map((element, index) => {
      const host = element.closest(".blocks-grid > *, .parse-table tr");
      return {
        index,
        word: plain(host.querySelector(".block-label-text, .token-raw").textContent),
        role: element.dataset.refRole,
        text: element.textContent.replace(/\s/gu, ""),
        highlighted: element.classList.contains("ref-highlight"),
        expanded: element.closest("button")?.getAttribute("aria-expanded") === "true",
      };
    });
    // The distance from a point to the edge of a label.
    const edgeDistance = (point, rect) => {
      const outside = Math.hypot(
        Math.max(rect.left - point.x, 0, point.x - rect.right),
        Math.max(rect.top - point.y, 0, point.y - rect.bottom),
      );
      const inside = Math.min(
        point.x - rect.left, rect.right - point.x, point.y - rect.top, rect.bottom - point.y,
      );
      return outside > 0 ? outside : Math.max(0, inside);
    };
    const touched = (path, length) => {
      const point = path.getPointAtLength(length).matrixTransform(path.getScreenCTM());
      return labels
        .filter((label) => edgeDistance(point, elements[label.index].getBoundingClientRect()) <= 0.5)
        .map((label) => label.index);
    };
    const arrows = [...document.querySelectorAll(".parse-page .arrow-overlay path.arrow-path")].map((path) => ({
      start: touched(path, 0),
      end: touched(path, path.getTotalLength()),
    }));
    return { labels, arrows, cards: document.querySelectorAll("#reference-tooltip-overlay").length };
  });
}

// The label of `word` and the label at `ti` that belongs to it.
function identityPair(labels, { word, label }) {
  const source = labels.filter((item) => item.word === word && item.role === "reference");
  const target = labels.filter(
    (item) => item.word === "ti" && item.role === "referent" && item.text.replace(/⟨.*⟩$/u, "") === label,
  );
  assert.equal(source.length, 1, `${word} has one outgoing label`);
  assert.equal(target.length, 1, `ti has one label for ${word}`);
  assert.equal(source[0].text, label);
  return { source: source[0].index, target: target[0].index };
}

// Exactly this pair is highlighted, and one arrow joins its two labels.
async function assertOnlyPair(page, pair, message) {
  await page.waitForFunction(
    (index) => document.querySelectorAll(".parse-page .ref-var[data-ref-role]")[index]?.classList.contains("ref-highlight"),
    pair.source,
  );
  await page.waitForTimeout(300);
  const { labels, arrows } = await readReferences(page);
  assert.deepEqual(
    labels.filter((item) => item.highlighted).map((item) => item.index).sort((a, b) => a - b),
    [pair.source, pair.target].sort((a, b) => a - b),
    `${message}: highlighted labels`,
  );
  assert.equal(arrows.length, 1, `${message}: arrows`);
  assert.ok(arrows[0].start.includes(pair.source), `${message}: arrow start ${arrows[0].start}`);
  assert.ok(arrows[0].end.includes(pair.target), `${message}: arrow end ${arrows[0].end}`);
}

async function assertExpanded(page, expected, message) {
  const { labels, cards } = await readReferences(page);
  assert.deepEqual(
    labels.filter((item) => item.expanded).map((item) => item.index),
    expected,
    `${message}: expanded buttons`,
  );
  assert.equal(cards, expected.length, `${message}: cards`);
}

// Select an element and copy it as a user does. Layout white space can
// differ, so it takes no part.
async function copiedText(page, element) {
  await element.evaluate((node) => {
    const range = document.createRange();
    range.selectNodeContents(node);
    const selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
  });
  await page.evaluate(() => navigator.clipboard.writeText("nothing was copied"));
  await page.keyboard.press("Control+c");
  const text = await page.evaluate(() => navigator.clipboard.readText());
  await page.evaluate(() => window.getSelection().removeAllRanges());
  return text.replace(/\s/gu, "");
}

const identityEngine = process.env.JBOTCI_TEST_BROWSER || "chromium";
for (const [view, otherTab] of [["blocks", "Tree"], ["tree", "Blocks"]]) {
  test(`references with similar labels stay apart in the ${view}`, {
    skip: !baseUrl || (identityEngine !== "chromium" && "Only Chromium lets a test read the clipboard"),
  }, async (t) => {
    const page = await openProbePage(
      t,
      { viewport: { width: 1200, height: 800 }, permissions: ["clipboard-read", "clipboard-write"] },
      undefined,
      { text: IDENTITY_TEXT, view },
    );
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const screenshots = process.env.JBOTCI_TEST_SCREENSHOTS;
    const shoot = async (name) => {
      if (!screenshots) return;
      await mkdir(screenshots, { recursive: true });
      await page.screenshot({ path: join(screenshots, `identity-${view}-${name}.png`) });
    };
    const marker = async (index) => (await page.$$(".parse-page .ref-var[data-ref-role]"))[index];
    const { labels } = await readReferences(page);
    const pairs = IDENTITY_SOURCES.map((source) => identityPair(labels, source));
    await shoot("start");

    for (const [index, source] of IDENTITY_SOURCES.entries()) {
      for (const end of ["source", "target"]) {
        await page.mouse.move(5, 5);
        await (await marker(pairs[index][end])).hover();
        await assertOnlyPair(page, pairs[index], `hover on the ${end} of ${source.word}`);
        await assertExpanded(page, [], `hover on the ${end} of ${source.word}`);
      }
      await shoot(`hover-${source.word}`);
      assert.equal(await copiedText(page, await marker(pairs[index].source)), source.label);
    }

    const [first, second] = pairs;
    const rowText = async () => copiedText(page, await page.$(".reference-resolution-tooltip"));
    await (await marker(first.source)).click();
    await page.waitForSelector("#reference-tooltip-overlay");
    // The pointer on another label does not take over from the open card.
    await (await marker(second.source)).hover();
    await assertOnlyPair(page, first, "open card of ricpurdi, pointer on ri");
    await assertExpanded(page, [first.source], "open card of ricpurdi, pointer on ri");
    await shoot("open-ricpurdi");
    assert.equal(await rowText(), IDENTITY_SOURCES[0].row);
    await (await marker(second.source)).click();
    await assertOnlyPair(page, second, "open card of ri");
    await assertExpanded(page, [second.source], "open card of ri");
    await shoot("open-ri");
    assert.equal(await rowText(), IDENTITY_SOURCES[1].row);

    // Escape closes the card. The arrow then follows the pointer only.
    await page.keyboard.press("Escape");
    await page.waitForSelector("#reference-tooltip-overlay", { state: "detached" });
    await assertExpanded(page, [], "after Escape");
    await page.mouse.move(5, 5);
    await page.waitForFunction(() => !document.querySelector(".parse-page .ref-highlight, .parse-page .arrow-path"));

    // The other view draws the same labels. Nothing stays open or selected.
    await (await marker(first.source)).click();
    await page.waitForSelector("#reference-tooltip-overlay");
    await page.locator("#gentufa-view-toolbar").getByRole("button", { name: otherTab, exact: true }).click();
    await page.waitForFunction(
      (tree) => Boolean(document.querySelector(".parse-page .parse-table .ref-var")) === tree,
      otherTab === "Tree",
    );
    await page.mouse.move(5, 5);
    await page.waitForTimeout(300);
    const other = await readReferences(page);
    assert.equal(other.cards, 0, "a card stayed open after the view change");
    assert.equal(other.arrows.length, 0, "an arrow stayed after the view change");
    assert.ok(other.labels.every((item) => !item.highlighted && !item.expanded));
    const otherPairs = IDENTITY_SOURCES.map((source) => identityPair(other.labels, source));
    await (await marker(otherPairs[0].source)).hover();
    await assertOnlyPair(page, otherPairs[0], "hover after the view change");
    assert.deepEqual(errors, []);
  });
}

// One label can carry several links. Each target box has one arrow.
for (const { name, text, stem, arrows, rows } of [
  { name: "one target", text: "la .alis. klama lo zarci .i ri goi ko'a blanu", stem: "𝑟𝑖", arrows: 1, rows: ["𝑟𝑖1→lozarci"] },
  {
    name: "two targets",
    text: "le gerku goi ko'a cu jersi le mlatu goi ko'a .i ko'a cu tatpi binxo",
    stem: "𝑘𝑜'𝑎",
    arrows: 2,
    rows: ["𝑘𝑜'𝑎2→legerkugoiko'a", "𝑘𝑜'𝑎2→lemlatugoiko'a"],
  },
]) {
  test(`one label carries all the links of its word: ${name}`, { skip: !baseUrl }, async (t) => {
    const page = await openProbePage(t, { viewport: { width: 1200, height: 800 } }, undefined, { text });
    const { labels } = await readReferences(page);
    // The label with several links has several parts in its key.
    const sources = await page.$$('.parse-page .ref-var[data-ref-role="reference"][data-ref-key*=" "]');
    assert.equal(sources.length, 1, "one label carries several links");
    const label = await sources[0].evaluate((element) => element.textContent.replace(/\s/gu, ""));
    assert.ok(label.startsWith(stem), label);
    const same = labels.filter((item) => item.text === label);
    assert.equal(same.filter((item) => item.role === "reference").length, 1);
    assert.equal(same.filter((item) => item.role === "referent").length, arrows);

    await sources[0].hover();
    await page.waitForSelector(".parse-page .arrow-overlay path.arrow-path");
    await page.waitForTimeout(300);
    const hovered = await readReferences(page);
    assert.equal(hovered.arrows.length, arrows);
    assert.equal(hovered.labels.filter((item) => item.highlighted).length, 1 + arrows);
    const target = same.find((item) => item.role === "referent");
    await page.mouse.move(5, 5);
    await (await page.$$(".parse-page .ref-var[data-ref-role]"))[target.index].hover();
    await page.waitForSelector(".parse-page .arrow-overlay path.arrow-path");
    await page.waitForTimeout(300);
    const single = await readReferences(page);
    assert.equal(single.arrows.length, 1);
    assert.equal(single.labels.filter((item) => item.highlighted).length, 2);

    await sources[0].click();
    await page.waitForSelector("#reference-tooltip-overlay");
    const texts = await page
      .locator("#reference-tooltip-overlay .reference-resolution-tooltip")
      .evaluateAll((elements) => elements.map((element) => element.textContent.replace(/\s/gu, "")));
    assert.deepEqual(texts.sort(), rows);
  });
}
