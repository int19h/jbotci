import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const WAIT = { timeout: 120000 };
const ITEMS_STORAGE_KEY = "jbotci.vlacku.jvozba.items.v1";

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function waitForSettled(page) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  });
}

async function withContextPage(browser, body) {
  const context = await browser.newContext({ viewport: { width: 1366, height: 850 } });
  await context.addInitScript(() => {
    window.__jvozbaStorageWrites = [];
    const originalSetItem = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (typeof key === "string" && key.startsWith("jbotci.vlacku.jvozba.")) {
        window.__jvozbaStorageWrites.push({ key, value: String(value) });
      }
      return originalSetItem.call(this, key, value);
    };
  });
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

async function readStoredOrder(page) {
  return page.evaluate((key) => {
    const raw = window.localStorage.getItem(key);
    if (!raw) return [];
    const items = JSON.parse(raw);
    return items.map((item) => `${item.kind}:${item.value}`);
  }, ITEMS_STORAGE_KEY);
}

async function readListTexts(page) {
  return page.locator("[data-jvozba-list='1'] > li .dictionary-jvozba-pane-item-content").evaluateAll((nodes) =>
    nodes.map((node) => node.textContent.trim().replace(/\s+/g, " ")),
  );
}

async function openPopulatedJvozba(page) {
  await page.goto(new URL(`${basePath}/vlacku/klama`, appUrl).href);
  await page.locator(".dictionary-result-card, .result-card").first().waitFor(WAIT);
  await waitForSettled(page);

  const toggle = page.locator("[data-jvozba-toggle='1']");
  await toggle.waitFor(WAIT);
  await toggle.click();
  const pane = page.locator("[data-jvozba-pane='1'][data-jvozba-open='1']");
  await pane.waitFor(WAIT);
  await pane.evaluate((el) => getComputedStyle(el).gridTemplateColumns);
  await page.waitForFunction(() => document.querySelector("[data-jvozba-pane='1'][data-jvozba-open='1']")
    ?.getAnimations().every((animation) => !Number.isFinite(animation.effect?.getComputedTiming().endTime) || animation.playState === "finished" || animation.playState === "idle"), null, WAIT);

  const headwordButton = page
    .locator("button.dictionary-headword-link.dictionary-jvozba-highlighted-word", { hasText: /^klama$/ })
    .first();
  await headwordButton.waitFor(WAIT);
  await headwordButton.click();
  await page.locator("[data-jvozba-item-index='0']").waitFor(WAIT);

  const rafsiButton = page.locator("button[aria-label='Add rafsi kla from klama']").first();
  await rafsiButton.waitFor(WAIT);
  await rafsiButton.click();
  await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
  await waitForSettled(page);

  assert.deepEqual(await readStoredOrder(page), ["word:klama", "rafsi:kla"]);
}

async function installDragTrace(page) {
  await page.evaluate(() => {
    window.__jvozbaStorageWrites = [];
    window.__jvozbaDragEvents = [];
    if (!window.__jvozbaDragTraceInstalled) {
      window.__jvozbaDragTraceInstalled = true;
      for (const type of ["dragover", "drop", "dragend"]) {
        document.addEventListener(type, (event) => {
          const target = event.target instanceof Element ? event.target : event.target?.parentElement;
          const item = target?.closest?.("[data-jvozba-item-index]");
          window.__jvozbaDragEvents.push({
            type,
            targetClass: target?.className ?? "",
            itemIndex: item ? item.getAttribute("data-jvozba-item-index") : null,
            dropEffect: event.dataTransfer?.dropEffect ?? null,
          });
        });
      }
    }
  });
}

async function readDragSummary(page) {
  return page.evaluate((key) => {
    const events = window.__jvozbaDragEvents ?? [];
    const dragovers = events.filter((event) => event.type === "dragover");
    const drops = events.filter((event) => event.type === "drop");
    const dragends = events.filter((event) => event.type === "dragend");
    return {
      dropCount: drops.length,
      drops,
      lastDragover: dragovers[dragovers.length - 1] ?? null,
      dragends,
      allWrites: window.__jvozbaStorageWrites.length,
      itemWrites: window.__jvozbaStorageWrites.filter((entry) => entry.key === key).length,
      previewCount: document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length,
    };
  }, ITEMS_STORAGE_KEY);
}

async function readItemRowBox(page, index) {
  return page.evaluate((idx) => {
    const item = document.querySelector(`[data-jvozba-item-index='${idx}']`);
    if (!item) return null;
    const row = item.querySelector(".dictionary-jvozba-pane-item-row") ?? item;
    const itemRect = item.getBoundingClientRect();
    const rowRect = row.getBoundingClientRect();
    return {
      item: { x: itemRect.x, y: itemRect.y, width: itemRect.width, height: itemRect.height },
      row: { x: rowRect.x, y: rowRect.y, width: rowRect.width, height: rowRect.height },
    };
  }, index);
}

async function dragFirstOverSecondUntilGap(page) {
  const boxes0 = await readItemRowBox(page, 0);
  const boxes1 = await readItemRowBox(page, 1);
  assert.ok(boxes0 && boxes1, "both jvozba list items must have bounding boxes");

  await page.mouse.move(boxes0.row.x + boxes0.row.width / 2, boxes0.row.y + boxes0.row.height / 2);
  await page.mouse.down();
  await page.mouse.move(boxes1.row.x + boxes1.row.width / 2, boxes1.row.y + boxes1.row.height / 2, { steps: 12 });
  await page.locator("li.is-drop-after[data-jvozba-item-index='1']").waitFor({ timeout: 10000 });
  await waitForSettled(page);
  return { boxes0, boxes1 };
}

test(`${engine}: jvozba drag cancel, drop, keyboard move, and closed focus`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  await t.test("upward drag released in the before-gap drops on item 0 and saves once", async () => {
    await withContextPage(browser, async (page) => {
      await openPopulatedJvozba(page);
      const initialTexts = await readListTexts(page);
      await installDragTrace(page);

      const initial0 = await readItemRowBox(page, 0);
      const initial1 = await readItemRowBox(page, 1);
      assert.ok(initial0 && initial1, "both items must have initial boxes");

      const targetX = initial0.row.x + initial0.row.width / 2;
      const targetY = initial0.row.y + initial0.row.height / 2;

      await page.mouse.move(initial1.row.x + initial1.row.width / 2, initial1.row.y + initial1.row.height / 2);
      await page.mouse.down();
      await page.mouse.move(targetX, targetY, { steps: 12 });
      await page.locator("li.is-drop-before[data-jvozba-item-index='0']").waitFor({ timeout: 10000 });
      await waitForSettled(page);

      // Confirm item 0's visible row shifted below the pointer so the pointer sits in the gap.
      const shifted0 = await readItemRowBox(page, 0);
      assert.ok(
        shifted0.row.y > targetY,
        `expected item 0 row (${shifted0.row.y}) to shift below pointer (${targetY})`,
      );

      // Send one more pointer move inside the gap after the preview has settled, then release.
      await page.mouse.move(targetX + 2, targetY, { steps: 2 });
      await page.waitForTimeout(80);
      await page.mouse.up();

      await page.waitForFunction(
        () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
        null,
        { timeout: 10000 },
      );
      await waitForSettled(page);

      const summary = await readDragSummary(page);
      assert.equal(summary.dropCount, 1, `before-gap release must fire a real drop: ${JSON.stringify(summary)}`);
      assert.equal(summary.drops[0].itemIndex, "0", `drop must land on item 0: ${JSON.stringify(summary.drops)}`);
      assert.equal(summary.lastDragover?.itemIndex, "0", `last dragover must hit item 0: ${JSON.stringify(summary.lastDragover)}`);
      assert.equal(summary.dragends.at(-1)?.itemIndex, "1");
      assert.equal(summary.itemWrites, 1, "before-gap drop must save items exactly once");
      assert.equal(summary.previewCount, 0, "preview must clear after drop");
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);

      await page.reload();
      await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
      await waitForSettled(page);
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);
    });
  });

  await t.test("downward drag released in the after-gap drops on item 1 and saves once", async () => {
    await withContextPage(browser, async (page) => {
      await openPopulatedJvozba(page);
      const initialTexts = await readListTexts(page);
      await installDragTrace(page);

      await dragFirstOverSecondUntilGap(page);
      const after1 = await readItemRowBox(page, 1);
      const gapX = after1.row.x + after1.row.width / 2;
      const gapY = after1.row.y + after1.row.height + 12;

      await page.mouse.move(gapX, gapY, { steps: 6 });
      await waitForSettled(page);
      // Send one more pointer move inside the gap after the preview has settled, then release.
      await page.mouse.move(gapX + 2, gapY, { steps: 2 });
      await page.waitForTimeout(80);
      await page.mouse.up();

      await page.waitForFunction(
        () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
        null,
        { timeout: 10000 },
      );
      await waitForSettled(page);

      const summary = await readDragSummary(page);
      assert.equal(summary.dropCount, 1, `after-gap release must fire a real drop: ${JSON.stringify(summary)}`);
      assert.equal(summary.drops[0].itemIndex, "1", `drop must land on item 1: ${JSON.stringify(summary.drops)}`);
      assert.equal(summary.lastDragover?.itemIndex, "1", `last dragover must hit item 1: ${JSON.stringify(summary.lastDragover)}`);
      assert.equal(summary.dragends.at(-1)?.itemIndex, "0");
      assert.equal(summary.itemWrites, 1, "after-gap drop must save items exactly once");
      assert.equal(summary.previewCount, 0, "preview must clear after drop");
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);

      await page.reload();
      await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
      await waitForSettled(page);
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);
    });
  });

  for (const cancelKind of ["escape", "release-outside", "release-unused-list-space"]) {
    await t.test(`canceled drag (${cancelKind}) leaves order and storage unchanged`, async () => {
      await withContextPage(browser, async (page) => {
        await openPopulatedJvozba(page);
        const initialTexts = await readListTexts(page);
        await installDragTrace(page);

        await dragFirstOverSecondUntilGap(page);

        if (cancelKind === "escape") {
          await page.keyboard.press("Escape");
          await page.mouse.up();
        } else if (cancelKind === "release-outside") {
          await page.mouse.move(40, 120, { steps: 10 });
          await page.mouse.up();
        } else {
          const unusedPoint = await page.evaluate(() => {
            const list = document.querySelector("[data-jvozba-list='1']");
            const item1 = document.querySelector("[data-jvozba-item-index='1']");
            const listRect = list.getBoundingClientRect();
            const item1Rect = item1.getBoundingClientRect();
            const marginBottom = parseFloat(getComputedStyle(item1).marginBottom) || 0;
            const belowGap = Math.max(item1Rect.bottom + marginBottom + 24, listRect.bottom - 24);
            const y = Math.min(belowGap, listRect.bottom - 8);
            return {
              x: listRect.left + listRect.width / 2,
              y,
              item1Bottom: item1Rect.bottom + marginBottom,
              listBottom: listRect.bottom,
            };
          });
          assert.ok(
            unusedPoint.y > unusedPoint.item1Bottom + 4 && unusedPoint.y < unusedPoint.listBottom,
            `expected unused list space below preview (${JSON.stringify(unusedPoint)})`,
          );
          await page.mouse.move(unusedPoint.x, unusedPoint.y, { steps: 10 });
          await page.mouse.move(unusedPoint.x + 2, unusedPoint.y, { steps: 2 });
          await page.waitForTimeout(80);
          await page.mouse.up();
        }

        await page.waitForFunction(
          () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
          null,
          { timeout: 10000 },
        );
        await waitForSettled(page);

        const state = await readDragSummary(page);
        assert.equal(state.dropCount, 0, "canceled drag must not fire drop");
        assert.equal(state.previewCount, 0, "canceled drag must clear preview");
        assert.equal(state.allWrites, 0, "canceled drag must not write jvozba storage");
        assert.equal(state.itemWrites, 0, "canceled drag must not write jvozba items");
        assert.deepEqual(await readListTexts(page), initialTexts);
        assert.deepEqual(await readStoredOrder(page), ["word:klama", "rafsi:kla"]);

        await page.reload();
        await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
        await waitForSettled(page);
        assert.deepEqual(await readListTexts(page), initialTexts);
        assert.deepEqual(await readStoredOrder(page), ["word:klama", "rafsi:kla"]);
      });
    });
  }

  await t.test("closing and reopening the pane during a drag clears its preview", async () => {
    await withContextPage(browser, async (page) => {
      await openPopulatedJvozba(page);
      await dragFirstOverSecondUntilGap(page);

      const toggle = page.locator("[data-jvozba-toggle='1']");
      await toggle.evaluate((button) => button.click());
      await page.locator("[data-jvozba-pane='1'][data-jvozba-open='0']").waitFor(WAIT);
      await toggle.evaluate((button) => button.click());
      await page.locator("[data-jvozba-pane='1'][data-jvozba-open='1']").waitFor(WAIT);
      await page.mouse.up();

      await page.waitForFunction(
        () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
        null,
        { timeout: 10000 },
      );
      assert.deepEqual(await readStoredOrder(page), ["word:klama", "rafsi:kla"]);
    });
  });

  await t.test("direct drop saves once and Move item earlier restores original order (control)", async () => {
    await withContextPage(browser, async (page) => {
      await openPopulatedJvozba(page);
      const initialTexts = await readListTexts(page);
      await installDragTrace(page);

      await dragFirstOverSecondUntilGap(page);
      await page.mouse.up();

      await page.waitForFunction(
        () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
        null,
        { timeout: 10000 },
      );
      await waitForSettled(page);

      const summary = await readDragSummary(page);
      assert.equal(summary.dropCount, 1, "direct drop must fire drop once");
      assert.equal(summary.itemWrites, 1, "drop must save items exactly once");
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);

      await page.reload();
      await page.locator("[data-jvozba-item-index='1']").waitFor(WAIT);
      await waitForSettled(page);
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);

      const moveEarlier = page.locator("[data-jvozba-item-index='1'] button[aria-label='Move item earlier']");
      await moveEarlier.focus();
      await page.keyboard.press("Enter");
      await waitForSettled(page);

      assert.deepEqual(await readStoredOrder(page), ["word:klama", "rafsi:kla"]);
      assert.deepEqual(await readListTexts(page), initialTexts);

      // Direct upward drop: drag item 1 over item 0, follow item 0's row down, and release.
      await installDragTrace(page);
      const boxes0 = await readItemRowBox(page, 0);
      const boxes1 = await readItemRowBox(page, 1);
      await page.mouse.move(boxes1.row.x + boxes1.row.width / 2, boxes1.row.y + boxes1.row.height / 2);
      await page.mouse.down();
      await page.mouse.move(boxes0.row.x + boxes0.row.width / 2, boxes0.row.y + boxes0.row.height / 2, { steps: 12 });
      await page.locator("li.is-drop-before[data-jvozba-item-index='0']").waitFor({ timeout: 10000 });
      await waitForSettled(page);
      const moved0 = await readItemRowBox(page, 0);
      await page.mouse.move(moved0.row.x + moved0.row.width / 2, moved0.row.y + moved0.row.height / 2, { steps: 6 });
      await page.waitForTimeout(80);
      await page.mouse.up();

      await page.waitForFunction(
        () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
        null,
        { timeout: 10000 },
      );
      await waitForSettled(page);

      const upSummary = await readDragSummary(page);
      assert.equal(upSummary.dropCount, 1, "direct upward drop must fire drop once");
      assert.equal(upSummary.drops[0].itemIndex, "0");
      assert.equal(upSummary.itemWrites, 1, "direct upward drop must save items exactly once");
      assert.deepEqual(await readStoredOrder(page), ["rafsi:kla", "word:klama"]);
      assert.deepEqual(await readListTexts(page), [initialTexts[1], initialTexts[0]]);
    });
  });

  await t.test("closed pane takes no Tab focus and reopening restores controls and items", async () => {
    await withContextPage(browser, async (page) => {
      await openPopulatedJvozba(page);
      const toggle = page.locator("[data-jvozba-toggle='1']");

      await toggle.click();
      await page.locator("[data-jvozba-pane='1'][data-jvozba-open='0']").waitFor(WAIT);
      await page.waitForTimeout(250);

      await toggle.focus();
      for (let step = 0; step < 6; step += 1) {
        await page.keyboard.press("Tab");
        const focusedInBody = await page.evaluate(() => {
          const body = document.getElementById("dictionary-jvozba-body");
          const active = document.activeElement;
          return {
            inBody: Boolean(body && active && body.contains(active)),
            text: active?.textContent?.trim() ?? "",
          };
        });
        assert.equal(
          focusedInBody.inBody,
          false,
          `Tab step ${step + 1} entered closed jvozba body (${focusedInBody.text})`,
        );
      }

      await toggle.click();
      await page.locator("[data-jvozba-pane='1'][data-jvozba-open='1']").waitFor(WAIT);
      await page.waitForTimeout(250);

      await toggle.focus();
      await page.keyboard.press("Tab");
      const firstOpenedFocus = await page.evaluate(() => {
        const body = document.getElementById("dictionary-jvozba-body");
        const active = document.activeElement;
        return {
          inBody: Boolean(body && active && body.contains(active)),
          tag: active?.tagName ?? "",
          text: active?.textContent?.trim() ?? "",
        };
      });
      assert.equal(firstOpenedFocus.inBody, true, "Tab from reopened toggle must enter body");
      assert.equal(firstOpenedFocus.tag, "BUTTON");
      assert.equal(firstOpenedFocus.text, "lujvo");
      assert.deepEqual(await readStoredOrder(page), ["word:klama", "rafsi:kla"]);
      assert.equal(await page.locator("[data-jvozba-list='1'] > li").count(), 2);
    });
  });
});
