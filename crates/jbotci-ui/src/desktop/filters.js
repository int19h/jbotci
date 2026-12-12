({ root, listen, send }) => {
    const buttonSelector = ".dictionary-form > .dictionary-controls > .filters-button";
    const outside = (event) => {
        const target = event.target;
        const panel = root.querySelector("#vlacku-filter-panel");
        const button = root.querySelector(buttonSelector);
        if (!(target instanceof Node) || !(panel?.contains(target) || button?.contains(target))) {
            send(null);
        }
    };
    const key = (event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        event.preventDefault();
        root.querySelector(buttonSelector)?.focus();
        send(null);
    };
    listen(document, "pointerdown", outside, { capture: true });
    listen(document, "focusin", outside, { capture: true });
    listen(document, "keydown", key, { capture: true });
}
