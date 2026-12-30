import assert from "node:assert/strict";

export const WAIT = { timeout: 120000 };
export const BOOK_PANE = '[data-cukta-scroll="main"]';
export const APP_PANE = '[data-app-scroll="main"]';

export function tracePaneScroll() {
  const events = [];
  window.__paneScroll = events;
  const paneName = (node) => node?.dataset?.cuktaScroll ? "book"
    : node?.dataset?.appScroll ? "app" : null;
  const record = (event) => events.push({
    ...event,
    path: location.pathname + location.search + location.hash,
    heading: document.querySelector(".cll-main h1")?.textContent ?? null,
  });
  const scrollTop = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop");
  Object.defineProperty(Element.prototype, "scrollTop", {
    ...scrollTop,
    set(y) {
      scrollTop.set.call(this, y);
      if (paneName(this)) record({ kind: "write", pane: paneName(this), y });
    },
  });
  const scrollTo = window.scrollTo;
  window.scrollTo = function (x, y) {
    record({ kind: "window", x, y });
    return scrollTo.call(this, x, y);
  };
  for (const [method, kind] of [["getItem", "read"], ["setItem", "save"]]) {
    const original = Storage.prototype[method];
    Storage.prototype[method] = function (key, value) {
      if (this === sessionStorage && key.startsWith("jbotci.scroll.")) {
        record({ kind, key, value });
      }
      return original.apply(this, arguments);
    };
  }
  document.addEventListener("scroll", (event) => record({
    kind: "scroll",
    pane: paneName(event.target) ?? event.target.className ?? event.target.nodeName,
    y: event.target.scrollTop,
  }), true);
}

export async function settleScroll(page) {
  await page.evaluate(() => new Promise((done) => {
    setTimeout(() => requestAnimationFrame(() => requestAnimationFrame(done)), 40);
  }));
}

export function paneTrace(page, from = 0) {
  return page.evaluate((from) => window.__paneScroll.slice(from), from);
}

export async function savePanePosition(page, selector, y) {
  const { key, actual, maximum } = await page.locator(selector).evaluate((pane, y) => {
    pane.scrollTop = y;
    return {
      key: `jbotci.scroll.${location.pathname}${location.search}`,
      actual: pane.scrollTop,
      maximum: pane.scrollHeight - pane.clientHeight,
    };
  }, y);
  assert.equal(actual, y, `the pane cannot reach ${y} (maximum ${maximum})`);
  await page.waitForFunction(
    ({ key, y }) => sessionStorage.getItem(key) === String(y), { key, y }, WAIT,
  );
  return key;
}

export async function panePosition(page, selector) {
  return page.locator(selector).evaluate((pane) => pane.scrollTop);
}

export function assertPaneWrites(events, selector, expected) {
  const pane = selector === BOOK_PANE ? "book" : "app";
  assert.deepEqual(events.filter((event) => event.kind === "write" && event.pane === pane)
    .map(({ y, heading, path }) => ({ y, heading, path })), expected);
}
