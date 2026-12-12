function observePageBoxes({ root, active, watch, send }, boxes, update = () => {}) {
    if (!window.ResizeObserver) return;
    let observed = [];
    const resize = watch(new ResizeObserver(() => {
        if (!active() || observed.length === 0) return;
        update(...observed);
        send(null);
    }));
    const bind = () => {
        if (!active()) return;
        const next = boxes(root);
        if (next.length === observed.length && next.every((element, index) => element === observed[index])) return;
        resize.disconnect();
        observed = next.every(Boolean) ? next : [];
        for (const element of observed) resize.observe(element);
    };
    bind();
    watch(new MutationObserver(bind)).observe(root, { childList: true, subtree: true });
}
