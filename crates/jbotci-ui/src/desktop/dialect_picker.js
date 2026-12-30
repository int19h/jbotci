({ root, listen, send }) => {
    listen(document, "focusin", (event) => {
        const target = event.target;
        const control = root.querySelector(".gentufa-dialect-control");
        if (target instanceof Element && control && !control.contains(target)) {
            send(null);
        }
    }, { capture: true });
}
