import assert from "node:assert/strict";
import test from "node:test";
import { fixture, ids } from "./embedding-model-fixture.mjs";

const code = {
  "not-installed": "embedding-pack-absent", missing: "embedding-pack-absent", unavailable: "embedding-model-storage-unavailable",
  outdated: "embedding-index-needs-update", damaged: "embedding-index-needs-update",
  "check-error": "embedding-model-check-failed",
};
function hit(result) {
  assert.deepEqual(result.hits, [{ id: 0, score: 1 }]);
  assert.equal(result.message, null);
}
async function ready(f, w) {
  for (const id of ids) {
    hit(await w.search(id));
    assert.deepEqual(f.reads, id === ids[0] ? Object.values(f.paths) : []);
    f.passive(id === ids[0] ? f.manifestUrls : []);
  }
}
async function refuse(f, w, state, manifests = f.manifestUrls, cause) {
  for (const id of ids) {
    const result = await w.search(id);
    if (state === "outdated") assert.deepEqual(f.reads, []);
    f.passive(manifests);
    assert.deepEqual(result.hits, []);
    assert.equal(result.error.code, code[state]);
    assert.equal(result.error.reason, state);
    if (cause) assert.match(result.message, cause);
  }
  const status = await w.status();
  if (state === "outdated") assert.deepEqual(f.reads, []);
  f.passive(manifests);
  assert.equal(status.modelFiles.state, state);
  if (cause) assert.match(status.modelFiles.cause, cause);
}
async function repair(f, w, urls) {
  const status = await w.setup();
  assert.deepEqual(f.requests, [...f.manifestUrls, ...urls].map(url => "GET " + url).concat(f.catalog));
  assert.deepEqual(f.mutations, ["open", ...urls.map(url => "put " + url)]);
  assert.deepEqual(f.reads, Object.values(f.paths));
  assert.equal(status.modelFiles.state, "ready");
  f.reset();
  await ready(f, await f.open());
}

for (const size of [80, 160, 330]) {
  for (const gpu of [true, false]) {
    for (const local of [true, false]) {
      test(`live ${size}M ${gpu ? "WebGPU" : "WASM"} ${local ? "local" : "remote"} survives activation`, async () => {
        const f = await fixture({ size, gpu, local, record: local });
        const snapshot = structuredClone(f.db.maps);
        await f.activate();
        const w = await f.open();
        await ready(f, w);
        assert.deepEqual(f.db.maps, snapshot);
        const status = await w.status();
        assert.equal(status.effectiveModelKey, f.modelKey);
        assert.equal(status.status, "ready");
        assert.equal(status.modelFiles.state, "ready");
        assert.equal(f.opens.length, 1);
        f.passive();
      });
    }
  }
}
for (const gpu of [false, true]) {
  test(`legacy 80M keys on ${gpu ? "WebGPU" : "WASM"}`, async () => {
    const f = await fixture({ gpu, legacy: true });
    const snapshot = structuredClone(f.db.maps);
    await f.activate();
    await ready(f, await f.open());
    assert.deepEqual(f.db.maps, snapshot);
  });
  for (const name of gpu ? ["tokenizer", "data", "qweight", "scales", "zero_points"] : ["tokenizer", "onnx"]) {
    for (const state of ["missing", "damaged"]) {
      test(`${gpu ? "WebGPU" : "WASM"} ${state} ${name} waits for setup`, async () => {
        const f = await fixture({ gpu });
        const url = f.paths[name];
        if (state === "missing") f.entries.delete(url);
        else f.entries.set(url, new ArrayBuffer(f.entries.get(url).byteLength));
        const w = await f.open();
        await refuse(f, w, state);
        await repair(f, w, [url]);
      });
    }
  }
}

for (const field of ["revision", "weights"]) {
  for (const move of [false, true]) {
    test(`changed ${field} at ${move ? "new" : "old"} path precedes payload access`, async () => {
      const f = await fixture({ record: false });
      if (field === "revision") f.artifact.source_revision = "new";
      else f.fallback.model_sha256 = f.artifact.q4_onnx_sha256 = "a".repeat(64);
      if (move) f.artifact.tokenizer.url = "new-tokenizer.json";
      const snapshot = structuredClone(f.entries);
      await refuse(f, await f.open(), "outdated");
      assert.deepEqual(f.entries, snapshot);
    });
  }
}
for (const field of ["tokenizerSha256", "artifactManifestSha256"]) {
  for (const key of ["pack", "modelRuntime"]) {
    test(`changed ${key} ${field} requires Update`, async () => {
      const f = await fixture({ local: key === "pack" });
      f.db.maps.get("meta").get(f.key(key)).modelIdentity[field] = "b".repeat(64);
      await refuse(f, await f.open(), "outdated");
    });
  }
}
test("failed manual replacement keeps the old bytes", async () => {
  const f = await fixture();
  f.fallback.model_sha256 = f.artifact.q4_onnx_sha256 = "b".repeat(64);
  const snapshot = structuredClone(f.entries);
  await assert.rejects((await f.open()).setup(), /SHA-256 mismatch/);
  assert.deepEqual(f.entries, snapshot);
  assert.deepEqual(f.mutations, ["open"]);
});

test("warm eviction, manual repair, cold eviction and complete site loss", async () => {
  const f = await fixture();
  const w = await f.open();
  hit(await w.search());
  f.reset();
  f.entries.clear();
  hit(await w.search());
  f.passive([]);
  assert.equal((await w.status()).modelFiles.state, "missing");
  f.passive();
  await repair(f, w, Object.values(f.paths));
  assert.equal(f.queries.filter(q => q === "query").length, 4);
  f.entries.clear();
  await refuse(f, await f.open(), "missing");
  for (const map of f.db.maps.values()) map.clear();
  await refuse(f, await f.open(), "not-installed", []);
});

for (const mode of ["absent", "getter", "denied"]) {
  test(`storage ${mode} blocks access even without a pack`, async () => {
    const f = await fixture();
    const deny = () => { throw new DOMException("blocked", "SecurityError"); };
    if (mode === "absent") delete globalThis.caches;
    if (mode === "getter") Object.defineProperty(globalThis, "caches", { configurable: true, get: deny });
    if (mode === "denied") f.storage.has = f.storage.open = f.storage.match = async () => deny();
    const w = await f.open();
    await refuse(f, w, "unavailable", []);
    f.db.maps.get("meta").clear();
    await refuse(f, w, "unavailable", []);
    await assert.rejects(w.setup(), error => error.modelFiles.state === "unavailable");
    f.passive([]);
  });
}
test("open denial stops setup before any payload", async () => {
  const f = await fixture();
  f.storage.open = async () => { throw new DOMException("blocked", "SecurityError"); };
  await assert.rejects((await f.open()).setup(), error => error.modelFiles.state === "unavailable");
  f.passive([]);
});
for (const name of ["QuotaExceededError", "SecurityError"]) {
  test(`put failure ${name} stops setup and permits a retry`, async () => {
    const f = await fixture();
    f.entries.clear();
    f.hooks.put = () => { throw new DOMException("write failed", name); };
    const w = await f.open();
    await assert.rejects(w.setup(), error => error.modelFiles.state === (name === "SecurityError" ? "unavailable" : "quota"));
    assert.deepEqual(f.requests, [...f.manifestUrls, f.paths.tokenizer].map(url => "GET " + url));
    assert.equal(f.entries.size, 0);
    assert.equal(f.opens.length, 0);
    f.reset();
    const status = await w.status();
    assert.equal(status.lastSetupModelFiles.state, name === "SecurityError" ? "unavailable" : "quota");
    f.passive();
    delete f.hooks.put;
    await repair(f, w, Object.values(f.paths));
  });
}

test("another worker updates during one search without replay", async () => {
  const f = await fixture({ gpu: true });
  const w = await f.open();
  hit(await w.search());
  f.reset();
  const held = Promise.withResolvers(), started = Promise.withResolvers();
  f.hooks.embed = async ([text]) => {
    if (text === "query") { started.resolve(); await held.promise; }
  };
  const first = w.search();
  await started.promise;
  f.passive([]);
  f.artifact.source_revision = "new";
  await (await f.open()).setup();
  held.resolve();
  hit(await first);
  f.reset();
  await ready(f, w);
  assert.deepEqual(f.opens, ["revision", "new", "new"]);
  assert.equal(f.queries.filter(q => q === "query").length, 4);
});

test("a WebGPU chunk disappears inside the Rust callback", async () => {
  const f = await fixture({ gpu: true });
  f.hooks.match = url => { if (url === f.paths.scales) f.entries.delete(url); };
  await refuse(f, await f.open(), "missing");
});

for (const [name, gpu, change, cause] of [
  ["offline", true, f => { f.hooks.manifest = () => { throw new Error("offline"); }; }, /offline/],
  ["wrong ONNX model", false, f => { f.fallback.model_key = "other"; }, /model_key/],
  ["missing digest", true, f => { delete f.artifact.tensors.quant.scales.chunks[0].sha256; }, /digest/],
  ["unknown path", true, f => { f.artifact.tokenizer.url = "../manifest.json"; }, /path/],
]) {
  test(`manifest check reports ${name} without repair`, async () => {
    const f = await fixture({ gpu });
    change(f);
    const snapshot = structuredClone(f.db.maps);
    const w = await f.open();
    await refuse(f, w, "check-error", f.manifestUrls, cause);
    assert.deepEqual(f.db.maps, snapshot);
    await assert.rejects(w.setup(), cause);
    assert.deepEqual(f.requests, f.manifestUrls.map(url => "GET " + url));
    assert.deepEqual(f.reads, []);
  });
}
test("three status polls during setup make no manifest requests", async () => {
  const f = await fixture();
  const held = Promise.withResolvers(), started = Promise.withResolvers();
  f.hooks.manifest = async () => { started.resolve(); await held.promise; };
  const w = await f.open(), polling = await f.open();
  const setup = w.setup();
  await started.promise;
  f.reset();
  for (let i = 0; i < 3; i++) assert.equal((await polling.status(true)).status, "loading-model");
  f.passive([]);
  held.resolve();
  await setup;
});

for (const mode of ["fresh", "removed", "getter", "open", "keys", "delete"]) {
  test(`no pack after ${mode} preserves the correct model diagnosis`, async () => {
    const f = await fixture({ size: 330, gpu: true });
    const w = await f.open();
    const meta = f.db.maps.get("meta");
    const deny = () => { throw new DOMException("blocked", "SecurityError"); };
    if (mode === "fresh") meta.clear();
    if (mode === "getter") Object.defineProperty(globalThis, "caches", { configurable: true, get: deny });
    if (mode === "open") f.storage.open = async () => deny();
    if (mode === "keys" || mode === "delete") {
      const open = f.storage.open;
      f.storage.open = async name => ({ ...await open(name), [mode]: async () => deny() });
    }
    const reply = mode === "fresh" ? await w.status() : await w.module.removeSelectedModel();
    assert.equal(f.db.maps.get("meta").has(f.key("pack")), false);
    assert.equal(reply.status, "not-installed");
    if (mode === "fresh" || mode === "removed") {
      assert.equal(reply.detail, mode === "fresh" ? "No browser embedding index is installed."
        : "330 model files and vector index were removed.");
      assert.equal(reply.modelFiles.state, "not-installed");
      f.reset();
      await refuse(f, w, "not-installed", []);
    } else {
      assert.equal(reply.modelFiles.state, "unavailable");
      Object.defineProperty(globalThis, "caches", { configurable: true, value: f.storage });
      assert.equal((await w.status()).modelFiles.state, "not-installed");
    }
  });
}

test("Remove clears the legacy 80M installation even with blocked storage", async () => {
  const f = await fixture({ legacy: true });
  delete globalThis.caches;
  const w = await f.open();
  const reply = await w.module.removeSelectedModel();
  assert.equal(reply.modelFiles.state, "unavailable");
  assert.equal(reply.status, "not-installed");
  assert.equal(f.db.maps.get("meta").has("pack"), false);
  assert.equal(f.db.maps.get("meta").has("modelRuntime"), false);
});

for (const name of ["SecurityError", "NotAllowedError", "UnknownError", "InvalidStateError", "QuotaExceededError"]) {
  test(`database ${name} preserves the distinction between denial and failure`, async () => {
    const f = await fixture();
    const w = await f.open();
    const failure = new DOMException("database failure", name);
    f.db.transaction = () => { throw failure; };
    if (!["SecurityError", "NotAllowedError"].includes(name)) {
      await assert.rejects(w.status(), failure);
      for (const id of ids) await assert.rejects(w.search(id), failure);
      if (name !== "UnknownError") return;
      f.storage.has = async () => { throw new DOMException("denied", "SecurityError"); };
    }
    await refuse(f, w, "unavailable", []);
  });
}

for (const id of ids) {
  for (const condition of ["absent", "stale"]) {
    test(`denied cache takes precedence over ${condition} ${id}`, async () => {
      const f = await fixture({ gpu: true });
      const w = await f.open();
      const other = ids.find(key => key !== id);
      hit(await w.search(other));
      f.passive();
      const identity = { inputHash: "new", inputFormatVersion: "format", corpora: Object.fromEntries(
        ids.map(key => [key, { inputHash: key + (key === id ? "-1" : "-0"), rowCount: 1 }])) };
      if (condition === "absent") delete f.db.maps.get("meta").get(f.key("pack")).corpora[id];
      const has = f.storage.has;
      f.storage.has = async () => { throw new DOMException("denied", "SecurityError"); };
      const search = (worker, key) => worker.module.search(identity, key, "query", 1, "[]", false);
      assert.equal((await search(w, id)).error.code, code.unavailable);
      hit(await search(w, other));
      const cold = await f.open();
      assert.equal((await search(cold, other)).error.code, code.unavailable);
      const denied = await w.module.status(identity);
      assert.equal(denied.modelFiles.state, "unavailable");
      assert.equal(denied.corpora[id], condition);
      assert.equal(denied.corpora[other], "verified-current");
      f.passive([]);
      f.storage.has = has;
      assert.equal((await w.module.status(identity)).modelFiles.state, "ready");
      f.passive();
    });
  }
}

test("a pack without word types gives a structured refusal", async () => {
  const f = await fixture({ kind: null });
  const w = await f.open();
  const result = await w.search(ids[0], ["gismu"]);
  assert.match(result.message, /word-type metadata/);
  assert.equal(result.error?.code, "embedding-kind-metadata-absent");
  f.storage.has = async () => { throw new DOMException("denied", "SecurityError"); };
  assert.equal((await w.search(ids[0], ["gismu"])).error.code, code.unavailable);
  f.passive([]);
});

for (const name of ["SecurityError", "InvalidStateError"]) {
  test(`a corpus read failing with ${name} is not a stale pack`, async () => {
    const f = await fixture();
    const w = await f.open();
    const transaction = f.db.transaction.bind(f.db);
    const error = new DOMException("cannot read blobs", name);
    f.db.transaction = (store, mode) => {
      if (store === "blobs") throw error;
      return transaction(store, mode);
    };
    if (name === "SecurityError") await refuse(f, w, "unavailable", []);
    else {
      await assert.rejects(w.search(), error);
      await assert.rejects(w.status(), error);
      f.passive([]);
    }
  });
}

for (const event of ["close", "versionchange", "transaction", "clear"]) {
  test(`warm search reopens IndexedDB after ${event}`, async () => {
    const f = await fixture();
    const w = await f.open();
    hit(await w.search());
    f.passive();
    const old = f.connections.at(-1);
    const before = f.connections.length;
    if (event === "versionchange") {
      old.onversionchange?.();
      assert.equal(old.closed, true);
    } else {
      old.close();
      if (event === "transaction") {
        await assert.rejects(w.search(), { name: "InvalidStateError" });
      } else {
        old.onclose?.();
      }
    }
    assert.equal(f.connections.length, before);
    if (event === "clear") {
      f.entries.clear();
      for (const map of f.db.maps.values()) map.clear();
      await refuse(f, w, "not-installed", []);
    } else {
      hit(await w.search());
      old.onclose?.();
      hit(await w.search());
    }
    assert.equal(f.connections.length, before + 1);
    f.passive([]);
  });
}
