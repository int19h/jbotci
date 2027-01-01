// Serve a debug web build and set JBOTCI_TEST_URL to its address.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const storageKey = "jbotci.dialect-settings.v1";
const removed = "This dialect was removed or renamed in another tab.";
const customRows = (page) => page.locator(".settings-dialect-list-group")
  .filter({ has: page.locator(".settings-dialect-list-heading", { hasText: "Custom" }) })
  .locator("button.settings-dialect-list-item");

test("tabs keep added dialects and show a removal", { skip: !baseUrl }, async () => {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[process.env.JBOTCI_TEST_BROWSER || "chromium"].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  const context = await browser.newContext();
  try {
    const a = await context.newPage();
    const b = await context.newPage();
    await Promise.all([a.goto(new URL("/settings", baseUrl).href), b.goto(new URL("/settings", baseUrl).href)]);
    await a.getByRole("button", { name: "Add dialect", exact: true }).click();
    await b.getByRole("button", { name: "custom-1", exact: true }).waitFor();
    await b.getByRole("button", { name: "Add dialect", exact: true }).click();
    await a.getByRole("button", { name: "custom-2", exact: true }).waitFor();
    assert.equal(await customRows(a).count(), 2);
    assert.equal(await customRows(b).count(), 2);
    await b.getByRole("button", { name: "custom-1", exact: true }).click();
    const name = b.getByLabel("Dialect name");
    await name.click();
    await name.press("ControlOrMeta+A");
    await name.pressSequentially("draft name");
    await a.getByRole("button", { name: "Add dialect", exact: true }).click();
    await b.getByRole("button", { name: "custom-3", exact: true }).waitFor();
    assert.equal(await name.inputValue(), "draft name");
    await name.press("Escape");
    await Promise.all([
      a.getByRole("button", { name: "custom-1", exact: true }).click(),
      b.getByRole("button", { name: "custom-1", exact: true }).click(),
    ]);
    await a.getByRole("button", { name: "Delete custom dialect" }).click();
    await b.getByText(removed, { exact: true }).waitFor();
    await b.getByRole("button", { name: "custom-2", exact: true }).waitFor();
    assert.equal(await b.getByRole("button", { name: "custom-1", exact: true }).count(), 0);
    await b.getByLabel("Show in gentufa").uncheck();
    const saved = await b.evaluate((key) => JSON.parse(localStorage.getItem(key)), storageKey);
    assert.deepEqual(saved["custom-dialects"].map((row) => row.name), ["custom-2", "custom-3"]);
  } finally {
    await context.close();
    await browser.close();
  }
});

test("renaming keeps focus in the editor", { skip: !baseUrl }, async () => {
  const drivers = createRequire(import.meta.url)(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[process.env.JBOTCI_TEST_BROWSER || "chromium"].launch({ headless: true, ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}) });
  const context = await browser.newContext();
  try {
    const page = await context.newPage();
    await page.goto(new URL("/settings", baseUrl).href);
    await page.getByRole("button", { name: "Add dialect", exact: true }).click();
    const name = page.getByLabel("Dialect name");
    const definition = page.getByLabel("Dialect definition", { exact: true });
    await name.click();
    await name.press("ControlOrMeta+A");
    await name.pressSequentially("personal");
    await definition.click();
    await definition.press("ControlOrMeta+A");
    await definition.pressSequentially("(cbm)");
    assert.equal(await definition.inputValue(), "(cbm)");
    assert.equal(await definition.evaluate((field) => document.activeElement === field), true);
    assert.equal((await page.evaluate((key) => JSON.parse(localStorage.getItem(key)), storageKey))["custom-dialects"][0].name, "personal");
    await name.click();
    await name.press("ControlOrMeta+A");
    await name.pressSequentially("private");
    await name.press("Enter");
    assert.equal(await name.evaluate((field) => document.activeElement === field), true);
    assert.equal((await page.evaluate((key) => JSON.parse(localStorage.getItem(key)), storageKey))["custom-dialects"][0].name, "private");
  } finally { await context.close(); await browser.close(); }
});

test("a draft keeps focus when another tab changes other rows", { skip: !baseUrl }, async () => {
  const drivers = createRequire(import.meta.url)(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[process.env.JBOTCI_TEST_BROWSER || "chromium"].launch({ headless: true, ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}) });
  const context = await browser.newContext();
  try {
    const a = await context.newPage();
    const b = await context.newPage();
    await Promise.all([a.goto(new URL("/settings", baseUrl).href), b.goto(new URL("/settings", baseUrl).href)]);
    await a.getByRole("button", { name: "Add dialect", exact: true }).click();
    await a.getByRole("button", { name: "Add dialect", exact: true }).click();
    await b.getByRole("button", { name: "custom-2", exact: true }).click();
    const name = b.getByLabel("Dialect name");
    await name.click();
    await name.press("ControlOrMeta+A");
    await name.pressSequentially("draft name");
    await a.getByRole("button", { name: "Add dialect", exact: true }).click();
    await b.getByRole("button", { name: "custom-3", exact: true }).waitFor();
    assert.equal(await name.inputValue(), "draft name");
    assert.equal(await name.evaluate((field) => document.activeElement === field), true);
    await a.getByRole("button", { name: "custom-1", exact: true }).click();
    await a.getByRole("button", { name: "Delete custom dialect" }).click();
    await b.getByRole("button", { name: "custom-1", exact: true }).waitFor({ state: "detached" });
    assert.equal(await name.inputValue(), "draft name");
    assert.equal(await name.evaluate((field) => document.activeElement === field), true);
  } finally { await context.close(); await browser.close(); }
});
