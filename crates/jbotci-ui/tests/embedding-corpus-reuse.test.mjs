import assert from "node:assert/strict";
import test from "node:test";
import { readFile } from "node:fs/promises";
import { createHash, webcrypto } from "node:crypto";

globalThis.self = { postMessage() {} };
globalThis.crypto ||= webcrypto;
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { storage: {} } });
const workerUrl = new URL("../assets/embedding-worker.js", import.meta.url);
const source = (await readFile(workerUrl, "utf8")).replaceAll("import.meta.url", JSON.stringify(workerUrl.href));
const identity = { modelRevision: "revision", modelSha256: "a".repeat(64), tokenizerSha256: "b".repeat(64), artifactManifestSha256: "c".repeat(64) };
const runtime = { runtime: "test-runtime", version: "1", dtype: "q4", device: "webgpu", pooling: "mean", max_window_tokens: 512 };
async function worker() {
  const harness = `
export function configureTestStore(db) {
  const identity = ${JSON.stringify(identity)};
  const runtime = ${JSON.stringify(runtime)};
  modelCatalog = { defaultDesktopModelKey: 'test', models: { test: {
    modelKey: 'test', label: 'Test', embedBatchSize: 8, remoteVectorPacks: true, dimensions: 2, vectorElementType: 'f32le', localVectorSpaceKey: 'space',
    outputPooling: 'mean', maxSequenceLength: 512, customRuntime: runtime, preferredRuntime: runtime, minFreeBytesByDtype: {}, modelSizeEstimates: {},
  } } };
  activeModelKey = 'test'; selectedModelKey = 'test'; modelRuntime = { ...runtime, modelKey: 'test', modelIdentity: identity };
  dbPromise = Promise.resolve(db);
  f2llmRuntimeModule = async () => ({ jbotciF2LlmQueryInput: value => value });
  ensureModel = async () => ({});
  embedTexts = async () => [new Float32Array([1, 0])];
  isCustomWebGpuRuntime = () => false;
}
export function countVectorHashes() {
  const original = sha256Hex; let count = 0;
  sha256Hex = async bytes => { if (bytes.byteLength === 8) count++; return original(bytes); };
  return () => count;
}
export function stubEmbeddings(embed) {
  ensureModel = async () => ({ embedTexts: embed });
}
export function loadModelOnSearch() {
  ensureModel = async () => {
    await updateStatus("loading-model", "Opening the stored model.");
  };
}
export function takeLocalBuildCount() {
  let count = 0;
  const original = buildLocalPack;
  buildLocalPack = async (...args) => {
    count += 1;
    return original(...args);
  };
  return () => count;
}
export function useActiveAndSelected(activeKey, selectedKey) {
  const base = modelCatalog.models.test;
  modelCatalog = {
    defaultDesktopModelKey: selectedKey,
    defaultMobileModelKey: activeKey,
    wasmFallbackModelKey: activeKey,
    models: {
      [activeKey]: { ...base, modelKey: activeKey, label: "F2LLM v2 80M" },
      [selectedKey]: { ...base, modelKey: selectedKey, label: "F2LLM v2 330M" },
    },
  };
  activeModelKey = activeKey;
  selectedModelKey = selectedKey;
}
export async function postRemove(corpusIdentityJson) {
  const replies = [];
  const post = self.postMessage;
  const configure = configureWorkerContext;
  const resolve = resolveActiveModel;
  self.postMessage = (message) => replies.push(message);
  configureWorkerContext = async () => {};
  resolveActiveModel = async () => activeModelSpec();
  try {
    await self.onmessage({ data: { id: 7, type: "remove", payload: { corpusIdentityJson } } });
  } finally {
    self.postMessage = post;
    configureWorkerContext = configure;
    resolveActiveModel = resolve;
  }
  return replies.at(-1);
}
export { setup, search, status, normalizeCorpus, corpusIdentityFromCorpus, getBinary, loadRemotePackIfAvailable };
`;
  return import(`data:text/javascript;base64,${Buffer.from(source + harness + `\n// worker ${Math.random()}`).toString("base64")}`);
}

// Requests and read-write transactions follow IndexedDB's serialized store scope.
// Two independent worker modules share this database, as two PWA tabs do.
class Database {
  maps = new Map([["meta", new Map()], ["blobs", new Map()]]);
  pending = [];
  running = false;
  illegalDeletes = [];
  transaction(names, mode) {
    const tx = new Transaction(this, Array.isArray(names) ? names : [names], mode);
    this.pending.push(tx);
    if (!this.running) { this.running = true; setImmediate(() => this.next()); }
    return tx;
  }
  next() {
    const tx = this.pending[0];
    if (!tx) { this.running = false; return; }
    tx.maps = new Map([...this.maps].map(([key, values]) => [key, new Map([...values].map(([k, v]) => [k, structuredClone(v)]))]));
    tx.step();
  }
}
class Transaction {
  operations = [];
  constructor(db, names, mode) { this.db = db; this.names = names; this.mode = mode; }
  enqueue(fn) { const request = {}; this.operations.push(() => { request.result = fn(); request.onsuccess?.(); }); return request; }
  step() {
    try {
      const operation = this.operations.shift();
      if (operation) { operation(); setImmediate(() => this.step()); return; }
      if (this.mode === "readwrite") this.db.maps = this.maps;
      this.oncomplete?.();
    } catch (error) { this.error = error; this.onerror?.(); }
    this.db.pending.shift();
    setImmediate(() => this.db.next());
  }
  objectStore(name) {
    assert.ok(this.names.includes(name));
    return {
      get: key => this.enqueue(() => {
        this.db.onGet?.(name, key);
        return structuredClone(this.maps.get(name).get(key));
      }),
      getAll: () => this.enqueue(() => {
        const values = [...this.maps.get(name).values()].map(value => structuredClone(value));
        this.db.afterReferenceRead?.();
        return values;
      }),
      put: (value, key) => this.enqueue(() => this.maps.get(name).set(key, structuredClone(value))),
      delete: key => this.enqueue(() => {
        if (name === "blobs") {
          const refs = [...this.maps.get("meta").values()].flatMap(value => Object.values(value?.corpora || {}))
            .flatMap(corpus => [corpus.rawItemsKey, ...(corpus.shards || []).map(shard => shard.key)]);
          if (refs.includes(key)) this.db.illegalDeletes.push(key);
        }
        return this.maps.get(name).delete(key);
      }),
      openKeyCursor: () => {
        const request = {};
        let keys;
        let offset = 0;
        const step = () => {
          keys ||= [...this.maps.get(name).keys()];
          request.result = offset < keys.length ? { key: keys[offset++], continue: () => this.operations.push(step) } : null;
          request.onsuccess?.();
        };
        this.operations.push(step);
        return request;
      },
    };
  }
}
const hash = bytes => createHash("sha256").update(new Uint8Array(bytes)).digest("hex");
function corpus(id, generation = 0) {
  const items = [{ [id === "vlacku-en" ? "entry_index" : "chunk_index"]: 0, row: 0, kind: "gismu", input_hash: `${id}-${generation}` }];
  const raw = new TextEncoder().encode(JSON.stringify(items)).buffer;
  const vectors = new Float32Array(generation ? [-1, 0] : [1, 0]).buffer;
  return { raw, vectors, manifest: { corpus_id: id, input_hash: `${id}-${generation}`, row_count: 1,
    dimensions: 2, items_url: `${id}/items.json`, items_sha256: hash(raw), vector_url: `${id}/vectors.f32`,
    vector_sha256: hash(vectors), vector_byte_len: vectors.byteLength } };
}
const packInfo = (id = "old", modelKey = "test") => ({ source: "remote", modelKey, modelIdentity: identity, packId: id,
  inputHash: id, inputFormatVersion: "format", vectorSpaceKey: "space", pooling: "mean", maxWindowTokens: 512,
  runtime, compatibleQueryRuntimes: [runtime] });
const manifest = { element_type: "f32le" };
async function install(w, db, data, previous, info, fetches = []) {
  const result = await w.installRemoteCorpus(data.manifest, manifest, previous, "root",
    async url => { fetches.push(url); return data.raw.slice(0); },
    async url => { fetches.push(url); return data.vectors.slice(0); },
    async key => { const value = db.maps.get("blobs").get(key); if (!value) throw new Error("evicted"); return value.slice(0); });
  await w.commitCorpus(info, result.record, result.rawItems, result.vectors, db);
  return result.record;
}

function remoteFixture(data, failCorpus = null, omitCorpus = null) {
  const doc = { inputHash: "new", inputFormatVersion: "format", dictionaryHash: data[0].manifest.input_hash,
    cllHash: data[1].manifest.input_hash, modelKey: "test", modelRevision: "revision", dictionary: [{ id: 0, input: "dictionary", inputHash: data[0].manifest.input_hash }], cll: [{ id: 0, input: "CLL", inputHash: data[1].manifest.input_hash }] };
  const remote = { schema_version: 1, model_key: "test", model_revision: identity.modelRevision, q4_onnx_sha256: identity.modelSha256,
    input_hash: "new", input_format_version: "format", dimensions: 2, element_type: "f32le", normalized: true,
    distance: "dot", vector_space_key: "space", pooling: "mean", max_window_tokens: 512, pack_id: "new",
    compatible_query_runtimes: [runtime], corpora: data.map(value => value.manifest).filter(value => value.corpus_id !== omitCorpus) };
  const fetched = [];
  const fetch = async input => {
    const url = String(input.url || input);
    if (url.endsWith("/catalog.json")) return Response.json({ models: [{ model_key: "test", vector_spaces: [{ manifest_url: "packs/new/manifest.json", compatible_query_runtimes: [runtime] }] }] });
    if (url.endsWith("/manifest.json")) return Response.json(remote);
    fetched.push(url);
    const entry = data.find(value => url.endsWith(value.manifest.items_url) || url.endsWith(value.manifest.vector_url));
    assert.ok(entry, `unexpected fetch ${url}`);
    if (entry.manifest.corpus_id === failCorpus && url.endsWith(entry.manifest.vector_url)) throw new Error("interrupted download");
    return new Response(url.endsWith(entry.manifest.items_url) ? entry.raw : entry.vectors);
  };
  return { doc, fetched, fetch };
}
for (const changed of ["vlacku-en", "cukta-cll"]) {
  test(`worker update downloads only ${changed}`, async () => {
    const w = await worker(); const db = new Database(); w.configureTestStore(db);
    for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo());
    const remote = remoteFixture([corpus("vlacku-en", Number(changed === "vlacku-en")), corpus("cukta-cll", Number(changed === "cukta-cll"))]);
    const oldFetch = globalThis.fetch; globalThis.fetch = remote.fetch;
    try {
      const result = await w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
      assert.equal(result.corpora["vlacku-en"], "verified-current");
      assert.equal(result.corpora["cukta-cll"], "verified-current");
    }
    finally { globalThis.fetch = oldFetch; }
    assert.deepEqual(remote.fetched.sort(), [`https://fixture.invalid/packs/new/${changed}/items.json`, `https://fixture.invalid/packs/new/${changed}/vectors.f32`].sort());
  });
}

test("a finished corpus survives interruption of the other corpus", async () => {
  const w = await worker(); const db = new Database(); w.configureTestStore(db);
  for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo());
  const remote = remoteFixture([corpus("vlacku-en", 1), corpus("cukta-cll", 1)], "cukta-cll");
  const oldFetch = globalThis.fetch; globalThis.fetch = remote.fetch;
  try {
    const setup = w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
    await assert.rejects(setup, /interrupted download/);
    const live = w.corpusIdentityFromCorpus(w.normalizeCorpus(remote.doc));
    const result = await w.status(live);
    assert.equal(result.corpora["vlacku-en"], "verified-current");
    assert.equal(result.corpora["cukta-cll"], "stale");
  }
  finally { globalThis.fetch = oldFetch; }
  const live = { inputHash: "new", inputFormatVersion: "format", corpora: { "vlacku-en": { inputHash: "vlacku-en-1", rowCount: 1 }, "cukta-cll": { inputHash: "cukta-cll-1", rowCount: 1 } } };
  assert.equal((await w.search(live, "vlacku-en", "query", 1, "[]", false)).hits.length, 1);
  assert.equal((await w.search(live, "cukta-cll", "query", 1, "[]", false)).hits.length, 0);
});
for (const damage of ["wrong-vector", "wrong-items", "missing-vector", "missing-items", "partly-evicted"]) {
  test(`a ${damage} store cannot authorize reuse`, async () => {
    const w = await worker(); const db = new Database(); w.configureTestStore(db);
    const data = corpus("vlacku-en");
    const old = await install(w, db, data, null, packInfo("new"));
    await install(w, db, corpus("cukta-cll"), null, packInfo("new"));
    if (damage === "wrong-items") { const bad = data.raw.slice(0); new Uint8Array(bad)[0] ^= 1; db.maps.get("blobs").set(old.rawItemsKey, bad); }
    if (damage === "wrong-vector") { const bad = data.vectors.slice(0); new Uint8Array(bad)[0] ^= 1; db.maps.get("blobs").set(old.shards[0].key, bad); }
    if (damage === "missing-vector" || damage === "partly-evicted") db.maps.get("blobs").delete(old.shards[0].key);
    if (damage === "missing-items" || damage === "partly-evicted") db.maps.get("blobs").delete(old.rawItemsKey);
    // The pack ID already matches the catalog. Setup must still inspect the bytes.
    const remote = remoteFixture([data, corpus("cukta-cll")]);
    const oldFetch = globalThis.fetch; globalThis.fetch = remote.fetch;
    try {
      const result = await w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
      assert.equal(result.corpora["vlacku-en"], "verified-current");
      assert.equal(result.corpora["cukta-cll"], "verified-current");
    } finally { globalThis.fetch = oldFetch; }
    const expected = [];
    if (["wrong-vector", "missing-vector", "partly-evicted"].includes(damage)) expected.push("https://fixture.invalid/packs/new/vlacku-en/vectors.f32");
    if (["wrong-items", "missing-items", "partly-evicted"].includes(damage)) expected.push("https://fixture.invalid/packs/new/vlacku-en/items.json");
    assert.deepEqual(remote.fetched.sort(), expected.sort());
  });
}

test("legacy vectors are hashed once while raw items are obtained without reconstruction", async () => {
  const w = await worker(); const db = new Database(); w.configureTestStore(db);
  const data = corpus("vlacku-en");
  const old = await install(w, db, data, null, packInfo());
  delete old.itemsSha256; delete old.vectorSha256; delete old.rawItemsKey;
  const fetches = [];
  const hashCount = w.countVectorHashes();
  let reads = 0;
  const result = await w.installRemoteCorpus(data.manifest, manifest, old, "root",
    async url => { fetches.push(url); return data.raw; }, async url => { fetches.push(url); return data.vectors; },
    async key => { reads++; return db.maps.get("blobs").get(key); });
  assert.equal(reads, 1);
  assert.equal(hashCount(), 1);
  assert.deepEqual(fetches, ["root/vlacku-en/items.json"]);
  assert.equal(result.record.vectorSha256, data.manifest.vector_sha256);
  assert.equal(result.record.itemsSha256, data.manifest.items_sha256);
});

test("public setup migrates legacy bytes once even when the pack ID already matches", async () => {
  const w = await worker(); const db = new Database(); w.configureTestStore(db);
  for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo("new"));
  const legacy = db.maps.get("meta").get("pack:test").corpora["vlacku-en"];
  const oldKey = "remote/test/old/vlacku-en/vectors.f32";
  db.maps.get("blobs").set(oldKey, db.maps.get("blobs").get(legacy.shards[0].key));
  legacy.shards = [{ key: oldKey, byteLen: 8 }];
  delete legacy.rawItemsKey; delete legacy.itemsSha256; delete legacy.vectorSha256;
  let oldReads = 0;
  db.onGet = (store, key) => { if (store === "blobs" && key === oldKey) oldReads++; };
  const remote = remoteFixture([corpus("vlacku-en"), corpus("cukta-cll")]);
  const oldFetch = globalThis.fetch; globalThis.fetch = remote.fetch;
  try {
    for (let update = 0; update < 2; update++) {
      const result = await w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
      assert.equal(result.corpora["vlacku-en"], "verified-current");
      assert.equal(result.corpora["cukta-cll"], "verified-current");
      assert.equal(oldReads, 1);
    }
  } finally { globalThis.fetch = oldFetch; }
  assert.deepEqual(remote.fetched, ["https://fixture.invalid/packs/new/vlacku-en/items.json"]);
});

for (const stale of ["vlacku-en", "cukta-cll"]) {
  test(`search ignores only the other stale corpus: ${stale}`, async () => {
    const w = await worker(); const db = new Database(); w.configureTestStore(db);
    for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo());
    const identity = { inputHash: "new-combined", inputFormatVersion: "format", corpora: {
      "vlacku-en": { inputHash: stale === "vlacku-en" ? "new-dictionary" : "vlacku-en-0", rowCount: 1 },
      "cukta-cll": { inputHash: stale === "cukta-cll" ? "new-cll" : "cukta-cll-0", rowCount: 1 } } };
    const current = stale === "vlacku-en" ? "cukta-cll" : "vlacku-en";
    const good = await w.search(identity, current, "query", 1, "[]", false);
    assert.equal(good.hits.length, 1);
    const bad = await w.search(identity, stale, "query", 1, "[]", false);
    assert.equal(bad.hits.length, 0);
    assert.equal(bad.error.code, "embedding-index-needs-update");
    assert.equal(bad.error.compatibilityIssue.corpusId, stale);
    assert.equal(bad.error.compatibilityIssue.field, "inputHash");
    const refresh = await w.status(identity);
    assert.equal(refresh.status, "needs-update");
    assert.equal(refresh.corpora[current], "verified-current");
    assert.equal(refresh.corpora[stale], "stale");
    const pack = db.maps.get("meta").get("pack:test");
    assert.equal((await w.corpusState(pack, identity, current)).kind, "verified-current");
    assert.equal((await w.corpusState(pack, identity, stale)).kind, "stale");
    new Uint8Array(db.maps.get("blobs").get(pack.corpora[current].shards[0].key))[0] ^= 1;
    assert.equal((await w.search(identity, current, "query", 1, "[]", false)).hits.length, 0);
  });
}

test("public setup repairs partial OPFS eviction", async () => {
  const w = await worker(); const db = new Database(); w.configureTestStore(db);
  const data = corpus("vlacku-en");
  for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo("new"));
  const old = db.maps.get("meta").get("pack:test").corpora["vlacku-en"];
  old.shards = [{ key: "remote/test/old/vlacku-en/vectors.f32", byteLen: 8 }];
  db.maps.get("meta").set("blobMeta", { [old.shards[0].key]: { storage: "opfs", byteLen: 8 } });
  let opfsAttempts = 0;
  navigator.storage.getDirectory = async () => ({ getDirectoryHandle: async () => {
    opfsAttempts++; throw new Error("evicted OPFS directory");
  } });
  const remote = remoteFixture([data, corpus("cukta-cll")]);
  const oldFetch = globalThis.fetch; globalThis.fetch = remote.fetch;
  try {
    const result = await w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
    assert.equal(result.corpora["vlacku-en"], "verified-current");
    assert.equal(result.corpora["cukta-cll"], "verified-current");
  } finally { globalThis.fetch = oldFetch; delete navigator.storage.getDirectory; }
  assert.equal(opfsAttempts, 1);
  assert.deepEqual(remote.fetched, ["https://fixture.invalid/packs/new/vlacku-en/vectors.f32"]);
});

test("two workers publish and collect content without deleting referenced bytes", async () => {
  const a = await worker(); const b = await worker(); const db = new Database(); a.configureTestStore(db); b.configureTestStore(db);
  const data = corpus("vlacku-en");
  const old = await install(a, db, data, null, packInfo("one"));
  await install(b, db, data, null, packInfo("two", "other"));
  const orphan = `content/sha256/${"e".repeat(64)}`;
  db.maps.get("blobs").set(orphan, new ArrayBuffer(1));
  await Promise.all([a.collectContentGarbage(db), install(b, db, corpus("vlacku-en", 1), old, packInfo("new"))]);
  assert.ok(db.maps.get("blobs").has(old.shards[0].key), "the other pack still references the old bytes");
  assert.equal(db.maps.get("blobs").has(orphan), false);
  assert.deepEqual(db.illegalDeletes, []);
  // Remove the last reference, then prove that garbage collection is not a no-op.
  await new Promise(resolve => { const tx = db.transaction(["meta"], "readwrite"); tx.objectStore("meta").delete("pack:other"); tx.oncomplete = resolve; });
  await a.collectContentGarbage(db);
  assert.equal(db.maps.get("blobs").has(old.shards[0].key), false);

  // Force publication after the reference snapshot. A split read/delete collector
  // lets the writer run first, then deletes its now-referenced blob.
  const incoming = corpus("vlacku-en", 2);
  const next = await b.installRemoteCorpus(incoming.manifest, manifest, null, "root",
    async () => incoming.raw, async () => incoming.vectors);
  db.maps.get("blobs").set(next.record.rawItemsKey, next.rawItems);
  db.maps.get("blobs").set(next.record.shards[0].key, next.vectors);
  let publication;
  db.afterReferenceRead = () => {
    db.afterReferenceRead = null;
    publication = b.commitCorpus(packInfo("concurrent", "racer"), next.record, next.rawItems, next.vectors, db);
  };
  await a.collectContentGarbage(db);
  assert.ok(publication, "the concurrent writer must run");
  await publication;
  assert.ok(db.maps.get("blobs").has(next.record.rawItemsKey));
  assert.ok(db.maps.get("blobs").has(next.record.shards[0].key));
  assert.deepEqual(db.illegalDeletes, []);
});

for (const omitted of ["vlacku-en", "cukta-cll"]) {
  const present = omitted === "vlacku-en" ? "cukta-cll" : "vlacku-en";
  test(`manual setup leaves ${omitted} absent when the manifest omits it`, async () => {
    const w = await worker();
    const db = new Database();
    w.configureTestStore(db);
    const localBuilds = w.takeLocalBuildCount();
    const remote = remoteFixture([corpus("vlacku-en", 1), corpus("cukta-cll", 1)], null, omitted);
    const oldFetch = globalThis.fetch;
    globalThis.fetch = remote.fetch;
    try {
      const result = await w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
      assert.equal(result.corpora[present], "verified-current");
      assert.equal(result.corpora[omitted], "absent");
    } finally {
      globalThis.fetch = oldFetch;
    }
    assert.equal(localBuilds(), 0);
  });

  test(`manual setup keeps an old ${omitted} peer when the manifest omits it`, async () => {
    const w = await worker();
    const db = new Database();
    w.configureTestStore(db);
    for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo());
    const localBuilds = w.takeLocalBuildCount();
    const remote = remoteFixture([corpus("vlacku-en", 1), corpus("cukta-cll", 1)], null, omitted);
    const oldFetch = globalThis.fetch;
    globalThis.fetch = remote.fetch;
    try {
      const result = await w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false);
      assert.equal(result.corpora[present], "verified-current");
      assert.equal(result.corpora[omitted], "stale");
    } finally {
      globalThis.fetch = oldFetch;
    }
    assert.equal(localBuilds(), 0);
  });
}

function localCorpus(generation, dictionaryGeneration = generation) {
  return {
    modelKey: "test",
    modelRevision: "revision",
    inputFormatVersion: "format",
    inputHash: `build${generation}`,
    dictionaryHash: `dictionary${dictionaryGeneration}`,
    cllHash: `CLL${generation}`,
    dictionary: [{ id: 0, input: `dictionary${dictionaryGeneration}`, inputHash: `dictionary${dictionaryGeneration}`, kind: "gismu" }],
    cll: [{ id: 0, input: `CLL${generation}`, inputHash: `CLL${generation}`, kind: "gismu" }],
  };
}

async function buildLocal(w, doc) {
  return w.setup(JSON.stringify(doc), "https://fixture.invalid", false);
}

// Each step opens a new worker. The workers share one database.
async function openLocalStep(db, embedded, failCll) {
  const step = await worker();
  step.configureTestStore(db);
  step.stubEmbeddings(async (texts) => {
    if (failCll() && texts.some((text) => text.startsWith("CLL"))) throw new Error("interruption");
    embedded.push(...texts);
    return texts.map(() => new Float32Array([1, 0]));
  });
  return step;
}

function assertReadyPair(result) {
  assert.equal(result.status, "ready");
  assert.equal(result.corpora["vlacku-en"], "verified-current");
  assert.equal(result.corpora["cukta-cll"], "verified-current");
}

test("a local build interrupted on the new CLL retries only that corpus", async () => {
  const db = new Database();
  const embedded = [];
  let failCll = false;
  const oldFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response("missing", { status: 404 });
  try {
    const first = await buildLocal(await openLocalStep(db, embedded, () => failCll), localCorpus(1));
    assertReadyPair(first);
    assert.deepEqual(embedded, ["dictionary1", "CLL1"]);
    embedded.length = 0;
    failCll = true;
    const second = localCorpus(2);
    await assert.rejects(buildLocal(await openLocalStep(db, embedded, () => failCll), second), /interruption/);
    assert.deepEqual(embedded, ["dictionary2"]);
    const observer = await openLocalStep(db, embedded, () => false);
    const identity = observer.corpusIdentityFromCorpus(observer.normalizeCorpus(second));
    const pack = db.maps.get("meta").get("pack:test");
    assert.equal((await observer.corpusState(pack, identity, "vlacku-en")).kind, "verified-current");
    assert.equal((await observer.corpusState(pack, identity, "cukta-cll")).kind, "stale");
    assert.equal((await observer.search(identity, "vlacku-en", "query", 1, "[]", false)).hits.length, 1);
    embedded.length = 0;
    failCll = false;
    const retried = await buildLocal(await openLocalStep(db, embedded, () => failCll), second);
    assert.deepEqual(embedded, ["CLL2"]);
    assertReadyPair(retried);
    assert.equal(db.maps.get("meta").has("localBuild:test"), false);
    embedded.length = 0;
    const repeated = await buildLocal(await openLocalStep(db, embedded, () => failCll), second);
    assert.deepEqual(embedded, []);
    assertReadyPair(repeated);
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test("a local build keeps the old dictionary and retries only the new CLL", async () => {
  const db = new Database();
  const embedded = [];
  let failCll = false;
  const oldFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response("missing", { status: 404 });
  try {
    const first = await buildLocal(await openLocalStep(db, embedded, () => failCll), localCorpus(1));
    assertReadyPair(first);
    embedded.length = 0;
    failCll = true;
    const second = localCorpus(2, 1);
    await assert.rejects(buildLocal(await openLocalStep(db, embedded, () => failCll), second), /interruption/);
    assert.deepEqual(embedded, []);
    const observer = await openLocalStep(db, embedded, () => false);
    const identity = observer.corpusIdentityFromCorpus(observer.normalizeCorpus(second));
    const pack = db.maps.get("meta").get("pack:test");
    assert.equal((await observer.corpusState(pack, identity, "vlacku-en")).kind, "verified-current");
    assert.equal((await observer.corpusState(pack, identity, "cukta-cll")).kind, "stale");
    assert.equal((await observer.search(identity, "vlacku-en", "query", 1, "[]", false)).hits.length, 1);
    embedded.length = 0;
    failCll = false;
    const retried = await buildLocal(await openLocalStep(db, embedded, () => failCll), second);
    assert.deepEqual(embedded, ["CLL2"]);
    assertReadyPair(retried);
    assert.equal(db.maps.get("meta").has("localBuild:test"), false);
    embedded.length = 0;
    const repeated = await buildLocal(await openLocalStep(db, embedded, () => failCll), second);
    assert.deepEqual(embedded, []);
    assertReadyPair(repeated);
  } finally {
    globalThis.fetch = oldFetch;
  }
});

test("an interrupted remote CLL download retries only that corpus", async () => {
  const db = new Database();
  const installer = await worker();
  installer.configureTestStore(db);
  for (const id of ["vlacku-en", "cukta-cll"]) await install(installer, db, corpus(id), null, packInfo());
  const data = [corpus("vlacku-en", 1), corpus("cukta-cll", 1)];
  const failed = remoteFixture(data, "cukta-cll");
  const oldFetch = globalThis.fetch;
  globalThis.fetch = failed.fetch;
  try {
    const interrupted = await worker();
    interrupted.configureTestStore(db);
    const setup = interrupted.setup(JSON.stringify(failed.doc), "https://fixture.invalid", false);
    await assert.rejects(setup, /interrupted download/);
    const live = interrupted.corpusIdentityFromCorpus(interrupted.normalizeCorpus(failed.doc));
    const result = await interrupted.status(live);
    assert.equal(result.corpora["vlacku-en"], "verified-current");
    assert.equal(result.corpora["cukta-cll"], "stale");
    assert.equal(result.lastSetupFailure, "interrupted download");
    const reopened = await worker();
    reopened.configureTestStore(db);
    assert.equal((await reopened.status(live)).lastSetupFailure, "interrupted download");
  } finally {
    globalThis.fetch = oldFetch;
  }
  const retry = remoteFixture(data);
  globalThis.fetch = async (url) => {
    if (url.endsWith("/catalog.json")) {
      assert.equal(db.maps.get("meta").has("lastSetupFailure:test"), false);
    }
    return retry.fetch(url);
  };
  try {
    const fresh = await worker();
    fresh.configureTestStore(db);
    const result = await fresh.setup(JSON.stringify(retry.doc), "https://fixture.invalid", false);
    assertReadyPair(result);
    assert.equal(result.lastSetupFailure, null);
  } finally {
    globalThis.fetch = oldFetch;
  }
  assert.deepEqual(retry.fetched.sort(), [
    "https://fixture.invalid/packs/new/cukta-cll/items.json",
    "https://fixture.invalid/packs/new/cukta-cll/vectors.f32",
  ].sort());
});

for (const installed of [true, false]) {
  const availability = installed ? "ready" : "not-installed";
  test(`failed setup preserves ${availability} through a cold search and retry`, async () => {
    const db = new Database();
    const data = [corpus("vlacku-en"), corpus("cukta-cll")];
    const remote = remoteFixture(data);
    const installer = await worker();
    installer.configureTestStore(db);
    const payload = JSON.stringify(remote.doc);
    const base = "https://fixture.invalid";
    const live = installer.corpusIdentityFromCorpus(installer.normalizeCorpus(remote.doc));
    const reason = "Could not read remote catalog: HTTP 503.";
    const previousFetch = globalThis.fetch;
    try {
      if (installed) {
        globalThis.fetch = remote.fetch;
        assertReadyPair(await installer.setup(payload, base, false));
      }
      const before = await installer.status(live);
      assert.equal(before.status, availability);
      globalThis.fetch = async () => new Response(null, { status: 503 });
      await assert.rejects(installer.setup(payload, base, false), { message: reason });
      const assertFailedStatus = async (worker) => {
        const status = await worker.status(live);
        assert.equal(status.status, availability);
        assert.equal(status.detail, before.detail);
        assert.deepEqual(status.corpora, before.corpora);
        assert.equal(status.lastSetupFailure, reason);
      };
      await assertFailedStatus(installer);

      const cold = await worker();
      cold.configureTestStore(db);
      cold.loadModelOnSearch();
      const result = await cold.search(live, "vlacku-en", "query", 1, "[]", false);
      assert.equal(result.hits.length, Number(installed));
      assert.equal(result.error?.code, installed ? undefined : "embedding-pack-absent");
      await assertFailedStatus(cold);

      globalThis.fetch = remote.fetch;
      const ready = await cold.setup(payload, base, false);
      assertReadyPair(ready);
      assert.equal(ready.lastSetupFailure, null);
    } finally {
      globalThis.fetch = previousFetch;
    }
  });
}

test("an interrupted CLL download keeps the committed dictionary and does not build locally", async () => {
  const w = await worker();
  const db = new Database();
  w.configureTestStore(db);
  const localBuilds = w.takeLocalBuildCount();
  const remote = remoteFixture([corpus("vlacku-en", 1), corpus("cukta-cll", 1)], "cukta-cll");
  const oldFetch = globalThis.fetch;
  globalThis.fetch = remote.fetch;
  try {
    await assert.rejects(
      () => w.setup(JSON.stringify(remote.doc), "https://fixture.invalid", false),
      /interrupted download/,
    );
    const identity = w.corpusIdentityFromCorpus(w.normalizeCorpus(remote.doc));
    const status = await w.status(identity);
    assert.equal(status.corpora["vlacku-en"], "verified-current");
    assert.equal(status.corpora["cukta-cll"], "absent");
  } finally {
    globalThis.fetch = oldFetch;
  }
  assert.equal(localBuilds(), 0);
});

test("a removal keeps an installed small model when a larger model is selected", async () => {
  const w = await worker();
  const db = new Database();
  w.configureTestStore(db);
  const small = "f2llm-v2-80m-q4-320";
  const large = "f2llm-v2-330m-q4-896";
  for (const id of ["vlacku-en", "cukta-cll"]) {
    await install(w, db, corpus(id), null, packInfo("old", small));
  }
  w.useActiveAndSelected(small, large);
  const identity = {
    inputHash: "old",
    inputFormatVersion: "format",
    corpora: {
      "vlacku-en": { inputHash: "vlacku-en-0", rowCount: 1 },
      "cukta-cll": { inputHash: "cukta-cll-0", rowCount: 1 },
    },
  };
  const beforeMeta = [...db.maps.get("meta").keys()];
  const beforeBlobs = [...db.maps.get("blobs").keys()];
  const kept = await w.postRemove(identity);
  assert.equal(kept.ok, true, JSON.stringify(kept));
  assert.equal(kept.value.effectiveModelKey, small);
  assert.equal(kept.value.corpora["vlacku-en"], "verified-current");
  assert.equal(JSON.stringify(kept).includes("missing inputHash"), false);
  const missing = await w.postRemove(undefined);
  assert.equal(missing.ok, true, JSON.stringify(missing));
  assert.equal(missing.value.effectiveModelKey, small);
  assert.equal(JSON.stringify(missing).includes("missing inputHash"), false);
  for (const key of beforeMeta) {
    assert.equal(db.maps.get("meta").has(key), true, key);
  }
  for (const key of beforeBlobs) {
    assert.equal(db.maps.get("blobs").has(key), true, key);
  }
});

for (const [name, catalogReply] of [
  ["404", () => new Response("missing", { status: 404 })],
  ["without this model", () => Response.json({ models: [] })],
]) {
  test(`setup builds locally when the catalog is ${name}`, async () => {
    const w = await openLocalStep(new Database(), [], () => false);
    const localBuilds = w.takeLocalBuildCount();
    const oldFetch = globalThis.fetch;
    globalThis.fetch = async (url) => {
      assert.ok(url.endsWith("/catalog.json"), url);
      return catalogReply();
    };
    try {
      assertReadyPair(await buildLocal(w, localCorpus(1)));
      assert.equal(localBuilds(), 1);
    } finally {
      globalThis.fetch = oldFetch;
    }
  });
}

for (const [name, fail, reason] of [
  ["catalog 503", () => new Response("unavailable", { status: 503 }), /remote catalog: HTTP 503/],
  ["network failure", () => { throw new TypeError("offline"); }, /offline/],
  ["abort", () => { throw new DOMException("interrupted", "AbortError"); }, /interrupted/],
  ["missing manifest", (url, remote) => url.endsWith("/catalog.json")
    ? remote.fetch(url)
    : new Response("missing", { status: 404 }), /remote manifest: HTTP 404/],
  ["broken manifest", (url, remote) => url.endsWith("/catalog.json")
    ? remote.fetch(url)
    : new Response("<html>"), /Could not read remote manifest/],
]) {
  test(`setup preserves data and refuses local fallback after ${name}`, async () => {
    const db = new Database();
    const w = await openLocalStep(db, [], () => false);
    for (const id of ["vlacku-en", "cukta-cll"]) await install(w, db, corpus(id), null, packInfo());
    const localBuilds = w.takeLocalBuildCount();
    const originalPack = db.maps.get("meta").get("pack:test");
    const remote = remoteFixture([corpus("vlacku-en", 1), corpus("cukta-cll", 1)]);
    const oldFetch = globalThis.fetch;
    globalThis.fetch = async (url) => fail(url, remote);
    try {
      await assert.rejects(buildLocal(w, remote.doc), reason);
      assert.equal(localBuilds(), 0);
      assert.deepEqual(db.maps.get("meta").get("pack:test"), originalPack);
    } finally {
      globalThis.fetch = oldFetch;
    }
  });
}

test("status rejects damaged bytes even when both corpus records match", async () => {
  const w = await worker();
  const db = new Database();
  w.configureTestStore(db);
  const data = [corpus("vlacku-en"), corpus("cukta-cll", 1)];
  for (const entry of data) await install(w, db, entry, null, packInfo("new"));
  const live = w.corpusIdentityFromCorpus(w.normalizeCorpus(remoteFixture(data).doc));
  const ready = await w.status(live);
  assertReadyPair(ready);

  const pack = db.maps.get("meta").get("pack:test");
  const bytes = db.maps.get("blobs").get(pack.corpora["cukta-cll"].shards[0].key);
  new Uint8Array(bytes)[0] ^= 1;
  const result = await w.status(live);
  assert.equal(result.status, "needs-update");
  assert.equal(result.corpora["vlacku-en"], "verified-current");
  assert.equal(result.corpora["cukta-cll"], "stale");
});
