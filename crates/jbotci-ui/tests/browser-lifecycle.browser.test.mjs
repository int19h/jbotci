// Set JBOTCI_LIFECYCLE_URL to the served browser_lifecycle.js module.
// The host page must have an empty #main element and use the /settings route.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const moduleUrl = process.env.JBOTCI_LIFECYCLE_URL;
const require = createRequire(import.meta.url);

test("the browser history releases pending scroll frames and its popstate listener", { skip: !moduleUrl }, async () => {
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
  const browser = await drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(new URL("/settings", moduleUrl).href);
    const readings = await page.evaluate(async (url) => {
      const lifecycle = await import(url);
      await lifecycle.default();
      // Keep application font follow-ups pending throughout this case.
      Object.defineProperty(document, "fonts", { value: { ready: new Promise(() => {}) } });
      const frames = new Map();
      const writes = [];
      let nextId = 1;
      window.requestAnimationFrame = (callback) => {
        const id = nextId++;
        frames.set(id, callback);
        return id;
      };
      window.cancelAnimationFrame = (id) => frames.delete(id);
      window.scrollTo = (x, y) => writes.push([x, y]);
      const results = [];
      const record = () => results.push({ queued: frames.size, writes: writes.splice(0) });
      const dispatch = (y) => {
        history.replaceState([0, y], "");
        window.dispatchEvent(new PopStateEvent("popstate", { state: history.state }));
      };
      const frame = () => {
        const pending = [...frames.values()];
        frames.clear();
        for (const callback of pending) callback(performance.now());
      };

      const mount = () => {
        lifecycle.mount();
        lifecycle.pump();
        if (!document.querySelector(".spa-shell")) throw new Error("The app shell did not mount");
        // Drain the initial topbar measurement before probing popstate.
        while (frames.size) {
          frame();
          lifecycle.pump();
        }
        writes.length = 0;
      };

      mount();
      dispatch(101);
      record();
      frame();
      lifecycle.pump();
      record();
      dispatch(202);
      record();
      lifecycle.unmount();
      frame();
      record();
      dispatch(303);
      frame();
      record();

      document.querySelector("#main").replaceChildren();
      mount();
      dispatch(404);
      record();
      frame();
      lifecycle.pump();
      record();
      lifecycle.unmount();
      return results;
    }, moduleUrl);

    assert.deepEqual(readings, [
      { queued: 1, writes: [] },
      { queued: 0, writes: [[0, 101]] },
      { queued: 1, writes: [] },
      { queued: 0, writes: [] },
      { queued: 0, writes: [] },
      { queued: 1, writes: [] },
      { queued: 0, writes: [[0, 404]] },
    ]);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});
