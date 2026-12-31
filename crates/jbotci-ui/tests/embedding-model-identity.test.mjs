import assert from "node:assert/strict";
import { createHash, webcrypto } from "node:crypto";
import test from "node:test";

globalThis.self = globalThis;
globalThis.location = { href: "https://example.invalid/app/" };
Object.defineProperty(globalThis, "crypto", { value: webcrypto, configurable: true });
const {
  describeModel, describeOnnx, installer, loadF2LlmTokenizer, readModelArtifactIdentity, localVectorPackId,
  modelArtifactSource, modelIdentityCompatibilityIssue, manifestCompatibilityIssue,
} = await import("../assets/embedding-worker.js");
const bytes = (text) => new TextEncoder().encode(text).buffer;
const digest = (buffer) => createHash("sha256").update(new Uint8Array(buffer)).digest("hex");
const oldModel = bytes("previous model bytes");
const newModel = bytes("current model bytes");
const identity = {
  modelRevision: "current-revision",
  modelSha256: digest(newModel),
  tokenizerSha256: "a".repeat(64),
  artifactManifestSha256: "b".repeat(64),
};
const spec = {
  modelKey: "test-model", label: "Test model", dimensions: 2, maxSequenceLength: 512,
  customRuntime: { runtime: "custom", version: "0.2.0" },
  wasmRuntime: { runtime: "onnx-wasm", version: "0.2.0", onnxUrl: "https://example.invalid/models/model_q4.onnx" },
  vectorElementType: "f16le", outputPooling: "mean_normalized_windows",
};
const fallbackManifest = {
  schema_version: 1,
  model_key: spec.modelKey, runtime: spec.wasmRuntime.runtime, artifact_version: "0.2.0",
  dimensions: 2, max_sequence_length: 512, model_sha256: identity.modelSha256,
  model_url: "model_q4.onnx", model_byte_length: newModel.byteLength,
};
const artifactManifest = {
  schema_version: 1, runtime: spec.customRuntime.runtime,
  model_key: spec.modelKey, artifact_version: "0.2.0", max_sequence_length: 512,
  model: { hidden_size: 2 }, source_revision: identity.modelRevision,
  q4_onnx_sha256: identity.modelSha256, tokenizer: { canonical_json_sha256: identity.tokenizerSha256 },
};

function installCache(t, cachedBytes, networkBytes = newModel, manifest = fallbackManifest) {
  const entries = new Map(cachedBytes === null ? [] : [[spec.wasmRuntime.onnxUrl, new Response(cachedBytes)]]);
  const counts = { modelFetches: 0, deletes: 0, puts: 0 };
  const previousCaches = globalThis.caches;
  globalThis.caches = { match: async request => entries.get(request.url)?.clone(), open: async () => ({
    match: async (request) => entries.get(request.url)?.clone(),
    delete: async (request) => { counts.deletes += 1; return entries.delete(request.url); },
    put: async (request, response) => { counts.puts += 1; entries.set(request.url, response.clone()); },
  }) };
  t.after(() => {
    if (previousCaches === undefined) delete globalThis.caches;
    else globalThis.caches = previousCaches;
  });
  t.mock.method(console, "warn", () => {});
  t.mock.method(globalThis, "fetch", async (request) => {
    assert.equal(request.cache, "reload");
    if (request.url.endsWith("/manifest.json")) return new Response(JSON.stringify(manifest));
    assert.equal(request.url, spec.wasmRuntime.onnxUrl);
    counts.modelFetches += 1;
    return new Response(networkBytes);
  });
  return { counts, entries };
}

async function installOnnx() {
  const file = await describeOnnx(spec, identity);
  return installer(await caches.open())(file);
}

test("setup replaces a stale ONNX file without deleting it first", async (t) => {
  const { counts, entries } = installCache(t, oldModel);
  const loaded = await installOnnx();
  assert.equal(digest(loaded), identity.modelSha256);
  assert.equal(digest(await entries.get(spec.wasmRuntime.onnxUrl).clone().arrayBuffer()), identity.modelSha256);
  assert.deepEqual(counts, { modelFetches: 1, deletes: 0, puts: 1 });
  await installOnnx();
  assert.equal(counts.modelFetches, 1);
});

test("corrupt fetched ONNX bytes are rejected and never cached", async (t) => {
  const { counts, entries } = installCache(t, oldModel, oldModel);
  await assert.rejects(installOnnx(), /length mismatch|SHA-256 mismatch/);
  assert.equal(digest(await entries.get(spec.wasmRuntime.onnxUrl).arrayBuffer()), digest(oldModel));
  assert.deepEqual(counts, { modelFetches: 1, deletes: 0, puts: 0 });
});

test("a fallback manifest from another model is rejected before fetching weights", async (t) => {
  const { counts } = installCache(t, newModel, newModel, { ...fallbackManifest, model_sha256: digest(oldModel) });
  await assert.rejects(installOnnx(), /model_sha256 mismatch/);
  assert.equal(counts.modelFetches, 0);
});

test("the query identity comes from the exact manifest bytes sent to Rust", async () => {
  const manifestBytes = bytes(JSON.stringify(artifactManifest));
  const { modelIdentity } = await readModelArtifactIdentity(manifestBytes, spec);
  assert.deepEqual(modelIdentity, { ...identity, artifactManifestSha256: digest(manifestBytes) });
  assert.equal(Object.isFrozen(modelIdentity), true);
  for (const field of ["source_revision", "q4_onnx_sha256", "tokenizer"]) {
    const invalid = { ...artifactManifest };
    delete invalid[field];
    await assert.rejects(readModelArtifactIdentity(bytes(JSON.stringify(invalid)), spec), /required|digest/);
  }
});

test("persisted packs require the loaded revision, weights and any declared tokenizer identity", () => {
  assert.equal(modelIdentityCompatibilityIssue(identity, identity), null);
  assert.equal(modelIdentityCompatibilityIssue(null, identity)?.field, "modelRevision");
  for (const field of ["modelRevision", "modelSha256", "tokenizerSha256", "artifactManifestSha256"]) {
    const changed = { ...identity, [field]: field === "modelRevision" ? "old-revision" : "f".repeat(64) };
    assert.equal(modelIdentityCompatibilityIssue(changed, identity)?.field, field);
  }
});

test("remote manifests with another model revision or digest cannot authorize a pack", () => {
  const runtime = { runtime: "custom", version: "0.2.0", dtype: "q4", device: "webgpu" };
  const corpus = { inputHash: "input", inputFormatVersion: "format" };
  const manifest = {
    schema_version: 1, model_key: spec.modelKey,
    model_revision: identity.modelRevision, q4_onnx_sha256: identity.modelSha256,
    input_hash: corpus.inputHash, input_format_version: corpus.inputFormatVersion,
    dimensions: 2, element_type: "f16le", normalized: true, distance: "dot",
    pooling: spec.outputPooling, max_window_tokens: 512,
    compatible_query_runtimes: [{ ...runtime, pooling: spec.outputPooling, max_window_tokens: 512 }],
  };
  const issue = (value) => manifestCompatibilityIssue(value, corpus, runtime, identity, spec);
  assert.equal(issue(manifest), null);
  assert.equal(issue({ ...manifest, model_revision: "old-revision" })?.field, "modelRevision");
  assert.equal(issue({ ...manifest, q4_onnx_sha256: digest(oldModel) })?.field, "modelSha256");
  for (const field of ["model_revision", "q4_onnx_sha256"]) {
    const missing = { ...manifest }; delete missing[field];
    assert.notEqual(issue(missing), null);
  }
});

test("a new model artifact cannot overwrite the previous local pack's shards", async () => {
  const first = (await readModelArtifactIdentity(bytes(JSON.stringify(artifactManifest)), spec)).modelIdentity;
  const changed = { ...artifactManifest, source_revision: "next-revision", q4_onnx_sha256: digest(oldModel) };
  const second = (await readModelArtifactIdentity(bytes(JSON.stringify(changed)), spec)).modelIdentity;
  const firstId = localVectorPackId("space", "same-corpus", first);
  const secondId = localVectorPackId("space", "same-corpus", second);
  assert.notEqual(firstId, secondId);
  assert.equal(firstId, localVectorPackId("space", "same-corpus", first));
  assert.throws(() => localVectorPackId("space", "same-corpus", {}), /artifact identity/);
});

const htmlPage = bytes("<html>Sign in to Wi-Fi</html>");
const tokenizerJson = bytes('{"schema_version":1}');
const chunkBytes = bytes("abc");
const artifactBaseUrl = "https://example.invalid/model";
const manifestUrl = `${artifactBaseUrl}/manifest.json`;
const tokenizerUrl = `${artifactBaseUrl}/tokenizer.json`;
const chunkUrl = new URL("weights/chunk.bin", manifestUrl).href;
const unrelatedUrl = `${artifactBaseUrl}/other.bin`;

function webGpuManifest() {
  return {
    schema_version: 1,
    runtime: "custom",
    model_key: spec.modelKey,
    artifact_version: "0.2.0",
    max_sequence_length: 512,
    model: { hidden_size: 2 },
    source_revision: identity.modelRevision,
    q4_onnx_sha256: identity.modelSha256,
    tokenizer: {
      url: "tokenizer.json", byte_length: tokenizerJson.byteLength,
      canonical_json_sha256: digest(tokenizerJson),
    },
    tensors: {
      weight: { kind: "f32",
        data: { byte_length: 3, chunks: [{ byte_offset: 0, byte_length: 3, url: "weights/chunk.bin", sha256: digest(chunkBytes) }] },
      },
      quantized: { kind: "q4_onnx_matmul",
        qweight: { byte_length: 3, chunks: [{ byte_offset: 0, byte_length: 3, url: "weights/qweight.bin", sha256: digest(chunkBytes) }] },
        scales: { byte_length: 3, chunks: [{ byte_offset: 0, byte_length: 3, url: "weights/scales.bin", sha256: digest(chunkBytes) }] },
        zero_points: { byte_length: 3, chunks: [{ byte_offset: 0, byte_length: 3, url: "weights/zero.bin", sha256: digest(chunkBytes) }] },
      },
    },
  };
}

function scriptedArtifactCache(t, manifest, seeds = []) {
  const entries = new Map(seeds.map(([url, body]) => [url, new Response(body)]));
  const gets = new Map();
  const scripts = new Map();
  const previousCaches = globalThis.caches;
  globalThis.caches = { match: async request => entries.get(request.url)?.clone(), open: async () => ({
    match: async (request) => entries.get(request.url)?.clone(),
    delete: async (request) => entries.delete(request.url),
    put: async (request, response) => { entries.set(request.url, response.clone()); },
    keys: async () => [...entries.keys()].map((url) => ({ url })),
  }) };
  t.after(() => {
    if (previousCaches === undefined) delete globalThis.caches;
    else globalThis.caches = previousCaches;
  });
  t.mock.method(console, "warn", () => {});
  t.mock.method(globalThis, "fetch", async (request) => {
    assert.equal(request.cache, "reload");
    if (request.url === manifestUrl) return new Response(JSON.stringify(manifest));
    gets.set(request.url, (gets.get(request.url) || 0) + 1);
    const queue = scripts.get(request.url) || [];
    const body = queue.length > 1 ? queue.shift() : queue[0];
    assert.ok(body, `no scripted body for ${request.url}`);
    return new Response(body);
  });
  return {
    entries,
    gets: (url) => gets.get(url) || 0,
    pin(url, bodies) { scripts.set(url, bodies.slice()); },
  };
}

const webSpec = {
  ...spec,
  label: "Test model",
  customRuntime: { ...spec.customRuntime, artifactBaseUrl },
};

test("a rejected tokenizer or chunk is not reused from Cache Storage", async (t) => {
  assert.equal(htmlPage.byteLength, 29);
  const manifest = webGpuManifest();
  const cache = scriptedArtifactCache(t, manifest, [[unrelatedUrl, chunkBytes]]);
  const plan = await describeModel(webSpec, "webgpu");
  const read = installer(await caches.open());
  cache.pin(tokenizerUrl, [htmlPage, tokenizerJson]);
  const decoder = { jbotciF2LlmTokenizerLoad: (buffer) => new TextDecoder().decode(buffer) };
  await assert.rejects(loadF2LlmTokenizer(webSpec, decoder, plan, read), /length mismatch|SHA-256 mismatch/);
  assert.equal(cache.entries.has(tokenizerUrl), false);
  assert.equal(cache.gets(tokenizerUrl), 1);
  const loaded = await loadF2LlmTokenizer(webSpec, decoder, plan, read);
  assert.equal(loaded, '{"schema_version":1}');
  assert.equal(cache.gets(tokenizerUrl), 2);
  await loadF2LlmTokenizer(webSpec, decoder, plan, read);
  assert.equal(cache.gets(tokenizerUrl), 2);
  assert.equal(digest(await cache.entries.get(tokenizerUrl).arrayBuffer()), digest(tokenizerJson));

  cache.pin(chunkUrl, [htmlPage, chunkBytes]);
  const source = modelArtifactSource(plan, read);
  await source.fetchArrayBuffer(manifestUrl, "manifest");
  await assert.rejects(source.fetchArrayBuffer(chunkUrl, "chunk"), /length mismatch|SHA-256 mismatch/);
  assert.equal(cache.entries.has(chunkUrl), false);
  assert.equal(cache.gets(chunkUrl), 1);
  assert.equal(digest(await source.fetchArrayBuffer(chunkUrl, "chunk")), digest(chunkBytes));
  assert.equal(cache.gets(chunkUrl), 2);
  assert.equal(digest(await source.fetchArrayBuffer(chunkUrl, "chunk")), digest(chunkBytes));
  assert.equal(cache.gets(chunkUrl), 2);
  for (const path of ["weights/qweight.bin", "weights/scales.bin", "weights/zero.bin"]) {
    const url = new URL(path, manifestUrl).href;
    cache.pin(url, [htmlPage, chunkBytes]);
    await assert.rejects(source.fetchArrayBuffer(url, path), /length mismatch|SHA-256 mismatch/);
    assert.equal(cache.entries.has(url), false);
    assert.equal(digest(await source.fetchArrayBuffer(url, path)), digest(chunkBytes));
    assert.equal(cache.gets(url), 2);
  }
  await assert.rejects(source.fetchArrayBuffer("https://example.invalid/other/manifest.json"), /Unknown model path/);
  assert.equal(await source.fetchArrayBuffer(manifestUrl), plan.bytes);
  assert.equal(cache.gets(chunkUrl), 2);
  assert.equal(cache.entries.has(unrelatedUrl), true);

  const seeded = scriptedArtifactCache(t, manifest, [
    [tokenizerUrl, htmlPage],
    [chunkUrl, htmlPage],
    [unrelatedUrl, chunkBytes],
  ]);
  seeded.pin(tokenizerUrl, [tokenizerJson]);
  seeded.pin(chunkUrl, [chunkBytes]);
  const seededRead = installer(await caches.open());
  const seededLoad = await loadF2LlmTokenizer(webSpec, decoder, plan, seededRead);
  assert.equal(seededLoad, '{"schema_version":1}');
  assert.equal(seeded.gets(tokenizerUrl), 1);
  const seededSource = modelArtifactSource(plan, seededRead);
  await seededSource.fetchArrayBuffer(manifestUrl, "manifest");
  assert.equal(digest(await seededSource.fetchArrayBuffer(chunkUrl, "chunk")), digest(chunkBytes));
  assert.equal(seeded.gets(chunkUrl), 1);
  assert.equal(seeded.entries.has(unrelatedUrl), true);
});
