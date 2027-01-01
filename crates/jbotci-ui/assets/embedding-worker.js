const MODEL_CACHE_NAME = "jbotci-f2llm-models-v1";
const DEFAULT_ORT_MODULE_URL = new URL("./ort/ort.wasm.min.mjs", import.meta.url).href;
const DEFAULT_ORT_WASM_MJS_URL = new URL("./ort/ort-wasm-simd-threaded.mjs", import.meta.url).href;
const DEFAULT_ORT_WASM_URL = new URL("./ort/ort-wasm-simd-threaded.wasm", import.meta.url).href;
let mainModuleUrl = null;
let mainModulePromise = null;
let ortModuleUrl = DEFAULT_ORT_MODULE_URL;
let ortWasmMjsUrl = DEFAULT_ORT_WASM_MJS_URL;
let ortWasmUrl = DEFAULT_ORT_WASM_URL;
let ortModulePromise = null;
const DB_NAME = "jbotci-embeddings-v1";
const META_STORE = "meta";
const BLOB_STORE = "blobs";
const DEFAULT_REMOTE_BASE_URL = "https://assets.jbotci.app/embeddings/web/v1";
const LOG_PREFIX = "[jbotci embeddings worker]";
const LOCAL_VECTOR_CHUNK_ROWS = 256;
const NEEDS_UPDATE_STATUS = "needs-update";
const NEEDS_UPDATE_ERROR_CODE = "embedding-index-needs-update";
const NEEDS_UPDATE_DETAIL =
  "Embedding index is outdated for the current dictionary and CLL. Update semantic search before searching.";
const NEEDS_UPDATE_SEARCH_MESSAGE =
  "Semantic search index is outdated. Open Settings and click Update.";
const ACTIVE_SETUP_STATUSES = new Set([
  "checking",
  "downloading-index",
  "downloading-model",
  "indexing",
  "loading-model",
]);

let modelCatalog = null;
let selectedModelKey = null;
let activeModelKey = null;
let activeRuntimeMode = "webgpu";
let lastWebGpuAvailable = null;
let appModuleReadyModulePromise = null;
let modelCatalogModulePromise = null;
let modelLoadPromise = null;
let modelRuntime = null;
let dbPromise = null;
let currentDb = null;
let setupInProgress = false;
let debugLoggingEnabled = false;
const vectorCache = new Map();
const downloadingCorpora = new Set();

function logInfo(message, detail = null) {
  if (!debugLoggingEnabled) {
    return;
  }
  if (detail === null) {
    console.info(`${LOG_PREFIX} ${message}`);
  } else {
    console.info(`${LOG_PREFIX} ${message}`, detail);
  }
}

function logWarn(message, detail = null) {
  if (detail === null) {
    console.warn(`${LOG_PREFIX} ${message}`);
  } else {
    console.warn(`${LOG_PREFIX} ${message}`, detail);
  }
}

function logError(message, detail = null) {
  if (detail === null) {
    console.error(`${LOG_PREFIX} ${message}`);
  } else {
    console.error(`${LOG_PREFIX} ${message}`, detail);
  }
}

self.onmessage = async (event) => {
  const { kind, id, type, payload, mainModuleUrl: warmMainModuleUrl } = event.data || {};
  const forceWasm = payload?.forceWasm === true;
  try {
    await configureWorkerContext(payload, warmMainModuleUrl);
    if (kind === "warm") {
      self.postMessage({ kind: "ready", ok: true });
      return;
    }
    await resolveActiveModel(forceWasm);
    let value;
    if (type === "status") {
      value = await status(
        payload?.corpusIdentityJson,
        payload?.setupActive === true,
      );
    } else if (type === "setup") {
      value = await setup(
        payload?.corpusJson || "{}",
        normalizeRemoteBaseUrl(payload?.remoteBaseUrl),
        forceWasm,
      );
    } else if (type === "remove") {
      if (selectedModelKey && activeModelKey && selectedModelKey !== activeModelKey) {
        value = await status(payload?.corpusIdentityJson, false);
      } else {
        value = await removeSelectedModel();
      }
    } else if (type === "search") {
      value = await search(
        payload?.corpusIdentityJson,
        payload?.corpusId,
        payload?.query,
        payload?.limit || 0,
        payload?.kindFiltersJson || "[]",
        forceWasm,
        payload?.entryEligibilityJson || "null",
      );
    } else {
      throw new Error(`unknown embedding worker request: ${type}`);
    }
    self.postMessage({ id, ok: true, value });
  } catch (error) {
    logError("request failed", {
      type,
      error: errorMessage(error),
    });
    if (kind === "warm") {
      self.postMessage({
        kind: "ready",
        ok: false,
        moduleImportFailed: error?.moduleImportFailed === true,
        error: error instanceof Error ? error.message : String(error),
      });
      return;
    }
    self.postMessage({
      id,
      ok: false,
      error: error instanceof Error ? error.message : String(error),
      moduleImportFailed: error?.moduleImportFailed === true,
      retryWithWasm: false,
      ...(error?.modelFiles ? { modelFiles: error.modelFiles } : {}),
      ...(error?.fatal === true ? { fatal: true } : {}),
    });
  }
};

async function configureWorkerContext(payload, fallbackMainModuleUrl = null) {
  setDebugLogging(payload?.debug === true);
  setMainModuleUrl(payload?.mainModuleUrl || fallbackMainModuleUrl);
  await setModelCatalog(payload?.modelCatalog);
  setOrtAssets(payload?.ortModuleUrl, payload?.ortWasmMjsUrl, payload?.ortWasmUrl);
  setSelectedModel(payload?.modelKey);
}

function activeModelSpec() {
  const key = activeModelKey || selectedModelKey || defaultModelKey();
  return modelSpecForKey(key);
}

function modelSpecForKey(modelKey) {
  const key = typeof modelKey === "string" && modelKey.trim().length > 0
    ? modelKey.trim()
    : defaultModelKey();
  const spec = requireModelCatalog().models[key];
  if (!spec) {
    throw new Error(`unsupported browser embedding model key: ${key}`);
  }
  return spec;
}

function defaultModelKey() {
  return requireModelCatalog().defaultDesktopModelKey;
}

function fallbackModelSpec() {
  return modelSpecForKey(requireModelCatalog().wasmFallbackModelKey);
}

function activeOutputPooling() {
  return activeModelSpec().outputPooling;
}

function requireModelCatalog() {
  if (modelCatalog === null) {
    throw new Error("embedding worker did not receive a model catalog");
  }
  return modelCatalog;
}

function setDebugLogging(enabled) {
  debugLoggingEnabled = enabled === true;
}

async function setModelCatalog(catalog) {
  const { validateModelCatalog } = await modelCatalogModule();
  const normalized = validateModelCatalog(catalog, "embedding worker modelCatalog");
  if (modelCatalog !== null && JSON.stringify(modelCatalog) === JSON.stringify(normalized)) {
    return;
  }
  if (setupInProgress) {
    throw new Error("cannot change browser embedding model catalog while setup is active");
  }
  modelCatalog = normalized;
  if (selectedModelKey !== null && !modelCatalog.models[selectedModelKey]) {
    selectedModelKey = null;
  }
  if (activeModelKey !== null && !modelCatalog.models[activeModelKey]) {
    activeModelKey = null;
  }
  modelLoadPromise = null;
  modelRuntime = null;
  vectorCache.clear();
  logInfo("configured embedding model catalog", {
    modelKeys: Object.keys(modelCatalog.models),
    fallbackModelKey: modelCatalog.wasmFallbackModelKey,
  });
}

function setSelectedModel(modelKey) {
  const spec = modelSpecForKey(modelKey);
  if (spec.modelKey === selectedModelKey) {
    return spec;
  }
  if (setupInProgress) {
    throw new Error("cannot change browser embedding model while setup is active");
  }
  selectedModelKey = spec.modelKey;
  logInfo("selected embedding model changed", {
    modelKey: spec.modelKey,
    label: spec.label,
  });
  return spec;
}

async function resolveActiveModel(forceWasm = false) {
  const selected = modelSpecForKey(selectedModelKey);
  const webGpuAvailable = !forceWasm && await hasUsableWebGpu();
  lastWebGpuAvailable = webGpuAvailable;
  const effective = webGpuAvailable ? selected : fallbackModelSpec();
  const runtimeMode = webGpuAvailable ? "webgpu" : "wasm";
  if (effective.modelKey === activeModelKey && runtimeMode === activeRuntimeMode) {
    return effective;
  }
  if (setupInProgress) {
    throw new Error("cannot change browser embedding runtime while setup is active");
  }
  activeModelKey = effective.modelKey;
  activeRuntimeMode = runtimeMode;
  modelLoadPromise = null;
  modelRuntime = null;
  vectorCache.clear();
  logInfo("active embedding model resolved", {
    selectedModelKey: selected.modelKey,
    activeModelKey,
    runtimeMode,
    webGpuAvailable,
  });
  return effective;
}

function setMainModuleUrl(moduleUrl) {
  if (typeof moduleUrl !== "string" || moduleUrl.trim().length === 0) {
    throw new Error("embedding worker did not receive the app module URL");
  }
  const nextUrl = new URL(moduleUrl, self.location.href).href;
  if (mainModuleUrl === nextUrl) {
    return;
  }
  if (setupInProgress) {
    throw new Error("cannot change embedding app module URL while setup is active");
  }
  mainModuleUrl = nextUrl;
  appModuleReadyModulePromise = null;
  modelCatalogModulePromise = null;
  mainModulePromise = null;
  modelLoadPromise = null;
  modelRuntime = null;
  vectorCache.clear();
  logInfo("configured embedding app module", { mainModuleUrl });
}

function appModuleReadyModule() {
  if (appModuleReadyModulePromise === null) {
    appModuleReadyModulePromise = import(versionedSiblingModuleUrl("app-module-ready.js"))
      .catch((error) => {
        throw moduleImportFailure(error);
      });
  }
  return appModuleReadyModulePromise;
}

function modelCatalogModule() {
  if (modelCatalogModulePromise === null) {
    modelCatalogModulePromise = import(versionedSiblingModuleUrl("model-catalog.js"))
      .catch((error) => {
        throw moduleImportFailure(error);
      });
  }
  return modelCatalogModulePromise;
}

function versionedSiblingModuleUrl(moduleName) {
  if (mainModuleUrl === null) {
    throw new Error("embedding worker did not receive the app module URL");
  }
  const url = new URL(moduleName, import.meta.url);
  const versionSource = new URL(mainModuleUrl, self.location.href);
  url.searchParams.set(
    "jbotci-app",
    versionSource.pathname.split("/").pop() || versionSource.href,
  );
  return url.href;
}

function setOrtAssets(moduleUrl, wasmMjsUrl, wasmUrl) {
  if (typeof moduleUrl !== "string" || moduleUrl.trim().length === 0) {
    return;
  }
  if (typeof wasmMjsUrl !== "string" || wasmMjsUrl.trim().length === 0) {
    return;
  }
  if (typeof wasmUrl !== "string" || wasmUrl.trim().length === 0) {
    return;
  }
  const nextModuleUrl = new URL(moduleUrl, globalThis.location.href).href;
  const nextWasmMjsUrl = new URL(wasmMjsUrl, globalThis.location.href).href;
  const nextWasmUrl = new URL(wasmUrl, globalThis.location.href).href;
  if (
    ortModuleUrl === nextModuleUrl
    && ortWasmMjsUrl === nextWasmMjsUrl
    && ortWasmUrl === nextWasmUrl
  ) {
    return;
  }
  if (setupInProgress) {
    throw new Error("cannot change ONNX Runtime Web assets while setup is active");
  }
  ortModuleUrl = nextModuleUrl;
  ortWasmMjsUrl = nextWasmMjsUrl;
  ortWasmUrl = nextWasmUrl;
  ortModulePromise = null;
  if (activeRuntimeMode === "wasm") {
    modelLoadPromise = null;
    modelRuntime = null;
  }
  logInfo("configured ONNX Runtime Web assets", {
    ortModuleUrl,
    ortWasmMjsUrl,
    ortWasmUrl,
  });
}

function normalizeRemoteBaseUrl(remoteBaseUrl) {
  if (typeof remoteBaseUrl !== "string" || remoteBaseUrl.trim().length === 0) {
    return DEFAULT_REMOTE_BASE_URL;
  }
  const trimmed = remoteBaseUrl.trim();
  return trimmed === "/" ? "" : trimmed.replace(/\/+$/, "");
}

function remotePackUrl(remoteBaseUrl, path) {
  return `${remoteBaseUrl}/${path.replace(/^\/+/, "")}`;
}

function corpusSummary(corpus) {
  return {
    modelKey: corpus?.modelKey || null,
    sourceModelKey: corpus?.sourceModelKey || null,
    inputFormatVersion: corpus?.inputFormatVersion || null,
    inputHash: shortHash(corpus?.inputHash),
    dictionaryHash: shortHash(corpus?.dictionaryHash),
    cllHash: shortHash(corpus?.cllHash),
    dictionaryRows: Array.isArray(corpus?.dictionary) ? corpus.dictionary.length : null,
    cllRows: Array.isArray(corpus?.cll) ? corpus.cll.length : null,
  };
}

function packSummary(pack) {
  if (!pack) {
    return null;
  }
  return {
    source: pack.source || null,
    packId: pack.packId || null,
    modelKey: pack.modelKey || null,
    inputHash: shortHash(pack.inputHash),
    vectorSpaceKey: pack.vectorSpaceKey || null,
    pooling: pack.pooling || null,
    maxWindowTokens: pack.maxWindowTokens || null,
    corpora: Object.fromEntries(Object.entries(pack.corpora || {}).map(([id, corpus]) => [
      id,
      {
        inputHash: shortHash(corpus?.inputHash),
        rowCount: corpus?.rowCount || null,
        dimensions: corpus?.dimensions || null,
      },
    ])),
  };
}

async function setup(corpusJson, remoteBaseUrl, forceWasm) {
  const spec = activeModelSpec();
  if (setupInProgress) {
    logInfo("setup request ignored because setup is already active");
    const corpusIdentity = corpusIdentityFromCorpus(normalizeCorpus(JSON.parse(corpusJson)));
    return status(corpusIdentity);
  }
  setupInProgress = true;
  let corpusIdentity;
  try {
    await deleteModelMeta("lastSetupFailure");
    const corpus = normalizeCorpus(JSON.parse(corpusJson));
    corpusIdentity = corpusIdentityFromCorpus(corpus);
    logInfo("setup started", {
      modelKey: spec.modelKey,
      modelLabel: spec.label,
      remoteBaseUrl,
      corpus: corpusSummary(corpus),
    });
    await checkQuota(forceWasm);
    await updateStatus("loading-model", `Downloading or opening ${spec.label}.`);
    const loaded = await installModel(forceWasm);
    logInfo("query model ready", { runtime: activeQueryRuntime() });
    await checkQuota(forceWasm);
    await updateStatus("checking", "Looking for a vector pack.");
    const remoteAttempt = await loadRemotePackIfAvailable(corpus, remoteBaseUrl);
    if (!remoteAttempt.loaded) {
      if (spec.browserLocalIndexing === false) {
        throw new Error(
          `${spec.label} requires a compatible prebuilt remote vector pack; ${remoteAttempt.reason}.`,
        );
      }
      logWarn("remote vector pack unavailable; falling back to browser-local indexing", remoteAttempt);
      await buildLocalPack(corpus, loaded);
    }
    const pack = await getModelMeta("pack");
    logInfo("setup finished", {
      pack: packSummary(pack),
    });
    await deleteModelMeta("lastSetupFailure");
  } catch (error) {
    const reason = errorMessage(error);
    try {
      await putModelMeta("lastSetupFailure", { reason, modelFiles: error.modelFiles ?? null });
    } catch (storageError) {
      logWarn("could not save the setup failure", errorMessage(storageError));
    }
    throw error;
  } finally {
    setupInProgress = false;
  }
  return status(corpusIdentity, false, { state: "ready" });
}

async function status(corpusIdentityJson = null, setupActive = false, knownModelFiles = null) {
  const spec = activeModelSpec();
  const states = {};
  let meta, lastSetupFailure, pack = null, storedModelRuntime = null, compatibilityIssue = null;
  try {
    meta = activeStatusMeta(await getModelMeta("status"));
    ({ pack, stored: storedModelRuntime } = await installationMetadata());
    lastSetupFailure = await getModelMeta("lastSetupFailure");
    // Removal may keep the pack without supplying a current corpus identity.
    const identity = pack && corpusIdentityJson != null ? normalizeCorpusIdentity(corpusIdentityJson) : null;
    if (pack) compatibilityIssue = packCompatibilityIssue(pack, identity);
    for (const id of ["vlacku-en", "cukta-cll"]) states[id] = (await corpusState(pack, identity, id)).kind;
  } catch (error) {
    knownModelFiles = await storageProblem(error);
  }
  const modelFiles = knownModelFiles ?? (setupActive || setupInProgress
    ? null : await checkModelFiles(spec, pack, storedModelRuntime));
  const indexBytes = await packIndexBytes(pack);
  const requiresUpdate = compatibilityIssue !== null || Object.values(states).includes("stale");
  const display = statusDisplay(meta, pack, setupActive, requiresUpdate);
  return {
    status: display.status,
    modelFiles,
    corpora: states,
    detail: display.detail,
    lastSetupFailure: lastSetupFailure?.reason ?? null,
    lastSetupModelFiles: lastSetupFailure?.modelFiles ?? null,
    modelBytes: modelBytesForRuntime(storedModelRuntime || spec.preferredRuntime),
    indexBytes,
    modelKey: spec.modelKey,
    modelLabel: spec.label,
    selectedModelKey,
    selectedModelLabel: selectedModelKey ? modelSpecForKey(selectedModelKey).label : null,
    effectiveModelKey: spec.modelKey,
    effectiveRuntimeMode: activeRuntimeMode,
    webGpuAvailable: lastWebGpuAvailable,
    modelDtype: storedModelRuntime?.dtype || null,
    modelDevice: storedModelRuntime?.device || null,
    packId: pack?.packId || null,
    vectorSpaceKey: pack?.vectorSpaceKey || null,
    source: pack?.source || null,
    progress: display.progress,
  };
}

function statusDisplay(meta, pack, setupActive = false, requiresUpdate = false) {
  if ((setupInProgress || setupActive) && ACTIVE_SETUP_STATUSES.has(meta?.status)) {
    return {
      status: meta.status,
      detail: meta.detail || "Embeddings are being prepared.",
      progress: meta.progress || null,
    };
  }
  if (!pack) {
    return {
      status: "not-installed",
      detail: meta?.status === "not-installed" && meta.detail
        ? meta.detail
        : "No browser embedding index is installed.",
      progress: null,
    };
  }
  return {
    status: requiresUpdate ? NEEDS_UPDATE_STATUS : "ready",
    detail: requiresUpdate
      ? NEEDS_UPDATE_DETAIL
      : pack.source === "remote"
        ? "Using cached vector pack with local query embeddings."
        : "Using a browser-built vector pack with local query embeddings.",
    progress: null,
  };
}

async function removeSelectedModel() {
  const spec = activeModelSpec();
  vectorCache.clear();
  modelLoadPromise = null;
  modelRuntime = null;
  const db = await openDb();
  await transaction(db, [META_STORE, BLOB_STORE], "readwrite", (tx) => {
    const meta = tx.objectStore(META_STORE);
    meta.delete(modelMetaKey("status", spec.modelKey));
    meta.delete(modelMetaKey("lastSetupFailure", spec.modelKey));
    meta.delete(modelMetaKey("pack", spec.modelKey));
    meta.delete(modelMetaKey("modelRuntime", spec.modelKey));
    meta.delete(modelMetaKey("localBuild", spec.modelKey));
    // Otherwise getModelMeta can resurrect the old 80M pack after Remove.
    if (spec.modelKey === requireModelCatalog().wasmFallbackModelKey) {
      for (const key of ["pack", "status", "modelRuntime"]) {
        const request = meta.get(key);
        request.onsuccess = () => {
          if (request.result?.modelKey === spec.modelKey) meta.delete(key);
        };
      }
    }
    const blobs = tx.objectStore(BLOB_STORE);
    const prefixes = modelBlobPrefixes(spec.modelKey);
    const cursor = blobs.openKeyCursor();
    cursor.onsuccess = () => {
      const current = cursor.result;
      if (!current) {
        return;
      }
      const key = String(current.key || "");
      if (prefixes.some((prefix) => key.startsWith(prefix))) {
        blobs.delete(current.key);
      }
      current.continue();
    };
  });
  await collectContentGarbage();
  await removeBlobMetaForModel(spec.modelKey);
  if (navigator.storage?.getDirectory) {
    const root = await navigator.storage.getDirectory();
    for (const prefix of modelBlobPrefixes(spec.modelKey)) {
      await removeOpfsDirectory(root, ["jbotci", "embeddings", ...prefix.split("/")]).catch(() => {});
    }
  }
  const cacheRemoved = await removeCachedModelArtifacts(spec);
  await updateStatus(
    "not-installed",
    cacheRemoved
      ? `${spec.label} model files and vector index were removed.`
      : `${spec.label} vector index was removed. Model file cache cleanup was not available in this browser.`,
  );
  // A successful capability probe cannot rule out a denied keys or delete.
  return status(null, false, cacheRemoved ? null : { state: "unavailable" });
}

async function search(corpusIdentityJson, corpusId, query, limit, kindFiltersJson, forceWasm, entryEligibilityJson = "null") {
  const eligibility = parseEntryEligibility(entryEligibilityJson);
  const appModule = await f2llmRuntimeModule();
  const queryInput = await callAppModule(() => appModule.jbotciF2LlmQueryInput(String(query ?? "")));
  if (queryInput == null) {
    return { hits: [], message: null };
  }
  const kindFilters = parseStringArray(kindFiltersJson)
    .map(normalizeWordTypeFilter)
    .filter((value) => value.length > 0);
  let pack, stored, state;
  try {
    ({ pack, stored } = await installationMetadata());
    if (pack) state = await corpusState(pack, normalizeCorpusIdentity(corpusIdentityJson), corpusId);
  } catch (error) {
    return modelSearchError(await storageProblem(error));
  }
  if (!pack) {
    return modelSearchError(await checkModelFiles(activeModelSpec(), null, null));
  }
  // A verified warm handle needs no cache access. Refusals must still
  // check whether the action they recommend is available.
  const verified = state instanceof VerifiedCorpus;
  const unsupported = verified && kindFilters.length > 0 && !corpusSupportsKindFilters(state);
  const conflict = modelRuntime && identityIssue(pack, stored, modelRuntime.modelIdentity);
  if (!verified || unsupported || !modelRuntime || conflict) {
    const problem = await storageProblem();
    if (problem) return modelSearchError(problem);
  }
  if (!verified) {
    return searchPackCompatibilityError(state.reason || { field: "corpus", corpusId });
  }
  const corpus = state;
  if (unsupported) {
    const message = "The cached embedding pack does not include word-type metadata. Remove and download embeddings again.";
    return { hits: [], message, error: { code: "embedding-kind-metadata-absent", message } };
  }
  if (conflict) {
    modelLoadPromise = null;
    modelRuntime = null;
  }
  let loaded;
  try {
    loaded = await ensureModel(forceWasm, { pack, stored });
  } catch (error) {
    if (!error?.modelFiles) throw error;
    return modelSearchError(error.modelFiles);
  }
  // Another request can share the load. Check this request's pack too.
  const issue = identityIssue(pack, stored, modelRuntime.modelIdentity);
  if (issue) return modelSearchError({ state: "outdated", issue });
  const runtime = activeQueryRuntime();
  const queryEmbedding = await embedTexts(loaded, [queryInput]);
  requireVector(queryEmbedding[0], activeModelSpec().dimensions, "query");
  if (isCustomWebGpuRuntime(runtime)) {
    const scores = await runInference(() => loaded.scoreF16Vectors(corpus, queryEmbedding[0], validatedVectorStore(corpus)));
    return rankSearchResults((count, allowed) => rankHitsFromScores(scores, corpus.items, count, kindFilters, allowed), limit, eligibility);
  }
  const vectors = await readCorpusVectors(corpus);
  return rankSearchResults((count, allowed) => rankHits(vectors, queryEmbedding[0], corpus.items, corpus.dimensions, count, kindFilters, allowed), limit, eligibility);
}

function modelSearchError(files) {
  if (files.state === "outdated" || files.state === "damaged") {
    const reply = searchPackCompatibilityError(files.issue ?? { field: "modelFiles" });
    reply.error.reason = files.state;
    return reply;
  }
  const [code, message] = files.state === "unavailable" || files.state === "quota"
    ? ["embedding-model-storage-unavailable", "This browser cannot store model files. See Settings."]
    : files.state === "check-error"
      ? ["embedding-model-check-failed", `Could not check model files. ${files.cause}`]
      : ["embedding-pack-absent", "Download model and embeddings to use semantic search"];
  return { hits: [], message, error: { code, message, reason: files.state } };
}

function identityIssue(pack, stored, identity) {
  return modelIdentityCompatibilityIssue(pack.modelIdentity, identity)
    ?? (stored?.modelIdentity ? modelIdentityCompatibilityIssue(stored.modelIdentity, identity) : null);
}

async function installModel(forceWasm) {
  const spec = activeModelSpec();
  const problem = await storageProblem();
  if (problem) throw modelFileError(problem.state, "This browser cannot store model files. See Settings.");
  const cache = await storageOperation(() => caches.open(MODEL_CACHE_NAME));
  const plan = await describeModel(spec, activeRuntimeMode);
  const read = installer(cache);
  if (modelLoadPromise && !modelRuntime) {
    // A failed read-only open must not cancel the user's repair.
    await modelLoadPromise.catch(() => {});
  }
  if (modelRuntime && !modelIdentityCompatibilityIssue(modelRuntime.modelIdentity, plan.modelIdentity)) {
    await readAllFiles(plan, read);
    await putModelMeta("modelRuntime", modelRuntime);
    return modelLoadPromise;
  }
  modelLoadPromise = null;
  modelRuntime = null;
  return ensureModel(forceWasm, { plan, read, install: true });
}

async function ensureModel(forceWasm, options) {
  if (modelLoadPromise === null) {
    // Clear this attempt only. A reset may already have stored the next attempt.
    const attempt = loadTokenizerAndModel(forceWasm, options, () => modelLoadPromise === attempt).catch((error) => {
      if (modelLoadPromise === attempt) {
        modelLoadPromise = null;
        modelRuntime = null;
      }
      throw error;
    });
    modelLoadPromise = attempt;
  }
  return modelLoadPromise;
}

async function loadTokenizerAndModel(forceWasm, options, isCurrent) {
  const spec = activeModelSpec();
  const mode = activeRuntimeMode;
  const { install, pack, stored } = options;
  const plan = options.plan ?? await describeModel(spec, mode);
  if (!install) requireInstalledIdentity(pack, stored, plan);
  const read = install ? options.read : readStoredFile;
  const runtime = mode === "wasm" ? spec.wasmRuntime : spec.customRuntime;
  const loaded = mode === "wasm"
    ? await loadOnnxWasmRuntime(spec, plan, read)
    : await loadCustomRuntime(spec, forceWasm, plan, read, install);
  const record = {
    modelKey: spec.modelKey,
    modelIdentity: plan.modelIdentity,
    runtime: runtime.runtime,
    version: runtime.version,
    dtype: runtime.dtype,
    device: runtime.device,
  };
  try {
    if (!isCurrent()) throw new Error("The active model changed during loading.");
    if (install) {
      await updateStatus(
        "loading-model",
        `${spec.label} ${runtime.dtype}/${runtime.device} is ready.`,
        progressValue("model", `${spec.label} ${runtime.dtype}/${runtime.device}`, 1, 1),
      );
      await putModelMeta("modelRuntime", record);
    }
  } catch (error) {
    throw await publicationFailure(mode === "wasm" ? loaded.session : loaded, error);
  }
  modelRuntime = record;
  return loaded;
}

async function loadCustomRuntime(spec, forceWasm, plan, read, install) {
  if (forceWasm) {
    throw new Error(`${spec.label} does not provide a CPU/WASM fallback runtime.`);
  }
  const runtime = spec.customRuntime;
  if (runtime.device !== "webgpu") {
    throw new Error(`${spec.label} custom runtime has unsupported device: ${runtime.device}`);
  }
  if (!await hasUsableWebGpu()) {
    throw new Error(`${spec.label} ${runtime.dtype}/webgpu requires WebGPU, but no WebGPU adapter is available.`);
  }
  const appModule = await f2llmRuntimeModule();
  const source = modelArtifactSource(plan, read);
  const config = {
    baseUrl: runtime.artifactBaseUrl,
    expectedModelKey: spec.modelKey,
    expectedRuntime: runtime.runtime,
    expectedVersion: runtime.version,
    maxSequenceLength: spec.maxSequenceLength,
    dimensions: spec.dimensions,
  };
  const reportProgress = async (progress) => {
    if (install) await updateStatus(
      progress.status || "downloading-model",
      progress.detail || `Downloading ${spec.label} WebGPU artifact.`,
      progress.progress || null,
    );
  };
  try {
    return await callAppModule(() =>
      appModule.jbotciF2LlmWebGpuRuntimeLoad(config, source.fetchArrayBuffer, reportProgress));
  } catch (error) {
    // Rust converts callback errors to text. Keep the original error for this load.
    throw source.failure ?? error;
  }
}

async function loadOnnxWasmRuntime(spec, plan, read) {
  const [appModule, ort] = await Promise.all([
    f2llmRuntimeModule(),
    ortModule(),
  ]);
  const tokenizer = await loadF2LlmTokenizer(spec, appModule, plan, read);
  const onnxBytes = await read(plan.onnx);
  let session;
  try {
    session = await ort.InferenceSession.create(new Uint8Array(onnxBytes), {
      executionProviders: ["wasm"],
      graphOptimizationLevel: "all",
    });
  } catch (error) {
    throw fatalRuntimeError(error);
  }
  return new F2LlmOnnxWasmRuntime({
    ort,
    session,
    tokenizer,
    dimensions: spec.dimensions,
    maxSequenceLength: spec.maxSequenceLength,
  });
}

async function f2llmRuntimeModule() {
  if (typeof mainModuleUrl !== "string" || mainModuleUrl.length === 0) {
    throw fatalRuntimeError(new Error("embedding app module URL is not configured."));
  }
  if (mainModulePromise === null) {
    mainModulePromise = loadEmbeddingAppModule(mainModuleUrl).catch((error) => {
      throw error?.moduleImportFailed === true ? moduleImportFailure(error) : fatalRuntimeError(error);
    });
  }
  return mainModulePromise;
}

async function loadEmbeddingAppModule(moduleUrl) {
  const ready = await appModuleReadyModule();
  const appModule = await ready.importAppModule(moduleUrl);
  if (typeof appModule.jbotciF2LlmWebGpuRuntimeLoad !== "function") {
    throw new Error("Dioxus app module does not export jbotciF2LlmWebGpuRuntimeLoad");
  }
  if (typeof appModule.jbotciF2LlmTokenizerLoad !== "function") {
    throw new Error("Dioxus app module does not export jbotciF2LlmTokenizerLoad");
  }
  if (typeof appModule.jbotciF2LlmQueryInput !== "function") {
    throw new Error("Dioxus app module does not export jbotciF2LlmQueryInput");
  }
  return appModule;
}

async function ortModule() {
  if (ortModulePromise === null) {
    ortModulePromise = import(ortModuleUrl)
      .then((ort) => {
        ort.env.wasm.wasmPaths = {
          mjs: ortWasmMjsUrl,
          wasm: ortWasmUrl,
        };
        ort.env.wasm.numThreads = 1;
        ort.env.wasm.proxy = false;
        return ort;
      })
      .catch((error) => {
        throw moduleImportFailure(error);
      });
  }
  return ortModulePromise;
}

// A failed script import can mean that a newer release replaced the file.
function moduleImportFailure(error) {
  return Object.assign(fatalRuntimeError(error), { moduleImportFailed: true });
}

function fatalRuntimeError(error) {
  return Object.assign(new Error(errorMessage(error), { cause: error }), { fatal: true });
}

function isModuleTrap(error) {
  return error instanceof WebAssembly.RuntimeError || error instanceof RangeError;
}

// A trap can leave the app module unusable. Keep ordinary input errors
// outside the fatal path, even when the tokenizer reports them.
async function callAppModule(operation) {
  try {
    return await operation();
  } catch (error) {
    if (isModuleTrap(error)) throw fatalRuntimeError(error);
    throw error;
  }
}

// The GPU runtime and ONNX session can report a lost device or an abort
// as plain text. Only wrap inference here. Storage and downloads stay separate.
async function runInference(operation) {
  try {
    return await operation();
  } catch (error) {
    // GPUBuffer.mapAsync can throw AbortError after device loss.
    // The page handles user cancellation before a reply reaches it.
    throw fatalRuntimeError(error);
  }
}

function embedBatch(loaded, texts) {
  // The ONNX path separates tokenization from session.run.
  return loaded instanceof F2LlmOnnxWasmRuntime
    ? loaded.embedTexts(texts)
    : runInference(() => loaded.embedTexts(texts));
}

// Keep the publication error even if cleanup fails. A trap during cleanup
// still invalidates the module that the worker would use on the next load.
async function publicationFailure(handle, error) {
  const release = typeof handle?.release === "function"
    ? handle.release
    : typeof handle?.free === "function"
      ? handle.free
      : null;
  try {
    await release?.call(handle);
  } catch (cleanupError) {
    if (isModuleTrap(cleanupError)) return fatalRuntimeError(error);
  }
  return error;
}

class F2LlmOnnxWasmRuntime {
  constructor({ ort, session, tokenizer, dimensions, maxSequenceLength }) {
    this.ort = ort;
    this.session = session;
    this.tokenizer = tokenizer;
    this.dimensions = dimensions;
    this.maxSequenceLength = maxSequenceLength;
  }

  async embedTexts(texts) {
    const output = [];
    for (const text of texts) {
      output.push(await this.embedText(String(text || "")));
    }
    return output;
  }

  async embedText(text) {
    const windows = await callAppModule(() => Array.from(this.tokenizer.tokenWindows(text, this.maxSequenceLength)));
    const windowVectors = [];
    for (const tokenIds of windows) {
      windowVectors.push(await this.embedTokenWindow(tokenIds));
    }
    return tokenWeightedMeanNormalized(windowVectors, windows.map((window) => window.length), this.dimensions);
  }

  async embedTokenWindow(tokenIds) {
    const feeds = this.feeds(tokenIds);
    const outputs = await runInference(() => this.session.run(feeds));
    const outputName = selectOnnxOutputName(outputs);
    const vector = pooledOnnxVector(outputs[outputName], tokenIds.length, this.dimensions);
    normalize(vector, this.dimensions);
    return vector;
  }

  feeds(tokenIds) {
    const feeds = {};
    for (const inputName of this.session.inputNames) {
      if (inputName === "input_ids") {
        feeds[inputName] = new this.ort.Tensor(
          "int64",
          tokenIdsToBigInt64(tokenIds),
          [1, tokenIds.length],
        );
      } else if (inputName === "attention_mask") {
        const attentionMask = new BigInt64Array(tokenIds.length);
        attentionMask.fill(1n);
        feeds[inputName] = new this.ort.Tensor("int64", attentionMask, [1, tokenIds.length]);
      } else if (inputName === "position_ids") {
        feeds[inputName] = new this.ort.Tensor(
          "int64",
          positionIdsToBigInt64(tokenIds.length),
          [1, tokenIds.length],
        );
      } else {
        throw new Error(`unsupported F2LLM ONNX input: ${inputName}`);
      }
    }
    return feeds;
  }
}

function tokenIdsToBigInt64(tokenIds) {
  return BigInt64Array.from(Array.from(tokenIds, (token) => BigInt(token)));
}

function positionIdsToBigInt64(length) {
  const ids = new BigInt64Array(length);
  for (let index = 0; index < length; index += 1) {
    ids[index] = BigInt(index);
  }
  return ids;
}

function tokenWeightedMeanNormalized(vectors, tokenCounts, dimensions) {
  if (vectors.length === 0) {
    throw new Error("F2LLM produced no token windows");
  }
  if (tokenCounts.length !== vectors.length || tokenCounts.some((count) => !Number.isSafeInteger(count) || count <= 0)) {
    throw new Error("F2LLM window token counts must be positive and match the vectors");
  }
  const totalTokens = tokenCounts.reduce((total, count) => total + count, 0);
  if (vectors.length === 1) {
    requireVector(vectors[0], dimensions, "F2LLM window");
    return vectors[0];
  }
  const output = new Float32Array(dimensions);
  for (const [index, vector] of vectors.entries()) {
    requireVector(vector, dimensions, "F2LLM window");
    for (let dim = 0; dim < dimensions; dim += 1) {
      output[dim] += vector[dim] * tokenCounts[index];
    }
  }
  for (let dim = 0; dim < dimensions; dim += 1) output[dim] /= totalTokens;
  normalize(output, dimensions);
  return output;
}

function requireSha256(value, label) {
  if (typeof value !== "string" || !/^[0-9a-f]{64}$/.test(value)) throw new Error(`${label} must be a lowercase SHA-256 digest`);
  return value;
}

async function readModelArtifactIdentity(bytes, spec) {
  const manifest = parseJsonBytes(bytes, "WebGPU model manifest");
  for (const [field, actual, expected] of [
    ["schema_version", manifest.schema_version, 1],
    ["runtime", manifest.runtime, spec.customRuntime.runtime],
    ["model_key", manifest.model_key, spec.modelKey],
    ["artifact_version", manifest.artifact_version, spec.customRuntime.version],
    ["max_sequence_length", manifest.max_sequence_length, spec.maxSequenceLength],
    ["hidden_size", manifest.model?.hidden_size, spec.dimensions],
  ]) {
    if (actual !== expected) throw new Error(`model manifest ${field} mismatch`);
  }
  if (typeof manifest.source_revision !== "string" || manifest.source_revision.length === 0) {
    throw new Error("model manifest source_revision is required");
  }
  return { manifest, modelIdentity: Object.freeze({
    modelRevision: manifest.source_revision,
    modelSha256: requireSha256(manifest.q4_onnx_sha256, "model digest"),
    tokenizerSha256: requireSha256(manifest.tokenizer?.canonical_json_sha256, "tokenizer digest"),
    artifactManifestSha256: await sha256Hex(bytes),
  }) };
}

function modelArtifactSource(plan, read) {
  const source = {
    failure: null,
    async fetchArrayBuffer(url) {
      try {
        const normalized = new URL(url, globalThis.location.href).href;
        if (normalized === plan.manifestUrl) return plan.bytes;
        const file = plan.files.get(normalized);
        if (!file) throw modelFileError("check-error", `Unknown model path: ${url}`);
        return await read(file);
      } catch (error) {
        source.failure = error;
        throw error;
      }
    },
  };
  return source;
}

async function describeOnnx(spec, identity) {
  const runtime = spec.wasmRuntime;
  const modelUrl = new URL(runtime.onnxUrl, globalThis.location.href).href;
  const manifestUrl = new URL("manifest.json", modelUrl).href;
  const manifest = parseJsonBytes(await fetchArrayBufferFresh(manifestUrl, "ONNX manifest"), "ONNX manifest");
  for (const [field, actual, expected] of [
    ["schema_version", manifest.schema_version, 1],
    ["model_key", manifest.model_key, spec.modelKey],
    ["runtime", manifest.runtime, runtime.runtime],
    ["artifact_version", manifest.artifact_version, runtime.version],
    ["dimensions", manifest.dimensions, spec.dimensions],
    ["max_sequence_length", manifest.max_sequence_length, spec.maxSequenceLength],
    ["model_sha256", manifest.model_sha256, identity.modelSha256],
  ]) {
    if (actual !== expected) throw new Error(`ONNX manifest ${field} mismatch`);
  }
  if (typeof manifest.model_url !== "string" || new URL(manifest.model_url, manifestUrl).href !== modelUrl) {
    throw new Error("ONNX manifest model_url mismatch");
  }
  return modelFile(modelUrl, manifest.model_byte_length, manifest.model_sha256);
}

function modelIdentityCompatibilityIssue(actual, expected = null) {
  for (const field of ["modelRevision", "modelSha256", "tokenizerSha256", "artifactManifestSha256"]) {
    const required = field === "modelRevision" || field === "modelSha256";
    const value = actual?.[field];
    if (!required && value == null) continue;
    const valid = field === "modelRevision" ? typeof value === "string" && value.length > 0
      : typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
    if (!valid || (expected !== null && value !== expected[field])) {
      return { field, expected: expected?.[field] || "valid model identity", actual: value ?? null };
    }
  }
  return null;
}

function manifestModelIdentity(manifest) {
  return { modelRevision: manifest.model_revision, modelSha256: manifest.q4_onnx_sha256 };
}

async function loadF2LlmTokenizer(spec, appModule, plan, read) {
  const bytes = await read(plan.tokenizer);
  const tokenizer = parseJsonBytes(bytes, `${spec.label} tokenizer`);
  if (tokenizer.schema_version !== 1) {
    throw new Error(`unsupported F2LLM tokenizer schema version: ${tokenizer.schema_version}`);
  }
  return callAppModule(() => appModule.jbotciF2LlmTokenizerLoad(bytes));
}

function selectOnnxOutputName(outputs) {
  if (outputs.embedding) {
    return "embedding";
  }
  if (outputs.last_hidden_state) {
    return "last_hidden_state";
  }
  return Object.keys(outputs)[0];
}

function pooledOnnxVector(output, tokenCount, dimensions) {
  const dims = Array.from(output?.dims || []);
  const data = output?.data;
  if (!data) {
    throw new Error("F2LLM ONNX output is missing tensor data");
  }
  if (dims.length === 2 && dims[0] === 1 && dims[1] === dimensions) {
    return Float32Array.from(data);
  }
  if (dims.length === 3 && dims[0] === 1 && dims[1] >= tokenCount && dims[2] === dimensions) {
    const start = (tokenCount - 1) * dimensions;
    return Float32Array.from(data.slice(start, start + dimensions));
  }
  throw new Error(`unsupported F2LLM ONNX output shape: ${dims.join("x")}`);
}

async function hasUsableWebGpu() {
  if (!navigator.gpu?.requestAdapter) {
    return false;
  }
  try {
    const adapter = await navigator.gpu.requestAdapter();
    return adapter !== null && adapter.features?.has?.("shader-f16") === true;
  } catch (_) {
    return false;
  }
}

function errorMessage(error) {
  return error instanceof Error ? error.message : String(error);
}

function normalizeCorpus(raw) {
  const spec = activeModelSpec();
  const corpus = {
    modelKey: raw?.modelKey || raw?.model_key || raw?.["model-key"] || "",
    sourceModelKey: raw?.modelKey || raw?.model_key || raw?.["model-key"] || "",
    modelRevision: raw?.modelRevision || raw?.model_revision || "",
    inputFormatVersion: raw?.inputFormatVersion || raw?.input_format_version || "",
    inputHash: raw?.inputHash || raw?.input_hash || "",
    dictionaryHash: raw?.dictionaryHash || raw?.dictionary_hash || "",
    cllHash: raw?.cllHash || raw?.cll_hash || "",
    dictionary: normalizeInputDocuments(raw?.dictionary || [], "dictionary"),
    cll: normalizeInputDocuments(raw?.cll || [], "cll"),
  };
  if (corpus.modelKey !== spec.modelKey) {
    logInfo("using exported embedding corpus text with selected browser model", {
      corpusModelKey: corpus.modelKey,
      selectedModelKey: spec.modelKey,
    });
    corpus.modelKey = spec.modelKey;
  }
  for (const [name, value] of [
    ["modelRevision", corpus.modelRevision],
    ["inputFormatVersion", corpus.inputFormatVersion],
    ["inputHash", corpus.inputHash],
    ["dictionaryHash", corpus.dictionaryHash],
    ["cllHash", corpus.cllHash],
  ]) {
    if (typeof value !== "string" || value.length === 0) {
      throw new Error(`embedding corpus is missing ${name}`);
    }
  }
  return corpus;
}

function corpusIdentityFromCorpus(corpus) {
  return {
    inputHash: corpus.inputHash,
    inputFormatVersion: corpus.inputFormatVersion,
    corpora: {
      "vlacku-en": {
        inputHash: corpus.dictionaryHash,
        rowCount: corpus.dictionary.length,
      },
      "cukta-cll": {
        inputHash: corpus.cllHash,
        rowCount: corpus.cll.length,
      },
    },
  };
}

function normalizeCorpusIdentity(value) {
  let raw = value;
  if (typeof value === "string") {
    if (value.length === 0) {
      throw new Error("embedding corpus identity is empty");
    }
    try {
      raw = JSON.parse(value);
    } catch (error) {
      throw new Error(`invalid embedding corpus identity JSON: ${errorMessage(error)}`);
    }
  }
  const identity = {
    inputHash: raw?.inputHash || raw?.input_hash || "",
    inputFormatVersion: raw?.inputFormatVersion || raw?.input_format_version || "",
    corpora: {},
  };
  for (const [name, field] of [
    ["inputHash", identity.inputHash],
    ["inputFormatVersion", identity.inputFormatVersion],
  ]) {
    if (typeof field !== "string" || field.length === 0) {
      throw new Error(`embedding corpus identity is missing ${name}`);
    }
  }
  for (const corpusId of ["vlacku-en", "cukta-cll"]) {
    const rawCorpus = raw?.corpora?.[corpusId];
    const inputHash = rawCorpus?.inputHash || rawCorpus?.input_hash || "";
    const rowCount = Number(rawCorpus?.rowCount ?? rawCorpus?.row_count);
    if (typeof inputHash !== "string" || inputHash.length === 0) {
      throw new Error(`embedding corpus identity is missing ${corpusId} inputHash`);
    }
    if (!Number.isSafeInteger(rowCount) || rowCount < 0) {
      throw new Error(`embedding corpus identity has an invalid ${corpusId} rowCount`);
    }
    identity.corpora[corpusId] = { inputHash, rowCount };
  }
  return identity;
}

function normalizeInputDocuments(docs, label) {
  if (!Array.isArray(docs)) {
    throw new Error(`embedding corpus ${label} documents must be an array`);
  }
  return docs.map((doc, row) => {
    const id = Number(doc?.id);
    const input = String(doc?.input || "");
    const inputHash = doc?.inputHash || doc?.input_hash || "";
    if (!Number.isInteger(id) || id < 0) {
      throw new Error(`embedding corpus ${label} row ${row} has an invalid id`);
    }
    if (input.length === 0) {
      throw new Error(`embedding corpus ${label} row ${row} is missing input text`);
    }
    if (typeof inputHash !== "string" || inputHash.length === 0) {
      throw new Error(`embedding corpus ${label} row ${row} is missing inputHash`);
    }
    return {
      id,
      input,
      inputHash,
      kind: typeof doc?.kind === "string" ? doc.kind : null,
    };
  });
}

function normalizeRemoteItems(items, corpusId) {
  return items.map((item, row) => {
    const id = Number(item.entry_index ?? item.chunk_index ?? item.id);
    const inputHash = item.input_hash || item.inputHash || "";
    if (!Number.isInteger(id) || id < 0) {
      throw new Error(`remote ${corpusId} row ${row} has an invalid id`);
    }
    if (typeof inputHash !== "string" || inputHash.length === 0) {
      throw new Error(`remote ${corpusId} row ${row} is missing input_hash`);
    }
    return {
      id,
      row,
      kind: normalizeWordTypeFilter(item.kind || "") || null,
      inputHash,
    };
  });
}

async function embedTexts(loaded, texts, progressContext = null) {
  const spec = activeModelSpec();
  if (typeof loaded?.embedTexts !== "function") {
    throw new Error(`${spec.label} runtime does not provide embedTexts`);
  }
  const output = [];
  if (progressContext !== null) {
    await updateStatus(
      "indexing",
      `Embedding ${progressContext.label}: 0 of ${texts.length} rows.`,
      progressValue("index", progressContext.label, 0, texts.length),
    );
  }
  for (let start = 0; start < texts.length; start += spec.embedBatchSize) {
    const batch = texts.slice(start, start + spec.embedBatchSize);
    const rows = await embedBatch(loaded, batch);
    if (rows.length !== batch.length) throw new Error("runtime returned the wrong embedding row count");
    for (const vector of rows) {
      normalize(vector, spec.dimensions);
      output.push(vector);
    }
    if (progressContext !== null) {
      const done = Math.min(start + batch.length, texts.length);
      await updateStatus(
        "indexing",
        `Embedding ${progressContext.label}: ${done} of ${texts.length} rows.`,
        progressValue("index", progressContext.label, done, texts.length),
      );
    }
  }
  return output;
}

async function persistLocalCorpus(context, record) {
  const byKey = new Map(record.shards.map((shard) => [shard.key, shard]));
  const vectors = await storedCorpusBytes(record, async (key) => {
    const shard = byKey.get(key);
    if (!shard?.sha256) throw new Error("local shard has no byte proof");
    const bytes = await getBinary(key);
    await verifySha256(bytes, shard.sha256, "local shard");
    return bytes;
  });
  const rawItems = new TextEncoder().encode(JSON.stringify(record.items)).buffer;
  const itemsSha256 = await sha256Hex(rawItems);
  const vectorSha256 = await sha256Hex(vectors);
  const stored = { ...record, itemsFormat: "local", itemsSha256, vectorSha256,
    rawItemsKey: contentBlobKey(itemsSha256), state: "verified-current",
    shards: [{ key: contentBlobKey(vectorSha256), byteLen: vectors.byteLength }] };
  const spec = activeModelSpec();
  await commitCorpus({ source: "browser", modelKey: spec.modelKey, modelIdentity: context.modelIdentity,
    packId: context.packId, inputHash: context.inputHash, inputFormatVersion: context.inputFormatVersion,
    vectorSpaceKey: context.vectorSpaceKey, pooling: spec.outputPooling, maxWindowTokens: spec.maxSequenceLength,
    runtime: context.runtime, compatibleQueryRuntimes: [context.runtime] }, stored, rawItems, vectors);
  return stored;
}

async function buildLocalPack(corpus, loaded) {
  const spec = activeModelSpec();
  if (corpus.modelKey !== spec.modelKey) {
    throw new Error(`unsupported browser corpus model key: ${corpus.modelKey || "missing"}`);
  }
  const runtime = activeQueryRuntime();
  const elementType = localVectorElementType(spec);
  const vectorSpaceKey = spec.localVectorSpaceKey || `jbotci-browser-f2llm-${runtime.dtype}-${elementType}`;
  const packId = localVectorPackId(vectorSpaceKey, corpus.inputHash, modelRuntime.modelIdentity);
  const buildContext = {
    modelIdentity: modelRuntime.modelIdentity,
    packId,
    inputHash: corpus.inputHash,
    inputFormatVersion: corpus.inputFormatVersion,
    vectorSpaceKey,
    runtime,
    elementType,
  };
  const existing = activeModelPack(await getModelMeta("pack"));
  if (cachedPackMatchesCorpus(existing, corpus, runtime, vectorSpaceKey)
      && await Promise.all(Object.values(existing.corpora).map((stored) => proveStoredCorpus(stored))).then(() => true, () => false)) {
    logInfo("existing browser-local vector pack is already current", {
      pack: packSummary(existing),
    });
    return;
  }
  logInfo("building browser-local vector pack", {
    packId,
    runtime,
    vectorSpaceKey,
    corpus: corpusSummary(corpus),
    reusablePack: packSummary(packCompatibleWithRuntime(existing, runtime) ? existing : null),
  });
  vectorCache.clear();
  const reusablePack = packCompatibleWithRuntime(existing, runtime) ? existing : null;
  const storedPartialBuild = await getModelMeta("localBuild");
  const partialBuild = partialLocalBuildCompatible(storedPartialBuild, buildContext)
    ? storedPartialBuild
    : null;
  const corpora = {};
  corpora["vlacku-en"] = await buildLocalCorpus(
    loaded,
    "vlacku-en",
    corpus.dictionary,
    corpus.dictionaryHash,
    buildContext,
    reusablePack?.corpora?.["vlacku-en"] || null,
    partialBuild?.corpora?.["vlacku-en"] || null,
  );
  corpora["cukta-cll"] = await buildLocalCorpus(
    loaded,
    "cukta-cll",
    corpus.cll,
    corpus.cllHash,
    buildContext,
    reusablePack?.corpora?.["cukta-cll"] || null,
    partialBuild?.corpora?.["cukta-cll"] || null,
  );
  // Each completed corpus is already published by persistLocalCorpus.
  logInfo("browser-local vector pack ready", {
    packId,
    vectorSpaceKey,
    corpusIds: Object.keys(corpora),
  });
  await deleteModelMeta("localBuild");
  vectorCache.clear();
}

async function buildLocalCorpus(loaded, corpusId, docs, inputHash, buildContext, reusableCorpus, partialCorpus) {
  const spec = activeModelSpec();
  const elementType = buildContext.elementType;
  const chunkRows = localVectorChunkRows(spec);
  await updateStatus(
    "indexing",
    `Preparing ${corpusId} embeddings in this browser.`,
    progressValue("index", corpusId, 0, docs.length),
  );
  const reusableRows = await reusableRowsByInputHash(reusableCorpus);
  const reusablePartialShards = reusablePartialShardsByStart(
    partialCorpus,
    inputHash,
    docs.length,
    spec.dimensions,
    elementType,
    chunkRows,
  );
  logInfo("building browser-local corpus", {
    corpusId,
    rows: docs.length,
    inputHash: shortHash(inputHash),
    reusableRows: reusableRows.size,
    reusableChunks: reusablePartialShards.size,
  });
  const shards = [];
  let reused = 0;
  for (let rowStart = 0, chunkIndex = 0; rowStart < docs.length; rowStart += chunkRows, chunkIndex += 1) {
    const rowCount = Math.min(chunkRows, docs.length - rowStart);
    const reusableShard = reusablePartialShards.get(rowStart);
    let reusableBytes = null;
    if (reusableShard?.sha256 && reusableShard.rowCount === rowCount) {
      try {
        reusableBytes = await readVectorShard({ dimensions: spec.dimensions, elementType }, reusableShard);
        await verifySha256(reusableBytes, reusableShard.sha256, "local partial shard");
      } catch (_) { reusableBytes = null; }
    }
    if (reusableBytes !== null) {
      shards.push(reusableShard);
      reused += rowCount;
      await updateStatus(
        "indexing",
        `Embedding ${corpusId}: ${reused} of ${docs.length} rows ready.`,
        progressValue("index", corpusId, reused, docs.length),
      );
      continue;
    }

    const vectors = createLocalVectorStore(rowCount, spec.dimensions, elementType);
    const pendingDocs = [];
    const pendingRows = [];
    let reusedInChunk = 0;
    for (let localRow = 0; localRow < rowCount; localRow += 1) {
      const doc = docs[rowStart + localRow];
      const reusedVector = reusableRows.get(doc.inputHash);
      if (reusedVector) {
        writeLocalVector(vectors, localRow, reusedVector, spec.dimensions, elementType);
        reusedInChunk += 1;
      } else {
        pendingDocs.push(doc);
        pendingRows.push(localRow);
      }
    }
    await updateStatus(
      "indexing",
      `Embedding ${corpusId}: ${reused + reusedInChunk} rows ready, ${pendingDocs.length} rows to compute in the current chunk.`,
      progressValue("index", corpusId, reused + reusedInChunk, docs.length),
    );
    if (pendingDocs.length > 0) {
      await embedLocalRows(
        loaded,
        pendingDocs,
        pendingRows,
        vectors,
        elementType,
        {
          label: corpusId,
          completedRows: reused + reusedInChunk,
          totalRows: docs.length,
        },
      );
    }
    const vectorKey = localVectorChunkKey(
      spec.modelKey,
      buildContext.packId,
      corpusId,
      chunkIndex,
      elementType,
    );
    const vectorBuffer = localVectorStoreBuffer(vectors);
    const sha256 = await sha256Hex(vectorBuffer);
    await putBinary(vectorKey, vectorBuffer);
    const shard = {
      sha256,
      key: vectorKey,
      byteLen: vectorBuffer.byteLength,
      rowStart,
      rowCount,
    };
    shards.push(shard);
    reused += rowCount;
    await putLocalBuildCheckpoint(buildContext, {
      corpusId,
      inputHash,
      rowCount: docs.length,
      dimensions: spec.dimensions,
      elementType,
      chunkRows,
      shards,
    });
    await updateStatus(
      "indexing",
      `Embedding ${corpusId}: ${reused} of ${docs.length} rows ready.`,
      progressValue("index", corpusId, reused, docs.length),
    );
  }
  await updateStatus(
    "indexing",
    `Embedded ${corpusId}: ${docs.length} of ${docs.length} rows.`,
    progressValue("index", corpusId, docs.length, docs.length),
  );
  return persistLocalCorpus(buildContext, {
    corpusId,
    inputHash,
    rowCount: docs.length,
    dimensions: spec.dimensions,
    elementType,
    items: docs.map((doc, row) => ({
      id: doc.id,
      row,
      kind: normalizeWordTypeFilter(doc.kind || "") || null,
      inputHash: doc.inputHash,
    })),
    shards,
  });
}

async function embedLocalRows(loaded, docs, rows, vectors, elementType, progressContext) {
  const spec = activeModelSpec();
  if (typeof loaded?.embedTexts !== "function") {
    throw new Error(`${spec.label} runtime does not provide embedTexts`);
  }
  for (let start = 0; start < docs.length; start += spec.embedBatchSize) {
    const batchDocs = docs.slice(start, start + spec.embedBatchSize);
    const batchVectors = await embedBatch(loaded, batchDocs.map((doc) => doc.input));
    if (batchVectors.length !== batchDocs.length) {
      throw new Error(`${spec.label} runtime returned the wrong embedding row count`);
    }
    for (let index = 0; index < batchVectors.length; index += 1) {
      const vector = batchVectors[index];
      normalize(vector, spec.dimensions);
      writeLocalVector(vectors, rows[start + index], vector, spec.dimensions, elementType);
    }
    const done = progressContext.completedRows + Math.min(start + batchDocs.length, docs.length);
    await updateStatus(
      "indexing",
      `Embedding ${progressContext.label}: ${done} of ${progressContext.totalRows} rows.`,
      progressValue("index", progressContext.label, done, progressContext.totalRows),
    );
  }
}

function localVectorElementType(spec) {
  return spec.localVectorElementType || spec.vectorElementType || "f32le";
}

function localVectorChunkRows(spec) {
  return spec.localVectorChunkRows || LOCAL_VECTOR_CHUNK_ROWS;
}

// Keep old model shards immutable while another worker builds a new pack.
function localVectorPackId(vectorSpaceKey, inputHash, identity) {
  const artifactDigest = requireSha256(identity?.artifactManifestSha256, "artifact identity");
  return `${vectorSpaceKey}-${artifactDigest}-${shortHash(inputHash)}`;
}

function localVectorChunkKey(modelKey, packId, corpusId, chunkIndex, elementType) {
  const extension = localVectorFileExtension(elementType);
  return `local/${modelKey}/${packId}/${corpusId}/vectors-${String(chunkIndex).padStart(6, "0")}.${extension}`;
}

function createLocalVectorStore(rowCount, dimensions, elementType) {
  const elementCount = rowCount * dimensions;
  if (elementType === "f16le") {
    return new DataView(new ArrayBuffer(elementCount * 2));
  }
  if (elementType === "f32le") {
    return new Float32Array(elementCount);
  }
  throw new Error(`unsupported browser-local vector element type: ${elementType}`);
}

function writeLocalVector(store, row, vector, dimensions, elementType) {
  const base = row * dimensions;
  if (elementType === "f16le") {
    for (let dim = 0; dim < dimensions; dim += 1) {
      store.setUint16((base + dim) * 2, f32ToF16Bits(vector[dim]), true);
    }
    return;
  }
  if (elementType === "f32le") {
    store.set(vector, base);
    return;
  }
  throw new Error(`unsupported browser-local vector element type: ${elementType}`);
}

function localVectorStoreBuffer(store) {
  if (store instanceof DataView) {
    return store.buffer;
  }
  return store.buffer.slice(store.byteOffset, store.byteOffset + store.byteLength);
}

function localVectorFileExtension(elementType) {
  if (elementType === "f16le") {
    return "f16";
  }
  if (elementType === "f32le") {
    return "f32";
  }
  throw new Error(`unsupported browser-local vector element type: ${elementType}`);
}

function partialLocalBuildCompatible(build, context) {
  if (!build || build.source !== "browser-partial") {
    return false;
  }
  return modelIdentityCompatibilityIssue(build.modelIdentity, context.modelIdentity) === null
    && build.modelKey === activeModelSpec().modelKey
    && build.packId === context.packId
    && build.inputHash === context.inputHash
    && build.inputFormatVersion === context.inputFormatVersion
    && build.vectorSpaceKey === context.vectorSpaceKey
    && build.pooling === activeOutputPooling()
    && build.maxWindowTokens === activeModelSpec().maxSequenceLength
    && packCompatibleWithRuntime(build, context.runtime);
}

function reusablePartialShardsByStart(
  corpus,
  inputHash,
  rowCount,
  dimensions,
  elementType,
  chunkRows,
) {
  const shards = new Map();
  if (
    !corpus
    || corpus.inputHash !== inputHash
    || corpus.rowCount !== rowCount
    || corpus.dimensions !== dimensions
    || corpus.elementType !== elementType
    || corpus.chunkRows !== chunkRows
  ) {
    return shards;
  }
  const elementBytes = bytesPerVectorElement(elementType);
  for (const shard of corpus.shards || []) {
    const rowStart = Number(shard.rowStart);
    const shardRowCount = Number(shard.rowCount);
    if (!Number.isInteger(rowStart) || rowStart < 0 || rowStart >= rowCount) {
      continue;
    }
    if (!Number.isInteger(shardRowCount) || shardRowCount <= 0 || rowStart + shardRowCount > rowCount) {
      continue;
    }
    if (shard.byteLen !== shardRowCount * dimensions * elementBytes) {
      continue;
    }
    if (typeof shard.key !== "string" || shard.key.length === 0) {
      continue;
    }
    shards.set(rowStart, {
      key: shard.key,
      sha256: shard.sha256,
      byteLen: shard.byteLen,
      rowStart,
      rowCount: shardRowCount,
    });
  }
  return shards;
}

async function putLocalBuildCheckpoint(context, corpus) {
  const storedBuild = await getModelMeta("localBuild");
  const existing = partialLocalBuildCompatible(storedBuild, context) ? storedBuild : null;
  const corpora = {
    ...(existing?.corpora || {}),
    [corpus.corpusId]: {
      corpusId: corpus.corpusId,
      inputHash: corpus.inputHash,
      rowCount: corpus.rowCount,
      dimensions: corpus.dimensions,
      elementType: corpus.elementType,
      chunkRows: corpus.chunkRows,
      shards: corpus.shards.map((shard) => ({
        key: shard.key,
        sha256: shard.sha256,
        byteLen: shard.byteLen,
        rowStart: shard.rowStart,
        rowCount: shard.rowCount,
      })),
    },
  };
  await putModelMeta("localBuild", {
    source: "browser-partial",
    modelIdentity: context.modelIdentity,
    packId: context.packId,
    modelKey: activeModelSpec().modelKey,
    inputHash: context.inputHash,
    inputFormatVersion: context.inputFormatVersion,
    vectorSpaceKey: context.vectorSpaceKey,
    pooling: activeOutputPooling(),
    maxWindowTokens: activeModelSpec().maxSequenceLength,
    runtime: context.runtime,
    compatibleQueryRuntimes: [context.runtime],
    corpora,
    updatedAt: Date.now(),
  });
}

async function reusableRowsByInputHash(corpus) {
  const spec = activeModelSpec();
  const rows = new Map();
  if (!corpus || corpus.dimensions !== spec.dimensions || !Array.isArray(corpus.items)) {
    return rows;
  }
  const verified = await proveStoredCorpus(corpus).catch(() => null);
  const vectors = verified ? await readCorpusVectors(verified).catch(() => null) : null;
  if (!vectors || vectors.length < corpus.items.length * spec.dimensions) {
    return rows;
  }
  for (const item of verified.items) {
    if (typeof item.inputHash !== "string" || item.inputHash.length === 0) {
      continue;
    }
    const row = Number(item.row);
    if (!Number.isInteger(row) || row < 0) {
      continue;
    }
    rows.set(item.inputHash, vectors.slice(row * spec.dimensions, (row + 1) * spec.dimensions));
  }
  return rows;
}

// Only this module's successful byte proof can create a searchable corpus.
const corpusProofToken = Symbol("verified corpus");
class VerifiedCorpus {
  #bytes;
  constructor(token, record, items, bytes) {
    if (token !== corpusProofToken) throw new Error("corpus byte proof is required");
    Object.assign(this, record, { kind: "verified-current", items: Object.freeze(items.map((item) => Object.freeze({ ...item }))) });
    this.shards = Object.freeze(record.shards.map((shard) => Object.freeze({ ...shard })));
    this.#bytes = bytes.slice(0);
    Object.freeze(this);
  }
  read(key) {
    if (this.shards.length !== 1 || this.shards[0].key !== key) throw new Error("unknown verified corpus blob");
    return this.#bytes.slice(0);
  }
}

class AbsentCorpus { kind = "absent"; }
class DownloadingCorpus { kind = "downloading"; }
class StaleCorpus {
  kind = "stale";
  constructor(reason) { this.reason = reason; }
}

async function storedCorpusBytes(record, read = getBinary) {
  const buffers = [];
  let length = 0;
  for (const shard of record.shards || []) {
    const bytes = await read(shard.key);
    if (bytes.byteLength !== shard.byteLen) throw new Error("missing or damaged corpus vector blob");
    buffers.push(bytes);
    length += bytes.byteLength;
  }
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (const buffer of buffers) { bytes.set(new Uint8Array(buffer), offset); offset += buffer.byteLength; }
  return bytes.buffer;
}

async function proveStoredCorpus(record, read = getBinary) {
  if (!record?.rawItemsKey || !record.itemsSha256 || !record.vectorSha256) {
    throw new Error("stored corpus requires a verified update");
  }
  const [raw, bytes] = await Promise.all([read(record.rawItemsKey), storedCorpusBytes(record, read)]);
  await verifySha256(raw, record.itemsSha256, "stored corpus items");
  await verifySha256(bytes, record.vectorSha256, "stored corpus vectors");
  const parsed = parseJsonBytes(raw, "stored corpus items");
  const items = record.itemsFormat === "local" ? parsed : normalizeRemoteItems(parsed, record.corpusId);
  if (!Array.isArray(items) || items.length !== record.rowCount) throw new Error("stored corpus items have the wrong row count");
  validateVectorBytes(bytes, record.dimensions, record.elementType);
  const expected = record.rowCount * record.dimensions * bytesPerVectorElement(record.elementType);
  if (bytes.byteLength !== expected) throw new Error("stored corpus vectors have the wrong row count");
  // Content records always hold one complete vector blob, including migrated local shards.
  return new VerifiedCorpus(corpusProofToken, record, items, bytes);
}

async function corpusState(pack, identity, corpusId, read = getBinary) {
  const record = pack?.corpora?.[corpusId];
  if (downloadingCorpora.has(`${activeModelSpec().modelKey}:${corpusId}`)) return new DownloadingCorpus();
  if (!record) return new AbsentCorpus();
  const issue = packCompatibilityIssue(pack, identity, corpusId);
  if (issue) return new StaleCorpus(issue);
  if (record.state === "downloading") return new DownloadingCorpus();
  try { return await proveStoredCorpus(record, read); }
  catch (error) {
    // IndexedDB request failures say nothing about the bytes in the pack.
    if (error instanceof DOMException) throw error;
    return new StaleCorpus({ field: "byte-proof", corpusId, detail: errorMessage(error) });
  }
}

function contentBlobKey(hash) {
  if (!/^[0-9a-f]{64}$/.test(hash)) throw new Error("invalid corpus content SHA-256");
  return `content/sha256/${hash}`;
}

function referencedContentKeys(records) {
  const keys = new Set();
  for (const record of records) {
    for (const corpus of Object.values(record?.corpora || {})) {
      if (corpus.rawItemsKey) keys.add(corpus.rawItemsKey);
      for (const shard of corpus.shards || []) keys.add(shard.key);
    }
  }
  return keys;
}

function collectContentInTransaction(tx) {
  const records = tx.objectStore(META_STORE).getAll();
  records.onsuccess = () => {
    const references = referencedContentKeys(records.result);
    const store = tx.objectStore(BLOB_STORE);
    const cursor = store.openKeyCursor();
    cursor.onsuccess = () => {
      const current = cursor.result;
      if (!current) return;
      if (String(current.key).startsWith("content/sha256/") && !references.has(current.key)) store.delete(current.key);
      current.continue();
    };
  };
}

async function collectContentGarbage(db = null) {
  db ||= await openDb();
  // Both stores share one read-write transaction. Another tab cannot add a reference between the check and deletion.
  await transaction(db, [META_STORE, BLOB_STORE], "readwrite", collectContentInTransaction);
}

async function commitCorpus(packInfo, record, rawItems, vectors, db = null) {
  db ||= await openDb();
  const modelKey = packInfo.modelKey;
  const key = modelMetaKey("pack", modelKey);
  let pack;
  await transaction(db, [META_STORE, BLOB_STORE], "readwrite", (tx) => {
    const meta = tx.objectStore(META_STORE);
    const current = meta.get(key);
    current.onsuccess = () => {
      const old = current.result;
      const compatible = old?.vectorSpaceKey === packInfo.vectorSpaceKey
        && modelIdentityCompatibilityIssue(packInfo.modelIdentity, old.modelIdentity) === null;
      pack = { ...packInfo, corpora: { ...(compatible ? old.corpora : {}), [record.corpusId]: record } };
      const blobs = tx.objectStore(BLOB_STORE);
      blobs.put(rawItems, record.rawItemsKey);
      blobs.put(vectors, record.shards[0].key);
      meta.put(pack, key);
      // Hashing finished before the transaction. Blob publication, references, and collection are atomic across tabs.
      collectContentInTransaction(tx);
    };
  });
  return pack;
}

async function installRemoteCorpus(corpusManifest, manifest, previous, packBase, fetchItems, fetchVectors, read = getBinary) {
  const itemsHash = corpusManifest.items_sha256;
  const vectorHash = corpusManifest.vector_sha256;
  let raw = null;
  if (previous?.rawItemsKey) {
    try {
      raw = await read(previous.rawItemsKey);
      await verifySha256(raw, itemsHash, "reused corpus items");
    } catch (_) { raw = null; }
  }
  // Legacy packs kept only normalized items. Fetch their raw JSON once rather than guessing its original encoding.
  if (raw === null) {
    raw = await fetchItems(`${packBase}/${corpusManifest.items_url}`);
    await verifySha256(raw, itemsHash, corpusManifest.items_url);
  }
  const items = parseJsonBytes(raw, corpusManifest.items_url);
  if (!Array.isArray(items) || items.length !== corpusManifest.row_count) throw new Error("remote corpus items have the wrong row count");
  let vectors = null;
  if (previous && previous.inputHash === corpusManifest.input_hash
    && previous.rowCount === corpusManifest.row_count && previous.dimensions === corpusManifest.dimensions
    && previous.elementType === manifest.element_type) {
    try {
      vectors = await storedCorpusBytes(previous, read);
      await verifySha256(vectors, vectorHash, "reused corpus vectors");
    } catch (_) { vectors = null; }
  }
  if (vectors === null) {
    vectors = await fetchVectors(`${packBase}/${corpusManifest.vector_url}`);
    await verifySha256(vectors, vectorHash, corpusManifest.vector_url);
  }
  if (vectors.byteLength !== corpusManifest.vector_byte_len) throw new Error("remote corpus vectors have the wrong size");
  validateVectorBytes(vectors, corpusManifest.dimensions, manifest.element_type);
  const record = { corpusId: corpusManifest.corpus_id, inputHash: corpusManifest.input_hash,
    rowCount: corpusManifest.row_count, dimensions: corpusManifest.dimensions, elementType: manifest.element_type,
    items: normalizeRemoteItems(items, corpusManifest.corpus_id), itemsFormat: "remote",
    itemsSha256: itemsHash, vectorSha256: vectorHash, rawItemsKey: contentBlobKey(itemsHash),
    shards: [{ key: contentBlobKey(vectorHash), byteLen: vectors.byteLength }], state: "verified-current" };
  return { record, rawItems: raw, vectors };
}

async function loadRemotePackIfAvailable(corpus, remoteBaseUrl) {
  const spec = activeModelSpec();
  const runtime = activeQueryRuntime();
  logInfo("looking for remote vector pack", {
    remoteBaseUrl,
    runtime,
    corpus: corpusSummary(corpus),
  });
  const catalogUrl = remotePackUrl(remoteBaseUrl, "catalog.json");
  const catalog = await fetchRemoteJson(catalogUrl, "remote catalog", true);
  if (catalog === undefined) {
    return remoteMiss("catalog-unavailable", { catalogUrl });
  }
  logInfo("remote catalog loaded", {
    catalogUrl,
    catalog: catalogSummary(catalog),
  });
  const vectorSpace = selectCatalogVectorSpace(catalog, runtime);
  if (!vectorSpace) {
    return remoteMiss("no-compatible-vector-space", {
      runtime,
      catalog: catalogSummary(catalog),
    });
  }
  logInfo("selected remote vector space", {
    vectorSpace: vectorSpaceSummary(vectorSpace),
  });
  if (typeof vectorSpace.manifest_url !== "string" || !vectorSpace.manifest_url) {
    throw new Error("The remote catalog entry has no manifest URL.");
  }
  const manifestUrl = remotePackUrl(remoteBaseUrl, vectorSpace.manifest_url);
  const manifest = await fetchRemoteJson(manifestUrl, "remote manifest");
  logInfo("remote manifest loaded", {
    manifestUrl,
    manifest: manifestSummary(manifest),
  });
  const manifestIssue = manifestCompatibilityIssue(manifest, corpus, runtime, modelRuntime?.modelIdentity, spec, false);
  if (manifestIssue !== null) {
    throw new Error(`The remote manifest does not match this model or runtime: ${manifestIssue.field}.`);
  }
  const existing = activeModelPack(await getModelMeta("pack"));
  const packBase = manifestUrl.replace(/\/manifest\.json$/, "");
  const info = { source: "remote", packId: manifest.pack_id, modelKey: spec.modelKey,
    modelIdentity: manifestModelIdentity(manifest), inputHash: manifest.input_hash,
    inputFormatVersion: manifest.input_format_version, vectorSpaceKey: manifest.vector_space_key,
    pooling: manifest.pooling, maxWindowTokens: manifest.max_window_tokens, runtime,
    compatibleQueryRuntimes: manifest.compatible_query_runtimes || [] };
  let installed = false;
  for (const entry of manifest.corpora || []) {
    const issue = corpusManifestCompatibilityIssue(entry, corpus);
    if (issue?.field === "input_hash" && typeof entry.input_hash === "string" && entry.input_hash) {
      continue;
    }
    if (issue) {
      throw new Error(`Invalid remote corpus manifest: ${issue.field} for ${entry.corpus_id}.`);
    }
    await updateStatus("downloading-index", `Checking ${entry.corpus_id} vector pack.`);
    const downloadKey = `${spec.modelKey}:${entry.corpus_id}`;
    downloadingCorpora.add(downloadKey);
    try {
      const result = await installRemoteCorpus(entry, manifest, existing?.corpora?.[entry.corpus_id], packBase,
        (url) => fetchArrayBuffer(url, "remote corpus items"),
        (url) => fetchArrayBufferWithProgress(url, async () => {}));
      await commitCorpus(info, result.record, result.rawItems, result.vectors);
    } finally { downloadingCorpora.delete(downloadKey); }
    installed = true;
    vectorCache.clear();
  }
  if (!installed) {
    throw new Error("The remote pack has no current corpus.");
  }
  return remoteHit();
}

function selectCatalogVectorSpace(catalog, runtime) {
  const modelKey = activeModelSpec().modelKey;
  if (!Array.isArray(catalog?.models)
      || catalog.models.some((model) => typeof model?.model_key !== "string" || !model.model_key)) {
    throw new Error("The remote catalog has an invalid list of models.");
  }
  const model = catalog.models.find((item) => item.model_key === modelKey);
  if (!model) {
    return null;
  }
  if (!Array.isArray(model.vector_spaces)
      || model.vector_spaces.some((space) => !Array.isArray(space?.compatible_query_runtimes))) {
    throw new Error("The remote catalog model has invalid vector spaces.");
  }
  return model.vector_spaces.find((space) =>
    space.compatible_query_runtimes.some((candidate) =>
      runtimeMatches(candidate, runtime)
    )
  ) || null;
}

function remoteHit() {
  return { loaded: true };
}

function remoteMiss(reason, detail = null) {
  logWarn("remote vector pack rejected", { reason, detail });
  return { loaded: false, reason, detail };
}

function catalogSummary(catalog) {
  return {
    schemaVersion: catalog?.schema_version || null,
    models: (catalog?.models || []).map((model) => ({
      modelKey: model.model_key || null,
      vectorSpaces: (model.vector_spaces || []).map(vectorSpaceSummary),
    })),
  };
}

function vectorSpaceSummary(vectorSpace) {
  return {
    vectorSpaceKey: vectorSpace?.vector_space_key || null,
    latestPackId: vectorSpace?.latest_pack_id || null,
    manifestUrl: vectorSpace?.manifest_url || null,
    compatibleQueryRuntimes: vectorSpace?.compatible_query_runtimes || [],
  };
}

function manifestSummary(manifest) {
  return {
    schemaVersion: manifest?.schema_version || null,
    modelKey: manifest?.model_key || null,
    inputFormatVersion: manifest?.input_format_version || null,
    inputHash: shortHash(manifest?.input_hash),
    vectorSpaceKey: manifest?.vector_space_key || null,
    packId: manifest?.pack_id || null,
    dimensions: manifest?.dimensions || null,
    elementType: manifest?.element_type || null,
    pooling: manifest?.pooling || null,
    maxWindowTokens: manifest?.max_window_tokens || null,
    compatibleQueryRuntimes: manifest?.compatible_query_runtimes || [],
    corpora: (manifest?.corpora || []).map((corpus) => ({
      corpusId: corpus.corpus_id || null,
      inputHash: shortHash(corpus.input_hash),
      rowCount: corpus.row_count || null,
      dimensions: corpus.dimensions || null,
      vectorByteLen: corpus.vector_byte_len || null,
    })),
  };
}

function manifestCompatibilityIssue(manifest, corpus, runtime, identity = modelRuntime?.modelIdentity, spec = activeModelSpec(), requireCombinedHash = true) {
  if (!identity) return { field: "modelIdentity", expected: "loaded query model", actual: null };
  const modelIssue = modelIdentityCompatibilityIssue(manifestModelIdentity(manifest), identity);
  if (modelIssue !== null) return modelIssue;
  const expectedElementType = spec.vectorElementType || "f32le";
  for (const [field, actual, expected] of [
    ["schema_version", manifest.schema_version, 1],
    ["model_key", manifest.model_key, spec.modelKey],
    ["input_hash", manifest.input_hash, corpus.inputHash],
    ["input_format_version", manifest.input_format_version, corpus.inputFormatVersion],
    ["dimensions", manifest.dimensions, spec.dimensions],
    ["element_type", manifest.element_type, expectedElementType],
    ["normalized", manifest.normalized, true],
    ["distance", manifest.distance, "dot"],
    ["vector_space_key", manifest.vector_space_key, spec.localVectorSpaceKey],
    ["pooling", manifest.pooling, spec.outputPooling],
    ["max_window_tokens", manifest.max_window_tokens, spec.maxSequenceLength],
  ]) {
    if (field === "input_hash" && !requireCombinedHash) continue;
    if (actual !== expected) {
      return {
        field,
        expected: summarizeCompatibilityValue(expected),
        actual: summarizeCompatibilityValue(actual),
        corpus: corpusSummary(corpus),
        manifest: manifestSummary(manifest),
        runtime,
      };
    }
  }
  if (!(manifest.compatible_query_runtimes || []).some((candidate) =>
    runtimeMatches(candidate, runtime, spec)
  )) {
    return {
      field: "compatible_query_runtimes",
      expected: runtime,
      actual: manifest.compatible_query_runtimes || [],
      corpus: corpusSummary(corpus),
      manifest: manifestSummary(manifest),
      runtime,
    };
  }
  return null;
}

function corpusManifestCompatibilityIssue(corpusManifest, corpus) {
  const spec = activeModelSpec();
  const expectedElementSize = bytesPerVectorElement(spec.vectorElementType || "f32le");
  const expectedHash = corpusManifest.corpus_id === "vlacku-en"
    ? corpus.dictionaryHash
    : corpusManifest.corpus_id === "cukta-cll"
      ? corpus.cllHash
      : null;
  if (expectedHash === null) {
    return {
      field: "corpus_id",
      expected: ["vlacku-en", "cukta-cll"],
      actual: corpusManifest.corpus_id || null,
      corpus: corpusSummary(corpus),
      corpusManifest: manifestSummary({ corpora: [corpusManifest] }).corpora[0],
    };
  }
  for (const [field, actual, expected] of [
    ["input_hash", corpusManifest.input_hash, expectedHash],
    ["dimensions", corpusManifest.dimensions, spec.dimensions],
    ["vector_byte_len", corpusManifest.vector_byte_len, corpusManifest.row_count * spec.dimensions * expectedElementSize],
  ]) {
    if (actual !== expected) {
      return {
        field,
        corpusId: corpusManifest.corpus_id,
        expected: summarizeCompatibilityValue(expected),
        actual: summarizeCompatibilityValue(actual),
        corpus: corpusSummary(corpus),
        corpusManifest: manifestSummary({ corpora: [corpusManifest] }).corpora[0],
      };
    }
  }
  return null;
}

function bytesPerVectorElement(elementType) {
  if (elementType === "f32le") {
    return 4;
  }
  if (elementType === "f16le") {
    return 2;
  }
  throw new Error(`unsupported vector element type: ${elementType}`);
}

function summarizeCompatibilityValue(value) {
  if (typeof value === "string" && value.length === 64) {
    return shortHash(value);
  }
  return value;
}

function runtimeMatches(candidate, runtime, spec = activeModelSpec()) {
  return typeof candidate?.runtime === "string"
    && candidate.runtime === runtime?.runtime
    && candidate?.dtype === runtime?.dtype
    && (!candidate.device || candidate.device === runtime?.device)
    && (!candidate.version || candidate.version === runtime?.version)
    && candidate?.pooling === spec.outputPooling
    && candidate?.max_window_tokens === spec.maxSequenceLength;
}

function f2llmRuntimeDescriptor(runtime) {
  const runtimeSpec = runtimeSpecForRuntime(runtime);
  if (runtimeSpec) {
    return {
      runtime: runtime.runtime,
      version: runtime.version || runtimeSpec.version,
      dtype: runtime.dtype,
      device: runtime.device,
      pooling: activeOutputPooling(),
      max_window_tokens: activeModelSpec().maxSequenceLength,
    };
  }
  throw new Error(`unsupported F2LLM runtime: ${runtime?.runtime || "missing"}`);
}

function runtimeSpecForRuntime(runtime) {
  const spec = activeModelSpec();
  return [spec.customRuntime, spec.wasmRuntime].find((candidate) =>
    candidate?.runtime === runtime?.runtime
  ) || null;
}

function queryRuntimeFromModelRuntime(runtime) {
  return f2llmRuntimeDescriptor(runtime);
}

function activeQueryRuntime() {
  if (!modelRuntime) {
    throw new Error(`${activeModelSpec().label} query model is not loaded`);
  }
  return queryRuntimeFromModelRuntime(modelRuntime);
}

function isCustomWebGpuRuntime(runtime) {
  return runtime?.runtime === activeModelSpec().customRuntime.runtime && runtime?.device === "webgpu";
}

function activeModelPack(pack) {
  return pack?.modelKey === activeModelSpec().modelKey ? pack : null;
}

function packCompatibilityIssue(pack, corpusIdentity, selectedCorpusId = null) {
  const corpusIssue = packCorpusCompatibilityIssue(pack, corpusIdentity, selectedCorpusId);
  if (corpusIssue !== null) {
    return corpusIssue;
  }
  const identityIssue = modelIdentityCompatibilityIssue(pack.modelIdentity);
  if (identityIssue !== null) return identityIssue;
  const spec = activeModelSpec();
  for (const [field, actual, expected] of [
    ["modelKey", pack.modelKey, spec.modelKey],
    ["vectorSpaceKey", pack.vectorSpaceKey, spec.localVectorSpaceKey],
    ["pooling", pack.pooling, spec.outputPooling],
    ["maxWindowTokens", pack.maxWindowTokens, spec.maxSequenceLength],
  ]) {
    if (actual !== expected) {
      return {
        field,
        expected: summarizeCompatibilityValue(expected),
        actual: summarizeCompatibilityValue(actual),
      };
    }
  }
  for (const corpusId of selectedCorpusId ? [selectedCorpusId] : ["vlacku-en", "cukta-cll"]) {
    const corpus = pack.corpora[corpusId];
    if (corpus.dimensions !== spec.dimensions) {
      return {
        field: "dimensions",
        corpusId,
        expected: spec.dimensions,
        actual: corpus.dimensions ?? null,
      };
    }
  }
  const runtime = expectedQueryRuntime();
  if (!packCompatibleWithRuntime(pack, runtime, null)) {
    return runtimeCompatibilityIssue(pack, runtime);
  }
  return null;
}

function packCorpusCompatibilityIssue(pack, corpusIdentity, selectedCorpusId = null) {
  if (!pack || !corpusIdentity) {
    return {
      field: "pack",
      expected: "persisted pack and current corpus identity",
      actual: pack ? "missing corpus identity" : "missing pack",
    };
  }
  for (const [field, actual, expected] of [
    ["inputHash", pack.inputHash, corpusIdentity.inputHash],
    ["inputFormatVersion", pack.inputFormatVersion, corpusIdentity.inputFormatVersion],
  ]) {
    if (field === "inputHash" && selectedCorpusId !== null) continue;
    if (actual !== expected) {
      return {
        field,
        expected: summarizeCompatibilityValue(expected),
        actual: summarizeCompatibilityValue(actual),
      };
    }
  }
  for (const corpusId of selectedCorpusId ? [selectedCorpusId] : ["vlacku-en", "cukta-cll"]) {
    const actual = pack.corpora?.[corpusId];
    const expected = corpusIdentity.corpora?.[corpusId];
    if (!actual || !expected) {
      return {
        field: "corpora",
        corpusId,
        expected: expected || "current corpus identity",
        actual: actual || "persisted pack corpus",
      };
    }
    for (const [field, actualValue, expectedValue] of [
      ["inputHash", actual.inputHash, expected.inputHash],
      ["rowCount", actual.rowCount, expected.rowCount],
      ["items.length", Array.isArray(actual.items) ? actual.items.length : null, expected.rowCount],
    ]) {
      if (actualValue !== expectedValue) {
        return {
          field,
          corpusId,
          expected: summarizeCompatibilityValue(expectedValue),
          actual: summarizeCompatibilityValue(actualValue),
        };
      }
    }
  }
  return null;
}

function expectedQueryRuntime() {
  const spec = activeModelSpec();
  const runtime = activeRuntimeMode === "wasm" ? spec.wasmRuntime : spec.customRuntime;
  return f2llmRuntimeDescriptor(runtime);
}

function runtimeCompatibilityIssue(pack, runtime) {
  return {
    field: "compatibleQueryRuntimes",
    expected: runtime,
    actual: pack.compatibleQueryRuntimes || (pack.runtime ? [pack.runtime] : []),
  };
}

function searchPackCompatibilityError(compatibilityIssue) {
  return {
    hits: [],
    message: NEEDS_UPDATE_SEARCH_MESSAGE,
    error: {
      code: NEEDS_UPDATE_ERROR_CODE,
      message: NEEDS_UPDATE_SEARCH_MESSAGE,
      compatibilityIssue,
    },
  };
}

function activeStoredModelRuntime(runtime) {
  if (!runtime) {
    return null;
  }
  const spec = activeModelSpec();
  return runtime.modelKey === spec.modelKey ? runtime : null;
}

function activeStatusMeta(meta) {
  if (!meta) {
    return null;
  }
  const spec = activeModelSpec();
  return meta.modelKey === spec.modelKey ? meta : null;
}

function modelBytesForRuntime(runtime) {
  const spec = activeModelSpec();
  return spec.modelSizeEstimates[runtime?.dtype] || 0;
}

function packCompatibleWithRuntime(pack, runtime, identity = modelRuntime?.modelIdentity) {
  if (!pack || pack.modelKey !== activeModelSpec().modelKey
      || modelIdentityCompatibilityIssue(pack.modelIdentity, identity) !== null) {
    return false;
  }
  const runtimes = pack.compatibleQueryRuntimes || (pack.runtime ? [pack.runtime] : []);
  return runtimes.some((candidate) => runtimeMatches(candidate, runtime));
}

function cachedPackMatchesCorpus(pack, corpus, runtime, vectorSpaceKey) {
  return pack?.source === "browser"
    && Object.values(pack.corpora || {}).length === 2
    && Object.values(pack.corpora).every((corpus) => corpus.rawItemsKey && corpus.itemsSha256 && corpus.vectorSha256)
    && pack.modelKey === activeModelSpec().modelKey
    && packCorpusCompatibilityIssue(pack, corpusIdentityFromCorpus(corpus)) === null
    && pack.vectorSpaceKey === vectorSpaceKey
    && pack.pooling === activeOutputPooling()
    && pack.maxWindowTokens === activeModelSpec().maxSequenceLength
    && packCompatibleWithRuntime(pack, runtime);
}

function remotePackVectorBytes(manifest) {
  let total = 0;
  for (const corpus of manifest.corpora || []) {
    total += corpus.vector_byte_len || 0;
  }
  return total;
}

async function fetchRemoteJson(url, label, allowNotFound = false) {
  const response = await fetch(url, { cache: "no-cache" });
  if (allowNotFound && response.status === 404) {
    return undefined;
  }
  if (!response.ok) {
    throw new Error(`Could not read ${label}: HTTP ${response.status}.`);
  }
  const text = await response.text();
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new Error(`Could not read ${label}: ${errorMessage(error)}`);
  }
}

function modelFileError(state, cause, issue) {
  const message = errorMessage(cause);
  return Object.assign(new Error(message, { cause }), { modelFiles: { state, cause: message, issue } });
}

function modelFile(url, length, digest) {
  if (!Number.isSafeInteger(length) || length <= 0) throw new Error(`Invalid byte length for ${url}`);
  return { url, length, digest: requireSha256(digest, url) };
}

async function describeModel(spec, mode) {
  try {
    const manifestUrl = new URL(`${spec.customRuntime.artifactBaseUrl}/manifest.json`, globalThis.location.href).href;
    const bytes = await fetchArrayBufferFresh(manifestUrl, "WebGPU manifest");
    const { manifest, modelIdentity } = await readModelArtifactIdentity(bytes, spec);
    const files = new Map();
    const add = (entry, digest) => {
      const path = entry.url;
      // Apply the same path rules as ArtifactPath before setup can fetch this file.
      if (typeof path !== "string" || !path.trim() || /[\\:?#%\p{Cc}]/u.test(path)
          || path.split("/").some(part => !part || part === "." || part === "..")) {
        throw new Error(`Invalid model path: ${path}`);
      }
      const url = new URL(path, manifestUrl).href;
      const file = modelFile(url, entry.byte_length, digest);
      const prior = files.get(url);
      if (url === manifestUrl || (prior && (prior.length !== file.length || prior.digest !== file.digest))) {
        throw new Error(`Conflicting model path: ${path}`);
      }
      files.set(url, file);
      return file;
    };
    const tokenizer = add(manifest.tokenizer, modelIdentity.tokenizerSha256);
    let onnx;
    if (mode === "wasm") {
      onnx = await describeOnnx(spec, modelIdentity);
      files.set(onnx.url, onnx);
    } else {
      const tensors = Object.values(manifest.tensors ?? {});
      if (!tensors.length) throw new Error("Missing model tensors");
      for (const tensor of tensors) {
        const parts = tensor.kind === "f32" ? ["data"]
          : ["q4_onnx_gather", "q4_onnx_matmul"].includes(tensor.kind) ? ["qweight", "scales", "zero_points"] : null;
        if (!parts) throw new Error(`Unknown tensor kind: ${tensor.kind}`);
        for (const part of parts) {
          const chunks = tensor[part]?.chunks;
          if (!Array.isArray(chunks) || !chunks.length) throw new Error(`Missing ${part} chunks`);
          let offset = 0;
          for (const chunk of chunks) {
            if (chunk.byte_offset !== offset || offset % 4 !== 0) throw new Error(`Invalid ${part} offset`);
            offset += add(chunk, chunk.sha256).length;
          }
          if (offset !== tensor[part].byte_length) throw new Error(`Invalid ${part} length`);
        }
      }
    }
    return { manifestUrl, bytes, modelIdentity, files, tokenizer, onnx };
  } catch (error) {
    throw modelFileError("check-error", error);
  }
}

function requireInstalledIdentity(pack, stored, plan) {
  const issue = identityIssue(pack, stored, plan.modelIdentity);
  if (issue) throw modelFileError("outdated", "Model identity changed", issue);
}

async function storageOperation(operation) {
  try {
    return await operation();
  } catch (error) {
    throw modelFileError(error?.name === "QuotaExceededError" ? "quota" : "unavailable", error);
  }
}

// Use the actual metadata read as the IndexedDB probe. Chromium can report
// UnknownError for denied site data, so require independent evidence of denial.
async function storageProblem(databaseError = null) {
  const denied = error => error?.name === "SecurityError" || error?.name === "NotAllowedError";
  if (denied(databaseError)) return { state: "unavailable" };
  try {
    await caches.has(MODEL_CACHE_NAME);
  } catch (error) {
    if (!databaseError || (databaseError.name === "UnknownError" && denied(error))) {
      return { state: "unavailable" };
    }
  }
  if (databaseError) throw databaseError;
  return null;
}

async function checkModelFiles(spec, pack, stored) {
  try {
    const problem = await storageProblem();
    if (problem) return problem;
    if (!pack) return { state: "not-installed" };
    const plan = await describeModel(spec, activeRuntimeMode);
    requireInstalledIdentity(pack, stored, plan);
    await readAllFiles(plan, readStoredFile);
    return { state: "ready" };
  } catch (error) {
    if (!error?.modelFiles) throw error;
    return error.modelFiles;
  }
}

async function readAllFiles(plan, read) {
  for (const file of plan.files.values()) await read(file);
}

async function verifyFile(file, bytes) {
  if (bytes.byteLength !== file.length) throw modelFileError("damaged", `Byte length mismatch for ${file.url}`);
  if (await sha256Hex(bytes) !== file.digest) throw modelFileError("damaged", `SHA-256 mismatch for ${file.url}`);
  return bytes;
}

async function readStoredFile(file) {
  const request = new Request(file.url, { method: "GET" });
  const response = await storageOperation(() => caches.match(request, { cacheName: MODEL_CACHE_NAME }));
  if (!response) throw modelFileError("missing", `Missing model file: ${file.url}`);
  return verifyFile(file, await storageOperation(() => response.arrayBuffer()));
}

function installer(cache) {
  return async file => {
    try {
      return await readStoredFile(file);
    } catch (error) {
      if (!["missing", "damaged"].includes(error.modelFiles?.state)) throw error;
    }
    const bytes = await verifyFile(file, await fetchArrayBufferFresh(file.url, "model file"));
    const request = new Request(file.url, { method: "GET" });
    await storageOperation(() => cache.put(request, new Response(bytes)));
    return bytes;
  };
}

async function fetchArrayBufferFresh(url, label = "binary") {
  logInfo("fetching fresh binary", { label, url });
  const request = new Request(url, {
    method: "GET",
    cache: "reload",
  });
  const response = await fetch(request);
  if (!response.ok) {
    logWarn("fresh binary fetch returned non-OK response", {
      label,
      url,
      status: response.status,
      statusText: response.statusText,
    });
    throw new Error(`failed to fetch ${url}: ${response.status}`);
  }
  logInfo("fresh binary fetch response ready", {
    label,
    url,
    contentLength: response.headers.get("content-length"),
    contentEncoding: response.headers.get("content-encoding"),
  });
  return response.arrayBuffer();
}

async function removeCachedModelArtifacts(spec) {
  const prefixes = modelArtifactUrlPrefixes(spec);
  try {
    const cache = await caches.open(MODEL_CACHE_NAME);
    for (const request of await cache.keys()) {
      const url = request.url;
      if (prefixes.some((prefix) => url.startsWith(prefix))) {
        await cache.delete(request);
      }
    }
    return true;
  } catch {
    // The index has already been removed even if the browser denies cleanup.
    return false;
  }
}

function modelArtifactUrlPrefixes(spec) {
  const prefixes = [];
  if (spec.customRuntime?.artifactBaseUrl) {
    prefixes.push(new URL(`${spec.customRuntime.artifactBaseUrl.replace(/\/+$/, "")}/`, globalThis.location.href).href);
  }
  if (spec.wasmRuntime?.onnxUrl) {
    prefixes.push(new URL(spec.wasmRuntime.onnxUrl, globalThis.location.href).href);
  }
  return prefixes;
}

async function fetchArrayBuffer(url, label = "binary") {
  logInfo("fetching binary", { label, url });
  const response = await fetch(url);
  if (!response.ok) {
    logWarn("binary fetch returned non-OK response", {
      label,
      url,
      status: response.status,
      statusText: response.statusText,
    });
    throw new Error(`failed to fetch ${url}: ${response.status}`);
  }
  logInfo("binary fetch response ready", {
    label,
    url,
    contentLength: response.headers.get("content-length"),
    contentEncoding: response.headers.get("content-encoding"),
  });
  return response.arrayBuffer();
}

async function fetchArrayBufferWithProgress(url, onProgress) {
  logInfo("fetching binary with progress", { url });
  const response = await fetch(url);
  if (!response.ok) {
    logWarn("binary progress fetch returned non-OK response", {
      url,
      status: response.status,
      statusText: response.statusText,
    });
    throw new Error(`failed to fetch ${url}: ${response.status}`);
  }
  logInfo("binary progress fetch response ready", {
    url,
    contentLength: response.headers.get("content-length"),
    contentEncoding: response.headers.get("content-encoding"),
  });
  if (!response.body?.getReader) {
    const buffer = await response.arrayBuffer();
    await onProgress(buffer.byteLength);
    return buffer;
  }
  const reader = response.body.getReader();
  const chunks = [];
  let loaded = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) {
      break;
    }
    chunks.push(value);
    loaded += value.byteLength;
    await onProgress(loaded);
  }
  const bytes = new Uint8Array(loaded);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes.buffer;
}

async function verifySha256(buffer, expected, name) {
  const actual = await sha256Hex(buffer);
  if (actual !== expected) {
    logWarn("SHA-256 verification failed", {
      name,
      expected: summarizeCompatibilityValue(expected),
      actual: summarizeCompatibilityValue(actual),
      byteLength: buffer.byteLength,
    });
    throw new Error(`${name} SHA-256 mismatch`);
  }
  logInfo("SHA-256 verified", {
    name,
    sha256: summarizeCompatibilityValue(actual),
    byteLength: buffer.byteLength,
  });
}

async function sha256Hex(buffer) {
  const digest = await crypto.subtle.digest("SHA-256", buffer);
  return Array.from(new Uint8Array(digest))
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

function parseJsonBytes(buffer, name) {
  const text = new TextDecoder("utf-8", { fatal: true }).decode(buffer);
  try {
    return JSON.parse(text);
  } catch (error) {
    throw new Error(`invalid JSON from ${name}: ${errorMessage(error)}`);
  }
}

async function readCorpusVectors(corpus, readBinary = getBinary) {
  if (corpus instanceof VerifiedCorpus) readBinary = (key) => corpus.read(key);
  const cacheKey = corpusVectorCacheKey(corpus);
  const cached = vectorCache.get(cacheKey);
  if (cached) {
    return cached;
  }
  const buffers = [];
  let totalBytes = 0;
  for (const shard of corpus.shards || []) {
    const buffer = await readVectorShard(corpus, shard, readBinary);
    buffers.push(buffer);
    totalBytes += buffer.byteLength;
  }
  const combined = new Uint8Array(totalBytes);
  let offset = 0;
  for (const buffer of buffers) {
    combined.set(new Uint8Array(buffer), offset);
    offset += buffer.byteLength;
  }
  const elementType = corpus.elementType || "f32le";
  const vectors = elementType === "f32le"
    ? new Float32Array(combined.buffer)
    : elementType === "f16le"
      ? f16leBytesToF32(combined.buffer)
      : null;
  if (vectors === null) {
    throw new Error(`unsupported CPU vector element type: ${elementType}`);
  }
  if (vectors.length !== corpus.rowCount * corpus.dimensions) throw new Error("stored vector row count is incorrect");
  vectorCache.set(cacheKey, vectors);
  return vectors;
}

function corpusVectorCacheKey(corpus) {
  const shards = (corpus.shards || [])
    .map((shard) => `${shard.key || ""}:${shard.byteLen || 0}`)
    .join("|");
  return [
    corpus.corpusId || "",
    corpus.inputHash || "",
    corpus.rowCount || 0,
    corpus.dimensions || 0,
    corpus.elementType || "f32le",
    shards,
  ].join("::");
}

function f16leBytesToF32(buffer) {
  const input = new DataView(buffer);
  const output = new Float32Array(buffer.byteLength / 2);
  for (let offset = 0, index = 0; offset < buffer.byteLength; offset += 2, index += 1) {
    output[index] = f16ToF32(input.getUint16(offset, true));
  }
  return output;
}

function f16ToF32(bits) {
  const sign = (bits & 0x8000) ? -1 : 1;
  const exponent = (bits >> 10) & 0x1f;
  const fraction = bits & 0x03ff;
  if (exponent === 0) {
    return fraction === 0
      ? sign * 0
      : sign * 2 ** -14 * (fraction / 1024);
  }
  if (exponent === 0x1f) {
    return fraction === 0 ? sign * Infinity : NaN;
  }
  return sign * 2 ** (exponent - 15) * (1 + fraction / 1024);
}

const F32_BITS = new DataView(new ArrayBuffer(4));

function roundShiftToEven(value, shift) {
  const divisor = 2 ** shift;
  const quotient = Math.floor(value / divisor);
  const remainder = value % divisor;
  return quotient + Number(remainder > divisor / 2 || (remainder === divisor / 2 && quotient % 2 === 1));
}

function f32ToF16Bits(value) {
  F32_BITS.setFloat32(0, value, true);
  const bits = F32_BITS.getUint32(0, true);
  const sign = (bits >>> 16) & 0x8000;
  const exponent = (bits >>> 23) & 0xff;
  const fraction = bits & 0x7fffff;
  if (exponent === 0xff) {
    return sign | 0x7c00 | (fraction === 0 ? 0 : 0x0200);
  }
  const unbiased = exponent - 127;
  if (unbiased > 15) return sign | 0x7c00;
  if (unbiased < -25) return sign;
  if (unbiased < -14) {
    return sign | roundShiftToEven(0x800000 | fraction, -unbiased - 1);
  }
  // Addition carries a rounded significand into the exponent, including infinity.
  return sign | (((unbiased + 15) << 10) + roundShiftToEven(fraction, 13));
}

// Rust computes both sets with the shared dictionary eligibility predicate.
function parseEntryEligibility(json) {
  const value = JSON.parse(json);
  if (value === null) return null;
  if (typeof value !== "object" || !Array.isArray(value.eligible) || !Array.isArray(value.withoutVoteFilter)) {
    throw new Error("embedding entry eligibility must contain two arrays of entry IDs");
  }
  for (const ids of [value.eligible, value.withoutVoteFilter]) {
    if (!ids.every((id) => Number.isSafeInteger(id) && id >= 0)) {
      throw new Error("embedding entry IDs must be nonnegative safe integers");
    }
  }
  const eligible = new Set(value.eligible);
  const withoutVoteFilter = new Set(value.withoutVoteFilter);
  for (const id of eligible) {
    if (!withoutVoteFilter.has(id)) throw new Error("eligible entries must also pass without the vote filter");
  }
  return { eligible, withoutVoteFilter };
}

// The one-hit retry tells Rust whether votes caused an empty result.
function rankSearchResults(rank, count, eligibility) {
  const hits = rank(count, eligibility?.eligible ?? null);
  const voteFilterProbe = hits.length === 0 && eligibility !== null
    ? rank(1, eligibility.withoutVoteFilter)[0] ?? null
    : null;
  return { hits, voteFilterProbe, message: hits.length === 0 && voteFilterProbe === null ? "No matches found." : null };
}

function rankHits(vectors, query, items, dimensions, limit, kindFilters, eligibleIds = null) {
  requireVector(query, dimensions, "query");
  if (vectors.length !== items.length * dimensions) {
    throw new Error("stored vector dimensions do not match the item count");
  }
  const rowCount = items.length;
  const limitCount = Math.trunc(Number(limit) || 0);
  if (limitCount <= 0) {
    return rankAllHits(vectors, query, items, dimensions, rowCount, kindFilters, eligibleIds);
  }
  const hits = [];
  for (let row = 0; row < rowCount; row += 1) {
    if (!itemMatchesKindFilters(items[row], kindFilters) || (eligibleIds !== null && !eligibleIds.has(items[row].id))) {
      continue;
    }
    let score = 0;
    const base = row * dimensions;
    for (let dim = 0; dim < dimensions; dim += 1) {
      score += vectors[base + dim] * query[dim];
    }
    requireFiniteScore(score);
    const candidate = { id: items[row].id, score };
    if (hits.length < limitCount) {
      hits.push(candidate);
      continue;
    }
    const worstIndex = worstHitIndex(hits);
    if (worstIndex !== -1 && compareHits(candidate, hits[worstIndex]) < 0) {
      hits[worstIndex] = candidate;
    }
  }
  hits.sort(compareHits);
  return hits;
}

function rankHitsFromScores(scores, items, limit, kindFilters, eligibleIds = null) {
  if (scores.length !== items.length) throw new Error("score count does not match the item count");
  for (const score of scores) requireFiniteScore(score);
  const rowCount = items.length;
  const limitCount = Math.trunc(Number(limit) || 0);
  if (limitCount <= 0) {
    return rankAllHitsFromScores(scores, items, rowCount, kindFilters, eligibleIds);
  }
  const hits = [];
  for (let row = 0; row < rowCount; row += 1) {
    if (!itemMatchesKindFilters(items[row], kindFilters) || (eligibleIds !== null && !eligibleIds.has(items[row].id))) {
      continue;
    }
    const candidate = { id: items[row].id, score: scores[row] };
    if (hits.length < limitCount) {
      hits.push(candidate);
      continue;
    }
    const worstIndex = worstHitIndex(hits);
    if (worstIndex !== -1 && compareHits(candidate, hits[worstIndex]) < 0) {
      hits[worstIndex] = candidate;
    }
  }
  hits.sort(compareHits);
  return hits;
}

function rankAllHits(vectors, query, items, dimensions, rowCount, kindFilters, eligibleIds) {
  const hits = [];
  for (let row = 0; row < rowCount; row += 1) {
    if (!itemMatchesKindFilters(items[row], kindFilters) || (eligibleIds !== null && !eligibleIds.has(items[row].id))) {
      continue;
    }
    let score = 0;
    const base = row * dimensions;
    for (let dim = 0; dim < dimensions; dim += 1) {
      score += vectors[base + dim] * query[dim];
    }
    requireFiniteScore(score);
    hits.push({ id: items[row].id, score });
  }
  hits.sort(compareHits);
  return hits;
}

function rankAllHitsFromScores(scores, items, rowCount, kindFilters, eligibleIds) {
  const hits = [];
  for (let row = 0; row < rowCount; row += 1) {
    if (!itemMatchesKindFilters(items[row], kindFilters) || (eligibleIds !== null && !eligibleIds.has(items[row].id))) {
      continue;
    }
    hits.push({ id: items[row].id, score: scores[row] });
  }
  hits.sort(compareHits);
  return hits;
}

function compareHits(left, right) {
  return right.score - left.score || left.id - right.id;
}

function worstHitIndex(hits) {
  let worstIndex = -1;
  for (let index = 0; index < hits.length; index += 1) {
    if (worstIndex === -1 || compareHits(hits[index], hits[worstIndex]) > 0) {
      worstIndex = index;
    }
  }
  return worstIndex;
}

function itemMatchesKindFilters(item, kindFilters) {
  if (kindFilters.length === 0) {
    return true;
  }
  const kind = normalizeWordTypeFilter(item?.kind || "");
  return kind.length > 0 && kindFilters.some((wanted) => matchesWordTypeFilter(wanted, kind));
}

function matchesWordTypeFilter(wanted, normalizedType) {
  return wanted === normalizedType
    || (wanted === "cmavo" && isCmavoLike(normalizedType))
    || (wanted === "letteral" && isLetteralLike(normalizedType))
    || (wanted === "cmevla" && isCmevlaLike(normalizedType))
    || (wanted === "gismu" && isGismuLike(normalizedType))
    || (wanted === "fu'ivla" && isFuhivlaLike(normalizedType))
    || (wanted === "lujvo" && isLujvoLike(normalizedType))
    || (wanted === "brivla" && isBrivlaLike(normalizedType));
}

function normalizeWordTypeFilter(value) {
  return String(value || "").trim().toLowerCase().split(" ").join("-");
}

function isCmavoLike(normalizedType) {
  return normalizedType === "cmavo"
    || normalizedType.startsWith("cmavo-")
    || normalizedType === "experimental-cmavo"
    || normalizedType === "obsolete-cmavo";
}

function isLetteralLike(normalizedType) {
  return normalizedType === "bu-letteral" || normalizedType === "letteral";
}

function isCmevlaLike(normalizedType) {
  return normalizedType === "cmevla" || normalizedType === "obsolete-cmevla";
}

function isGismuLike(normalizedType) {
  return normalizedType === "gismu" || normalizedType === "experimental-gismu";
}

function isFuhivlaLike(normalizedType) {
  return normalizedType === "fu'ivla" || normalizedType === "obsolete-fu'ivla";
}

function isLujvoLike(normalizedType) {
  return normalizedType === "lujvo"
    || normalizedType === "zei-lujvo"
    || normalizedType === "obsolete-zei-lujvo";
}

function isBrivlaLike(normalizedType) {
  return isGismuLike(normalizedType)
    || isLujvoLike(normalizedType)
    || isFuhivlaLike(normalizedType);
}

function corpusSupportsKindFilters(corpus) {
  return (corpus.items || []).some((item) =>
    typeof item.kind === "string" && item.kind.length > 0
  );
}

function parseStringArray(json) {
  const value = JSON.parse(json || "[]");
  if (!Array.isArray(value)) {
    throw new Error("embedding search filters must be a JSON array");
  }
  return value.filter((item) => typeof item === "string");
}

function requireFiniteScore(score) {
  if (!Number.isFinite(score)) throw new Error("embedding score must be finite");
}

function requireVector(vector, dimensions, label = "embedding") {
  if (!Number.isSafeInteger(dimensions) || dimensions <= 0 || vector?.length !== dimensions) {
    throw new Error(`${label} dimension mismatch: expected ${dimensions}, got ${vector?.length}`);
  }
  let norm = 0;
  for (const value of vector) {
    if (!Number.isFinite(value)) throw new Error(`${label} contains a non-finite component`);
    norm = Math.hypot(norm, value);
  }
  if (!Number.isFinite(norm) || norm <= 0) throw new Error(`${label} norm must be finite and positive`);
  return norm;
}

function normalize(vector, dimensions) {
  const norm = requireVector(vector, dimensions);
  for (let index = 0; index < vector.length; index += 1) vector[index] /= norm;
}

function validateVectorBytes(buffer, dimensions, elementType) {
  const elementSize = bytesPerVectorElement(elementType);
  if (!Number.isSafeInteger(dimensions) || dimensions <= 0 || buffer.byteLength % (dimensions * elementSize) !== 0) {
    throw new Error("stored vector bytes do not contain complete rows");
  }
  const view = new DataView(buffer);
  const vector = new Float32Array(dimensions);
  for (let offset = 0; offset < buffer.byteLength; offset += dimensions * elementSize) {
    for (let dim = 0; dim < dimensions; dim += 1) {
      const position = offset + dim * elementSize;
      vector[dim] = elementType === "f16le" ? f16ToF32(view.getUint16(position, true)) : view.getFloat32(position, true);
    }
    requireVector(vector, dimensions, "stored vector");
  }
}

async function readVectorShard(corpus, shard, readBinary = getBinary) {
  const buffer = await readBinary(shard.key);
  if (buffer.byteLength !== shard.byteLen) throw new Error("stored vector shard has the wrong size");
  validateVectorBytes(buffer, corpus.dimensions, corpus.elementType || "f32le");
  return buffer;
}

function validatedVectorStore(corpus, readBinary = getBinary) {
  if (corpus instanceof VerifiedCorpus) readBinary = (key) => corpus.read(key);
  return async (key) => {
    const shard = corpus.shards.find((item) => item.key === key);
    if (!shard) throw new Error("unknown vector shard");
    return readVectorShard(corpus, shard, readBinary);
  };
}

async function checkQuota(forceWasm = false) {
  if (!navigator.storage?.estimate) {
    return;
  }
  const spec = activeModelSpec();
  const estimate = await navigator.storage.estimate();
  const usage = estimate.usage || 0;
  const quota = estimate.quota || 0;
  const runtime = activeStoredModelRuntime(modelRuntime);
  const expectedRuntime = runtime || (activeRuntimeMode === "wasm" ? spec.wasmRuntime : spec.preferredRuntime);
  const minimum = spec.minFreeBytesByDtype[expectedRuntime.dtype] || 0;
  if (quota > 0 && quota - usage < minimum) {
    throw new Error(`not enough browser storage quota for the ${spec.label} model and vector index`);
  }
}

async function packIndexBytes(pack) {
  if (!pack?.corpora) {
    return 0;
  }
  let total = 0;
  for (const corpus of Object.values(pack.corpora)) {
    for (const shard of corpus.shards || []) {
      total += shard.byteLen || 0;
    }
  }
  return total;
}

async function updateStatus(status, detail, progress = null) {
  await putModelMeta("status", {
    status,
    detail,
    progress,
    modelKey: activeModelSpec().modelKey,
    updatedAt: Date.now(),
  });
}

function progressValue(kind, label, loaded, total) {
  const numericLoaded = Math.max(0, Number(loaded) || 0);
  const numericTotal = Math.max(0, Number(total) || 0);
  const percent = numericTotal > 0
    ? Math.min(100, Math.round((numericLoaded / numericTotal) * 100))
    : null;
  return {
    kind,
    label,
    loaded: numericLoaded,
    total: numericTotal,
    percent,
  };
}

function indeterminateProgress(kind, label) {
  return { kind, label, loaded: null, total: null, percent: null };
}

function shortHash(value) {
  return typeof value === "string" && value.length >= 12 ? value.slice(0, 12) : value || null;
}

async function openDb() {
  if (dbPromise !== null) {
    return dbPromise;
  }
  const attempt = new Promise((resolve, reject) => {
    const request = indexedDB.open(DB_NAME, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(META_STORE)) {
        db.createObjectStore(META_STORE);
      }
      if (!db.objectStoreNames.contains(BLOB_STORE)) {
        db.createObjectStore(BLOB_STORE);
      }
    };
    request.onsuccess = () => {
      const db = request.result;
      currentDb = db;
      db.onclose = () => forgetDatabase(db);
      db.onversionchange = () => {
        forgetDatabase(db);
        db.close();
      };
      resolve(db);
    };
    request.onerror = () => reject(request.error || new Error("failed to open IndexedDB"));
  }).catch((error) => {
    if (dbPromise === attempt) {
      dbPromise = null;
    }
    throw error;
  });
  dbPromise = attempt;
  return dbPromise;
}

function forgetDatabase(db) {
  // A late close event must leave a newer connection alone.
  if (db !== currentDb) return;
  currentDb = null;
  dbPromise = null;
}

function beginTransaction(db, stores, mode) {
  try {
    return db.transaction(stores, mode);
  } catch (error) {
    // The browser can reject a transaction before it sends the close event.
    if (error?.name === "InvalidStateError") forgetDatabase(db);
    throw error;
  }
}

function transaction(db, stores, mode, body) {
  return new Promise((resolve, reject) => {
    const tx = beginTransaction(db, stores, mode);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error || new Error("IndexedDB transaction failed"));
    tx.onabort = () => reject(tx.error || new Error("IndexedDB transaction aborted"));
    body(tx);
  });
}

// A concurrent update must not pair the new pack with the old runtime record.
async function installationMetadata() {
  const db = await openDb();
  const tx = beginTransaction(db, META_STORE, "readonly");
  const key = activeModelSpec().modelKey;
  const [pack, stored] = await Promise.all([
    getModelMeta("pack", key, tx),
    getModelMeta("modelRuntime", key, tx),
  ]);
  return { pack: activeModelPack(pack), stored: activeStoredModelRuntime(stored) };
}

async function getMeta(key, tx = null) {
  tx ??= beginTransaction(await openDb(), META_STORE, "readonly");
  return new Promise((resolve, reject) => {
    const request = tx.objectStore(META_STORE).get(key);
    request.onsuccess = () => resolve(request.result ?? null);
    request.onerror = () => reject(request.error || new Error(`failed to read ${key}`));
  });
}

function modelMetaKey(kind, modelKey = activeModelSpec().modelKey) {
  return `${kind}:${modelKey}`;
}

async function getModelMeta(kind, modelKey = activeModelSpec().modelKey, tx = null) {
  const scoped = await getMeta(modelMetaKey(kind, modelKey), tx);
  if (scoped !== null) {
    return scoped;
  }
  if (modelKey !== requireModelCatalog().wasmFallbackModelKey) {
    return null;
  }
  const legacy = await getMeta(kind, tx);
  if (kind === "status") {
    return activeStatusMeta(legacy);
  }
  if (kind === "pack") {
    return activeModelPack(legacy);
  }
  if (kind === "modelRuntime") {
    return activeStoredModelRuntime(legacy);
  }
  return null;
}

async function putModelMeta(kind, value, modelKey = activeModelSpec().modelKey) {
  await putMeta(modelMetaKey(kind, modelKey), {
    ...value,
    modelKey,
  });
}

async function deleteModelMeta(kind, modelKey = activeModelSpec().modelKey) {
  await deleteMeta(modelMetaKey(kind, modelKey));
}

async function putMeta(key, value) {
  const db = await openDb();
  await transaction(db, META_STORE, "readwrite", (tx) => {
    tx.objectStore(META_STORE).put(value, key);
  });
}

async function deleteMeta(key) {
  const db = await openDb();
  await transaction(db, META_STORE, "readwrite", (tx) => {
    tx.objectStore(META_STORE).delete(key);
  });
}

async function putBinary(key, buffer) {
  if (navigator.storage?.getDirectory) {
    try {
      await putOpfsBinary(key, buffer);
      await putBlobMeta(key, { storage: "opfs", byteLen: buffer.byteLength });
      return;
    } catch (_) {
      // Fall back to IndexedDB Blob storage below.
    }
  }
  const db = await openDb();
  await transaction(db, BLOB_STORE, "readwrite", (tx) => {
    tx.objectStore(BLOB_STORE).put(buffer, key);
  });
  await putBlobMeta(key, { storage: "indexeddb", byteLen: buffer.byteLength });
}

async function getBinary(key) {
  const meta = await getBlobMeta(key);
  if (meta?.storage === "opfs" && navigator.storage?.getDirectory) {
    try {
      return await getOpfsBinary(key);
    } catch (_) {
      // Fall back to IndexedDB below.
    }
  }
  const db = await openDb();
  return new Promise((resolve, reject) => {
    const tx = beginTransaction(db, BLOB_STORE, "readonly");
    const request = tx.objectStore(BLOB_STORE).get(key);
    request.onsuccess = () => {
      if (!request.result) {
        reject(new Error(`missing vector shard ${key}`));
      } else {
        resolve(request.result);
      }
    };
    request.onerror = () => reject(request.error || new Error(`failed to read ${key}`));
  });
}

async function putBlobMeta(key, value) {
  const blobMeta = (await getMeta("blobMeta")) || {};
  blobMeta[key] = value;
  await putMeta("blobMeta", blobMeta);
}

async function getBlobMeta(key) {
  const blobMeta = (await getMeta("blobMeta")) || {};
  return blobMeta[key] || null;
}

async function removeBlobMetaForModel(modelKey) {
  const blobMeta = (await getMeta("blobMeta")) || {};
  const prefixes = modelBlobPrefixes(modelKey);
  let changed = false;
  for (const key of Object.keys(blobMeta)) {
    if (prefixes.some((prefix) => key.startsWith(prefix))) {
      delete blobMeta[key];
      changed = true;
    }
  }
  if (changed) {
    await putMeta("blobMeta", blobMeta);
  }
}

function modelBlobPrefixes(modelKey) {
  return [
    `remote/${modelKey}`,
    `local/${modelKey}`,
  ];
}

async function putOpfsBinary(key, buffer) {
  const file = await opfsFileHandle(key, true);
  const writable = await file.createWritable();
  await writable.write(buffer);
  await writable.close();
}

async function getOpfsBinary(key) {
  const file = await opfsFileHandle(key, false);
  return file.getFile().then((blob) => blob.arrayBuffer());
}

async function opfsFileHandle(key, create) {
  let directory = await navigator.storage.getDirectory();
  for (const part of ["jbotci", "embeddings", ...key.split("/").slice(0, -1)]) {
    directory = await directory.getDirectoryHandle(part, { create });
  }
  return directory.getFileHandle(key.split("/").at(-1), { create });
}

async function removeOpfsDirectory(root, path) {
  if (path.length === 0) {
    return;
  }
  if (path.length === 1) {
    await root.removeEntry(path[0], { recursive: true });
    return;
  }
  const next = await root.getDirectoryHandle(path[0]);
  await removeOpfsDirectory(next, path.slice(1));
}

export {
  installRemoteCorpus, commitCorpus, collectContentGarbage, referencedContentKeys, contentBlobKey,
  proveStoredCorpus, corpusState, VerifiedCorpus, StaleCorpus, AbsentCorpus, DownloadingCorpus,
  localVectorPackId,
  describeModel, describeOnnx, installer,
  loadF2LlmTokenizer,
  readModelArtifactIdentity,
  modelArtifactSource,
  modelIdentityCompatibilityIssue,
  manifestCompatibilityIssue,
  f32ToF16Bits,
  f16ToF32,
  requireVector,
  normalize,
  tokenWeightedMeanNormalized,
  pooledOnnxVector,
  F2LlmOnnxWasmRuntime,
  validateVectorBytes,
  readCorpusVectors,
  validatedVectorStore,
  parseEntryEligibility,
  rankHits,
  rankHitsFromScores,
  rankSearchResults,
  packCorpusCompatibilityIssue,
  searchPackCompatibilityError,
  statusDisplay,
};
