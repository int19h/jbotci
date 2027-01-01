import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";

// Test the shipped template without compiling the Rust workspace.
test("server routes bypass the worker and app navigation keeps its offline shell", async () => {
  const source = await readFile(new URL("../../xtask-common/src/service_worker.rs", import.meta.url), "utf8");
  const template = source.match(/pub const RELEASE_SERVICE_WORKER_TEMPLATE: &str = r#"([\s\S]*?)"#;/)?.[1];
  assert.ok(template);
  const handlers = new Map();
  const script = template.replace("__CACHE_VERSION_JSON__", '"test"').replace("__PRECACHE_PATHS_JSON__", '["index.html"]');
  const shell = new Response("offline app shell");
  let fetches = 0;
  const caches = {
    open: async () => ({ put: async () => { throw new Error("unexpected cache write"); } }),
    match: async (url) => typeof url === "string" && url.endsWith("/index.html") ? shell.clone() : undefined,
  };
  runInNewContext(script, {
    URL, Request, Response, Set, caches,
    fetch: async () => { fetches++; throw new Error("offline"); },
    self: { registration: { scope: "https://example.test/base/" }, location: { origin: "https://example.test" }, addEventListener: (name, handler) => handlers.set(name, handler) },
  });
  function request(path) {
    let result;
    handlers.get("fetch")({ request: { method: "GET", url: `https://example.test/base/${path}`, mode: "navigate" }, respondWith: (promise) => { result = promise; } });
    return result;
  }
  for (const path of ["mcp", "mcp?x=1", "discord", "api", "api/health", "api/gentufa"]) {
    assert.equal(request(path), undefined, path);
  }
  assert.equal(fetches, 0);
  for (const path of ["cukta", "mcp-extra", "apiary", "discordant"]) {
    const response = await request(path);
    assert.equal(await response.text(), "offline app shell", path);
  }
  assert.equal(fetches, 4);
});
