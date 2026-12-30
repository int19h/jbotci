import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";

const appUrl = process.env.JBOTCI_TEST_URL;
const engine = process.env.JBOTCI_TEST_BROWSER || "chromium";
const basePath = appUrl ? new URL(appUrl).pathname.replace(/\/+$/, "") : "";
const WAIT = { timeout: 120000 };

async function launch() {
  const require = createRequire(import.meta.url);
  const drivers = require(process.env.JBOTCI_PLAYWRIGHT_MODULE || "playwright-core");
  return drivers[engine].launch({
    headless: true,
    ...(process.env.JBOTCI_TEST_EXECUTABLE ? { executablePath: process.env.JBOTCI_TEST_EXECUTABLE } : {}),
  });
}

async function waitForSection(page) {
  await page.locator("article.cll-section-content").waitFor(WAIT);
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  });
  await page.waitForTimeout(150);
}

async function withViewport(browser, width, height, body) {
  const context = await browser.newContext({ viewport: { width, height } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => {
    // WebKit fires this pre-existing ResizeObserver notification on narrow 320 px
    // cukta pages before any table scroll runs.
    if (
      engine === "webkit"
      && error.message === "ResizeObserver loop completed with undelivered notifications."
    ) {
      return;
    }
    errors.push(error.message);
  });
  try {
    await body(page);
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
  }
}

async function assertNoOuterHorizontalOverflow(page, label) {
  const metrics = await page.evaluate(() => {
    const doc = document.documentElement;
    const main = document.querySelector(".cll-main");
    return {
      docScrollWidth: doc.scrollWidth,
      docClientWidth: doc.clientWidth,
      docScrollLeft: doc.scrollLeft,
      mainScrollWidth: main ? main.scrollWidth : 0,
      mainClientWidth: main ? main.clientWidth : 0,
      mainScrollLeft: main ? main.scrollLeft : 0,
    };
  });
  assert.ok(
    metrics.docScrollWidth <= metrics.docClientWidth + 1,
    `${label}: document overflows horizontally (${metrics.docScrollWidth} > ${metrics.docClientWidth})`,
  );
  assert.equal(metrics.docScrollLeft, 0, `${label}: document scrolled horizontally`);
  assert.ok(
    metrics.mainScrollWidth <= metrics.mainClientWidth + 1,
    `${label}: .cll-main overflows horizontally (${metrics.mainScrollWidth} > ${metrics.mainClientWidth})`,
  );
  assert.equal(metrics.mainScrollLeft, 0, `${label}: .cll-main scrolled horizontally`);
}

async function wheelHorizontallyUntilSettled(page, point, deltaX) {
  await page.mouse.move(point.x, point.y);
  for (let step = 0; step < 12; step += 1) {
    await page.mouse.wheel(deltaX, 0);
    await page.waitForTimeout(40);
  }
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
}

test(`${engine}: wide CLL tables scroll inside their wrapper without page overflow`, { skip: !appUrl }, async (t) => {
  const browser = await launch();
  t.after(() => browser.close());

  await t.test("3.1 alphabet table scrolls to z and back at 320x740", async () => {
    await withViewport(browser, 320, 740, async (page) => {
      await page.goto(new URL(`${basePath}/cukta/section/3.1`, appUrl).href);
      await waitForSection(page);
      await assertNoOuterHorizontalOverflow(page, "3.1 initial");

      const table = page.locator("article.cll-section-content table.cll-simplelist").first();
      await table.scrollIntoViewIfNeeded();
      await page.waitForTimeout(100);

      const initial = await table.evaluate((tableEl) => {
        const wrapper = tableEl.closest(".cll-table-scroll");
        const cells = Array.from(tableEl.querySelectorAll("td"));
        const firstCell = cells[0];
        const lastCell = cells.find((cell) => cell.textContent.trim() === "z");
        const firstRect = firstCell.getBoundingClientRect();
        const lastRect = lastCell.getBoundingClientRect();
        const wrapperRect = wrapper ? wrapper.getBoundingClientRect() : null;
        return {
          hasWrapper: Boolean(wrapper),
          wrapperScrollWidth: wrapper?.scrollWidth ?? 0,
          wrapperClientWidth: wrapper?.clientWidth ?? 0,
          wrapperScrollLeft: wrapper?.scrollLeft ?? 0,
          wrapperLeft: wrapperRect?.left ?? 0,
          wrapperRight: wrapperRect?.right ?? 0,
          firstPoint: { x: firstRect.left + firstRect.width / 2, y: firstRect.top + firstRect.height / 2 },
          lastRight: lastRect.right,
          tableWidth: tableEl.getBoundingClientRect().width,
        };
      });

      assert.equal(initial.hasWrapper, true, "3.1 alphabet table must sit in .cll-table-scroll");
      assert.ok(
        initial.wrapperScrollWidth > initial.wrapperClientWidth,
        `3.1 wrapper must overflow (${initial.wrapperScrollWidth} <= ${initial.wrapperClientWidth})`,
      );
      assert.ok(initial.lastRight > initial.wrapperRight + 1, "last cell z must start off-screen");

      await wheelHorizontallyUntilSettled(page, initial.firstPoint, 120);
      await assertNoOuterHorizontalOverflow(page, "3.1 after wheel right");

      const scrolledRight = await table.evaluate((tableEl) => {
        const wrapper = tableEl.closest(".cll-table-scroll");
        const cells = Array.from(tableEl.querySelectorAll("td"));
        const lastCell = cells.find((cell) => cell.textContent.trim() === "z");
        const lastRect = lastCell.getBoundingClientRect();
        const wrapperRect = wrapper.getBoundingClientRect();
        return {
          scrollLeft: wrapper.scrollLeft,
          lastLeft: lastRect.left,
          lastRight: lastRect.right,
          wrapperLeft: wrapperRect.left,
          wrapperRight: wrapperRect.right,
          viewportWidth: window.innerWidth,
        };
      });

      assert.ok(scrolledRight.scrollLeft > 0, "3.1 wrapper must scroll right on horizontal wheel");
      assert.ok(
        scrolledRight.lastLeft >= scrolledRight.wrapperLeft - 1
          && scrolledRight.lastRight <= scrolledRight.wrapperRight + 1,
        `cell z must sit inside wrapper (${scrolledRight.lastLeft}..${scrolledRight.lastRight} vs ${scrolledRight.wrapperLeft}..${scrolledRight.wrapperRight})`,
      );
      assert.ok(
        scrolledRight.lastLeft >= 0 && scrolledRight.lastRight <= scrolledRight.viewportWidth + 1,
        `cell z must sit inside viewport (${scrolledRight.lastLeft}..${scrolledRight.lastRight} vs 0..${scrolledRight.viewportWidth})`,
      );

      await wheelHorizontallyUntilSettled(page, initial.firstPoint, -120);
      await assertNoOuterHorizontalOverflow(page, "3.1 after wheel left");

      const scrolledBack = await table.evaluate((tableEl) => {
        const wrapper = tableEl.closest(".cll-table-scroll");
        const firstRect = tableEl.querySelector("td").getBoundingClientRect();
        const wrapperRect = wrapper.getBoundingClientRect();
        return {
          scrollLeft: wrapper.scrollLeft,
          firstLeft: firstRect.left,
          firstRight: firstRect.right,
          wrapperLeft: wrapperRect.left,
          wrapperRight: wrapperRect.right,
        };
      });

      assert.equal(scrolledBack.scrollLeft, 0, "3.1 wrapper must scroll back to column 0");
      assert.ok(
        scrolledBack.firstLeft >= scrolledBack.wrapperLeft - 1
          && scrolledBack.firstRight <= scrolledBack.wrapperRight + 1,
        "first column must be visible again after scrolling back",
      );
    });
  });

  for (const width of [320, 375]) {
    await t.test(`3.12 chart containing tinco scrolls to vilya/- and back at ${width}x740`, async () => {
      await withViewport(browser, width, 740, async (page) => {
        await page.goto(new URL(`${basePath}/cukta/section/3.12`, appUrl).href);
        await waitForSection(page);
        await assertNoOuterHorizontalOverflow(page, `3.12 (${width}) initial`);

        const chart = page
          .locator("article.cll-section-content table.cll-table")
          .filter({ hasText: "tinco" })
          .first();
        await chart.scrollIntoViewIfNeeded();
        await page.waitForTimeout(100);

        const initial = await chart.evaluate((tableEl) => {
          const wrapper = tableEl.closest(".cll-table-scroll");
          const rows = Array.from(tableEl.querySelectorAll(":scope > tbody > tr, :scope > tr"));
          const tincoNestedCell = Array.from(tableEl.querySelectorAll("table.cll-simplelist td"))
            .find((cell) => cell.textContent.trim() === "tinco");
          const tincoInnerWrapper = tincoNestedCell?.closest(".cll-table-scroll") ?? null;
          const lastRow = rows[rows.length - 1];
          const lastCell = lastRow.children[lastRow.children.length - 1];
          const nestedCells = Array.from(lastCell.querySelectorAll("td"));
          const vilyaRect = nestedCells[0]?.getBoundingClientRect();
          const dashRect = nestedCells[1]?.getBoundingClientRect();
          const tincoRect = tincoNestedCell.getBoundingClientRect();
          const lastRect = lastCell.getBoundingClientRect();
          const wrapperRect = wrapper ? wrapper.getBoundingClientRect() : null;
          const tincoPoint = {
            x: tincoRect.left + tincoRect.width / 2,
            y: tincoRect.top + tincoRect.height / 2,
          };
          const hit = document.elementFromPoint(tincoPoint.x, tincoPoint.y);
          return {
            hasWrapper: Boolean(wrapper),
            hasDistinctInnerWrapper: Boolean(tincoInnerWrapper && tincoInnerWrapper !== wrapper),
            hitInsideNestedList: Boolean(hit?.closest?.("table.cll-simplelist")),
            wrapperScrollWidth: wrapper?.scrollWidth ?? 0,
            wrapperClientWidth: wrapper?.clientWidth ?? 0,
            wrapperRight: wrapperRect?.right ?? 0,
            lastRight: lastRect.right,
            lastTexts: nestedCells.map((c) => c.textContent.trim()),
            vilyaAboveDash: Boolean(vilyaRect && dashRect && vilyaRect.top < dashRect.top),
            tincoPoint,
          };
        });

        assert.equal(initial.hasWrapper, true, `3.12 (${width}) chart must sit in .cll-table-scroll`);
        assert.equal(initial.hasDistinctInnerWrapper, true, `3.12 (${width}) nested list must have its own wrapper`);
        assert.equal(initial.hitInsideNestedList, true, `3.12 (${width}) pointer must sit over a nested simplelist cell`);
        assert.ok(
          initial.wrapperScrollWidth > initial.wrapperClientWidth,
          `3.12 (${width}) chart wrapper must overflow`,
        );
        assert.deepEqual(initial.lastTexts, ["vilya", "-"]);
        assert.equal(initial.vilyaAboveDash, true, "vilya must appear above -");
        assert.ok(initial.lastRight > initial.wrapperRight + 1, "last cell must start clipped");

        await wheelHorizontallyUntilSettled(page, initial.tincoPoint, 120);
        await assertNoOuterHorizontalOverflow(page, `3.12 (${width}) after wheel right`);

        const scrolledRight = await chart.evaluate((tableEl) => {
          const wrapper = tableEl.closest(".cll-table-scroll");
          const tincoInnerWrapper = Array.from(tableEl.querySelectorAll("table.cll-simplelist td"))
            .find((cell) => cell.textContent.trim() === "tinco")
            ?.closest(".cll-table-scroll");
          const rows = Array.from(tableEl.querySelectorAll(":scope > tbody > tr, :scope > tr"));
          const lastRow = rows[rows.length - 1];
          const lastCell = lastRow.children[lastRow.children.length - 1];
          const nestedCells = Array.from(lastCell.querySelectorAll("td"));
          const vilyaRect = nestedCells[0].getBoundingClientRect();
          const dashRect = nestedCells[1].getBoundingClientRect();
          const lastRect = lastCell.getBoundingClientRect();
          const wrapperRect = wrapper.getBoundingClientRect();
          return {
            scrollLeft: wrapper.scrollLeft,
            innerScrollLeft: tincoInnerWrapper?.scrollLeft ?? -1,
            lastLeft: lastRect.left,
            lastRight: lastRect.right,
            wrapperLeft: wrapperRect.left,
            wrapperRight: wrapperRect.right,
            viewportWidth: window.innerWidth,
            vilyaAboveDash: vilyaRect.top < dashRect.top,
          };
        });

        assert.ok(scrolledRight.scrollLeft > 0, `3.12 (${width}) outer chart wrapper must scroll`);
        assert.equal(scrolledRight.innerScrollLeft, 0, `3.12 (${width}) nested list wrapper must stay at scrollLeft 0`);
        assert.equal(scrolledRight.vilyaAboveDash, true);
        assert.ok(
          scrolledRight.lastLeft >= scrolledRight.wrapperLeft - 1
            && scrolledRight.lastRight <= scrolledRight.wrapperRight + 1,
          `vilya/- cell must sit inside wrapper (${scrolledRight.lastLeft}..${scrolledRight.lastRight} vs ${scrolledRight.wrapperLeft}..${scrolledRight.wrapperRight})`,
        );
        assert.ok(
          scrolledRight.lastLeft >= 0 && scrolledRight.lastRight <= scrolledRight.viewportWidth + 1,
          `vilya/- cell must sit inside viewport (${scrolledRight.lastLeft}..${scrolledRight.lastRight} vs 0..${scrolledRight.viewportWidth})`,
        );

        await wheelHorizontallyUntilSettled(page, initial.tincoPoint, -120);
        await assertNoOuterHorizontalOverflow(page, `3.12 (${width}) after wheel left`);

        const scrolledBack = await chart.evaluate((tableEl) => {
          const wrapper = tableEl.closest(".cll-table-scroll");
          const rows = Array.from(tableEl.querySelectorAll(":scope > tbody > tr, :scope > tr"));
          const firstCell = rows[0].children[0].getBoundingClientRect();
          const wrapperRect = wrapper.getBoundingClientRect();
          return {
            scrollLeft: wrapper.scrollLeft,
            firstLeft: firstCell.left,
            firstRight: firstCell.right,
            wrapperLeft: wrapperRect.left,
            wrapperRight: wrapperRect.right,
          };
        });

        assert.equal(scrolledBack.scrollLeft, 0, `3.12 (${width}) chart must scroll back to column 0`);
        assert.ok(
          scrolledBack.firstLeft >= scrolledBack.wrapperLeft - 1
            && scrolledBack.firstRight <= scrolledBack.wrapperRight + 1,
          "first column must be visible again after scrolling back",
        );
      });
    });
  }

  await t.test("fitting table in 3.2 at 375x740 has no needless horizontal scroll (control)", async () => {
    await withViewport(browser, 375, 740, async (page) => {
      await page.goto(new URL(`${basePath}/cukta/section/3.2`, appUrl).href);
      await waitForSection(page);
      await assertNoOuterHorizontalOverflow(page, "3.2");

      const tables = await page.locator("article.cll-section-content table").evaluateAll((elements) =>
        elements.map((table) => {
          const wrapper = table.closest(".cll-table-scroll");
          const tableRect = table.getBoundingClientRect();
          return {
            text: table.textContent.trim().slice(0, 40),
            tableWidth: tableRect.width,
            tableRight: tableRect.right,
            wrapperScrollWidth: wrapper ? wrapper.scrollWidth : table.scrollWidth,
            wrapperClientWidth: wrapper ? wrapper.clientWidth : table.clientWidth,
            viewportWidth: window.innerWidth,
          };
        }),
      );

      assert.ok(tables.length > 0, "3.2 must render at least one table");
      for (const table of tables) {
        assert.ok(
          table.wrapperScrollWidth <= table.wrapperClientWidth + 1,
          `fitting table in 3.2 must not scroll (${table.wrapperScrollWidth} > ${table.wrapperClientWidth})`,
        );
        assert.ok(
          table.tableRight <= table.viewportWidth + 1,
          `fitting table in 3.2 must stay in viewport (${table.tableRight} > ${table.viewportWidth})`,
        );
      }
    });
  });

  await t.test("example anchor 4.7#c4e7d3 at 320x740 stays readable and in view (control)", async () => {
    await withViewport(browser, 320, 740, async (page) => {
      await page.goto(new URL(`${basePath}/cukta/section/4.7#c4e7d3`, appUrl).href);
      await waitForSection(page);
      await page.waitForFunction(() => {
        const target = document.getElementById("c4e7d3");
        if (!target) return false;
        const rect = target.getBoundingClientRect();
        return rect.bottom > 0 && rect.top < window.innerHeight;
      }, null, WAIT);
      await assertNoOuterHorizontalOverflow(page, "4.7#c4e7d3");

      const example = await page.evaluate(() => {
        const target = document.getElementById("c4e7d3");
        const container = target?.closest(".cll-example") ?? target;
        const rect = container.getBoundingClientRect();
        return {
          text: container.textContent.trim(),
          left: rect.left,
          right: rect.right,
          width: rect.width,
          viewportWidth: window.innerWidth,
        };
      });
      assert.ok(example.text.length > 0, "example must have readable text");
      assert.ok(example.left >= -1 && example.right <= example.viewportWidth + 1, "example must fit in viewport");
    });
  });
});
