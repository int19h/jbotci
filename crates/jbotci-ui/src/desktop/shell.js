({ root, active, listen, frame, send, watch, afterFonts }) => {
    listen(window, "keydown", (event) => {
        if ((event.ctrlKey || event.metaKey) && !event.altKey && String(event.key || "").toLowerCase() === "f") {
            event.preventDefault();
            const input = root.querySelector("#app-page-find-input");
            if (input) {
                input.focus();
                input.select?.();
            }
        }
    }, { capture: true });

    const sendLayout = () => send("layout");
    const scheduleLayout = () => frame(sendLayout);
    let referenceOverlayScheduled = false;
    const arrowsShowing = () =>
        root.querySelector(".parse-page .arrow-overlay path.arrow-path") !== null;
    const scheduleReferenceOverlay = () => {
        if (!active() || !arrowsShowing() || referenceOverlayScheduled) return;
        referenceOverlayScheduled = true;
        frame(() => {
            referenceOverlayScheduled = false;
            send("reference-overlay");
        });
    };
    listen(document, "scroll", scheduleReferenceOverlay, { capture: true });

    if (window.ResizeObserver) {
        const referenceObserver = watch(new ResizeObserver(scheduleReferenceOverlay));
        const observedReferenceBoxes = new Set();
        const observeReferenceBoxes = () => {
            if (!active()) return;
            const elements = new Set(root.querySelectorAll(
                "main.spa-main, .parse-page .page-container, .blocks-grid, table.parse-table",
            ));
            for (const element of observedReferenceBoxes) {
                if (!elements.has(element)) {
                    observedReferenceBoxes.delete(element);
                    referenceObserver.unobserve(element);
                }
            }
            for (const element of elements) {
                if (!observedReferenceBoxes.has(element)) {
                    observedReferenceBoxes.add(element);
                    referenceObserver.observe(element);
                }
            }
        };
        observeReferenceBoxes();
        watch(new MutationObserver(observeReferenceBoxes)).observe(root, {
            childList: true,
            subtree: true,
        });
    }
    if (window.visualViewport) {
        listen(window.visualViewport, "resize", scheduleReferenceOverlay);
        listen(window.visualViewport, "scroll", scheduleReferenceOverlay);
    }
    if (document.fonts?.addEventListener) {
        listen(document.fonts, "loadingdone", scheduleReferenceOverlay);
    }
    listen(window, "resize", scheduleLayout);
    listen(window, "load", sendLayout);
    for (const link of document.querySelectorAll('link[rel~="stylesheet"]')) {
        listen(link, "load", scheduleLayout, { once: true });
    }
    afterFonts(sendLayout);
    scheduleLayout();
}
