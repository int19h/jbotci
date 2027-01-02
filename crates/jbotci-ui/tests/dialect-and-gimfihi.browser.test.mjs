// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
// These rows cover dialect settings and gimfi'i.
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

async function openApp(browser, path, seed, prepare) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 1000 } });
  if (prepare) await prepare(context);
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
  await page.getByRole("button", { name: "Add dialect", exact: true }).click();
  const definition = definitionField(page);
  await definition.waitFor();
  await definition.fill("(cbm)");
  await page.locator(".settings-dialect-validation.is-ok").waitFor();
  await page.getByRole("button", { name: "Add dialect", exact: true }).click();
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

async function aim(page, locator, xRatio, yRatio) {
  await locator.scrollIntoViewIfNeeded();
  const box = await locator.boundingBox();
  assert.ok(box);
  const x = Math.round(box.x + box.width * xRatio);
  const y = Math.round(box.y + box.height * yRatio);
  const viewport = page.viewportSize();
  assert.ok(viewport);
  assert.ok(x >= 0 && y >= 0 && x < viewport.width && y < viewport.height);
  return { x, y };
}

async function pressFixed(page, locator) {
  const { x, y } = await aim(page, locator, 0.5, 0.5);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.waitForTimeout(110);
  await page.mouse.up();
}

async function pressNearStart(page, locator) {
  const { x, y } = await aim(page, locator, 0.08, 0.12);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.waitForTimeout(110);
  await page.mouse.up();
}

async function pressAndReleaseOutside(page, locator) {
  const { x, y } = await aim(page, locator, 0.5, 0.5);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.waitForTimeout(110);
  await page.mouse.move(1, 1);
  await page.mouse.up();
}

function pairSeed() {
  return storedDialects([
    { name: "custom-1", definition: "()" },
    { name: "custom-2", definition: "()" },
  ]);
}

const round1LongName = "my-personal-dialect-used-in-my-long-example-texts";

async function openPair(browser, width) {
  const { context, page, traps } = await openApp(browser, "/settings", pairSeed());
  await page.setViewportSize({ width, height: 1000 });
  await customRows(page).nth(1).waitFor({ timeout: 120000 });
  await page.waitForFunction(
    () => document.querySelector('input[aria-label="Dialect name"]')?.value === "custom-1",
  );
  return { context, page, traps };
}

function builtinRows(page) {
  return page
    .locator(".settings-dialect-list-group")
    .filter({ has: page.locator(".settings-dialect-list-heading", { hasText: "Builtins" }) })
    .locator("button.settings-dialect-list-item");
}

async function focusedCustomIndex(page) {
  return page.evaluate(() => {
    const group = [...document.querySelectorAll(".settings-dialect-list-group")].find(
      (item) => item.querySelector(".settings-dialect-list-heading")?.textContent?.trim() === "Custom",
    );
    const buttons = [...(group?.querySelectorAll("button.settings-dialect-list-item") ?? [])];
    return buttons.indexOf(document.activeElement);
  });
}

async function draftUnsavedName(page, value) {
  const name = nameField(page);
  await name.click();
  await name.fill(value);
  assert.equal(await customRows(page).nth(0).innerText(), "custom-1");
}

async function eachWidth(run) {
  const failures = [];
  for (const width of [1280, 720]) {
    try {
      await run(width);
    } catch (error) {
      failures.push(`${width}px: ${error.message}`);
    }
  }
  assert.deepEqual(failures, []);
}

async function draftShortDialectName(page) {
  const longName = "my-personal-dialect-used-in-my-long-example-texts";
  await page.getByRole("button", { name: "Add dialect", exact: true }).click();
  await page.getByRole("button", { name: "Add dialect", exact: true }).click();
  await customRows(page).nth(0).click();
  const name = nameField(page);
  await name.waitFor();
  await name.fill(longName);
  await name.press("Enter");
  await page.waitForFunction(
    (longName) => {
      const group = [...document.querySelectorAll(".settings-dialect-list-group")].find(
        (item) => item.querySelector(".settings-dialect-list-heading")?.textContent?.trim() === "Custom",
      );
      return group?.querySelector("button.settings-dialect-list-item")?.textContent === longName;
    },
    longName,
  );
  await name.fill("short");
  assert.equal(await customRows(page).nth(0).innerText(), longName);
}

async function pickerNameCount(context, traps, name) {
  const page = await context.newPage();
  watchPage(page, traps);
  try {
    await page.goto(new URL("/gentufa?text=mi", baseUrl).href);
    await page.locator("button.gentufa-dialect-label").click({ timeout: 120000 });
    await page.locator(".gentufa-dialect-picker").waitFor();
    const names = await page.locator(".gentufa-dialect-picker-row span").allInnerTexts();
    return names.filter((item) => item === name).length;
  } finally {
    await page.close();
  }
}

function holdGimfihiDispatch(context) {
  return context.addInitScript(() => {
    const send = Worker.prototype.postMessage;
    window.__gimfihiSent = [];
    window.__gimfihiHold = false;
    window.__gimfihiRelease = null;
    Worker.prototype.postMessage = function (message, ...args) {
      const requestJson = message && message.requestJson;
      if (typeof requestJson === "string" && requestJson.includes("gimfihi-page")) {
        window.__gimfihiSent.push(JSON.parse(requestJson).state);
        if (window.__gimfihiHold) {
          window.__gimfihiRelease = () => send.call(this, message, ...args);
          return;
        }
      }
      return send.call(this, message, ...args);
    };
  });
}

async function reopenSavedDialects(page, rows) {
  const settings = new URL("/settings", baseUrl).href;
  if (new URL(page.url()).pathname !== "/settings") {
    await page.goto(settings);
  } else {
    await page.reload();
  }
  await customRows(page).nth(0).waitFor({ timeout: 120000 });
  assert.equal(await customRows(page).count(), rows.length);
  for (let index = 0; index < rows.length; index += 1) {
    const row = rows[index];
    const label = row.name.trim() === "" ? "(unnamed)" : row.name.trim();
    await customRows(page).nth(index).click();
    await page.waitForFunction(
      ({ name, definition }) => {
        const nameInput = document.querySelector('input[aria-label="Dialect name"]');
        const definitionInput = document.querySelector('textarea[aria-label="Dialect definition"]');
        return nameInput
          && nameInput.readOnly === false
          && nameInput.value === name
          && definitionInput
          && definitionInput.value === definition;
      },
      { name: row.name, definition: row.definition },
    );
    assert.equal(await customRows(page).nth(index).innerText(), label);
    assert.equal(await customRows(page).nth(index).getAttribute("aria-pressed"), "true");
    const toggle = page.locator("label.settings-dialect-gentufa-toggle input");
    if (await toggle.isEnabled()) {
      assert.equal(await toggle.isChecked(), row.show !== false);
    }
  }
  assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(rows)));
}

test("IPA reference keeps keyboard focus inside the modal", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/gimfihi");
  try {
    const opener = page.getByRole("button", { name: "Open IPA input quick reference" });
    const dialog = page.getByRole("dialog", { name: "IPA input quick reference" });
    const close = dialog.getByRole("button", { name: "Close IPA input quick reference" });
    const inside = () => dialog.evaluate((el) => document.activeElement === document.body || el.contains(document.activeElement));
    await opener.focus();
    await page.evaluate(() => {
      window.__modalFocusEscapes = [];
      document.addEventListener("focusin", (event) => {
        if (!event.target.closest("dialog:modal")) window.__modalFocusEscapes.push(event.target.id || event.target.tagName);
      });
    });
    await page.keyboard.press("Enter");
    await page.keyboard.press("Shift+Tab");
    await dialog.waitFor();
    await page.waitForFunction(() => document.querySelector("dialog:modal"));
    assert.deepEqual(await page.evaluate(() => window.__modalFocusEscapes), []);
    await close.focus();
    await page.waitForFunction(() => document.activeElement?.id === "gimfihi-ipa-help-close");
    assert.equal(await dialog.evaluate((el) => el.matches(":modal")), true);
    await page.keyboard.press("Tab");
    assert.equal(await inside(), true);
    await page.keyboard.press("Shift+Tab");
    assert.equal(await inside(), true);
    await dialog.getByText("Accepted symbols and classic-scoring reductions").click();
    await page.keyboard.press("Shift+Tab");
    assert.equal(await inside(), true);
    for (const shortcut of ["Control+f", "Meta+f"]) {
      await page.keyboard.press(shortcut);
      assert.equal(await inside(), true);
    }
    await close.focus();
    await dialog.evaluate((element) => {
      window.__nativeCloseEvents = [];
      for (const name of ["cancel", "close"]) element.addEventListener(name, () => window.__nativeCloseEvents.push(name));
    });
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });
    await page.waitForFunction(() => window.__nativeCloseEvents.includes("close"));
    assert.deepEqual(await page.evaluate(() => window.__nativeCloseEvents), ["cancel", "close"]);
    await page.waitForFunction(() => document.activeElement?.id === "gimfihi-ipa-help-trigger");
    await page.keyboard.press("Enter");
    await dialog.waitFor();
    await close.click();
    await dialog.waitFor({ state: "detached" });
    await page.waitForFunction(() => document.activeElement?.id === "gimfihi-ipa-help-trigger");
    await page.keyboard.press("Enter");
    await dialog.waitFor();
    await page.locator(".gimfihi-ipa-help-backdrop").click({ position: { x: 5, y: 5 } });
    await dialog.waitFor({ state: "detached" });
    await page.waitForFunction(() => document.activeElement?.id === "gimfihi-ipa-help-trigger");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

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
    const kept = [
      { name: "custom-1", definition: "(cbm)" },
      { name: "custom-2", definition: "(custom-1)" },
    ];
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(page, kept);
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
    const kept = [
      { name: "personal", definition: "(cbm)" },
      { name: "custom-2", definition: "(personal)" },
    ];
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(page, kept);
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
    const kept = [
      { name: "x", definition: "(cbm)" },
      { name: "custom-2", definition: "()" },
    ];
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(page, kept);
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
        const kept = [
          { name: "custom-1", definition: "(cbm)" },
          { name: "custom-2", definition: "(custom-1)" },
        ];
        assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(kept)));
        await reopenSavedDialects(page, kept);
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
    assert.equal(names.includes("be-keeps-place-numbers"), true);
    await reopenSavedDialects(page, [
      { name: "A/b", definition: "(cbm)" },
      { name: "custom-2", definition: "(A/b)" },
    ]);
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
    const kept = [
      { name: "personal", definition: "(cbm)" },
      { name: "custom-2", definition: "(personal)" },
    ];
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(page, kept);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }

  const added = await openApp(browser, "/settings");
  try {
    await setupPair(added.page);
    await nameField(added.page).fill("personal");
    await added.page.getByRole("button", { name: "Add dialect", exact: true }).click();
    await added.page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-1",
    );
    assert.equal(await definitionField(added.page).inputValue(), "()");
    assert.equal(await customRows(added.page).nth(2).getAttribute("aria-pressed"), "true");
    const kept = [
      { name: "personal", definition: "(cbm)" },
      { name: "custom-2", definition: "(personal)" },
      { name: "custom-1", definition: "()" },
    ];
    assert.deepEqual(await savedDialects(added.page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(added.page, kept);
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
    await reopenSavedDialects(page, [
      { name: "custom-1", definition: "(cbm)" },
      { name: "custom-2", definition: "(custom-1)" },
    ]);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }

  const added = await openApp(browser, "/settings");
  try {
    await setupPair(added.page);
    await nameField(added.page).fill("custom-2");
    await added.page.getByRole("button", { name: "Add dialect", exact: true }).click();
    await added.page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]').value === "custom-3",
    );
    assert.equal(await definitionField(added.page).inputValue(), "()");
    const kept = [
      { name: "custom-1", definition: "(cbm)" },
      { name: "custom-2", definition: "(custom-1)" },
      { name: "custom-3", definition: "()" },
    ];
    assert.deepEqual(await savedDialects(added.page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(added.page, kept);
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
        await reopenSavedDialects(page, [
          { name: "custom-2", definition: "(custom-1)" },
        ]);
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
    const kept = [
      { name: "a", definition: "(cbm)" },
      { name: "b", definition: "(a)" },
    ];
    assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(kept)));
    await reopenSavedDialects(page, kept);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }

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
        await reopenSavedDialects(opened.page, expected);
        assertNoTraps(opened.traps);
      } finally {
        await opened.context.close();
      }
    }
    for (const brokenName of ["", "cbm"]) {
      const seedRows = [
        { name: brokenName, definition: "(cbm)" },
        { name: "a", definition: "(case-insensitive)" },
        { name: "b", definition: "(cbm)" },
      ];
      const opened = await openApp(browser, "/settings", storedDialects(seedRows));
      try {
        const page = opened.page;
        await customRows(page).nth(2).waitFor();
        assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "true");
        if (brokenName === "") {
          assert.equal(await customRows(page).nth(0).innerText(), "(unnamed)");
        }
        const name = nameField(page);
        await name.waitFor();
        assert.equal(await name.getAttribute("readonly"), null);
        assert.equal(await name.inputValue(), brokenName);
        assert.equal(await definitionField(page).inputValue(), "(cbm)");
        assert.equal(await page.locator('textarea[aria-label="Builtin dialect definition"]').count(), 0);
        assert.equal(await page.locator('button[aria-label="Delete custom dialect"]').count(), 1);
        await customRows(page).nth(2).click();
        await page.waitForFunction(
          () => document.querySelector('input[aria-label="Dialect name"]')?.value === "b"
            && document.querySelector('textarea[aria-label="Dialect definition"]')?.value === "(cbm)",
        );
        await customRows(page).nth(0).click();
        await page.waitForFunction(
          (brokenName) => document.querySelector('input[aria-label="Dialect name"]')?.value === brokenName
            && document.querySelector('input[aria-label="Dialect name"]')?.readOnly === false,
          brokenName,
        );
        await nameField(page).fill("x");
        await nameField(page).press("Enter");
        await page.waitForFunction(
          () => document.querySelector('input[aria-label="Dialect name"]')?.value === "x",
        );
        await customRows(page).nth(2).click();
        await page.waitForFunction(
          () => document.querySelector('input[aria-label="Dialect name"]')?.value === "b"
            && document.querySelector('textarea[aria-label="Dialect definition"]')?.value === "(cbm)",
        );
        const expected = [
          { name: "x", definition: "(cbm)" },
          { name: "a", definition: "(case-insensitive)" },
          { name: "b", definition: "(cbm)" },
        ];
        assert.deepEqual(await savedDialects(page), JSON.parse(storedDialects(expected)));
        await reopenSavedDialects(page, expected);
        assertNoTraps(opened.traps);
      } finally {
        await opened.context.close();
      }
    }
});

async function assertCustomGimfihiResult(page) {
  const prefix = "/gimfihi?preset=&source=cmn%3A500%3Amlatu&source=hin%3A500%3Agato&";
  await page.waitForFunction(
    (prefix) => (location.pathname + location.search).startsWith(prefix),
    prefix,
    { timeout: 120000 },
  );
  await page.locator("button.gimfihi-candidate-button").nth(19).waitFor({ timeout: 120000 });
  assert.equal(await page.locator(".gimfihi-preset-control select").inputValue(), "");
  assert.equal(await page.locator("tr.gimfihi-source-row:not(.gimfihi-add-row)").count(), 2);
  assert.equal(await page.locator("input.gimfihi-lang-input").nth(0).inputValue(), "cmn");
  assert.equal(await page.locator("input.gimfihi-weight-number").nth(0).inputValue(), "500");
  assert.equal(await page.locator("input.gimfihi-word-input").nth(0).inputValue(), "mlatu");
  assert.equal(await page.locator("input.gimfihi-lang-input").nth(1).inputValue(), "hin");
  assert.equal(await page.locator("input.gimfihi-weight-number").nth(1).inputValue(), "500");
  assert.equal(await page.locator("input.gimfihi-word-input").nth(1).inputValue(), "gato");
  assert.equal(await page.locator("button.gimfihi-candidate-button").count(), 20);
  assert.equal(await page.locator(".spa-error").count(), 0);
}

test("a custom gimfihi link stays custom after reload", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/gimfihi?preset=1995");
  try {
    const preset = page.locator(".gimfihi-preset-control select");
    await preset.waitFor({ timeout: 120000 });
    await preset.selectOption("");
    await page.waitForFunction(
      () => document.querySelector(".gimfihi-preset-control select")?.value === "",
    );
    for (let step = 0; step < 4; step += 1) {
      const rows = page.locator("tr.gimfihi-source-row:not(.gimfihi-add-row)");
      const count = await rows.count();
      await rows.nth(count - 1).locator("button.gimfihi-delete-button").click();
      await page.waitForFunction(
        (expected) => document.querySelectorAll("tr.gimfihi-source-row:not(.gimfihi-add-row)").length === expected,
        count - 1,
      );
    }
    const first = page.locator("tr.gimfihi-source-row").nth(0);
    const second = page.locator("tr.gimfihi-source-row").nth(1);
    await first.locator("input.gimfihi-word-input").fill("mlatu");
    const firstWeight = first.locator("input.gimfihi-weight-number");
    await firstWeight.fill("500");
    await firstWeight.press("Tab");
    await second.locator("input.gimfihi-word-input").fill("gato");
    const secondWeight = second.locator("input.gimfihi-weight-number");
    await secondWeight.fill("500");
    await secondWeight.press("Tab");
    await page.locator("button.gimfihi-generate-button").click();
    await assertCustomGimfihiResult(page);
    await page.reload();
    await assertCustomGimfihiResult(page);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

const gimfihiStart =
  "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat";
const gimfihiForty =
  `${gimfihiStart}&count=40&highlight=glato`;

function firstSourceRow(page) {
  return page.locator("tr.gimfihi-source-row").nth(0);
}

async function setFirstSource(page, word, weight) {
  const row = firstSourceRow(page);
  await row.locator("input.gimfihi-word-input").fill(word);
  const weightInput = row.locator("input.gimfihi-weight-number");
  await weightInput.fill(weight);
  await weightInput.press("Tab");
  await page.waitForFunction(
    ({ word, weight }) => {
      const row = document.querySelector("tr.gimfihi-source-row");
      return row?.querySelector("input.gimfihi-word-input")?.value === word
        && row?.querySelector("input.gimfihi-weight-number")?.value === weight;
    },
    { word, weight },
  );
}

async function formControls(page) {
  return page.locator(".gimfihi-form").evaluate((form) =>
    Array.from(form.querySelectorAll("input, select, textarea, .gimfihi-shape-group button")).map((node) => ({
      tag: node.tagName,
      type: node.getAttribute("type"),
      className: node.className,
      value: "value" in node ? node.value : null,
      checked: node instanceof HTMLInputElement ? node.checked : null,
      pressed: node.getAttribute("aria-pressed"),
      text: node.tagName === "BUTTON" ? node.textContent : null,
    })),
  );
}

async function waitForGimfihiQuery(page, expected) {
  await page.waitForFunction(
    (expected) => {
      const params = new URL(location.href).searchParams;
      if (params.getAll("source")[0] !== expected.firstSource) return false;
      if (params.get("count") !== expected.count) return false;
      if (expected.highlight == null) {
        if (params.has("highlight")) return false;
      } else if (params.get("highlight") !== expected.highlight) {
        return false;
      }
      if (expected.noShapes && params.getAll("shape").length !== 0) return false;
      return true;
    },
    expected,
    { timeout: 120000 },
  );
}

async function assertOnlyPressed(page, word) {
  await page.waitForFunction(
    (word) => {
      const pressed = Array.from(
        document.querySelectorAll('button.gimfihi-candidate-button[aria-pressed="true"]'),
      );
      return pressed.length === 1 && pressed[0].textContent.trim() === word;
    },
    word,
    { timeout: 120000 },
  );
}

async function assertCandidateCount(page, count) {
  await page.locator("button.gimfihi-candidate-button").nth(count - 1).waitFor({ timeout: 120000 });
  assert.equal(await page.locator("button.gimfihi-candidate-button").count(), count);
}

test("a gimfihi result click keeps the typed draft", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, gimfihiStart);
  try {
    const glato = page.getByRole("button", { name: "glato", exact: true });
    await glato.waitFor({ timeout: 120000 });
    await setFirstSource(page, "gerku", "400");
    const beforeHighlight = await formControls(page);
    await glato.click();
    await waitForGimfihiQuery(page, {
      firstSource: "cmn::mlatu",
      highlight: "glato",
      count: "20",
      noShapes: true,
    });
    await assertOnlyPressed(page, "glato");
    assert.deepEqual(await formControls(page), beforeHighlight);
    assert.equal(await page.locator(".spa-error").count(), 0);

    await setFirstSource(page, "cukta", "401");
    const beforeLoadMore = await formControls(page);
    await page.locator("button.load-more-link").click();
    await waitForGimfihiQuery(page, {
      firstSource: "cmn::mlatu",
      highlight: "glato",
      count: "40",
      noShapes: true,
    });
    await assertCandidateCount(page, 40);
    await assertOnlyPressed(page, "glato");
    assert.deepEqual(await formControls(page), beforeLoadMore);

    await page.locator("button.gimfihi-generate-button").click();
    await waitForGimfihiQuery(page, {
      firstSource: "cmn:401:cukta",
      highlight: null,
      count: "20",
      noShapes: false,
    });
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-word-input").inputValue(), "cukta");
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-weight-number").inputValue(), "401");

    await firstSourceRow(page).locator("input.gimfihi-word-input").fill("gerku");
    await page.waitForFunction(
      () => document.querySelector("tr.gimfihi-source-row input.gimfihi-word-input")?.value === "gerku",
    );
    await page.goBack({ waitUntil: "commit" });
    await waitForGimfihiQuery(page, {
      firstSource: "cmn::mlatu",
      highlight: "glato",
      count: "40",
      noShapes: true,
    });
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-word-input").inputValue(), "mlatu");
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-weight-number").inputValue(), "347");
    await page.goForward({ waitUntil: "commit" });
    await waitForGimfihiQuery(page, {
      firstSource: "cmn:401:cukta",
      highlight: null,
      count: "20",
      noShapes: false,
    });
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-word-input").inputValue(), "cukta");
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-weight-number").inputValue(), "401");
    assert.equal(await page.locator(".spa-error").count(), 0);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("generate from a forty row gimfihi link resets count and highlight", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, gimfihiForty);
  try {
    await assertCandidateCount(page, 40);
    await assertOnlyPressed(page, "glato");
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-word-input").inputValue(), "mlatu");
    assert.equal(await firstSourceRow(page).locator("input.gimfihi-weight-number").inputValue(), "347");
    await setFirstSource(page, "cukta", "401");
    await page.locator("button.gimfihi-generate-button").click();
    await waitForGimfihiQuery(page, {
      firstSource: "cmn:401:cukta",
      highlight: null,
      count: "20",
      noShapes: false,
    });
    assert.equal(await page.locator(".spa-error").count(), 0);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("a 110 ms press on the next dialect row selects that row", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await draftShortDialectName(page);
    await pressFixed(page, customRows(page).nth(1));
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]')?.value === "custom-2",
      null,
      { timeout: 3000 },
    );
    assert.equal(await customRows(page).nth(0).innerText(), "short");
    assert.equal(await customRows(page).nth(1).getAttribute("aria-pressed"), "true");
    assert.equal(await customRows(page).count(), 2);
    const saved = await savedDialects(page);
    assert.equal(saved["custom-dialects"][0].name, "short");
    assert.equal(saved["custom-dialects"][1].name, "custom-2");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("a 110 ms press on Add appends the freed dialect name", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    await draftShortDialectName(page);
    await pressFixed(page, page.getByRole("button", { name: "Add dialect", exact: true }));
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]')?.value === "custom-1",
      null,
      { timeout: 3000 },
    );
    assert.equal(await customRows(page).count(), 3);
    assert.equal(await customRows(page).nth(0).innerText(), "short");
    assert.equal(await customRows(page).nth(2).innerText(), "custom-1");
    assert.equal(await customRows(page).nth(2).getAttribute("aria-pressed"), "true");
    assert.equal(await definitionField(page).inputValue(), "()");
    const saved = await savedDialects(page);
    assert.equal(saved["custom-dialects"][0].name, "short");
    assert.equal(saved["custom-dialects"][2].name, "custom-1");
    assert.equal(saved["custom-dialects"][2].definition, "()");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("a pending gimfihi generation hides the previous candidates", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(
    browser,
    "/gimfihi?preset=&source=cmn:500:mlatu&source=hin:500:gato",
    null,
    holdGimfihiDispatch,
  );
  try {
    await page.locator("button.gimfihi-candidate-button").first().waitFor({ timeout: 120000 });
    const before = await page.evaluate(() => window.__gimfihiSent.length);
    await page.evaluate(() => {
      window.__gimfihiHold = true;
    });
    await page.locator("input.gimfihi-word-input").nth(1).fill("mlatu");
    await page.locator("button.gimfihi-generate-button").click();
    await page.locator(".gimfihi-status", { hasText: "Loading gismu candidates." }).waitFor({ timeout: 10000 });
    assert.equal(await page.locator("button.gimfihi-candidate-button").count(), 0);
    assert.equal(await page.locator("button.load-more-link").count(), 0);
    await page.waitForFunction((start) => window.__gimfihiSent.length === start + 1, before, { timeout: 10000 });
    const sent = await page.evaluate(() => window.__gimfihiSent.at(-1));
    assert.equal(sent.count, 20);
    assert.equal(sent.highlight ?? null, null);
    assert.equal(sent.sources[0].word, "mlatu");
    assert.equal(sent.sources[1].word, "mlatu");
    await page.evaluate(() => {
      const release = window.__gimfihiRelease;
      window.__gimfihiHold = false;
      window.__gimfihiRelease = null;
      if (release) release();
    });
    await page.locator(".gimfihi-status", { hasText: "Loading gismu candidates." }).waitFor({
      state: "hidden",
      timeout: 120000,
    });
    await page.waitForFunction(() => {
      const url = new URL(location.href);
      const sources = url.searchParams.getAll("source");
      return url.searchParams.get("count") === "20"
        && !url.searchParams.has("highlight")
        && sources.length === 2
        && sources.every((source) => source.endsWith(":mlatu"));
    }, null, { timeout: 120000 });
    assert.equal(await page.locator(".spa-error").count(), 0);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("the gentufa picker follows the first duplicate name", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const seed = storedDialects([
    { name: "a", definition: "(cbm)" },
    { name: "a", definition: "(case-insensitive)" },
  ]);
  const { context, page, traps } = await openApp(browser, "/settings", seed);
  try {
    await customRows(page).nth(1).waitFor();
    const toggle = () => page.locator("label.settings-dialect-gentufa-toggle input");
    await toggle().click();
    await page.waitForFunction((key) => {
      const saved = JSON.parse(localStorage.getItem(key));
      return saved["custom-dialects"][0]["show-in-gentufa"] === false
        && saved["custom-dialects"][1]["show-in-gentufa"] === true;
    }, storageKey);
    assert.equal(await pickerNameCount(context, traps, "a"), 0);
    await toggle().click();
    await customRows(page).nth(1).click();
    await page.waitForFunction(() => {
      const group = [...document.querySelectorAll(".settings-dialect-list-group")].find(
        (item) => item.querySelector(".settings-dialect-list-heading")?.textContent?.trim() === "Custom",
      );
      return group?.querySelectorAll("button.settings-dialect-list-item")[1]?.getAttribute("aria-pressed") === "true";
    });
    await toggle().click();
    await page.waitForFunction((key) => {
      const saved = JSON.parse(localStorage.getItem(key));
      return saved["custom-dialects"][0]["show-in-gentufa"] === true
        && saved["custom-dialects"][1]["show-in-gentufa"] === false;
    }, storageKey);
    assert.equal(await pickerNameCount(context, traps, "a"), 1);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("a click on row 2 takes focus from Delete", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPair(browser, 1280);
  try {
    await nameField(page).click();
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    assert.equal(
      await page.evaluate(() => document.activeElement?.getAttribute("aria-label")),
      "Delete custom dialect",
    );
    await customRows(page).nth(1).click();
    assert.equal(await focusedCustomIndex(page), 1);
    await page.keyboard.press("Enter");
    await page.waitForTimeout(200);
    const saved = await savedDialects(page);
    assert.deepEqual(
      saved["custom-dialects"].map((row) => row.name),
      ["custom-1", "custom-2"],
    );
    assert.equal(await customRows(page).count(), 2);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("Enter keeps focus on Add dialect as rows are added", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/settings");
  try {
    const add = page.getByRole("button", { name: "Add dialect", exact: true });
    await add.focus();
    for (let count = 1; count <= 2; count++) {
      await page.keyboard.press("Enter");
      await page.waitForFunction((count) => document.querySelectorAll(".settings-dialect-list-group:last-child .settings-dialect-list-item").length === count, count);
      assert.equal(await add.evaluate((button) => document.activeElement === button), true);
      assert.equal(await nameField(page).inputValue(), `custom-${count}`);
    }
    await page.keyboard.press("Shift+Tab");
    assert.equal(await customRows(page).nth(1).evaluate((row) => document.activeElement === row), true);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("a click on Add takes focus from Delete", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPair(browser, 1280);
  try {
    await page.locator('button[aria-label="Delete custom dialect"]').focus();
    await page.getByRole("button", { name: "Add dialect", exact: true }).click();
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]')?.value === "custom-3",
    );
    assert.notEqual(
      await page.evaluate(() => document.activeElement?.getAttribute("aria-label")),
      "Delete custom dialect",
    );
    const saved = await savedDialects(page);
    assert.equal(saved["custom-dialects"].length, 3);
    assert.equal(saved["custom-dialects"][2].name, "custom-3");
    assert.equal(saved["custom-dialects"][2].definition, "()");
    assert.equal(await customRows(page).nth(2).getAttribute("aria-pressed"), "true");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("a 110 ms press on Show in gentufa saves the draft and turns that row off", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const cases = [
    ["my-personal-dialect", "box"],
    [round1LongName, "label"],
  ];
  try {
    await eachWidth(async (width) => {
      for (const [draft, target] of cases) {
        const { context, page, traps } = await openPair(browser, width);
        try {
          await draftUnsavedName(page, draft);
          if (target === "box") {
            await pressFixed(page, page.locator("label.settings-dialect-gentufa-toggle input"));
          } else {
            await pressFixed(
              page,
              page.locator("label.settings-dialect-gentufa-toggle span", { hasText: "Show in gentufa" }),
            );
          }
          await page.waitForFunction(
            ({ key, draft }) => {
              const saved = JSON.parse(localStorage.getItem(key));
              const rows = saved["custom-dialects"];
              return rows[0].name === draft
                && rows[0]["show-in-gentufa"] === false
                && rows[1].name === "custom-2"
                && rows[1]["show-in-gentufa"] === true;
            },
            { key: storageKey, draft },
            { timeout: 3000 },
          );
          assert.equal(await nameField(page).inputValue(), draft);
          assert.equal(await customRows(page).nth(0).innerText(), draft);
          assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "true");
          await page.reload();
          await customRows(page).nth(0).waitFor({ timeout: 120000 });
          const saved = await savedDialects(page);
          assert.equal(saved["custom-dialects"][0].name, draft);
          assert.equal(saved["custom-dialects"][0]["show-in-gentufa"], false);
          assert.equal(saved["custom-dialects"][1]["show-in-gentufa"], true);
          assert.equal(
            await page.locator("label.settings-dialect-gentufa-toggle input").isChecked(),
            false,
          );
          assertNoTraps(traps);
        } finally {
          await context.close();
        }
      }
    });
  } finally {
    await browser.close();
  }
});

test("a 110 ms press at the start of the definition edits that field", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  try {
    await eachWidth(async (width) => {
      const { context, page, traps } = await openPair(browser, width);
      try {
        await draftUnsavedName(page, round1LongName);
        await pressNearStart(page, definitionField(page));
        assert.equal(
          await page.evaluate(() => document.activeElement?.getAttribute("aria-label")),
          "Dialect definition",
        );
        await page.keyboard.press("Home");
        await page.keyboard.type("x");
        await page.waitForFunction(
          ({ key, name }) => {
            const saved = JSON.parse(localStorage.getItem(key));
            const rows = saved["custom-dialects"];
            return rows[0].name === name
              && rows[0].definition === "x()"
              && rows[1].name === "custom-2"
              && rows[1].definition === "()";
          },
          { key: storageKey, name: round1LongName },
          { timeout: 3000 },
        );
        assertNoTraps(traps);
      } finally {
        await context.close();
      }
    });
  } finally {
    await browser.close();
  }
});

test("a 110 ms press after a long name saves short and selects the target", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  try {
    await eachWidth(async (width) => {
      for (const target of ["builtin", "row", "add"]) {
        const { context, page, traps } = await openPair(browser, width);
        try {
          const name = nameField(page);
          await name.fill(round1LongName);
          await name.press("Enter");
          await page.waitForFunction(
            (longName) => {
              const group = [...document.querySelectorAll(".settings-dialect-list-group")].find(
                (item) => item.querySelector(".settings-dialect-list-heading")?.textContent?.trim() === "Custom",
              );
              return group?.querySelector("button.settings-dialect-list-item")?.textContent === longName;
            },
            round1LongName,
          );
          await name.fill("short");
          assert.equal(await customRows(page).nth(0).innerText(), round1LongName);
          await armWrites(page);
          if (target === "builtin") {
            await pressFixed(page, builtinRows(page).nth(0));
          } else if (target === "row") {
            await pressFixed(page, customRows(page).nth(1));
          } else {
            await pressFixed(page, page.getByRole("button", { name: "Add dialect", exact: true }));
          }
          await page.waitForFunction(
            (key) => {
              const saved = JSON.parse(localStorage.getItem(key));
              return saved["custom-dialects"][0].name === "short";
            },
            storageKey,
            { timeout: 3000 },
          );
          const saved = await savedDialects(page);
          assert.equal(saved["custom-dialects"][0].name, "short");
          assert.equal(saved["custom-dialects"][0].definition, "()");
          if (target === "builtin") {
            assert.equal(await writeCount(page), 1);
            assert.equal(saved["custom-dialects"].length, 2);
            assert.equal(await nameField(page).inputValue(), "cbm");
            assert.equal(await builtinRows(page).nth(0).getAttribute("aria-pressed"), "true");
            assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "false");
          } else if (target === "row") {
            assert.equal(await writeCount(page), 1);
            assert.equal(saved["custom-dialects"].length, 2);
            assert.equal(await nameField(page).inputValue(), "custom-2");
            assert.equal(await customRows(page).nth(1).getAttribute("aria-pressed"), "true");
          } else {
            assert.equal(await writeCount(page), 2);
            assert.equal(saved["custom-dialects"].length, 3);
            assert.equal(saved["custom-dialects"][2].name, "custom-1");
            assert.equal(saved["custom-dialects"][2].definition, "()");
            assert.equal(await nameField(page).inputValue(), "custom-1");
            assert.equal(await customRows(page).nth(2).getAttribute("aria-pressed"), "true");
          }
          assertNoTraps(traps);
        } finally {
          await context.close();
        }
      }
    });
  } finally {
    await browser.close();
  }
});

test("a press that ends outside keeps the row, and Delete drops the draft", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const results = [];
  async function runStep(step) {
    try {
      await step();
      results.push("pass");
    } catch (error) {
      results.push(error.message);
    }
  }
  try {
    await runStep(async () => {
      const { context, page, traps } = await openPair(browser, 1280);
      try {
        await draftUnsavedName(page, "renamed");
        await pressFixed(page, page.locator('button[aria-label="Delete custom dialect"]'));
        await page.waitForFunction(
          () => document.querySelector('input[aria-label="Dialect name"]')?.value === "custom-2",
          null,
          { timeout: 3000 },
        );
        const saved = await savedDialects(page);
        assert.deepEqual(
          saved["custom-dialects"].map((row) => [row.name, row.definition]),
          [["custom-2", "()"]],
        );
        assert.equal(await customRows(page).count(), 1);
        assertNoTraps(traps);
      } finally {
        await context.close();
      }
    });
    await runStep(async () => {
      const { context, page, traps } = await openPair(browser, 1280);
      try {
        await draftUnsavedName(page, "renamed");
        await pressAndReleaseOutside(page, customRows(page).nth(1));
        await page.waitForTimeout(200);
        const saved = await savedDialects(page);
        assert.equal(saved["custom-dialects"].length, 2);
        assert.equal(saved["custom-dialects"][0].name, "renamed");
        assert.equal(saved["custom-dialects"][1].name, "custom-2");
        assert.equal(await nameField(page).inputValue(), "renamed");
        assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "true");
        assert.equal(await customRows(page).nth(1).getAttribute("aria-pressed"), "false");
        assertNoTraps(traps);
      } finally {
        await context.close();
      }
    });
    await runStep(async () => {
      const { context, page, traps } = await openPair(browser, 1280);
      try {
        await draftUnsavedName(page, "renamed");
        await pressAndReleaseOutside(page, page.getByRole("button", { name: "Add dialect", exact: true }));
        await page.waitForTimeout(200);
        const saved = await savedDialects(page);
        assert.equal(saved["custom-dialects"].length, 2);
        assert.equal(saved["custom-dialects"][0].name, "renamed");
        assert.equal(await nameField(page).inputValue(), "renamed");
        assert.equal(await customRows(page).nth(0).getAttribute("aria-pressed"), "true");
        assertNoTraps(traps);
      } finally {
        await context.close();
      }
    });
    assert.deepEqual(results, ["pass", "pass", "pass"]);
  } finally {
    await browser.close();
  }
});

const personalThenWork = [
  { name: "personal", definition: "(cbm)" },
  { name: "work", definition: "()" },
];

async function openDialectRows(browser, rows) {
  const { context, page, traps } = await openApp(browser, "/settings", storedDialects(rows));
  await customRows(page).nth(rows.length - 1).waitFor({ timeout: 120000 });
  await page.waitForFunction(
    (name) => document.querySelector('input[aria-label="Dialect name"]')?.value === name,
    rows[0].name,
  );
  return { context, page, traps };
}

async function selectNamedRow(page, index, name) {
  await customRows(page).nth(index).click();
  await page.waitForFunction(
    (expected) => document.querySelector('input[aria-label="Dialect name"]')?.value === expected,
    name,
  );
}

async function typeInsideParens(page, text) {
  const field = definitionField(page);
  await field.click();
  await page.keyboard.press("End");
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.type(text, { delay: 20 });
  await page.waitForFunction(
    (value) => document.querySelector('textarea[aria-label="Dialect definition"]')?.value === value,
    `(${text})`,
  );
}

async function replaceNameByTyping(page, value) {
  await nameField(page).click();
  await page.keyboard.press("Control+a");
  await page.keyboard.type(value, { delay: 20 });
  await page.waitForFunction(
    (next) => document.querySelector('input[aria-label="Dialect name"]')?.value === next,
    value,
  );
}

async function undoThenTab(page) {
  await page.keyboard.press("Control+z");
  await page.keyboard.press("Tab");
  await page.waitForTimeout(300);
}

async function captureEditorFields(page) {
  return page.evaluateHandle(() => [
    document.querySelector('input[aria-label="Dialect name"]'),
    document.querySelector('textarea[aria-label="Dialect definition"]'),
  ]);
}

async function fieldsDetached(handle) {
  return handle.evaluate((nodes) => nodes.every((node) => node && !node.isConnected));
}

function savedNameDefinitions(saved) {
  return saved["custom-dialects"].map((row) => [row.name, row.definition]);
}

async function editWorkDefinition(page) {
  await selectNamedRow(page, 1, "work");
  await typeInsideParens(page, "cbm");
}

test("undo after a click on personal keeps both definitions", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const failures = [];
  for (const target of ["row", "definition"]) {
    const { context, page, traps } = await openDialectRows(browser, personalThenWork);
    try {
      await editWorkDefinition(page);
      const fields = await captureEditorFields(page);
      await customRows(page).nth(0).click();
      await page.waitForFunction(
        () => document.querySelector('input[aria-label="Dialect name"]')?.value === "personal",
      );
      if (target === "definition") await definitionField(page).click();
      await undoThenTab(page);
      const saved = await savedDialects(page);
      assert.deepEqual(savedNameDefinitions(saved), [
        ["personal", "(cbm)"],
        ["work", "(cbm)"],
      ]);
      assert.equal(await definitionField(page).inputValue(), "(cbm)");
      assert.equal(await fieldsDetached(fields), true);
      assertNoTraps(traps);
    } catch (error) {
      failures.push(`${target}: ${error.message}`);
    } finally {
      await context.close();
    }
  }
  assert.deepEqual(failures, []);
});

test("undo after Delete keeps only personal", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const failures = [];
  for (const target of ["click", "keyboard"]) {
    const { context, page, traps } = await openDialectRows(browser, personalThenWork);
    try {
      await editWorkDefinition(page);
      const fields = await captureEditorFields(page);
      if (target === "click") {
        await page.locator('button[aria-label="Delete custom dialect"]').click();
      } else {
        await page.keyboard.press("Shift+Tab");
        assert.equal(
          await page.evaluate(() => document.activeElement?.getAttribute("aria-label")),
          "Delete custom dialect",
        );
        await page.keyboard.press("Enter");
      }
      await page.waitForFunction(() => {
        const saved = JSON.parse(localStorage.getItem("jbotci.dialect-settings.v1"));
        return (
          saved["custom-dialects"].length === 1 &&
          document.querySelector('input[aria-label="Dialect name"]')?.value === "personal"
        );
      });
      await undoThenTab(page);
      const saved = await savedDialects(page);
      assert.deepEqual(savedNameDefinitions(saved), [["personal", "(cbm)"]]);
      assert.equal(await definitionField(page).inputValue(), "(cbm)");
      assert.equal(await fieldsDetached(fields), true);
      assertNoTraps(traps);
    } catch (error) {
      failures.push(`${target}: ${error.message}`);
    } finally {
      await context.close();
    }
  }
  assert.deepEqual(failures, []);
});

test("undo after deleting the edited first row keeps personal", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const rows = [
    { name: "work", definition: "()" },
    { name: "personal", definition: "(cbm)" },
  ];
  const { context, page, traps } = await openDialectRows(browser, rows);
  try {
    await typeInsideParens(page, "cbm");
    const fields = await captureEditorFields(page);
    await page.locator('button[aria-label="Delete custom dialect"]').click();
    await page.waitForFunction(() => {
      const saved = JSON.parse(localStorage.getItem("jbotci.dialect-settings.v1"));
      return (
        saved["custom-dialects"].length === 1 &&
        document.querySelector('input[aria-label="Dialect name"]')?.value === "personal"
      );
    });
    await undoThenTab(page);
    const saved = await savedDialects(page);
    assert.deepEqual(savedNameDefinitions(saved), [["personal", "(cbm)"]]);
    assert.equal(await definitionField(page).inputValue(), "(cbm)");
    assert.equal(await fieldsDetached(fields), true);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("undo after a direct Delete keeps personal", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openDialectRows(browser, personalThenWork);
  try {
    await selectNamedRow(page, 1, "work");
    await replaceNameByTyping(page, "personal");
    assert.equal(await customRows(page).nth(1).innerText(), "work");
    const fields = await captureEditorFields(page);
    await page.locator('button[aria-label="Delete custom dialect"]').click();
    await page.waitForFunction(() => {
      const saved = JSON.parse(localStorage.getItem("jbotci.dialect-settings.v1"));
      return (
        saved["custom-dialects"].length === 1 &&
        saved["custom-dialects"][0].name === "personal" &&
        document.querySelector('input[aria-label="Dialect name"]')?.value === "personal"
      );
    });
    await undoThenTab(page);
    const saved = await savedDialects(page);
    assert.deepEqual(savedNameDefinitions(saved), [["personal", "(cbm)"]]);
    assert.equal(await nameField(page).inputValue(), "personal");
    assert.equal(await fieldsDetached(fields), true);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("undo after a duplicate name keeps both rows", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openDialectRows(browser, personalThenWork);
  try {
    await selectNamedRow(page, 1, "work");
    await replaceNameByTyping(page, "personal");
    const fields = await captureEditorFields(page);
    await customRows(page).nth(0).click();
    await nameField(page).click();
    await page.waitForFunction(
      () => document.querySelector('input[aria-label="Dialect name"]')?.value === "personal",
    );
    await undoThenTab(page);
    const saved = await savedDialects(page);
    assert.deepEqual(savedNameDefinitions(saved), [
      ["personal", "(cbm)"],
      ["work", "()"],
    ]);
    assert.equal(await nameField(page).inputValue(), "personal");
    assert.equal(await fieldsDetached(fields), true);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("undo after Add keeps every definition empty", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const rows = [
    { name: "personal", definition: "()" },
    { name: "work", definition: "()" },
  ];
  const { context, page, traps } = await openDialectRows(browser, rows);
  try {
    await typeInsideParens(page, "cbm");
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press("Shift+ArrowLeft");
    await page.keyboard.press("Backspace");
    await page.waitForFunction(() => {
      const field = document.querySelector('textarea[aria-label="Dialect definition"]')?.value;
      const saved = JSON.parse(localStorage.getItem("jbotci.dialect-settings.v1"));
      return field === "()" && saved["custom-dialects"][0].definition === "()";
    });
    const fields = await captureEditorFields(page);
    await page.getByRole("button", { name: "Add dialect", exact: true }).click();
    await page.waitForFunction(() => {
      const saved = JSON.parse(localStorage.getItem("jbotci.dialect-settings.v1"));
      return (
        saved["custom-dialects"].length === 3 &&
        document.querySelector('input[aria-label="Dialect name"]')?.value === "custom-1"
      );
    });
    await undoThenTab(page);
    const saved = await savedDialects(page);
    assert.deepEqual(savedNameDefinitions(saved), [
      ["personal", "()"],
      ["work", "()"],
      ["custom-1", "()"],
    ]);
    assert.equal(await nameField(page).inputValue(), "custom-1");
    assert.equal(await definitionField(page).inputValue(), "()");
    assert.equal(await customRows(page).nth(2).getAttribute("aria-pressed"), "true");
    assert.equal(await fieldsDetached(fields), true);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("undo in the same definition restores the empty parentheses", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openDialectRows(browser, personalThenWork);
  try {
    await selectNamedRow(page, 1, "work");
    await typeInsideParens(page, "x");
    await page.keyboard.press("Control+z");
    await page.waitForFunction(() => {
      const field = document.querySelector('textarea[aria-label="Dialect definition"]')?.value;
      const saved = JSON.parse(localStorage.getItem("jbotci.dialect-settings.v1"));
      return field === "()" && saved["custom-dialects"][1].definition === "()";
    });
    const saved = await savedDialects(page);
    assert.deepEqual(savedNameDefinitions(saved), [
      ["personal", "(cbm)"],
      ["work", "()"],
    ]);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps preset weights across a language case edit", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openApp(browser, "/gimfihi?preset=1995");
  try {
    const preset = page.locator(".gimfihi-preset-control select");
    const row = firstSourceRow(page);
    const weight = row.locator(".gimfihi-weight-number");
    await weight.waitFor({ timeout: 120000 });
    for (const word of await page.locator(".gimfihi-word-input").all()) await word.fill("klama");
    await row.locator(".gimfihi-lang-input").fill(" CMN ");
    assert.equal(await preset.inputValue(), "1995");
    assert.equal(await weight.inputValue(), "347");
    await preset.selectOption("");
    assert.equal(await weight.inputValue(), "347");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi shows omitted shapes and locks the last shape", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const path = "/gimfihi?preset=&source=eng:500:kat&source=spa:500:gato";
  const { context, page, traps } = await openApp(browser, path);
  try {
    const cc = page.getByRole("checkbox", { name: "CCVCV", exact: true });
    const cv = page.getByRole("checkbox", { name: "CVCCV", exact: true });
    await assertCandidateCount(page, 20);
    assert.ok(await cc.isChecked() && await cv.isChecked());
    await cc.uncheck();
    assert.ok(await cv.isChecked() && await cv.isDisabled());
    await page.locator(".gimfihi-generate-button").click();
    await page.waitForURL(/shape=cvccv/);
    assert.deepEqual(new URL(page.url()).searchParams.getAll("shape"), ["cvccv"]);
    await page.goBack();
    await page.waitForFunction(() => document.querySelectorAll(".gimfihi-shape-toggle input:checked").length === 2);
    await page.goForward();
    await page.waitForFunction(() => document.querySelectorAll(".gimfihi-shape-toggle input:disabled").length === 1);
    assert.ok(await cv.isChecked() && await cv.isDisabled());
    await cc.check();
    assert.ok(await cv.isEnabled());
    await page.goto(new URL(path + "&shape=ccvcv", baseUrl).href);
    await cc.waitFor({ timeout: 120000 });
    assert.ok(await cc.isChecked() && await cc.isDisabled());
    assert.equal(await cv.isChecked(), false);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});
