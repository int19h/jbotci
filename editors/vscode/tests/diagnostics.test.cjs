const assert = require('node:assert/strict');
const Module = require('node:module');
const test = require('node:test');
const protocol = require('vscode-languageserver-protocol');

class Uri {
  toString() {
    return 'file:///test.jbo';
  }
}
class CancellationError extends Error {}
const marks = [];
const vs = {
  Uri,
  CompletionItem: class {},
  CodeLens: class {},
  CodeAction: class {},
  Diagnostic: class {},
  InlayHint: class {},
  TypeHierarchyItem: class {},
  CallHierarchyItem: class {},
  DocumentLink: class {},
  SymbolInformation: class {},
  CancellationError,
  EventEmitter: protocol.Emitter,
  CancellationTokenSource: protocol.CancellationTokenSource,
  workspace: { textDocuments: [], notebookDocuments: [] },
  window: { onDidChangeActiveTextEditor() {} },
  Disposable: {
    from: (...items) => ({
      dispose() {
        for (const item of items) {
          item?.dispose?.();
        }
      },
    }),
  },
  languages: {
    match: () => 1,
    createDiagnosticCollection: () => ({ set: (_uri, items) => marks.push(items), delete() {}, dispose() {} }),
  },
};
const originalLoad = Module._load;
Module._load = function (id, ...args) {
  return id === 'vscode' ? vs : originalLoad.call(this, id, ...args);
};
const { DiagnosticFeature } = require('vscode-languageclient/$test/common/diagnostic');
const { diagnosticMiddleware } = require('../out/diagnostics.js');
const tick = () => new Promise((resolve) => setImmediate(resolve));
function fixture(asDiagnostics = async (items) => items) {
  marks.length = 0;
  const calls = [];
  const events = {};
  const client = {
    getFeature: (method) => ({
      onNotificationSent: (handler) => {
        events[method] = handler;
      },
      onAboutToSendNotification: (handler) => {
        events[method] = handler;
      },
      onOpenNotificationSent() {}, onCloseNotificationSent() {}, onChangeNotificationSent() {}, onSaveNotificationSent() {},
    }),
    clientOptions: { diagnosticPullOptions: { onChange: true } }, middleware: {}, isRunning: () => true, error() {},
    code2ProtocolConverter: { asUri: (uri) => uri.toString() },
    protocol2CodeConverter: { asDiagnostics, asDocumentSelector: (x) => x },
    sendRequest: (_type, params, token) => new Promise((resolve, reject) => calls.push({ resolve, reject, token, params })),

  };
  client.middleware.provideDiagnostics = diagnosticMiddleware(() => client);
  client.visibleDocuments = { isVisible: () => true, onOpen() {}, onClose() {}, getResources: () => [] };
  const feature = new DiagnosticFeature(client);
  feature.register({ id: 'jbotci', registerOptions: {
    identifier: 'jbotci', workspaceDiagnostics: false, interFileDependencies: false, documentSelector: [{ language: 'lojban' }],
  } });
  return { calls, fire: (event, document) => events[`textDocument/did${event}`]({ textDocument: document }) };
}
function doc() {
  return { uri: new Uri(), version: 1 };
}
async function finish(calls, index, result) {
  calls[index].resolve({ kind: 'full', items: result });
  await tick();
}

test('cancelled outdated analysis keeps existing marks until the next report', async () => {
  const { fire, calls } = fixture();
  const d = doc();
  fire('Open', d);
  await finish(calls, 0, [{ message: 'old' }]);
  d.version++;
  fire('Change', d);
  d.version++;
  fire('Change', d);
  calls[1].reject(new protocol.ResponseError(-32801, 'outdated'));
  await tick();
  assert.deepEqual(marks, [[{ message: 'old' }]]);
  assert.equal(calls.length, 3);
  await finish(calls, 2, [{ message: 'new' }]);
  assert.deepEqual(marks.at(-1), [{ message: 'new' }]);
});

test('close and reopen before an old reply still permits a later edit to pull', async () => {
  const { fire, calls } = fixture();
  let d = doc();
  fire('Open', d);
  fire('Close', d);
  d = doc();
  fire('Open', d);
  calls[0].reject(new protocol.ResponseError(-32801, 'outdated'));
  await tick();
  assert.equal(calls.length, 2);
  await finish(calls, 1, [{ message: 'reopened' }]);
  d.version++;
  fire('Change', d);
  await tick();
  assert.equal(calls.length, 3);
  await finish(calls, 2, [{ message: 'reopened' }]);
  assert.deepEqual(marks.at(-1), [{ message: 'reopened' }]);
});

test('internal error leaves the next edit able to pull', async () => {
  const { fire, calls } = fixture();
  const d = doc();
  fire('Open', d);
  calls[0].reject(new protocol.ResponseError(-32603, 'analysis failed'));
  await tick();
  d.version++;
  fire('Change', d);
  await tick();
  assert.equal(calls.length, 2);
  await finish(calls, 1, [{ message: 'recovered' }]);
  assert.deepEqual(marks.at(-1), [{ message: 'recovered' }]);
});

test('a ContentModified response without a cancelled token preserves marks and starts a replacement', async () => {
  const { fire, calls } = fixture();
  const d = doc();
  fire('Open', d);
  await finish(calls, 0, [{ message: 'old' }]);
  d.version++;
  fire('Change', d);
  calls[1].reject(new protocol.ResponseError(-32801, 'outdated'));
  await tick();
  assert.deepEqual(marks, [[{ message: 'old' }]]);
  assert.equal(calls.length, 3);
  await finish(calls, 2, [{ message: 'new' }]);
  assert.deepEqual(marks.at(-1), [{ message: 'new' }]);
});

test('a cancelled request preserves marks while its replacement is pending', async () => {
  const { fire, calls } = fixture();
  const d = doc();
  fire('Open', d);
  await finish(calls, 0, [{ message: 'old' }]);
  d.version++;
  fire('Change', d);
  d.version++;
  fire('Change', d);
  calls[1].reject(new protocol.ResponseError(-32800, 'cancelled'));
  await tick();
  assert.deepEqual(marks, [[{ message: 'old' }]]);
  assert.equal(calls.length, 3);
  await finish(calls, 2, [{ message: 'new' }]);
  assert.deepEqual(marks.at(-1), [{ message: 'new' }]);
});


test('an edit during diagnostic conversion keeps marks and the last good result ID', async () => {
  let release;
  let conversionStarted;
  const started = new Promise((resolve) => { conversionStarted = resolve; });
  const gate = new Promise((resolve) => { release = resolve; });
  const { fire, calls } = fixture(async (items) => {
    if (items[0]?.message === 'stale') {
      conversionStarted();
      await gate;
    }
    return items;
  });
  const d = doc();
  fire('Open', d);
  calls[0].resolve({ kind: 'full', resultId: 'good', items: [{ message: 'old' }] });
  await tick();
  d.version++;
  fire('Change', d);
  calls[1].resolve({ kind: 'full', resultId: 'stale', items: [{ message: 'stale' }] });
  await started;
  d.version++;
  fire('Change', d);
  release();
  await tick();
  assert.deepEqual(marks, [[{ message: 'old' }]]);
  assert.equal(calls.length, 3);
  assert.equal(calls[2].params.previousResultId, 'good');
  await finish(calls, 2, [{ message: 'new' }]);
  assert.deepEqual(marks.at(-1), [{ message: 'new' }]);
});
