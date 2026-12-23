let nextTooltipId = 1;
// Every measurement gets a new request number, and the card keeps the number
// of its latest one. A reply to an older measurement carries coordinates that
// a later scroll, resize or anchor change made wrong, so it is discarded.
let nextPlacementRequest = 1;
const hostSelector = ".dictionary-tooltip-host, .reference-tooltip-host";
const stylesReady = () => {
    const shellStyle = window.getComputedStyle(root);
    return String(shellStyle.getPropertyValue("--topbar-bg") || "").trim().length > 0;
};
const tooltipForHost = (host) => {
    const target = host.dataset.dictionaryTooltipTarget;
    if (target) {
        const external = document.getElementById(target);
        return external ? external.querySelector(".rich-dictionary-tooltip") : null;
    }
    if (host.classList.contains("reference-tooltip-host")) {
        return host.hasAttribute("data-reference-tooltip-anchor")
            ? root.querySelector("#reference-tooltip-overlay") : null;
    }
    for (const child of Array.from(host.children)) {
        if (
            child.classList &&
            (child.classList.contains("rich-reference-tooltip-stack") ||
                child.classList.contains("rich-dictionary-tooltip"))
        ) {
            return child;
        }
    }
    return host.querySelector(".rich-reference-tooltip-stack, .rich-dictionary-tooltip");
};
const hostForTarget = (target) => {
    const element = target instanceof Element ? target : target && target.parentElement;
    if (!element) return null;
    const host = element.closest(hostSelector);
    if (host && root.contains(host)) return host;
    const external = element.closest(".bracket-dictionary-tooltip-external");
    if (!external) return null;
    return Array.from(root.querySelectorAll("[data-dictionary-tooltip-target]")).find(
        (host) => host.dataset.dictionaryTooltipTarget === external.id,
    ) || null;
};
const rectFor = (element) => {
    const rect = element.getBoundingClientRect();
    return {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
};
const rectTop = (selector) => {
    const element = root.querySelector(selector);
    return element ? element.getBoundingClientRect().top : 0;
};
const rectBottom = (selector) => {
    const element = root.querySelector(selector);
    return element ? element.getBoundingClientRect().bottom : 0;
};
const visibleViewportTop = () => Math.max(
    0,
    rectBottom(".app-topbar"),
    rectTop("[data-app-scroll='main']"),
);
const isActive = (tooltip) => tooltip.getAttribute("data-dictionary-tooltip-active") === "true";
const isLabelClickCard = (tooltip) =>
    tooltip.closest("[data-reference-tooltip-mode='label-click']") !== null;
const focusableSelector = "a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";
// The element of a host that takes focus for its word: the host itself or
// its first focusable element outside the card.
const triggerOf = (host, tooltip) => host.matches(focusableSelector)
    ? host
    : Array.from(host.querySelectorAll(focusableSelector)).find((element) => !tooltip.contains(element)) || null;
// True while `hideInactiveTooltip` moves focus back to a word. That focus
// change must not open the word's card again.
let restoringFocus = false;
const hideInactiveTooltip = (host) => {
    const tooltip = tooltipForHost(host);
    if (!tooltip) {
        return;
    }
    if (tooltip.closest("[data-reference-tooltip-mode='label-click']")) {
        return;
    }
    // A hidden element cannot keep focus, so the browser would move focus to
    // the body and Tab would leave the output order. Focus goes back to the
    // card's word first.
    if (tooltip.contains(document.activeElement)) {
        const trigger = triggerOf(host, tooltip);
        if (trigger) {
            restoringFocus = true;
            try {
                trigger.focus({ preventScroll: true });
            } finally {
                restoringFocus = false;
            }
        }
    }
    tooltip.removeAttribute("data-dictionary-tooltip-active");
    tooltip.removeAttribute("data-jbotci-position-ready");
    tooltip.style.setProperty("visibility", "hidden");
    tooltip.style.setProperty("pointer-events", "none");
    tooltip.style.setProperty("transition", "none");
    tooltip.style.removeProperty("transform");
};
const activateHost = (activeHost) => {
    for (const host of Array.from(root.querySelectorAll(hostSelector))) {
        const tooltip = tooltipForHost(host);
        if (!tooltip) {
            continue;
        }
        if (host === activeHost) {
            // A card that is already open and placed stays ready while the
            // app places it again, so it does not flicker and Tab keeps
            // working. The shared click-opened reference card changes its
            // anchor, so it always waits for a new placement.
            const keepReady = isActive(tooltip) && !isLabelClickCard(tooltip) &&
                tooltip.hasAttribute("data-jbotci-position-ready");
            tooltip.setAttribute("data-dictionary-tooltip-active", "true");
            if (!keepReady) tooltip.removeAttribute("data-jbotci-position-ready");
            tooltip.style.removeProperty("visibility");
            tooltip.style.removeProperty("pointer-events");
            tooltip.style.removeProperty("transform");
            tooltip.style.removeProperty("transition");
        } else {
            hideInactiveTooltip(host);
        }
    }
};
const hostForId = (id) => Array.from(root.querySelectorAll(hostSelector)).find(
    (host) => host.dataset.jbotciTooltipId === String(id),
);
// Hover and focus open a card two frames after the event, so the pointer or
// the focus can leave the word before the card opens. A card that follows
// hover or focus therefore opens only while its word or the card itself still
// has hover or focus. The click-opened reference card follows the app state,
// not hover, so it needs no such check.
const engagedSelector = ":hover, :focus-within";
const stillEngaged = (host, tooltip) =>
    isLabelClickCard(tooltip) ||
    host.matches(engagedSelector) ||
    tooltip.matches(engagedSelector);
// Measure an open card and ask the app for its place. This never opens a
// card. Every card, a single card or a stack, gets the larger of the spaces
// above and below its host as its height limit, and its content scrolls when
// it needs more. A card within this limit fits on one side, so its place never
// covers the host word and takes its clicks.
const measureHost = (host, tooltip) => {
    if (!stylesReady()) {
        return;
    }
    if (!host.dataset.jbotciTooltipId) {
        host.dataset.jbotciTooltipId = String(nextTooltipId++);
    }
    const referenceStack = tooltip.classList.contains("rich-reference-tooltip-stack");
    const fullHeight = Math.max(1, Number(window.innerHeight || 1) - visibleViewportTop() - 2 * tooltipViewportMargin);
    const hostRect = host.getBoundingClientRect();
    const gap = tooltipHostGap;
    const above = Math.min(fullHeight, Math.max(0, hostRect.top - gap - visibleViewportTop() - tooltipViewportMargin));
    const below = Math.min(fullHeight, Math.max(0, Number(window.innerHeight || 1) - tooltipViewportMargin - hostRect.bottom - gap));
    const heightLimit = Math.max(1, above, below);
    tooltip.style.setProperty("--dictionary-tooltip-max-height", `${heightLimit}px`);
    if (referenceStack) {
        tooltip.style.overflow = tooltip.scrollHeight > tooltip.clientHeight || tooltip.scrollWidth > tooltip.clientWidth
            ? "auto" : "visible";
    }
    const tooltipRect = tooltip.getBoundingClientRect();
    const request = nextPlacementRequest++;
    tooltip.dataset.jbotciPlacementRequest = String(request);
    send({
        id: host.dataset.jbotciTooltipId,
        request,
        host_rect: rectFor(host),
        tooltip_size: {
            width: tooltipRect.width,
            height: tooltipRect.height,
        },
        viewport: {
            top: visibleViewportTop(),
            width: Number(window.innerWidth || 1),
            height: Number(window.innerHeight || 1),
        },
        vertical_preference: host.dataset.dictionaryTooltipPreference === "below" ? "below" : "above",
    });
};
// Open the card of the host that a pointer, focus or click event reached,
// two frames after the event, while the user still engages the host or card.
const activateFromEvent = (target) => {
    if (!stylesReady()) {
        return;
    }
    const host = hostForTarget(target);
    const tooltip = host && tooltipForHost(host);
    if (!tooltip || !stillEngaged(host, tooltip)) {
        return;
    }
    activateHost(host);
    measureHost(host, tooltip);
};
// A card stays open while focus or hover stays on its word or on the card. A
// leaving event closes it only when the other kind of engagement is also
// gone. Another card that opens closes it through `activateHost`. An inline
// card shows through CSS, but it also loses its active state here, so scroll
// and resize stop moving it. The click-opened reference card follows the app
// state.
const scheduleDeactivate = (event) => {
    const host = hostForTarget(event.target);
    if (!host) return;
    const tooltip = tooltipForHost(host);
    if (!tooltip || isLabelClickCard(tooltip)) return;
    const related = event.relatedTarget;
    if (related instanceof Node && (host.contains(related) || tooltip.contains(related))) return;
    const remaining = event.type === "focusout" ? ":hover" : ":focus-within";
    if (host.matches(remaining) || tooltip.matches(remaining)) return;
    tooltip.removeAttribute("data-dictionary-tooltip-active");
};
const scheduleMeasure = (event) => {
    // While a mouse button is down, the user drags a text selection. A card
    // that opened under the pointer would enter the selection and the copied
    // text.
    if (event.type === "mouseover" && event.buttons !== 0) return;
    if (event.type === "focusin" && restoringFocus) return;
    const target = event.target;
    const host = target instanceof Element ? target.closest(".reference-tooltip-host") : null;
    if (host && root.contains(host) && event.type === "click") {
        for (const anchor of root.querySelectorAll("[data-reference-tooltip-anchor]")) {
            anchor.removeAttribute("data-reference-tooltip-anchor");
        }
        host.setAttribute("data-reference-tooltip-anchor", "true");
    }
    frame(() => frame(() => activateFromEvent(target)));
};
// The elements of a card that Tab reaches: its focusable elements, or the
// card itself when its content overflows and it has none. A card that scrolls
// must be a focus target, because otherwise the keyboard cannot scroll it to
// its clipped content. A card that fits and has no focusable element gets no
// Tab stop.
const cardFocusTargets = (tooltip) => {
    const inside = Array.from(tooltip.querySelectorAll(focusableSelector));
    if (inside.length > 0) return inside;
    return tooltip.scrollHeight > tooltip.clientHeight || tooltip.scrollWidth > tooltip.clientWidth
        ? [tooltip] : [];
};
// The words of a text output and their external cards are in separate
// regions, so the document order of Tab does not lead from a word into its
// card. Tab on a word with an open card moves into the card. Tab on the
// last focus target of the card moves to the next focusable element of the
// output after the word, and Shift+Tab on the first one moves back to the
// word. An inline card is inside its word, so the document order already
// works for its focusable elements. It needs the routing only when the card
// itself is the focus target, because the card is not in the Tab order. Other
// keys and other positions keep the default order.
const moveFocusBetweenWordAndCard = (event) => {
    if (event.key !== "Tab" || event.altKey || event.ctrlKey || event.metaKey) return;
    const target = event.target instanceof Element ? event.target : null;
    const host = target && hostForTarget(target);
    if (!host) return;
    const tooltip = tooltipForHost(host);
    if (!tooltip || isLabelClickCard(tooltip)) return;
    const onWord = host.contains(target) && !tooltip.contains(target);
    // From the word, Tab enters only a card that shows. Focus inside a card
    // means that the card shows, so routing out of it never waits for a
    // placement.
    if (onWord && (!isActive(tooltip) || !tooltip.hasAttribute("data-jbotci-position-ready"))) return;
    const inCard = cardFocusTargets(tooltip);
    if (inCard.length === 0) return;
    const external = Boolean(host.dataset.dictionaryTooltipTarget);
    const cardIsTarget = inCard[0] === tooltip;
    if (!external && !cardIsTarget) return;
    let next = null;
    if (onWord) {
        if (!event.shiftKey) next = inCard[0];
    } else if (event.shiftKey) {
        if (target === inCard[0]) next = triggerOf(host, tooltip);
    } else if (external && target === inCard[inCard.length - 1]) {
        const scope = host.closest("[data-dictionary-tooltip-scope]");
        next = scope && Array.from(scope.querySelectorAll(focusableSelector)).find(
            (element) => !host.contains(element) &&
                (host.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0,
        );
    }
    if (next) {
        event.preventDefault();
        // The card takes focus only through this routing, so it stays out of
        // the Tab order.
        if (next === tooltip) tooltip.setAttribute("tabindex", "-1");
        next.focus();
    }
};
listen(document, "mouseover", scheduleMeasure, { capture: true });
listen(document, "mouseout", scheduleDeactivate, { capture: true });
listen(document, "focusin", scheduleMeasure, { capture: true });
listen(document, "focusout", scheduleDeactivate, { capture: true });
listen(document, "click", scheduleMeasure, { capture: true });
listen(document, "keydown", moveFocusBetweenWordAndCard);
// Scroll and resize only move cards that are open. They never open a card.
// An open card whose first placement is still pending is measured again too,
// because the pending reply holds the coordinates from before the move.
const measureActiveHosts = () => {
    for (const host of Array.from(root.querySelectorAll(hostSelector))) {
        const tooltip = tooltipForHost(host);
        if (tooltip && isActive(tooltip)) {
            measureHost(host, tooltip);
        }
    }
};
// The app places the click-opened reference card when its state changes.
listen(document, "jbotci-position-reference-tooltip", () => {
    const host = root.querySelector("[data-reference-tooltip-anchor]");
    if (host) {
        frame(() => {
            const tooltip = tooltipForHost(host);
            if (tooltip && stylesReady()) {
                activateHost(host);
                measureHost(host, tooltip);
            }
        });
    }
});
listen(window, "resize", measureActiveHosts);
listen(document, "scroll", measureActiveHosts, { capture: true });
return (command) => {
    if (command.type !== "placement") return;
    const placement = command.value;
    const host = hostForId(placement.id);
    const tooltip = host && tooltipForHost(host);
    // A reply can arrive after the user left the card. It must not make the
    // closed card eligible to show again.
    if (!tooltip || !isActive(tooltip)) return;
    if (tooltip.dataset.jbotciPlacementRequest !== String(placement.request)) return;
    const left = `${Number(placement.left).toFixed(2)}px`;
    const top = `${Number(placement.top).toFixed(2)}px`;
    tooltip.style.setProperty("--dictionary-tooltip-left", left);
    tooltip.style.setProperty("--dictionary-tooltip-top", top);
    tooltip.style.setProperty("left", left);
    tooltip.style.setProperty("top", top);
    tooltip.setAttribute("data-jbotci-position-ready", "true");
};
