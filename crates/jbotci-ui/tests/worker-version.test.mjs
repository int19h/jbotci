import assert from "node:assert/strict";
import test from "node:test";

for (const scenario of ["new", "same", "offline"]) {
  test(`worker import failure checks the server: ${scenario}`, async () => {
    const nodes = [];
    let requests = 0;
    globalThis.location = { href: "https://example.test/app/" };
    globalThis.JBOTCI_WEB_BOOTSTRAP = {
      appRootUrl: "https://example.test/app/",
      mainModuleUrl: "https://example.test/app/old.js",
    };
    globalThis.document = {
      body: { prepend: (node) => nodes.push(node) },
      createElement: () => ({ style: {}, setAttribute() {}, append() {} }),
    };
    globalThis.DOMParser = class {
      parseFromString() {
        return { querySelector: () => ({ getAttribute: () => scenario === "new" ? "new.js" : "old.js" }) };
      }
    };
    globalThis.fetch = async (url, options) => {
      requests++;
      assert.equal(url.href, "https://example.test/app/gentufa");
      assert.equal(options.cache, "no-store");
      if (scenario === "offline") throw new Error("offline");
      return { ok: true, text: async () => "shell" };
    };
    globalThis.Worker = class {
      postMessage() { queueMicrotask(() => this.onmessage({ data: { kind: "ready", ok: false, moduleImportFailed: true, error: "load failed" } })); }
      terminate() {}
    };
    const { createWorkerClient } = await import(`../assets/worker-client.js?${scenario}`);
    const client = createWorkerClient({
      label: "test", defaultWorkerUrl: () => new URL("https://example.test/worker.js"),
      minIdleWorkers: 0, warmMessage: () => ({}), requestMessage: () => ({}),
    });
    await assert.rejects(client.request("a", {}), /load failed/);
    await new Promise((resolve) => setImmediate(resolve));
    await assert.rejects(client.request("b", {}), /load failed/);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(requests, 1);
    assert.equal(nodes.length, scenario === "new" ? 1 : 0);
  });
}

for (const started of [false, true]) {
  test(`worker error ${started ? "after" : "before"} the first message`, async () => {
    let requests = 0;
    globalThis.location = { href: "https://example.test/app/" };
    globalThis.JBOTCI_WEB_BOOTSTRAP = {
      appRootUrl: "https://example.test/app/",
      mainModuleUrl: "https://example.test/app/old.js",
    };
    globalThis.fetch = async () => { requests++; throw new Error("offline"); };
    globalThis.Worker = class {
      postMessage(message) {
        if (message.kind === "warm") {
          queueMicrotask(() => {
            if (started) this.onmessage({ data: { kind: "ready", ok: true } });
            this.onerror({ message: "worker failed" });
          });
        }
      }
      terminate() {}
    };
    const { createWorkerClient } = await import(`../assets/worker-client.js?started=${started}`);
    const client = createWorkerClient({
      label: "test", defaultWorkerUrl: () => new URL("https://example.test/worker.js"),
      minIdleWorkers: 0, warmMessage: () => ({ kind: "warm" }), requestMessage: () => ({}),
    });
    await assert.rejects(client.request("a", {}), /worker failed/);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(requests, started ? 0 : 1);
  });
}
