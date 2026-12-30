// Serve a debug web build at JBOTCI_TEST_URL, as for gentufa-output.browser.test.mjs.
// For classic Chromium scrollbars, run the suite with JBOTCI_HEADED=1 and a display.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import test from "node:test";

const url = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const headed = process.env.JBOTCI_HEADED === "1";
const shots = process.env.JBOTCI_SCREENSHOTS_DIR;
const widths = [320, 360, 393, 423, 600, 1000];
const tabNames = ["Blocks", "Tree", "groups", "plain", "mekso", "IPA"];
const toolbar = "#gentufa-view-toolbar";
const nav = ".app-topbar-left nav";

async function launch(t) {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  const browser = await drivers[engine].launch({
    headless: !headed,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
  t.after(() => browser.close());
  return browser;
}

async function open(context, text = "le cabna jbobau", dialect = "(jboponei)", options = {}) {
  const page = await context.newPage();
  const target = new URL("gentufa", url.endsWith("/") ? url : url + "/");
  target.search = new URLSearchParams({ text, dialect, ...options });
  await page.goto(target.href);
  await page.waitForSelector(toolbar, { timeout: 120_000 });
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await painted(page);
  return page;
}

async function painted(page) {
  await page.evaluate(async () => {
    for (let frame = 0; frame < 3; frame++) await new Promise(requestAnimationFrame);
  });
}

async function snapshot(page) {
  return page.evaluate(() => {
    const bar = document.querySelector(".app-topbar");
    const left = bar.querySelector(".app-topbar-left");
    const pane = document.querySelector(".spa-main");
    const tools = document.querySelector("#gentufa-view-toolbar");
    const rect = (element) => element.getBoundingClientRect().toJSON();
    const boxes = (selectors) => Array.from(document.querySelectorAll(selectors), (el) => rect(el).width);
    const brand = left.querySelector(".app-topbar-brand-logo");
    const divider = tools.querySelector(".view-toolbar-divider");
    return {
      width: innerWidth,
      gutter: pane.offsetWidth - pane.clientWidth,
      gutterMode: getComputedStyle(pane).scrollbarGutter,
      paneColor: getComputedStyle(pane).backgroundColor,
      pageColor: getComputedStyle(document.querySelector(".app-page")).backgroundColor,
      overflow: pane.scrollHeight > pane.clientHeight,
      bar: rect(bar),
      left: rect(left),
      find: rect(bar.querySelector(".app-topbar-right .page-find-control")),
      top: {
        theme: !!left.querySelector(".app-topbar-theme-mode"),
        script: !!left.querySelector(".app-topbar-orthography"),
        logoWidth: brand ? rect(brand).width : 0,
        tight: bar.classList.contains("is-tight"),
        carousel: !!left.querySelector(".app-topbar-nav-carousel"),
      },
      tools: rect(tools),
      views: rect(tools.querySelector(".view-tabs")),
      output: rect(tools.querySelector(".text-tabs")),
      checks: rect(tools.querySelector(".controls")),
      field: rect(document.querySelector(".brackets-output")),
      divider: divider && { ...rect(divider), row: getComputedStyle(divider).gridRowStart },
      toolsClass: tools.className,
      topClass: bar.className,
      topProbes: boxes(".app-topbar-fit-probe"),
      toolProbes: boxes(".gentufa-toolbar-fit-probe"),
      tabs: Array.from(tools.querySelectorAll("button"), (button) => ({
        width: rect(button).width,
        height: rect(button.querySelector(".tab-face") ?? button).height,
        top: rect(button.querySelector(".tab-face") ?? button).top,
        group: button.classList.contains("view-tab") ? "view" : "output",
        icon: button.querySelector('svg[aria-hidden="true"]')?.getAttribute("viewBox"),
        label: button.getAttribute("aria-label"),
        title: button.title,
        visibleLabel: !!button.querySelector(".tab-label")?.getClientRects().length,
      })),
    };
  });
}

function near(a, b, message) {
  assert.ok(Math.abs(a - b) <= 1, `${message}: ${a} vs. ${b}`);
}

function toolState(layout) {
  if (layout.toolsClass.includes("is-three-rows")) return 4;
  if (layout.toolsClass.includes("is-two-rows")) return 3;
  return layout.toolsClass.includes("is-icons") ? 2 : 1;
}

function barState({ theme, script, logoWidth, tight, carousel }, fullWidth) {
  if (carousel) return 7;
  if (tight) return logoWidth === 0 ? 6 : logoWidth < fullWidth - 1 ? 5 : 4;
  return script ? 1 : theme ? 2 : 3;
}

async function checkBarFit(page, expectedCarousel) {
  await painted(page);
  const result = await page.evaluate(() => {
    const bar = document.querySelector(".app-topbar-inner");
    const width = (element) => element.getBoundingClientRect().width;
    const available = width(bar) - Number.parseFloat(getComputedStyle(bar).columnGap);
    const normal = width(bar.querySelector(".app-topbar-find-normal-probe"));
    const least = width(bar.querySelector(".app-topbar-find-least-probe"));
    const probes = [...bar.querySelectorAll(".app-topbar-fit-probe")];
    const firstFit = probes.findIndex((probe) =>
      width(probe) + (probe.classList.contains("is-tight") ? least : normal) <= available);
    const find = bar.querySelector(".app-topbar-right .page-find-control").getBoundingClientRect();
    return {
      firstFit: firstFit === -1 ? 7 : firstFit + 1,
      fullLogo: width(probes[0].querySelector(".app-topbar-brand-logo")),
      findRight: find.right,
      width: innerWidth,
      resizes: window.barTestResizes,
    };
  });
  assert.equal(result.firstFit === 7, expectedCarousel, "the probe widths cross the carousel boundary");
  const drawn = await snapshot(page);
  assert.equal(barState(drawn.top, result.fullLogo), result.firstFit, "the bar uses the first state that fits");
  assert.ok(result.findRight <= result.width + 1, "Find fits inside the window");
  assert.equal(result.resizes, 0, "the viewport did not resize");
  await painted(page);
  assert.deepEqual((await snapshot(page)).top, drawn.top, "the layout stays settled");
}

test("the bar refits when the text size changes at a fixed width", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 393, height: 760 } });
  const page = await open(context);
  await page.evaluate(() => {
    window.barTestResizes = 0;
    window.addEventListener("resize", () => window.barTestResizes++);
  });
  for (const percent of [100, 150, 100]) {
    await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
    await checkBarFit(page, percent === 150);
  }
  await context.close();
});

test("the bar refits when a font arrives after the stylesheet", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 393, height: 760 } });
  const page = await open(context);
  await page.waitForLoadState("load");
  const fontUrl = await page.evaluate(() => {
    window.barTestResizes = 0;
    window.addEventListener("resize", () => window.barTestResizes++);
    for (const sheet of document.styleSheets) {
      for (const rule of sheet.cssRules) {
        if (rule instanceof CSSFontFaceRule && rule.style.fontFamily.includes("Noto Sans") &&
            rule.style.fontStyle === "normal") {
          return new URL(rule.style.getPropertyValue("src").match(/url\(["']?([^"')]+)["']?\)/)[1], sheet.href ?? location.href).href;
        }
      }
    }
  });
  assert.ok(fontUrl, "the shipped Noto Sans font is available");
  const font = await context.request.get(fontUrl);
  assert.ok(font.ok());
  const arrived = Promise.withResolvers();
  const requested = Promise.withResolvers();
  await page.route("**/late-topbar-font.ttf", async (route) => {
    requested.resolve();
    await arrived.promise;
    await route.fulfill({ contentType: "font/ttf", body: await font.body() });
  });
  await page.addStyleTag({ content: `
    @font-face {
      font-family: "Late test face";
      src: url("/late-topbar-font.ttf") format("truetype");
      font-weight: 100 900;
      font-display: swap;
      size-adjust: 170%;
    }
    .app-topbar { --ui-font: "Late test face", "Noto Sans", sans-serif; }
  ` });
  try {
    await requested.promise;
    await checkBarFit(page, false);
  } finally {
    arrived.resolve();
  }
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await checkBarFit(page, true);
  await context.close();
});

function checkToolbar(layout, expected) {
  assert.equal(toolState(layout), expected);
  assert.deepEqual(layout.tabs.map((tab) => tab.label).sort(), tabNames.toSorted());
  assert.ok(layout.tabs.every((tab) => tab.icon === "0 0 16 16"));
  assert.ok(layout.tabs.every((tab) => tab.title.startsWith(tab.label + ": ")));
  assert.ok(layout.tabs.every((tab) => tab.visibleLabel === (expected === 1)));
  for (const group of ["view", "output"]) {
    const row = layout.tabs.filter((tab) => tab.group === group);
    assert.ok(row.every((tab) => tab.top === row[0].top), `${group} tabs share one row`);
  }
  assert.ok(layout.divider, "divider is a toolbar grid item");
  assert.equal(layout.divider.row, expected === 4 ? "2" : "1");
  near(layout.divider.left, 0, "divider left edge");
  near(layout.divider.right, layout.width, "divider right edge");
  near(layout.views.bottom, layout.divider.bottom, "view tabs touch the divider");
  near(layout.field.bottom, layout.output.top, "output tabs touch the field");
  if (expected <= 2) {
    assert.ok(layout.checks.top < layout.views.bottom);
    assert.ok(layout.views.right <= layout.checks.left && layout.checks.right <= layout.output.left);
  } else {
    assert.ok(layout.views.bottom <= layout.checks.top);
    if (expected === 3) assert.ok(layout.views.right < layout.output.left);
    else assert.ok(layout.output.bottom <= layout.views.top);
  }
}

test("all measured states are stable on a one-pixel sweep", { skip: !url, timeout: 240_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 1000, height: 410 } });
  const page = await open(context);
  const initial = await snapshot(page);
  assert.equal(initial.topProbes.length, 6);
  assert.equal(initial.toolProbes.length, 3);
  assert.ok(initial.top.logoWidth > 0);
  if (headed && engine === "chromium") assert.ok(initial.gutter > 0, "classic scrollbar takes width");

  for (const width of [1000, 578, 320]) {
    await page.setViewportSize({ width, height: 410 });
    await painted(page);
    const probesByStyle = await page.evaluate(() => {
      const bar = document.querySelector(".app-topbar");
      const toolbar = document.querySelector("#gentufa-view-toolbar");
      const barClass = bar.className;
      const toolbarClass = toolbar.className;
      const probes = Array.from(document.querySelectorAll(".app-topbar-fit-probe, .gentufa-toolbar-fit-probe"));
      const measure = () => probes.map((probe) => probe.getBoundingClientRect().width);
      const widths = [measure()];
      try {
        for (const layout of ["is-one-row", "is-one-row is-icons", "is-two-rows is-icons", "is-three-rows is-icons"]) {
          toolbar.className = `view-toolbar ${layout}`;
          for (const tight of [false, true]) {
            bar.classList.toggle("is-tight", tight);
            widths.push(measure());
          }
        }
      } finally {
        bar.className = barClass;
        toolbar.className = toolbarClass;
      }
      return widths;
    });
    for (const probes of probesByStyle) {
      assert.deepEqual(probes, probesByStyle[0], `probe widths across styles at ${width}`);
    }
  }
  await page.setViewportSize({ width: 1000, height: 410 });
  await painted(page);

  await page.evaluate(() => {
    const bar = document.querySelector(".app-topbar");
    const tools = document.querySelector("#gentufa-view-toolbar");
    window.layoutChanges = [0, 0];
    new MutationObserver((changes) => {
      for (const [index, target] of [bar, tools].entries()) {
        const values = changes.filter((change) => change.target === target).map((change) => change.oldValue);
        values.push(target.className);
        window.layoutChanges[index] += values.slice(1).filter((value, i) => value !== values[i]).length;
      }
    }).observe(document.querySelector(".app-page"), {
      attributes: true, attributeFilter: ["class"], attributeOldValue: true, subtree: true,
    });
  });

  const seen = new Map();
  const barStates = new Set();
  const toolsStates = new Set();
  let at578;
  for (const sequence of [
    Array.from({ length: 681 }, (_, index) => 1000 - index),
    Array.from({ length: 680 }, (_, index) => 321 + index),
  ]) {
    for (const width of sequence) {
      await page.evaluate(() => { window.layoutChanges = [0, 0]; });
      await page.setViewportSize({ width, height: 410 });
      await painted(page);
      const current = await snapshot(page);
      const mutations = await page.evaluate(() => window.layoutChanges);
      assert.ok(mutations.every((count) => count <= 1), `layout changes at ${width}: ${mutations}`);
      const top = barState(current.top, initial.top.logoWidth);
      const tools = toolState(current);
      assert.equal(current.gutterMode, "stable");
      assert.equal(current.gutter, initial.gutter);
      assert.equal(current.paneColor, current.pageColor);
      near(current.bar.width, width, "bar is outside the scroll pane");
      assert.ok(current.left.right <= current.find.left + 1, `bar overlaps at ${width}`);
      checkToolbar(current, tools);
      // Compare the probes at the same viewport width in both directions.
      // Viewport units can change the CSS values between widths.
      const answer = [top, tools, ...current.topProbes, ...current.toolProbes];
      if (seen.has(width)) assert.deepEqual(answer, seen.get(width), `layouts and probes at ${width}`);
      else seen.set(width, answer);
      barStates.add(top);
      toolsStates.add(tools);
      if (width === 578) {
        const answer = [top, tools, current.gutter, current.tools.width];
        if (at578) assert.deepEqual(answer, at578);
        at578 = answer;
      }
    }
  }
  assert.deepEqual([...barStates].sort(), [1, 2, 3, 4, 5, 6, 7]);
  assert.deepEqual([...toolsStates].sort(), [1, 2, 3]);
  await page.evaluate(() => { window.layoutChanges = [0, 0]; });
  await painted(page);
  assert.deepEqual(await page.evaluate(() => window.layoutChanges), [0, 0]);

  const width = 578;
  await page.setViewportSize({ width, height: 600 });
  await painted(page);
  const tall = await snapshot(page);
  checkToolbar(tall, toolState(tall));
  assert.equal(tall.overflow, false, "large pane has an empty scrollbar gutter");
  assert.deepEqual([barState(tall.top, initial.top.logoWidth), toolState(tall), tall.gutter, tall.tools.width], at578);
  await context.close();
});

test("the real results, tab names, and search work in narrow layouts", { skip: !url, timeout: 120_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 1000, height: 760 } });
  const otherHosts = new Set();
  const origin = new URL(url).origin;
  context.on("request", (request) => {
    const requested = new URL(request.url());
    if (["http:", "https:"].includes(requested.protocol) && requested.origin !== origin) {
      otherHosts.add(requested.origin);
    }
  });
  const page = await open(context, undefined, undefined, { glosses: "true" });
  const toolbarLocator = page.locator(toolbar);
  assert.ok(await page.locator(".blocks-view").isVisible());
  assert.ok(await page.locator(".gentufa-dialect-control").isVisible());

  for (const theme of ["light", "dark"]) {
    if (shots) await mkdir(shots, { recursive: true });
    await page.setViewportSize({ width: 1000, height: 760 });
    await page.getByRole("button", { name: `Use ${theme} theme` }).click();
    for (const width of widths) {
      await page.setViewportSize({ width, height: 760 });
      await painted(page);
      const current = await snapshot(page);
      checkToolbar(current, toolState(current));
      assert.ok(await page.locator(".blocks-view").isVisible());
      assert.ok(await page.locator(".gentufa-dialect-control").isVisible());
      if (shots) await page.screenshot({ path: join(shots, `${width}-${theme}.png`), animations: "disabled" });
    }
  }

  for (const width of [1000, 393]) {
    await page.setViewportSize({ width, height: 760 });
    await painted(page);
    const before = await snapshot(page);
    const blocks = toolbarLocator.getByRole("button", { name: "Blocks", exact: true });
    const tree = toolbarLocator.getByRole("button", { name: "Tree", exact: true });
    await blocks.focus();
    await page.keyboard.press("Tab");
    assert.equal(await tree.evaluate((el) => el === document.activeElement), true);
    await page.keyboard.press("Enter");
    assert.equal(await tree.getAttribute("aria-current"), "page");
    assert.ok(await page.locator(".table-view").isVisible());
    await blocks.click();
    const groups = toolbarLocator.getByRole("tab", { name: "groups", exact: true });
    await groups.click();
    for (const name of ["plain", "mekso", "IPA", "groups"]) {
      await page.keyboard.press("ArrowRight");
      const selected = toolbarLocator.getByRole("tab", { name, exact: true });
      assert.equal(await selected.getAttribute("aria-selected"), "true");
      assert.equal(await selected.evaluate((el) => el === document.activeElement), true);
    }
    assert.deepEqual((await snapshot(page)).toolProbes, before.toolProbes);
    const find = page.getByRole("searchbox", { name: "Find on this page" });
    await find.fill("cábna");
    assert.ok(await page.locator(".page-find-hit").count() > 0);
    assert.equal(await toolbarLocator.locator("mark").count(), 0);
    if (await page.evaluate(() => typeof window.find === "function")) {
      const matches = await page.evaluate(() => {
        window.getSelection()?.removeAllRanges();
        let count = 0;
        while (window.find("mekso") && count < 10) count++;
        return count;
      });
      assert.equal(matches, width === 1000 ? 1 : 0);
    }
  }

  await page.setViewportSize({ width: 1000, height: 760 });
  for (const script of ["Cyrillic", "Zbalermorna", "Latin"]) {
    await page.getByRole("button", { name: `${script} orthography` }).click();
    assert.ok(await page.locator(`.orthography-${script.toLowerCase()}`).isVisible());
    await page.setViewportSize({ width: 423, height: 760 });
    await painted(page);
    const current = await snapshot(page);
    checkToolbar(current, toolState(current));
    await page.setViewportSize({ width: 1000, height: 760 });
    await painted(page);
  }

  for (const [percent, width, state] of [[150, 393, 3], [200, 320, 4]]) {
    await page.evaluate((percent) => { document.documentElement.style.fontSize = percent + "%"; }, percent);
    await page.setViewportSize({ width, height: 760 });
    await painted(page);
    checkToolbar(await snapshot(page), state);
    assert.ok(await page.locator(".blocks-view").isVisible());
    if (percent < 200) assert.ok(await page.locator(".gentufa-dialect-control").isVisible());
  }
  assert.deepEqual([...otherHosts], []);
  await context.close();
});

async function selectView(page, name) {
  const view = page.locator(toolbar).getByRole("button", { name, exact: true });
  await view.focus();
  await page.keyboard.press("Enter");
  await painted(page);
  assert.equal(await view.getAttribute("aria-current"), "page");
}

async function checkIconFaces(page, selection) {
  const faces = await page.locator(`${toolbar} button`).evaluateAll((buttons) => buttons.map((button) => {
    const box = button.getBoundingClientRect();
    const face = button.querySelector(".tab-face").getBoundingClientRect();
    const y = (face.top + face.bottom) / 2;
    const hits = [face.left + 2, face.right - 2].map((x) =>
      document.elementFromPoint(x, y)?.closest("button") === button);
    return { name: button.getAttribute("aria-label"), box: box.toJSON(), face: face.toJSON(), hits };
  }));
  assert.equal(faces.length, 6);
  for (const { name, box, face, hits } of faces) {
    const label = `${selection}, ${name}`;
    assert.ok(face.left >= box.left && face.right <= box.right + 0.1 &&
      face.top >= box.top && face.bottom <= box.bottom, `${label}: face ${face.width}px, button ${box.width}px`);
    assert.deepEqual(hits, [true, true], `${label}: hits near the left and right edges`);
  }
}

test("the six icon tabs reach their measured least width together", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 393, height: 760 } });
  const page = await open(context);
  await page.evaluate(() => { document.documentElement.style.fontSize = "150%"; });
  await painted(page);
  const minimum = await page.evaluate(() => {
    const container = document.querySelector(".spa-gentufa-page .page-container");
    const probe = document.getElementById("gentufa-toolbar-icons-min-probe");
    const style = getComputedStyle(container);
    return probe.getBoundingClientRect().width + parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
  });
  const container = page.locator(".spa-gentufa-page .page-container");
  await container.evaluate((el, width) => { el.style.width = `${width}px`; }, minimum);
  await painted(page);
  const tight = await snapshot(page);
  checkToolbar(tight, 3);
  assert.ok(Math.abs(tight.output.left - tight.views.right - 0.35 * 24) < 0.1);
  assert.ok(tight.tabs.every((tab) => Math.abs(tab.width - (1.65 * 24 + 2)) < 0.1));
  for (const name of ["Blocks", "Tree"]) {
    await selectView(page, name);
    await checkIconFaces(page, `minimum width, ${name} selected`);
  }
  await container.evaluate((el, width) => { el.style.width = `${width}px`; }, minimum - 1);
  await painted(page);
  checkToolbar(await snapshot(page), 4);
  await context.close();
});

test("each icon face fits its button and hits at both edges", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 320, height: 760 } });
  const page = await open(context, undefined, undefined, { glosses: "true" });
  for (const [width, percent] of [[320, 150], [393, 200]]) {
    await page.setViewportSize({ width, height: 760 });
    await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
    await painted(page);
    const layout = await snapshot(page);
    assert.equal(toolState(layout), layout.gutter > 0 && percent === 200 ? 4 : 3);
    for (const name of ["Blocks", "Tree"]) {
      await selectView(page, name);
      if (shots && width === 320 && name === "Blocks") {
        await mkdir(shots, { recursive: true });
        await page.screenshot({ path: join(shots, "320-150-percent.png"), animations: "disabled" });
      }
      await checkIconFaces(page, `${width}px, ${percent}%, ${name} selected`);
    }
  }
  await context.close();
});

test("coarse pointers can use the free space around Gentufa tabs", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 393, height: 760 }, hasTouch: true });
  const page = await open(context);
  assert.equal(await page.evaluate(() => matchMedia("(pointer: coarse)").matches), true);
  const current = await snapshot(page);
  assert.ok(current.tabs.every((tab) => tab.height >= 32));
  for (const [percent, width] of [[100, 393], [200, 320]]) {
    await page.evaluate((percent) => { document.documentElement.style.fontSize = percent + "%"; }, percent);
    await page.setViewportSize({ width, height: 760 });
    await painted(page);
    for (const [selector, edge, offset, selected] of [
      [".view-tab", "y", -7, ["aria-current", "page"]],
      [".text-tab", "bottom", 7, ["aria-selected", "true"]],
    ]) {
      const tabs = page.locator(`${toolbar} ${selector}`);
      // Use a different tab after the resize so the hit still has to select it.
      const index = percent === 100 ? 1 : 0;
      const button = tabs.nth(index);
      // Keep the mouse off the results while scrolling the touch target into view.
      await page.mouse.move(2, 2);
      await button.evaluate((el) => el.scrollIntoView({ block: "center" }));
      await painted(page);
      const target = await button.locator(".tab-face").boundingBox();
      const y = edge === "bottom" ? target.y + target.height : target.y;
      const point = { x: target.x + target.width / 2, y: y + offset };
      assert.equal(await button.evaluate((el, point) =>
        document.elementFromPoint(point.x, point.y) === el, point), true);
      await page.touchscreen.tap(point.x, point.y);
      await page.waitForFunction(({ selector, index, selected }) =>
        document.querySelectorAll(selector)[index]?.getAttribute(selected[0]) === selected[1],
      { selector: `${toolbar} ${selector}`, index, selected });
    }
  }
  await context.close();
});

test("a long find count fits beside the tight links", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 393, height: 760 } });
  const page = await open(context, "mi klama .i ".repeat(128) + "mi klama", "()");
  const before = await snapshot(page);
  assert.equal(before.top.tight, true);
  const search = page.getByRole("searchbox", { name: "Find on this page" });
  await search.fill("kláma");
  const counter = page.locator(".page-find-count");
  await page.waitForFunction(() => /\d+\/\d{3,}/.test(document.querySelector(".page-find-count")?.textContent));
  for (let step = 0; step < 10; step++) {
    await page.getByRole("button", { name: "Next page find match" }).click();
  }
  assert.match(await counter.textContent(), /^10\/\d{3,}$/);
  const after = await snapshot(page);
  assert.deepEqual(after.top, before.top);
  assert.ok(after.left.right <= after.find.left + 1);
  const next = page.getByRole("button", { name: "Next page find match" });
  const bounds = await next.boundingBox();
  assert.ok(bounds.y + bounds.height <= after.find.bottom + 1);
  await context.close();
});

// Only this test controls the completion of a compute request. The application
// still starts and finishes its normal Gentufa activity.
const timedClient = `
import * as original from "./worker-client.js?original";
export const jbotciWorkerClientAssetPin = original.jbotciWorkerClientAssetPin;
export function createWorkerClient(options) {
  const client = original.createWorkerClient(options);
  return {
    ...client,
    request(channel, payload) {
      const timing = globalThis.testActivity;
      if (options.label !== "compute" || !timing?.durations.length ||
          JSON.parse(payload).type !== "gentufa-page") return client.request(channel, payload);
      const duration = timing.durations.shift();
      const event = { start: performance.now() };
      timing.jobs.push(event);
      return new Promise((_, reject) => setTimeout(() => {
        event.end = performance.now();
        reject(new Error("Controlled compute reply"));
      }, duration));
    },
  };
}
`;

async function activityRun(page, durations, text) {
  return page.evaluate(async ({ durations, text }) => {
    const line = document.querySelector(".app-topbar-activity-line");
    const header = document.querySelector(".app-topbar");
    const status = header.querySelector('[role="status"]');
    const input = document.querySelector("#gentufa-text");
    const parse = document.querySelector(".btn-parse");
    const frames = [];
    const timing = { durations, jobs: [] };
    window.testActivity = timing;
    const dispatch = (text) => {
      input.value = text;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      parse.click();
    };
    const sample = () => {
      const style = getComputedStyle(line);
      frames.push({
        time: performance.now(),
        visible: style.display !== "none" && Number(style.opacity) > 0,
        opacity: Number(style.opacity),
        height: line.getBoundingClientRect().height,
        pageTop: document.querySelector(".spa-main").getBoundingClientRect().top,
        working: status.textContent.trim() === "Working",
        animation: getComputedStyle(line, "::after").animationName,
      });
    };
    sample();
    const count = durations.length;
    dispatch(text);
    let secondSent = false;
    const started = performance.now();
    while (performance.now() - started < 1500) {
      await new Promise(requestAnimationFrame);
      sample();
      if (count === 2 && timing.jobs[0]?.end && !secondSent) {
        dispatch(text + " .i mi klama");
        secondSent = true;
      }
      if (timing.jobs.length === count && performance.now() - timing.jobs.at(-1).end > 460) break;
    }
    return { jobs: timing.jobs, frames };
  }, { durations, text });
}

test("the activity line delays, fades, and stops drawing when idle", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 1000, height: 760 }, serviceWorkers: "block" });
  await context.route(/\/worker-client\.js$/, (route) =>
    route.fulfill({ contentType: "text/javascript", body: timedClient }));
  const page = await open(context);
  const header = page.locator(".app-topbar");
  const line = header.locator(".app-topbar-activity-line");
  assert.equal(await line.count(), 1);
  assert.equal(await header.locator(".is-loading, .app-topbar-link-dots, .app-topbar-activity-dots").count(), 0);
  await line.waitFor({ state: "hidden" });

  const short = await activityRun(page, [50], "mi klama");
  assert.equal(short.jobs.length, 1);
  assert.ok(short.frames.some((frame) => frame.working));
  assert.ok(short.frames.every((frame) => !frame.visible));

  for (const [width, durations, text, motion] of [
    [1000, [150], "mi cadzu", "no-preference"],
    [320, [150, 150], "do tavla", "no-preference"],
    [393, [150], "mi tavla", "reduce"],
  ]) {
    await page.setViewportSize({ width, height: 760 });
    await page.emulateMedia({ reducedMotion: motion });
    const { jobs, frames } = await activityRun(page, durations, text);
    assert.equal(jobs.length, durations.length);
    const shown = frames.filter((frame) => frame.visible);
    assert.ok(shown.length > 0);
    const first = shown[0];
    const last = shown.at(-1);
    const end = jobs.at(-1).end;
    assert.ok(first.time - jobs[0].start >= 95 && first.time - jobs[0].start < 150,
      `starts after ${first.time - jobs[0].start}ms`);
    assert.ok(last.time - end >= 360 && last.time - end <= 430, `ends after ${last.time - end}ms`);
    assert.ok(shown.every((frame) => frame.height === 3));
    assert.ok(frames.every((frame) => frame.pageTop === frames[0].pageTop));
    assert.ok(frames.filter((frame) => frame.time > first.time && frame.time < last.time).every((frame) => frame.visible));
    assert.ok(shown.some((frame) => frame.time > end + 80 && !frame.working && frame.opacity === 1));
    assert.ok(shown.some((frame) => frame.opacity > 0 && frame.opacity < 1));
    assert.equal(first.animation, motion === "reduce" ? "app-topbar-activity-pulse" : "app-topbar-activity-move");
    assert.equal(await line.evaluate((el) => el.getAnimations({ subtree: true }).length), 0);
  }

  if (engine === "chromium") {
    const session = await context.newCDPSession(page);
    let paints = 0;
    session.on("LayerTree.layerPainted", () => paints++);
    await session.send("LayerTree.enable");
    await page.waitForTimeout(100);
    paints = 0;
    await page.waitForTimeout(300);
    assert.equal(paints, 0, "idle page paints no layers");
  }
  await context.close();
});

function boxesOverlap(a, b) {
  const x = Math.min(a.right, b.right) - Math.max(a.left, b.left);
  const y = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
  return x > 0.5 && y > 0.5;
}

test("the dialect field, its picker, and Parse stay inside the viewport without overlap", { skip: !url, timeout: 60_000 }, async (t) => {
  const browser = await launch(t);
  const context = await browser.newContext({ viewport: { width: 1280, height: 760 } });
  const page = await open(context);
  t.after(() => context.close());
  const cases = [
    [320, 200], [320, 150], [320, 100],
    [360, 200], [360, 150], [360, 100],
    [393, 200], [393, 150], [393, 100],
    [760, 200], [760, 150], [760, 100],
    [1280, 100],
  ];

  await t.test("dialect row controls stay inside the viewport without overlap", async () => {
    for (const [width, percent] of cases) {
      await page.setViewportSize({ width, height: 760 });
      await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
      await painted(page);

      const boxes = await page.evaluate(() => {
        const rect = (selector) => document.querySelector(selector).getBoundingClientRect().toJSON();
        return {
          innerWidth: window.innerWidth,
          label: rect("button.gentufa-dialect-label"),
          field: rect(".gentufa-dialect-formula-input"),
          parse: rect(".parse-page .btn-parse"),
        };
      });

      const contextLabel = `${width}px at ${percent}%`;
      const items = [
        ["label", boxes.label],
        ["field", boxes.field],
        ["parse", boxes.parse],
      ];
      for (const [name, box] of items) {
        assert.ok(box.width > 0 && box.height > 0, `${contextLabel}: ${name} has a positive box`);
        assert.ok(box.left >= -0.5, `${contextLabel}: ${name} left ${box.left} stays inside the viewport`);
        assert.ok(box.right <= boxes.innerWidth + 0.5,
          `${contextLabel}: ${name} right ${box.right} stays inside ${boxes.innerWidth}`);
      }
      for (let i = 0; i < items.length; i++) {
        for (let j = i + 1; j < items.length; j++) {
          assert.equal(boxesOverlap(items[i][1], items[j][1]), false,
            `${contextLabel}: ${items[i][0]} and ${items[j][0]} do not overlap`);
        }
      }

      if (width === 320 && percent === 200) {
        assert.ok(boxes.parse.top >= boxes.field.bottom - 0.5,
          `${contextLabel}: Parse top ${boxes.parse.top} is below field bottom ${boxes.field.bottom}`);
        assert.ok(boxes.field.width > 100,
          `${contextLabel}: dialect field keeps usable width (${boxes.field.width}px)`);
      }
      if (percent === 100 && [393, 760, 1280].includes(width)) {
        assert.ok(boxes.parse.left >= boxes.field.right - 0.5,
          `${contextLabel}: Parse stays to the right of the dialect field`);
        assert.ok(boxes.parse.top < boxes.field.bottom && boxes.field.top < boxes.parse.bottom,
          `${contextLabel}: Parse stays on the same row as the dialect field`);
      }
    }
  });

  await t.test("open dialect picker stays inside the viewport", async () => {
    const toggle = page.locator("button.gentufa-dialect-label");
    const picker = page.locator(".gentufa-dialect-picker");
    const pickerCases = [
      [393, 100], [320, 200], [320, 150], [320, 100],
      [360, 200], [360, 150], [360, 100],
      [393, 200], [393, 150],
      [760, 200], [760, 150], [760, 100],
      [1280, 100],
    ];
    for (const [width, percent] of pickerCases) {
      await page.setViewportSize({ width, height: 760 });
      await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
      await painted(page);

      await toggle.click();
      await picker.waitFor({ state: "visible" });
      await painted(page);
      const { innerWidth, pickerBox } = await page.evaluate(() => ({
        innerWidth: window.innerWidth,
        pickerBox: document.querySelector(".gentufa-dialect-picker").getBoundingClientRect().toJSON(),
      }));
      const contextLabel = `${width}px at ${percent}%`;
      assert.ok(pickerBox.left >= -0.5, `${contextLabel}: picker left ${pickerBox.left} stays inside the viewport`);
      assert.ok(pickerBox.right <= innerWidth + 0.5,
        `${contextLabel}: picker right ${pickerBox.right} stays inside ${innerWidth}`);
      await toggle.click();
      await picker.waitFor({ state: "hidden" });
    }
  });

  const checkTabOut = async (width, percent, expectWrapped) => {
    const toggle = page.locator("button.gentufa-dialect-label");
    const field = page.locator(".gentufa-dialect-formula-input");
    const picker = page.locator(".gentufa-dialect-picker");
    const checkboxes = page.locator('.gentufa-dialect-picker input[type="checkbox"]');
    const parse = page.locator(".parse-page .btn-parse");
    const firstResultLink = page.locator(".brackets-output a").first();
    const contextLabel = `${width}px at ${percent}%`;

    const centerHits = (locator) => locator.evaluate((el) => {
      const box = el.getBoundingClientRect();
      const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
      return Boolean(hit && el.contains(hit));
    });

    await page.setViewportSize({ width, height: 760 });
    await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
    await painted(page);

    const wrapped = await page.evaluate(() => {
      const f = document.querySelector(".gentufa-dialect-formula-input").getBoundingClientRect();
      const p = document.querySelector(".parse-page .btn-parse").getBoundingClientRect();
      return p.top >= f.bottom - 0.5;
    });
    assert.equal(wrapped, expectWrapped, `${contextLabel}: expected wrapped=${expectWrapped}`);

    try {
      await toggle.focus();
      await page.keyboard.press("Enter");
      await picker.waitFor({ state: "visible" });
      await painted(page);
      assert.equal(await toggle.getAttribute("aria-expanded"), "true", `${contextLabel}: picker opens on Enter`);

      await page.keyboard.press("Tab");
      await painted(page);
      assert.equal(await field.evaluate((el) => el === document.activeElement), true,
        `${contextLabel}: Tab moves focus from Dialect button to field`);
      assert.equal(await picker.isVisible(), true, `${contextLabel}: picker stays open when field gets focus`);

      const count = await checkboxes.count();
      assert.ok(count >= 2, `${contextLabel}: dialect picker has at least two checkboxes`);
      for (let i = 0; i < count; i++) {
        await page.keyboard.press("Tab");
        await painted(page);
        assert.equal(await checkboxes.nth(i).evaluate((el) => el === document.activeElement), true,
          `${contextLabel}: Tab reaches checkbox ${i}`);
        assert.equal(await picker.isVisible(), true,
          `${contextLabel}: picker stays open on checkbox ${i}`);
        assert.equal(await toggle.getAttribute("aria-expanded"), "true",
          `${contextLabel}: aria-expanded stays true on checkbox ${i}`);
      }

      await page.keyboard.press("Tab");
      await painted(page);
      assert.equal(await picker.count(), 0, `${contextLabel}: Tab past last checkbox closes the picker`);
      assert.equal(await toggle.getAttribute("aria-expanded"), "false",
        `${contextLabel}: aria-expanded becomes false after Tab leaves`);
      assert.equal(await parse.evaluate((el) => el === document.activeElement), true,
        `${contextLabel}: Parse receives focus after the last checkbox`);
      assert.equal(await centerHits(parse), true,
        `${contextLabel}: Parse center is not covered`);

      // Tab moves from Parse through the bracket output container to the first result link.
      let reachedLink = false;
      for (let step = 0; step < 3 && !reachedLink; step++) {
        await page.keyboard.press("Tab");
        await painted(page);
        reachedLink = await firstResultLink.evaluate((el) => el === document.activeElement);
      }
      assert.equal(reachedLink, true,
        `${contextLabel}: Tab after Parse reaches the first result link`);
      assert.equal(await centerHits(firstResultLink), true,
        `${contextLabel}: first result link center is not covered`);
    } finally {
      if (await picker.count() > 0) {
        await toggle.click();
        await picker.waitFor({ state: "hidden" });
      }
    }
  };

  await t.test("Tab out of the open dialect picker at 360px and 150%", () => checkTabOut(360, 150, true));
  await t.test("Tab out of the open dialect picker at 393px and 100%", () => checkTabOut(393, 100, false));

  await t.test("mouse clicks on two dialect checkboxes keep the picker open", async () => {
    const toggle = page.locator("button.gentufa-dialect-label");
    const field = page.locator(".gentufa-dialect-formula-input");
    const picker = page.locator(".gentufa-dialect-picker");
    const checkboxes = page.locator('.gentufa-dialect-picker input[type="checkbox"]');

    await page.setViewportSize({ width: 393, height: 760 });
    await page.evaluate(() => { document.documentElement.style.fontSize = "100%"; });
    await painted(page);

    try {
      await toggle.click();
      await picker.waitFor({ state: "visible" });
      await painted(page);
      await field.focus();
      await painted(page);

      const firstBefore = await checkboxes.nth(0).isChecked();
      await checkboxes.nth(0).click();
      await painted(page);
      assert.equal(await picker.isVisible(), true, "picker stays open after clicking first checkbox");
      assert.equal(await toggle.getAttribute("aria-expanded"), "true", "aria-expanded stays true after first click");
      assert.equal(await checkboxes.nth(0).isChecked(), !firstBefore, "first checkbox toggled");

      const secondBefore = await checkboxes.nth(1).isChecked();
      await checkboxes.nth(1).click();
      await painted(page);
      assert.equal(await picker.isVisible(), true, "picker stays open after clicking second checkbox");
      assert.equal(await toggle.getAttribute("aria-expanded"), "true", "aria-expanded stays true after second click");
      assert.equal(await checkboxes.nth(1).isChecked(), !secondBefore, "second checkbox toggled");
    } finally {
      if (await picker.count() > 0) {
        await toggle.click();
        await picker.waitFor({ state: "hidden" });
      }
    }
  });
});

async function openPath(context, path, waitSelector) {
  const page = await context.newPage();
  const base = url.endsWith("/") ? url : url + "/";
  await page.goto(new URL(path.replace(/^\//, ""), base).href);
  await page.waitForSelector(waitSelector, { timeout: 120_000 });
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await painted(page);
  return page;
}

test("vlacku and cukta mode buttons stay inside the viewport with large text", { skip: !url, timeout: 120_000 }, async (t) => {
  const browser = await launch(t);
  const issueVlackuCases = [
    [320, 150], [320, 200],
    [360, 150], [360, 200],
    [393, 150], [393, 200],
  ];
  const allCases = [
    [320, 100], [320, 150], [320, 200],
    [360, 100], [360, 150], [360, 200],
    [393, 100], [393, 150], [393, 200],
    [760, 100], [760, 150], [760, 200],
    [1280, 100],
  ];

  const assertButtonsInViewport = (contextLabel, innerWidth, buttons) => {
    for (const btn of buttons) {
      assert.ok(btn.box.width > 0 && btn.box.height > 0, `${contextLabel}: ${btn.text} has a positive box`);
      assert.ok(btn.box.left >= -0.5, `${contextLabel}: ${btn.text} left ${btn.box.left} stays inside viewport`);
      assert.ok(btn.box.right <= innerWidth + 0.5,
        `${contextLabel}: ${btn.text} right ${btn.box.right} stays inside ${innerWidth}`);
    }
    for (let i = 0; i < buttons.length; i++) {
      for (let j = i + 1; j < buttons.length; j++) {
        assert.equal(boxesOverlap(buttons[i].box, buttons[j].box), false,
          `${contextLabel}: ${buttons[i].text} and ${buttons[j].text} do not overlap`);
      }
    }
  };

  const assertBracketCoversGroup = (contextLabel, labelName, labelBox, groupButtons) => {
    const groupLeft = Math.min(...groupButtons.map((btn) => btn.box.left));
    const groupRight = Math.max(...groupButtons.map((btn) => btn.box.right));
    const groupTop = Math.min(...groupButtons.map((btn) => btn.box.top));
    assert.ok(labelBox.bottom <= groupTop + 0.5,
      `${contextLabel}: ${labelName} bracket sits above its buttons (${labelBox.bottom} <= ${groupTop})`);
    assert.ok(Math.abs(labelBox.left - groupLeft) <= 2.5,
      `${contextLabel}: ${labelName} bracket left ${labelBox.left} aligns with group left ${groupLeft}`);
    assert.ok(Math.abs(labelBox.right - groupRight) <= 2.5,
      `${contextLabel}: ${labelName} bracket right ${labelBox.right} aligns with group right ${groupRight}`);
  };

  await t.test("vlacku mode buttons and brackets fit across all modes and sizes", async () => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 760 } });
    t.after(() => context.close());
    const page = await openPath(context, "/vlacku?mode=sound", ".vlacku-mode-selector");

    const measureVlacku = () => page.evaluate(() => {
      const rect = (el) => el.getBoundingClientRect().toJSON();
      const wrap = document.querySelector(".vlacku-mode-selector");
      const pane = document.querySelector(".spa-main");
      const buttons = Array.from(wrap.querySelectorAll("button.dictionary-mode-toggle"), (btn) => ({
        text: btn.textContent.trim(),
        pressed: btn.getAttribute("aria-pressed"),
        box: rect(btn),
      }));
      return {
        innerWidth: window.innerWidth,
        docScrollWidth: document.documentElement.scrollWidth,
        paneScrollWidth: pane.scrollWidth,
        paneClientWidth: pane.clientWidth,
        queryInput: rect(document.querySelector(".vlacku-page .query-input")),
        similarLabel: rect(wrap.querySelector(".mode-bracket-label.is-similar")),
        exactLabel: rect(wrap.querySelector(".mode-bracket-label.is-exact")),
        buttons,
      };
    });

    for (const [width, percent] of allCases) {
      await page.setViewportSize({ width, height: 760 });
      await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
      await painted(page);

      const m = await measureVlacku();
      const contextLabel = `vlacku sound ${width}px at ${percent}%`;
      assert.equal(m.buttons.length, 4, `${contextLabel}: four mode buttons`);
      assertButtonsInViewport(contextLabel, m.innerWidth, m.buttons);
      assert.ok(m.docScrollWidth <= m.innerWidth + 0.5,
        `${contextLabel}: document scrollWidth ${m.docScrollWidth} fits ${m.innerWidth}`);
      assert.ok(m.paneScrollWidth <= m.paneClientWidth + 0.5,
        `${contextLabel}: spa-main scrollWidth ${m.paneScrollWidth} fits ${m.paneClientWidth}`);
      assert.ok(m.queryInput.left >= -0.5 && m.queryInput.right <= m.innerWidth + 0.5,
        `${contextLabel}: query input stays inside viewport`);

      const [meaning, sound, word, rafsi] = m.buttons;
      assertBracketCoversGroup(contextLabel, "similar", m.similarLabel, [meaning, sound]);
      assertBracketCoversGroup(contextLabel, "exact", m.exactLabel, [word, rafsi]);

      if (percent === 100 || width === 760) {
        for (const btn of m.buttons) {
          assert.ok(Math.abs(btn.box.top - meaning.box.top) <= 1,
            `${contextLabel}: ${btn.text} stays on the single row`);
        }
      }
      if ((percent === 150 && [320, 360, 393].includes(width)) || (percent === 200 && width === 393)) {
        assert.ok(Math.abs(meaning.box.top - sound.box.top) <= 1,
          `${contextLabel}: similar buttons share row 1`);
        assert.ok(Math.abs(word.box.top - rafsi.box.top) <= 1,
          `${contextLabel}: exact buttons share row 2`);
        assert.ok(m.exactLabel.top >= Math.max(meaning.box.bottom, sound.box.bottom) - 0.5,
          `${contextLabel}: exact group wraps below similar group`);
      }
      if (width === 320 && percent === 200) {
        assert.ok(sound.box.top >= meaning.box.bottom - 0.5,
          `${contextLabel}: sound wraps below meaning when similar alone exceeds width`);
        assert.ok(Math.abs(word.box.top - rafsi.box.top) <= 1,
          `${contextLabel}: exact buttons stay on one row`);
      }
    }

    // Check every vlacku mode at all six issue widths/sizes and at 100%.
    const group = page.getByRole("group", { name: "Dictionary search mode" });
    for (const [width, percent] of [...issueVlackuCases, [320, 100]]) {
      await page.setViewportSize({ width, height: 760 });
      await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
      await painted(page);

      for (const modeName of ["meaning", "sound", "word", "rafsi"]) {
        const button = group.getByRole("button", { name: modeName, exact: true });
        await button.click();
        await painted(page);
        assert.equal(await button.getAttribute("aria-pressed"), "true",
          `vlacku ${modeName} ${width}px at ${percent}%: selected`);
        const m = await measureVlacku();
        const contextLabel = `vlacku ${modeName} ${width}px at ${percent}%`;
        assertButtonsInViewport(contextLabel, m.innerWidth, m.buttons);
        assert.ok(m.docScrollWidth <= m.innerWidth + 0.5,
          `${contextLabel}: no document horizontal scroll`);
        assert.ok(m.paneScrollWidth <= m.paneClientWidth + 0.5,
          `${contextLabel}: no pane horizontal scroll`);
      }
    }
  });

  await t.test("vlacku mode buttons keep accessible names and Tab order when wrapped", async () => {
    const context = await browser.newContext({ viewport: { width: 320, height: 760 } });
    t.after(() => context.close());
    const page = await openPath(context, "/vlacku?mode=sound", ".vlacku-mode-selector");
    await page.evaluate(() => { document.documentElement.style.fontSize = "200%"; });
    await painted(page);

    const group = page.getByRole("group", { name: "Dictionary search mode" });
    const names = ["meaning", "sound", "word", "rafsi"];
    const buttons = names.map((name) => group.getByRole("button", { name, exact: true }));
    await buttons[0].focus();
    for (let i = 0; i < names.length; i++) {
      if (i > 0) await page.keyboard.press("Tab");
      await painted(page);
      assert.equal(await buttons[i].evaluate((el) => el === document.activeElement), true,
        `Tab step ${i} focuses ${names[i]}`);
      const box = await buttons[i].boundingBox();
      assert.ok(box && box.x >= -0.5 && box.x + box.width <= 320.5,
        `focused ${names[i]} stays inside 320px viewport`);
    }
  });

  await t.test("cukta search mode buttons, brackets, and query input fit across modes and sizes", async () => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 760 } });
    t.after(() => context.close());
    const page = await openPath(context, "/cukta/search", ".cll-search-controls .mode-selector-wrap");

    const measureCukta = () => page.evaluate(() => {
      const rect = (el) => el.getBoundingClientRect().toJSON();
      const wrap = document.querySelector(".cll-search-controls .mode-selector-wrap");
      const main = document.querySelector(".cll-main");
      const buttons = Array.from(wrap.querySelectorAll("button.dictionary-mode-toggle"), (btn) => ({
        text: btn.textContent.trim(),
        pressed: btn.getAttribute("aria-pressed"),
        box: rect(btn),
      }));
      const labels = Array.from(wrap.querySelectorAll(".mode-bracket-label"), (el) => ({
        text: el.textContent.trim().toLowerCase(),
        box: rect(el),
      }));
      return {
        innerWidth: window.innerWidth,
        docScrollWidth: document.documentElement.scrollWidth,
        mainScrollWidth: main.scrollWidth,
        mainClientWidth: main.clientWidth,
        queryInput: rect(document.querySelector(".cll-search-form .query-input")),
        labels,
        buttons,
      };
    });

    const cuktaCases = [
      [320, 200], [320, 150], [320, 100],
      [360, 200], [360, 150], [360, 100],
      [393, 200], [393, 150], [393, 100],
      [760, 200], [760, 150], [760, 100],
      [1280, 100],
    ];
    const group = page.getByRole("group", { name: "CLL search mode" });
    for (const [width, percent] of cuktaCases) {
      await page.setViewportSize({ width, height: 760 });
      await page.evaluate((size) => { document.documentElement.style.fontSize = size + "%"; }, percent);
      await painted(page);

      for (const modeName of ["meaning", "word"]) {
        const button = group.getByRole("button", { name: modeName, exact: true });
        await button.click();
        await painted(page);

        const m = await measureCukta();
        const contextLabel = `cukta ${modeName} ${width}px at ${percent}%`;
        assert.equal(m.buttons.length, 2, `${contextLabel}: two mode buttons`);
        assertButtonsInViewport(contextLabel, m.innerWidth, m.buttons);
        assert.ok(m.docScrollWidth <= m.innerWidth + 0.5,
          `${contextLabel}: document scrollWidth ${m.docScrollWidth} fits ${m.innerWidth}`);
        assert.ok(m.mainScrollWidth <= m.mainClientWidth + 0.5,
          `${contextLabel}: cll-main scrollWidth ${m.mainScrollWidth} fits ${m.mainClientWidth}`);
        assert.ok(m.queryInput.left >= -0.5 && m.queryInput.right <= m.innerWidth + 0.5,
          `${contextLabel}: query input stays inside viewport (${m.queryInput.right} <= ${m.innerWidth})`);

        const [meaning, word] = m.buttons;
        assertBracketCoversGroup(contextLabel, "similar", m.labels[0].box, [meaning]);
        assertBracketCoversGroup(contextLabel, "contains", m.labels[1].box, [word]);

        if (!(width === 320 && percent === 200)) {
          assert.ok(Math.abs(meaning.box.top - word.box.top) <= 1,
            `${contextLabel}: mode buttons stay on one row`);
        }
      }
    }

    await page.setViewportSize({ width: 320, height: 760 });
    await page.evaluate(() => { document.documentElement.style.fontSize = "200%"; });
    await painted(page);
    const meaningBtn = group.getByRole("button", { name: "meaning", exact: true });
    const wordBtn = group.getByRole("button", { name: "word", exact: true });
    await meaningBtn.focus();
    await painted(page);
    assert.equal(await meaningBtn.evaluate((el) => el === document.activeElement), true);
    await page.keyboard.press("Tab");
    await painted(page);
    assert.equal(await wordBtn.evaluate((el) => el === document.activeElement), true);
  });
});

test("vlacku controls stay settled across scrollbar boundaries and result lengths", { skip: !url, timeout: 120_000 }, async (t) => {
  const browser = await launch(t);

  const sampleFrames = (page, count = 30) => page.evaluate(async (frames) => {
    const controls = document.querySelector(".vlacku-page .dictionary-form > .dictionary-controls");
    const pane = document.querySelector(".spa-main");
    const query = document.querySelector(".vlacku-page .dictionary-form .query-input");
    const samples = [];
    for (let i = 0; i < frames; i++) {
      await new Promise(requestAnimationFrame);
      samples.push({
        controlsClass: controls.className,
        paneClientWidth: pane.clientWidth,
        gutter: pane.offsetWidth - pane.clientWidth,
        queryTop: Math.round(query.getBoundingClientRect().top),
        hasFilters: Boolean(controls.querySelector(".filters-button")),
      });
    }
    return samples;
  }, count);

  const checkBoundary = async (targetWidth, height, fromWidths) => {
    const context = await browser.newContext({ viewport: { width: 700, height: 900 } });
    t.after(() => context.close());
    const page = await openPath(context, "/vlacku/plise", ".dictionary-result-card, .result-card");
    const settled = [];
    for (const startWidth of fromWidths) {
      await page.setViewportSize({ width: startWidth, height });
      await painted(page);
      await page.setViewportSize({ width: targetWidth, height });
      await painted(page);
      const frames = await sampleFrames(page, 30);
      const first = frames[0];
      for (let i = 1; i < frames.length; i++) {
        assert.deepEqual(frames[i], first,
          `${targetWidth}x${height} from ${startWidth}: frame ${i} drifted (${JSON.stringify(frames[i])} vs ${JSON.stringify(first)})`);
      }
      settled.push({ startWidth, first });
    }
    assert.deepEqual(settled[0].first, settled[1].first,
      `${targetWidth}x${height}: settled layout differs by approach direction (${JSON.stringify(settled[0])} vs ${JSON.stringify(settled[1])})`);
    if (headed && engine === "chromium") {
      assert.ok(settled[0].first.gutter > 0, `${targetWidth}x${height}: classic scrollbar reserves gutter width`);
    }
  };

  await t.test("vlacku 371x411 settles identically from 359 and 387 without moving the query input", async () => {
    await checkBoundary(371, 411, [359, 387]);
  });

  await t.test("vlacku 725x418 settles identically from 713 and 741 without moving the query input", async () => {
    await checkBoundary(725, 418, [713, 741]);
  });

  await t.test("vlacku reserves stable scrollbar gutter so 1280px content does not shift when results arrive", async () => {
    const context = await browser.newContext({ viewport: { width: 1280, height: 760 } });
    t.after(() => context.close());

    const snapshotVlacku = (page) => page.evaluate(() => {
      const pane = document.querySelector(".spa-main");
      const appPage = document.querySelector(".app-page");
      const controls = document.querySelector(".vlacku-page .dictionary-form > .dictionary-controls");
      const query = document.querySelector(".vlacku-page .dictionary-form .query-input");
      const rect = (el) => el.getBoundingClientRect().toJSON();
      return {
        gutter: pane.offsetWidth - pane.clientWidth,
        paneClientWidth: pane.clientWidth,
        overflow: pane.scrollHeight > pane.clientHeight,
        gutterMode: getComputedStyle(pane).scrollbarGutter,
        paneColor: getComputedStyle(pane).backgroundColor,
        pageColor: getComputedStyle(appPage).backgroundColor,
        controls: rect(controls),
        query: rect(query),
      };
    });

    const shortPage = await openPath(context, "/vlacku/plise", ".dictionary-result-card, .result-card");
    const shortBox = await snapshotVlacku(shortPage);
    await shortPage.close();

    const longPage = await openPath(context, "/vlacku?mode=word&q=%2Fa%2F", ".dictionary-result-card, .result-card");
    const longBox = await snapshotVlacku(longPage);
    await longPage.close();

    assert.equal(shortBox.overflow, false, "short result does not overflow vertically at 1280x760");
    assert.equal(longBox.overflow, true, "long result overflows vertically at 1280x760");
    assert.equal(shortBox.paneClientWidth, longBox.paneClientWidth,
      "pane clientWidth stays constant when results arrive");
    assert.equal(shortBox.gutter, longBox.gutter,
      "scrollbar gutter stays constant when results arrive");
    assert.ok(Math.abs(shortBox.controls.left - longBox.controls.left) <= 0.5,
      `controls left stays still (${shortBox.controls.left} vs ${longBox.controls.left})`);
    assert.ok(Math.abs(shortBox.query.left - longBox.query.left) <= 0.5,
      `query input left stays still (${shortBox.query.left} vs ${longBox.query.left})`);
    assert.ok(Math.abs(shortBox.query.width - longBox.query.width) <= 0.5,
      `query input width stays still (${shortBox.query.width} vs ${longBox.query.width})`);
    assert.equal(shortBox.gutterMode, "stable", "vlacku scroll pane uses scrollbar-gutter: stable");
    assert.equal(shortBox.paneColor, shortBox.pageColor, "vlacku scroll pane background matches page background");
    if (headed && engine === "chromium") {
      assert.ok(shortBox.gutter > 0, "classic scrollbar takes width even with a short result");
    }

    const mobileContext = await browser.newContext({
      viewport: { width: 393, height: 760 },
      isMobile: true,
      hasTouch: true,
    });
    try {
      const mobilePage = await openPath(mobileContext, "/vlacku/plise", ".dictionary-result-card, .result-card");
      const mobileBox = await snapshotVlacku(mobilePage);
      assert.equal(mobileBox.gutterMode, "stable", "mobile vlacku keeps scrollbar-gutter: stable");
      assert.equal(mobileBox.gutter, 0, "overlay scrollbars on phones reserve no gutter width");
      await mobilePage.close();
    } finally {
      await mobileContext.close();
    }
  });
});
