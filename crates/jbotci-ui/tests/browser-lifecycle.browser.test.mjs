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

      let earlyUpdates = 0;
      window.addEventListener("probe-history-update", () => earlyUpdates++);
      document.querySelector("#main").replaceChildren();
      lifecycle.mount_history_probe();
      dispatch(505);
      record();
      frame();
      lifecycle.pump();
      record();
      lifecycle.unmount();
      dispatch(606);
      frame();
      record();
      return { results, earlyUpdates };
    }, moduleUrl);

    assert.equal(readings.earlyUpdates, 1);
    assert.deepEqual(readings.results, [
      { queued: 1, writes: [] },
      { queued: 0, writes: [[0, 101]] },
      { queued: 1, writes: [] },
      { queued: 0, writes: [] },
      { queued: 0, writes: [] },
      { queued: 1, writes: [] },
      { queued: 0, writes: [[0, 404]] },
      { queued: 1, writes: [] },
      { queued: 0, writes: [[0, 505]] },
      { queued: 0, writes: [] },
    ]);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test("layout passes run in the dispatching component scope", { skip: !moduleUrl }, async () => {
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
    const results = await page.evaluate(async (url) => {
      const lifecycle = await import(url);
      await lifecycle.default();
      const timers = new Map();
      const frames = new Map();
      let nextId = 1;
      let peak = 0;
      function enqueue(queue, callback, delay) {
        const id = nextId++;
        queue.set(id, { callback, delay });
        peak = Math.max(peak, timers.size + frames.size);
        return id;
      }
      window.setTimeout = (callback, delay) => enqueue(timers, callback, delay);
      window.clearTimeout = (id) => timers.delete(id);
      window.requestAnimationFrame = (callback) => enqueue(frames, callback, 0);
      window.cancelAnimationFrame = (id) => frames.delete(id);
      const release = (queue) => {
        const jobs = [...queue.values()];
        queue.clear();
        for (const { callback } of jobs) callback(performance.now());
        lifecycle.pump();
      };
      const cases = [];
      const start = (delay, frames, block = false) => {
        lifecycle.mount_scheduler();
        peak = 0;
        lifecycle.schedule_passes(delay, frames, block);
      };
      const stop = () => {
        const bodies = lifecycle.pass_bodies();
        lifecycle.unmount();
        cases.push({ bodies, timers: timers.size, frames: frames.size, peak });
      };

      for (const [delay, count] of [[30, 2], [0, 0], [0, 255]]) {
        start(delay, count);
        lifecycle.pump();
        if ([...timers.values()][0]?.delay !== delay) throw new Error("Unexpected delay");
        release(timers);
        for (let i = 0; i < count; i++) release(frames);
        stop();
      }

      start(30, 2);
      stop();
      start(30, 2);
      lifecycle.pump();
      stop();
      start(30, 2);
      lifecycle.pump();
      release(timers);
      stop();
      start(30, 2);
      lifecycle.pump();
      release(timers);
      release(frames);
      stop();
      start(30, 2, true);
      lifecycle.pump();
      release(timers);
      if (typeof window.jbotciProbeResolveEval !== "function") throw new Error("The eval did not start");
      if (frames.size !== 0) throw new Error("Queued a frame before the first body finished");
      stop();
      window.jbotciProbeResolveEval();
      delete window.jbotciProbeResolveEval;
      await Promise.resolve();
      if (frames.size !== 0) throw new Error("The eval woke a dropped layout task");
      return cases;
    }, moduleUrl);

    assert.deepEqual(results, [
      { bodies: 3, timers: 0, frames: 0, peak: 1 },
      { bodies: 1, timers: 0, frames: 0, peak: 1 },
      { bodies: 256, timers: 0, frames: 0, peak: 1 },
      { bodies: 0, timers: 0, frames: 0, peak: 0 },
      { bodies: 0, timers: 0, frames: 0, peak: 1 },
      { bodies: 1, timers: 0, frames: 0, peak: 1 },
      { bodies: 2, timers: 0, frames: 0, peak: 1 },
      { bodies: 1, timers: 0, frames: 0, peak: 1 },
    ]);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test("a shell releases its listeners and unfinished font work", { skip: !moduleUrl }, async () => {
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
    const mounts = await page.evaluate(async (url) => {
      const lifecycle = await import(url);
      await lifecycle.default();
      const shellListeners = new Set();
      const fontListeners = new Set();
      const timers = new Set();
      const frames = new Set();
      const activeMutationObservers = new Set();
      const activeResizeObservers = new Set();
      let nextId = 1;
      const NativeMutationObserver = window.MutationObserver;
      window.MutationObserver = class extends NativeMutationObserver {
        observe(...args) {
          activeMutationObservers.add(this);
          return super.observe(...args);
        }
        disconnect() {
          activeMutationObservers.delete(this);
          return super.disconnect();
        }
      };
      const NativeResizeObserver = window.ResizeObserver;
      window.ResizeObserver = class extends NativeResizeObserver {
        observe(...args) {
          activeResizeObservers.add(this);
          return super.observe(...args);
        }
        disconnect() {
          activeResizeObservers.delete(this);
          return super.disconnect();
        }
      };
      const add = EventTarget.prototype.addEventListener;
      const remove = EventTarget.prototype.removeEventListener;
      EventTarget.prototype.addEventListener = function (name, callback, options) {
        const result = add.call(this, name, callback, options);
        if (name === "settled") fontListeners.add(callback);
        if ((this === window || this === document) &&
            ["mouseover", "click", "focusin", "keydown", "resize", "load", "scroll"].includes(name)) {
          shellListeners.add(callback);
        }
        return result;
      };
      EventTarget.prototype.removeEventListener = function (name, callback, options) {
        const result = remove.call(this, name, callback, options);
        shellListeners.delete(callback);
        fontListeners.delete(callback);
        return result;
      };
      window.setTimeout = () => {
        const id = nextId++;
        timers.add(id);
        return id;
      };
      window.clearTimeout = (id) => timers.delete(id);
      window.requestAnimationFrame = () => {
        const id = nextId++;
        frames.add(id);
        return id;
      };
      window.cancelAnimationFrame = (id) => frames.delete(id);
      const countMounted = () => [
        shellListeners.size,
        fontListeners.size,
        activeMutationObservers.size,
        activeResizeObservers.size,
      ];
      const countUnmounted = () => [
        shellListeners.size,
        fontListeners.size,
        timers.size,
        frames.size,
        activeMutationObservers.size,
        activeResizeObservers.size,
        Number(Boolean(document.__jbotciDialectEditorSync)),
      ];
      const samples = [];
      for (let i = 0; i < 64; i++) {
        let settle;
        const ready = new Promise((resolve, reject) => { settle = i % 2 === 0 ? resolve : reject; });
        Object.defineProperty(document, "fonts", { configurable: true, value: { ready } });
        lifecycle.mount();
        lifecycle.pump();
        const before = countMounted();
        if (i === 0) {
          for (let update = 0; update < 64; update++) {
            const shell = document.querySelector(".spa-shell");
            const dark = !shell.classList.contains("theme-night");
            const label = dark ? "Use dark theme" : "Use light theme";
            document.querySelector(`button[aria-label="${label}"]`).click();
            lifecycle.pump();
            if (document.querySelector(".spa-shell") !== shell ||
                !shell.classList.contains(dark ? "theme-night" : "theme-day") ||
                shellListeners.size !== 12) {
              throw new Error(`Unexpected shell render ${update}`);
            }
          }
        }
        window.dispatchEvent(new Event("resize"));
        lifecycle.pump();
        const after = countMounted();
        lifecycle.unmount();
        document.querySelector("#main").replaceChildren();
        settle();
        await Promise.resolve();
        await Promise.resolve();
        window.dispatchEvent(new Event("resize"));
        samples.push({ before, after, unmounted: countUnmounted() });
      }
      return samples;
    }, moduleUrl);
    assert.equal(mounts.length, 64);
    for (const [index, sample] of mounts.entries()) {
      assert.deepEqual(sample.before, [12, 5, 1, 2], `mount ${index}`);
      assert.deepEqual(sample.after, [12, 5, 1, 2], `resize on mount ${index}`);
      assert.deepEqual(sample.unmounted, [0, 0, 0, 0, 0, 0, 0], `drop on mount ${index}`);
    }
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test("debounces and dropdown installation release their guards and an anchor scrolls immediately", { skip: !moduleUrl }, async () => {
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
      const timers = new Map();
      const realAdd = EventTarget.prototype.addEventListener;
      const realRemove = EventTarget.prototype.removeEventListener;
      const added = new Set();
      let attempt = 0;
      let nextId = 1;
      let time = 0;
      let failAdd = true;
      window.setTimeout = (callback, delay) => {
        const id = nextId++;
        timers.set(id, { callback, at: time + delay });
        return id;
      };
      window.clearTimeout = (id) => timers.delete(id);
      const advance = (delta, dispatch = true) => {
        time += delta;
        for (const [id, timer] of timers) {
          if (timer.at <= time) {
            timers.delete(id);
            timer.callback();
          }
        }
        if (dispatch) lifecycle.pump();
      };
      const reads = [];
      lifecycle.mount_scheduler();
      lifecycle.search("kla");
      advance(100);
      lifecycle.search("klama");
      reads.push(timers.size);
      advance(899);
      reads.push(lifecycle.committed_query());
      advance(1);
      reads.push(lifecycle.committed_query());

      const length = history.length;
      lifecycle.queue_route_push();
      lifecycle.queue_route_push();
      reads.push(timers.size);
      lifecycle.cancel_route_push();
      advance(450);
      reads.push(history.length - length);

      const pane = document.createElement("div");
      pane.dataset.cuktaScroll = "main";
      pane.style.cssText = "height: 40px; overflow: auto; padding-top: 100px;";
      const anchor = document.createElement("div");
      anchor.id = "probe";
      anchor.style.height = "200px";
      pane.append(anchor);
      document.body.append(pane);
      lifecycle.queue_anchor_scroll();
      lifecycle.pump();
      reads.push(pane.scrollTop, timers.size);

      let releaseFonts;
      const heldFonts = new Promise((resolve) => { releaseFonts = resolve; });
      const settledListeners = new Set();
      Object.defineProperty(document, "fonts", {
        configurable: true,
        value: { status: "loading", ready: heldFonts },
      });
      EventTarget.prototype.addEventListener = function (name, callback, options) {
        if (name === "settled") settledListeners.add(callback);
        return realAdd.call(this, name, callback, options);
      };
      EventTarget.prototype.removeEventListener = function (name, callback, options) {
        if (name === "settled") settledListeners.delete(callback);
        return realRemove.call(this, name, callback, options);
      };
      pane.scrollTop = 0;
      lifecycle.queue_anchor_scroll();
      lifecycle.pump();
      reads.push(pane.scrollTop, settledListeners.size);
      lifecycle.unmount();
      reads.push(settledListeners.size);
      releaseFonts();
      await heldFonts;
      advance(30, false);
      reads.push(pane.scrollTop, timers.size);
      delete document.fonts;

      EventTarget.prototype.addEventListener = function (name, callback, options) {
        if (this === document && options === true && ["pointerdown", "focusin", "keydown"].includes(name)) {
          attempt++;
          if (failAdd && attempt === 2) throw new Error("injected add failure");
          added.add(callback);
        }
        return realAdd.call(this, name, callback, options);
      };
      EventTarget.prototype.removeEventListener = function (name, callback, options) {
        added.delete(callback);
        return realRemove.call(this, name, callback, options);
      };
      lifecycle.mount_dropdown();
      reads.push(attempt, added.size);
      document.dispatchEvent(new Event("pointerdown"));
      lifecycle.unmount();
      failAdd = false;
      lifecycle.mount_dropdown();
      reads.push(added.size);
      lifecycle.unmount();
      reads.push(added.size);
      document.dispatchEvent(new Event("pointerdown"));
      return reads;
    }, moduleUrl);

    assert.deepEqual(readings, [1, "", "klama", 1, 0, 100, 0, 0, 1, 0, 0, 0, 2, 0, 3, 0]);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test("settled shell resize work grows with the number of events", { skip: !moduleUrl }, async () => {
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
    const measurements = await page.evaluate(async (url) => {
      const lifecycle = await import(url);
      await lifecycle.default();
      Object.defineProperty(document, "fonts", { value: { ready: new Promise(() => {}) } });
      const timers = new Map();
      const frames = new Map();
      let nextId = 1;
      function enqueue(queue, callback) {
        const id = nextId++;
        queue.set(id, callback);
        return id;
      }
      window.setTimeout = (callback) => enqueue(timers, callback);
      window.clearTimeout = (id) => timers.delete(id);
      window.requestAnimationFrame = (callback) => enqueue(frames, callback);
      window.cancelAnimationFrame = (id) => frames.delete(id);
      function release(queue) {
        const pending = [...queue.values()];
        queue.clear();
        for (const callback of pending) callback(performance.now());
        lifecycle.pump();
        return pending.length;
      }
      const measurements = [];
      for (const n of [1, 16, 64, 256]) {
        lifecycle.mount();
        lifecycle.pump();
        while (timers.size || frames.size) {
          release(timers);
          release(frames);
        }
        for (let i = 0; i < n; i++) window.dispatchEvent(new Event("resize"));
        lifecycle.pump();
        const jobs = timers.size + frames.size;
        const waits = release(timers) + release(frames) + release(frames);
        for (let i = 0; i < n; i++) window.dispatchEvent(new Event("resize"));
        lifecycle.pump();
        lifecycle.unmount();
        const left = timers.size + frames.size;
        measurements.push({ jobs, waits, left });
        document.querySelector("#main").replaceChildren();
      }
      return measurements;
    }, moduleUrl);
    assert.deepEqual(measurements, [1, 16, 64, 256].map((n) => ({ jobs: 4 * n, waits: 10 * n, left: 0 })));
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test("dropping the virtual DOM disconnects resize observations and keeps search slots independent", { skip: !moduleUrl }, async () => {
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
    const result = await page.evaluate(async (url) => {
      const lifecycle = await import(url);
      await lifecycle.default();
      const timers = new Map();
      let nextId = 1;
      let now = 0;
      window.setTimeout = (callback, delay) => {
        const id = nextId++;
        timers.set(id, { callback, at: now + delay });
        return id;
      };
      window.clearTimeout = (id) => timers.delete(id);
      const advance = (delta) => {
        now += delta;
        for (const [id, timer] of timers) {
          if (timer.at <= now) {
            timers.delete(id);
            timer.callback();
          }
        }
        lifecycle.pump();
      };
      const searches = [];
      const record = () => searches.push([
        lifecycle.committed_query(), lifecycle.committed_cukta_query(), timers.size,
      ]);
      lifecycle.mount_scheduler();
      lifecycle.search_after("klama", 25);
      lifecycle.cukta_search_after("sumti", 50);
      record();
      advance(25);
      record();
      advance(25);
      record();
      lifecycle.search_after("bajra", 25);
      lifecycle.cukta_search_after("bridi", 50);
      record();
      lifecycle.cancel_cukta_search();
      record();
      advance(50);
      record();
      lifecycle.unmount();
      document.querySelector("#main").replaceChildren();

      const watched = new Set();
      let disconnects = 0;
      const NativeResizeObserver = window.ResizeObserver;
      window.ResizeObserver = class extends NativeResizeObserver {
        observe(element, ...options) {
          super.observe(element, ...options);
          watched.add(element);
        }
        disconnect() {
          super.disconnect();
          disconnects++;
          watched.clear();
        }
      };
      lifecycle.mount_resize_probe();
      const beforeDrop = watched.size;
      lifecycle.unmount();
      return {
        searches, namedSlots: lifecycle.route_timer_slots_match(),
        beforeDrop, afterDrop: watched.size, disconnects,
      };
    }, moduleUrl);
    assert.deepEqual(result.searches, [
      ["", "", 2],
      ["klama", "", 1],
      ["klama", "sumti", 0],
      ["klama", "sumti", 2],
      ["klama", "sumti", 1],
      ["bajra", "sumti", 0],
    ]);
    assert.equal(result.namedSlots, true, "route timers must use their named slots");
    assert.equal(result.beforeDrop, 2, "the probe must observe both elements");
    assert.equal(result.afterDrop, 0, "resize observations remain after drop");
    assert.equal(result.disconnects, 1, "drop must disconnect the observer once");
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});
