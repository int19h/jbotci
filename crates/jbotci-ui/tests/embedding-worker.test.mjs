import assert from "node:assert/strict";
import test from "node:test";
import { readFile } from "node:fs/promises";

globalThis.self = globalThis;

const {
  installPackForSetup,
  packCorpusCompatibilityIssue,
  searchPackCompatibilityError,
  statusDisplay,
} = await import("../assets/embedding-worker.js");

const currentIdentity = {
  inputHash: "current-aggregate-hash",
  inputFormatVersion: "jbotci-embedding-input-v1",
  corpora: {
    "vlacku-en": {
      inputHash: "current-dictionary-hash",
      rowCount: 3,
    },
    "cukta-cll": {
      inputHash: "current-cll-hash",
      rowCount: 2,
    },
  },
};

const stalePersistedPack = {
  inputHash: "stale-aggregate-hash",
  inputFormatVersion: currentIdentity.inputFormatVersion,
  corpora: {
    "vlacku-en": {
      inputHash: "stale-dictionary-hash",
      rowCount: 3,
      items: [{}, {}, {}],
    },
    "cukta-cll": {
      inputHash: "stale-cll-hash",
      rowCount: 2,
      items: [{}, {}],
    },
  },
};

test("stale persisted corpus identity is needs-update on every recovery path", () => {
  const issue = packCorpusCompatibilityIssue(stalePersistedPack, currentIdentity);
  assert.equal(issue?.field, "inputHash");

  for (const persistedStatus of [
    { status: "ready", detail: "cached" },
    { status: "checking", detail: "interrupted" },
    null,
  ]) {
    const display = statusDisplay(persistedStatus, stalePersistedPack, false, issue);
    assert.equal(display.status, "needs-update");
    assert.match(display.detail, /outdated/i);
    assert.equal(display.progress, null);
  }
});

test("stale persisted corpus identity produces a typed refused-search error", () => {
  const issue = packCorpusCompatibilityIssue(stalePersistedPack, currentIdentity);
  const response = searchPackCompatibilityError(issue);

  assert.deepEqual(response.hits, []);
  assert.equal(response.error.code, "embedding-index-needs-update");
  assert.equal(response.error.message, response.message);
  assert.match(response.message, /open settings and click update/i);
  assert.equal(response.error.compatibilityIssue.field, "inputHash");
});

test("automatic remote repair never falls back to browser-local indexing", async (t) => {
  const structuredMissReasons = [
    "catalog-unavailable",
    "no-compatible-vector-space",
    "manifest-unavailable",
    "manifest-incompatible",
    "corpus-manifest-incompatible",
  ];
  const remoteResults = structuredMissReasons.map((reason) => ({
    name: reason,
    expectedReason: reason,
    loadRemotePack: async () => ({
      loaded: false,
      reason,
      detail: { test: reason },
    }),
  }));
  remoteResults.push(
    {
      name: "download failure",
      expectedReason: "remote-update-failed",
      loadRemotePack: async () => {
        throw new Error("remote vector download failed");
      },
    },
  );

  for (const remoteResult of remoteResults) {
    await t.test(remoteResult.name, async () => {
      let localBuildCount = 0;
      const outcome = await installPackForSetup({
        allowBrowserLocalBuild: false,
        loadRemotePack: remoteResult.loadRemotePack,
        buildLocalPack: async () => {
          localBuildCount += 1;
        },
      });

      assert.equal(localBuildCount, 0);
      assert.equal(outcome.installed, false);
      assert.equal(outcome.status, "needs-update");
      assert.match(outcome.detail, /outdated/i);
      assert.equal(outcome.remoteReason, remoteResult.expectedReason);
    });
  }
});

test("explicit setup retains browser-local fallback after a remote miss", async () => {
  let localBuildCount = 0;
  const outcome = await installPackForSetup({
    allowBrowserLocalBuild: true,
    loadRemotePack: async () => ({
      loaded: false,
      reason: "catalog-unavailable",
      detail: null,
    }),
    buildLocalPack: async () => {
      localBuildCount += 1;
    },
  });

  assert.equal(localBuildCount, 1);
  assert.equal(outcome.installed, true);
});

const { parseEntryEligibility, rankHits, rankHitsFromScores, rankSearchResults } = await import("../assets/embedding-worker.js");

test("vote eligibility precedes the result limit in both browser rankers", () => {
  const count = 20;
  const items = Array.from({ length: 42 }, (_, row) => ({ id: row + 100, kind: "gismu" }));
  const scores = Float32Array.from(items, (_, row) => 42 - row);
  const eligibility = parseEntryEligibility(JSON.stringify({ eligible: items.slice(count + 1).map((item) => item.id), withoutVoteFilter: items.map((item) => item.id) }));
  for (const rank of [
    (limit, allowed) => rankHits(scores, [1], items, 1, limit, [], allowed),
    (limit, allowed) => rankHitsFromScores(scores, items, limit, [], allowed),
  ]) {
    assert.deepEqual(rank(count + 1, null).map((hit) => hit.id), items.slice(0, count + 1).map((item) => item.id));
    const result = rankSearchResults(rank, count + 1, eligibility);
    assert.deepEqual(result.hits.map((hit) => hit.id), items.slice(count + 1).map((item) => item.id));
    assert.equal(result.voteFilterProbe, null);
    assert.equal(result.message, null);
  }
});

test("word-type eligibility precedes the result limit", () => {
  const items = Array.from({ length: 42 }, (_, id) => ({ id, kind: id < 21 ? "cmavo" : "gismu" }));
  const scores = Float32Array.from(items, (_, row) => 42 - row);
  for (const hits of [rankHits(scores, [1], items, 1, 21, ["gismu"]), rankHitsFromScores(scores, items, 21, ["gismu"])]) {
    assert.deepEqual(hits.map((hit) => hit.id), items.slice(21).map((item) => item.id));
  }
});

test("empty filtered results carry one unfiltered probe for the notice", () => {
  const items = [{ id: 7, kind: "lujvo" }];
  const rank = (count, allowed) => rankHitsFromScores([1], items, count, [], allowed);
  const result = rankSearchResults(rank, 21, parseEntryEligibility('{"eligible":[],"withoutVoteFilter":[7]}'));
  assert.deepEqual(result.hits, []);
  assert.deepEqual(result.voteFilterProbe, { id: 7, score: 1 });
  assert.equal(result.message, null);
  const empty = rankSearchResults(rank, 21, parseEntryEligibility('{"eligible":[],"withoutVoteFilter":[]}'));
  assert.equal(empty.voteFilterProbe, null);
  assert.equal(empty.message, "No matches found.");
  for (const json of ['{}', '{"eligible":[-1],"withoutVoteFilter":[-1]}', '{"eligible":[1],"withoutVoteFilter":[]}']) {
    assert.throws(() => parseEntryEligibility(json));
  }
});

const attemptWorkerUrl = new URL("../assets/embedding-worker.js", import.meta.url);
const attemptWorkerSource = (await readFile(attemptWorkerUrl, "utf8")).replaceAll(
  "import.meta.url",
  JSON.stringify(attemptWorkerUrl.href),
);

const attemptHarness = `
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

async function loadAttemptWorker() {
  const previousIndexedDb = globalThis.indexedDB;
  const moduleUrl = `data:text/javascript;base64,${Buffer.from(
    `const self = { postMessage() {}, location: { href: "https://fixture.invalid/embedding-worker.js" } };\n${attemptWorkerSource}\n${attemptHarness}\n// worker ${Math.random()}`,
  ).toString("base64")}`;
  const worker = await import(moduleUrl);
  return {
    worker,
    restore() {
      if (previousIndexedDb === undefined) {
        delete globalThis.indexedDB;
      } else {
        globalThis.indexedDB = previousIndexedDb;
      }
    },
  };
}

test("a rejected model load and database open can run again", async () => {
  const { worker, restore } = await loadAttemptWorker();
  try {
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
  } finally {
    restore();
  }
});

test("a failed model load drops runtime recorded by that attempt", async () => {
  const { worker, restore } = await loadAttemptWorker();
  try {
    const load = worker.loadSharedModel();
    worker.setPartialRuntime({ partial: true });
    const offline = new Error("offline");
    worker.rejectModel(0, offline);
    await assert.rejects(load, (error) => error === offline);
    assert.equal(worker.readRuntime(), null);
  } finally {
    restore();
  }
});

test("a late rejection does not drop the attempt that replaced it", async () => {
  const { worker, restore } = await loadAttemptWorker();
  try {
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
  } finally {
    restore();
  }
});
