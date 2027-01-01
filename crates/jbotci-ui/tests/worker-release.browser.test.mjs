// Set JBOTCI_TEST_PUBLIC to the public directory of a debug web build.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import test from "node:test";

const root = process.env.JBOTCI_TEST_PUBLIC;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const screenshotDir = process.env.JBOTCI_SCREENSHOTS_DIR;

for (const changed of [true, false]) {
 for (const missing of ["script", "wasm"]) {
  for (const width of [390, 1280]) {
   for (const pageKind of (changed && missing === "wasm" && width === 390 ? ["gentufa", "gimfihi", "cukta"] : ["gentufa"])) {
    test(`${engine}: worker import after release, changed=${changed}, missing=${missing}, width=${width}, page=${pageKind}`, { skip: !root }, async () => {
      const snippets = await readdir(path.join(root, "wasm/snippets"));
      const ui = snippets.find((name) => name.startsWith("jbotci-ui-"));
      assert.ok(ui);
      const shell = await readFile(path.join(root, "index.html"), "utf8");
      const mainPath = /const generatedJsPath = "([^"]+)"/.exec(shell)?.[1];
      assert.ok(mainPath);
      const wasmPath = /const generatedWasmPath = "([^"]+)"/.exec(shell)?.[1];
      assert.ok(wasmPath);
      let released = false;
      const server = createServer(async (req, res) => {
        const pathname = new URL(req.url, "http://localhost").pathname;
        if (released && pathname === `/${missing === "wasm" ? wasmPath : mainPath}`) {
          res.writeHead(404).end();
          return;
        }
        let file = pathname === "/" || pathname === "/gentufa" || pathname === "/gimfihi" || pathname.startsWith("/cukta") ? "index.html" : pathname.slice(1);
        try {
          let bytes = file === "index.html" ? shell : await readFile(path.join(root, file));
          if (file === "index.html" && released && changed) {
            bytes = bytes.replace(/(<meta name="jbotci-main-module" content=")[^"]+/, "$1new-release.js");
          }
          const ext = path.extname(file);
          const type = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".wasm": "application/wasm", ".css": "text/css" }[ext] || "application/octet-stream";
          res.writeHead(200, { "Content-Type": type, "Cache-Control": "no-store" }).end(bytes);
        } catch (_) { res.writeHead(404).end(); }
      });
      await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
      const url = `http://127.0.0.1:${server.address().port}`;
      const require = createRequire(import.meta.url);
      const browser = await require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core")[engine].launch({ headless: true });
      try {
        const page = await browser.newPage({ viewport: { width, height: pageKind === "gentufa" ? 800 : 660 }, serviceWorkers: "block" });
        await page.addInitScript(() => {
          const originalFetch = globalThis.fetch;
          globalThis.fetch = async (...args) => {
            const response = await originalFetch(...args);
            if (new URL(response.url).pathname === "/gentufa") {
              const text = response.text.bind(response);
              response.text = async () => {
                const body = await text();
                window.__versionBodyRead = true;
                return body;
              };
            }
            return response;
          };
        });
        await page.goto(`${url}/${pageKind}${pageKind === "gimfihi" ? "?preset=1995" : pageKind === "cukta" ? "/section/3.1" : ""}`);
        if (pageKind === "cukta") {
          await page.locator("article.cll-section-content").waitFor({ timeout: 120000 });
          await page.getByRole("button", { name: "Show table of contents" }).hover();
        }
        const field = pageKind === "gimfihi" ? page.locator(".gimfihi-word-input").last()
          : pageKind === "cukta" ? page.getByPlaceholder("Search sections") : page.locator("#gentufa-text");
        await field.waitFor({ timeout: 120000 });
        const fields = pageKind === "gimfihi" ? page.locator(".gimfihi-word-input") : field;
        const input = pageKind === "gentufa" ? "mi klama do" : pageKind === "gimfihi" ? "klama" : "";
        for (let i = 0; i < await fields.count(); i++) {
          await fields.nth(i).click();
          await fields.nth(i).press("ControlOrMeta+A");
          await fields.nth(i).press("Backspace");
          if (input) await fields.nth(i).pressSequentially(input);
        }
        const before = await page.locator(".spa-shell").boundingBox();
        let versionResponse;
        if (pageKind === "gimfihi") {
          await page.getByRole("button", { name: "Open IPA input quick reference" }).click();
          await page.getByRole("dialog", { name: "IPA input quick reference" }).waitFor();
          versionResponse = page.waitForResponse((response) => new URL(response.url()).pathname === "/gentufa" && response.request().resourceType() === "fetch");
        }
        released = true;
        await page.evaluate(async (modulePath) => {
          const compute = await import(modulePath);
          compute.jbotciComputeConfigureWorker(`/assets/compute-worker.js?release-test=1`);
        }, `/wasm/snippets/${ui}/assets/compute.js`);
        if (pageKind === "gimfihi") {
          await versionResponse;
          await page.waitForFunction(() => window.__versionBodyRead === true);
          assert.equal(await page.locator("#jbotci-update-notice").count(), 0);
          await page.evaluate(() => {
            const trigger = document.getElementById("gimfihi-ipa-help-trigger");
            const focus = trigger.focus;
            window.__helpFocusRestored = false;
            trigger.focus = function (...args) {
              focus.apply(this, args);
              window.__helpFocusRestored = true;
            };
          });
          await page.getByRole("button", { name: "Close IPA input quick reference" }).click();
          await page.waitForFunction(() => window.__helpFocusRestored && document.activeElement?.id === "gimfihi-ipa-help-trigger");
        }
        if (pageKind === "cukta") {
          await page.evaluate(async (modulePath) => {
            const compute = await import(modulePath);
            await compute.jbotciComputeRequest("release-test", "{}").catch(() => {});
          }, `/wasm/snippets/${ui}/assets/compute.js`);
        } else {
          if (pageKind === "gimfihi") {
            await page.locator("button.gimfihi-generate-button").focus();
            await page.keyboard.press("Enter");
          }
          else await page.getByRole("button", { name: "Parse", exact: true }).click();
          const failure = page.locator(pageKind === "gimfihi" ? ".dictionary-error" : ".gentufa-diagnostics-pane").filter({ hasText: missing === "wasm" ? "Dioxus app module wasm initialization failed" : "Dioxus app module did not load" });
          await failure.waitFor({ timeout: 30000 });
        }
        const notice = page.getByRole("alert").filter({ hasText: "jbotci has a new version." });
        if (changed) {
          await notice.waitFor({ timeout: 30000 });
          assert.equal(await field.inputValue(), input);
          if (pageKind !== "gentufa") {
            const after = await page.locator(".spa-shell").boundingBox();
            assert.deepEqual(after, before);
            const pane = page.locator(pageKind === "cukta" ? ".cll-toc-scroll" : ".spa-main");
            if (pageKind === "cukta") assert.equal(await pane.evaluate((node) => node.scrollHeight > node.clientHeight), true);
            const offsets = [];
            for (const end of ["top", "bottom"]) {
              await pane.evaluate((node, end) => { node.scrollTop = end === "top" ? 0 : node.scrollHeight; }, end);
              offsets.push(await pane.evaluate((node) => node.scrollTop));
              const box = await notice.boundingBox();
              assert.ok(box && box.y >= 0 && box.y + box.height <= 660 && box.x >= 0 && box.x + box.width <= 390);
            }
            if (pageKind === "cukta") assert.ok(offsets[1] > offsets[0]);
            const close = notice.getByRole("button", { name: "Close" });
            assert.equal(await notice.getByRole("button").count(), 1);
            for (const button of [close]) {
              const box = await button.boundingBox();
              assert.ok(box);
              assert.equal(await button.evaluate((node) => { const r = node.getBoundingClientRect(); return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === node; }), true);
            }
            await close.click();
            await notice.waitFor({ state: "detached" });
            assert.equal(await field.inputValue(), input);
            await page.evaluate(async (modulePath) => {
              const compute = await import(modulePath);
              await compute.jbotciComputeRequest("release-retry", "{}").catch(() => {});
            }, `/wasm/snippets/${ui}/assets/compute.js`);
            await notice.waitFor({ timeout: 30000 });
            assert.equal(await notice.getByRole("button").count(), 1);
          }
          if (screenshotDir) await page.screenshot({ path: path.join(screenshotDir, `worker-release-${width}.png`) });
        } else {
          await page.waitForTimeout(500);
          assert.equal(await notice.count(), 0);
        }
      } finally {
        await browser.close();
        await new Promise((resolve) => server.close(resolve));
      }
    });
   }
  }
 }
}

test(`${engine}: a missing worker entry reports an error before any message`, async () => {
  const server = createServer((req, res) => {
    if (req.url === "/missing-worker.js") {
      res.writeHead(404, { "Content-Type": "text/javascript" }).end();
    } else {
      res.writeHead(200, { "Content-Type": "text/html" }).end("<!doctype html>");
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const require = createRequire(import.meta.url);
  const browser = await require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core")[engine].launch({ headless: true });
  try {
    const page = await browser.newPage();
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const firstEvent = await page.evaluate(() => new Promise((resolve) => {
      const worker = new Worker("/missing-worker.js", { type: "module" });
      worker.onmessage = () => resolve("message");
      worker.onerror = () => resolve("error");
      setTimeout(() => resolve("timeout"), 5000);
    }));
    assert.equal(firstEvent, "error");
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
