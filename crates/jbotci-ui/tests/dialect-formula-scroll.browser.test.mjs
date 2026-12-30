// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Set JBOTCI_TEST_BROWSER to "chromium" or "webkit".
// Set JBOTCI_HEADED=1 with a display to test headed Chromium (classic scrollbars and 110% zoom).
// Set JBOTCI_PLAYWRIGHT_MODULE if playwright-core is installed outside node_modules.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { inflateSync } from "node:zlib";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const headed = process.env.JBOTCI_HEADED === "1";
const storageKey = "jbotci.dialect-settings.v1";

const longFormula393 = "(jboponei ce-ki-tau ce-ki-tau-jau ce-ki-tau-bui ce-ki-tau-dai)";
const longFormula1280 = "(" + Array.from(
  { length: 14 },
  (_, index) => `jboponei ce-ki-tau-${String(index + 1).padStart(2, "0")}`,
).join(" ") + ")";
const shortFormula = "(jboponei)";
const zoomFormula = "(cbm case-insensitive ce-ki-tau ce-ki-tau-jau ce-ki-tau-joi ce-ki-tau-jei jbopone";
const wsParts = ["cbm", "case-insensitive", "ce-ki-tau", "jbopone"];

const pickerDialects1280 = Array.from({ length: 12 }, (_, index) => ({
  name: `long-custom-dialect-${String(index + 1).padStart(2, "0")}`,
  definition: "(cbm)",
  "show-in-gentufa": true,
}));
const pickerFormula393 = "(cbm case-insensitive jboponei ce-ki-tau ce-ki-tau-jau ce-ki-tau-joi ce-ki-tau-jei)";
const pickerFormula1280 = `(${pickerDialects1280.map((row) => row.name).join(" ")})`;

async function launch(t, extraArgs = []) {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[engine].launch({
    headless: !headed,
    ...(extraArgs.length > 0 ? { args: extraArgs } : {}),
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

async function openGentufa(browser, width, dialect, { seed = null, deviceScaleFactor = 1 } = {}) {
  const context = await browser.newContext({
    viewport: { width, height: 844 },
    deviceScaleFactor,
  });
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

async function openSettings(browser, width = 1000, deviceScaleFactor = 1, height = 1200) {
  const context = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor,
  });
  const page = await context.newPage();
  const target = new URL("settings", baseUrl.endsWith("/") ? baseUrl : baseUrl + "/");
  await page.goto(target.href);
  await page.waitForSelector(".settings-dialect-definition", { timeout: 120_000 });
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await painted(page);
  return { context, page };
}

function decodePng(buffer) {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  assert.ok(buffer.subarray(0, 8).equals(signature), "valid PNG signature");
  let offset = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  const idat = [];
  while (offset < buffer.length) {
    const length = buffer.readUInt32BE(offset);
    const type = buffer.toString("ascii", offset + 4, offset + 8);
    const data = buffer.subarray(offset + 8, offset + 8 + length);
    if (type === "IHDR") {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
    } else if (type === "IDAT") {
      idat.push(data);
    } else if (type === "IEND") {
      break;
    }
    offset += 12 + length;
  }
  assert.equal(bitDepth, 8, `expected 8-bit PNG (got ${bitDepth})`);
  const channels = colorType === 6 ? 4 : colorType === 2 ? 3 : 0;
  assert.ok(channels > 0, `expected RGB/RGBA PNG (colorType=${colorType})`);
  const raw = inflateSync(Buffer.concat(idat));
  const stride = width * channels;
  const pixels = Buffer.alloc(height * stride);
  const paeth = (a, b, c) => {
    const p = a + b - c;
    const pa = Math.abs(p - a);
    const pb = Math.abs(p - b);
    const pc = Math.abs(p - c);
    return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
  };
  let src = 0;
  for (let y = 0; y < height; y++) {
    const filter = raw[src++];
    const rowStart = y * stride;
    for (let x = 0; x < stride; x++) {
      const value = raw[src++];
      const left = x >= channels ? pixels[rowStart + x - channels] : 0;
      const up = y > 0 ? pixels[rowStart - stride + x] : 0;
      const upLeft = y > 0 && x >= channels ? pixels[rowStart - stride + x - channels] : 0;
      let decoded = value;
      if (filter === 1) decoded = (value + left) & 0xff;
      else if (filter === 2) decoded = (value + up) & 0xff;
      else if (filter === 3) decoded = (value + ((left + up) >> 1)) & 0xff;
      else if (filter === 4) decoded = (value + paeth(left, up, upLeft)) & 0xff;
      pixels[rowStart + x] = decoded;
    }
  }
  return { width, height, channels, pixels };
}

function measureInkedBounds(png, { marginLeft = 3, marginRight = 3, marginTop = 3, marginBottom = 3 } = {}) {
  let minX = png.width;
  let maxX = -1;
  let minY = png.height;
  let maxY = -1;
  let count = 0;
  const xEnd = Math.max(marginLeft, png.width - marginRight);
  const yEnd = Math.max(marginTop, png.height - marginBottom);
  for (let y = marginTop; y < yEnd; y++) {
    for (let x = marginLeft; x < xEnd; x++) {
      const idx = (y * png.width + x) * png.channels;
      const lum = (png.pixels[idx] + png.pixels[idx + 1] + png.pixels[idx + 2]) / 3;
      if (lum < 200) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
        count += 1;
      }
    }
  }
  return { width: png.width, height: png.height, minX, maxX, minY, maxY, count };
}

function measureInkDiff(copyPng, nativePng, margins, radius) {
  const xEnd = Math.max(margins.marginLeft, Math.min(copyPng.width, nativePng.width) - margins.marginRight);
  const yEnd = Math.max(margins.marginTop, Math.min(copyPng.height, nativePng.height) - margins.marginBottom);
  const isDark = (png, x, y) => {
    const idx = (y * png.width + x) * png.channels;
    return (png.pixels[idx] + png.pixels[idx + 1] + png.pixels[idx + 2]) / 3 < 200;
  };
  const hasNearDark = (png, cx, cy) => {
    const x0 = Math.max(margins.marginLeft, cx - radius);
    const x1 = Math.min(xEnd - 1, cx + radius);
    const y0 = Math.max(margins.marginTop, cy - radius);
    const y1 = Math.min(yEnd - 1, cy + radius);
    for (let y = y0; y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        if (isDark(png, x, y)) return true;
      }
    }
    return false;
  };
  let copyUnmatched = 0;
  let nativeUnmatched = 0;
  for (let y = margins.marginTop; y < yEnd; y++) {
    for (let x = margins.marginLeft; x < xEnd; x++) {
      if (isDark(copyPng, x, y) && !hasNearDark(nativePng, x, y)) copyUnmatched += 1;
      if (isDark(nativePng, x, y) && !hasNearDark(copyPng, x, y)) nativeUnmatched += 1;
    }
  }
  return { copyUnmatched, nativeUnmatched };
}

// Compare what the reader sees in the colored copy against the same field with
// its native textarea text made visible, ignoring borders, resize grip, and scrollbars.
async function assertCopyMatchesNativePixels(page, wrapSelector, label, { expectScrollbarMargin = false } = {}) {
  await painted(page);
  const scale = await page.evaluate(() => window.devicePixelRatio || 1);
  const scrollbarCss = expectScrollbarMargin
    ? await page.evaluate((sel) => {
        const el = document.querySelector(sel);
        const ta = el.querySelector("textarea");
        const wrapBar = Math.max(0, el.offsetWidth - el.clientWidth - 2);
        const taBar = ta ? Math.max(0, ta.offsetWidth - ta.clientWidth - 2) : 0;
        return Math.max(wrapBar, taBar);
      }, wrapSelector)
    : 0;
  const margins = {
    marginLeft: Math.ceil(2 * scale),
    marginRight: Math.ceil((2 + scrollbarCss) * scale),
    marginTop: Math.ceil(2 * scale),
    marginBottom: Math.ceil(2 * scale),
  };

  const wrap = page.locator(wrapSelector);
  const styleId = "__jbotci-native-compare-style";
  const applyMode = (mode) => page.evaluate(({ sel, id, mode }) => {
    let style = document.getElementById(id);
    if (!style) {
      style = document.createElement("style");
      style.id = id;
      document.head.appendChild(style);
    }
    if (mode === "copy") {
      style.textContent = `
        ${sel} { background: #ffffff !important; border-color: #ffffff !important; box-shadow: none !important; resize: none !important; }
        ${sel} pre, ${sel} pre span { color: #000000 !important; opacity: 1 !important; }
        ${sel} textarea { border-color: #ffffff !important; color: transparent !important; -webkit-text-fill-color: transparent !important; caret-color: transparent !important; resize: none !important; }
      `;
    } else if (mode === "native") {
      style.textContent = `
        ${sel} { background: #ffffff !important; border-color: #ffffff !important; box-shadow: none !important; resize: none !important; }
        ${sel} pre, ${sel} pre span { opacity: 0 !important; }
        ${sel} textarea { border-color: #ffffff !important; color: #000000 !important; -webkit-text-fill-color: #000000 !important; caret-color: transparent !important; resize: none !important; }
      `;
    } else {
      style.remove();
    }
  }, { sel: wrapSelector, id: styleId, mode });

  try {
    await applyMode("copy");
    await painted(page);
    const copyPng = decodePng(await wrap.screenshot());
    await applyMode("native");
    await painted(page);
    const nativePng = decodePng(await wrap.screenshot());

    const copyBounds = measureInkedBounds(copyPng, margins);
    const nativeBounds = measureInkedBounds(nativePng, margins);
    const tol = Math.ceil(2 * scale);
    const inkDiff = measureInkDiff(copyPng, nativePng, margins, tol);

    assert.ok(copyBounds.count > 0, `${label}: colored copy rendered visible glyphs`);
    assert.ok(nativeBounds.count > 0, `${label}: native textarea rendered visible glyphs`);
    assert.ok(
      Math.abs(copyBounds.maxX - nativeBounds.maxX) <= tol,
      `${label}: rightmost visible glyph matches native text (copy maxX=${copyBounds.maxX} vs native maxX=${nativeBounds.maxX}, tol=${tol})`,
    );
    assert.ok(
      Math.abs(copyBounds.minX - nativeBounds.minX) <= tol,
      `${label}: leftmost visible glyph matches native text (copy minX=${copyBounds.minX} vs native minX=${nativeBounds.minX}, tol=${tol})`,
    );
    assert.ok(
      Math.abs(copyBounds.minY - nativeBounds.minY) <= tol,
      `${label}: top visible glyph matches native text (copy minY=${copyBounds.minY} vs native minY=${nativeBounds.minY}, tol=${tol})`,
    );
    assert.ok(
      Math.abs(copyBounds.maxY - nativeBounds.maxY) <= tol,
      `${label}: bottom visible glyph matches native text (copy maxY=${copyBounds.maxY} vs native maxY=${nativeBounds.maxY}, tol=${tol})`,
    );
    const copyMismatchRatio = inkDiff.copyUnmatched / copyBounds.count;
    const nativeMismatchRatio = inkDiff.nativeUnmatched / nativeBounds.count;
    assert.ok(
      copyMismatchRatio < 0.02 && nativeMismatchRatio < 0.02,
      `${label}: rendered copy pixels match native text (copyUnmatched=${inkDiff.copyUnmatched}/${copyBounds.count}, nativeUnmatched=${inkDiff.nativeUnmatched}/${nativeBounds.count})`,
    );
  } finally {
    await applyMode("clear");
    await painted(page);
  }
}

async function measureDialectField(page) {
  await painted(page);
  return page.evaluate(() => {
    const wrap = document.querySelector(".gentufa-dialect-formula-wrap");
    const viewport = document.querySelector(".gentufa-dialect-formula-viewport");
    const pre = document.querySelector(".gentufa-dialect-formula-highlight");
    const ta = document.querySelector(".gentufa-dialect-formula-input");
    const wrapRect = wrap.getBoundingClientRect();
    const csWrap = getComputedStyle(wrap);
    const clipRect = viewport ? viewport.getBoundingClientRect() : null;
    const innerLeft = clipRect ? clipRect.left : wrapRect.left + parseFloat(csWrap.borderLeftWidth);
    const innerRight = clipRect ? clipRect.right : wrapRect.right - parseFloat(csWrap.borderRightWidth);
    const innerTop = clipRect ? clipRect.top : wrapRect.top + parseFloat(csWrap.borderTopWidth);
    const innerBottom = clipRect ? clipRect.bottom : wrapRect.bottom - parseFloat(csWrap.borderBottomWidth);

    const textNodes = [];
    const walker = document.createTreeWalker(pre, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (node.textContent && node.textContent.length > 0) {
        textNodes.push(node);
      }
    }

    let firstChar = null;
    let lastNonTrailingChar = null;
    if (textNodes.length > 0) {
      const firstNode = textNodes[0];
      const firstRange = document.createRange();
      firstRange.setStart(firstNode, 0);
      firstRange.setEnd(firstNode, 1);
      firstChar = firstRange.getBoundingClientRect().toJSON();

      // Measure the last character of ta.value in pre (skipping any trailing sizer space after '\n').
      let remaining = ta.value.length;
      for (const node of textNodes) {
        const len = node.textContent.length;
        if (remaining <= len && remaining > 0) {
          const lastRange = document.createRange();
          lastRange.setStart(node, remaining - 1);
          lastRange.setEnd(node, remaining);
          lastNonTrailingChar = lastRange.getBoundingClientRect().toJSON();
          break;
        }
        remaining -= len;
      }
    }

    const wrapScrolls = csWrap.overflowX === "auto" || csWrap.overflowX === "scroll";
    return {
      value: ta.value,
      scrollLeft: wrapScrolls ? wrap.scrollLeft : ta.scrollLeft,
      scrollTop: wrapScrolls ? wrap.scrollTop : ta.scrollTop,
      wrapScrollLeft: wrap.scrollLeft,
      wrapScrollTop: wrap.scrollTop,
      taScrollLeft: ta.scrollLeft,
      taScrollTop: ta.scrollTop,
      scrollWidth: Math.max(wrap.scrollWidth, ta.scrollWidth),
      clientWidth: wrap.clientWidth,
      innerLeft,
      innerRight,
      innerTop,
      innerBottom,
      firstChar,
      lastChar: lastNonTrailingChar,
    };
  });
}

function assertEndVisible(state, label) {
  assert.ok(state.scrollLeft > 0, `${label}: scrolled horizontally (scrollLeft=${state.scrollLeft})`);
  assert.ok(state.lastChar, `${label}: last character rect exists`);
  assert.ok(
    state.lastChar.left >= state.innerLeft - 0.5 && state.lastChar.right <= state.innerRight + 0.5,
    `${label}: last letter [${state.lastChar.left.toFixed(1)}, ${state.lastChar.right.toFixed(1)}] visible inside [${state.innerLeft.toFixed(1)}, ${state.innerRight.toFixed(1)}]`,
  );
}

function assertAtStart(state, label) {
  assert.ok(state.scrollLeft <= 1, `${label}: horizontal scroll returned to start (got ${state.scrollLeft})`);
  assert.ok(state.scrollTop <= 1, `${label}: vertical scroll returned to start (got ${state.scrollTop})`);
  assert.ok(state.firstChar, `${label}: first character rect exists`);
  assert.ok(
    state.firstChar.left >= state.innerLeft - 1 && state.firstChar.left <= state.innerLeft + 12,
    `${label}: first letter sits at start of field (${state.firstChar.left.toFixed(1)} vs ${state.innerLeft.toFixed(1)})`,
  );
}

async function moveToEnd(page, ta) {
  await ta.click({ position: { x: 10, y: 15 } });
  await ta.press("Home");
  await ta.press("End");
  await painted(page);
}

test("dialect formula and Settings dialect editor keep colored copy aligned", async (t) => {
  if (!baseUrl) t.skip("JBOTCI_TEST_URL is not set");
  const browser = await launch(t);

  for (const { width, longFormula, pickerFormula, seed } of [
    { width: 393, longFormula: longFormula393, pickerFormula: pickerFormula393, seed: null },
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
    await t.test(`${width}px: End, Home, typing at end, deleting back to short formula`, async () => {
      const { context, page } = await openGentufa(browser, width, longFormula);
      try {
        const ta = page.locator(".gentufa-dialect-formula-input");
        await moveToEnd(page, ta);
        const afterEnd = await measureDialectField(page);
        assertEndVisible(afterEnd, `${width}px End`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `${width}px End`);

        await ta.press("Home");
        const afterHome = await measureDialectField(page);
        assertAtStart(afterHome, `${width}px Home`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `${width}px Home`);

        await ta.press("End");
        const beforeType = await measureDialectField(page);
        await ta.type(" +foo");
        const afterType = await measureDialectField(page);
        assert.ok(afterType.scrollLeft > beforeType.scrollLeft, `${width}px type advanced scrollLeft`);
        assertEndVisible(afterType, `${width}px type at end`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `${width}px type at end`);

        await ta.press("Control+a");
        await ta.press("Backspace");
        await ta.type(shortFormula);
        const afterShort = await measureDialectField(page);
        assertAtStart(afterShort, `${width}px delete to short`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `${width}px delete to short`);
      } finally {
        await context.close();
      }
    });

    await t.test(`${width}px: dialect picker choice keeps copy aligned and resets when shortened`, async () => {
      const { context, page } = await openGentufa(browser, width, pickerFormula, { seed });
      try {
        const ta = page.locator(".gentufa-dialect-formula-input");
        const toggle = page.locator("button.gentufa-dialect-label");
        const picker = page.locator(".gentufa-dialect-picker");

        await moveToEnd(page, ta);
        assertEndVisible(await measureDialectField(page), `${width}px before picker`);

        await toggle.click();
        await picker.waitFor({ state: "visible" });

        let steps = 0;
        while (steps < 20) {
          const checked = page.locator('.gentufa-dialect-picker input[type="checkbox"]:checked');
          if ((await checked.count()) <= 1) break;
          await checked.first().click();
          steps += 1;
          const state = await measureDialectField(page);
          if (state.scrollWidth <= state.clientWidth) {
            assertAtStart(state, `${width}px picker shortened to fit`);
            break;
          }
        }
        assert.ok(steps > 0, `${width}px unchecked at least one dialect`);
        assertAtStart(await measureDialectField(page), `${width}px after shortening via picker`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `${width}px picker shortened`);

        const toAdd = Math.min(
          await page.locator('.gentufa-dialect-picker input[type="checkbox"]:not(:checked)').count(),
          width === 393 ? 6 : 11,
        );
        for (let i = 0; i < toAdd; i++) {
          await page.locator('.gentufa-dialect-picker input[type="checkbox"]:not(:checked)').first().click();
        }
        await toggle.click();
        await picker.waitFor({ state: "hidden" });
        await moveToEnd(page, ta);
        assertEndVisible(await measureDialectField(page), `${width}px regrown via picker`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `${width}px picker regrown`);
      } finally {
        await context.close();
      }
    });
  }

  await t.test("Astra row 1: typing final i and ) at 100% and 110% zoom shows every glyph", async (zoomTest) => {
    for (const dpr of [1, 1.1]) {
      const zoomBrowser = dpr !== 1 && engine === "chromium"
        ? await launch(zoomTest, [`--force-device-scale-factor=${dpr}`])
        : browser;
      const { context, page } = await openGentufa(zoomBrowser, 541, zoomFormula, { deviceScaleFactor: dpr });
      try {
        const ta = page.locator(".gentufa-dialect-formula-input");
        await moveToEnd(page, ta);
        await ta.type("i");
        const afterI = await measureDialectField(page);
        assertEndVisible(afterI, `zoom ${Math.round(dpr * 100)}% after i`);
        await assertCopyMatchesNativePixels(
          page,
          ".gentufa-dialect-formula-wrap",
          `zoom ${Math.round(dpr * 100)}% after i`,
        );

        await ta.type(")");
        const afterParen = await measureDialectField(page);
        assertEndVisible(afterParen, `zoom ${Math.round(dpr * 100)}% after )`);
        await assertCopyMatchesNativePixels(
          page,
          ".gentufa-dialect-formula-wrap",
          `zoom ${Math.round(dpr * 100)}% after )`,
        );
      } finally {
        await context.close();
      }
    }
  });

  await t.test("Astra row 2: single spaces, repeated spaces, and tabs at 393px match native field", async () => {
    for (const [label, sep] of [
      ["single space", " "],
      ["two spaces", "  "],
      ["tab", "\t"],
    ]) {
      const { context, page } = await openGentufa(browser, 393, wsParts.join(sep));
      try {
        const ta = page.locator(".gentufa-dialect-formula-input");
        await moveToEnd(page, ta);
        await ta.type("i");
        const state = await measureDialectField(page);
        assertEndVisible(state, `393px ${label}`);
        await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", `393px ${label}`);
      } finally {
        await context.close();
      }
    }
  });

  await t.test("Astra row 3: multi-line paste, Enter, ArrowUp/ArrowDown, and delete back to one line", async () => {
    const { context, page } = await openGentufa(browser, 393, shortFormula);
    try {
      const ta = page.locator(".gentufa-dialect-formula-input");
      const multiline = wsParts.join("\n");
      // Put multiline text on the clipboard via the main Gentufa textarea and paste with Ctrl+V.
      const mainTa = page.locator("#gentufa-text");
      await mainTa.fill(multiline);
      await mainTa.click();
      await page.keyboard.press("Control+a");
      await page.keyboard.press("Control+c");

      await ta.click({ position: { x: 10, y: 15 } });
      await page.keyboard.press("Control+a");
      await page.keyboard.press("Control+v");
      await ta.type("i");
      await painted(page);

      const onLine4 = await measureDialectField(page);
      assert.ok(onLine4.scrollTop > 20, `multiline paste scrolled vertically (scrollTop=${onLine4.scrollTop})`);
      assert.ok(
        onLine4.lastChar.top >= onLine4.innerTop - 2 && onLine4.lastChar.bottom <= onLine4.innerBottom + 2,
        `line 4 visible inside [${onLine4.innerTop.toFixed(1)}, ${onLine4.innerBottom.toFixed(1)}] (got [${onLine4.lastChar.top.toFixed(1)}, ${onLine4.lastChar.bottom.toFixed(1)}])`,
      );
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "multiline paste + i");

      for (let i = 0; i < 3; i++) await ta.press("ArrowUp");
      const onLine1 = await measureDialectField(page);
      assert.ok(onLine1.scrollTop <= 2, `ArrowUp returned to line 1 (scrollTop=${onLine1.scrollTop})`);
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "multiline ArrowUp to line 1");

      for (let i = 0; i < 3; i++) await ta.press("ArrowDown");
      const backToLine4 = await measureDialectField(page);
      assert.ok(backToLine4.scrollTop > 20, `ArrowDown returned to line 4 (scrollTop=${backToLine4.scrollTop})`);
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "multiline ArrowDown to line 4");

      await ta.press("End");
      await ta.press("Enter");
      await ta.type("cbm");
      const afterEnter = await measureDialectField(page);
      assert.ok(afterEnter.scrollTop > backToLine4.scrollTop, "Enter + typing scrolled to line 5");
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "multiline Enter + cbm");

      await ta.press("Control+a");
      await ta.press("Backspace");
      await ta.type(shortFormula);
      const backToOne = await measureDialectField(page);
      assertAtStart(backToOne, "deleted back to one short line");
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "deleted back to one line");
    } finally {
      await context.close();
    }
  });

  await t.test("Astra row 4: arrow keys, drag past edge, resize, paste, and undo stay aligned", async () => {
    const { context, page } = await openGentufa(browser, 393, longFormula393);
    try {
      const ta = page.locator(".gentufa-dialect-formula-input");
      await moveToEnd(page, ta);
      assertEndVisible(await measureDialectField(page), "before resize widen");

      await page.setViewportSize({ width: 1280, height: 844 });
      assertAtStart(await measureDialectField(page), "after resize widen to 1280px");

      await page.setViewportSize({ width: 393, height: 844 });
      await ta.click({ position: { x: 10, y: 15 } });
      await ta.press("Home");
      for (let i = 0; i < longFormula393.length; i++) await ta.press("ArrowRight");
      assertEndVisible(await measureDialectField(page), "after ArrowRight to end");
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "after ArrowRight");

      // Drag past the right edge starting from the start.
      await ta.press("Home");
      await painted(page);
      const box = await page.locator(".gentufa-dialect-formula-wrap").boundingBox();
      await page.mouse.move(box.x + 20, box.y + box.height / 2);
      await page.mouse.down();
      for (let i = 1; i <= 15; i++) {
        await page.mouse.move(box.x + 20 + i * 22, box.y + box.height / 2);
        await new Promise((resolve) => setTimeout(resolve, 60));
      }
      await page.mouse.up();
      await painted(page);
      const afterDrag = await measureDialectField(page);
      assert.ok(afterDrag.scrollLeft > 0, `drag past right edge scrolled field (scrollLeft=${afterDrag.scrollLeft})`);
      await assertCopyMatchesNativePixels(page, ".gentufa-dialect-formula-wrap", "after drag past right edge");

      // Undo check after typing.
      await moveToEnd(page, ta);
      const beforeUndoType = await ta.inputValue();
      await ta.type("z");
      await painted(page);
      assert.equal(await ta.inputValue(), beforeUndoType + "z", "typed character recorded");
      await page.keyboard.press("Control+z");
      await painted(page);
      assert.equal(await ta.inputValue(), beforeUndoType, "undo restored previous formula");
    } finally {
      await context.close();
    }
  });

  await t.test("Carbon M1-R2: inset hit-testing, selection, cursor, and accessible name", async (insetTests) => {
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
      const outerInnerLeft = wrapRect.left + parseFloat(csWrap.borderLeftWidth);
      const outerInnerRight = wrapRect.right - parseFloat(csWrap.borderRightWidth);
      const leftPadX = (outerInnerLeft + textOriginLeft) / 2;
      const rightPadX = (textOriginRight + outerInnerRight) / 2;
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
      assert.equal(afterDoubleClick.selected, "jboponei", `double-click selects word (got ${JSON.stringify(afterDoubleClick.selected)})`);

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

  await t.test("Settings dialect editor (#1541): custom and built-in vertical scroll, line wrapping, resize, readonly, and undo", async () => {
    const { context, page } = await openSettings(browser, 1000, 1);
    try {
      // Built-in dialect: readonly, accessible name, colors, vertical scroll when constrained.
      const builtinByRole = page.getByRole("textbox", { name: "Builtin dialect definition", exact: true });
      assert.equal(await builtinByRole.count(), 1, "builtin dialect textbox keeps accessible name");
      await page.locator("button.settings-dialect-list-item", { hasText: "ce-ki-tau" }).first().click();
      await painted(page);
      const builtinMeta = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const ta = document.querySelector('textarea[aria-label="Builtin dialect definition"]');
        const pre = document.querySelector(".settings-dialect-definition-highlight");
        return {
          readonly: ta.readOnly,
          hasColoredTokens: pre.querySelectorAll("span.dialect-token-paren, span.dialect-token-operator").length > 0,
          resizable: getComputedStyle(wrap).resize === "vertical" || getComputedStyle(ta).resize === "vertical",
        };
      });
      assert.equal(builtinMeta.readonly, true, "builtin dialect textarea stays readonly");
      assert.equal(builtinMeta.hasColoredTokens, true, "builtin dialect keeps colored tokens");
      assert.equal(builtinMeta.resizable, true, "builtin dialect editor keeps vertical resize");

      // Constrain the editor box so the built-in definition wraps onto multiple lines and scrolls vertically.
      await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const ta = document.querySelector('textarea[aria-label="Builtin dialect definition"]');
        wrap.style.width = "16rem";
        wrap.style.minHeight = "2.2rem";
        wrap.style.height = "2.2rem";
        ta.style.minHeight = "0";
        if (getComputedStyle(wrap).overflowY === "auto" || getComputedStyle(wrap).overflowY === "scroll") {
          wrap.scrollTop = wrap.scrollHeight;
        } else {
          ta.scrollTop = ta.scrollHeight;
        }
      });
      await painted(page);
      const builtinScrolled = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const ta = document.querySelector('textarea[aria-label="Builtin dialect definition"]');
        const pre = document.querySelector(".settings-dialect-definition-highlight");
        const wrapScrolls = getComputedStyle(wrap).overflowY === "auto" || getComputedStyle(wrap).overflowY === "scroll";
        return {
          scrollTop: wrapScrolls ? wrap.scrollTop : ta.scrollTop,
          taW: +ta.getBoundingClientRect().width.toFixed(1),
          preW: +pre.getBoundingClientRect().width.toFixed(1),
        };
      });
      assert.ok(builtinScrolled.scrollTop > 0, `builtin dialect scrolled (${builtinScrolled.scrollTop})`);
      assert.equal(builtinScrolled.taW, builtinScrolled.preW, "builtin pre and textarea share exact width");
      await assertCopyMatchesNativePixels(page, ".settings-dialect-definition-wrap", "Settings builtin scrolled", {
        expectScrollbarMargin: true,
      });
      await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        wrap.style.width = "";
        wrap.style.minHeight = "";
        wrap.style.height = "";
      });

      // Custom dialect: 30 lines + long wrapping lines, vertical scroll, line-break equality, undo, resize handle.
      await page.getByRole("button", { name: "Add dialect", exact: true }).click();
      const customByRole = page.getByRole("textbox", { name: "Dialect definition", exact: true });
      await customByRole.waitFor();
      assert.equal(await customByRole.count(), 1, "custom dialect textbox keeps accessible name");

      const longLines = [
        "(",
        ...Array.from(
          { length: 24 },
          (_, i) => `  +feature-alpha-${i} +feature-beta-${i} +feature-gamma-${i} +feature-delta-${i}`,
        ),
        "  (jboponei)",
        ")",
      ].join("\n");
      await customByRole.fill(longLines);
      await painted(page);

      // Scroll to bottom by moving cursor to end and typing a new line.
      await customByRole.click({ position: { x: 10, y: 15 } });
      await customByRole.press("Control+End");
      await customByRole.press("Enter");
      await customByRole.type("+tail-line");
      await painted(page);

      const customState = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const ta = document.querySelector('textarea[aria-label="Dialect definition"]');
        const pre = document.querySelector(".settings-dialect-definition-highlight");
        const taRect = ta.getBoundingClientRect();
        const preRect = pre.getBoundingClientRect();
        return {
          wrapScrollTop: wrap.scrollTop,
          taScrollTop: ta.scrollTop,
          taW: +taRect.width.toFixed(1),
          preW: +preRect.width.toFixed(1),
          taH: +taRect.height.toFixed(1),
          preH: +preRect.height.toFixed(1),
          hasFeatureColor: pre.querySelectorAll("span.dialect-token-feature").length > 0,
          resize: getComputedStyle(wrap).resize,
        };
      });
      assert.ok(customState.wrapScrollTop > 100, `custom dialect wrapper scrolled vertically (${customState.wrapScrollTop})`);
      assert.equal(customState.taScrollTop, 0, "custom textarea does not scroll internally");
      assert.ok(Math.abs(customState.taW - customState.preW) <= 0.5, `custom pre/textarea widths match (${customState.preW} vs ${customState.taW})`);
      assert.ok(Math.abs(customState.taH - customState.preH) <= 1, `custom pre/textarea heights match (${customState.preH} vs ${customState.taH})`);
      assert.equal(customState.hasFeatureColor, true, "custom dialect preserves syntax colors");
      assert.equal(customState.resize, "vertical", "custom dialect wrapper supports vertical resize");
      await assertCopyMatchesNativePixels(page, ".settings-dialect-definition-wrap", "Settings custom scrolled bottom", {
        expectScrollbarMargin: true,
      });

      // Undo check on custom dialect. Move the caret first so engines that
      // coalesce uninterrupted typing runs start a fresh undo step for "x".
      await customByRole.press("ArrowLeft");
      await customByRole.press("ArrowRight");
      const beforeUndo = await customByRole.inputValue();
      await customByRole.type("x");
      await painted(page);
      assert.equal(await customByRole.inputValue(), beforeUndo + "x");
      await page.keyboard.press("Control+z");
      await painted(page);
      assert.equal(await customByRole.inputValue(), beforeUndo, "Settings undo restored previous text");

      // Corner resize check on .settings-dialect-definition-wrap.
      // Playwright's Linux WebKit build does not trigger CSS resize handles on
      // synthetic mouse drags (even on a plain textarea), so drag in Chromium
      // and verify the resize property and height growth layout in WebKit.
      await page.locator(".settings-dialect-definition-wrap").scrollIntoViewIfNeeded();
      await painted(page);
      const beforeResize = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const val = document.querySelector(".settings-dialect-validation");
        return {
          wrapRect: wrap.getBoundingClientRect().toJSON(),
          valRect: val.getBoundingClientRect().toJSON(),
        };
      });
      if (engine === "chromium") {
        await page.mouse.move(beforeResize.wrapRect.right - 5, beforeResize.wrapRect.bottom - 5);
        await page.mouse.down();
        await page.mouse.move(beforeResize.wrapRect.right - 5, beforeResize.wrapRect.bottom + 80, { steps: 10 });
        await page.mouse.up();
      } else {
        await page.evaluate((targetH) => {
          document.querySelector(".settings-dialect-definition-wrap").style.height = `${targetH}px`;
        }, Math.round(beforeResize.wrapRect.height + 80));
      }
      await painted(page);
      const afterResize = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const val = document.querySelector(".settings-dialect-validation");
        return {
          wrapRect: wrap.getBoundingClientRect().toJSON(),
          valRect: val.getBoundingClientRect().toJSON(),
        };
      });
      assert.ok(
        afterResize.wrapRect.height > beforeResize.wrapRect.height + 40,
        `resizing corner grew Settings field (${beforeResize.wrapRect.height.toFixed(1)} -> ${afterResize.wrapRect.height.toFixed(1)})`,
      );
      assert.ok(
        afterResize.valRect.top >= afterResize.wrapRect.bottom - 1,
        `validation text stays below resized field (${afterResize.valRect.top.toFixed(1)} vs ${afterResize.wrapRect.bottom.toFixed(1)})`,
      );
      await assertCopyMatchesNativePixels(page, ".settings-dialect-definition-wrap", "Settings custom after resize", {
        expectScrollbarMargin: true,
      });
    } finally {
      await context.close();
    }
  });
});
