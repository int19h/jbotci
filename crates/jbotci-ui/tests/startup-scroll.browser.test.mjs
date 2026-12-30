// Run against the real app and server from cukta-first-open.browser.test.mjs.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import {
  APP_PANE, panePosition, paneTrace, savePanePosition, settleScroll, tracePaneScroll, WAIT,
} from "./pane-scroll-browser.mjs";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const gimfihi = "/gimfihi?preset=1995&source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat";
const gimfihiReady = ".gimfihi-results-table tbody tr";
const gentufa = (words, copies) => encodeURIComponent(Array(copies).fill(words).join(" .i "));

async function withApp(viewport, body) {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  try {
    const page = await browser.newPage({ viewport, serviceWorkers: "block" });
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.addInitScript(tracePaneScroll);
    await body(page);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
}

async function open(page, path) {
  await page.goto(new URL(`${basePath}${path}`, appUrl).href);
}

async function selectInteriorPosition(page, wanted) {
  return page.locator(APP_PANE).evaluate((pane, wanted) => {
    const maximum = pane.scrollHeight - pane.clientHeight;
    return maximum < wanted ? maximum - 1 : wanted;
  }, wanted);
}

async function verifyReload(page, { path, ready, wanted, control }) {
  await open(page, path);
  const result = page.locator(ready).first();
  await result.waitFor(WAIT);
  await settleScroll(page);
  const y = await selectInteriorPosition(page, wanted);
  assert.ok(y > 0, `the app pane must scroll at ${path}`);
  const key = await savePanePosition(page, APP_PANE, y);

  await page.reload();
  await result.waitFor(WAIT);
  await settleScroll(page);
  const trace = await paneTrace(page);
  assert.equal(await panePosition(page, APP_PANE), y, JSON.stringify(trace));
  if (!control) {
    assert.equal(trace.filter((event) => event.kind === "read" && event.key === key).length, 1);
    assert.ok(!trace.some((event) => event.kind === "window" && event.y === y), trace);
  }
}

for (const width of [390, 1280]) {
  for (const { name, path, ready, wanted, height = 800, control = false } of [
    { name: "Vlacku", path: "/vlacku?q=%2F.*%2F&count=10", ready: ".dictionary-results .result-card", wanted: 1200 },
    { name: "Gimfihi", path: gimfihi, ready: gimfihiReady, wanted: width === 390 ? 1200 : 990 },
    { name: "Gentufa tree", path: `/gentufa?view=tree&text=${gentufa("mi klama", 12)}`, ready: ".gentufa-result-stack .spa-gentufa-table", wanted: 250, height: 560 },
    { name: "Gentufa blocks", path: `/gentufa?text=${gentufa("lo mlatu cu klama", 24)}`, ready: ".gentufa-result-stack .block", wanted: 250, height: 560 },
    { name: "Settings", path: "/settings", ready: ".settings-page .settings-section", wanted: width === 390 ? 702 : 275, control: true },
  ]) {
    test(`${engine}: ${name} reload at width ${width}`, { skip: !appUrl }, async () => {
      await withApp({ width, height }, async (page) => {
        if (name === "Gentufa blocks" && width === 1280) {
          await open(page, path);
          const result = page.locator(ready).first();
          await result.waitFor(WAIT);
          await page.reload();
          await result.waitFor(WAIT);
          await settleScroll(page);
          const pane = page.locator(APP_PANE);
          assert.equal(await pane.evaluate((pane) => pane.scrollHeight - pane.clientHeight), 0);
        } else {
          await verifyReload(page, { path, ready, wanted, control });
        }
      });
    });
  }
}

test(`${engine}: a reader can scroll Gimfihi before the reload reply`, { skip: !appUrl }, async () => {
  await withApp({ width: 390, height: 800 }, async (page) => {
    await page.addInitScript(() => {
      if (!sessionStorage.getItem("test.hold-gimfihi")) return;
      const NativeWorker = window.Worker;
      window.Worker = class extends NativeWorker {
        constructor(url, options) {
          super(url, options);
          this.compute = String(url).includes("compute-worker");
        }
        set onmessage(handler) {
          super.onmessage = (event) => {
            if (this.compute && event.data?.kind !== "ready" && !window.__answerGimfihi) {
              window.__answerGimfihi = () => handler(event);
            } else {
              handler(event);
            }
          };
        }
      };
    });
    await open(page, gimfihi);
    const result = page.locator(gimfihiReady).first();
    await result.waitFor(WAIT);
    const key = await savePanePosition(page, APP_PANE, 1200);
    await page.evaluate(() => sessionStorage.setItem("test.hold-gimfihi", "yes"));
    await page.reload();
    await page.waitForFunction(() => !!window.__answerGimfihi, null, WAIT);
    assert.equal(await page.evaluate(() => performance.getEntriesByType("navigation")[0]?.type), "reload");
    await settleScroll(page);
    assert.equal(await savePanePosition(page, APP_PANE, 30), key);
    // Change the rendered top bar while the result still waits.
    await page.locator("button.app-topbar-settings-toggle").evaluate((button) => button.click());
    await page.locator('button.app-topbar-settings-toggle[aria-expanded="true"]').waitFor(WAIT);
    await settleScroll(page);
    await page.locator(APP_PANE).evaluate((pane) => { pane.scrollTop = 60; });
    await settleScroll(page);
    assert.equal(await panePosition(page, APP_PANE), 60);
    const savedPosition = () => page.evaluate((key) => sessionStorage.getItem(key), key);
    assert.equal(await savedPosition(), "60", "the second movement must save while the reply waits");
    await page.evaluate(() => window.__answerGimfihi());
    await result.waitFor(WAIT);
    await settleScroll(page);
    assert.equal(await savedPosition(), "60");
    const writes = (await paneTrace(page)).filter((event) => event.kind === "write" || event.kind === "window");
    assert.ok(!writes.some(({ y }) => y === 1200), writes);
    assert.equal(await panePosition(page, APP_PANE), 60);
    await page.evaluate(() => sessionStorage.removeItem("test.hold-gimfihi"));
    await page.reload();
    await result.waitFor(WAIT);
    await settleScroll(page);
    assert.equal(await savedPosition(), "60");
    assert.equal(await panePosition(page, APP_PANE), 60);
    assert.ok(!(await paneTrace(page)).some(({ kind, y }) =>
      (kind === "write" || kind === "window") && y === 1200));
  });
});
