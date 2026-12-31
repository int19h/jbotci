import assert from "node:assert/strict";
import { createHash } from "node:crypto";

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
function corpus(id, generation = 0, kind = "gismu") {
  const items = [{ [id === "vlacku-en" ? "entry_index" : "chunk_index"]: 0, row: 0, kind, input_hash: `${id}-${generation}` }];
  const raw = new TextEncoder().encode(JSON.stringify(items)).buffer;
  const vectors = new Float32Array(generation ? [-1, 0] : [1, 0]).buffer;
  return { raw, vectors, manifest: { corpus_id: id, input_hash: `${id}-${generation}`, row_count: 1,
    dimensions: 2, items_url: `${id}/items.json`, items_sha256: hash(raw), vector_url: `${id}/vectors.f32`,
    vector_sha256: hash(vectors), vector_byte_len: vectors.byteLength } };
}
const manifest = { element_type: "f32le" };
async function install(w, db, data, previous, info, fetches = []) {
  const result = await w.installRemoteCorpus(data.manifest, manifest, previous, "root",
    async url => { fetches.push(url); return data.raw.slice(0); },
    async url => { fetches.push(url); return data.vectors.slice(0); },
    async key => { const value = db.maps.get("blobs").get(key); if (!value) throw new Error("evicted"); return value.slice(0); });
  await w.commitCorpus(info, result.record, result.rawItems, result.vectors, db);
  return result.record;
}

export { Database, corpus, hash, manifest, install };
