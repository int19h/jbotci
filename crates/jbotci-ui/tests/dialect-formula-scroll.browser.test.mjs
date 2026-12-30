// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Set JBOTCI_TEST_BROWSER to "chromium" or "webkit".
// Set JBOTCI_PLAYWRIGHT_MODULE if playwright-core is installed outside node_modules.
// Set JBOTCI_SCREENSHOTS_DIR to save 393 px screenshots of the dialect row.
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { createRequire } from "node:module";
import { join } from "node:path";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const shotsDir = process.env.JBOTCI_SCREENSHOTS_DIR;
const shotTag = process.env.JBOTCI_SCREENSHOT_TAG || "after";
const storageKey = "jbotci.dialect-settings.v1";

const longFormula393 = "(jboponei ce-ki-tau ce-ki-tau-jau ce-ki-tau-bui ce-ki-tau-dai)";
const longFormula1280 = "(" + Array.from(
  { length: 14 },
  (_, index) => `jboponei ce-ki-tau-${String(index + 1).padStart(2, "0")}`,
).join(" ") + ")";
const shortFormula = "(jboponei)";

const pickerDialects1280 = Array.from({ length: 12 }, (_, index) => ({
  name: `long-custom-dialect-${String(index + 1).padStart(2, "0")}`,
  definition: "(cbm)",
  "show-in-gentufa": true,
}));
const pickerFormula393 = "(cbm case-insensitive jboponei ce-ki-tau ce-ki-tau-jau ce-ki-tau-joi ce-ki-tau-jei)";
const pickerFormula1280 = `(${pickerDialects1280.map((row) => row.name).join(" ")})`;

async function launch(t) {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  t.after(() => browser.close());
  return browser;
}

async function painted(page) {
  await page.evaluate(async () => {
    for (let frame = 0; frame < 4; frame++) {
      await new Promise(requestAnimationFrame);
    }
  });
}

async function openGentufa(browser, width, dialect, seed = null) {
  const context = await browser.newContext({ viewport: { width, height: 844 } });
  if (seed) {
    await context.addInitScript(
      ({ key, value }) => {
        if (localStorage.getItem(key) == null) {
          localStorage.setItem(key, value);
        }
      },
      { key: storageKey, value: seed },
    );
  }
  const page = await context.newPage();
  const target = new URL("gentufa", baseUrl.endsWith("/") ? baseUrl : baseUrl + "/");
  target.search = new URLSearchParams({ text: "le cabna jbobau", dialect });
  await page.goto(target.href);
  await page.waitForSelector(".gentufa-dialect-formula-input", { timeout: 120_000 });
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await painted(page);
  return { context, page };
}

async function measureDialectField(page) {
  await painted(page);
  return page.evaluate(() => {
    const wrap = document.querySelector(".gentufa-dialect-formula-wrap");
    const pre = document.querySelector(".gentufa-dialect-formula-highlight");
    const ta = document.querySelector(".gentufa-dialect-formula-input");
    const wrapRect = wrap.getBoundingClientRect();
    const taRect = ta.getBoundingClientRect();
    const csWrap = getComputedStyle(wrap);
    const csTa = getComputedStyle(ta);

    // Inner text origin inside both the field border and horizontal padding.
    const textOriginLeft = taRect.left + parseFloat(csTa.borderLeftWidth) + parseFloat(csTa.paddingLeft);
    const textOriginRight = taRect.right - parseFloat(csTa.borderRightWidth) - parseFloat(csTa.paddingRight);
    const wrapPadLeft = parseFloat(csWrap.borderLeftWidth) + parseFloat(csWrap.paddingLeft);
    const wrapPadRight = parseFloat(csWrap.borderRightWidth) + parseFloat(csWrap.paddingRight);
    const fieldInnerLeft = Math.max(wrapRect.left + wrapPadLeft, textOriginLeft);
    const fieldInnerRight = Math.min(wrapRect.right - wrapPadRight, textOriginRight);

    // Effective horizontal clip box of the colored copy, intersecting every
    // overflow-hidden ancestor from pre up to wrap.
    let clipLeft = -Infinity;
    let clipRight = Infinity;
    let hasHiddenClip = false;
    for (let node = pre; node; node = node.parentElement) {
      const cs = getComputedStyle(node);
      if (cs.overflowX === "hidden" || cs.overflowX === "clip") {
        hasHiddenClip = true;
        const rect = node.getBoundingClientRect();
        clipLeft = Math.max(clipLeft, rect.left + parseFloat(cs.borderLeftWidth));
        clipRight = Math.min(clipRight, rect.right - parseFloat(cs.borderRightWidth));
      }
      if (node === wrap) break;
    }

    const textNodes = [];
    const walker = document.createTreeWalker(pre, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (node.textContent && node.textContent.length > 0) {
        textNodes.push(node);
      }
    }

    let firstChar = null;
    let lastChar = null;
    if (textNodes.length > 0) {
      const firstNode = textNodes[0];
      const firstRange = document.createRange();
      firstRange.setStart(firstNode, 0);
      firstRange.setEnd(firstNode, 1);
      firstChar = firstRange.getBoundingClientRect().toJSON();

      const lastNode = textNodes[textNodes.length - 1];
      const lastRange = document.createRange();
      lastRange.setStart(lastNode, lastNode.textContent.length - 1);
      lastRange.setEnd(lastNode, lastNode.textContent.length);
      lastChar = lastRange.getBoundingClientRect().toJSON();
    }

    return {
      value: ta.value,
      preText: pre.textContent,
      taScrollLeft: ta.scrollLeft,
      taScrollWidth: ta.scrollWidth,
      taClientWidth: ta.clientWidth,
      textOriginLeft,
      textOriginRight,
      fieldInnerLeft,
      fieldInnerRight,
      wrapLeft: wrapRect.left,
      wrapRight: wrapRect.right,
      hasHiddenClip,
      clipLeft,
      clipRight,
      firstChar,
      lastChar,
      copyShift: firstChar ? textOriginLeft - firstChar.left : 0,
    };
  });
}

function assertAligned(state, label) {
  assert.equal(state.preText, state.value, `${label}: colored copy text matches field value`);
  assert.ok(state.firstChar && state.lastChar, `${label}: colored copy has visible text nodes`);
  assert.ok(
    Math.abs(state.copyShift - state.taScrollLeft) <= 1.5,
    `${label}: copy horizontal shift (${state.copyShift.toFixed(1)}) matches textarea scrollLeft (${state.taScrollLeft})`,
  );
  assert.equal(state.hasHiddenClip, true, `${label}: colored copy has horizontal clipping`);
  assert.ok(
    state.clipLeft >= state.fieldInnerLeft - 0.5 && state.clipRight <= state.fieldInnerRight + 0.5,
    `${label}: copy clip [${state.clipLeft.toFixed(1)}, ${state.clipRight.toFixed(1)}] stays inside field inner area [${state.fieldInnerLeft.toFixed(1)}, ${state.fieldInnerRight.toFixed(1)}]`,
  );
}

function assertEndVisible(state, label) {
  assertAligned(state, label);
  assert.ok(
    state.taScrollLeft > 0,
    `${label}: long formula scrolled horizontally (scrollLeft=${state.taScrollLeft}, scrollWidth=${state.taScrollWidth}, clientWidth=${state.taClientWidth})`,
  );
  assert.ok(
    state.lastChar.left >= state.fieldInnerLeft - 1.5 && state.lastChar.right <= state.fieldInnerRight + 1.5,
    `${label}: last letter [${state.lastChar.left.toFixed(1)}, ${state.lastChar.right.toFixed(1)}] is visible inside [${state.fieldInnerLeft.toFixed(1)}, ${state.fieldInnerRight.toFixed(1)}]`,
  );
}

function assertAtStart(state, label) {
  assertAligned(state, label);
  assert.equal(state.taScrollLeft, 0, `${label}: field scrollLeft returned to 0`);
  assert.ok(
    Math.abs(state.firstChar.left - state.textOriginLeft) <= 1.5,
    `${label}: first letter left (${state.firstChar.left.toFixed(1)}) is at start (${state.textOriginLeft.toFixed(1)})`,
  );
}

async function moveToEnd(page, ta) {
  await ta.click();
  await ta.press("Home");
  await ta.press("End");
  await painted(page);
}

async function saveDialectShot(page, name) {
  if (!shotsDir) return;
  await mkdir(shotsDir, { recursive: true });
  await page.locator(".parse-page .form-actions").screenshot({
    path: join(shotsDir, `${shotTag}-${engine}-${name}.png`),
  });
}

test("dialect formula colored copy follows horizontal scroll across widths and interactions", async (t) => {
  if (!baseUrl) t.skip("JBOTCI_TEST_URL is not set");
  const browser = await launch(t);

  for (const { width, longFormula, pickerFormula, seed } of [
    {
      width: 393,
      longFormula: longFormula393,
      pickerFormula: pickerFormula393,
      seed: null,
    },
    {
      width: 1280,
      longFormula: longFormula1280,
      pickerFormula: pickerFormula1280,
      seed: JSON.stringify({
        "custom-dialects": pickerDialects1280,
        "hidden-builtin-gentufa-dialects": [],
      }),
    },
  ]) {
    await t.test(`${width}px: End, Home, typing at the end, and deleting back to a short formula`, async () => {
      const { context, page } = await openGentufa(browser, width, longFormula);
      try {
        const ta = page.locator(".gentufa-dialect-formula-input");
        const initial = await measureDialectField(page);
        assert.ok(
          initial.taScrollWidth > initial.taClientWidth + 20,
          `${width}px: formula must overflow the field (${initial.taScrollWidth} vs ${initial.taClientWidth})`,
        );

        // End
        await moveToEnd(page, ta);
        const afterEnd = await measureDialectField(page);
        if (width === 393) await saveDialectShot(page, "393-end");
        assertEndVisible(afterEnd, `${width}px End`);

        // Home
        await ta.press("Home");
        const afterHome = await measureDialectField(page);
        assertAtStart(afterHome, `${width}px Home`);

        // Typing at the end
        await ta.press("End");
        const beforeType = await measureDialectField(page);
        await ta.type(" +foo");
        const afterType = await measureDialectField(page);
        if (width === 393) await saveDialectShot(page, "393-typed-end");
        assert.ok(
          afterType.taScrollLeft > beforeType.taScrollLeft,
          `${width}px type at end: scrollLeft advanced (${beforeType.taScrollLeft} -> ${afterType.taScrollLeft})`,
        );
        assertEndVisible(afterType, `${width}px type at end`);

        // Deleting back to a short formula
        await ta.press("Control+a");
        await ta.press("Backspace");
        await ta.type(shortFormula);
        const afterShort = await measureDialectField(page);
        if (width === 393) await saveDialectShot(page, "393-short");
        assertAtStart(afterShort, `${width}px delete to short`);
        assert.ok(
          afterShort.lastChar.right <= afterShort.fieldInnerRight + 1.5,
          `${width}px short formula fits inside field`,
        );
      } finally {
        await context.close();
      }
    });

    await t.test(`${width}px: choice in the dialect list keeps copy aligned and resets when shortened`, async () => {
      const { context, page } = await openGentufa(browser, width, pickerFormula, seed);
      try {
        const ta = page.locator(".gentufa-dialect-formula-input");
        const toggle = page.locator("button.gentufa-dialect-label");
        const picker = page.locator(".gentufa-dialect-picker");

        await moveToEnd(page, ta);
        const beforePicker = await measureDialectField(page);
        assertEndVisible(beforePicker, `${width}px before picker`);

        await toggle.click();
        await picker.waitFor({ state: "visible" });

        // Uncheck entries one by one until the formula fits cleanly without overflow.
        let steps = 0;
        while (steps < 20) {
          const checked = page.locator('.gentufa-dialect-picker input[type="checkbox"]:checked');
          const count = await checked.count();
          if (count <= 1) break;
          await checked.first().click();
          steps += 1;
          const state = await measureDialectField(page);
          assertAligned(state, `${width}px picker uncheck step ${steps}`);
          if (state.taScrollWidth <= state.taClientWidth) {
            assertAtStart(state, `${width}px picker shortened to fit`);
            break;
          }
        }
        assert.ok(steps > 0, `${width}px picker unchecked at least one dialect`);

        const shortened = await measureDialectField(page);
        assertAtStart(shortened, `${width}px after shortening via picker`);

        // Re-check dialects so the formula grows long again, then verify End still aligns.
        const unchecked = page.locator('.gentufa-dialect-picker input[type="checkbox"]:not(:checked)');
        const toAdd = Math.min(await unchecked.count(), width === 393 ? 4 : 11);
        for (let i = 0; i < toAdd; i++) {
          await page.locator('.gentufa-dialect-picker input[type="checkbox"]:not(:checked)').first().click();
          const state = await measureDialectField(page);
          assertAligned(state, `${width}px picker re-check step ${i + 1}`);
        }

        await toggle.click();
        await picker.waitFor({ state: "hidden" });
        await moveToEnd(page, ta);
        const regrown = await measureDialectField(page);
        assertEndVisible(regrown, `${width}px after regrowing via picker`);
      } finally {
        await context.close();
      }
    });
  }

  await t.test("arrow keys, mouse selection, paste, and viewport resize keep copy aligned", async () => {
    const { context, page } = await openGentufa(browser, 393, longFormula393);
    try {
      const ta = page.locator(".gentufa-dialect-formula-input");
      await moveToEnd(page, ta);
      const atEnd = await measureDialectField(page);
      assertEndVisible(atEnd, "before resize widen");

      // Widen window so the formula fits: copy must return to start.
      await page.setViewportSize({ width: 1280, height: 844 });
      const widened = await measureDialectField(page);
      assertAtStart(widened, "after resize widen to 1280px");

      // Narrow back to 393px, use arrow keys to walk to the end.
      await page.setViewportSize({ width: 393, height: 844 });
      await ta.click();
      await ta.press("Home");
      for (let i = 0; i < longFormula393.length; i++) {
        await ta.press("ArrowRight");
      }
      const afterArrows = await measureDialectField(page);
      assertEndVisible(afterArrows, "after ArrowRight to end");

      // Mouse drag selection back toward the left edge scrolls the field left.
      const taBox = await ta.boundingBox();
      await page.mouse.move(taBox.x + taBox.width - 6, taBox.y + taBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(taBox.x - 40, taBox.y + taBox.height / 2, { steps: 10 });
      await page.mouse.up();
      const afterDrag = await measureDialectField(page);
      assertAligned(afterDrag, "after mouse selection drag");

      // Replace with pasted text and verify End aligns.
      await ta.click();
      await ta.press("Control+a");
      await page.keyboard.insertText(longFormula393 + " ce-ki-tau-pasted");
      await moveToEnd(page, ta);
      const afterPaste = await measureDialectField(page);
      assertEndVisible(afterPaste, "after paste and End");
    } finally {
      await context.close();
    }
  });

  await t.test("inset hit-testing, selection, cursor, and accessible name", async (insetTests) => {
    const { context, page } = await openGentufa(browser, 393, "(jboponei cbm)");
    insetTests.after(() => context.close());

    const ta = page.locator(".gentufa-dialect-formula-input");
    const geometry = await page.evaluate(() => {
      const wrap = document.querySelector(".gentufa-dialect-formula-wrap");
      const taEl = document.querySelector(".gentufa-dialect-formula-input");
      const pre = document.querySelector(".gentufa-dialect-formula-highlight");
      const wrapRect = wrap.getBoundingClientRect();
      const taRect = taEl.getBoundingClientRect();
      const csWrap = getComputedStyle(wrap);
      const csTa = getComputedStyle(taEl);
      const taBorderLeft = parseFloat(csTa.borderLeftWidth);
      const taBorderRight = parseFloat(csTa.borderRightWidth);
      const textOriginLeft = taRect.left + taBorderLeft + parseFloat(csTa.paddingLeft);
      const textOriginRight = taRect.right - taBorderRight - parseFloat(csTa.paddingRight);
      const outerInnerLeft = parseFloat(csWrap.borderLeftWidth) > 0
        ? wrapRect.left + parseFloat(csWrap.borderLeftWidth)
        : taRect.left + taBorderLeft;
      const outerInnerRight = parseFloat(csWrap.borderRightWidth) > 0
        ? wrapRect.right - parseFloat(csWrap.borderRightWidth)
        : taRect.right - taBorderRight;
      const leftPadX = taBorderLeft > 1
        ? taRect.left + taBorderLeft / 2
        : (outerInnerLeft + textOriginLeft) / 2;
      const rightPadX = taBorderRight > 1
        ? taRect.right - taBorderRight / 2
        : (textOriginRight + outerInnerRight) / 2;
      const midY = wrapRect.top + wrapRect.height / 2;
      const hitLeft = document.elementFromPoint(leftPadX, midY);
      const hitRight = document.elementFromPoint(rightPadX, midY);
      const spans = Array.from(pre.querySelectorAll("span"));
      const tokenSpan = spans.find((span) => span.textContent === "jboponei");
      const cbmSpan = spans.find((span) => span.textContent === "cbm");
      const tokenNode = tokenSpan.firstChild;
      const midRange = document.createRange();
      midRange.setStart(tokenNode, 4);
      midRange.setEnd(tokenNode, 5);
      const startRange = document.createRange();
      startRange.setStart(tokenNode, 0);
      startRange.setEnd(tokenNode, 1);
      const endRange = document.createRange();
      endRange.setStart(tokenNode, 7);
      endRange.setEnd(tokenNode, 8);
      const dragIntoJboRange = document.createRange();
      dragIntoJboRange.setStart(tokenNode, 5);
      dragIntoJboRange.setEnd(tokenNode, 6);
      const dragIntoCbmRange = document.createRange();
      dragIntoCbmRange.setStart(cbmSpan.firstChild, 0);
      dragIntoCbmRange.setEnd(cbmSpan.firstChild, 1);
      return {
        cursor: csTa.cursor,
        leftHitsTextarea: hitLeft === taEl,
        rightHitsTextarea: hitRight === taEl,
        leftPadX,
        rightPadX,
        midY,
        midCharRect: midRange.getBoundingClientRect().toJSON(),
        wordStartRect: startRange.getBoundingClientRect().toJSON(),
        wordEndRect: endRange.getBoundingClientRect().toJSON(),
        dragIntoJboX: dragIntoJboRange.getBoundingClientRect().right,
        dragIntoCbmX: dragIntoCbmRange.getBoundingClientRect().left,
      };
    });

    const readSelection = () => page.evaluate(() => {
      const taEl = document.querySelector(".gentufa-dialect-formula-input");
      const sel = window.getSelection();
      const selected = taEl.value.slice(taEl.selectionStart, taEl.selectionEnd);
      const rawWinSel = sel ? sel.toString() : "";
      const outsideSel = document.activeElement === taEl && rawWinSel === selected ? "" : rawWinSel;
      return {
        focused: document.activeElement === taEl,
        start: taEl.selectionStart,
        end: taEl.selectionEnd,
        selected,
        outsideSel,
      };
    });
    const blurField = () => page.evaluate(() => {
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      window.getSelection()?.removeAllRanges();
    });

    await insetTests.test("unfocused single-click on left inset focuses textarea at start", async () => {
      await blurField();
      await page.mouse.click(geometry.leftPadX, geometry.midY);
      await painted(page);
      const row = await readSelection();
      assert.equal(row.focused, true, "unfocused left inset click focuses textarea");
      assert.equal(row.start, 0, "selectionStart == 0");
      assert.equal(row.end, 0, "selectionEnd == 0");
      assert.equal(geometry.leftHitsTextarea, true, "left inset hits the textarea directly");
    });

    await insetTests.test("focused caret or selection single-click on left inset moves caret to start", async () => {
      await ta.evaluate((el) => { el.focus(); el.setSelectionRange(5, 5); });
      await page.mouse.click(geometry.leftPadX, geometry.midY);
      await painted(page);
      const fromCaret = await readSelection();
      assert.equal(fromCaret.focused, true, "caret=5 left inset click keeps focus");
      assert.equal(fromCaret.start, 0, "caret=5 selectionStart == 0");
      assert.equal(fromCaret.end, 0, "caret=5 selectionEnd == 0");

      await ta.evaluate((el) => { el.focus(); el.setSelectionRange(1, 9); });
      await page.mouse.click(geometry.leftPadX, geometry.midY);
      await painted(page);
      const fromSelection = await readSelection();
      assert.equal(fromSelection.focused, true, "selected text left inset click keeps focus");
      assert.equal(fromSelection.start, 0, "selected text selectionStart == 0");
      assert.equal(fromSelection.end, 0, "selected text selectionEnd == 0");
    });

    await insetTests.test("focused caret single-click on right inset moves caret to end", async () => {
      await ta.evaluate((el) => { el.focus(); el.setSelectionRange(2, 2); });
      await page.mouse.click(geometry.rightPadX, geometry.midY);
      await painted(page);
      const row = await readSelection();
      assert.equal(row.focused, true, "caret=2 right inset click keeps focus");
      assert.equal(row.start, 14, "selectionStart == 14");
      assert.equal(row.end, 14, "selectionEnd == 14");
      assert.equal(geometry.rightHitsTextarea, true, "right inset hits the textarea directly");
    });

    await insetTests.test("unfocused double-click on left and right insets selects adjacent token", async () => {
      await blurField();
      await page.mouse.dblclick(geometry.leftPadX, geometry.midY);
      await painted(page);
      const left = await readSelection();
      assert.equal(left.focused, true, "left inset double-click focuses textarea");
      assert.ok(left.end > left.start, `left inset double-click selects adjacent token (${left.start}..${left.end})`);
      assert.equal(left.outsideSel, "", `left inset double-click leaves no outside selection (${JSON.stringify(left.outsideSel)})`);

      await blurField();
      await page.mouse.dblclick(geometry.rightPadX, geometry.midY);
      await painted(page);
      const right = await readSelection();
      assert.equal(right.focused, true, "right inset double-click focuses textarea");
      assert.ok(right.end > right.start, `right inset double-click selects adjacent token (${right.start}..${right.end})`);
      assert.equal(right.outsideSel, "", `right inset double-click leaves no outside selection (${JSON.stringify(right.outsideSel)})`);
    });

    await insetTests.test("unfocused drag from left and right insets selects prefix and suffix", async () => {
      await blurField();
      await page.mouse.move(geometry.leftPadX, geometry.midY);
      await page.mouse.down();
      await page.mouse.move(geometry.dragIntoJboX, geometry.midY, { steps: 6 });
      await page.mouse.up();
      await painted(page);
      const left = await readSelection();
      assert.equal(left.focused, true, "left inset drag focuses textarea");
      assert.equal(left.start, 0, "left inset drag selects formula prefix from 0");
      assert.ok(left.end - left.start >= 4, `left inset drag selects >= 4 chars (got ${JSON.stringify(left.selected)})`);
      assert.equal(left.outsideSel, "", `left inset drag leaves no outside selection (${JSON.stringify(left.outsideSel)})`);

      await blurField();
      await page.mouse.move(geometry.rightPadX, geometry.midY);
      await page.mouse.down();
      await page.mouse.move(geometry.dragIntoCbmX, geometry.midY, { steps: 6 });
      await page.mouse.up();
      await painted(page);
      const right = await readSelection();
      assert.equal(right.focused, true, "right inset drag focuses textarea");
      assert.equal(right.end, 14, "right inset drag selects formula suffix to 14");
      assert.ok(right.end - right.start >= 4, `right inset drag selects >= 4 chars (got ${JSON.stringify(right.selected)})`);
      assert.equal(right.outsideSel, "", `right inset drag leaves no outside selection (${JSON.stringify(right.outsideSel)})`);
    });

    await insetTests.test("click, double-click, and drag inside word, cursor, and accessible role", async () => {
      const byRole = page.getByRole("textbox", { name: "Dialect formula", exact: true });
      assert.equal(await byRole.count(), 1, "textbox keeps exact accessible name 'Dialect formula'");
      assert.equal(
        await byRole.evaluate((el) => el.classList.contains("gentufa-dialect-formula-input")),
        true,
        "accessible textbox resolves to the dialect formula textarea",
      );

      const clickX = geometry.midCharRect.left + geometry.midCharRect.width / 2;
      await page.mouse.click(clickX, geometry.midY);
      await painted(page);
      const afterTextClick = await readSelection();
      assert.equal(afterTextClick.focused, true, "click inside text keeps focus");
      assert.equal(afterTextClick.start, afterTextClick.end, "single click leaves a collapsed caret");
      assert.ok(
        afterTextClick.start >= 3 && afterTextClick.start <= 7,
        `click inside 'jboponei' placed caret inside word (got ${afterTextClick.start})`,
      );

      await page.mouse.dblclick(clickX, geometry.midY);
      await painted(page);
      const afterDoubleClick = await readSelection();
      assert.equal(
        afterDoubleClick.selected,
        "jboponei",
        `double-click selects word (got ${JSON.stringify(afterDoubleClick.selected)})`,
      );

      await page.mouse.move(geometry.wordStartRect.left + 1, geometry.midY);
      await page.mouse.down();
      await page.mouse.move(geometry.wordEndRect.right - 1, geometry.midY, { steps: 6 });
      await page.mouse.up();
      await painted(page);
      const afterDragSelect = await readSelection();
      assert.ok(
        afterDragSelect.selected.length >= 4 && "jboponei".includes(afterDragSelect.selected),
        `drag inside text selects characters (got ${JSON.stringify(afterDragSelect.selected)})`,
      );

      assert.equal(geometry.cursor, "text", "textarea shows text cursor over the inset");
    });
  });
});
