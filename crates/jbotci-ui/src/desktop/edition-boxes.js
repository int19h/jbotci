function editionBoxes(root) {
    const row = root.querySelector(".cll-toc-head .cll-edition");
    return [row, row?.querySelector(":scope > .cll-edition-fit-probe")];
}

function measureEdition(row, probe) {
    if (!row || !probe) return null;
    const style = window.getComputedStyle(row);
    const inset = ["paddingLeft", "paddingRight", "borderLeftWidth", "borderRightWidth"]
        .reduce((sum, property) => {
            const value = Number.parseFloat(style[property]);
            return sum + (Number.isFinite(value) && value >= 0 ? value : 0);
        }, 0);
    const available_width = row.getBoundingClientRect().width - inset;
    const required_width = probe.getBoundingClientRect().width;
    return available_width > 0 && required_width > 0 ? { available_width, required_width } : null;
}
