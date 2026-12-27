import assert from "node:assert/strict";
import test from "node:test";
import { readFile } from "node:fs/promises";

const workerUrl = new URL("../assets/embedding-worker.js", import.meta.url);
const source = (await readFile(workerUrl, "utf8")).replaceAll(
  "import.meta.url",
  JSON.stringify(workerUrl.href),
);

const spec = {
  modelKey: "test",
  label: "Test",
  dimensions: 2,
  maxSequenceLength: 8,
  minFreeBytesByDtype: {},
  modelSizeEstimates: {},
  preferredRuntime: { dtype: "q4", device: "wasm" },
  wasmRuntime: { runtime: "onnx", version: "1", dtype: "q4", device: "wasm" },
  customRuntime: {
    device: "webgpu",
    dtype: "q4",
    runtime: "webgpu",
    version: "1",
    artifactBaseUrl: "https://fixture.invalid/model",
  },
};

const corpusJson = JSON.stringify({
  modelKey: "test",
  modelRevision: "rev",
  inputFormatVersion: "fmt",
  inputHash: "hash",
  dictionaryHash: "dictionary",
  cllHash: "cll",
  dictionary: [],
  cll: [],
});

let chain = Promise.resolve();

function exclusive(name, body) {
  test(name, async () => {
    const run = chain.then(body, body);
    chain = run.then(() => {}, () => {});
    await run;
  });
}

async function loadWorker(harness) {
  const posted = [];
  const localSelf = {
    postMessage(message) {
      posted.push(message);
    },
    location: { href: "https://fixture.invalid/embedding-worker.js" },
  };
  globalThis.self = localSelf;
  Object.defineProperty(globalThis, "navigator", {
    configurable: true,
    value: { storage: {} },
  });
  const moduleUrl = `data:text/javascript;base64,${Buffer.from(
    `${source}\n${harness}\n// worker ${Math.random()}`,
  ).toString("base64")}`;
  const worker = await import(moduleUrl);
  return { worker, posted, localSelf };
}

const promiseHarness = `
const modelGates = [];
let modelStarts = 0;
loadTokenizerAndModel = () => {
  modelStarts += 1;
  let settle;
  const promise = new Promise((resolve, reject) => {
    settle = { resolve, reject };
  });
  modelGates.push(settle);
  return promise;
};
const dbGates = [];
let dbStarts = 0;
globalThis.indexedDB = {
  open() {
    dbStarts += 1;
    const request = {};
    dbGates.push(request);
    return request;
  },
};
export function modelStartCount() { return modelStarts; }
export function rejectModel(index, error) { modelGates[index].reject(error); }
export function resolveModel(index, value) { modelGates[index].resolve(value); }
export function loadSharedModel() { return ensureModel(false); }
export function resetModelAttempt() {
  modelLoadPromise = null;
  modelRuntime = null;
}
export function setPartialRuntime(value) { modelRuntime = value; }
export function readRuntime() { return modelRuntime; }
export function dbStartCount() { return dbStarts; }
export function failDb(index, error) {
  dbGates[index].error = error;
  dbGates[index].onerror();
}
export function succeedDb(index, value) {
  dbGates[index].result = value;
  dbGates[index].onsuccess();
}
export function openSharedDb() { return openDb(); }
`;

exclusive("a rejected model load and database open can run again", async () => {
  const { worker } = await loadWorker(promiseHarness);
  const offline = new Error("offline");
  const first = worker.loadSharedModel();
  const second = worker.loadSharedModel();
  worker.rejectModel(0, offline);
  await assert.rejects(first, (error) => error === offline);
  await assert.rejects(second, (error) => error === offline);

  const ready = { id: "R" };
  const third = worker.loadSharedModel();
  const fourth = worker.loadSharedModel();
  worker.resolveModel(1, ready);
  assert.equal(await third, ready);
  assert.equal(await fourth, ready);
  assert.equal(worker.modelStartCount(), 2);

  const dbOffline = new Error("offline");
  const firstDb = worker.openSharedDb();
  const secondDb = worker.openSharedDb();
  worker.failDb(0, dbOffline);
  await assert.rejects(firstDb, (error) => error === dbOffline);
  await assert.rejects(secondDb, (error) => error === dbOffline);
  const database = { id: "R" };
  const thirdDb = worker.openSharedDb();
  const fourthDb = worker.openSharedDb();
  worker.succeedDb(1, database);
  assert.equal(await thirdDb, database);
  assert.equal(await fourthDb, database);
  assert.equal(worker.dbStartCount(), 2);
});

exclusive("a failed model load drops runtime recorded by that attempt", async () => {
  const { worker } = await loadWorker(promiseHarness);
  const load = worker.loadSharedModel();
  worker.setPartialRuntime({ partial: true });
  const offline = new Error("offline");
  worker.rejectModel(0, offline);
  await assert.rejects(load, (error) => error === offline);
  assert.equal(worker.readRuntime(), null);
});

exclusive("a late rejection does not drop the attempt that replaced it", async () => {
  const { worker } = await loadWorker(promiseHarness);
  const first = worker.loadSharedModel();
  worker.resetModelAttempt();
  const second = worker.loadSharedModel();
  worker.setPartialRuntime({ kept: true });
  const offline = new Error("offline");
  worker.rejectModel(0, offline);
  await assert.rejects(first, (error) => error === offline);
  assert.equal(worker.readRuntime()?.kept, true);
  const ready = { id: "B" };
  worker.resolveModel(1, ready);
  assert.equal(await second, ready);
  assert.equal(await worker.loadSharedModel(), ready);
  assert.equal(worker.modelStartCount(), 2);
});

const sharedMessageHarness = `
configureWorkerContext = async () => {
  modelCatalog = { defaultDesktopModelKey: "test", models: { test: ${JSON.stringify(spec)} } };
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
installPackForSetup = async () => ({ installed: true });
export function setupIsActive() { return setupInProgress; }
export function modulePromise() { return mainModulePromise; }
`;

const fatalHarness = `
${sharedMessageHarness}
`;

const ordinaryHarness = `
${sharedMessageHarness}
let ordinaryModelStarts = 0;
loadTokenizerAndModel = async () => {
  ordinaryModelStarts += 1;
  if (ordinaryModelStarts === 1) {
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
export function modelCalls() { return ordinaryModelStarts; }
`;

async function postSetup(localSelf, id, allowBrowserLocalBuild) {
  await localSelf.onmessage({
    data: {
      kind: "request",
      id,
      type: "setup",
      payload: {
        corpusJson,
        allowBrowserLocalBuild,
      },
    },
  });
}

exclusive("module startup failure is fatal and an ordinary model failure is not", async () => {
  for (const allowBrowserLocalBuild of [true, false]) {
    const { worker, posted, localSelf } = await loadWorker(fatalHarness);
    await postSetup(localSelf, 1, allowBrowserLocalBuild);
    assert.equal(posted.length, 1);
    assert.equal(posted[0].ok, false);
    assert.equal(posted[0].fatal, true);
    assert.equal(worker.setupIsActive(), false);
    const cached = worker.modulePromise();
    assert.ok(cached, "the failed module import is cached");
    await postSetup(localSelf, 2, allowBrowserLocalBuild);
    assert.equal(worker.modulePromise(), cached);
    assert.equal(posted[1].ok, false);
    assert.equal(posted[1].fatal, true);
  }

  const ordinary = await loadWorker(ordinaryHarness);
  await postSetup(ordinary.localSelf, 1, true);
  assert.equal(ordinary.posted[0].ok, false);
  assert.equal(ordinary.posted[0].fatal, undefined);
  assert.match(ordinary.posted[0].error, /offline/);
  assert.equal(ordinary.worker.setupIsActive(), false);
  await postSetup(ordinary.localSelf, 2, true);
  assert.equal(ordinary.posted[1].ok, true);
  assert.equal(ordinary.worker.modelCalls(), 2);
});
