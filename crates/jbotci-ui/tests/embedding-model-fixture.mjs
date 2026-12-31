import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { Database, corpus, hash, install } from "./embedding-store.mjs";

const workerUrl = new URL("../assets/embedding-worker.js", import.meta.url);
const source = "const self = {};\n" + (await readFile(workerUrl, "utf8"))
  .replaceAll("import.meta.url", JSON.stringify(workerUrl.href));
const serviceWorker = (await readFile(new URL("../../../xtask-common/src/service_worker.rs", import.meta.url), "utf8"))
  .split('r#"')[1].split('"#;')[0].replace("__CACHE_VERSION_JSON__", '"new"').replace("__PRECACHE_PATHS_JSON__", "[]");
const cacheName = "jbotci-f2llm-models-v1";
const root = "https://assets.jbotci.app/models/f2llm-v2-";
const packRoot = "https://fixture.invalid/packs";
export const ids = ["vlacku-en", "cukta-cll"];
const bytes = text => new TextEncoder().encode(text).buffer;
const json = value => bytes(JSON.stringify(value));
const chunk = bytes("abc");
const tokenizer = json({ schema_version: 1 });
const onnx = bytes("current model bytes");
const keys = { 80: "f2llm-v2-80m-q4-320", 160: "f2llm-v2-160m-q4-640", 330: "f2llm-v2-330m-q4-896" };

function spec(size) {
  const common = { dtype: "q4", version: "1", pooling: "mean", max_window_tokens: 512 };
  const customRuntime = { ...common, runtime: "custom", device: "webgpu", artifactBaseUrl: `${root}${size}m-webgpu/v1` };
  const wasmRuntime = size === 80 ? { ...common, runtime: "onnx", device: "wasm",
    onnxUrl: `${root}80m-onnx-q4/v1/model_q4.onnx` } : null;
  return { modelKey: keys[size], label: String(size), dimensions: 2, maxSequenceLength: 512,
    customRuntime, wasmRuntime, preferredRuntime: customRuntime, embedBatchSize: 8, vectorElementType: "f32le",
    localVectorSpaceKey: "space", outputPooling: "mean", modelSizeEstimates: {}, minFreeBytesByDtype: {} };
}

// Replace inference and the browser environment. The worker opens the actual files.
const harness = `
let indexedDB;
export async function start(database, catalog, selected, gpu, api) {
  indexedDB = database;
  configureWorkerContext = async () => {};
  modelCatalog = catalog;
  selectedModelKey = selected;
  hasUsableWebGpu = async () => gpu;
  await resolveActiveModel(false);
  f2llmRuntimeModule = async () => api;
  ortModule = async () => ({ InferenceSession: { create: api.create } });
  logWarn = () => {};
}
export { self, removeSelectedModel, search, setup, status, corpusIdentityFromCorpus };
`;
let serial = 0;
export async function fixture({ size = 80, gpu = false, local = false, legacy = false, record = true, kind } = {}) {
  const db = new Database();
  const models = Object.fromEntries([80, 160, 330].map(n => [keys[n], spec(n)]));
  const modelKey = keys[gpu ? size : 80];
  const { customRuntime, wasmRuntime } = models[modelKey];
  const runtime = gpu ? customRuntime : wasmRuntime;
  const base = customRuntime.artifactBaseUrl;
  const part = name => ({ byte_length: 3, chunks: [
    { url: `weights/${name}.bin`, byte_offset: 0, byte_length: 3, sha256: hash(chunk) },
  ] });
  const artifact = { schema_version: 1, model_key: modelKey, runtime: "custom", artifact_version: "1",
    source_revision: "revision", max_sequence_length: 512, model: { hidden_size: 2 }, q4_onnx_sha256: hash(onnx),
    tokenizer: { url: "tokenizer.json", canonical_json_sha256: hash(tokenizer), byte_length: tokenizer.byteLength },
    tensors: { plain: { kind: "f32", data: part("data") }, quant: { kind: "q4_onnx_matmul",
      qweight: part("qweight"), scales: part("scales"), zero_points: part("zero_points") } } };
  const fallback = { schema_version: 1, model_key: modelKey, runtime: "onnx", artifact_version: "1",
    dimensions: 2, max_sequence_length: 512, model_url: "model_q4.onnx",
    model_byte_length: onnx.byteLength, model_sha256: hash(onnx) };
  const manifestUrls = [base + "/manifest.json"];
  if (!gpu) manifestUrls.push(new URL("manifest.json", wasmRuntime.onnxUrl).href);
  const paths = { tokenizer: base + "/tokenizer.json" };
  if (gpu) {
    for (const name of ["data", "qweight", "scales", "zero_points"]) paths[name] = base + "/weights/" + name + ".bin";
  } else paths.onnx = wasmRuntime.onnxUrl;
  const payload = new Map(Object.entries(paths).map(([name, url]) =>
    [url, name === "tokenizer" ? tokenizer : name === "onnx" ? onnx : chunk]));
  const entries = new Map(payload);
  const requests = [], mutations = [], reads = [], opens = [], queries = [];
  const hooks = {};
  const match = async request => {
    assert.equal(request.method, "GET");
    reads.push(request.url);
    await hooks.match?.(request.url);
    const body = entries.get(request.url);
    return body && new Response(body);
  };
  const storage = {
    has: async name => { assert.equal(name, cacheName); return entries.size > 0; },
    match(request, options) { assert.equal(options.cacheName, cacheName); return match(request); },
    async open(name) {
      assert.equal(name, cacheName);
      mutations.push("open");
      return { match, keys: async () => [...entries.keys()].map(url => new Request(url)), async put(request, response) {
        mutations.push("put " + request.url);
        assert.equal(request.method, "GET");
        hooks.put?.();
        entries.set(request.url, await response.arrayBuffer());
      }, async delete(request) { mutations.push("delete " + request.url); entries.delete(request.url); } };
    },
  };
  globalThis.location = { href: "https://fixture.invalid/" };
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { storage: {
    persist() { mutations.push("persist"); return Promise.resolve(false); },
  } } });
  Object.defineProperty(globalThis, "caches", { configurable: true, value: storage });
  globalThis.fetch = async input => {
    const request = new Request(input);
    const url = request.url;
    requests.push(request.method + " " + url);
    if (url === packRoot + "/catalog.json") return new Response(null, { status: 404 });
    assert.equal(request.cache, "reload");
    if (manifestUrls.includes(url)) {
      await hooks.manifest?.(url);
      return Response.json(url === manifestUrls[0] ? artifact : fallback);
    }
    assert.ok(payload.has(url), "unexpected request " + url);
    return new Response(payload.get(url));
  };
  const doc = { modelKey, modelRevision: "revision", inputHash: "same", inputFormatVersion: "format",
    dictionaryHash: "vlacku-en-0", cllHash: "cukta-cll-0",
    dictionary: [{ id: 0, input: "dictionary", inputHash: "vlacku-en-0" }],
    cll: [{ id: 0, input: "CLL", inputHash: "cukta-cll-0" }] };
  const connections = [];
  const database = {
    open() {
      const result = {
        close() { this.closed = true; },
        transaction(...args) {
          if (this.closed) throw new DOMException("closed", "InvalidStateError");
          return db.transaction(...args);
        },
      };
      connections.push(result);
      const request = { result };
      queueMicrotask(() => request.onsuccess());
      return request;
    },
  };
  async function open(postMessage) {
    const module = await import("data:text/javascript;base64," + Buffer.from(source + harness).toString("base64") + "#" + ++serial);
    module.self.postMessage = postMessage ?? (() => {});
    const api = {
      jbotciF2LlmQueryInput: text => { hooks.query?.(); return text || null; },
      jbotciF2LlmTokenizerLoad: () => ({
        tokenWindows(text) {
          queries.push(text);
          hooks.tokenize?.();
          return [[1]];
        },
      }),
      async create(data) {
        opens.push(hash(data));
        return {
          inputNames: [],
          async run() {
            await hooks.run?.();
            return { embedding: { data: [1, 0], dims: [1, 2] } };
          },
        };
      },
      async embedTexts(texts) {
        queries.push(...texts);
        await hooks.embed?.(texts);
        return texts.map(() => new Float32Array([1, 0]));
      },
      async jbotciF2LlmWebGpuRuntimeLoad(options, read, progress) {
        const bytes = await read(options.baseUrl + "/manifest.json");
        const manifest = JSON.parse(new TextDecoder().decode(bytes));
        opens.push(manifest.source_revision);
        await progress({ status: "downloading-model" });
        try {
          await read(base + "/" + manifest.tokenizer.url);
          for (const tensor of Object.values(manifest.tensors)) {
            for (const value of Object.values(tensor)) {
              for (const item of value.chunks ?? []) await read(base + "/" + item.url);
            }
          }
        } catch { throw new Error("Rust converted the callback failure to text"); }
        return { embedTexts: api.embedTexts, scoreF16Vectors: async () => { await hooks.score?.(); return [1]; } };
      },
    };
    await module.start(database, { models, wasmFallbackModelKey: keys[80], defaultDesktopModelKey: keys[330] }, keys[size], gpu, api);
    const identity = module.corpusIdentityFromCorpus(doc);
    return {
      module,
      deliver(data) {
        const payload = { ...data.payload, corpusIdentityJson: identity };
        return module.self.onmessage({ data: { ...data, payload } });
      },
      search: (id = ids[0], filters = []) => module.search(identity, id, "query", 1, JSON.stringify(filters), false),
      status: (active = false) => module.status(identity, active),
      setup: () => module.setup(JSON.stringify(doc), packRoot, false) };
  }
  const short = { modelRevision: "revision", modelSha256: hash(onnx) };
  const full = { ...short, tokenizerSha256: hash(tokenizer), artifactManifestSha256: hash(json(artifact)) };
  const info = { modelKey, modelIdentity: local ? full : short, source: local ? "browser" : "remote",
    packId: "old", inputHash: "same", inputFormatVersion: "format", vectorSpaceKey: "space", pooling: "mean",
    maxWindowTokens: 512, runtime, compatibleQueryRuntimes: [runtime] };
  const seed = await open();
  for (const id of ids) await install(seed.module, db, corpus(id, 0, kind), null, info);
  const meta = db.maps.get("meta");
  const key = name => legacy ? name : name + ":" + modelKey;
  if (legacy) {
    meta.set("pack", meta.get("pack:" + modelKey));
    meta.delete("pack:" + modelKey);
  }
  if (record) meta.set(key("modelRuntime"), { ...runtime, modelKey, modelIdentity: full });
  meta.set(key("status"), { modelKey, status: "ready" });
  function reset() { requests.length = mutations.length = reads.length = 0; }
  function passive(manifests = manifestUrls) {
    assert.deepEqual(requests, manifests.map(url => "GET " + url));
    assert.deepEqual(mutations, []);
    reset();
  }
  async function activate() {
    const handlers = {};
    const names = ["jbotci-static-old", "jbotci-runtime-old", "jbotci-static-new", "jbotci-runtime-new", cacheName, "other"];
    const deleted = [];
    const worker = { registration: { scope: location.href }, clients: { claim() {} },
      addEventListener(name, handler) { handlers[name] = handler; } };
    Function("self", "caches", serviceWorker)(worker, {
      keys: async () => names, delete(name) { deleted.push(name); if (name === cacheName) entries.clear(); },
    });
    let done;
    handlers.activate({ waitUntil(promise) { done = promise; } });
    await done;
    assert.deepEqual(deleted, names.slice(0, 2));
  }
  return { db, connections, key, open, activate, passive, reset, hooks, storage, entries, requests, reads, mutations, queries,
    opens, payload, artifact, fallback, paths, manifestUrls, modelKey, catalog: "GET " + packRoot + "/catalog.json" };
}
