import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const run = promisify(execFile);
const tool = fileURLToPath(new URL("../f2llm-oracles/run-wasm-webgpu-browser-evidence.mjs", import.meta.url));
const deadlineMs = 10_000;

test("a closed debugger socket makes the tool collect Chrome before its deadline", {
  skip: process.platform === "win32",
}, async (t) => {
  const directory = await mkdtemp(join(tmpdir(), "webgpu-evidence-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const chromePath = join(directory, "chrome.cjs");
  // The test owns the control connection. Its closure also stops the stand-in.
  await writeFile(chromePath, `#!/usr/bin/env node
const { get } = require("node:http");
const port = process.argv.find((arg) => arg.startsWith("--remote-debugging-port=")).split("=")[1];
process.on("SIGTERM", () => process.exit(0));
get(\`http://127.0.0.1:\${port}/hold/\${process.pid}\`).on("error", () => process.exit(0));
`, { mode: 0o700 });

  let browserPid;
  let requestText;
  const sockets = new Set();
  const server = createServer((request, response) => {
    if (request.url.startsWith("/hold/")) {
      browserPid = Number(request.url.slice("/hold/".length));
      return;
    }
    if (request.url !== "/json/list" || !browserPid) {
      response.writeHead(503).end();
      return;
    }
    response.end(JSON.stringify([{
      type: "page",
      webSocketDebuggerUrl: `ws://127.0.0.1:${server.address().port}/debugger`,
    }]));
  });
  t.after(async () => {
    for (const socket of sockets) socket.destroy();
    if (server.listening) {
      await new Promise((resolve) => server.close(resolve));
    }
  });
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
  });
  server.on("upgrade", (request, socket, head) => {
    const accept = createHash("sha1")
      .update(request.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
      .digest("base64");
    socket.write(
      "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
    );
    let frame = Buffer.alloc(0);
    const receive = (bytes) => {
      frame = Buffer.concat([frame, bytes]);
      if (frame.length < 6) return;
      // Runtime.enable fits in a single short, masked text frame.
      const length = frame[1] & 0x7f;
      if (frame.length < 6 + length) return;
      const payload = frame.subarray(6, 6 + length);
      for (let index = 0; index < payload.length; index += 1) {
        payload[index] ^= frame[2 + index % 4];
      }
      requestText = payload.toString("utf8");
      socket.off("data", receive);
      socket.end(Buffer.from([0x88, 0x02, 0x03, 0xe8]));
    };
    socket.on("data", receive);
    receive(head);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening", { signal: AbortSignal.timeout(deadlineMs) });

  await assert.rejects(run(process.execPath, [
    tool,
    "--chrome", chromePath,
    "--url", "about:blank",
    "--output", join(directory, "evidence.json"),
    "--chrome-log", join(directory, "chrome.log"),
    "--profile-dir", join(directory, "profile"),
    "--debug-port", String(server.address().port),
    "--timeout-seconds", String(deadlineMs / 1000),
  ], { timeout: deadlineMs, killSignal: "SIGKILL" }), {
    code: 1,
    stderr: /Chrome DevTools WebSocket closed/,
  });
  assert.equal(JSON.parse(requestText).method, "Runtime.enable");
  assert.ok(browserPid > 0);
  assert.throws(() => process.kill(browserPid, 0), { code: "ESRCH" });
});

test("a Chrome that exits at start ends the debugger wait before the deadline", {
  skip: process.platform === "win32",
}, async (t) => {
  const directory = await mkdtemp(join(tmpdir(), "webgpu-evidence-"));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const chromePath = join(directory, "chrome.cjs");
  await writeFile(chromePath, "#!/usr/bin/env node\nprocess.exit(3);\n", { mode: 0o700 });

  // The debugger endpoint never opens, so only the exit of the stand-in can end the wait.
  const server = createServer((request, response) => {
    response.writeHead(503).end();
  });
  t.after(async () => {
    if (server.listening) {
      server.closeAllConnections();
      await new Promise((resolve) => server.close(resolve));
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening", { signal: AbortSignal.timeout(deadlineMs) });

  // The tool deadline is far past the run limit of this test.
  // A tool that waits for its deadline is killed, and the test fails on the exit code.
  await assert.rejects(run(process.execPath, [
    tool,
    "--chrome", chromePath,
    "--url", "about:blank",
    "--output", join(directory, "evidence.json"),
    "--chrome-log", join(directory, "chrome.log"),
    "--profile-dir", join(directory, "profile"),
    "--debug-port", String(server.address().port),
    "--timeout-seconds", "600",
  ], { timeout: deadlineMs, killSignal: "SIGKILL" }), {
    code: 1,
    stderr: /Chrome exited before the debugger opened/,
  });
});
