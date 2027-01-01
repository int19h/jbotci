import assert from "node:assert/strict";
import test from "node:test";

function fakeDocument(nodes) {
  return {
    querySelector: () => null,
    getElementById: (id) => nodes.find((node) => node.id === id) ?? null,
    body: { classList: { add() {} }, append: (node) => nodes.push(node), prepend: (node) => nodes.push(node) },
    createElement: () => ({
      children: [], style: {}, setAttribute() {}, showPopover() {},
      append(...children) { this.children.push(...children); },
      remove() { nodes.splice(nodes.indexOf(this), 1); },
    }),
  };
}


for (const scenario of ["new", "same", "offline"]) {
  test(`worker import failure checks the server: ${scenario}`, async () => {
    const nodes = [];
    let requests = 0;
    globalThis.location = { href: "https://example.test/app/" };
    globalThis.JBOTCI_WEB_BOOTSTRAP = {
      appRootUrl: "https://example.test/app/",
      mainModuleUrl: "https://example.test/app/old.js",
    };
    globalThis.document = fakeDocument(nodes);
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
      postMessage() { queueMicrotask(() => this.onmessage({ data: { kind: "ready", ok: false, startupFailed: true, error: "load failed" } })); }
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
    assert.equal(requests, scenario === "new" ? 1 : 2);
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
    globalThis.document = fakeDocument([]);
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


for (const first of ["offline", "same", "bad-status", "unreadable"]) {
  test(`a later failure retries after ${first}`, async () => {
    let requests = 0;
    const nodes = [];
    globalThis.location = { href: "https://example.test/app/" };
    globalThis.JBOTCI_WEB_BOOTSTRAP = { appRootUrl: "https://example.test/app/", mainModuleUrl: "https://example.test/app/old.js" };
    globalThis.document = fakeDocument(nodes);
    globalThis.DOMParser = class {
      parseFromString(text) {
        return { querySelector: () => text === "unreadable" ? null : { getAttribute: () => text } };
      }
    };
    globalThis.fetch = async () => {
      requests++;
      if (requests === 1 && first === "offline") throw new Error("offline");
      if (requests === 1 && first === "bad-status") return { ok: false };
      return { ok: true, text: async () => requests === 1 ? (first === "same" ? "old.js" : "unreadable") : "new.js" };
    };
    globalThis.Worker = class {
      postMessage() { queueMicrotask(() => this.onmessage({ data: { kind: "ready", ok: false, startupFailed: true, error: "load failed" } })); }
      terminate() {}
    };
    const { createWorkerClient } = await import(`../assets/worker-client.js?retry=${first}`);
    const client = createWorkerClient({ label: "test", defaultWorkerUrl: () => new URL("https://example.test/worker.js"), minIdleWorkers: 0, warmMessage: () => ({}), requestMessage: () => ({}) });
    await assert.rejects(client.request("a", {}), /load failed/);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(nodes.length, 0);
    await assert.rejects(client.request("b", {}), /load failed/);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(requests, 2);
    assert.equal(nodes.length, 1);
    await assert.rejects(client.request("c", {}), /load failed/);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(requests, 2);
    assert.equal(nodes.length, 1);
    assert.equal(nodes[0].children.length, 2);
    assert.equal(nodes[0].children[1].textContent, "Close");
    nodes[0].children[1].onclick();
    assert.equal(nodes.length, 0);
    await assert.rejects(client.request("d", {}), /load failed/);
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(requests, 3);
    assert.equal(nodes.length, 1);
  });
}

test("simultaneous failures share one version check", async () => {
  let requests = 0;
  let finishFetch;
  const nodes = [];
  globalThis.location = { href: "https://example.test/app/" };
  globalThis.JBOTCI_WEB_BOOTSTRAP = { appRootUrl: "https://example.test/app/", mainModuleUrl: "https://example.test/app/old.js" };
  globalThis.document = fakeDocument(nodes);
  globalThis.DOMParser = class { parseFromString() { return { querySelector: () => ({ getAttribute: () => "new.js" }) }; } };
  globalThis.fetch = () => { requests++; return new Promise((resolve) => { finishFetch = resolve; }); };
  globalThis.Worker = class {
    postMessage() { queueMicrotask(() => this.onmessage({ data: { kind: "ready", ok: false, startupFailed: true, error: "load failed" } })); }
    terminate() {}
  };
  const { createWorkerClient } = await import("../assets/worker-client.js?concurrent");
  const client = createWorkerClient({ label: "test", defaultWorkerUrl: () => new URL("https://example.test/worker.js"), minIdleWorkers: 0, warmMessage: () => ({}), requestMessage: () => ({}) });
  const attempts = [client.request("a", {}), client.request("b", {})];
  await Promise.all(attempts.map((attempt) => assert.rejects(attempt, /load failed/)));
  assert.equal(requests, 1);
  finishFetch({ ok: true, text: async () => "shell" });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(nodes.length, 1);
});


test("a modal suppresses the notice until a later failure", async () => {
  const nodes = [];
  let modal = true;
  let requests = 0;
  globalThis.location = { href: "https://example.test/app/" };
  globalThis.JBOTCI_WEB_BOOTSTRAP = { appRootUrl: "https://example.test/app/", mainModuleUrl: "https://example.test/app/old.js" };
  globalThis.document = fakeDocument(nodes);
  globalThis.document.querySelector = (selector) => selector === "dialog:modal" && modal ? {} : null;
  globalThis.DOMParser = class { parseFromString() { return { querySelector: () => ({ getAttribute: () => "new.js" }) }; } };
  globalThis.fetch = async () => { requests++; return { ok: true, text: async () => "shell" }; };
  globalThis.Worker = class {
    postMessage() { queueMicrotask(() => this.onmessage({ data: { kind: "ready", ok: false, startupFailed: true, error: "load failed" } })); }
    terminate() {}
  };
  const { createWorkerClient } = await import("../assets/worker-client.js?modal");
  const client = createWorkerClient({ label: "test", defaultWorkerUrl: () => new URL("https://example.test/worker.js"), minIdleWorkers: 0, warmMessage: () => ({}), requestMessage: () => ({}) });
  await assert.rejects(client.request("a", {}), /load failed/);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(nodes.length, 0);
  modal = false;
  await assert.rejects(client.request("b", {}), /load failed/);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(requests, 2);
  assert.equal(nodes.length, 1);
});
