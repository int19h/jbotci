// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
// These rows are the settings and gimfi'i cases for issue #1470.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const storageKey = "jbotci.dialect-settings.v1";
const shapeMessage = "Use one name without spaces or parentheses. Do not start with + or -.";

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

function storedDialects(rows) {
  return JSON.stringify({
    "custom-dialects": rows.map((row) => ({
      name: row.name,
      definition: row.definition,
      "show-in-gentufa": row.show !== false,
    })),
    "hidden-builtin-gentufa-dialects": [],
  });
}

async function openApp(browser, path, seed) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 1000 } });
  await context.addInitScript(
    ({ storageKey, seed }) => {
      if (seed && localStorage.getItem(storageKey) == null) localStorage.setItem(storageKey, seed);
      const original = Storage.prototype.setItem;
      window.__dialectWrites = 0;
      window.__dialectWatch = false;
      Storage.prototype.setItem = function (name, value) {
        if (window.__dialectWatch && name === storageKey) window.__dialectWrites += 1;
        return original.call(this, name, value);
      };
    },
    { storageKey, seed: seed ?? null },
  );
  const page = await context.newPage();
  const traps = [];
  watchPage(page, traps);
  await page.goto(new URL(path, baseUrl).href);
  return { context, page, traps };
}

function watchPage(page, traps) {
  page.on("pageerror", (error) => traps.push(String(error)));
  page.on("console", (message) => {
    const text = message.text();
    if (/panic|unreachable|trap/i.test(text)) traps.push(text);
  });
}

function assertNoTraps(traps) {
  assert.deepEqual(traps, []);
}

function customRows(page) {
  return page
    .locator(".settings-dialect-list-group")
    .filter({ has: page.locator(".settings-dialect-list-heading", { hasText: "Custom" }) })
    .locator("button.settings-dialect-list-item");
}

function nameField(page) {
  return page.locator('input[aria-label="Dialect name"]');
}

function definitionField(page) {
  return page.locator('textarea[aria-label="Dialect definition"]');
}

async function armWrites(page) {
  await page.evaluate(() => {
    window.__dialectWrites = 0;
    window.__dialectWatch = true;
  });
}

async function writeCount(page) {
  return page.evaluate(() => window.__dialectWrites);
}

async function savedDialects(page) {
  return page.evaluate((storageKey) => JSON.parse(localStorage.getItem(storageKey)), storageKey);
}

async function setupPair(page, peerDefinition = "(custom-1)") {
  await page.locator('button[aria-label="Add custom dialect"]').click();
  const definition = definitionField(page);
  await definition.waitFor();
  await definition.fill("(cbm)");
  await page.locator(".settings-dialect-validation.is-ok").waitFor();
  await page.locator('button[aria-label="Add custom dialect"]').click();
  await definition.fill(peerDefinition);
  await page.locator(".settings-dialect-validation.is-ok").waitFor();
  await customRows(page).nth(0).click();
  await page.waitForFunction(
    () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-1",
  );
  await armWrites(page);
}

async function pickerNames(page) {
  await page.goto(new URL("/gentufa?text=mi", baseUrl).href);
  await page.locator("button.gentufa-dialect-label").click({ timeout: 120000 });
  await page.locator(".gentufa-dialect-picker").waitFor();
  return page.locator(".gentufa-dialect-picker-row span").allInnerTexts();
}

test("a dialect rename stays on one row until Enter or blur", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await setupPair(page);
    const name = nameField(page);
    await name.fill("");
    assert.equal(await name.getAttribute("readonly"), null);
    assert.equal(await name.getAttribute("aria-invalid"), "true");
    assert.equal(await page.locator(".settings-dialect-validation").innerText(), "Dialect name is required.");
    assert.equal(await customRows(page).nth(0).innerText(), "custom-1");
    let typed = "";
    for (const character of "personal") {
      typed += character;
      await name.fill(typed);
      assert.equal(await name.inputValue(), typed);
      assert.equal(await name.getAttribute("readonly"), null);
      assert.equal(await customRows(page).nth(0).innerText(), "custom-1");
      assert.equal(await writeCount(page), 0);
    }
    await name.press("Escape");
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-1",
    );
    await name.press("Tab");
    assert.equal(await name.inputValue(), "custom-1");
    assert.equal(await writeCount(page), 0);
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
      { name: "custom-1", definition: "(cbm)" },
      { name: "custom-2", definition: "(custom-1)" },
    ])));
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("Enter trims one dialect name and rewrites only its references", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await setupPair(page);
    const name = nameField(page);
    await name.fill(" personal ");
    assert.equal(await writeCount(page), 0);
    await name.press("Enter");
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "personal",
    );
    await name.press("Tab");
    assert.equal(await writeCount(page), 1);
    assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "true");
    const saved = await savedDialects(page);
    assert.deepEqual(saved, JSON.parse(storedDialects([
      { name: "personal", definition: "(cbm)" },
      { name: "custom-2", definition: "(personal)" },
    ])));
    await page.reload();
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "personal",
    );
    assert.deepEqual(await savedDialects(page), saved);
    assert.equal(await definitionField(page).inputValue(), "(cbm)");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("an unchanged trim does not rewrite an empty dialect list", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await setupPair(page, "()");
    const name = nameField(page);
    await name.fill(" custom-1 ");
    await name.press("Enter");
    assert.equal(await name.inputValue(), "custom-1");
    assert.equal(await writeCount(page), 0);
    assert.equal((await savedDialects(page))["custom-dialects"][1].definition, "()");
    await name.fill("x");
    await name.press("Enter");
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "x",
    );
    assert.equal(await writeCount(page), 1);
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
      { name: "x", definition: "(cbm)" },
      { name: "custom-2", definition: "()" },
    ])));
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("an invalid dialect name stays in the field and is not saved", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const cases = [
    ["", "Dialect name is required."],
    ["cbm", "Builtin dialect names are read-only."],
    [" custom-2 ", "Dialect names must be unique."],
  ];
  for (const [typed, message] of cases) {
      const { context, page, traps } = await openApp(browser, "/settings");
      try {
        await setupPair(page);
        const name = nameField(page);
        await name.fill(typed);
        assert.equal(await page.locator(".settings-dialect-validation").innerText(), message);
        assert.equal(await name.getAttribute("aria-invalid"), "true");
        await name.press("Enter");
        await name.press("Tab");
        assert.equal(await name.inputValue(), typed);
        assert.equal(await page.locator(".settings-dialect-validation").innerText(), message);
        assert.equal(await writeCount(page), 0);
        assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
          { name: "custom-1", definition: "(cbm)" },
          { name: "custom-2", definition: "(custom-1)" },
        ])));
        assertNoTraps(traps);
      } finally {
        await context.close();
      }
    }
});

test("an unusable dialect name is rejected and a slash name stays out of the picker", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await setupPair(page);
    const name = nameField(page);
    for (const typed of ["my dialect", "a(b)", "+", "-x", "+CBM"]) {
      await name.fill(typed);
      assert.equal(await page.locator(".settings-dialect-validation").innerText(), shapeMessage);
      assert.equal(await writeCount(page), 0);
    }
    await name.fill("A/b");
    await customRows(page).nth(1).click();
    await page.waitForFunction(
      () => document.querySelector('textarea[aria-label="Dialect definition"]').value === "(A/b)",
    );
    assert.equal(await name.inputValue(), "custom-2");
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
      { name: "A/b", definition: "(cbm)" },
      { name: "custom-2", definition: "(A/b)" },
    ])));
    const names = await pickerNames(page);
    assert.equal(names.includes("A/b"), false);
    assert.equal(names.includes("cbm"), true);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("Tab and Add apply a valid dialect draft, and Add reuses the freed name", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await setupPair(page);
    const name = nameField(page);
    await name.fill("personal");
    assert.equal(await writeCount(page), 0);
    await name.press("Tab");
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "personal",
    );
    assert.equal(await writeCount(page), 1);
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
      { name: "personal", definition: "(cbm)" },
      { name: "custom-2", definition: "(personal)" },
    ])));
    assertNoTraps(traps);
  } finally {
    await context.close();
  }

  const added = await openApp(browser, "/settings");
  try {
    await setupPair(added.page);
    await nameField(added.page).fill("personal");
    await added.page.locator('button[aria-label="Add custom dialect"]').click();
    await added.page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-1",
    );
    assert.equal(await definitionField(added.page).inputValue(), "()");
    assert.equal(await customRows(added.page).nth(2).getAttribute("aria-pressed"), "true");
    assert.deepEqual(await savedDialects(added.page), JSON.parse(storedDialects([
      { name: "personal", definition: "(cbm)" },
      { name: "custom-2", definition: "(personal)" },
      { name: "custom-1", definition: "()" },
    ])));
    assertNoTraps(added.traps);
  } finally {
    await added.context.close();
  }
});

test("a duplicate dialect draft is discarded before another row or Add", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const original = JSON.parse(storedDialects([
    { name: "custom-1", definition: "(cbm)" },
    { name: "custom-2", definition: "(custom-1)" },
  ]));
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await setupPair(page);
    await nameField(page).fill("custom-2");
    await customRows(page).nth(1).click();
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-2",
    );
    assert.equal(await writeCount(page), 0);
    assert.equal(await definitionField(page).inputValue(), "(custom-1)");
    assert.deepEqual(await savedDialects(page), original);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }

  const added = await openApp(browser, "/settings");
  try {
    await setupPair(added.page);
    await nameField(added.page).fill("custom-2");
    await added.page.locator('button[aria-label="Add custom dialect"]').click();
    await added.page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-3",
    );
    assert.equal(await definitionField(added.page).inputValue(), "()");
    assert.deepEqual(await savedDialects(added.page), JSON.parse(storedDialects([
      { name: "custom-1", definition: "(cbm)" },
      { name: "custom-2", definition: "(custom-1)" },
      { name: "custom-3", definition: "()" },
    ])));
    assertNoTraps(added.traps);
  } finally {
    await added.context.close();
  }
});

test("Delete discards a dialect draft and removes only that row", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const remaining = JSON.parse(storedDialects([
    { name: "custom-2", definition: "(custom-1)" },
  ]));
  for (const typed of ["personal", "custom-2"]) {
      const { context, page, traps } = await openApp(browser, "/settings");
      try {
        await setupPair(page);
        await nameField(page).fill(typed);
        await page.locator('button[aria-label="Delete custom dialect"]').click();
        await page.waitForFunction(
          () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-2",
        );
        assert.equal(await definitionField(page).inputValue(), "(custom-1)");
        assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "true");
        assert.equal(await customRows(page).count(), 1);
        assert.deepEqual(await savedDialects(page), remaining);
        assertNoTraps(traps);
      } finally {
        await context.close();
      }
    }
});

test("duplicate dialect rows are edited by position", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const seed = storedDialects([
    { name: "a", definition: "(cbm)" },
    { name: "a", definition: "(case-insensitive)" },
    { name: "b", definition: "(a)" },
  ]);
  const { context, page, traps } = await openApp(browser, "/settings", seed);
  try {
    await customRows(page).nth(1).waitFor();
    await customRows(page).nth(1).click();
    const rows = customRows(page);
    assert.equal(await rows.nth(0).getAttribute("aria-pressed"), "false");
    assert.equal(await rows.nth(1).getAttribute("aria-pressed"), "true");
    assert.equal(await rows.nth(2).getAttribute("aria-pressed"), "false");
    await definitionField(page).fill("()");
    await page.locator("label.settings-dialect-gentufa-toggle input").click();
    await page.waitForFunction((storageKey) => {
      const saved = JSON.parse(localStorage.getItem(storageKey));
      const second = saved["custom-dialects"][1];
      return second.definition === "()" && second["show-in-gentufa"] === false;
    }, storageKey);
    assert.equal(await rows.nth(1).getAttribute("aria-pressed"), "true");
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
      { name: "a", definition: "(cbm)" },
      { name: "a", definition: "()", show: false },
      { name: "b", definition: "(a)" },
    ])));
    const picker = await context.newPage();
    watchPage(picker, traps);
    await picker.goto(new URL("/gentufa?text=mi", baseUrl).href);
    await picker.locator("button.gentufa-dialect-label").click({ timeout: 120000 });
    await picker.locator(".gentufa-dialect-picker").waitFor();
    const before = await picker.locator(".gentufa-dialect-picker-row span").allInnerTexts();
    assert.equal(before.includes("a"), true);
    assert.equal(before.includes("b"), true);
    await picker.close();
    await page.locator('button[aria-label="Delete custom dialect"]').click();
    await page.waitForFunction(
      () => document.querySelector('textarea[aria-label="Dialect definition"]').value === "(cbm)",
    );
    assert.equal(await nameField(page).inputValue(), "a");
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects([
      { name: "a", definition: "(cbm)" },
      { name: "b", definition: "(a)" },
    ])));
    assertNoTraps(traps);
  } finally {
    await context.close();
  }

  const repairSeed = storedDialects([
    { name: "a", definition: "(cbm)" },
    { name: "a", definition: "(case-insensitive)" },
    { name: "b", definition: "(cbm)" },
  ]);
  for (const [index, typed, expected] of [
      [0, "x", [
        { name: "x", definition: "(cbm)" },
        { name: "a", definition: "(case-insensitive)" },
        { name: "b", definition: "(x)" },
      ]],
      [1, "x", [
        { name: "a", definition: "(cbm)" },
        { name: "x", definition: "(case-insensitive)" },
        { name: "b", definition: "(a)" },
      ]],
    ]) {
      const opened = await openApp(browser, "/settings", seed);
      try {
        await opened.page.locator('input[aria-label="Dialect name"]').waitFor();
        if (index !== 0) {
          await customRows(opened.page).nth(index).click();
          await opened.page.waitForFunction((index) => {
            const custom = [...document.querySelectorAll(".settings-dialect-list-group")].find(
              (group) => group.querySelector(".settings-dialect-list-heading")?.textContent?.trim() === "Custom",
            );
            return custom?.querySelectorAll("button.settings-dialect-list-item")[index]?.getAttribute("aria-pressed") === "true";
          }, index);
        }
        const name = nameField(opened.page);
        await name.fill(typed);
        await name.press("Enter");
        await opened.page.waitForFunction(
          (typed) => document.querySelector('input[aria-label="Dialect name"]').value === typed,
          typed,
        );
        assert.deepEqual(await savedDialects(opened.page), JSON.parse(storedDialects(expected)));
        assertNoTraps(opened.traps);
      } finally {
        await opened.context.close();
      }
    }
    for (const typed of ["", "cbm"]) {
      const opened = await openApp(browser, "/settings", repairSeed);
      try {
        const name = nameField(opened.page);
        await name.waitFor();
        await name.fill(typed);
        await name.press("Enter");
        await name.press("Tab");
        assert.equal(await name.inputValue(), typed);
        assert.deepEqual(await savedDialects(opened.page), JSON.parse(repairSeed));
        assertNoTraps(opened.traps);
      } finally {
        await opened.context.close();
      }
    }
});
