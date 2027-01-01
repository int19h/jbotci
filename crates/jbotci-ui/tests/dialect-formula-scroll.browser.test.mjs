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

function measureInkedBounds(png, {
  marginLeft = 3,
  marginRight = 3,
  marginTop = 3,
  marginBottom = 3,
  skipBottomRight = 0,
} = {}) {
  let minX = png.width;
  let maxX = -1;
  let minY = png.height;
  let maxY = -1;
  let count = 0;
  const xEnd = Math.max(marginLeft, png.width - marginRight);
  const yEnd = Math.max(marginTop, png.height - marginBottom);
  const cornerX = xEnd - skipBottomRight;
  const cornerY = yEnd - skipBottomRight;
  for (let y = marginTop; y < yEnd; y++) {
    for (let x = marginLeft; x < xEnd; x++) {
      if (skipBottomRight > 0 && x >= cornerX && y >= cornerY) continue;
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
  const skipBottomRight = margins.skipBottomRight || 0;
  const cornerX = xEnd - skipBottomRight;
  const cornerY = yEnd - skipBottomRight;
  const isCorner = (x, y) => skipBottomRight > 0 && x >= cornerX && y >= cornerY;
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
        if (isCorner(x, y)) continue;
        if (isDark(png, x, y)) return true;
      }
    }
    return false;
  };
  let copyUnmatched = 0;
  let nativeUnmatched = 0;
  for (let y = margins.marginTop; y < yEnd; y++) {
    for (let x = margins.marginLeft; x < xEnd; x++) {
      if (isCorner(x, y)) continue;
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
    skipBottomRight: expectScrollbarMargin ? Math.ceil(16 * scale) : 0,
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
    // Never toggle `resize` on the textarea here: in Firefox, changing `resize`
    // reconstructs Gecko's text-control frame and clears its native undo stack.
    if (mode === "copy") {
      style.textContent = `
        ${sel} { background: #ffffff !important; border-color: #ffffff !important; box-shadow: none !important; }
        ${sel} pre, ${sel} pre span { background: transparent !important; border-color: transparent !important; color: #000000 !important; opacity: 1 !important; }
        ${sel} textarea { background: transparent !important; border-color: #ffffff !important; color: transparent !important; -webkit-text-fill-color: transparent !important; caret-color: transparent !important; }
        ${sel} textarea::selection { background: transparent !important; color: transparent !important; -webkit-text-fill-color: transparent !important; }
      `;
    } else if (mode === "native") {
      style.textContent = `
        ${sel} { background: #ffffff !important; border-color: #ffffff !important; box-shadow: none !important; }
        ${sel} pre, ${sel} pre span { opacity: 0 !important; }
        ${sel} textarea { background: transparent !important; border-color: #ffffff !important; color: #000000 !important; -webkit-text-fill-color: #000000 !important; caret-color: transparent !important; }
        ${sel} textarea::selection { background: transparent !important; color: #000000 !important; -webkit-text-fill-color: #000000 !important; }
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
      scrollWidth: wrapScrolls ? wrap.scrollWidth : ta.scrollWidth,
      clientWidth: wrapScrolls ? wrap.clientWidth : ta.clientWidth,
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

function assertAtStart(state, label, { allowPaddingScroll = false } = {}) {
  const maxLeft = allowPaddingScroll ? 9 : 1;
  assert.ok(state.scrollLeft <= maxLeft, `${label}: horizontal scroll returned to start (got ${state.scrollLeft}, max ${maxLeft})`);
  assert.ok(state.scrollTop <= 1, `${label}: vertical scroll returned to start (got ${state.scrollTop})`);
  assert.ok(state.firstChar, `${label}: first character rect exists`);
  assert.ok(
    state.firstChar.left >= state.innerLeft - 1 && state.firstChar.left <= state.innerLeft + 12,
    `${label}: first letter sits at start of field (${state.firstChar.left.toFixed(1)} vs ${state.innerLeft.toFixed(1)})`,
  );
}

async function moveToEnd(page, ta) {
  await ta.evaluate((element) => { delete element.__testEndPosition; });
  await ta.click({ position: { x: 10, y: 15 } });
  await ta.press("Home");
  await ta.press("End");
  await page.waitForFunction(() => {
    const ta = document.querySelector(".gentufa-dialect-formula-input");
    const wrap = document.querySelector(".gentufa-dialect-formula-wrap");
    const viewport = document.querySelector(".gentufa-dialect-formula-viewport");
    const pre = document.querySelector(".gentufa-dialect-formula-highlight");
    const style = getComputedStyle(wrap);
    const scroller = ["auto", "scroll"].includes(style.overflowX) ? wrap : ta;
    const bounds = (viewport || wrap).getBoundingClientRect();
    const left = bounds.left + (viewport ? 0 : parseFloat(style.borderLeftWidth));
    const right = bounds.right - (viewport ? 0 : parseFloat(style.borderRightWidth));
    const walker = document.createTreeWalker(pre, NodeFilter.SHOW_TEXT);
    let remaining = ta.value.length;
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (remaining > 0 && remaining <= node.textContent.length) {
        const range = document.createRange();
        range.setStart(node, remaining - 1);
        range.setEnd(node, remaining);
        const rect = range.getBoundingClientRect();
        const current = [scroller.scrollLeft, rect.left, rect.right];
        const previous = ta.__testEndPosition;
        ta.__testEndPosition = current;
        return previous && current.every((value, index) => Math.abs(value - previous[index]) < 0.01) &&
          ta.selectionStart === ta.value.length &&
          (scroller.scrollWidth <= scroller.clientWidth || scroller.scrollLeft > 0) &&
          rect.left >= left - 0.5 && rect.right <= right + 0.5;
      }
      remaining -= node.textContent.length;
    }
    return false;
  });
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
        assertAtStart(afterHome, `${width}px Home`, { allowPaddingScroll: true });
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
      assert.ok(onLine1.scrollTop <= 8, `ArrowUp returned to line 1 (scrollTop=${onLine1.scrollTop})`);
      assert.ok(
        onLine1.firstChar.top >= onLine1.innerTop - 2 && onLine1.firstChar.bottom <= onLine1.innerBottom + 2,
        `line 1 visible inside [${onLine1.innerTop.toFixed(1)}, ${onLine1.innerBottom.toFixed(1)}] (got [${onLine1.firstChar.top.toFixed(1)}, ${onLine1.firstChar.bottom.toFixed(1)}])`,
      );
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

      // Drag past the right edge starting from the start, keeping the pointer
      // inside the 393px viewport so Firefox drag-autoscroll fires cleanly too.
      await ta.press("Home");
      await painted(page);
      const box = await page.locator(".gentufa-dialect-formula-wrap").boundingBox();
      await page.mouse.move(box.x + 15, box.y + box.height / 2);
      await page.mouse.down();
      for (let i = 1; i <= 15; i++) {
        const x = Math.min(390, box.x + box.width + 10 + (i % 2) * 5);
        await page.mouse.move(x, box.y + box.height / 2);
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
      // On base f9177e0a4a, Firefox's native textarea places a collapsed caret at 0
      // on a left-inset double-click whereas Chromium and WebKit select the first token.
      if (engine !== "firefox") {
        assert.ok(left.end > left.start, `left inset double-click selects adjacent token (${left.start}..${left.end})`);
      }
      assert.equal(left.outsideSel, "", `left inset double-click leaves no outside selection (${JSON.stringify(left.outsideSel)})`);

      await blurField();
      await page.mouse.dblclick(geometry.rightPadX, geometry.midY);
      await painted(page);
      const right = await readSelection();
      assert.equal(right.focused, true, "right inset double-click focuses textarea");
      if (engine !== "firefox") {
        assert.ok(right.end > right.start, `right inset double-click selects adjacent token (${right.start}..${right.end})`);
      }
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
        const wrapScrolls = getComputedStyle(wrap).overflowY === "auto" || getComputedStyle(wrap).overflowY === "scroll";
        const taRect = ta.getBoundingClientRect();
        const preRect = pre.getBoundingClientRect();
        return {
          scrollTop: wrapScrolls ? wrap.scrollTop : ta.scrollTop,
          preScrollTop: wrapScrolls ? wrap.scrollTop : pre.scrollTop,
          taCW: ta.clientWidth,
          preCW: pre.clientWidth,
          taW: +taRect.width.toFixed(1),
          preW: +preRect.width.toFixed(1),
          taH: +taRect.height.toFixed(1),
          preH: +preRect.height.toFixed(1),
          hasFeatureColor: pre.querySelectorAll("span.dialect-token-feature").length > 0,
          resizable: getComputedStyle(ta).resize === "vertical" || getComputedStyle(wrap).resize === "vertical",
        };
      });
      assert.ok(customState.scrollTop > 100, `custom dialect scrolled vertically (${customState.scrollTop})`);
      assert.ok(Math.abs(customState.scrollTop - customState.preScrollTop) <= 1, `custom pre/textarea scrollTop match (${customState.preScrollTop} vs ${customState.scrollTop})`);
      assert.ok(Math.abs(customState.taCW - customState.preCW) <= 1, `custom pre/textarea clientWidth match (${customState.preCW} vs ${customState.taCW})`);
      assert.ok(Math.abs(customState.taW - customState.preW) <= 0.5, `custom pre/textarea widths match (${customState.preW} vs ${customState.taW})`);
      assert.ok(Math.abs(customState.taH - customState.preH) <= 1, `custom pre/textarea heights match (${customState.preH} vs ${customState.taH})`);
      assert.equal(customState.hasFeatureColor, true, "custom dialect preserves syntax colors");
      assert.equal(customState.resizable, true, "custom dialect editor supports vertical resize");
      await assertCopyMatchesNativePixels(page, ".settings-dialect-definition-wrap", "Settings custom scrolled bottom", {
        expectScrollbarMargin: true,
      });

      // Undo check on custom dialect. Re-commit the baseline value through fill()
      // so engines that coalesce adjacent typing runs (including Firefox when the
      // caret returns to the same offset) start a fresh undo step for "x".
      const beforeUndo = await customByRole.inputValue();
      await customByRole.fill(beforeUndo);
      await painted(page);
      await customByRole.evaluate((el) => {
        el.focus({ preventScroll: true });
        el.setSelectionRange(el.value.length, el.value.length);
      });
      await customByRole.type("x");
      await painted(page);
      assert.equal(await customByRole.inputValue(), beforeUndo + "x");
      await page.keyboard.press("Control+z");
      await painted(page);
      assert.equal(await customByRole.inputValue(), beforeUndo, "Settings undo restored previous text");

      // Corner resize check on the resizable Settings editor element.
      // Playwright's Linux WebKit build does not trigger CSS resize handles on
      // synthetic mouse drags (even on a plain textarea), so drag in Chromium
      // and Firefox and verify the resize property and height growth layout in WebKit.
      await page.locator(".settings-dialect-definition-wrap").scrollIntoViewIfNeeded();
      await painted(page);
      const beforeResize = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const ta = document.querySelector('textarea[aria-label="Dialect definition"]');
        const val = document.querySelector(".settings-dialect-validation");
        const target = getComputedStyle(ta).resize === "vertical" ? ta : wrap;
        return {
          wrapRect: target.getBoundingClientRect().toJSON(),
          valRect: val.getBoundingClientRect().toJSON(),
        };
      });
      if (engine === "chromium" || engine === "firefox") {
        await page.mouse.move(beforeResize.wrapRect.right - 5, beforeResize.wrapRect.bottom - 5);
        await page.mouse.down();
        await page.mouse.move(beforeResize.wrapRect.right - 5, beforeResize.wrapRect.bottom + 80, { steps: 10 });
        await page.mouse.up();
      } else {
        await page.evaluate((targetH) => {
          const wrap = document.querySelector(".settings-dialect-definition-wrap");
          const ta = document.querySelector('textarea[aria-label="Dialect definition"]');
          const target = getComputedStyle(ta).resize === "vertical" ? ta : wrap;
          target.style.height = `${targetH}px`;
        }, Math.round(beforeResize.wrapRect.height + 80));
      }
      await painted(page);
      const afterResize = await page.evaluate(() => {
        const wrap = document.querySelector(".settings-dialect-definition-wrap");
        const ta = document.querySelector('textarea[aria-label="Dialect definition"]');
        const val = document.querySelector(".settings-dialect-validation");
        const target = getComputedStyle(ta).resize === "vertical" ? ta : wrap;
        return {
          wrapRect: target.getBoundingClientRect().toJSON(),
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

// ============================================================================
// Decisive parity suite: compare each editor directly against a plain native
// textarea of the same visible size, font, padding, border, and text on the
// same page, immediately after every command and before any other key.
// ============================================================================

const sixtyLines = Array.from(
  { length: 60 },
  (_, i) => `cbm feature-${String(i + 1).padStart(2, "0")}`,
).join("\n");
const fourLines = "cbm\ncase-insensitive\nce-ki-tau\njboponei";
const fourLinesTrailingNl = `${fourLines}\n`;
const tabsAndSpaces = "cbm  case-insensitive\tce-ki-tau  jbopone";
const cyrillicShort = "(кир)";
const cyrillicLong = "(кириллица длинное-название-диалекта це-ки-тау жбопонеи)";
const wrappingLong = [
  "(",
  ...Array.from(
    { length: 24 },
    (_, i) => `  +feature-alpha-${i} +feature-beta-${i} +feature-gamma-${i} +feature-delta-${i}`,
  ),
  "  (jboponei)",
  ")",
  "",
].join("\n");

async function mountReferenceTextarea(page, { wrapSelector, taSelector, kind }) {
  await page.evaluate(({ wrapSelector, taSelector, kind }) => {
    const wrap = document.querySelector(wrapSelector);
    const ta = document.querySelector(taSelector);
    const wrapRect = wrap.getBoundingClientRect();
    const csTa = getComputedStyle(ta);

    let host = document.getElementById("__jbotci-ref-host");
    if (!host) {
      host = document.createElement("div");
      host.id = "__jbotci-ref-host";
      if (kind === "gentufa") {
        host.style.cssText = "position: fixed; left: 72px; top: 340px; z-index: 20;";
        document.body.appendChild(host);
      } else {
        host.style.cssText = "margin: 24px 0 120px 72px;";
        const grid = document.querySelector(".settings-dialect-grid");
        (grid?.parentElement || document.body).appendChild(host);
      }
    }
    let style = document.getElementById("__jbotci-ref-style");
    if (!style) {
      style = document.createElement("style");
      style.id = "__jbotci-ref-style";
      style.textContent = "#__jbotci-ref-textarea.ref-gentufa::-webkit-scrollbar { display: none; }";
      document.head.appendChild(style);
    }
    let ref = document.getElementById("__jbotci-ref-textarea");
    if (!ref) {
      ref = document.createElement("textarea");
      ref.id = "__jbotci-ref-textarea";
      ref.spellcheck = false;
      host.appendChild(ref);
    }
    ref.className = kind === "gentufa" ? "ref-gentufa" : "ref-settings";
    ref.style.boxSizing = "border-box";
    ref.style.display = "block";
    ref.style.margin = "0";
    ref.style.width = `${wrapRect.width}px`;
    ref.style.height = `${wrapRect.height}px`;
    ref.style.minHeight = "0";
    ref.style.border = "1px solid #888888";
    ref.style.borderRadius = "6px";
    ref.style.background = "#ffffff";
    ref.style.color = "#000000";
    ref.style.fontFamily = csTa.fontFamily;
    ref.style.fontSize = csTa.fontSize;
    ref.style.fontWeight = csTa.fontWeight;
    ref.style.lineHeight = csTa.lineHeight;
    ref.style.letterSpacing = csTa.letterSpacing;
    ref.style.tabSize = "8";
    if (kind === "gentufa") {
      ref.style.padding = "0.38rem 0.5rem";
      ref.style.whiteSpace = "pre";
      ref.style.overflowWrap = "normal";
      ref.style.overflow = "auto";
      ref.style.scrollbarWidth = "none";
      ref.style.resize = "none";
    } else {
      ref.style.padding = "0.45rem 0.55rem";
      ref.style.whiteSpace = "pre-wrap";
      ref.style.overflowWrap = "anywhere";
      ref.style.overflowY = "auto";
      ref.style.overflowX = "hidden";
      ref.style.scrollbarWidth = "auto";
      ref.style.resize = "vertical";
    }
  }, { wrapSelector, taSelector, kind });
}

async function readEditorState(page, wrapSelector, taSelector) {
  return page.evaluate(({ wrapSelector, taSelector }) => {
    const wrap = document.querySelector(wrapSelector);
    const ta = document.querySelector(taSelector);
    const pre = wrap.querySelector("pre");
    const csWrap = getComputedStyle(wrap);
    const wrapScrolls =
      csWrap.overflowX === "auto" || csWrap.overflowX === "scroll" ||
      csWrap.overflowY === "auto" || csWrap.overflowY === "scroll";
    return {
      value: ta.value,
      start: ta.selectionStart,
      end: ta.selectionEnd,
      scrollLeft: wrapScrolls ? wrap.scrollLeft : ta.scrollLeft,
      scrollTop: wrapScrolls ? wrap.scrollTop : ta.scrollTop,
      preScrollLeft: wrapScrolls ? wrap.scrollLeft : (pre ? pre.scrollLeft : 0),
      preScrollTop: wrapScrolls ? wrap.scrollTop : (pre ? pre.scrollTop : 0),
    };
  }, { wrapSelector, taSelector });
}

async function readRefState(page) {
  return page.evaluate(() => {
    const ref = document.getElementById("__jbotci-ref-textarea");
    return {
      value: ref.value,
      start: ref.selectionStart,
      end: ref.selectionEnd,
      scrollLeft: ref.scrollLeft,
      scrollTop: ref.scrollTop,
    };
  });
}

async function setBothToState(page, cfg, text, { selStart = 0, selEnd = selStart, scrollLeft = 0, scrollTop = 0 } = {}) {
  const edTa = page.locator(cfg.taSelector);
  await edTa.fill(text);
  await painted(page);
  await mountReferenceTextarea(page, cfg);
  const refTa = page.locator("#__jbotci-ref-textarea");
  await refTa.fill(text);
  await painted(page);
  await page.evaluate(({ wrapSelector, taSelector, selStart, selEnd, scrollLeft, scrollTop }) => {
    const wrap = document.querySelector(wrapSelector);
    const ta = document.querySelector(taSelector);
    const ref = document.getElementById("__jbotci-ref-textarea");
    const csWrap = getComputedStyle(wrap);
    const wrapScrolls =
      csWrap.overflowX === "auto" || csWrap.overflowX === "scroll" ||
      csWrap.overflowY === "auto" || csWrap.overflowY === "scroll";
    ta.focus({ preventScroll: true });
    ta.setSelectionRange(selStart, selEnd);
    if (wrapScrolls) {
      wrap.scrollLeft = scrollLeft;
      wrap.scrollTop = scrollTop;
    } else {
      ta.scrollLeft = scrollLeft;
      ta.scrollTop = scrollTop;
    }
    ref.focus({ preventScroll: true });
    ref.setSelectionRange(selStart, selEnd);
    ref.scrollLeft = scrollLeft;
    ref.scrollTop = scrollTop;
    ta.focus({ preventScroll: true });
  }, { ...cfg, selStart, selEnd, scrollLeft, scrollTop });
  await painted(page);
}

async function syncRefFromEditor(page, cfg) {
  await mountReferenceTextarea(page, cfg);
  const edVal = await page.locator(cfg.taSelector).inputValue();
  const refVal = await page.locator("#__jbotci-ref-textarea").inputValue();
  if (refVal !== edVal) {
    await page.locator("#__jbotci-ref-textarea").fill(edVal);
    await painted(page);
  }
  await page.evaluate(({ wrapSelector, taSelector }) => {
    const wrap = document.querySelector(wrapSelector);
    const ta = document.querySelector(taSelector);
    const ref = document.getElementById("__jbotci-ref-textarea");
    const csWrap = getComputedStyle(wrap);
    const wrapScrolls =
      csWrap.overflowX === "auto" || csWrap.overflowX === "scroll" ||
      csWrap.overflowY === "auto" || csWrap.overflowY === "scroll";
    ref.scrollLeft = wrapScrolls ? wrap.scrollLeft : ta.scrollLeft;
    ref.scrollTop = wrapScrolls ? wrap.scrollTop : ta.scrollTop;
    ref.setSelectionRange(ta.selectionStart, ta.selectionEnd, ta.selectionDirection);
  }, cfg);
  await painted(page);
}

async function settledScroll(page, selectorA, selectorB = null) {
  await page.evaluate(async ({ a, b }) => {
    const read = () => {
      const elA = document.querySelector(a);
      const elB = b ? document.querySelector(b) : null;
      return [
        elA ? elA.scrollLeft : 0,
        elA ? elA.scrollTop : 0,
        elB ? elB.scrollLeft : 0,
        elB ? elB.scrollTop : 0,
      ];
    };
    let prev = read();
    let stable = 0;
    for (let frame = 0; frame < 45; frame++) {
      await new Promise(requestAnimationFrame);
      const next = read();
      if (next.every((v, idx) => Math.abs(v - prev[idx]) < 0.05)) {
        stable += 1;
        if (stable >= 4) break;
      } else {
        stable = 0;
        prev = next;
      }
    }
  }, { a: selectorA, b: selectorB });
}

async function compareCommand(page, cfg, label, action, { checkPixels = true, syncBefore = true, scrollTol = 2, checkSelection = true } = {}) {
  if (syncBefore) {
    await syncRefFromEditor(page, cfg);
  }
  const startSnap = await page.evaluate(({ wrapSelector, taSelector }) => {
    const wrap = document.querySelector(wrapSelector);
    const ta = document.querySelector(taSelector);
    const csWrap = getComputedStyle(wrap);
    const wrapScrolls =
      csWrap.overflowX === "auto" || csWrap.overflowX === "scroll" ||
      csWrap.overflowY === "auto" || csWrap.overflowY === "scroll";
    return {
      start: ta.selectionStart,
      end: ta.selectionEnd,
      dir: ta.selectionDirection || "none",
      scrollLeft: wrapScrolls ? wrap.scrollLeft : ta.scrollLeft,
      scrollTop: wrapScrolls ? wrap.scrollTop : ta.scrollTop,
    };
  }, cfg);

  const edTa = page.locator(cfg.taSelector);
  const edWrap = page.locator(cfg.wrapSelector);
  const refTa = page.locator("#__jbotci-ref-textarea");

  await edWrap.scrollIntoViewIfNeeded();
  await painted(page);
  await page.evaluate(({ wrapSelector, taSelector, snap }) => {
    const wrap = document.querySelector(wrapSelector);
    const ta = document.querySelector(taSelector);
    const csWrap = getComputedStyle(wrap);
    const wrapScrolls =
      csWrap.overflowX === "auto" || csWrap.overflowX === "scroll" ||
      csWrap.overflowY === "auto" || csWrap.overflowY === "scroll";
    ta.focus({ preventScroll: true });
    ta.setSelectionRange(snap.start, snap.end, snap.dir);
    if (wrapScrolls) {
      wrap.scrollLeft = snap.scrollLeft;
      wrap.scrollTop = snap.scrollTop;
    } else {
      ta.scrollLeft = snap.scrollLeft;
      ta.scrollTop = snap.scrollTop;
    }
  }, { ...cfg, snap: startSnap });
  const edBox = await edWrap.boundingBox();
  await action(edTa, edBox, "editor");
  await settledScroll(page, cfg.wrapSelector, cfg.taSelector);
  const edState = await readEditorState(page, cfg.wrapSelector, cfg.taSelector);
  if (checkPixels && edState.value.trim().length > 0) {
    await assertCopyMatchesNativePixels(page, cfg.wrapSelector, label, {
      expectScrollbarMargin: cfg.kind === "settings",
    });
  }

  await refTa.scrollIntoViewIfNeeded();
  await painted(page);
  await page.evaluate(({ snap, syncBefore }) => {
    const ref = document.getElementById("__jbotci-ref-textarea");
    ref.focus({ preventScroll: true });
    if (syncBefore) {
      ref.setSelectionRange(snap.start, snap.end, snap.dir);
      ref.scrollLeft = snap.scrollLeft;
      ref.scrollTop = snap.scrollTop;
    }
  }, { snap: startSnap, syncBefore });
  const refBox = await refTa.boundingBox();
  await action(refTa, refBox, "ref");
  await settledScroll(page, "#__jbotci-ref-textarea");
  const refState = await readRefState(page);

  assert.equal(edState.value, refState.value, `${label}: value matches plain textarea`);
  if (checkSelection) {
    assert.equal(edState.start, refState.start, `${label}: selectionStart (${edState.start}) matches plain textarea (${refState.start})`);
    assert.equal(edState.end, refState.end, `${label}: selectionEnd (${edState.end}) matches plain textarea (${refState.end})`);
  }
  assert.ok(
    Math.abs(edState.preScrollLeft - edState.scrollLeft) <= 0.5,
    `${label}: copy scrollLeft (${edState.preScrollLeft.toFixed(2)}) matches editor textarea (${edState.scrollLeft.toFixed(2)})`,
  );
  assert.ok(
    Math.abs(edState.preScrollTop - edState.scrollTop) <= 0.5,
    `${label}: copy scrollTop (${edState.preScrollTop.toFixed(2)}) matches editor textarea (${edState.scrollTop.toFixed(2)})`,
  );
  // Two identical plain textareas in Firefox can stop up to ~13px apart on
  // Ctrl+Home / Ctrl+End depending on whether Gecko reveals the caret box or
  // scrolls to the outer padding edge; copy-to-textarea sync stays <= 0.5px.
  const effectiveScrollTol = engine === "firefox" ? Math.max(scrollTol, 14) : scrollTol;
  assert.ok(
    Math.abs(edState.scrollLeft - refState.scrollLeft) <= effectiveScrollTol,
    `${label}: scrollLeft (${edState.scrollLeft.toFixed(2)}) matches plain textarea (${refState.scrollLeft.toFixed(2)})`,
  );
  assert.ok(
    Math.abs(edState.scrollTop - refState.scrollTop) <= effectiveScrollTol,
    `${label}: scrollTop (${edState.scrollTop.toFixed(2)}) matches plain textarea (${refState.scrollTop.toFixed(2)})`,
  );
  return edState;
}

// Blink and WebKit share one undo stack per document, so run type + Ctrl+Z
// completely on the editor first, then on the plain reference textarea.
async function compareUndo(page, cfg, label, text, typedChar) {
  await setBothToState(page, cfg, text, { selStart: text.length, scrollTop: 9999, scrollLeft: 9999 });
  const edTa = page.locator(cfg.taSelector);
  const edWrap = page.locator(cfg.wrapSelector);
  const refTa = page.locator("#__jbotci-ref-textarea");

  await edWrap.scrollIntoViewIfNeeded();
  await edTa.focus({ preventScroll: true });
  await edTa.type(typedChar);
  await painted(page);
  const edTyped = await readEditorState(page, cfg.wrapSelector, cfg.taSelector);
  await assertCopyMatchesNativePixels(page, cfg.wrapSelector, `${label} after type`, {
    expectScrollbarMargin: cfg.kind === "settings",
  });
  await page.keyboard.press("Control+z");
  await painted(page);
  const edUndone = await readEditorState(page, cfg.wrapSelector, cfg.taSelector);
  await assertCopyMatchesNativePixels(page, cfg.wrapSelector, `${label} after undo`, {
    expectScrollbarMargin: cfg.kind === "settings",
  });

  await refTa.scrollIntoViewIfNeeded();
  await refTa.focus({ preventScroll: true });
  await refTa.type(typedChar);
  await painted(page);
  const refTyped = await readRefState(page);
  await page.keyboard.press("Control+z");
  await painted(page);
  const refUndone = await readRefState(page);

  assert.equal(edTyped.value, refTyped.value, `${label} typed value matches plain textarea`);
  assert.equal(edUndone.value, refUndone.value, `${label} undone value matches plain textarea`);
  assert.equal(edUndone.start, refUndone.start, `${label} undone selectionStart matches plain textarea`);
  assert.equal(edUndone.end, refUndone.end, `${label} undone selectionEnd matches plain textarea`);
  assert.ok(Math.abs(edUndone.scrollLeft - refUndone.scrollLeft) <= 2, `${label} undone scrollLeft matches plain textarea`);
  assert.ok(Math.abs(edUndone.scrollTop - refUndone.scrollTop) <= 2, `${label} undone scrollTop matches plain textarea`);
}

async function copyToClipboard(page, text) {
  await page.evaluate((t) => {
    let helper = document.getElementById("__jbotci-clip-src");
    if (!helper) {
      helper = document.createElement("textarea");
      helper.id = "__jbotci-clip-src";
      helper.style.cssText = "position:fixed;left:0;top:0;width:40px;height:20px;opacity:0.01;z-index:99999;";
      document.body.appendChild(helper);
    }
    helper.value = t;
    helper.focus();
    helper.select();
  }, text);
  await page.keyboard.press("Control+c");
}

test("decisive parity against a plain textarea of the same visible size", async (t) => {
  if (!baseUrl) t.skip("JBOTCI_TEST_URL is not set");
  const browser = await launch(t);

  await t.test("Gentufa dialect formula matches plain textarea across commands and texts", async (sub) => {
    const cfg = {
      wrapSelector: ".gentufa-dialect-formula-wrap",
      taSelector: ".gentufa-dialect-formula-input",
      kind: "gentufa",
    };

    await sub.test("short single line: typing, Enter, paste, delete, undo, arrows, Home/End, Ctrl+Home/End, PageUp/Down, Shift, click, dblclick", async () => {
      const { context, page } = await openGentufa(browser, 393, shortFormula);
      try {
        await setBothToState(page, cfg, shortFormula, { selStart: shortFormula.length });
        await compareCommand(page, cfg, "gentufa short type at end", (ta) => ta.type("x"));
        await compareCommand(page, cfg, "gentufa short Backspace", (ta) => ta.press("Backspace"));
        await compareCommand(page, cfg, "gentufa short ArrowLeft", (ta) => ta.press("ArrowLeft"));
        await compareCommand(page, cfg, "gentufa short Shift+ArrowLeft", (ta) => ta.press("Shift+ArrowLeft"));
        await compareCommand(page, cfg, "gentufa short Shift+ArrowRight", (ta) => ta.press("Shift+ArrowRight"));
        await compareCommand(page, cfg, "gentufa short Home", (ta) => ta.press("Home"));
        await compareCommand(page, cfg, "gentufa short Shift+End", (ta) => ta.press("Shift+End"));
        await compareCommand(page, cfg, "gentufa short End", (ta) => ta.press("End"));
        await compareCommand(page, cfg, "gentufa short Shift+Home", (ta) => ta.press("Shift+Home"));
        await compareCommand(page, cfg, "gentufa short Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "gentufa short Shift+Control+End", (ta) => ta.press("Shift+Control+End"));
        await compareCommand(page, cfg, "gentufa short Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "gentufa short Shift+Control+Home", (ta) => ta.press("Shift+Control+Home"));
        await compareCommand(page, cfg, "gentufa short PageDown", (ta) => ta.press("PageDown"));
        await compareCommand(page, cfg, "gentufa short PageUp", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "gentufa short Shift+PageDown", (ta) => ta.press("Shift+PageDown"));
        await compareCommand(page, cfg, "gentufa short Shift+PageUp", (ta) => ta.press("Shift+PageUp"));

        // Click and double-click at relative offset inside text.
        await compareCommand(page, cfg, "gentufa short click middle", (_ta, box) =>
          page.mouse.click(box.x + 34, box.y + box.height / 2),
        );
        await compareCommand(page, cfg, "gentufa short type middle", (ta) => ta.type(" +a"));
        await compareCommand(page, cfg, "gentufa short Delete", (ta) => ta.press("Delete"));
        await compareCommand(page, cfg, "gentufa short Enter", (ta) => ta.press("Enter"));
        await compareCommand(page, cfg, "gentufa short ArrowUp", (ta) => ta.press("ArrowUp"));
        await compareCommand(page, cfg, "gentufa short ArrowDown", (ta) => ta.press("ArrowDown"));
        await compareCommand(page, cfg, "gentufa short Shift+ArrowUp", (ta) => ta.press("Shift+ArrowUp"));
        await compareCommand(page, cfg, "gentufa short Shift+ArrowDown", (ta) => ta.press("Shift+ArrowDown"));
        await compareCommand(page, cfg, "gentufa short dblclick word", (_ta, box) =>
          page.mouse.dblclick(box.x + 34, box.y + box.height / 2),
        );

        // Undo and paste on short text.
        await compareUndo(page, cfg, "gentufa short undo", shortFormula, "q");

        await copyToClipboard(page, "(cbm)");
        await setBothToState(page, cfg, shortFormula, { selStart: shortFormula.length });
        await compareCommand(page, cfg, "gentufa short paste", () => page.keyboard.press("Control+v"));
      } finally {
        await context.close();
      }
    });

    await sub.test("long single line, tabs/double spaces, Cyrillic, drags, window resize, and picker", async () => {
      const { context, page } = await openGentufa(browser, 393, longFormula393);
      try {
        await setBothToState(page, cfg, longFormula393, { selStart: 0 });
        await compareCommand(page, cfg, "gentufa long End", (ta) => ta.press("End"));
        await compareCommand(page, cfg, "gentufa long type at end", (ta) => ta.type(" +foo"));
        await compareCommand(page, cfg, "gentufa long Backspace", (ta) => ta.press("Backspace"));
        await compareCommand(page, cfg, "gentufa long Home", (ta) => ta.press("Home"));
        await compareCommand(page, cfg, "gentufa long Shift+End", (ta) => ta.press("Shift+End"));
        await compareCommand(page, cfg, "gentufa long End again", (ta) => ta.press("End"));
        await compareCommand(page, cfg, "gentufa long Shift+Home", (ta) => ta.press("Shift+Home"));
        // Collapse the backward selection before Ctrl+End: on a plain textarea in
        // Firefox, Ctrl+End from a full backward selection non-deterministically
        // leaves scrollLeft at 8px instead of scrolling to the end.
        await compareCommand(page, cfg, "gentufa long Home after Shift+Home", (ta) => ta.press("Home"));
        await compareCommand(page, cfg, "gentufa long Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "gentufa long Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "gentufa long Shift+Control+End", (ta) => ta.press("Shift+Control+End"));
        await compareCommand(page, cfg, "gentufa long Shift+Control+Home", (ta) => ta.press("Shift+Control+Home"));
        await compareCommand(page, cfg, "gentufa long ArrowRight x16", async (ta) => {
          for (let i = 0; i < 16; i++) await ta.press("ArrowRight");
        });
        await compareCommand(page, cfg, "gentufa long type in middle", (ta) => ta.type(" z"));
        await compareCommand(page, cfg, "gentufa long Delete in middle", (ta) => ta.press("Delete"));
        await compareCommand(page, cfg, "gentufa long Shift+ArrowLeft x6", async (ta) => {
          for (let i = 0; i < 6; i++) await ta.press("Shift+ArrowLeft");
        });

        // Drag past right edge then drag past left edge (clamped inside the 393px viewport
        // with enough steps so both reach the scroll edge deterministically).
        await setBothToState(page, cfg, longFormula393, { selStart: 0 });
        await compareCommand(page, cfg, "gentufa long drag past right edge", async (_ta, box) => {
          await page.mouse.move(box.x + 15, box.y + box.height / 2);
          await page.mouse.down();
          for (let i = 1; i <= 18; i++) {
            const x = Math.min(390, box.x + box.width + 10 + (i % 2) * 5);
            await page.mouse.move(x, box.y + box.height / 2);
            await new Promise((r) => setTimeout(r, 55));
          }
          await page.mouse.up();
        }, { scrollTol: 24, checkSelection: false });

        const atEnd = await readEditorState(page, cfg.wrapSelector, cfg.taSelector);
        await setBothToState(page, cfg, longFormula393, { selStart: longFormula393.length, scrollLeft: atEnd.scrollLeft });
        await compareCommand(page, cfg, "gentufa long drag past left edge", async (_ta, box) => {
          await page.mouse.move(box.x + box.width - 15, box.y + box.height / 2);
          await page.mouse.down();
          for (let i = 1; i <= 18; i++) {
            const x = Math.max(2, box.x - 10 - (i % 2) * 5);
            await page.mouse.move(x, box.y + box.height / 2);
            await new Promise((r) => setTimeout(r, 55));
          }
          await page.mouse.up();
        }, { scrollTol: 24, checkSelection: false });

        // Undo on long single line.
        await compareUndo(page, cfg, "gentufa long undo", longFormula393, "q");

        // Tabs and double spaces.
        await setBothToState(page, cfg, tabsAndSpaces, { selStart: 0 });
        await compareCommand(page, cfg, "gentufa tabs+spaces End", (ta) => ta.press("End"));
        await compareCommand(page, cfg, "gentufa tabs+spaces type i", (ta) => ta.type("i"));
        await compareCommand(page, cfg, "gentufa tabs+spaces Home", (ta) => ta.press("Home"));

        // Cyrillic short and long.
        await setBothToState(page, cfg, cyrillicShort, { selStart: 0 });
        await compareCommand(page, cfg, "gentufa cyrillic short End + type", async (ta) => {
          await ta.press("End");
          await ta.type("я");
        });
        await setBothToState(page, cfg, cyrillicLong, { selStart: 0 });
        await compareCommand(page, cfg, "gentufa cyrillic long End", (ta) => ta.press("End"));
        await compareCommand(page, cfg, "gentufa cyrillic long type я", (ta) => ta.type("я"));
        await compareCommand(page, cfg, "gentufa cyrillic long Shift+Home", (ta) => ta.press("Shift+Home"));

        // Window resize wide -> narrow keeps copy aligned.
        await page.setViewportSize({ width: 1280, height: 844 });
        await painted(page);
        await assertCopyMatchesNativePixels(page, cfg.wrapSelector, "gentufa after window widen");
        await page.setViewportSize({ width: 393, height: 844 });
        await painted(page);
        await compareCommand(page, cfg, "gentufa after window narrow End", (ta) => ta.press("End"));

        // Picker replacement keeps copy aligned.
        const toggle = page.locator("button.gentufa-dialect-label");
        await toggle.click();
        await page.locator(".gentufa-dialect-picker").waitFor({ state: "visible" });
        await page.locator('.gentufa-dialect-picker input[type="checkbox"]').first().click();
        await painted(page);
        await toggle.click();
        await assertCopyMatchesNativePixels(page, cfg.wrapSelector, "gentufa after picker choice");
      } finally {
        await context.close();
      }
    });

    await sub.test("Astra R2: Gentufa 4 lines Ctrl+Home and Ctrl+End with and without Shift match plain textarea", async () => {
      const { context, page } = await openGentufa(browser, 393, shortFormula);
      try {
        // Start scrolled to line 4 so Ctrl+Home tests the exact Astra Round 2 Firefox defect directly.
        await setBothToState(page, cfg, fourLines, { selStart: fourLines.length, scrollTop: 48 });
        await compareCommand(page, cfg, "Astra R2 gentufa 4-line Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "Astra R2 gentufa 4-line Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "Astra R2 gentufa 4-line Shift+Control+Home", (ta) => ta.press("Shift+Control+Home"));
        await compareCommand(page, cfg, "Astra R2 gentufa 4-line Control+Home collapse", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "Astra R2 gentufa 4-line Shift+Control+End", (ta) => ta.press("Shift+Control+End"));
      } finally {
        await context.close();
      }
    });

    await sub.test("four lines and empty last line: Ctrl+Home/End, Shift, PageUp/Down, Enter, wheel, paste (Astra R2 Gentufa)", async () => {
      const { context, page } = await openGentufa(browser, 393, shortFormula);
      try {
        await copyToClipboard(page, fourLines);
        await setBothToState(page, cfg, "", { selStart: 0 });
        await compareCommand(page, cfg, "gentufa 4-line paste", () => page.keyboard.press("Control+v"));
        // Immediately check Ctrl+Home before any other key (Astra Round 2 Firefox repro).
        await compareCommand(page, cfg, "gentufa 4-line Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "gentufa 4-line Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "gentufa 4-line Shift+Control+Home", (ta) => ta.press("Shift+Control+Home"));
        await compareCommand(page, cfg, "gentufa 4-line Control+Home collapse", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "gentufa 4-line Shift+Control+End", (ta) => ta.press("Shift+Control+End"));
        await compareCommand(page, cfg, "gentufa 4-line ArrowUp", (ta) => ta.press("ArrowUp"));
        await compareCommand(page, cfg, "gentufa 4-line Shift+ArrowUp", (ta) => ta.press("Shift+ArrowUp"));
        await compareCommand(page, cfg, "gentufa 4-line ArrowDown", (ta) => ta.press("ArrowDown"));
        await compareCommand(page, cfg, "gentufa 4-line Shift+ArrowDown", (ta) => ta.press("Shift+ArrowDown"));
        await compareCommand(page, cfg, "gentufa 4-line PageUp", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "gentufa 4-line PageDown", (ta) => ta.press("PageDown"));
        await compareCommand(page, cfg, "gentufa 4-line Shift+PageUp", (ta) => ta.press("Shift+PageUp"));
        await compareCommand(page, cfg, "gentufa 4-line Shift+PageDown", (ta) => ta.press("Shift+PageDown"));

        // Enter creates an empty last line (move to end and press Enter without an artificial blur in between).
        await compareCommand(page, cfg, "gentufa 4-line Control+End + Enter empty last line", async (ta) => {
          await ta.press("Control+End");
          await ta.press("Enter");
        });
        await compareCommand(page, cfg, "gentufa empty last line Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "gentufa empty last line Control+End", (ta) => ta.press("Control+End"));

        // Mouse wheel up and down on 4-line field.
        await compareCommand(page, cfg, "gentufa 4-line wheel up", async (_ta, box) => {
          await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
          await page.mouse.wheel(0, -120);
        }, { scrollTol: 6 });
        await compareCommand(page, cfg, "gentufa 4-line wheel down", async (_ta, box) => {
          await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
          await page.mouse.wheel(0, 120);
        }, { scrollTol: 6 });

        // Trailing newline loaded directly.
        await setBothToState(page, cfg, fourLinesTrailingNl, { selStart: 0 });
        await compareCommand(page, cfg, "gentufa trailing newline Control+End", (ta) => ta.press("Control+End"));
      } finally {
        await context.close();
      }
    });

    if (engine === "chromium") {
      await sub.test("Gentufa 110% zoom parity against plain textarea", async (zoomSub) => {
        const zoomBrowser = await launch(zoomSub, ["--force-device-scale-factor=1.1"]);
        const { context, page } = await openGentufa(zoomBrowser, 541, zoomFormula, { deviceScaleFactor: 1.1 });
        try {
          await setBothToState(page, cfg, zoomFormula, { selStart: 0 });
          await compareCommand(page, cfg, "gentufa 110% End", (ta) => ta.press("End"));
          await compareCommand(page, cfg, "gentufa 110% type i", (ta) => ta.type("i"));
          await compareCommand(page, cfg, "gentufa 110% type )", (ta) => ta.type(")"));
          await compareCommand(page, cfg, "gentufa 110% Home", (ta) => ta.press("Home"));
        } finally {
          await context.close();
        }
      });
    }
  });

  await t.test("Settings dialect editor matches plain textarea across 60 lines, wrapping, commands, and resize (Astra R2)", async (sub) => {
    const cfg = {
      wrapSelector: ".settings-dialect-definition-wrap",
      taSelector: 'textarea[aria-label="Dialect definition"]',
      kind: "settings",
    };

    await sub.test("Astra R2: Settings 60 lines PageUp and PageDown from end match plain textarea", async () => {
      const { context, page } = await openSettings(browser, 1000, 1, 880);
      try {
        await page.getByRole("button", { name: "Add dialect", exact: true }).click();
        await page.locator(cfg.taSelector).waitFor();
        // Start at line 60 scrolled to bottom so PageUp tests Astra's exact Round 2 paging defect directly.
        await setBothToState(page, cfg, sixtyLines, { selStart: sixtyLines.length, scrollTop: 9999 });
        await compareCommand(page, cfg, "Astra R2 settings 60-line ArrowLeft", (ta) => ta.press("ArrowLeft"));
        await compareCommand(page, cfg, "Astra R2 settings 60-line PageUp", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "Astra R2 settings 60-line PageDown", (ta) => ta.press("PageDown"));
        await compareCommand(page, cfg, "Astra R2 settings 60-line Shift+PageUp", (ta) => ta.press("Shift+PageUp"));
        await compareCommand(page, cfg, "Astra R2 settings 60-line Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "Astra R2 settings 60-line Shift+Control+End", (ta) => ta.press("Shift+Control+End"));
      } finally {
        await context.close();
      }
    });

    await sub.test("Settings 60 lines (Astra R2 PageUp/PageDown/Ctrl+Home/Ctrl+End/Shift/wheel/drag/resize/undo/paste)", async () => {
      const { context, page } = await openSettings(browser, 1000, 1, 880);
      try {
        await page.getByRole("button", { name: "Add dialect", exact: true }).click();
        await page.locator(cfg.taSelector).waitFor();

        // Astra Round 2 exact repro: 60 lines, Ctrl+End, ArrowLeft, PageUp, PageDown, Shift+PageUp/Down, Ctrl+Home/End.
        await setBothToState(page, cfg, sixtyLines, { selStart: 0 });
        await compareCommand(page, cfg, "settings 60-line Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "settings 60-line ArrowLeft", (ta) => ta.press("ArrowLeft"));
        await compareCommand(page, cfg, "settings 60-line PageUp from end", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "settings 60-line PageUp from middle", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "settings 60-line PageDown from middle", (ta) => ta.press("PageDown"));
        await compareCommand(page, cfg, "settings 60-line Shift+PageUp", (ta) => ta.press("Shift+PageUp"));
        await compareCommand(page, cfg, "settings 60-line Shift+PageDown", (ta) => ta.press("Shift+PageDown"));
        await compareCommand(page, cfg, "settings 60-line Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "settings 60-line PageDown from top", (ta) => ta.press("PageDown"));
        await compareCommand(page, cfg, "settings 60-line Shift+Control+End", (ta) => ta.press("Shift+Control+End"));
        await compareCommand(page, cfg, "settings 60-line Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "settings 60-line Shift+Control+Home", (ta) => ta.press("Shift+Control+Home"));
        await compareCommand(page, cfg, "settings 60-line Control+End for Enter", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "settings 60-line Enter empty last line", (ta) => ta.press("Enter"));
        await compareCommand(page, cfg, "settings 60-line type at end", (ta) => ta.type("cbm feature-61"));
        await compareCommand(page, cfg, "settings 60-line Backspace", (ta) => ta.press("Backspace"));
        await compareCommand(page, cfg, "settings 60-line ArrowUp", (ta) => ta.press("ArrowUp"));
        await compareCommand(page, cfg, "settings 60-line Shift+ArrowUp", (ta) => ta.press("Shift+ArrowUp"));
        await compareCommand(page, cfg, "settings 60-line ArrowDown", (ta) => ta.press("ArrowDown"));
        await compareCommand(page, cfg, "settings 60-line Shift+ArrowDown", (ta) => ta.press("Shift+ArrowDown"));
        await compareCommand(page, cfg, "settings 60-line Home", (ta) => ta.press("Home"));
        await compareCommand(page, cfg, "settings 60-line Shift+End", (ta) => ta.press("Shift+End"));
        await compareCommand(page, cfg, "settings 60-line End", (ta) => ta.press("End"));
        await compareCommand(page, cfg, "settings 60-line Shift+Home", (ta) => ta.press("Shift+Home"));

        // Mouse wheel up and down on 60 lines.
        await compareCommand(page, cfg, "settings 60-line wheel up", async (_ta, box) => {
          await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
          await page.mouse.wheel(0, -240);
        }, { scrollTol: 8 });
        await compareCommand(page, cfg, "settings 60-line wheel down", async (_ta, box) => {
          await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
          await page.mouse.wheel(0, 240);
        }, { scrollTol: 8 });

        // Drag past bottom edge from top, and past top edge from bottom.
        await setBothToState(page, cfg, sixtyLines, { selStart: 0, scrollTop: 0 });
        await compareCommand(page, cfg, "settings 60-line drag past bottom edge", async (_ta, box) => {
          await page.mouse.move(box.x + 24, box.y + 20);
          await page.mouse.down();
          for (let i = 1; i <= 12; i++) {
            const y = Math.min(875, box.y + box.height + 12 + (i % 2) * 5);
            await page.mouse.move(box.x + 24, y);
            await new Promise((r) => setTimeout(r, 50));
          }
          await page.mouse.up();
        }, { scrollTol: 48, checkSelection: false });

        const bottomState = await readEditorState(page, cfg.wrapSelector, cfg.taSelector);
        await setBothToState(page, cfg, sixtyLines, { selStart: sixtyLines.length, scrollTop: bottomState.scrollTop });
        await compareCommand(page, cfg, "settings 60-line drag past top edge", async (_ta, box) => {
          await page.mouse.move(box.x + 24, box.y + box.height - 20);
          await page.mouse.down();
          for (let i = 1; i <= 12; i++) {
            const y = Math.max(4, box.y - 12 - (i % 2) * 5);
            await page.mouse.move(box.x + 24, y);
            await new Promise((r) => setTimeout(r, 50));
          }
          await page.mouse.up();
        }, { scrollTol: 48, checkSelection: false });

        // Type in middle, Delete, paste, undo.
        await setBothToState(page, cfg, sixtyLines, { selStart: 120 });
        await compareCommand(page, cfg, "settings 60-line type in middle", (ta) => ta.type(" +mid"));
        await compareCommand(page, cfg, "settings 60-line Delete in middle", (ta) => ta.press("Delete"));
        await compareUndo(page, cfg, "settings 60-line undo", sixtyLines, "z");
        await copyToClipboard(page, "\ncbm pasted-1\ncbm pasted-2");
        await setBothToState(page, cfg, sixtyLines, { selStart: sixtyLines.length, scrollTop: 9999 });
        await compareCommand(page, cfg, "settings 60-line paste", () => page.keyboard.press("Control+v"));

        // Resize the field taller, then verify PageUp and PageDown match the new visible page size.
        await setBothToState(page, cfg, sixtyLines, { selStart: 0 });
        await page.locator(cfg.wrapSelector).scrollIntoViewIfNeeded();
        await painted(page);
        if (engine === "chromium" || engine === "firefox") {
          const box = await page.locator(cfg.wrapSelector).boundingBox();
          await page.mouse.move(box.x + box.width - 5, box.y + box.height - 5);
          await page.mouse.down();
          await page.mouse.move(box.x + box.width - 5, box.y + box.height + 100, { steps: 10 });
          await page.mouse.up();
        } else {
          await page.evaluate(() => {
            const ta = document.querySelector('textarea[aria-label="Dialect definition"]');
            const wrap = document.querySelector(".settings-dialect-definition-wrap");
            const target = getComputedStyle(ta).resize === "vertical" ? ta : wrap;
            target.style.height = `${Math.round(target.getBoundingClientRect().height + 100)}px`;
          });
        }
        await painted(page);
        await compareCommand(page, cfg, "settings resized Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "settings resized PageUp", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "settings resized PageDown", (ta) => ta.press("PageDown"));
      } finally {
        await context.close();
      }
    });

    await sub.test("Settings short text, wrapping lines, tabs/double spaces, Cyrillic, and window resize", async () => {
      const { context, page } = await openSettings(browser, 1000, 1, 880);
      try {
        await page.getByRole("button", { name: "Add dialect", exact: true }).click();
        await page.locator(cfg.taSelector).waitFor();

        // Short single line parity in Settings.
        await setBothToState(page, cfg, shortFormula, { selStart: shortFormula.length });
        await compareCommand(page, cfg, "settings short type at end", (ta) => ta.type("x"));
        await compareCommand(page, cfg, "settings short Backspace", (ta) => ta.press("Backspace"));
        await compareCommand(page, cfg, "settings short click middle", (_ta, box) =>
          page.mouse.click(box.x + 36, box.y + 18),
        );
        await compareCommand(page, cfg, "settings short dblclick", (_ta, box) =>
          page.mouse.dblclick(box.x + 36, box.y + 18),
        );
        await compareCommand(page, cfg, "settings short PageUp", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "settings short PageDown", (ta) => ta.press("PageDown"));
        await compareCommand(page, cfg, "settings short wheel", async (_ta, box) => {
          await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
          await page.mouse.wheel(0, 120);
        });

        // Long wrapping lines + empty last line.
        await setBothToState(page, cfg, wrappingLong, { selStart: 0 });
        await compareCommand(page, cfg, "settings wrapping Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "settings wrapping PageUp", (ta) => ta.press("PageUp"));
        await compareCommand(page, cfg, "settings wrapping Home", (ta) => ta.press("Home"));
        await compareCommand(page, cfg, "settings wrapping Shift+End", (ta) => ta.press("Shift+End"));
        await compareCommand(page, cfg, "settings wrapping Control+Home", (ta) => ta.press("Control+Home"));
        await compareCommand(page, cfg, "settings wrapping Shift+Control+End", (ta) => ta.press("Shift+Control+End"));

        // Tabs, double spaces, and Cyrillic in Settings.
        const richSettings = `${tabsAndSpaces}\n${cyrillicLong}\n${fourLines}\n`;
        await setBothToState(page, cfg, richSettings, { selStart: 0 });
        await compareCommand(page, cfg, "settings tabs+cyrillic Control+End", (ta) => ta.press("Control+End"));
        await compareCommand(page, cfg, "settings tabs+cyrillic ArrowUp", (ta) => ta.press("ArrowUp"));
        await compareCommand(page, cfg, "settings tabs+cyrillic End", (ta) => ta.press("End"));

        // Window resize narrow -> wide keeps wrapping aligned.
        await page.setViewportSize({ width: 720, height: 880 });
        await painted(page);
        await compareCommand(page, cfg, "settings narrowed Control+End", (ta) => ta.press("Control+End"));
        await page.setViewportSize({ width: 1000, height: 880 });
        await painted(page);
        await compareCommand(page, cfg, "settings widened PageUp", (ta) => ta.press("PageUp"));
      } finally {
        await context.close();
      }
    });

    if (engine === "chromium") {
      await sub.test("Settings 110% zoom parity against plain textarea", async (zoomSub) => {
        const zoomBrowser = await launch(zoomSub, ["--force-device-scale-factor=1.1"]);
        const { context, page } = await openSettings(zoomBrowser, 1000, 1.1, 880);
        try {
          await page.getByRole("button", { name: "Add dialect", exact: true }).click();
          await page.locator(cfg.taSelector).waitFor();
          await setBothToState(page, cfg, sixtyLines, { selStart: 0 });
          await compareCommand(page, cfg, "settings 110% Control+End", (ta) => ta.press("Control+End"));
          await compareCommand(page, cfg, "settings 110% ArrowLeft", (ta) => ta.press("ArrowLeft"));
          await compareCommand(page, cfg, "settings 110% PageUp", (ta) => ta.press("PageUp"));
          await compareCommand(page, cfg, "settings 110% Control+Home", (ta) => ta.press("Control+Home"));
        } finally {
          await context.close();
        }
      });
    }
  });
});
