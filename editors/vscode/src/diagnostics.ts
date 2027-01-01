import * as vscode from 'vscode';
import {
  DocumentDiagnosticRequest,
  LSPErrorCodes,
  ResponseError,
  vsdiag,
  type LanguageClient,
} from 'vscode-languageclient/node';

// The client's default handler converts ContentModified into an empty report.
// Send this request here so that an outdated result cannot erase existing marks.
export function diagnosticMiddleware(getClient: () => LanguageClient) {
  return async (
    document: vscode.TextDocument | vscode.Uri,
    previousResultId: string | undefined,
    token: vscode.CancellationToken,
  ): Promise<vsdiag.DocumentDiagnosticReport> => {
    const client = getClient();
    const uri = document instanceof vscode.Uri ? document : document.uri;
    try {
      const result = await client.sendRequest(DocumentDiagnosticRequest.type, {
        identifier: 'jbotci',
        textDocument: { uri: client.code2ProtocolConverter.asUri(uri) },
        ...(previousResultId === undefined ? {} : { previousResultId }),
      }, token);
      if (token.isCancellationRequested) throw new vscode.CancellationError();
      if (result.kind === 'unchanged') {
        return { kind: vsdiag.DocumentDiagnosticReportKind.unChanged, resultId: result.resultId };
      }
      const items = await client.protocol2CodeConverter.asDiagnostics(result.items, token);
      if (token.isCancellationRequested) throw new vscode.CancellationError();
      return {
        kind: vsdiag.DocumentDiagnosticReportKind.full,
        ...(result.resultId === undefined ? {} : { resultId: result.resultId }),
        items,
      };
    } catch (error) {
      if (token.isCancellationRequested) throw new vscode.CancellationError();
      if (error instanceof ResponseError && error.code === LSPErrorCodes.ContentModified) {
        throw new vscode.CancellationError();
      }
      throw error;
    }
  };
}
