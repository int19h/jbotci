#!/usr/bin/env node

import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFile } from "node:fs/promises";
import { setTimeout as delay } from "node:timers/promises";

const CHROME_STOP_GRACE_MS = 1_000;

function parseArgs() {
  const values = new Map();
  for (let index = 2; index < process.argv.length; index += 2) {
    const key = process.argv[index];
    const value = process.argv[index + 1];
    if (!key?.startsWith("--") || value === undefined) {
      throw new Error(`invalid argument at position ${index}`);
    }
    values.set(key.slice(2), value);
  }
  for (const required of ["chrome", "url", "output", "chrome-log", "profile-dir"]) {
    if (!values.has(required)) {
      throw new Error(`missing required argument: --${required}`);
    }
  }
  return values;
}

async function stopChrome(chrome, exited) {
  const running = () =>
    chrome.pid !== undefined && chrome.exitCode === null && chrome.signalCode === null;
  if (running()) {
    chrome.kill("SIGTERM");
    await Promise.race([exited, delay(CHROME_STOP_GRACE_MS, undefined, { ref: false })]);
    if (running()) {
      chrome.kill("SIGKILL");
    }
  }
  await exited;
}

async function discoverDebugger(port, signal) {
  const endpoint = `http://127.0.0.1:${port}/json/list`;
  for (;;) {
    signal.throwIfAborted();
    try {
      const response = await fetch(endpoint, { signal });
      if (response.ok) {
        const targets = await response.json();
        const page = targets.find((target) => target.type === "page");
        if (page?.webSocketDebuggerUrl) {
          return page.webSocketDebuggerUrl;
        }
      }
    } catch {
      // Chrome has not opened the debugger socket yet.
    }
    await delay(100, undefined, { signal });
  }
}

// Poll for the debugger until Chrome opens it or exits.
// `exited` resolves when Chrome exits.
// An exit ends the wait at once, so a Chrome that fails at start does not hold the tool until `signal` aborts.
async function waitForDebugger(port, signal, exited) {
  const stopDiscovery = new AbortController();
  const chromeExited = Symbol("Chrome exited");
  try {
    const outcome = await Promise.race([
      discoverDebugger(port, AbortSignal.any([signal, stopDiscovery.signal])),
      exited.then(() => chromeExited),
    ]);
    if (outcome === chromeExited) {
      throw new Error("Chrome exited before the debugger opened");
    }
    return outcome;
  } finally {
    // The race already handles the rejection that this abort causes.
    stopDiscovery.abort();
  }
}

function connectCdp(webSocketUrl, signal) {
  signal.throwIfAborted();
  const socket = new WebSocket(webSocketUrl);
  const pending = new Map();
  let nextId = 1;
  let failure;
  const { promise: opened, resolve: open, reject: rejectOpen } = Promise.withResolvers();
  const fail = (error) => {
    failure ??= error;
    rejectOpen(failure);
    for (const request of pending.values()) {
      request.reject(failure);
    }
    pending.clear();
  };
  const abort = () => fail(signal.reason);
  signal.addEventListener("abort", abort, { once: true });
  socket.addEventListener("open", open, { once: true });
  socket.addEventListener("error", (event) => {
    fail(new Error("Chrome DevTools WebSocket failed", { cause: event.error }));
  });
  socket.addEventListener("close", () => fail(new Error("Chrome DevTools WebSocket closed")));
  socket.addEventListener("message", (event) => {
    let message;
    try {
      message = JSON.parse(event.data);
    } catch (error) {
      fail(error);
      return;
    }
    const request = pending.get(message?.id);
    if (!request) {
      return;
    }
    pending.delete(message.id);
    if (message.error) {
      request.reject(new Error(message.error.message));
    } else {
      request.resolve(message.result);
    }
  });
  return {
    async send(method, params = {}) {
      await opened;
      if (failure) throw failure;
      const id = nextId;
      nextId += 1;
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        try {
          socket.send(JSON.stringify({ id, method, params }));
        } catch (error) {
          pending.delete(id);
          reject(error);
        }
      });
    },
    close() {
      signal.removeEventListener("abort", abort);
      socket.close();
    },
  };
}

async function main() {
  const args = parseArgs();
  const timeoutSeconds = Number(args.get("timeout-seconds") ?? "1200");
  const timeoutMs = Math.ceil(timeoutSeconds * 1_000);
  if (!Number.isFinite(timeoutSeconds) || timeoutSeconds <= 0) {
    throw new Error("--timeout-seconds must be a positive number");
  }
  if (timeoutMs > 2_147_483_647) {
    throw new Error("--timeout-seconds exceeds the Node timer limit");
  }
  const port = Number(args.get("debug-port") ?? "9224");
  if (!Number.isSafeInteger(port) || port <= 0 || port > 65535) {
    throw new Error("--debug-port must be a valid TCP port");
  }

  const chromeArgs = [
    "--headless",
    "--no-sandbox",
    "--disable-dev-shm-usage",
    "--disable-gpu-sandbox",
    "--enable-unsafe-webgpu",
    "--use-angle=vulkan",
    "--enable-features=Vulkan,WebGPUDeveloperFeatures",
    "--enable-dawn-features=allow_unsafe_apis",
    `--remote-debugging-port=${port}`,
    `--user-data-dir=${args.get("profile-dir")}`,
    args.get("url"),
  ];
  const signal = AbortSignal.timeout(timeoutMs);
  const chrome = spawn(args.get("chrome"), chromeArgs, {
    env: {
      ...process.env,
      VK_ICD_FILENAMES: "/usr/share/vulkan/icd.d/lvp_icd.json",
      VK_DRIVER_FILES: "/usr/share/vulkan/icd.d/lvp_icd.json",
    },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const exited = new Promise((resolve) => {
    chrome.once("exit", resolve);
    chrome.on("error", () => {
      // A failed spawn has no child and emits no exit event.
      if (chrome.pid === undefined) resolve();
    });
  });

  let chromeLog = "";
  let cdp;
  try {
    chrome.stderr.setEncoding("utf8");
    chrome.stderr.on("data", (chunk) => {
      chromeLog += chunk;
    });
    if (chrome.pid === undefined) await once(chrome, "spawn", { signal });
    const webSocketUrl = await waitForDebugger(port, signal, exited);
    cdp = connectCdp(webSocketUrl, signal);
    await cdp.send("Runtime.enable");
    for (;;) {
      const evaluated = await cdp.send("Runtime.evaluate", {
        expression: "document.getElementById('result')?.textContent ?? null",
        returnByValue: true,
      });
      const value = evaluated.result?.value;
      if (typeof value === "string" && value !== "pending") {
        const evidence = JSON.parse(value);
        if (evidence.error) {
          throw new Error(`browser evidence failed: ${evidence.error}`);
        }
        await writeFile(args.get("output"), `${JSON.stringify(evidence, null, 2)}\n`);
        return;
      }
      await delay(250, undefined, { signal });
    }
  } catch (error) {
    if (signal.aborted && (error === signal.reason || error?.cause === signal.reason)) {
      throw new Error("timed out waiting for browser evidence", { cause: error });
    }
    throw error;
  } finally {
    try {
      cdp?.close();
    } finally {
      await stopChrome(chrome, exited);
      await writeFile(args.get("chrome-log"), chromeLog);
    }
  }
}

await main();
