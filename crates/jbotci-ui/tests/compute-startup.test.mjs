import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const url = new URL("../assets/compute-worker.js", import.meta.url);
const source = (await readFile(url, "utf8")).replaceAll("import.meta.url", JSON.stringify(url.href));

async function worker(startupFails) {
  const harness = `
const self = { location: { href: "https://fixture.invalid/worker.js" }, messages: [], postMessage(message) { this.messages.push(message); } };
${source}
appModuleReadyModule = async () => ({ importAppModule: async () => {
  if (${startupFails}) throw new Error("wasm startup failed");
  return { jbotciComputeHandle() { throw new Error("runtime trap"); } };
} });
export { self };
`;
  return (await import(`data:text/javascript;base64,${Buffer.from(harness).toString("base64")}#${startupFails}`)).self;
}

test("compute startup failure is marked, but a later trap is not", async () => {
  const failed = await worker(true);
  await failed.onmessage({ data: { kind: "warm", mainModuleUrl: "https://fixture.invalid/app.js" } });
  assert.equal(failed.messages[0].startupFailed, true);
  const started = await worker(false);
  await started.onmessage({ data: { kind: "warm", mainModuleUrl: "https://fixture.invalid/app.js" } });
  assert.equal(started.messages[0].ok, true);
  await started.onmessage({ data: { id: 1, mainModuleUrl: "https://fixture.invalid/app.js" } });
  assert.equal(started.messages[1].fatal, true);
  assert.notEqual(started.messages[1].startupFailed, true);
});
