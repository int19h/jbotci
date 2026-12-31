// Serve a debug web build and set JBOTCI_TEST_URL to its address.
// Install playwright-core, or set JBOTCI_PLAYWRIGHT_MODULE to its module path.
// Set JBOTCI_TEST_BROWSER and JBOTCI_TEST_EXECUTABLE for the browser under test.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const baseUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function openPage(browser, path) {
  const context = await browser.newContext({ viewport: { width: 1200, height: 1000 } });
  await context.addInitScript(() => {
    const counts = { total: 0, gentufa: 0, gimfihi: 0 };
    const samples = [];
    window.__jbotciOutgoingWorkerMessages = counts;
    window.__jbotciOutgoingWorkerSamples = samples;
    const OriginalWorker = window.Worker;
    window.Worker = class extends OriginalWorker {
      constructor(...args) {
        super(...args);
        const post = this.postMessage.bind(this);
        this.postMessage = (message, ...rest) => {
          counts.total += 1;
          const json = message && message.requestJson;
          // Serde writes the page tag in kebab case. The Rust names are not on the wire.
          if (typeof json === "string" && json.includes("gentufa-page")) counts.gentufa += 1;
          if (typeof json === "string" && json.includes("gimfihi-page")) counts.gimfihi += 1;
          if (samples.length < 12) {
            samples.push(typeof json === "string" ? json.slice(0, 120) : message && message.kind ? `kind:${message.kind}` : typeof message);
          }
          return post(message, ...rest);
        };
      }
    };
  });
  const page = await context.newPage();
  const traps = [];
  page.on("pageerror", (error) => traps.push(String(error)));
  page.on("console", (message) => {
    const text = message.text();
    if (/panic|unreachable|trap/i.test(text)) traps.push(text);
  });
  await page.goto(new URL(path, baseUrl).href);
  return { context, page, traps };
}

function assertNoTraps(traps) {
  assert.deepEqual(traps, []);
}

test("settings keeps an unfinished dialect edit and gentufa retries in place", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, "/settings");
  try {
    await page.getByRole("button", { name: "Add dialect", exact: true }).click();
    const definition = page.locator('textarea[aria-label="Dialect definition"]');
    await definition.waitFor();
    let typed = "";
    await definition.fill(typed);
    for (const character of "(+cbm)") {
      typed += character;
      await definition.fill(typed);
      await page.locator('button[aria-label="Delete custom dialect"]').click({ trial: true });
    }
    await page.locator(".settings-dialect-validation.is-ok").waitFor();
    assert.equal(await page.locator(".settings-dialect-validation").innerText(), "Definition is valid.");
    assert.equal(await definition.inputValue(), "(+cbm)");
    await page.reload();
    await page.locator(".settings-dialect-validation.is-ok").waitFor();
    assert.equal(await page.locator('textarea[aria-label="Dialect definition"]').inputValue(), "(+cbm)");
    assert.equal(await page.locator(".settings-dialect-validation").innerText(), "Definition is valid.");
    assertNoTraps(traps);

    await page.goto(new URL("/gentufa?text=mi", baseUrl).href);
    await page.locator("#gentufa-text-output").waitFor({ timeout: 120000 });
    const formula = page.locator('textarea[aria-label="Dialect formula"]');
    await formula.fill("(+)");
    await page.locator("button.btn-parse").click();
    await page.getByText("Expected a feature name after + or -.").waitFor({ timeout: 120000 });
    await formula.fill("(cbm)");
    await page.locator("button.btn-parse").click();
    await page.locator("#gentufa-text-output .bracket-word-link", { hasText: "mi" }).waitFor({ timeout: 120000 });
    await page.locator("button.gentufa-dialect-label").click();
    await page.locator(".gentufa-dialect-picker").waitFor();
    assert.equal(await page.locator("button.gentufa-dialect-label").getAttribute("aria-expanded"), "true");
    const counts = await page.evaluate(() => ({
      counts: window.__jbotciOutgoingWorkerMessages,
      samples: window.__jbotciOutgoingWorkerSamples,
    }));
    assert.ok(counts.counts.gentufa >= 1, JSON.stringify(counts));
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

function languageAlert(language) {
  return `Invalid source language ${JSON.stringify(language)}. Use a nonempty code without spaces, such as old-english.`;
}

const emptyWordAlert =
  "source word `` for `ang` must be non-empty Lojbanized text using only gismu-scoring letters";
const schwaPreview =
  "invalid IPA source `əbaut`: the neutral schwa `ə` has no Lojban vowel — transcribe the full vowel it is actually pronounced as";

async function gimfihiCount(page) {
  return page.evaluate(() => window.__jbotciOutgoingWorkerMessages.gimfihi);
}

async function openFreshCustomGimfihi(browser) {
  const opened = await openPage(browser, "/gimfihi?preset=&source=eng:5:kat");
  const languages = opened.page.locator("input.gimfihi-lang-input");
  const words = opened.page.locator("input.gimfihi-word-input");
  await languages.first().waitFor({ timeout: 120000 });
  assert.equal(await languages.first().inputValue(), "eng");
  assert.equal(await words.first().inputValue(), "kat");
  try {
    await opened.page.waitForFunction(
      () => window.__jbotciOutgoingWorkerMessages.gimfihi >= 1,
      null,
      { timeout: 120000 },
    );
  } catch (error) {
    const samples = await opened.page.evaluate(() => window.__jbotciOutgoingWorkerSamples);
    throw new Error(`${error.message} samples=${JSON.stringify(samples)}`);
  }
  return { ...opened, languages, words };
}

test("gimfihi names an unfinished added row and sends only the finished row", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps, languages, words } = await openFreshCustomGimfihi(browser);
  try {
    await page.locator("button.gimfihi-add-button").click();
    const row = page.locator("tr.gimfihi-source-row").nth(1);
    const alert = row.locator("div.gimfihi-source-error[role=alert]");
    await languages.nth(1).waitFor();

    const beforeEmpty = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await alert.filter({ hasText: languageAlert("") }).waitFor();
    assert.equal(await gimfihiCount(page), beforeEmpty);

    await words.nth(1).fill("kat");
    const beforeWord = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await alert.filter({ hasText: languageAlert("") }).waitFor();
    assert.equal(await gimfihiCount(page), beforeWord);

    await languages.nth(1).fill("Old English");
    const beforeSpaced = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await alert.filter({ hasText: languageAlert("old english") }).waitFor();
    assert.equal(await gimfihiCount(page), beforeSpaced);

    await languages.nth(1).fill("ang");
    const beforeFinished = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await page.waitForFunction(
      () => location.href.includes("ang%3A1%3Akat") || location.href.includes("ang:1:kat"),
      { timeout: 120000 },
    );
    await page.waitForFunction(
      (before) => window.__jbotciOutgoingWorkerMessages.gimfihi === before + 1,
      beforeFinished,
      { timeout: 120000 },
    );
    assert.equal(await alert.count(), 0);
    assert.equal(await languages.nth(1).inputValue(), "ang");
    assert.equal(await words.nth(1).inputValue(), "kat");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps an empty word and a bad IPA preview off the worker", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps, languages, words } = await openFreshCustomGimfihi(browser);
  try {
    await page.locator("button.gimfihi-add-button").click();
    const row = page.locator("tr.gimfihi-source-row").nth(1);
    const alert = row.locator("div.gimfihi-source-error[role=alert]");
    await languages.nth(1).waitFor();
    await languages.nth(1).fill("ang");

    const beforeWord = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await alert.filter({ hasText: emptyWordAlert }).waitFor();
    assert.equal(await alert.count(), 1);
    assert.equal((await alert.innerText()).trim(), emptyWordAlert);
    assert.equal(await gimfihiCount(page), beforeWord);

    await words.nth(1).fill("[əbaut]");
    const beforeSchwa = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await alert.filter({ hasText: schwaPreview }).waitFor();
    assert.equal(await alert.count(), 1);
    assert.equal((await alert.innerText()).trim(), schwaPreview);
    assert.equal(await gimfihiCount(page), beforeSchwa);
    assert.equal(page.url().includes("ang"), false);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gentufa shows an empty IPA panel for erased text and groups the survivor", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, "/gentufa?text=mi+si");
  try {
    await page.locator("#gentufa-text-output").waitFor({ timeout: 120000 });
    try {
      await page.waitForFunction(
        () => window.__jbotciOutgoingWorkerMessages.gentufa >= 1,
        null,
        { timeout: 120000 },
      );
    } catch (error) {
      const samples = await page.evaluate(() => window.__jbotciOutgoingWorkerSamples);
      throw new Error(`${error.message} samples=${JSON.stringify(samples)}`);
    }
    await page.locator("#gentufa-text-tab-ipa").click();
    const ipa = page.locator('#gentufa-text-output[data-mode="ipa"]');
    await ipa.waitFor();
    const ipaText = await ipa.innerText();
    assert.equal(ipaText.trim(), "");
    assert.equal(ipaText.toLowerCase().includes("pronounceable"), false);
    await page.locator("#gentufa-text").fill("mi si do");
    const beforeParse = await page.evaluate(() => window.__jbotciOutgoingWorkerMessages.gentufa);
    await page.locator("button.btn-parse").click();
    await page.locator("#gentufa-text-tab-groups").click();
    await page.locator('#gentufa-text-output[data-mode="groups"] .bracket-word-link', { hasText: "do" }).waitFor({ timeout: 120000 });
    await page.waitForFunction(
      (before) => window.__jbotciOutgoingWorkerMessages.gentufa > before,
      beforeParse,
      { timeout: 120000 },
    );
    assert.equal(await page.locator('meta[name="description"]').getAttribute("content"), "do");
    assert.equal(await page.locator('meta[property="og:description"]').getAttribute("content"), "do");
    const image = await page.locator('meta[property="og:image"]').getAttribute("content");
    assert.ok(image && image.includes("gentufa.png"), image);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});
const presetGimfihiPath =
  "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat";
const weightAlert = "source language `ang` needs an explicit weight without --preset";
const emptyCmnWordAlert =
  "source word `` for `cmn` must be non-empty Lojbanized text using only gismu-scoring letters";

function rowAlerts(page) {
  return page.locator("div.gimfihi-source-error[role=alert]");
}

async function openPresetGimfihi(browser) {
  const opened = await openPage(browser, presetGimfihiPath);
  const languages = opened.page.locator("input.gimfihi-lang-input");
  const words = opened.page.locator("input.gimfihi-word-input");
  await languages.first().waitFor({ timeout: 120000 });
  await opened.page.locator(".gimfihi-candidate-button").first().waitFor({ timeout: 120000 });
  assert.equal(await languages.first().inputValue(), "cmn");
  assert.equal(await words.first().inputValue(), "mlatu");
  return { ...opened, languages, words };
}

async function waitForRow(page, language, word) {
  await page.waitForFunction(
    ([language, word]) => {
      const lang = document.querySelector("input.gimfihi-lang-input");
      const wordInput = document.querySelector("input.gimfihi-word-input");
      return lang && lang.value === language && wordInput && wordInput.value === word;
    },
    [language, word],
    { timeout: 120000 },
  );
}

async function assertQuietRow(page) {
  assert.equal(await rowAlerts(page).count(), 0);
  assert.equal(await page.locator("input.gimfihi-lang-input").first().getAttribute("aria-invalid"), "false");
}

test("gimfihi drops a row error after Back and Forward", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps, languages, words } = await openPresetGimfihi(browser);
  try {
    await words.first().fill("gerku");
    await page.locator("button.gimfihi-generate-button").click();
    await page.waitForFunction(() => location.href.includes("gerku"), null, { timeout: 120000 });
    await page.locator(".gimfihi-candidate-button").first().waitFor({ timeout: 120000 });
    const beforeReject = await gimfihiCount(page);
    await languages.first().fill("Old English");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("old english") }).waitFor();
    assert.equal(await languages.first().inputValue(), "Old English");
    assert.equal(page.url().includes("gerku"), true);
    assert.equal(await gimfihiCount(page), beforeReject);

    await languages.first().fill("a b");
    await rowAlerts(page).filter({ hasText: languageAlert("a b") }).waitFor();
    assert.equal(await gimfihiCount(page), beforeReject);
    await page.locator(".gimfihi-preset-control select").selectOption("1985");
    await rowAlerts(page).filter({ hasText: emptyCmnWordAlert }).waitFor();
    assert.equal(await languages.first().inputValue(), "cmn");
    assert.equal(await rowAlerts(page).filter({ hasText: "old english" }).count(), 0);
    assert.equal(await gimfihiCount(page), beforeReject);

    await page.goBack();
    await waitForRow(page, "cmn", "mlatu");
    await assertQuietRow(page);
    await page.goForward();
    await waitForRow(page, "cmn", "gerku");
    await assertQuietRow(page);
    await languages.first().fill("Old English");
    await page.waitForFunction(
      () => {
        const lang = document.querySelector("input.gimfihi-lang-input");
        const alerts = document.querySelectorAll("div.gimfihi-source-error[role=alert]");
        return lang && lang.value === "Old English" && alerts.length === 0 && lang.getAttribute("aria-invalid") === "false";
      },
      null,
      { timeout: 30000 },
    );
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps a row error after a candidate click", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps, languages } = await openPresetGimfihi(browser);
  try {
    await languages.nth(1).fill("a b");
    await languages.first().fill("Old English");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("old english") }).waitFor();
    await page.locator("button.gimfihi-delete-button").first().click();
    await rowAlerts(page).filter({ hasText: languageAlert("a b") }).waitFor();
    assert.equal(await languages.first().inputValue(), "a b");
    const candidate = page.locator(".gimfihi-candidate-button").first();
    const word = (await candidate.innerText()).trim().toLowerCase();
    const beforeClick = await gimfihiCount(page);
    await candidate.click();
    await page.waitForFunction(
      (word) => new URL(location.href).searchParams.get("highlight") === word,
      word,
      { timeout: 120000 },
    );
    assert.equal(await languages.first().inputValue(), "a b");
    assert.equal(await rowAlerts(page).count(), 1);
    assert.equal((await rowAlerts(page).first().innerText()).trim(), languageAlert("a b"));
    assert.equal(await gimfihiCount(page), beforeClick);
    assert.equal(new URL(page.url()).searchParams.getAll("source")[0], "cmn::mlatu");
    assert.equal(await page.locator(".gimfihi-candidate-button").first().getAttribute("aria-pressed"), "true");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps a row error after Load more", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps, languages } = await openPresetGimfihi(browser);
  try {
    await languages.first().fill("Old English");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("old english") }).waitFor();
    const beforeLoad = await gimfihiCount(page);
    await page.locator("button.load-more-link").click();
    await page.waitForFunction(
      () => {
        const params = new URL(location.href).searchParams;
        return params.get("count") === "40" && params.getAll("source")[0] === "cmn::mlatu";
      },
      null,
      { timeout: 120000 },
    );
    await page.waitForFunction(
      (before) => window.__jbotciOutgoingWorkerMessages.gimfihi === before + 1,
      beforeLoad,
      { timeout: 120000 },
    );
    await page.locator("button.gimfihi-candidate-button").nth(39).waitFor({ timeout: 120000 });
    assert.equal(await languages.first().inputValue(), "Old English");
    assert.equal(await rowAlerts(page).count(), 1);
    assert.equal((await rowAlerts(page).first().innerText()).trim(), languageAlert("old english"));
    assert.equal(await gimfihiCount(page), beforeLoad + 1);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps a weight error through Add until repair", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const opened = await openPage(browser, "/gimfihi?preset=&source=eng:5:kat");
  const { context, page, traps } = opened;
  const languages = page.locator("input.gimfihi-lang-input");
  const words = page.locator("input.gimfihi-word-input");
  try {
    await languages.first().waitFor({ timeout: 120000 });
    assert.equal(await languages.first().inputValue(), "eng");
    assert.equal(await words.first().inputValue(), "kat");
    await languages.first().fill("ang");
    await page.locator("button.gimfihi-generate-button").click();
    await page.locator(".gimfihi-candidate-button").first().waitFor({ timeout: 180000 });
    assert.equal(await languages.first().inputValue(), "ang");
    assert.equal(await words.first().inputValue(), "kat");
    assert.equal(await rowAlerts(page).count(), 0);
    const weight = page.locator("input.gimfihi-weight-number").first();
    await weight.fill("");
    await weight.press("Tab");
    const beforeReject = await gimfihiCount(page);
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: weightAlert }).waitFor();
    assert.equal(await gimfihiCount(page), beforeReject);
    await languages.first().fill("a b");
    await rowAlerts(page).filter({ hasText: languageAlert("a b") }).waitFor();
    assert.equal(await gimfihiCount(page), beforeReject);
    await languages.first().fill("ang");
    await rowAlerts(page).filter({ hasText: weightAlert }).waitFor();
    await page.locator("button.gimfihi-add-button").click();
    const firstRow = page.locator("tr.gimfihi-source-row").nth(0);
    const secondRow = page.locator("tr.gimfihi-source-row").nth(1);
    await secondRow.locator("input.gimfihi-lang-input").waitFor();
    assert.equal(await weight.inputValue(), "");
    assert.equal(await firstRow.locator(".gimfihi-weight-slider").isDisabled(), true);
    await page.locator("button.gimfihi-generate-button").click();
    assert.equal(await rowAlerts(page).count(), 1);
    assert.equal(await rowAlerts(page).innerText(), weightAlert);
    await weight.fill("5");
    await weight.press("Tab");
    await rowAlerts(page).filter({ hasText: languageAlert("") }).waitFor();
    assert.equal(await firstRow.locator("div.gimfihi-source-error[role=alert]").count(), 0);
    assert.equal((await secondRow.locator("div.gimfihi-source-error[role=alert]").innerText()).trim(), languageAlert(""));
    assert.equal(await gimfihiCount(page), beforeReject);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

const presetWords = ["mlatu", "gato", "kat", "gato", "kot", "kat"];
const partialPresetPath =
  "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::&source=eng::&source=spa::&source=rus::&source=ara::";

async function assertQuietLanguages(page) {
  assert.equal(await rowAlerts(page).count(), 0);
  const invalid = await page.locator("input.gimfihi-lang-input").evaluateAll((inputs) =>
    inputs.map((input) => input.getAttribute("aria-invalid")),
  );
  assert.deepEqual(invalid, invalid.map(() => "false"));
}

test("gimfihi closes row errors after Back to the blank page", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const opened = await openPage(browser, "/gimfihi");
  const { context, page, traps } = opened;
  const languages = page.locator("input.gimfihi-lang-input");
  const words = page.locator("input.gimfihi-word-input");
  try {
    await languages.first().waitFor({ timeout: 120000 });
    assert.equal(await languages.count(), 6);
    assert.equal(await words.first().inputValue(), "");
    for (let index = 0; index < presetWords.length; index += 1) {
      await words.nth(index).fill(presetWords[index]);
    }
    await page.locator("button.gimfihi-generate-button").click();
    await page.locator(".gimfihi-candidate-button").first().waitFor({ timeout: 180000 });
    await languages.first().fill("Old English");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("old english") }).waitFor();
    await page.goBack();
    await page.waitForFunction(
      () => {
        const wordInputs = [...document.querySelectorAll("input.gimfihi-word-input")];
        const langInputs = [...document.querySelectorAll("input.gimfihi-lang-input")];
        return (
          wordInputs.length === 6 &&
          wordInputs.every((input) => input.value === "") &&
          langInputs[0] &&
          langInputs[0].value === "cmn" &&
          langInputs[1] &&
          langInputs[1].value === "hin"
        );
      },
      null,
      { timeout: 30000 },
    );
    await assertQuietLanguages(page);
    await words.first().fill("gerku");
    await page.waitForFunction(
      () => {
        const word = document.querySelector("input.gimfihi-word-input");
        const lang = document.querySelector("input.gimfihi-lang-input");
        const alerts = document.querySelectorAll("div.gimfihi-source-error[role=alert]");
        return word && word.value === "gerku" && alerts.length === 0 && lang.getAttribute("aria-invalid") === "false";
      },
      null,
      { timeout: 30000 },
    );
    await page.goForward();
    await waitForRow(page, "cmn", "mlatu");
    await assertQuietLanguages(page);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi closes row errors after Back to a partial preset", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const opened = await openPage(browser, partialPresetPath);
  const { context, page, traps } = opened;
  const languages = page.locator("input.gimfihi-lang-input");
  const words = page.locator("input.gimfihi-word-input");
  try {
    await languages.first().waitFor({ timeout: 120000 });
    assert.equal(await languages.nth(1).inputValue(), "hin");
    assert.equal(await words.first().inputValue(), "mlatu");
    assert.equal(await words.nth(1).inputValue(), "");
    for (let index = 1; index < presetWords.length; index += 1) {
      await words.nth(index).fill(presetWords[index]);
    }
    await page.locator("button.gimfihi-generate-button").click();
    await page.locator(".gimfihi-candidate-button").first().waitFor({ timeout: 180000 });
    await languages.first().fill("Old English");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("old english") }).waitFor();
    await page.goBack();
    await page.waitForFunction(
      () => {
        const wordInputs = [...document.querySelectorAll("input.gimfihi-word-input")];
        const langInputs = [...document.querySelectorAll("input.gimfihi-lang-input")];
        return (
          langInputs[0] &&
          langInputs[0].value === "cmn" &&
          wordInputs[0] &&
          wordInputs[0].value === "mlatu" &&
          langInputs[1] &&
          langInputs[1].value === "hin" &&
          wordInputs[1] &&
          wordInputs[1].value === ""
        );
      },
      null,
      { timeout: 30000 },
    );
    await assertQuietLanguages(page);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi leaves the page on Back from a refused Generate and clears the alert on Forward", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const opened = await openPage(browser, "/settings");
  const { context, page, traps } = opened;
  const languages = page.locator("input.gimfihi-lang-input");
  const words = page.locator("input.gimfihi-word-input");
  try {
    await page.locator(".settings-page").waitFor({ timeout: 120000 });
    await page.evaluate(() => {
      window.__incompleteInputStartDocument = true;
      const link = document.createElement("a");
      link.id = "incomplete-input-gimfihi-link";
      link.href = "/gimfihi";
      link.textContent = "Open gimfihi";
      document.body.appendChild(link);
    });
    await page.locator("#incomplete-input-gimfihi-link").click();
    await page.waitForFunction(() => !window.__incompleteInputStartDocument, null, { timeout: 60000 });
    await languages.first().waitFor({ timeout: 120000 });
    await page.waitForFunction(
      () => location.href.includes("preset=1995") && location.href.includes("source="),
      null,
      { timeout: 30000 },
    );
    assert.equal(await languages.count(), 6);
    assert.equal(await languages.first().inputValue(), "cmn");
    assert.equal(await words.first().inputValue(), "");
    await languages.first().click();
    await languages.first().press("ControlOrMeta+a");
    await languages.first().press("Backspace");
    await languages.first().pressSequentially("Old English");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("old english") }).waitFor();
    await page.goBack();
    await page.waitForFunction(() => location.pathname === "/settings", null, { timeout: 30000 });
    await page.locator(".settings-page").waitFor({ timeout: 30000 });
    await page.goForward();
    await page.waitForFunction(
      () => {
        const wordInputs = [...document.querySelectorAll("input.gimfihi-word-input")];
        const langInputs = [...document.querySelectorAll("input.gimfihi-lang-input")];
        return (
          location.pathname === "/gimfihi" &&
          wordInputs.length === 6 &&
          wordInputs.every((input) => input.value === "") &&
          langInputs[0] &&
          langInputs[0].value === "cmn" &&
          langInputs[1] &&
          langInputs[1].value === "hin"
        );
      },
      null,
      { timeout: 30000 },
    );
    await assertQuietLanguages(page);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps the empty cmn word alert after Generate on an unedited blank page", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const opened = await openPage(browser, "/gimfihi");
  const { context, page, traps } = opened;
  const languages = page.locator("input.gimfihi-lang-input");
  const words = page.locator("input.gimfihi-word-input");
  try {
    await languages.first().waitFor({ timeout: 120000 });
    assert.equal(await languages.count(), 6);
    assert.equal(await languages.first().inputValue(), "cmn");
    assert.equal(await words.first().inputValue(), "");
    await page.locator("button.gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: emptyCmnWordAlert }).waitFor();
    await new Promise((resolve) => setTimeout(resolve, 300));
    assert.equal((await rowAlerts(page).innerText()).trim(), emptyCmnWordAlert);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi refuses a colon in a language without changing the result", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps, languages } = await openFreshCustomGimfihi(browser);
  try {
    const candidate = page.locator(".gimfihi-candidate-button").first();
    await candidate.waitFor({ timeout: 120000 });
    const word = await candidate.innerText();
    const url = page.url();
    const sent = await gimfihiCount(page);
    await languages.first().fill("eng:500");
    await page.locator(".gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: languageAlert("eng:500") }).waitFor({ timeout: 5000 });
    assert.equal(await rowAlerts(page).count(), 1);
    assert.equal(await languages.first().inputValue(), "eng:500");
    assert.equal(await candidate.innerText(), word);
    assert.equal(page.url(), url);
    assert.equal(await gimfihiCount(page), sent);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

for (const scorer of ["classic", "phonetic"]) {
  test(`gimfihi keeps IPA case with a warm ${scorer} cache`, { skip: !baseUrl }, async (t) => {
    const browser = await launch();
    t.after(() => browser.close());
    const path = `/gimfihi?preset=&source=eng:500:%5Bk%C3%A6t%5D&source=spa:500:gato&scorer=${scorer}`;
    const { context, page, traps } = await openPage(browser, path);
    try {
      const candidate = page.locator(".gimfihi-candidate-button").first();
      await candidate.waitFor({ timeout: 120000 });
      const winner = await candidate.innerText();
      const url = page.url();
      const sent = await gimfihiCount(page);
      const word = page.locator(".gimfihi-word-input").first();
      const generate = page.locator(".gimfihi-generate-button");
      await word.fill("[Kæt]");
      await rowAlerts(page).filter({ hasText: "K" }).waitFor();
      await generate.click();
      assert.equal(await word.inputValue(), "[Kæt]");
      assert.equal(await rowAlerts(page).count(), 1);
      assert.equal(await candidate.innerText(), winner);
      assert.equal(page.url(), url);
      assert.equal(await gimfihiCount(page), sent);
      await word.fill("[kæt]");
      await page.locator(".gimfihi-lang-input").first().fill(" ENG ");
      await generate.click();
      await page.waitForFunction(() => new URL(location.href).searchParams.get("source") === " ENG :500:[kæt]");
      await candidate.waitFor();
      assert.equal(await rowAlerts(page).count(), 0);
      assert.equal(await gimfihiCount(page), sent);
      await page.goto(new URL(path.replace("%5Bk", "%5BK"), baseUrl).href);
      await rowAlerts(page).filter({ hasText: "K" }).waitFor({ timeout: 120000 });
      await page.waitForFunction(() => window.__jbotciOutgoingWorkerMessages.gimfihi === 1);
      await page.locator(".gimfihi-status", { hasText: "Loading" }).waitFor({ state: "hidden" });
      assert.equal(await page.locator(".gimfihi-candidate-button").count(), 0);
      assert.equal(await page.locator('[role="alert"]').count(), 1);
      assertNoTraps(traps);
    } finally {
      await context.close();
    }
  });
}

test("gimfihi leaves a missing custom weight blank on Add", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, "/gimfihi?preset=&source=eng::kat");
  try {
    const weights = page.locator(".gimfihi-weight-number");
    await weights.first().waitFor({ timeout: 120000 });
    await page.waitForFunction(() => window.__jbotciOutgoingWorkerMessages.gimfihi === 1);
    const url = page.url();
    const generate = page.locator(".gimfihi-generate-button");
    for (const add of [false, true]) {
      if (add) await page.locator(".gimfihi-add-button").click();
      assert.equal(await weights.first().inputValue(), "");
      await generate.click();
      await rowAlerts(page).filter({ hasText: weightAlert.replace("ang`", "eng`") }).waitFor();
      assert.equal(await rowAlerts(page).count(), 1);
    }
    assert.equal(await weights.nth(1).inputValue(), "1");
    await weights.first().fill("5");
    await generate.click();
    await rowAlerts(page).filter({ hasText: languageAlert("") }).waitFor();
    assert.equal(await rowAlerts(page).count(), 1);
    assert.equal(await gimfihiCount(page), 1);
    assert.equal(page.url(), url);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

const completePreset =
  "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat";

async function replaceByKeys(input, text) {
  await input.press("Control+a");
  await input.pressSequentially(text);
}

test("gimfihi keeps a cleared preset weight empty until blur", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, completePreset);
  try {
    const weight = page.locator(".gimfihi-weight-number").first();
    await weight.waitFor({ timeout: 120000 });
    assert.equal(await weight.inputValue(), "347");
    await weight.press("End");
    for (const expected of ["34", "3", ""]) {
      await weight.press("Backspace");
      assert.equal(await weight.inputValue(), expected);
    }
    await weight.pressSequentially("500");
    assert.equal(await weight.inputValue(), "500");
    await weight.press("Control+a");
    await weight.press("Delete");
    assert.equal(await weight.inputValue(), "");
    await weight.press("Tab");
    assert.equal(await weight.inputValue(), "347");
    await page.locator(".gimfihi-generate-button").click();
    await page.waitForURL(/shape=/);
    assert.equal(new URL(page.url()).searchParams.get("source"), "cmn::mlatu");

    await replaceByKeys(weight, "8");
    await weight.press("Backspace");
    await page.goBack();
    await page.waitForFunction(() => document.querySelector(".gimfihi-weight-number").value === "347");
    await replaceByKeys(weight, "500");
    await page.locator(".gimfihi-weight-slider").first().press("ArrowRight");
    assert.equal(await weight.inputValue(), "501");
    await replaceByKeys(weight, "500");
    await page.locator(".gimfihi-preset-control select").selectOption("evenly");
    assert.equal(await weight.inputValue(), await page.locator(".gimfihi-weight-slider").first().inputValue());
    assert.notEqual(await weight.inputValue(), "500");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps an invalid explicit weight separate from an omitted one", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, completePreset);
  try {
    const weight = page.locator(".gimfihi-weight-number").first();
    const slider = page.locator(".gimfihi-weight-slider").first();
    const generate = page.locator(".gimfihi-generate-button");
    await page.locator(".gimfihi-candidate-button").first().waitFor({ timeout: 120000 });
    const sent = await gimfihiCount(page);
    await replaceByKeys(weight, "0");
    await weight.press("Tab");
    assert.equal(await weight.inputValue(), "0");
    assert.ok(await slider.isDisabled());
    await generate.click();
    await rowAlerts(page).filter({ hasText: "source weight" }).waitFor();
    assert.equal(await weight.inputValue(), "0");
    assert.equal(await gimfihiCount(page), sent);
    await replaceByKeys(weight, " 400 ");
    await weight.press("Tab");
    assert.equal(await weight.inputValue(), " 400 ");
    assert.equal(await slider.inputValue(), "400");
    await generate.click();
    await page.waitForFunction(() => new URL(location.href).searchParams.get("source") === "cmn: 400 :mlatu");
    assert.equal(await weight.inputValue(), " 400 ");
    assert.equal(await rowAlerts(page).count(), 0);
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi shows the invalid weight from a link", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, "/gimfihi?preset=&source=eng:0:kat");
  try {
    const weight = page.locator(".gimfihi-weight-number").first();
    await weight.waitFor({ timeout: 120000 });
    assert.equal(await weight.inputValue(), "0");
    assert.ok(await page.locator(".gimfihi-weight-slider").first().isDisabled());
    await page.locator(".gimfihi-generate-button").click();
    await rowAlerts(page).filter({ hasText: "source weight" }).waitFor();
    assert.equal(await weight.inputValue(), "0");
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});

test("gimfihi keeps keyboard edits and pasted text in all three fields", { skip: !baseUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());
  const { context, page, traps } = await openPage(browser, "/gimfihi?preset=&source=eng:5:kat");
  try {
    for (const [field, text] of [["lang-input", " ENG "], ["word-input", "[Ka"], ["weight-number", " 007 "]]) {
      const input = page.locator(".gimfihi-" + field).first();
      await input.waitFor({ timeout: 120000 });
      await replaceByKeys(input, "1");
      await input.press("Backspace");
      assert.equal(await input.inputValue(), "");
      await input.pressSequentially(text);
      assert.equal(await input.inputValue(), text);
      await input.press("Control+a");
      await input.press("Control+c");
      await replaceByKeys(input, "2");
      assert.equal(await input.inputValue(), "2");
      await input.press("Control+a");
      await input.press("Control+v");
      assert.equal(await input.inputValue(), text);
      await input.press("Tab");
      assert.equal(await input.inputValue(), text);
    }
    assertNoTraps(traps);
  } finally {
    await context.close();
  }
});
