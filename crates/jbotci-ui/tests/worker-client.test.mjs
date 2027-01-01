// Regression tests for worker disposal after a fatal compute failure.
//
// A throw out of `jbotciComputeHandle` is a Wasm trap, a Rust panic or a host
// call-stack overflow. Ordinary gentufa failures never reach that path: they
// come back as a successful JSON response carrying `result.status == "error"`.
// Nothing restores the Wasm instance after such a throw, so the worker reports
// it as fatal and the client retires that worker instead of returning it to the
// idle pool. Both workers use an explicit flag so that ordinary errors leave
// the worker available.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { fixture } from "./embedding-model-fixture.mjs";

globalThis.location = { href: "https://example.invalid/app/" };
globalThis.JBOTCI_WEB_BOOTSTRAP = {
  mainModuleUrl: "https://example.invalid/app/wasm/jbotci-app.js",
};

const spawned = [];

class FakeWorker {
  constructor(url) {
    this.url = url;
    this.posted = [];
    this.terminated = false;
    this.openRequestId = null;
    this.onmessage = null;
    this.onerror = null;
    this.onmessageerror = null;
    spawned.push(this);
  }

  postMessage(message) {
    this.posted.push(message);
    if (message.kind === "warm") {
      // Report readiness asynchronously so tests do not depend on worker timing.
      queueMicrotask(() => this.emit({ kind: "ready", ok: true }));
    } else {
      this.openRequestId = message.id;
    }
  }

  terminate() {
    this.terminated = true;
  }

  emit(data) {
    if (this.terminated) {
      throw new Error("a terminated worker must not deliver further messages");
    }
    if (data.id !== undefined && data.id === this.openRequestId) {
      this.openRequestId = null;
    }
    this.onmessage?.({ data });
  }
}

globalThis.Worker = FakeWorker;

const { createWorkerClient } = await import("../assets/worker-client.js");

function newClient(label) {
  spawned.length = 0;
  return createWorkerClient({
    label,
    defaultWorkerUrl: () => new URL("https://example.invalid/app/worker.js"),
    minIdleWorkers: 0,
    maxIdleWorkers: 3,
    warmMessage: (context) => ({ kind: "warm", mainModuleUrl: context.mainModuleUrl }),
    requestMessage: ({ id, payload }) => ({ id, payload }),
  });
}

/// Yields until the fake worker pool has settled the warm handshake and the
/// client has posted the pending request.
async function settle() {
  for (let turn = 0; turn < 20; turn += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
}

/// Every live worker holding a request message it has not yet answered, in the
/// order the workers were created.
async function workersWithOpenRequests() {
  await settle();
  return spawned.filter((entry) => !entry.terminated && entry.openRequestId !== null);
}

/// The single live worker holding an unanswered request.
async function workerWithOpenRequest() {
  const workers = await workersWithOpenRequests();
  assert.equal(workers.length, 1, "exactly one worker is holding a request");
  return workers[0];
}

function requestIdOf(worker) {
  assert.notEqual(worker.openRequestId, null, "the worker has an unanswered request");
  return worker.openRequestId;
}

test("a fatal compute failure retires its worker and the next request gets a fresh one", async () => {
  const client = newClient("compute");

  const first = client.request("gentufa", "request-1");
  const firstWorker = await workerWithOpenRequest();
  const firstId = requestIdOf(firstWorker);
  firstWorker.emit({
    id: firstId,
    ok: false,
    fatal: true,
    error: "Maximum call stack size exceeded",
  });

  await assert.rejects(first, /Maximum call stack size exceeded/);
  assert.equal(firstWorker.terminated, true, "the trapped worker is terminated");

  const second = client.request("gentufa", "request-2");
  const secondWorker = await workerWithOpenRequest();
  assert.notEqual(secondWorker, firstWorker, "the next request uses a different worker");
  assert.equal(secondWorker.terminated, false);
  secondWorker.emit({ id: requestIdOf(secondWorker), ok: true, value: "response-2" });
  assert.equal(await second, "response-2");
});

test("a fatal failure rejects its request exactly once and never replays it", async () => {
  const client = newClient("compute");

  const pending = client.request("gentufa", "request-1");
  const worker = await workerWithOpenRequest();
  const id = requestIdOf(worker);
  const postedBefore = worker.posted.length;
  worker.emit({ id, ok: false, fatal: true, error: "trap" });

  let rejections = 0;
  await pending.catch(() => {
    rejections += 1;
  });
  assert.equal(rejections, 1);
  assert.equal(
    worker.posted.length,
    postedBefore,
    "the failed request is not resent to the trapped worker",
  );
  for (const other of spawned) {
    const requests = other.posted.filter((posted) => posted.kind !== "warm");
    assert.ok(requests.length <= 1, "no worker receives the failed request twice");
  }
});

test("an ordinary non-fatal failure leaves its worker reusable", async () => {
  const client = newClient("embedding");

  const first = client.request("embedding-status", "request-1");
  const worker = await workerWithOpenRequest();
  worker.emit({
    id: requestIdOf(worker),
    ok: false,
    error: "Semantic search index is outdated. Open Settings and click Update.",
  });
  await assert.rejects(first, /outdated/);
  assert.equal(worker.terminated, false, "an application failure does not retire the worker");

  const second = client.request("embedding-status", "request-2");
  const secondWorker = await workerWithOpenRequest();
  assert.equal(secondWorker, worker, "the same worker serves the next request");
  secondWorker.emit({ id: requestIdOf(secondWorker), ok: true, value: "response-2" });
  assert.equal(await second, "response-2");
});

test("a response for an unknown or already-settled id retires nothing", async () => {
  const client = newClient("compute");

  const pending = client.request("gentufa", "request-1");
  const worker = await workerWithOpenRequest();
  const id = requestIdOf(worker);

  worker.emit({ id: id + 1000, ok: false, fatal: true, error: "stray" });
  assert.equal(worker.terminated, false, "a stray id does not retire a worker");

  worker.emit({ id, ok: true, value: "response-1" });
  assert.equal(await pending, "response-1");

  worker.emit({ id, ok: false, fatal: true, error: "duplicate" });
  assert.equal(worker.terminated, false, "a duplicate response does not retire a worker");
});

test("a fatal response from a worker that does not own the live id retires nothing", async () => {
  const client = newClient("compute");

  const first = client.request("gentufa", "request-1");
  const second = client.request("gentufa", "request-2");
  const [firstWorker, secondWorker] = await workersWithOpenRequests();
  assert.ok(secondWorker, "two concurrent requests occupy two workers");
  assert.notEqual(secondWorker, firstWorker, "concurrent requests use different workers");
  const firstId = requestIdOf(firstWorker);

  // The second worker claims the first worker's live request.
  secondWorker.emit({ id: firstId, ok: false, fatal: true, error: "not mine" });
  assert.equal(firstWorker.terminated, false, "the owning worker is untouched");
  assert.equal(secondWorker.terminated, false, "the impostor does not retire the owner");

  firstWorker.emit({ id: firstId, ok: true, value: "response-1" });
  secondWorker.emit({ id: requestIdOf(secondWorker), ok: true, value: "response-2" });
  assert.equal(await first, "response-1");
  assert.equal(await second, "response-2");
});

test("cancellation still retires the worker running the cancelled request", async () => {
  const client = newClient("compute");

  const pending = client.request("gentufa", "request-1");
  const worker = await workerWithOpenRequest();
  assert.equal(client.hasPending("gentufa"), true);

  client.cancel("gentufa");
  await assert.rejects(pending, /cancelled/);
  assert.equal(worker.terminated, true, "a cancelled request does not leave its worker in the pool");
  assert.equal(client.hasPending("gentufa"), false);
});

test("a worker that fails initialization rejects its request without being reused", async () => {
  const client = newClient("compute");

  const pending = client.request("gentufa", "request-1");
  const worker = await workerWithOpenRequest();
  worker.onmessage({ data: { kind: "ready", ok: false, error: "module load failed" } });
  worker.emit({ id: requestIdOf(worker), ok: false, error: "module load failed" });

  await assert.rejects(pending, /module load failed/);
});

const embeddingWorkerUrl = new URL("../assets/embedding-worker.js", import.meta.url);
const embeddingWorkerSource = (await readFile(embeddingWorkerUrl, "utf8")).replaceAll(
  "import.meta.url",
  JSON.stringify(embeddingWorkerUrl.href),
);
const embeddingClientSpec = {
  modelKey: "test",
  label: "Test",
  dimensions: 2,
  maxSequenceLength: 8,
  outputPooling: "mean",
  minFreeBytesByDtype: {},
  modelSizeEstimates: {},
  preferredRuntime: { dtype: "q4", device: "wasm" },
  wasmRuntime: { runtime: "onnx", version: "1", dtype: "q4", device: "wasm" },
};
const embeddingCorpusJson = JSON.stringify({
  modelKey: "test",
  modelRevision: "rev",
  inputFormatVersion: "fmt",
  inputHash: "hash",
  dictionaryHash: "dictionary",
  cllHash: "cll",
  dictionary: [],
  cll: [],
});
const embeddingModes = [];
const embeddingWorkers = [];

function embeddingHarness(mode) {
  const context = `
configureWorkerContext = async () => {
  modelCatalog = { defaultDesktopModelKey: "test", models: { test: ${JSON.stringify(embeddingClientSpec)} } };
  selectedModelKey = "test";
  activeModelKey = "test";
  mainModuleUrl = "https://fixture.invalid/missing-app.js";
  activeRuntimeMode = "wasm";
};
resolveActiveModel = async () => {
  activeRuntimeMode = "wasm";
};
putMeta = async () => {};
getMeta = async () => null;
installationMetadata = async () => ({ pack: await getModelMeta("pack"), stored: null });
deleteMeta = async () => {};
loadRemotePackIfAvailable = async () => ({ loaded: true });
const fixtureIdentity = { modelRevision: "rev", modelSha256: "${"ab".repeat(32)}" };
describeModel = async () => ({ modelIdentity: fixtureIdentity });
storageProblem = async () => null;
storageOperation = async () => ({});
installer = () => readStoredFile;
readStoredFile = async () => new ArrayBuffer(4);
`;
  // Replace the loader that ensureModel calls. The real ensureModel clears
  // modelLoadPromise after a rejection, so the next request can try again.
  const readyLoader = `
loadTokenizerAndModel = async () => {
  modelRuntime = {
    modelKey: "test",
    runtime: "onnx",
    version: "1",
    dtype: "q4",
    device: "wasm",
  };
  return { embedTexts: async () => [] };
};
`;
  const sessionLoader = `
let sessionCreates = 0;
f2llmRuntimeModule = async () => ({
  jbotciF2LlmQueryInput() {
    return "query";
  },
});
loadF2LlmTokenizer = async () => ({});

ortModule = async () => ({
  InferenceSession: {
    async create() {
      sessionCreates += 1;
      throw new Error("wasm backend aborted");
    },
  },
});
getModelMeta = async (kind) => (kind === "pack" ? { modelKey: "test", modelIdentity: fixtureIdentity } : null);
corpusState = async () => new VerifiedCorpus(
  corpusProofToken,
  { shards: [{ key: "blob" }] },
  [],
  new ArrayBuffer(0),
);
export function sessionCreateCount() {
  return sessionCreates;
}
export async function shareSessionLoad() {
  await configureWorkerContext({});
  const left = ensureModel(false, { pack: await getModelMeta("pack") });
  const right = ensureModel(false, { pack: await getModelMeta("pack") });
  const settled = await Promise.allSettled([left, right]);
  return {
    creates: sessionCreates,
    statuses: settled.map((entry) => entry.status),
    messages: settled.map((entry) => entry.reason?.message || null),
    fatals: settled.map((entry) => entry.reason?.fatal === true),
    same: settled[0].reason === settled[1].reason,
  };
}
`;
  const fetchLoader = `
let fetchStarts = 0;
f2llmRuntimeModule = async () => ({});
loadF2LlmTokenizer = async () => ({});
readStoredFile = async () => {
  fetchStarts += 1;
  if (fetchStarts === 1) {
    throw new Error("offline");
  }
  return new ArrayBuffer(4);
};
ortModule = async () => ({
  InferenceSession: {
    async create() {
      return { inputNames: [] };
    },
  },
});
`;
  if (mode === "fatal") {
    return context;
  }
  if (mode === "success") {
    return `${context}\n${readyLoader}`;
  }
  if (mode === "session") {
    return `${context}\n${sessionLoader}`;
  }
  if (mode === "fetch") {
    return `${context}\n${fetchLoader}`;
  }
  return `${context}
let ordinaryStarts = 0;
loadTokenizerAndModel = async () => {
  ordinaryStarts += 1;
  if (ordinaryStarts === 1) {
    throw new Error("offline");
  }
  modelRuntime = {
    modelKey: "test",
    runtime: "onnx",
    version: "1",
    dtype: "q4",
    device: "wasm",
  };
  return { embedTexts: async () => [] };
};
`;
}

class EmbeddingModuleWorker {
  constructor(url) {
    this.url = String(url);
    this.posted = [];
    this.sent = [];
    this.terminated = false;
    this.loadFailed = false;
    this.onmessage = null;
    const mode = embeddingModes.shift();
    assert.ok(mode, "an embedding worker mode is queued");
    this.mode = mode;
    embeddingWorkers.push(this);
    const bridgeId = `embeddingBridge${embeddingWorkers.length}${Math.random().toString(16).slice(2)}`;
    const receive = (message) => {
      this.sent.push(message);
      if (this.terminated) {
        return;
      }
      this.onmessage?.({ data: message });
    };
    if (mode.open) {
      this.chain = mode.open(receive).then(worker => { this.module = worker; });
      return;
    }
    globalThis[bridgeId] = receive;
    const moduleText = `const self = { postMessage(message) { globalThis[${JSON.stringify(bridgeId)}](message); }, location: { href: "https://fixture.invalid/embedding-worker.js" } };
${embeddingWorkerSource}
${embeddingHarness(mode)}
export function deliver(message) { return self.onmessage({ data: message }); }
// ${bridgeId}
`;
    const moduleUrl = `data:text/javascript;base64,${Buffer.from(moduleText).toString("base64")}`;
    // Keep the loaded module. A delivery promise resolves to undefined, so the
    // next message must not treat that result as the module.
    this.module = null;
    this.chain = import(moduleUrl).then((mod) => {
      this.module = mod;
    });
    this.chain.catch(() => {});
  }

  postMessage(message) {
    this.posted.push(message);
    this.chain = this.chain.then(() => {
      if (this.module === null) {
        throw new Error("embedding worker module did not load");
      }
      return this.module.deliver(message);
    }).catch((error) => {
      if (this.terminated || this.loadFailed || this.module !== null) {
        return;
      }
      this.loadFailed = true;
      this.onmessage?.({
        data: {
          kind: "ready",
          ok: false,
          error: error instanceof Error ? error.message : String(error),
        },
      });
    });
  }

  terminate() {
    this.terminated = true;
  }
}

function embeddingClient() {
  return createWorkerClient({
    label: "embedding",
    defaultWorkerUrl: () => new URL("https://example.invalid/app/embedding-worker.js"),
    minIdleWorkers: 0,
    maxIdleWorkers: 1,
    warmMessage: () => ({
      kind: "warm",
      mainModuleUrl: "https://fixture.invalid/missing-app.js",
    }),
    requestMessage: ({ id, payload }) => ({
      kind: "request",
      id,
      type: payload?.requestType || "setup",
      payload,
    }),
  });
}

function embeddingSetupPayload() {
  return {
    corpusJson: embeddingCorpusJson,
    remoteBaseUrl: "https://fixture.invalid",
  };
}

function embeddingSearchPayload() {
  return {
    requestType: "search",
    corpusIdentityJson: JSON.stringify({
      inputHash: "hash",
      inputFormatVersion: "fmt",
      corpora: {
        "vlacku-en": { inputHash: "dictionary", rowCount: 1 },
        "cukta-cll": { inputHash: "cll", rowCount: 1 },
      },
    }),
    corpusId: "vlacku-en",
    query: "klama",
    limit: 1,
    kindFiltersJson: "[]",
    entryEligibilityJson: "null",
  };
}

function useEmbeddingWorkers() {
  const previousWorker = globalThis.Worker;
  const previousNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const hadEventTarget = typeof globalThis.addEventListener === "function";
  const listeners = new Map();
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { storage: {} },
  });
  if (!hadEventTarget) {
    // The real app-module loader registers an unhandled-rejection listener
    // before it imports the module. Node has no listener list on globalThis.
    globalThis.addEventListener = (type, listener) => {
      const list = listeners.get(type) ?? new Set();
      list.add(listener);
      listeners.set(type, list);
    };
    globalThis.removeEventListener = (type, listener) => {
      listeners.get(type)?.delete(listener);
    };
  }
  globalThis.Worker = EmbeddingModuleWorker;
  embeddingModes.length = 0;
  embeddingWorkers.length = 0;
  return () => {
    globalThis.Worker = previousWorker;
    if (previousNavigator) {
      Object.defineProperty(globalThis, "navigator", previousNavigator);
    } else {
      delete globalThis.navigator;
    }
    if (!hadEventTarget) {
      delete globalThis.addEventListener;
      delete globalThis.removeEventListener;
    }
  };
}

test("a failed embedding module retires its worker and the next setup uses a fresh one", async () => {
  const restore = useEmbeddingWorkers();
  try {
    embeddingModes.length = 0;
    embeddingWorkers.length = 0;
    embeddingModes.push("fatal", "success");
    const client = embeddingClient();
    const first = client.request("embedding-setup", embeddingSetupPayload());
    await assert.rejects(first);
    assert.equal(embeddingWorkers.length, 1);
    const failed = embeddingWorkers[0];
    assert.equal(failed.mode, "fatal");
    assert.equal(failed.terminated, true, "the failed module retires its worker");
    assert.equal(failed.posted.filter((message) => message.kind !== "warm").length, 1);
    assert.equal(failed.sent.some((message) => message.fatal === true), true);
    const second = client.request("embedding-setup", embeddingSetupPayload());
    const value = await second;
    assert.ok(value);
    assert.equal(embeddingWorkers.length, 2);
    assert.notEqual(embeddingWorkers[1], failed, "the next request uses a fresh worker");
    assert.equal(embeddingWorkers[1].terminated, false);
    assert.equal(embeddingWorkers[1].mode, "success");
    client.terminateAllWorkers();
  } finally {
    restore();
  }
});

test("an ordinary embedding model failure keeps the worker", async () => {
  const restore = useEmbeddingWorkers();
  try {
    embeddingModes.push("ordinary");
    const client = embeddingClient();
    const first = client.request("embedding-setup", embeddingSetupPayload());
    await assert.rejects(first, /offline/);
    assert.equal(embeddingWorkers.length, 1);
    const worker = embeddingWorkers[0];
    assert.equal(worker.terminated, false, "an ordinary model failure keeps the worker");
    assert.equal(worker.sent.some((message) => message.fatal === true), false);
    assert.equal(worker.posted.filter((message) => message.kind !== "warm").length, 1);
    const second = client.request("embedding-setup", embeddingSetupPayload());
    const value = await second;
    assert.ok(value);
    assert.equal(embeddingWorkers.length, 1);
    assert.equal(embeddingWorkers[0], worker);
    assert.equal(worker.posted.filter((message) => message.kind !== "warm").length, 2);
    client.terminateAllWorkers();
  } finally {
    restore();
  }
});

test("a failed session start retires the worker for search and setup", async () => {
  const restore = useEmbeddingWorkers();
  try {
    const requests = [
      ["setup", "embedding-setup", embeddingSetupPayload()],
      ["search", "embedding-search", embeddingSearchPayload()],
    ];
    for (const [name, channel, payload] of requests) {
      embeddingModes.length = 0;
      embeddingWorkers.length = 0;
      embeddingModes.push("session", "success");
      const client = embeddingClient();
      const first = client.request(channel, payload);
      await assert.rejects(first, /wasm backend aborted/);
      assert.equal(embeddingWorkers.length, 1, name);
      const failed = embeddingWorkers[0];
      assert.equal(failed.terminated, true, `${name} retires the worker`);
      assert.equal(failed.posted.filter((message) => message.kind !== "warm").length, 1, name);
      assert.equal(failed.sent.some((message) => message.fatal === true && message.startupFailed === true), true, name);
      const second = client.request("embedding-setup", embeddingSetupPayload());
      const value = await second;
      assert.ok(value, name);
      assert.equal(embeddingWorkers.length, 2, name);
      assert.notEqual(embeddingWorkers[1], failed, `${name} uses a fresh worker`);
      assert.equal(embeddingWorkers[1].terminated, false, name);
      client.terminateAllWorkers();
    }
  } finally {
    restore();
  }
});

test("two waiters share one rejected session", async () => {
  const moduleText = `const self = { postMessage() {}, location: { href: "https://fixture.invalid/embedding-worker.js" } };
${embeddingWorkerSource}
${embeddingHarness("session")}
// ${Math.random()}
`;
  const moduleUrl = `data:text/javascript;base64,${Buffer.from(moduleText).toString("base64")}`;
  const worker = await import(moduleUrl);
  const shared = await worker.shareSessionLoad();
  assert.deepEqual(shared.statuses, ["rejected", "rejected"]);
  assert.equal(shared.same, true);
  assert.equal(shared.creates, 1);
  assert.deepEqual(shared.fatals, [true, true]);
  assert.match(shared.messages[0], /wasm backend aborted/);
  assert.equal(shared.messages[0], shared.messages[1]);
});

test("an ordinary model fetch keeps the worker and the next request retries there", async () => {
  const restore = useEmbeddingWorkers();
  try {
    embeddingModes.push("fetch");
    const client = embeddingClient();
    const first = client.request("embedding-setup", embeddingSetupPayload());
    await assert.rejects(first, /offline/);
    assert.equal(embeddingWorkers.length, 1);
    const worker = embeddingWorkers[0];
    assert.equal(worker.terminated, false, "a fetch error keeps the worker");
    assert.equal(worker.sent.some((message) => message.fatal === true), false);
    assert.equal(worker.posted.filter((message) => message.kind !== "warm").length, 1);
    const second = client.request("embedding-setup", embeddingSetupPayload());
    const value = await second;
    assert.ok(value);
    assert.equal(embeddingWorkers.length, 1);
    assert.equal(embeddingWorkers[0], worker);
    assert.equal(worker.posted.filter((message) => message.kind !== "warm").length, 2);
    client.terminateAllWorkers();
  } finally {
    restore();
  }
});

for (const [stage, fault, fatal] of [
  ["embed", "GPU device lost", true],
  ["score", new Error("GPU readback failed"), true],
  ["query", new WebAssembly.RuntimeError("unreachable"), true],
  ["query", new RangeError("stack overflow"), true],
  ["run", new Error("session aborted"), true],
  ["query", new Error("bad input"), false],
  ["query", new DOMException("cancelled", "AbortError"), false],
  ["score", new DOMException("device lost", "AbortError"), true],
  ["tokenize", new WebAssembly.RuntimeError("trap"), true],
  ["tokenize", new Error("bad token"), false],
]) {
  test(`warm search handles ${stage} failure: ${fault}`, async () => {
    const restore = useEmbeddingWorkers();
    try {
      const f = await fixture({ gpu: stage !== "run" && stage !== "tokenize" });
      embeddingModes.push(f, f, f);
      const client = embeddingClient();
      const search = () => client.request("search", embeddingSearchPayload());
      const first = await search();
      assert.deepEqual(first.hits, [{ id: 0, score: 1 }]);
      f.passive();
      f.hooks[stage] = () => { throw fault; };
      await assert.rejects(search(), error => error === (fault.message ?? fault));
      f.passive([]);
      assert.equal(embeddingWorkers.length, 1);
      assert.equal(embeddingWorkers[0].terminated, fatal);
      assert.equal(embeddingWorkers[0].sent.some((message) => message.startupFailed === true), false);
      const repeat = stage === "embed";
      if (repeat) {
        await assert.rejects(search(), error => error === (fault.message ?? fault));
        assert.equal(embeddingWorkers.length, 2);
        assert.equal(embeddingWorkers[1].terminated, true);
        f.passive();
      }
      delete f.hooks[stage];
      assert.deepEqual(await search(), first);
      assert.equal(embeddingWorkers.length, repeat ? 3 : fatal ? 2 : 1);
      f.passive(fatal ? f.manifestUrls : []);
    } finally {
      restore();
    }
  });
}


test("an old tab reports repeated embedding module import failures", async () => {
  const restore = useEmbeddingWorkers();
  try {
    embeddingModes.length = 0;
    embeddingWorkers.length = 0;
    embeddingModes.push("fatal", "fatal");
    const client = embeddingClient();
    for (let attempt = 0; attempt < 2; attempt++) {
      await assert.rejects(client.request("embedding-setup", embeddingSetupPayload()), /Dioxus app module did not load/);
      const worker = embeddingWorkers[attempt];
      assert.equal(worker.terminated, true);
      assert.ok(worker.sent.some((message) => message.fatal === true && message.startupFailed === true));
    }
    assert.equal(embeddingWorkers.length, 2);
    client.terminateAllWorkers();
  } finally {
    restore();
  }
});
