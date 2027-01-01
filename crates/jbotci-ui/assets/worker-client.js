let versionCheck = null;

function checkForNewVersion() {
  if (globalThis.document?.getElementById?.("jbotci-update-notice") || versionCheck !== null) return versionCheck;
  versionCheck = (async () => {
    try {
      const bootstrap = globalThis.JBOTCI_WEB_BOOTSTRAP;
      const root = new URL(bootstrap.appRootUrl);
      // This route is served as the app shell but is not cached by the service worker.
      const response = await fetch(new URL("gentufa", root), { cache: "no-store" });
      if (!response.ok) return;
      const doc = new DOMParser().parseFromString(await response.text(), "text/html");
      const path = doc.querySelector('meta[name="jbotci-main-module"]')?.getAttribute("content");
      if (!path || new URL(path, root).href === new URL(bootstrap.mainModuleUrl, root).href) return;
      showNewVersionNotice();
    } catch (_) {
      // A failed or unreadable check leaves the worker error in place.
    }
  })().finally(() => { versionCheck = null; });
  return versionCheck;
}

function showNewVersionNotice() {
  const notice = document.createElement("div");
  notice.id = "jbotci-update-notice";
  notice.setAttribute("role", "alert");
  notice.setAttribute("popover", "manual");
  notice.className = "jbotci-update-notice";
  const text = document.createElement("span");
  text.textContent = "jbotci has a new version. Copy any text that you want to keep, then reload the page.";
  const button = document.createElement("button");
  button.textContent = "Reload";
  button.className = "btn-parse";
  button.onclick = () => globalThis.location.reload();
  const close = document.createElement("button");
  close.textContent = "Close";
  close.className = "btn-parse";
  close.onclick = () => notice.remove();
  notice.append(text, button, close);
  document.body.append(notice);
  notice.showPopover();
}

export function createWorkerClient(options) {
  const label = options.label;
  const defaultWorkerUrl = options.defaultWorkerUrl;
  const defaultMinIdleWorkers = options.minIdleWorkers ?? 1;
  const defaultMaxIdleWorkers = options.maxIdleWorkers ?? 3;

  let configuredWorkerUrl = null;
  let configuredAppModuleUrl = null;
  let nextRequestId = 1;

  const pending = new Map();
  const channelRequests = new Map();
  const workers = new Set();

  function workerUrl() {
    return configuredWorkerUrl ?? defaultWorkerUrl();
  }

  function appModuleUrl() {
    const bootstrapUrl = globalThis.JBOTCI_WEB_BOOTSTRAP?.mainModuleUrl;
    const url = configuredAppModuleUrl ?? bootstrapUrl;
    if (typeof url !== "string" || url.length === 0) {
      throw new Error(`${label} app module URL is not configured`);
    }
    return new URL(url, globalThis.location.href);
  }

  function versionedWorkerUrl(baseWorkerUrl, mainModuleUrlHref) {
    const url = new URL(baseWorkerUrl.href);
    url.searchParams.set("jbotci-app", workerVersionFromAppModuleUrl(mainModuleUrlHref));
    return url;
  }

  function workerVersionFromAppModuleUrl(mainModuleUrlHref) {
    const url = new URL(mainModuleUrlHref, globalThis.location.href);
    return url.pathname.split("/").pop() || url.href;
  }

  function workerConfig() {
    return options.workerConfig?.() ?? {};
  }

  function currentWorkerContext() {
    const config = workerConfig();
    const mainModuleUrl = appModuleUrl().href;
    const workerUrlHref = versionedWorkerUrl(workerUrl(), mainModuleUrl).href;
    const keyParts = [
      workerUrlHref,
      mainModuleUrl,
      options.contextKey?.(config) ?? null,
    ];
    return {
      workerUrlHref,
      mainModuleUrl,
      config,
      key: JSON.stringify(keyParts),
      minIdleWorkers: config.minIdleWorkers ?? defaultMinIdleWorkers,
      maxIdleWorkers: config.maxIdleWorkers ?? defaultMaxIdleWorkers,
    };
  }

  function errorText(error) {
    return error instanceof Error ? error.message : String(error);
  }

  function workersForContext(key, state = null) {
    return Array.from(workers).filter((entry) =>
      entry.key === key && (state === null || entry.state === state)
    );
  }

  function spareWorkersForContext(key) {
    return workersForContext(key).filter((entry) =>
      entry.state === "idle" || entry.state === "warming"
    );
  }

  function addChannelRequest(channel, id) {
    const ids = channelRequests.get(channel) ?? new Set();
    ids.add(id);
    channelRequests.set(channel, ids);
  }

  function removeChannelRequest(channel, id) {
    const ids = channelRequests.get(channel);
    if (!ids) {
      return;
    }
    ids.delete(id);
    if (ids.size === 0) {
      channelRequests.delete(channel);
    }
  }

  function settleWorkerReady(entry, outcome) {
    if (entry.readySettled) {
      return;
    }
    entry.readySettled = true;
    if (outcome.ok) {
      entry.readyResolve();
    } else {
      entry.readyReject(outcome.error);
    }
  }

  function terminateWorkerEntry(entry, reason = `${label} worker terminated`) {
    if (entry.state === "terminated") {
      return;
    }
    entry.state = "terminated";
    entry.activeRequestId = null;
    workers.delete(entry);
    settleWorkerReady(entry, { ok: false, error: reason });
    entry.worker.terminate();
  }

  function terminateAllWorkers(reason) {
    const pendingRequests = Array.from(pending.entries());
    for (const [id, request] of pendingRequests) {
      pending.delete(id);
      removeChannelRequest(request.channel, id);
      terminateWorkerEntry(request.workerEntry, reason);
      request.reject(reason);
    }
    channelRequests.clear();
    for (const entry of Array.from(workers)) {
      terminateWorkerEntry(entry, reason);
    }
  }

  function failActiveWorker(entry, error) {
    const reason = errorText(error);
    if (entry.activeRequestId === null) {
      terminateWorkerEntry(entry, reason);
      return;
    }
    const id = entry.activeRequestId;
    const request = pending.get(id);
    if (!request) {
      terminateWorkerEntry(entry, reason);
      return;
    }
    pending.delete(id);
    removeChannelRequest(request.channel, id);
    terminateWorkerEntry(entry, reason);
    request.reject(reason);
  }

  function markWorkerReady(entry) {
    settleWorkerReady(entry, { ok: true });
    if (entry.state === "warming") {
      entry.state = "idle";
      pruneSpareWorkers(entry.key);
    }
  }

  // A response settles a request only when it comes from the worker that request
  // was dispatched to. Resolving the owner from the incoming id alone would let a
  // stale, duplicated or misattributed message settle, or retire, a worker that
  // has nothing to do with it.
  function finishRequest(sender, id, outcome) {
    const request = pending.get(id);
    if (!request || request.workerEntry !== sender) {
      return;
    }
    pending.delete(id);
    removeChannelRequest(request.channel, id);
    if (outcome.fatal) {
      // The worker reported that the failure came out of its Wasm compute call,
      // so its instance is no longer trustworthy. Retire it rather than return it
      // to the idle pool, and refill the pool so the next request starts clean.
      // The request still rejects here and is never replayed on the new worker.
      terminateWorkerEntry(sender, outcome.error);
      ensureWarmSpare();
    } else {
      releaseWorker(sender);
    }
    if (outcome.ok) {
      request.resolve(options.responseValue?.(outcome.value) ?? outcome.value);
    } else {
      request.reject(outcome.error);
    }
  }

  function handleWorkerMessage(entry, event) {
    entry.receivedMessage = true;
    const message = event.data || {};
    if (message.startupFailed === true) void checkForNewVersion();
    if (message.kind === "ready") {
      if (message.ok === false) {
        const error = message.error || `${label} worker initialization failed`;
        settleWorkerReady(entry, { ok: false, error });
        if (entry.state !== "active") {
          terminateWorkerEntry(entry, error);
        }
      } else {
        markWorkerReady(entry);
      }
      return;
    }
    finishRequest(
      entry,
      message.id,
      message.ok
        ? { ok: true, value: message.value }
        : {
            ok: false,
            fatal: message.fatal === true,
            error: message.error || `${label} worker request failed`,
          },
    );
  }

  function workerErrorMessage(event) {
    const location = event.filename
      ? ` at ${event.filename}${event.lineno ? `:${event.lineno}` : ""}`
      : "";
    return event.message
      ? `${label} worker failed${location}: ${event.message}`
      : `${label} worker failed${location}`;
  }

  function createWorkerEntry(context) {
    const worker = new Worker(context.workerUrlHref, { type: "module" });
    let readyResolve;
    let readyReject;
    const entry = {
      worker,
      workerUrlHref: context.workerUrlHref,
      mainModuleUrl: context.mainModuleUrl,
      key: context.key,
      config: context.config,
      state: "warming",
      activeRequestId: null,
      readySettled: false,
      receivedMessage: false,
      readyPromise: new Promise((resolve, reject) => {
        readyResolve = resolve;
        readyReject = reject;
      }),
      readyResolve,
      readyReject,
    };
    workers.add(entry);
    entry.readyPromise.catch(() => {});
    worker.onmessage = (event) => handleWorkerMessage(entry, event);
    worker.onerror = (event) => {
      if (!entry.receivedMessage) void checkForNewVersion();
      failActiveWorker(entry, workerErrorMessage(event));
    };
    worker.onmessageerror = () => {
      failActiveWorker(entry, `${label} worker returned an unreadable message`);
    };
    try {
      worker.postMessage(options.warmMessage(context));
    } catch (error) {
      terminateWorkerEntry(entry, errorText(error));
      throw error;
    }
    return entry;
  }

  function pruneSpareWorkers(key) {
    const context = currentWorkerContext();
    let idle = workersForContext(key, "idle");
    let warming = workersForContext(key, "warming");
    while (idle.length + warming.length > context.maxIdleWorkers) {
      const entry = warming.pop() ?? idle.pop();
      terminateWorkerEntry(entry);
      idle = workersForContext(key, "idle");
      warming = workersForContext(key, "warming");
    }
  }

  function ensureWarmSpare() {
    let context;
    try {
      context = currentWorkerContext();
    } catch (_) {
      return;
    }
    pruneSpareWorkers(context.key);
    while (spareWorkersForContext(context.key).length < context.minIdleWorkers) {
      try {
        createWorkerEntry(context);
      } catch (_) {
        break;
      }
      pruneSpareWorkers(context.key);
    }
  }

  function acquireWorkerForRequest(id) {
    const context = currentWorkerContext();
    pruneSpareWorkers(context.key);
    const entry =
      workersForContext(context.key, "idle")[0]
      ?? workersForContext(context.key, "warming")[0]
      ?? createWorkerEntry(context);
    entry.state = "active";
    entry.activeRequestId = id;
    return entry;
  }

  function releaseWorker(entry) {
    entry.activeRequestId = null;
    const context = currentWorkerContext();
    if (entry.workerUrlHref !== context.workerUrlHref || entry.mainModuleUrl !== context.mainModuleUrl) {
      terminateWorkerEntry(entry, `${label} worker URL changed`);
      ensureWarmSpare();
      return;
    }
    entry.state = "idle";
    pruneSpareWorkers(entry.key);
    ensureWarmSpare();
  }

  function configureWorker(workerUrlString) {
    if (typeof workerUrlString !== "string" || workerUrlString.length === 0) {
      throw new Error(`${label} worker URL is empty`);
    }
    const previousWorkerUrl = workerUrl().href;
    const nextWorkerUrl = new URL(workerUrlString, globalThis.location.href);
    if (previousWorkerUrl !== nextWorkerUrl.href) {
      terminateAllWorkers(`${label} worker URL changed`);
    }
    configuredWorkerUrl = nextWorkerUrl;
    ensureWarmSpare();
  }

  function configureAppModule(appModuleUrlString) {
    if (typeof appModuleUrlString !== "string" || appModuleUrlString.length === 0) {
      throw new Error(`${label} app module URL is empty`);
    }
    let previousAppModuleUrl = null;
    try {
      previousAppModuleUrl = appModuleUrl().href;
    } catch (_) {
      previousAppModuleUrl = null;
    }
    const nextAppModuleUrl = new URL(appModuleUrlString, globalThis.location.href).href;
    if (previousAppModuleUrl !== null && previousAppModuleUrl !== nextAppModuleUrl) {
      terminateAllWorkers(`${label} app module URL changed`);
    }
    configuredAppModuleUrl = nextAppModuleUrl;
    ensureWarmSpare();
  }

  function cancel(channel) {
    const ids = Array.from(channelRequests.get(channel) ?? []);
    for (const id of ids) {
      const request = pending.get(id);
      if (!request) {
        continue;
      }
      pending.delete(id);
      removeChannelRequest(request.channel, id);
      terminateWorkerEntry(request.workerEntry, `${label} request cancelled`);
      request.reject(`${label} request cancelled`);
    }
    ensureWarmSpare();
  }

  function hasPending(channel) {
    return (channelRequests.get(channel)?.size ?? 0) > 0;
  }

  function request(channel, payload) {
    return new Promise((resolve, reject) => {
      const id = nextRequestId++;
      let workerEntry;
      try {
        workerEntry = acquireWorkerForRequest(id);
      } catch (error) {
        reject(errorText(error));
        return;
      }
      pending.set(id, { workerEntry, channel, resolve, reject });
      addChannelRequest(channel, id);
      ensureWarmSpare();
      workerEntry.readyPromise
        .then(() => {
          const current = pending.get(id);
          if (!current || current.workerEntry !== workerEntry) {
            return;
          }
          try {
            workerEntry.worker.postMessage(options.requestMessage({
              id,
              payload,
              workerEntry,
            }));
          } catch (error) {
            failActiveWorker(workerEntry, error);
          }
        })
        .catch((error) => {
          if (pending.has(id)) {
            failActiveWorker(workerEntry, error);
          }
        });
    });
  }

  return {
    configureWorker,
    configureAppModule,
    cancel,
    hasPending,
    request,
    terminateAllWorkers,
    ensureWarmSpare,
  };
}

export function jbotciWorkerClientAssetPin() {}
