import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const WAIT = { timeout: 120000 };

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function waitForSection(page) {
  await page.locator("article.cll-section-content").waitFor(WAIT);
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  });
  await page.waitForTimeout(150);
}

async function copied(cell) {
  return cell.evaluate((el) => {
    const selection = window.getSelection();
    selection.selectAllChildren(el);
    const text = selection.toString();
    selection.removeAllRanges();
    return text;
  });
}

for (const [section, id, columns, index, text, routes] of [
  ["section-sumti-connection", "c14e6d6", 8, 2, "na.a", ["/vlacku/na", "/vlacku/a"]],
  ["section-questions-empathy-contours", "c13e10d6", 1, 0, "pei.o'u", ["/vlacku/pei", "/vlacku/o'u"]],
]) {
  test(`${engine}: find, copy and follow both words of ${text}`, { skip: !appUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const page = await browser.newPage();
    const cells = page.locator(`figure#${id} tr.cll-ig-jbo`).first().locator("td");
    const cell = cells.nth(index);
    for (const [i, route] of routes.entries()) {
      await page.goto(new URL(`${basePath}/cukta/section/${section}#${id}`, appUrl).href);
      await waitForSection(page);
      assert.equal(await cells.count(), columns);
      assert.equal(await copied(cell), text);
      assert.equal(await cell.evaluate((el) => {
        const copy = el.cloneNode(true);
        copy.querySelectorAll('[role="tooltip"]').forEach((tip) => tip.remove());
        return copy.textContent;
      }), text);
      const links = cell.locator("a.spa-cll-link-dictionary");
      assert.deepEqual(await links.allTextContents(), text.split("."));
      const find = page.locator(".page-find-input");
      await find.fill(text);
      const marks = cell.locator("mark[data-page-find-match-index]");
      await marks.first().waitFor(WAIT);
      assert.equal((await marks.allTextContents()).join(""), text);
      assert.equal(await marks.evaluateAll((nodes) => new Set(nodes.map((m) => m.dataset.pageFindMatchIndex)).size), 1);
      await find.fill("");
      const link = links.nth(i);
      await link.hover();
      await link.locator("..").locator('[role="tooltip"]').first().waitFor(WAIT);
      await link.click();
      await page.waitForURL((url) => decodeURIComponent(url.pathname) === basePath + route, WAIT);
    }
  });
}

for (const [section, id, row] of [
  ["section-quotation", "c6e14d4", "ми / шуску / зой / .куот. / I'm John / .куот."],
  ["section-erasure", "c19e13d5", "ми / шуску / зой / фъ. / gy. / .фъ. / си / зо / .джан."],
]) {
  test(`${engine}: copy quoted text in ${id}`, { skip: !appUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const page = await browser.newPage();
    await page.goto(new URL(`${basePath}/cukta/section/${section}#${id}`, appUrl).href);
    await waitForSection(page);
    const cells = page.locator(`figure#${id} tr.cll-ig-jbo`).first().locator("td");
    for (const [script, opener] of [["Cyrillic", "зой"], ["Zbalermorna", "\ued95\ueda8"]]) {
      await page.locator(`button[aria-label="${script} orthography"]:visible`).first().click();
      await cells.filter({ hasText: opener }).first().waitFor(WAIT);
      const words = [];
      for (const cell of await cells.all()) words.push((await copied(cell)).replaceAll("\u00a0", " "));
      if (script === "Cyrillic") assert.deepEqual(words, row.split(" / "));
      else {
        assert.equal(words[2], opener);
        assert.equal(words[4], row.split(" / ")[4]);
        if (words.length === 9) assert.equal(words[7], "\ued95\ueda3");
      }
    }
  });
}
