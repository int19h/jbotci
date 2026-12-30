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
  await page.locator("[data-jvozba-pane='1'][data-jvozba-open='1']").waitFor(WAIT);
  await page.waitForTimeout(250);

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

async function dragFirstOverSecondUntilGap(page) {
  const item0 = page.locator("[data-jvozba-item-index='0']");
  const item1 = page.locator("[data-jvozba-item-index='1']");
  const box0 = await item0.boundingBox();
  const box1 = await item1.boundingBox();
  assert.ok(box0 && box1, "both jvozba list items must have bounding boxes");

  await page.mouse.move(box0.x + box0.width / 2, box0.y + box0.height / 2);
  await page.mouse.down();
  await page.mouse.move(box1.x + box1.width / 2, box1.y + box1.height / 2, { steps: 12 });
  await page.locator("li.is-drop-after[data-jvozba-item-index='1']").waitFor({ timeout: 10000 });
  return { box0, box1 };
}

test(`${engine}: jvozba drag cancel, drop, keyboard move, and closed focus`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  for (const cancelKind of ["escape", "release-outside"]) {
    await t.test(`canceled drag (${cancelKind}) leaves order and storage unchanged`, async () => {
      await withContextPage(browser, async (page) => {
        await openPopulatedJvozba(page);
        const initialTexts = await readListTexts(page);

        await page.evaluate(() => {
          window.__jvozbaStorageWrites = [];
          window.__jvozbaDropCount = 0;
          document.addEventListener("drop", () => {
            window.__jvozbaDropCount += 1;
          });
        });

        await dragFirstOverSecondUntilGap(page);

        if (cancelKind === "escape") {
          await page.keyboard.press("Escape");
          await page.mouse.up();
        } else {
          await page.mouse.move(40, 120, { steps: 10 });
          await page.mouse.up();
        }

        await page.waitForFunction(
          () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
          null,
          { timeout: 10000 },
        );
        await waitForSettled(page);

        const state = await page.evaluate((key) => ({
          dropCount: window.__jvozbaDropCount,
          allWrites: window.__jvozbaStorageWrites.length,
          itemWrites: window.__jvozbaStorageWrites.filter((entry) => entry.key === key).length,
          previewCount: document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length,
        }), ITEMS_STORAGE_KEY);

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

  await t.test("real drop saves once and Move item earlier restores original order (control)", async () => {
    await withContextPage(browser, async (page) => {
      await openPopulatedJvozba(page);
      const initialTexts = await readListTexts(page);

      await page.evaluate(() => {
        window.__jvozbaStorageWrites = [];
      });

      await dragFirstOverSecondUntilGap(page);
      await page.mouse.up();

      await page.waitForFunction(
        () => document.querySelectorAll(".is-dragging, .is-drop-before, .is-drop-after").length === 0,
        null,
        { timeout: 10000 },
      );
      await waitForSettled(page);

      const itemWrites = await page.evaluate(
        (key) => window.__jvozbaStorageWrites.filter((entry) => entry.key === key),
        ITEMS_STORAGE_KEY,
      );
      assert.equal(itemWrites.length, 1, "drop must save items exactly once");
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
