(async () => {
    const assert = (condition, message) => {
        if (!condition) throw new Error(message);
    };
    const equal = (actual, expected, message) => {
        assert(actual === expected, `${message}: got ${actual}, expected ${expected}`);
    };
    const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
    const viewRegistry = () => window[Symbol.for("jbotci.domBridges")];
    const frames = new Map();
    const observers = new Set();
    const registrations = new Set();
    const published = [];
    const exceptions = [];
    const transportErrors = [];
    console.error = (message) => transportErrors.push(message);
    let nextFrame = 1;
    const add = EventTarget.prototype.addEventListener;
    add.call(window, "error", (error) => exceptions.push(error.message));
    add.call(window, "unhandledrejection", (error) => exceptions.push(String(error.reason)));
    EventTarget.prototype.addEventListener = function (event, callback, options) {
        const result = add.call(this, event, callback, options);
        if (options?.signal) {
            const registration = { target: this, event };
            registrations.add(registration);
            add.call(options.signal, "abort", () => registrations.delete(registration), { once: true });
        }
        return result;
    };
    for (const name of ["ResizeObserver", "MutationObserver"]) {
        window[name] = class extends window[name] {
            constructor(callback) {
                super(callback);
                this.observations = new Set();
                observers.add(this);
            }
            observe(target, ...options) {
                super.observe(target, ...options);
                this.observations.add(target);
                observers.add(this);
            }
            unobserve(target) {
                super.unobserve(target);
                this.observations.delete(target);
            }
            disconnect() {
                super.disconnect();
                this.observations.clear();
                observers.delete(this);
            }
        };
    }
    window.requestAnimationFrame = (callback) => {
        const id = nextFrame++;
        frames.set(id, callback);
        return id;
    };
    window.cancelAnimationFrame = (id) => frames.delete(id);
    const advanceFrame = () => {
        const jobs = [...frames.values()];
        frames.clear();
        for (const job of jobs) job(performance.now());
    };
    let settleFonts;
    Object.defineProperty(document.fonts, "ready", {
        value: new Promise((resolve) => { settleFonts = resolve; }),
    });

    function start(name, id, source, failSend = false) {
        const index = published.length;
        const messages = [];
        const commands = [];
        let receive;
        let readCount = 0;
        published.push(messages);
        const script = new AsyncFunction(
            "dioxus", `${sources.bridge}\nawait runBridge("${name}", "${id}", ${source});`,
        );
        const closed = script({
            send: (event) => {
                if (failSend) throw new Error("lost desktop transport");
                messages.push(event);
            },
            recv: () => {
                readCount++;
                return new Promise((resolve) => {
                    if (commands.length) resolve(commands.shift());
                    else receive = resolve;
                });
            },
        });
        function send(command) {
            if (receive) {
                const resolve = receive;
                receive = undefined;
                resolve(command);
            } else {
                commands.push(command);
            }
        }
        return { index, messages, closed, send, reads: () => readCount };
    }

    function mount(id) {
        const root = document.createElement("section");
        root.setAttribute("data-jbotci-mount", String(id));
        root.style.setProperty("--topbar-bg", "#333");
        root.innerHTML = `<input id="app-page-find-input">
            <main class="spa-main">
              <div class="dictionary-form">
                <div class="dictionary-controls"><button class="filters-button">Filters</button></div>
              </div>
              <div id="vlacku-filter-panel"></div>
              <div class="dictionary-tooltip-host" tabindex="0">
                <div class="rich-dictionary-tooltip">Tooltip <a class="inline-card-link" href="#c">c</a></div>
              </div>
              <div data-dictionary-tooltip-scope="true">
                <div class="dictionary-tooltip-host bracket-word" tabindex="0"
                  data-dictionary-tooltip-target="external-card-${id}"
                  data-dictionary-tooltip-preference="below">word</div>
                <a class="next-word" href="#next">next</a>
              </div>
              <span id="external-card-${id}" class="bracket-dictionary-tooltip-external">
                <div class="rich-dictionary-tooltip">External card
                  <a class="card-link" href="#a">a</a> <a class="card-link" href="#b">b</a></div>
              </span>
              <div class="watched"></div>
            </main>`;
        document.getElementById("host").append(root);
        return root;
    }

    function emitEvents(target) {
        for (const name of ["resize", "load"]) window.dispatchEvent(new Event(name));
        target.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
        target.dispatchEvent(new Event("scroll", { bubbles: true }));
        target.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    }

    const tooltipSource = `({ root, listen, frame, send }) => {
        const tooltipViewportMargin = 8;
        const tooltipHostGap = 4;
        ${sources.tooltip}
    }`;
    const pageSource = `(bridge) => {
        ${sources.observe}
        observePageBoxes(bridge, (root) => [root.querySelector(".watched")]);
    }`;

    const growth = [];
    for (const n of [1, 16, 64, 256]) {
        const root = mount(1);
        const layout = start("shell-layout", 1, sources.shell);
        advanceFrame();
        layout.messages.length = 0;
        for (let i = 0; i < n; i++) window.dispatchEvent(new Event("resize"));
        equal(frames.size, n, "layout frame growth");
        advanceFrame();
        equal(layout.messages.filter((m) => m.value === "layout").length, n, "layout message growth");
        for (let i = 0; i < n; i++) window.dispatchEvent(new Event("resize"));
        layout.send({ type: "stop" });
        await layout.closed;
        equal(layout.messages.length, n, "layout messages after disposal");
        equal(frames.size, 0, "layout frames after disposal");
        equal(observers.size, 0, "layout observers after disposal");
        equal(registrations.size, 0, "layout listeners after disposal");
        root.remove();
        growth.push(n);
    }

    const original = mount(2);
    const layout = start("shell-layout", 2, sources.shell);
    const tooltip = start("shell-tooltip", 2, tooltipSource);
    const page = start("probe-page", 2, pageSource);
    const filters = start("vlacku-filters", 2, sources.filters);
    const tooltipHost = original.querySelector(".dictionary-tooltip-host");
    const anchor = original.querySelector(".watched");
    const replacement = anchor.cloneNode();
    anchor.replaceWith(replacement);
    await Promise.resolve();
    assert([...observers].some((observer) => observer.observations.has(replacement)), "replacement is observed");
    assert([...observers].every((observer) => !observer.observations.has(anchor)), "old box was released");

    const key = new KeyboardEvent("keydown", { key: "f", ctrlKey: true, bubbles: true, cancelable: true });
    original.dispatchEvent(key);
    assert(key.defaultPrevented, "Ctrl-F consumed");
    equal(document.activeElement.id, "app-page-find-input", "Ctrl-F focused input");
    advanceFrame();
    advanceFrame();

    // A synthetic event moves no real pointer, so the test sets the hover
    // state that the delayed activation reads.
    // `engaged` stands for hover. `focused` stands for focus inside.
    const engagement = (element) => {
        const matches = element.matches.bind(element);
        const state = { engaged: false, focused: false };
        element.matches = (selector) => {
            if (selector === ":hover, :focus-within") return state.engaged || state.focused;
            if (selector === ":hover") return state.engaged;
            if (selector === ":focus-within") return state.focused;
            return matches(selector);
        };
        return state;
    };
    const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
    const tooltipForProbe = (host) => {
        const target = host.dataset.dictionaryTooltipTarget;
        return target ? document.getElementById(target).firstElementChild : host.querySelector(".rich-dictionary-tooltip");
    };
    const isActiveCard = (card) => card.getAttribute("data-dictionary-tooltip-active") === "true";
    const externalHost = original.querySelector("[data-dictionary-tooltip-target]");
    const externalCard = original.querySelector(".bracket-dictionary-tooltip-external > .rich-dictionary-tooltip");
    const externalHostHover = engagement(externalHost);
    const externalCardHover = engagement(externalCard);
    externalHostHover.engaged = true;
    externalHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    externalHostHover.engaged = false;
    externalHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    advanceFrame();
    equal(tooltip.messages.length, 0, "pointer exit before the second frame does not activate");
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "pointer exit leaves no active card");

    externalHostHover.engaged = true;
    externalHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true, buttons: 1 }));
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, 0, "pointer drag does not activate");
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "pointer drag leaves no active card");

    externalHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    externalHostHover.engaged = false;
    externalCardHover.engaged = true;
    advanceFrame();
    equal(tooltip.messages.length, 1, "card hover allows the delayed activation");
    equal(externalCard.getAttribute("data-dictionary-tooltip-active"), "true", "card hover keeps the card active");
    externalCardHover.engaged = false;
    externalCard.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "card exit deactivates the card");

    // Leaving after the placement: scroll and resize must not reopen the card.
    externalHostHover.engaged = true;
    externalHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, 2, "hover measures the card");
    tooltip.send({ type: "placement", value: { id: tooltip.messages[1].value.id, request: tooltip.messages[1].value.request, left: 5, top: 7 } });
    await settle();
    equal(externalCard.getAttribute("data-jbotci-position-ready"), "true", "placement makes the open card ready");
    externalHostHover.engaged = false;
    externalHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "leaving after placement closes the card");
    original.querySelector(".watched").dispatchEvent(new Event("scroll", { bubbles: true }));
    window.dispatchEvent(new Event("resize"));
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, 2, "scroll and resize do not measure a closed card");
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "scroll and resize do not reopen the card");

    // Leaving before the reply: a late reply must not make the card ready.
    externalHostHover.engaged = true;
    externalHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, 3, "hover measures the card again");
    equal(externalCard.hasAttribute("data-jbotci-position-ready"), false, "a new activation waits for its placement");
    externalHostHover.engaged = false;
    externalHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    tooltip.send({ type: "placement", value: { id: tooltip.messages[2].value.id, request: tooltip.messages[2].value.request, left: 5, top: 7 } });
    await settle();
    equal(externalCard.hasAttribute("data-jbotci-position-ready"), false, "a late reply leaves the closed card not ready");
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "a late reply leaves the card closed");

    // Focus keeps the card open when the pointer leaves, and hover keeps it
    // open when focus leaves.
    externalHostHover.focused = true;
    externalHost.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, 4, "focus measures the card");
    externalHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    equal(externalCard.getAttribute("data-dictionary-tooltip-active"), "true", "pointer exit keeps a focused card open");
    externalHostHover.engaged = true;
    externalHostHover.focused = false;
    externalHost.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    equal(externalCard.getAttribute("data-dictionary-tooltip-active"), "true", "focus exit keeps a hovered card open");
    externalHostHover.engaged = false;
    externalHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    equal(externalCard.hasAttribute("data-dictionary-tooltip-active"), false, "the card closes when both are gone");

    // Keyboard routing stays live while focus is inside an open card, and a
    // card that is already placed stays ready when focus or hover moves
    // inside it.
    const inlineHover = engagement(tooltipHost);
    const cardLinks = externalCard.querySelectorAll(".card-link");
    const tab = (target, shiftKey = false) => {
        const event = new KeyboardEvent("keydown", { key: "Tab", shiftKey, bubbles: true, cancelable: true });
        target.dispatchEvent(event);
        return event.defaultPrevented;
    };
    externalHostHover.focused = true;
    externalHost.focus();
    advanceFrame();
    advanceFrame();
    const focusMeasure = tooltip.messages.at(-1);
    tooltip.send({ type: "placement", value: { id: focusMeasure.value.id, request: focusMeasure.value.request, left: 5, top: 7 } });
    await settle();
    equal(externalCard.getAttribute("data-jbotci-position-ready"), "true", "focus opens and places the card");
    equal(tab(externalHost), true, "Tab on the word is routed");
    equal(document.activeElement, cardLinks[0], "Tab on the word enters the card");
    externalHostHover.focused = false;
    externalCardHover.focused = true;
    const beforeInside = tooltip.messages.length;
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, beforeInside + 1, "focus inside the card measures it again");
    equal(externalCard.getAttribute("data-jbotci-position-ready"), "true", "focus inside a placed card keeps it ready");
    externalCard.firstElementChild.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    advanceFrame();
    equal(externalCard.getAttribute("data-jbotci-position-ready"), "true", "hover inside a placed card keeps it ready");
    externalCard.removeAttribute("data-jbotci-position-ready");
    equal(tab(cardLinks[0], true), true, "Shift+Tab in the card is routed while a placement is pending");
    equal(document.activeElement, externalHost, "Shift+Tab on the first card link returns to the word");
    externalCard.setAttribute("data-jbotci-position-ready", "true");
    cardLinks[1].focus();
    externalCard.removeAttribute("data-jbotci-position-ready");
    equal(tab(cardLinks[1]), true, "Tab in the card is routed while a placement is pending");
    equal(document.activeElement.className, "next-word", "Tab on the last card link moves to the next word");

    // Another card that takes over while focus is inside this card moves
    // focus back to this card's word, without opening this card again.
    externalCard.setAttribute("data-jbotci-position-ready", "true");
    cardLinks[0].focus();
    advanceFrame();
    advanceFrame();
    equal(isActiveCard(externalCard), true, "focus in the card keeps it open");
    inlineHover.engaged = true;
    tooltipHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    const beforeTakeover = tooltip.messages.length;
    advanceFrame();
    advanceFrame();
    equal(document.activeElement, externalHost, "takeover moves focus from the hidden card to its word");
    externalCardHover.focused = false;
    externalHostHover.focused = true;
    equal(isActiveCard(externalCard), false, "takeover closes the external card");
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, beforeTakeover + 1, "the focus move does not open the word's card");
    externalHostHover.focused = false;

    // The same holds for an inline card.
    const inlineCard = tooltipHost.querySelector(".rich-dictionary-tooltip");
    tooltip.send({ type: "placement", value: { id: tooltip.messages.at(-1).value.id, request: tooltip.messages.at(-1).value.request, left: 5, top: 7 } });
    await settle();
    inlineHover.focused = true;
    tooltipHost.querySelector(".inline-card-link").focus();
    advanceFrame();
    advanceFrame();
    inlineHover.engaged = false;
    externalHostHover.engaged = true;
    externalHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    const beforeInlineTakeover = tooltip.messages.length;
    advanceFrame();
    advanceFrame();
    equal(document.activeElement, tooltipHost, "takeover moves focus from a hidden inline card to its word");
    equal(isActiveCard(inlineCard), false, "takeover closes the inline card");
    advanceFrame();
    advanceFrame();
    equal(tooltip.messages.length, beforeInlineTakeover + 1, "the focus move does not open the inline card");
    externalHostHover.engaged = false;
    externalHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));

    // An inline card that the user leaves stops following scroll and resize.
    inlineHover.focused = false;
    tooltipHost.blur();
    inlineHover.engaged = true;
    tooltipHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    advanceFrame();
    tooltip.send({ type: "placement", value: { id: tooltip.messages.at(-1).value.id, request: tooltip.messages.at(-1).value.request, left: 5, top: 7 } });
    await settle();
    equal(isActiveCard(inlineCard), true, "hover opens the inline card");
    inlineHover.engaged = false;
    tooltipHost.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
    equal(isActiveCard(inlineCard), false, "leaving closes the inline card");
    const beforeInlineScroll = tooltip.messages.length;
    original.querySelector(".watched").dispatchEvent(new Event("scroll", { bubbles: true }));
    window.dispatchEvent(new Event("resize"));
    equal(tooltip.messages.length, beforeInlineScroll, "scroll and resize do not measure a closed inline card");

    // A scroll while the first placement is pending measures the open card
    // again, and the bridge discards the reply to the older measurement. The
    // test places cards the way the app does: below the word, `gap` pixels
    // under it.
    const style = document.createElement("style");
    style.textContent = `
        .probe-card { position: fixed; left: 0; top: 0; width: 200px; height: 40px; overflow: auto; }
        .probe-card:not([data-jbotci-position-ready]) { visibility: hidden; }
        .probe-card .probe-content { height: 200px; }
        .probe-host { display: inline-block; width: 60px; height: 20px; }`;
    document.head.append(style);
    const probe = document.createElement("div");
    probe.setAttribute("data-dictionary-tooltip-scope", "true");
    probe.innerHTML = `
        <a class="probe-before" href="#before">before</a>
        <span class="dictionary-tooltip-host probe-host probe-tall" tabindex="0"
          data-dictionary-tooltip-target="probe-tall-${2}" data-dictionary-tooltip-preference="below">tall</span>
        <span class="dictionary-tooltip-host probe-host probe-short" tabindex="0"
          data-dictionary-tooltip-target="probe-short-${2}" data-dictionary-tooltip-preference="below">short</span>
        <span class="dictionary-tooltip-host probe-host probe-inline" tabindex="0">inline<span
          class="rich-dictionary-tooltip probe-card"><div class="probe-content">inline gloss</div></span></span>
        <a class="probe-after" href="#after">after</a>
        <span id="probe-tall-2" class="bracket-dictionary-tooltip-external"><span
          class="rich-dictionary-tooltip probe-card"><div class="probe-content">tall gloss</div></span></span>
        <span id="probe-short-2" class="bracket-dictionary-tooltip-external"><span
          class="rich-dictionary-tooltip probe-card" style="height: auto">short gloss</span></span>`;
    original.querySelector("main").append(probe);
    const gap = 4;
    const placeBelow = (message) => tooltip.send({
        type: "placement",
        value: {
            id: message.value.id,
            request: message.value.request,
            left: message.value.host_rect.left,
            top: message.value.host_rect.bottom + gap,
        },
    });
    const hitsWord = (host) => {
        const rect = host.getBoundingClientRect();
        const hit = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
        return hit === host || host.contains(hit);
    };
    const openByFocus = (host, state) => {
        state.focused = true;
        host.focus();
        advanceFrame();
        advanceFrame();
        return tooltip.messages.at(-1);
    };
    for (const [name, move] of [
        ["scroll", (host) => {
            host.style.marginTop = "40px";
            original.querySelector(".watched").dispatchEvent(new Event("scroll", { bubbles: true }));
        }],
        ["resize", (host) => {
            host.style.marginTop = "80px";
            window.dispatchEvent(new Event("resize"));
        }],
    ]) {
        for (const selector of [".probe-tall", ".probe-inline"]) {
            const host = probe.querySelector(selector);
            const card = tooltipForProbe(host);
            const state = engagement(host);
            host.style.marginTop = "0px";
            const first = openByFocus(host, state);
            equal(isActiveCard(card), true, `${name} ${selector}: focus opens the card`);
            equal(card.hasAttribute("data-jbotci-position-ready"), false, `${name} ${selector}: the card waits for its placement`);
            const before = tooltip.messages.length;
            move(host);
            equal(tooltip.messages.length, before + 1, `${name} ${selector}: a move before the reply measures the open card again`);
            const second = tooltip.messages.at(-1);
            assert(second.value.host_rect.top > first.value.host_rect.top, `${name} ${selector}: the new measurement sees the moved word`);
            placeBelow(first);
            await settle();
            equal(card.hasAttribute("data-jbotci-position-ready"), false, `${name} ${selector}: the reply to the older measurement is discarded`);
            assert(hitsWord(host), `${name} ${selector}: the word takes the hit after the older reply`);
            placeBelow(second);
            await settle();
            equal(card.getAttribute("data-jbotci-position-ready"), "true", `${name} ${selector}: the latest reply places the card`);
            assert(hitsWord(host), `${name} ${selector}: the word takes the hit after the latest reply`);
            state.focused = false;
            host.blur();
            host.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
            equal(isActiveCard(card), false, `${name} ${selector}: leaving closes the card`);
        }
    }

    // An open card that overflows and has no focusable element becomes the
    // focus target of Tab. A card that fits gets no Tab stop.
    const tall = probe.querySelector(".probe-tall");
    const tallCard = tooltipForProbe(tall);
    tall.style.marginTop = "0px";
    const tallState = engagement(tall);
    placeBelow(openByFocus(tall, tallState));
    await settle();
    equal(tab(tall), true, "Tab on a word with an overflowing card is routed");
    equal(document.activeElement, tallCard, "Tab focuses the overflowing card");
    equal(tallCard.getAttribute("tabindex"), "-1", "the card is focusable but stays out of the Tab order");
    tallState.focused = false;
    engagement(tallCard).focused = true;
    equal(tab(tallCard, true), true, "Shift+Tab on the card is routed");
    equal(document.activeElement, tall, "Shift+Tab returns to the word");
    tallCard.focus();
    equal(tab(tallCard), true, "Tab on the card is routed");
    equal(document.activeElement.className.includes("probe-short"), true, "Tab on the card moves to the next word");
    engagement(tallCard).focused = false;
    const short = probe.querySelector(".probe-short");
    const shortState = engagement(short);
    placeBelow(openByFocus(short, shortState));
    await settle();
    equal(tooltipForProbe(short).getAttribute("data-jbotci-position-ready"), "true", "focus opens the short card");
    equal(tab(short), false, "Tab on a word with a card that fits keeps the default order");
    shortState.focused = false;
    short.blur();
    short.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const inline = probe.querySelector(".probe-inline");
    const inlineProbeCard = tooltipForProbe(inline);
    inline.style.marginTop = "0px";
    const inlineState = engagement(inline);
    placeBelow(openByFocus(inline, inlineState));
    await settle();
    equal(tab(inline), true, "Tab on a word with an overflowing inline card is routed");
    equal(document.activeElement, inlineProbeCard, "Tab focuses the overflowing inline card");
    equal(tab(inlineProbeCard, true), true, "Shift+Tab on the inline card is routed");
    equal(document.activeElement, inline, "Shift+Tab returns to the inline word");
    inlineState.focused = false;
    inline.blur();
    inline.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    probe.remove();
    style.remove();

    engagement(tooltipHost).engaged = true;
    const priorTooltip = tooltip.messages.length;
    tooltipHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    assert(frames.size > 0, "second tooltip frame is queued");
    const originalMessages = [layout, tooltip, page, filters].map((bridge) => bridge.messages.length);

    original.remove();
    const successor = mount(3);
    const newTooltip = start("shell-tooltip", 3, tooltipSource);
    const liveHost = successor.querySelector(".dictionary-tooltip-host");
    engagement(liveHost).engaged = true;
    liveHost.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    advanceFrame();
    advanceFrame();
    equal(newTooltip.messages.length, 1, "current mount measured the tooltip");
    const placement = {
        type: "placement",
        value: { id: newTooltip.messages[0].value.id, request: newTooltip.messages[0].value.request, left: 17, top: 23 },
    };
    tooltip.send(placement);
    tooltip.send({ type: "stop" });
    await tooltip.closed;
    equal(tooltip.messages.length, priorTooltip, "old second frame canceled");
    equal(liveHost.firstElementChild.style.left, "", "old placement ignored");
    const placed = new Promise((resolve) => {
        const observer = new MutationObserver(() => {
            observer.disconnect();
            resolve();
        });
        observer.observe(liveHost.firstElementChild, { attributes: true });
    });
    newTooltip.send(placement);
    await placed;
    equal(liveHost.firstElementChild.style.left, "17px", "current placement applied");

    for (const bridge of [layout, page, filters, newTooltip]) bridge.send({ type: "stop" });
    await Promise.all([layout, page, filters, newTooltip].map((bridge) => bridge.closed));
    const rapid = start("shell-tooltip", 3, tooltipSource);
    rapid.send({ type: "stop" });
    await rapid.closed;
    equal(rapid.messages.length, 0, "stop before first reply");

    const failed = start("shell-layout", 3, sources.shell, true);
    advanceFrame();
    await failed.closed;
    equal(transportErrors.length, 1, "transport failure surfaced");
    assert(transportErrors[0].includes("lost desktop transport"), "reported transport error");
    equal(viewRegistry().size, 0, "failed transport retired its bridge");

    settleFonts();
    await Promise.resolve();
    emitEvents(liveHost);
    advanceFrame();
    for (const [index, bridge] of [layout, tooltip, page, filters].entries()) {
        equal(bridge.messages.length, originalMessages[index], "old bridge delivery after disposal");
    }
    equal(viewRegistry().size, 0, "bridge count after disposal");
    equal(frames.size, 0, "frame count after disposal");
    equal(observers.size, 0, "observer count after disposal");
    equal(registrations.size, 0, "listener count after disposal");
    equal(exceptions.length, 0, "unexpected exceptions");
    window.webkit.messageHandlers.result.postMessage(JSON.stringify({ passed: true, growth }));
})().catch((error) => {
    window.webkit.messageHandlers.result.postMessage(JSON.stringify({ passed: false, error: String(error), stack: error.stack }));
});
