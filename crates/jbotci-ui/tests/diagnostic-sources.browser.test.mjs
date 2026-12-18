import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;

function launchChromium() {
  const require = createRequire(import.meta.url);
  const { chromium } = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return chromium.launch({ headless: true });
}

test("Gentufa diagnostics use the displayed request source", { skip: !baseUrl }, async () => {
  const browser = await launchChromium();
  try {
    const page = await browser.newPage();
    await page.addInitScript(() => {
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (...args) {
        if (window.holdGentufaRequest && args[0]?.requestJson?.includes('"mi klama"')) {
          window.holdGentufaRequest = false;
          window.resumeGentufaRequest = () => postMessage.apply(this, args);
          return;
        }
        return postMessage.apply(this, args);
      };
    });
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const url = new URL("/gentufa", baseUrl);
    const source = "zoi gy. 😀 .gy.\ntamza";
    url.search = new URLSearchParams({ text: source, dialect: "()" });
    await page.goto(url.href);

    const card = page.locator(".gentufa-diagnostics-list .gentufa-diagnostic-card")
      .filter({ hasText: "morphology.warning.experimental-mz" }).first();
    const message = card.locator(".gentufa-diagnostic-message");
    await message.waitFor({ timeout: 120000 });
    assert.match(await message.textContent(), /^2:3: /);

    const mark = page.locator(".gentufa-text-overlay .has-diagnostic").first();
    assert.equal(await mark.textContent(), "mz");
    assert.equal(await mark.getAttribute("data-selection-start"), String(source.indexOf("mz")));
    await mark.dispatchEvent("mouseover", { clientX: 10, clientY: 10 });
    const tooltip = page.locator(".gentufa-diagnostic-input-tooltip .gentufa-diagnostic-message");
    await tooltip.waitFor();
    assert.match(await tooltip.textContent(), /^2:3: /);
    await mark.dispatchEvent("mouseout");

    await page.getByRole("searchbox", { name: "Find on this page" }).fill("2:3:");
    const hit = message.locator(".page-find-hit").first();
    await hit.waitFor();
    assert.equal(await hit.textContent(), "2:3:");

    await page.locator("#gentufa-text").fill("mi klama");
    await page.locator(".gentufa-text-overlay").waitFor({ state: "detached" });
    assert.match(await message.textContent(), /^2:3: /);
    await page.evaluate(() => { window.holdGentufaRequest = true; });
    await page.getByRole("button", { name: "Parse", exact: true }).click();
    await page.waitForFunction(() => typeof window.resumeGentufaRequest === "function");
    assert.match(await message.textContent(), /^2:3: /);
    assert.equal(await page.locator(".gentufa-text-overlay").count(), 0);
    await page.evaluate(() => window.resumeGentufaRequest());
    await card.waitFor({ state: "detached", timeout: 120000 });
    assert.equal(await page.locator(".gentufa-text-overlay").count(), 0);

    url.search = new URLSearchParams({ text: "zoi gy. 😀\none\nthree", dialect: "()" });
    await page.goto(url.href);
    await page.locator(".gentufa-diagnostic-message").first().waitFor({ timeout: 120000 });
    await page.waitForFunction(() => {
      const description = document.querySelector('meta[name="description"]')?.content;
      return description?.startsWith("error morphology.unterminated-zoi-quote 1:9:\n");
    }, null, { timeout: 120000 });
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test("Gentufa overlay places the textarea caret", { skip: !baseUrl }, async (t) => {
  const browser = await launchChromium();
  try {
    const page = await browser.newPage();
    const textarea = page.locator("#gentufa-text");
    const mark = page.locator(".gentufa-text-overlay .has-diagnostic").first();

    async function openSource(source, code) {
      const url = new URL("/gentufa", baseUrl);
      url.search = new URLSearchParams({ text: source, dialect: "()" });
      await page.goto(url.href);
      const card = page.locator(".gentufa-diagnostics-list .gentufa-diagnostic-card")
        .filter({ hasText: code }).first();
      await card.waitFor({ timeout: 120000 });
      await mark.waitFor();
      return card;
    }

    async function assertCaret(offset) {
      assert.deepEqual(await textarea.evaluate((element) => [
        document.activeElement === element,
        element.selectionStart,
        element.selectionEnd,
      ]), [true, offset, offset]);
    }

    for (const [name, lineBreak] of [["CRLF", "\r\n"], ["LF", "\n"], ["lone CR", "\r"]]) {
      await t.test(`text run start after ${name}`, async () => {
        await openSource(`zoi gy. 😀 .gy.${lineBreak}tamza`, "morphology.warning.experimental-mz");
        assert.equal(await mark.textContent(), "mz");
        await mark.click({ position: { x: 1, y: 3 } });
        await assertCaret(18);
      });
    }

    await t.test("zero-width caret after CRLF", async () => {
      const beforeCaret = "zoi gy. 😀 .gy.\r\n.i mi pe";
      await openSource(`${beforeCaret}    `, "syntax.incomplete-sumti");
      assert.equal(await mark.textContent(), "");
      assert.match(await mark.getAttribute("class"), /gentufa-diagnostic-overlay-caret/);
      assert.equal(await mark.getAttribute("data-selection-start"), String(beforeCaret.length));
      await mark.click({ position: { x: 1, y: 3 } });
      await assertCaret(24);
    });

    await t.test("text run contains several CRLF pairs", async () => {
      const source = "zoi gy. 😀\r\none\r\nthree";
      await openSource(source, "morphology.unterminated-zoi-quote");
      assert.equal(await mark.textContent(), "😀\r\none\r\nthree");
      await page.evaluate(() => {
        if (typeof document.caretPositionFromPoint !== "function" ||
            typeof document.caretRangeFromPoint !== "function") {
          throw new Error("Chromium must support both caret hit tests");
        }
        Object.defineProperty(document, "caretPositionFromPoint", { value: undefined });
      });
      const point = await mark.evaluate((element) => {
        const text = element.firstChild;
        const offset = text.data.indexOf("three");
        const range = new Range();
        range.setStart(text, offset);
        range.setEnd(text, offset + 1);
        const rect = range.getBoundingClientRect();
        return { x: rect.left + 1, y: (rect.top + rect.bottom) / 2 };
      });
      await page.mouse.click(point.x, point.y);
      await assertCaret(15);
    });

    await t.test("active diagnostic selection after several CRLF pairs", async () => {
      const source = "zoi gy. 😀 .gy.\r\n\r\n\r\ntamza mi";
      const card = await openSource(source, "morphology.warning.experimental-mz");
      const message = card.locator(".gentufa-diagnostic-message");
      assert.match(await message.textContent(), /^4:3: /);
      assert.equal(await mark.getAttribute("data-selection-start"), String(source.indexOf("mz")));
      await card.hover();
      const activeMark = page.locator(".gentufa-text-overlay .is-active-primary");
      await activeMark.waitFor();
      const rect = await activeMark.boundingBox();
      await activeMark.dispatchEvent("mousedown", { clientX: rect.x + 1, clientY: rect.y + 3 });
      await assertCaret(20);
      assert.equal(new URL(page.url()).searchParams.get("text"), source);
    });

    await t.test("element hit after a text child", async () => {
      await openSource("zoi gy. 😀\r\none\r\nthree", "morphology.unterminated-zoi-quote");
      await mark.evaluate((element) => {
        element.append(document.createComment("overlay marker"));
        document.caretPositionFromPoint = () => ({
          offsetNode: element,
          offset: element.childNodes.length,
        });
      });
      await mark.dispatchEvent("mousedown");
      await assertCaret(20);
    });
  } finally {
    await browser.close();
  }
});
