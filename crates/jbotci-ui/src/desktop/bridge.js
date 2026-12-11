async function runBridge(name, mountId, install) {
    const root = document.querySelector(`[data-jbotci-mount="${mountId}"]`);
    if (!root?.isConnected) {
        dioxus.send({ type: "failed", value: "The bridge root is absent" });
        return;
    }

    const key = Symbol.for("jbotci.domBridges");
    const bridges = window[key] ??= new Map();
    bridges.get(name)?.();
    const listeners = new AbortController();
    const frames = new Set();
    const observers = [];
    let wakeStop;

    function dispose() {
        listeners.abort();
        for (const id of frames) window.cancelAnimationFrame(id);
        frames.clear();
        for (const observer of observers) observer.disconnect();
        observers.length = 0;
        if (bridges.get(name) === dispose) bridges.delete(name);
        wakeStop?.({ type: "stop" });
    }

    const active = () => !listeners.signal.aborted && root.isConnected;
    const listen = (target, event, handler, options) => {
        target.addEventListener(event, (...args) => {
            if (active()) handler(...args);
        }, { ...options, signal: listeners.signal });
    };
    const frame = (body) => {
        const id = window.requestAnimationFrame(() => {
            frames.delete(id);
            if (active()) body();
        });
        frames.add(id);
    };
    const post = (message) => {
        try {
            dioxus.send(message);
        } catch (error) {
            console.error(`Desktop DOM bridge ${name}: ${error}`);
            dispose();
        }
    };
    const send = (value) => {
        if (active()) post({ type: "event", value });
    };
    const watch = (observer) => {
        observers.push(observer);
        return observer;
    };
    const afterFonts = (body) => {
        const ready = document.fonts?.ready;
        if (!ready) return;
        const target = new EventTarget();
        listen(target, "settled", body, { once: true });
        const settle = target.dispatchEvent.bind(target, new Event("settled"));
        ready.then(settle, settle);
    };

    bridges.set(name, dispose);
    try {
        const onCommand = install({ root, active, listen, frame, send, watch, afterFonts });
        while (!listeners.signal.aborted) {
            const command = await new Promise((resolve, reject) => {
                wakeStop = resolve;
                dioxus.recv().then(resolve, reject);
            });
            wakeStop = undefined;
            if (command.type === "stop") break;
            if (active()) onCommand?.(command);
        }
    } catch (error) {
        post({ type: "failed", value: String(error) });
    } finally {
        dispose();
    }
}
