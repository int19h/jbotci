// Use the worker's reply builders in both browser suites. Only the no-pack
// check runs here, so it needs just the Cache Storage capability probe.
import { readFile } from "node:fs/promises";

const source = await readFile(new URL("../assets/embedding-worker.js", import.meta.url), "utf8");
const moduleSource = `
  const self = {}, caches = { has: async () => false };
  ${source.replaceAll("import.meta.url", JSON.stringify(import.meta.url))}
  export { checkModelFiles, modelSearchError };
`;
const worker = await import("data:text/javascript;base64," + Buffer.from(moduleSource).toString("base64"));
const absent = await worker.checkModelFiles(null, null, null);
export const noPackValue = () => worker.modelSearchError(absent);
export const staleValue = () => worker.searchPackCompatibilityError({ field: "modelIdentity", expected: "loaded query model", actual: null });
export const fileError = worker.modelSearchError;

export function statusValue(status, dictionary, cll, extra = {}) {
  const installed = status !== "not-installed";
  const source = installed ? extra.source ?? "remote" : null;
  const meta = extra.removed ? { status, detail: extra.removed + " model files and vector index were removed." } : null;
  // A missing corpus also fails packCorpusCompatibilityIssue on a partial pack.
  const needsUpdate = status === "needs-update" || dictionary !== "verified-current" || cll !== "verified-current";
  return {
    ...worker.statusDisplay(meta, installed ? { source } : null, false, needsUpdate),
    modelFiles: installed ? { state: "ready" } : absent,
    corpora: { "vlacku-en": dictionary, "cukta-cll": cll },
    source,
    webGpuAvailable: extra.webGpuAvailable ?? true,
    effectiveModelKey: extra.effectiveModelKey,
    lastSetupFailure: extra.lastSetupFailure ?? null,
    lastSetupModelFiles: null,
  };
}
