let nextTooltipId = 1;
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
const hideInactiveTooltip = (host) => {
    const tooltip = tooltipForHost(host);
    if (!tooltip) {
        return;
    }
    if (tooltip.closest("[data-reference-tooltip-mode='label-click']")) {
        return;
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
            tooltip.setAttribute("data-dictionary-tooltip-active", "true");
            tooltip.removeAttribute("data-jbotci-position-ready");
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
    tooltip.closest("[data-reference-tooltip-mode='label-click']") !== null ||
    host.matches(engagedSelector) ||
    tooltip.matches(engagedSelector);
// `confirmEngaged` is true for a delayed activation from a pointer, focus or
// click event. It is false when an open card only moves to follow scrolling,
// resizing or a new app state.
const measureHost = (target, confirmEngaged) => {
    if (!stylesReady()) {
        return;
    }
    const host = hostForTarget(target);
    if (!host) {
        return;
    }
    if (!host.dataset.jbotciTooltipId) {
        host.dataset.jbotciTooltipId = String(nextTooltipId++);
    }
    const tooltip = tooltipForHost(host);
    if (!tooltip) {
        return;
    }
    if (confirmEngaged && !stillEngaged(host, tooltip)) {
        return;
    }
    activateHost(host);
    const referenceStack = tooltip.classList.contains("rich-reference-tooltip-stack");
    const fullHeight = Math.max(1, Number(window.innerHeight || 1) - visibleViewportTop() - 2 * tooltipViewportMargin);
    const hostRect = host.getBoundingClientRect();
    const gap = tooltipHostGap;
    const above = Math.min(fullHeight, Math.max(0, hostRect.top - gap - visibleViewportTop() - tooltipViewportMargin));
    const below = Math.min(fullHeight, Math.max(0, Number(window.innerHeight || 1) - tooltipViewportMargin - hostRect.bottom - gap));
    const constrainedStack = referenceStack || tooltip.classList.contains("dictionary-tooltip-stack");
    const heightLimit = constrainedStack ? Math.max(1, above, below) : fullHeight;
    tooltip.style.setProperty("--dictionary-tooltip-max-height", `${heightLimit}px`);
    if (referenceStack) {
        tooltip.style.overflow = tooltip.scrollHeight > tooltip.clientHeight || tooltip.scrollWidth > tooltip.clientWidth
            ? "auto" : "visible";
    }
    const tooltipRect = tooltip.getBoundingClientRect();
    send({
        id: host.dataset.jbotciTooltipId,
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
const scheduleDeactivate = (event) => {
    const host = hostForTarget(event.target);
    if (!host || !host.dataset.dictionaryTooltipTarget) return;
    const tooltip = tooltipForHost(host);
    if (!tooltip) return;
    const related = event.relatedTarget;
    if (related instanceof Node && (host.contains(related) || tooltip.contains(related))) return;
    tooltip.removeAttribute("data-dictionary-tooltip-active");
};
const scheduleMeasure = (event) => {
    // While a mouse button is down, the user drags a text selection. A card
    // that opened under the pointer would enter the selection and the copied
    // text.
    if (event.type === "mouseover" && event.buttons !== 0) return;
    const target = event.target;
    const host = target instanceof Element ? target.closest(".reference-tooltip-host") : null;
    if (host && root.contains(host) && event.type === "click") {
        for (const anchor of root.querySelectorAll("[data-reference-tooltip-anchor]")) {
            anchor.removeAttribute("data-reference-tooltip-anchor");
        }
        host.setAttribute("data-reference-tooltip-anchor", "true");
    }
    frame(() => frame(() => measureHost(target, true)));
};
listen(document, "mouseover", scheduleMeasure, { capture: true });
listen(document, "mouseout", scheduleDeactivate, { capture: true });
listen(document, "focusin", scheduleMeasure, { capture: true });
listen(document, "focusout", scheduleDeactivate, { capture: true });
listen(document, "click", scheduleMeasure, { capture: true });
const measureActiveHosts = () => {
    const targets = root.querySelectorAll(`${hostSelector}, .bracket-dictionary-tooltip-external > .rich-dictionary-tooltip[data-dictionary-tooltip-active='true']`);
    for (const target of targets) {
        const host = hostForTarget(target);
        const tooltip = host && tooltipForHost(host);
        if (tooltip && tooltip.hasAttribute("data-jbotci-position-ready")) {
            measureHost(host, false);
        }
    }
};
listen(document, "jbotci-position-reference-tooltip", () => {
    const host = root.querySelector("[data-reference-tooltip-anchor]");
    if (host) {
        frame(() => measureHost(host, false));
    }
});
listen(window, "resize", measureActiveHosts);
listen(document, "scroll", measureActiveHosts, { capture: true });
return (command) => {
    if (command.type !== "placement") return;
    const placement = command.value;
    const host = hostForId(placement.id);
    const tooltip = host && tooltipForHost(host);
    if (!tooltip) return;
    const left = `${Number(placement.left).toFixed(2)}px`;
    const top = `${Number(placement.top).toFixed(2)}px`;
    tooltip.style.setProperty("--dictionary-tooltip-left", left);
    tooltip.style.setProperty("--dictionary-tooltip-top", top);
    tooltip.style.setProperty("left", left);
    tooltip.style.setProperty("top", top);
    tooltip.setAttribute("data-jbotci-position-ready", "true");
};
