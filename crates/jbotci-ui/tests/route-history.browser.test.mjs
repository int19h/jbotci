// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const presetLanguages = ["cmn", "hin", "eng", "spa", "rus", "ara"];
const presetWords = ["mlatu", "gato", "kat", "gato", "kot", "kat"];

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function openAndFollowLink(browser, fromPath, fromReadySelector, targetPath) {
  const context = await browser.newContext({ viewport: { width: 1200, height: 1000 } });
  await context.addInitScript(() => {
    window.__historyEvents = [];
    for (const method of ["replaceState", "pushState"]) {
      const original = history[method];
      history[method] = function (...args) {
        window.__historyEvents.push({
          kind: method,
          url: args[2] == null ? "" : String(args[2]),
        });
        return original.apply(this, args);
      };
    }
    window.addEventListener("popstate", () => {
      window.__historyEvents.push({
        kind: "popstate",
        url: `${location.pathname}${location.search}${location.hash}`,
      });
    });
  });
  const page = await context.newPage();
  const traps = [];
  page.on("pageerror", (error) => traps.push(String(error)));
  page.on("console", (message) => {
    const text = message.text();
    if (/panic|unreachable|trap/i.test(text)) traps.push(text);
  });

  await page.goto(new URL(fromPath, baseUrl).href);
  await page.locator(fromReadySelector).first().waitFor({ timeout: 120000 });
  await page.evaluate((href) => {
    window.__routeHistoryStartDocument = true;
    const link = document.createElement("a");
    link.id = "route-history-test-link";
    link.href = href;
    link.textContent = "Open route";
    document.body.appendChild(link);
  }, targetPath);
  await page.locator("#route-history-test-link").click();
  await page.waitForFunction(() => !window.__routeHistoryStartDocument, null, { timeout: 60000 });
  return { context, page, traps };
}

async function historyEvents(page) {
  return page.evaluate(() => (window.__historyEvents || []).slice());
}

async function clearHistoryEvents(page) {
  await page.evaluate(() => {
    if (window.__historyEvents) window.__historyEvents.length = 0;
  });
}

async function typeRealKeys(locator, text) {
  await locator.click();
  const current = await locator.inputValue();
  if (current.length > 0) {
    await locator.press("ControlOrMeta+a");
    await locator.press("Backspace");
  }
  await locator.pressSequentially(text);
}

async function waitForSixBlankPresetRows(page) {
  await page.waitForFunction(
    (expectedLanguages) => {
      const langs = [...document.querySelectorAll("input.gimfihi-lang-input")].map((input) => input.value);
      const words = [...document.querySelectorAll("input.gimfihi-word-input")].map((input) => input.value);
      return (
        langs.length === expectedLanguages.length &&
        langs.every((value, index) => value === expectedLanguages[index]) &&
        words.length === expectedLanguages.length &&
        words.every((value) => value === "")
      );
    },
    presetLanguages,
    { timeout: 120000 },
  );
}

async function assertBlankPresetFormAndShapes(page) {
  await waitForSixBlankPresetRows(page);
  const shapes = await page.locator('.gimfihi-shape-toggle input[type="checkbox"]').evaluateAll((boxes) =>
    boxes.map((box) => box.checked),
  );
  assert.deepEqual(shapes, [true, true]);
  assert.deepEqual(new URL(page.url()).searchParams.getAll("shape"), []);
  assert.equal(await page.locator("button.gimfihi-candidate-button").count(), 0);
}

for (const barePath of ["/gimfihi", "/gimfihi?preset=1995"]) {
  test(
    `${engine}: one Back leaves ${barePath} and Forward restores six blank rows and both shapes`,
    { skip: !baseUrl },
    async (t) => {
      const browser = await launch();
      t.after(() => browser.close());
      const { context, page, traps } = await openAndFollowLink(
        browser,
        "/settings",
        ".settings-page",
        barePath,
      );
      try {
        await page.waitForFunction(
          () => location.search.includes("preset=1995") && location.search.includes("source="),
          null,
          { timeout: 120000 },
        );
        await assertBlankPresetFormAndShapes(page);
        await page.waitForTimeout(300);

        const arrivalEvents = await historyEvents(page);
        assert.deepEqual(
          arrivalEvents.filter((event) => event.kind === "pushState"),
          [],
          `arrival at ${barePath} must not push a second history entry: ${JSON.stringify(arrivalEvents)}`,
        );
        assert.equal(
          arrivalEvents.filter((event) => event.kind === "replaceState" && event.url.includes("source=")).length,
          1,
          `arrival at ${barePath} must replace the entry once with preset rows: ${JSON.stringify(arrivalEvents)}`,
        );

        await page.goBack();
        await page.waitForFunction(() => location.pathname === "/settings", null, { timeout: 30000 });
        await page.locator(".settings-page").waitFor({ timeout: 30000 });

        await page.goForward();
        await page.waitForFunction(() => location.pathname === "/gimfihi", null, { timeout: 30000 });
        await assertBlankPresetFormAndShapes(page);
        await page.waitForTimeout(300);

        const forwardEvents = await historyEvents(page);
        assert.deepEqual(
          forwardEvents.filter((event) => event.kind === "pushState"),
          [],
          `Forward to ${barePath} must not push: ${JSON.stringify(forwardEvents)}`,
        );
        assert.deepEqual(traps, []);
      } finally {
        await context.close();
      }
    },
  );

  test(
    `${engine}: ${barePath} Generate, Back twice, Forward twice keeps words and klato without extra push`,
    { skip: !baseUrl },
    async (t) => {
      const browser = await launch();
      t.after(() => browser.close());
      const { context, page, traps } = await openAndFollowLink(
        browser,
        "/settings",
        ".settings-page",
        barePath,
      );
      try {
        await page.waitForFunction(
          () => location.search.includes("preset=1995") && location.search.includes("source="),
          null,
          { timeout: 120000 },
        );
        await assertBlankPresetFormAndShapes(page);
        const arrivalEvents = await historyEvents(page);
        assert.deepEqual(
          arrivalEvents.filter((event) => event.kind === "pushState"),
          [],
          JSON.stringify(arrivalEvents),
        );

        const words = page.locator("input.gimfihi-word-input");
        for (let index = 0; index < presetWords.length; index += 1) {
          await typeRealKeys(words.nth(index), presetWords[index]);
        }
        await page.locator("button.gimfihi-generate-button").click();
        await page.waitForFunction(
          () => {
            const firstRow = document.querySelector(".gimfihi-results-table tbody tr");
            return firstRow && firstRow.textContent.includes("klato") && firstRow.textContent.includes("0.69245");
          },
          null,
          { timeout: 180000 },
        );

        await clearHistoryEvents(page);
        await page.goBack();
        await assertBlankPresetFormAndShapes(page);
        await page.waitForTimeout(300);
        const back1Events = await historyEvents(page);
        assert.deepEqual(
          back1Events.filter((event) => event.kind === "pushState"),
          [],
          `Back 1 must not push: ${JSON.stringify(back1Events)}`,
        );

        await page.goBack();
        await page.waitForFunction(() => location.pathname === "/settings", null, { timeout: 30000 });
        await page.locator(".settings-page").waitFor({ timeout: 30000 });

        await page.goForward();
        await page.waitForFunction(() => location.pathname === "/gimfihi", null, { timeout: 30000 });
        await assertBlankPresetFormAndShapes(page);
        await page.waitForTimeout(300);
        const forward1Events = await historyEvents(page);
        assert.deepEqual(
          forward1Events.filter((event) => event.kind === "pushState"),
          [],
          `Forward 1 must not push: ${JSON.stringify(forward1Events)}`,
        );

        await clearHistoryEvents(page);
        await page.goForward();
        await page.waitForFunction(
          (expectedWords) => {
            const wordInputs = [...document.querySelectorAll("input.gimfihi-word-input")].map((input) => input.value);
            const firstRow = document.querySelector(".gimfihi-results-table tbody tr");
            return (
              wordInputs.length === expectedWords.length &&
              wordInputs.every((value, index) => value === expectedWords[index]) &&
              firstRow &&
              firstRow.textContent.includes("klato") &&
              firstRow.textContent.includes("0.69245")
            );
          },
          presetWords,
          { timeout: 180000 },
        );
        await page.waitForTimeout(300);
        const forward2Events = await historyEvents(page);
        assert.deepEqual(
          forward2Events.filter((event) => event.kind === "pushState"),
          [],
          `Forward 2 must not push: ${JSON.stringify(forward2Events)}`,
        );
        assert.deepEqual(traps, []);
      } finally {
        await context.close();
      }
    },
  );
}

test(
  `${engine}: /gimfihi?preset= keeps zero source rows and adds no visit`,
  { skip: !baseUrl },
  async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const { context, page, traps } = await openAndFollowLink(
      browser,
      "/settings",
      ".settings-page",
      "/gimfihi?preset=",
    );
    try {
      await page.locator(".gimfihi-preset-control select").waitFor({ timeout: 120000 });
      await page.waitForTimeout(400);
      assert.equal(await page.locator(".gimfihi-preset-control select").inputValue(), "");
      assert.equal(await page.locator("tr.gimfihi-source-row:not(.gimfihi-add-row)").count(), 0);
      const events = await historyEvents(page);
      assert.deepEqual(
        events.filter((event) => event.kind === "pushState"),
        [],
        JSON.stringify(events),
      );
      await page.goBack();
      await page.waitForFunction(() => location.pathname === "/settings", null, { timeout: 30000 });
      await page.locator(".settings-page").waitFor({ timeout: 30000 });
      assert.deepEqual(traps, []);
    } finally {
      await context.close();
    }
  },
);

test(
  `${engine}: /gimfihi?preset=1995&source=cmn::mlatu keeps one source row and adds no visit`,
  { skip: !baseUrl },
  async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const { context, page, traps } = await openAndFollowLink(
      browser,
      "/settings",
      ".settings-page",
      "/gimfihi?preset=1995&source=cmn::mlatu",
    );
    try {
      await page.locator("input.gimfihi-lang-input").first().waitFor({ timeout: 120000 });
      await page.locator(".dictionary-error").waitFor({ timeout: 120000 });
      await page.waitForTimeout(400);
      assert.equal(await page.locator(".gimfihi-preset-control select").inputValue(), "1995");
      assert.equal(await page.locator("tr.gimfihi-source-row:not(.gimfihi-add-row)").count(), 1);
      assert.equal(await page.locator("input.gimfihi-lang-input").first().inputValue(), "cmn");
      assert.equal(await page.locator("input.gimfihi-word-input").first().inputValue(), "mlatu");
      const events = await historyEvents(page);
      assert.deepEqual(
        events.filter((event) => event.kind === "pushState"),
        [],
        JSON.stringify(events),
      );
      await page.goBack();
      await page.waitForFunction(() => location.pathname === "/settings", null, { timeout: 30000 });
      await page.locator(".settings-page").waitFor({ timeout: 30000 });
      assert.deepEqual(traps, []);
    } finally {
      await context.close();
    }
  },
);

for (const routeCase of [
  { name: "root (/)", fromPath: "/settings", fromReady: ".settings-page", targetPath: "/", targetReady: ".vlacku-page" },
  { name: "vlacku", fromPath: "/settings", fromReady: ".settings-page", targetPath: "/vlacku", targetReady: ".vlacku-page" },
  { name: "cukta", fromPath: "/settings", fromReady: ".settings-page", targetPath: "/cukta", targetReady: ".spa-cukta-page" },
  { name: "gentufa", fromPath: "/settings", fromReady: ".settings-page", targetPath: "/gentufa", targetReady: ".spa-gentufa-page" },
  { name: "gimfihi", fromPath: "/settings", fromReady: ".settings-page", targetPath: "/gimfihi", targetReady: ".gimfihi-page" },
  { name: "settings", fromPath: "/vlacku", fromReady: ".vlacku-page", targetPath: "/settings", targetReady: ".settings-page" },
]) {
  test(
    `${engine}: one Back leaves shortest address for ${routeCase.name}`,
    { skip: !baseUrl },
    async (t) => {
      const browser = await launch();
      t.after(() => browser.close());
      const { context, page, traps } = await openAndFollowLink(
        browser,
        routeCase.fromPath,
        routeCase.fromReady,
        routeCase.targetPath,
      );
      try {
        await page.locator(routeCase.targetReady).first().waitFor({ timeout: 120000 });
        if (routeCase.targetPath === "/gimfihi") {
          await page.waitForFunction(
            () => location.search.includes("preset=1995") && location.search.includes("source="),
            null,
            { timeout: 120000 },
          );
        }
        // Exceed the dictionary URL debounce window (450 ms) before checking history writes.
        await page.waitForTimeout(700);
        const events = await historyEvents(page);
        assert.deepEqual(
          events.filter((event) => event.kind === "pushState"),
          [],
          `visiting ${routeCase.targetPath} must not push an extra history entry: ${JSON.stringify(events)}`,
        );
        await page.goBack();
        await page.waitForFunction(
          (expectedPath) => location.pathname === expectedPath,
          routeCase.fromPath,
          { timeout: 30000 },
        );
        await page.locator(routeCase.fromReady).first().waitFor({ timeout: 30000 });
        assert.deepEqual(traps, []);
      } finally {
        await context.close();
      }
    },
  );
}

test(`${engine}: returning to gimfihi restores the preset selector`, { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openAndFollowLink(
    browser,
    "/settings",
    ".settings-page",
    "/gimfihi?preset=1987&scorer=phonetic&check-collisions=none",
  );
  try {
    const preset = page.locator(".gimfihi-preset-control select");
    await preset.waitFor({ timeout: 120000 });
    await page.waitForFunction(() => location.search.includes("source="), null, { timeout: 120000 });
    assert.equal(await preset.inputValue(), "1987");
    await page.getByRole("link", { name: "Settings" }).click();
    await page.locator(".settings-page").waitFor({ timeout: 30000 });
    await page.goBack();
    await preset.waitFor({ timeout: 30000 });
    await page.waitForFunction(
      () => document.querySelector(".gimfihi-preset-control select")?.value === "1987",
      null,
      { timeout: 10000 },
    );
    assert.equal(await page.locator(".gimfihi-scorer-control select").inputValue(), "phonetic");
    assert.equal(await page.locator(".gimfihi-collision-control select").inputValue(), "none");
    assert.deepEqual(traps, []);
  } finally {
    await context.close();
  }
});
