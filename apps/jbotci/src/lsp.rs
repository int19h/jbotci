//! Language Server Protocol adapter for the `jbotci lsp` stdio subcommand.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use async_lsp::lsp_types::{
    self, CompletionItemKind, CompletionItemLabelDetails, CompletionOptions, CompletionResponse,
    CompletionTextEdit, DiagnosticRelatedInformation, DiagnosticServerCapabilities,
    DocumentDiagnosticParams, DocumentDiagnosticReport, DocumentDiagnosticReportResult,
    Documentation, FoldingRangeProviderCapability, FullDocumentDiagnosticReport, InitializeParams,
    InitializeResult, InlayHint, InlayHintLabel, InlayHintOptions, InlayHintServerCapabilities,
    Location, LogMessageParams, MessageType, NumberOrString, OneOf, PositionEncodingKind,
    PublishDiagnosticsParams, Range, RelatedFullDocumentDiagnosticReport,
    RelatedUnchangedDocumentDiagnosticReport, SelectionRangeProviderCapability,
    SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions, ServerCapabilities,
    ServerInfo, TextDocumentContentChangeEvent, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions, TextEdit, UnchangedDocumentDiagnosticReport, Url,
    WorkDoneProgressOptions, notification, request,
};
use async_lsp::router::Router;
use async_lsp::server::LifecycleLayer;
use async_lsp::{ClientSocket, ErrorCode, ResponseError};
#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
use jbotci_diagnostics::{
    Diagnostic as JbotciDiagnostic, DiagnosticPhase, DiagnosticSeverity as JbotciSeverity,
    diagnostic_text_segments_text,
};
use jbotci_ide::session::{AnalysisIdentity, AnalysisPhase, JobResult};
use jbotci_ide::{
    COMPLETION_GRAMMAR_TIME_LIMIT, CompletionCancellationToken, CompletionDocumentationHandle,
    CompletionItem as JbotciCompletion, CompletionKind, CompletionResult, CompletionResultData,
    DecorationProfile, DiagnosticSnapshot, DocumentSnapshot, InlayOptions, LineIndex,
    MAX_POSITION_VALUE, Position, PositionEncoding, PositionRange, PreparedDocumentAnalysis,
    SelectionRangeChain, SemanticTokenKind, StructureBracketInlayOptions, WordSnapshot,
    completion_documentation_markdown,
};
use jbotci_interrupt::{CancellationSource, CancellationToken, Interrupted};
use jbotci_syntax::{SyntaxExpectationReason, SyntaxExpectationReasonData};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Notify, Semaphore, watch};
use tokio::task::AbortHandle;
use tower::ServiceBuilder;

mod display;
#[path = "lsp_admission.rs"]
mod lsp_admission;
use display::{DisplayJobs, Projection};

const DIAGNOSTIC_IDENTIFIER: &str = "jbotci";
const SERVER_NAME: &str = "jbotci";
const COMPLETION_DATA_WORD: &str = "jbotciWord";
const ANALYSIS_FAILED_MESSAGE: &str = "document analysis failed";
const CONTENT_MODIFIED_MESSAGE: &str = "document changed or closed";
const DEBOUNCE_DELAY: Duration = Duration::from_millis(200);
const MIN_WORKER_PERMITS: usize = 2;
const LEGACY_STRUCTURE_INLAYS_WARNING: &str = "initializationOptions.structureInlays is deprecated; use initializationOptions.inlays.structureBrackets instead";

type DiagnosticsPublisher = Arc<dyn Fn(publication::DiagnosticPublication) + Send + Sync + 'static>;

/// The position encoding for one LSP client.
///
/// The values are UTF-8 and UTF-16.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServerPositionEncoding {
    Utf8,
    Utf16,
}

impl ServerPositionEncoding {
    #[requires(true)]
    #[ensures(matches!(ret, PositionEncoding::Utf8 | PositionEncoding::Utf16))]
    fn to_position_encoding(self) -> PositionEncoding {
        match self {
            Self::Utf8 => PositionEncoding::Utf8,
            Self::Utf16 => PositionEncoding::Utf16,
        }
    }
}

/// One LSP client connection.
///
/// The position encoding is UTF-8 or UTF-16.
/// Every other field accepts every value of its type.
#[invariant(true)]
struct ServerState {
    client: ClientSocket,
    documents: DocumentStore,
    position_encoding: ServerPositionEncoding,
    pull_diagnostics: bool,
    inlay_options: InlayOptions,
    completion_grammar_time_limit: Option<Duration>,
    initialization_warnings: Vec<&'static str>,
    diagnostics_publisher: DiagnosticsPublisher,
}

#[invariant(true)]
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ServerInitializationOptions {
    inlays: Option<InlayInitializationOptions>,
    structure_inlays: Option<DecorationProfile>,
    completion_grammar_time_limit_ms: Option<u64>,
}

impl Default for ServerInitializationOptions {
    #[requires(true)]
    #[ensures(ret.completion_grammar_time_limit_ms.is_some())]
    fn default() -> Self {
        Self {
            inlays: None,
            structure_inlays: None,
            completion_grammar_time_limit_ms: Some(
                u64::try_from(COMPLETION_GRAMMAR_TIME_LIMIT.as_millis())
                    .expect("the default limit fits in milliseconds"),
            ),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct InlayInitializationOptions {
    structure_brackets: StructureBracketsInitialization,
    word_boundaries: bool,
    rafsi_boundaries: bool,
}

impl Default for InlayInitializationOptions {
    #[requires(true)]
    #[ensures(matches!(ret.structure_brackets, StructureBracketsInitialization::Enabled(true)))]
    #[ensures(!ret.word_boundaries && !ret.rafsi_boundaries)]
    fn default() -> Self {
        Self {
            structure_brackets: StructureBracketsInitialization::Enabled(true),
            word_boundaries: false,
            rafsi_boundaries: false,
        }
    }
}

impl InlayInitializationOptions {
    #[requires(true)]
    #[ensures(ret.word_boundaries == self.word_boundaries)]
    #[ensures(ret.rafsi_boundaries == self.rafsi_boundaries)]
    fn into_options(self) -> InlayOptions {
        InlayOptions {
            structure_brackets: self.structure_brackets.into_options(),
            word_boundaries: self.word_boundaries,
            rafsi_boundaries: self.rafsi_boundaries,
        }
    }
}

#[invariant(::Enabled(_) => true)]
#[invariant(::Profile { .. } => true)]
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StructureBracketsInitialization {
    Enabled(bool),
    Profile {
        #[serde(flatten)]
        profile: DecorationProfile,
    },
}

impl StructureBracketsInitialization {
    #[requires(true)]
    #[ensures(true)]
    fn into_options(self) -> StructureBracketInlayOptions {
        match self {
            Self::Enabled(enabled) => StructureBracketInlayOptions {
                enabled,
                profile: DecorationProfile::default(),
            },
            Self::Profile { profile } => StructureBracketInlayOptions {
                enabled: true,
                profile,
            },
        }
    }
}

#[invariant(deprecation_warning.is_none_or(|warning| !warning.is_empty()))]
#[derive(Debug)]
struct ParsedInlayInitialization {
    options: InlayOptions,
    completion_grammar_time_limit: Option<Duration>,
    deprecation_warning: Option<&'static str>,
}

/// The open documents for one server.
///
/// `DocumentTable` keeps every open epoch below the next epoch.
/// The permit pool has no second constraint.
#[invariant(true)]
#[derive(Clone)]
struct DocumentStore {
    documents: Arc<Mutex<DocumentTable>>,
    push_failures: Option<ClientSocket>,
    /// Permits for blocking jobs.
    ///
    /// A permit covers one running job.
    /// A request that only waits takes none.
    /// The store is the only owner, so the server has one pool.
    worker_permits: Arc<Semaphore>,
}

/// The open documents and the next epoch.
///
/// The next epoch stays above zero.
/// Every open document uses an epoch below the next epoch.
/// That walk is an expensive contract.
#[invariant(*next_epoch > 0)]
#[expensive_invariant(documents.values().all(|document| document.revision.identity.epoch < *next_epoch))]
struct DocumentTable {
    documents: HashMap<Url, DocumentState>,
    next_epoch: u64,
}

/// The open revision a feature request captured at dispatch.
///
/// The capture stores the address, the analysis identity, and the version.
/// `None` from the capture means that no document was open.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FeatureTarget {
    uri: Url,
    identity: AnalysisIdentity,
    version: i32,
}

/// The answer of a wait for one document.
#[invariant(::Ready(_) => true)]
#[derive(Debug)]
enum DocumentWait<T> {
    /// This generation ended before confirmation.
    Failed,
    /// The bound revision is gone or a newer revision replaced it.
    Stale,
    /// The document has this value.
    Ready(T),
}

impl<T> DocumentWait<T> {
    #[requires(true)]
    #[ensures(true)]
    fn into_result(self) -> Result<T, ResponseError> {
        match self {
            Self::Ready(value) => Ok(value),
            Self::Failed => Err(analysis_failed_response()),
            Self::Stale => Err(content_modified_response()),
        }
    }
}

#[invariant(true)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Demand {
    Words,
    Report,
    Grammar,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PublishedDiagnosticPhase {
    Morphology,
    Confirmed,
}

/// One published diagnostic set for one analysis.
///
/// The result ID names the revision. The phase records which pass supplied the final answer.
/// The snapshot uses this version.
#[invariant(snapshot.version == i64::from(*version))]
#[invariant(result_id.as_str() == diagnostic_result_id(identity.epoch, identity.generation, *version))]
#[derive(Debug)]
struct PublishedDiagnostics {
    result_id: String,
    identity: AnalysisIdentity,
    version: i32,
    phase: PublishedDiagnosticPhase,
    snapshot: Arc<DiagnosticSnapshot>,
}

mod publication {
    use std::sync::Arc;

    use async_lsp::lsp_types::Url;
    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, new, requires};
    use jbotci_ide::DiagnosticSnapshot;

    use super::{AnalysisIdentity, DocumentStore};

    /// One diagnostic publication for one analysis.
    ///
    /// The identity can already be stale. `emit` rejects a stale identity.
    /// The snapshot version matches `version`.
    #[invariant(snapshot.version == i64::from(*version))]
    pub(super) struct DiagnosticPublication {
        store: DocumentStore,
        uri: Url,
        identity: AnalysisIdentity,
        version: i32,
        snapshot: Arc<DiagnosticSnapshot>,
    }

    impl DiagnosticPublication {
        #[requires(snapshot.version == i64::from(version))]
        #[ensures(ret.version == version)]
        #[ensures(ret.identity == identity)]
        #[ensures(ret.snapshot.version == i64::from(version))]
        pub(super) fn from_analysis(
            store: DocumentStore,
            uri: Url,
            identity: AnalysisIdentity,
            version: i32,
            snapshot: Arc<DiagnosticSnapshot>,
        ) -> Self {
            new!(DiagnosticPublication {
                store,
                uri,
                identity,
                version,
                snapshot,
            })
        }

        /// The document address for this publication.
        #[requires(true)]
        #[ensures(*ret == self.uri)]
        pub(super) fn uri(&self) -> &Url {
            &self.uri
        }

        /// The document version for this publication.
        #[requires(true)]
        #[ensures(ret == self.version)]
        pub(super) fn version(&self) -> i32 {
            self.version
        }

        /// The diagnostic snapshot for this publication.
        #[requires(true)]
        #[ensures(ret.version == i64::from(self.version))]
        pub(super) fn snapshot(&self) -> &DiagnosticSnapshot {
            &self.snapshot
        }

        /// Queue `send` only when this analysis still owns the document.
        ///
        /// The caller builds the message before this call.
        /// `send` runs while this function holds the document-store lock.
        /// A push `send` queues that message on the client socket.
        /// Pull clients receive reports only in response to requests.
        /// A close takes that same lock and queues its clear on the push socket.
        #[requires(true)]
        #[ensures(true)]
        pub(super) fn emit(&self, send: impl FnOnce()) -> bool {
            let table = self.store.lock_documents();
            let Some(document) = table.documents.get(&self.uri) else {
                return false;
            };
            if document.revision.identity != self.identity
                || document.revision.version != self.version
            {
                return false;
            }
            send();
            true
        }
    }
}

/// The identity and version of one open document, with its diagnostics.
///
/// Diagnostics are absent, or they use this identity and this version.
#[invariant(match latest_diagnostics.as_ref() {
    Some(diagnostics) => diagnostics.identity == *identity && diagnostics.version == *version,
    None => true,
})]
struct DocumentRevision {
    identity: AnalysisIdentity,
    version: i32,
    latest_diagnostics: Option<Arc<PublishedDiagnostics>>,
}

/// One open document behind the store lock.
///
/// The tree belongs to the current revision and has the same text as the index.
/// Current diagnostics have the same text as `text_index`.
/// `revision` keeps the identity, the version, and the diagnostics together.
/// A terminal job owns no task. A ready job has both a tree and a report.
#[invariant(phase.running() || pending_analysis.is_none())]
#[invariant(*phase != AnalysisPhase::Ready || (revision.latest_diagnostics.is_some() && confirmed_snapshot.is_some()))]
#[invariant(match confirmed_snapshot.as_ref() {
    Some(snapshot) => snapshot.version == i64::from(revision.version),
    None => true,
})]
#[expensive_invariant(match confirmed_snapshot.as_ref() {
    Some(snapshot) => snapshot.text.as_ref() == text_index.text(),
    None => true,
})]
#[expensive_invariant(match revision.latest_diagnostics.as_ref() {
    Some(diagnostics) => diagnostics.snapshot.text.as_ref() == text_index.text(),
    None => true,
})]
#[invariant(words.as_ref().is_none_or(|w| w.version == i64::from(revision.version) && std::ptr::eq(w.text.as_ref(), text_index.text())))]
#[invariant(*phase != AnalysisPhase::Ready || words.is_some())]
struct DocumentState {
    words: Option<Arc<WordSnapshot>>,
    display: DisplayJobs,
    text_index: LineIndex,
    revision: DocumentRevision,
    confirmed_snapshot: Option<Arc<DocumentSnapshot>>,
    /// During debounce each receiver represents a live request for the tree.
    confirmed: watch::Sender<()>,
    /// Wake word readers and pulls on preparation, even without a report.
    preparation: watch::Sender<()>,
    /// Wakes the debounce of this generation.
    ///
    /// A tree request can signal demand even before preparation ends.
    /// Only a missing report also needs a 200 ms deadline.
    /// The next edit, reopen, or close installs a new signal.
    demand: Arc<Notify>,
    phase: AnalysisPhase,
    pending_analysis: Option<PendingAnalysis>,
}

/// The analysis task of one document generation.
///
/// A newer edit, a reopen, or a close replaces this generation.
/// That owner calls `cancel`, which ends the task and sets the flag.
/// The blocking jobs of the task read the flag at their cancellation points.
/// So a stopped job releases its worker permit soon, as a cancelled completion does.
#[invariant(true)]
struct PendingAnalysis {
    task: AbortHandle,
    cancellation: CancellationSource,
}

impl PendingAnalysis {
    /// Stop the task and its blocking job.
    ///
    /// The abort drops the task at its next await, and with it a wait for a permit.
    /// A job that already runs keeps its permit until it reads the flag.
    #[requires(true)]
    #[ensures(true)]
    fn cancel(self) {
        self.task.abort();
        self.cancellation.cancel();
    }
}

impl DocumentStateData {
    #[requires(self.revision.latest_diagnostics.is_none())]
    #[requires(snapshot.version == i64::from(self.revision.version))]
    #[ensures(ret.identity == self.revision.identity && ret.version == self.revision.version)]
    fn install_report(
        &mut self,
        snapshot: Arc<DiagnosticSnapshot>,
        phase: PublishedDiagnosticPhase,
    ) -> Arc<PublishedDiagnostics> {
        let identity = self.revision.identity;
        let version = self.revision.version;
        let report = Arc::new(new!(PublishedDiagnostics {
            result_id: diagnostic_result_id(identity.epoch, identity.generation, version),
            identity,
            version,
            phase,
            snapshot,
        }));
        self.revision = new!(DocumentRevision {
            identity,
            version,
            latest_diagnostics: Some(Arc::clone(&report)),
        });
        report
    }
}

impl DocumentState {
    /// Apply one edit and check the snapshot against the revision.
    #[requires(true)]
    #[ensures(true)]
    fn edit(self, edit: impl FnOnce(&mut DocumentStateData)) -> Self {
        let mut data = self.into_data();
        edit(&mut data);
        Self::from_data(data)
    }
}

/// Mark this analysis failed when the task ends before confirmation.
///
/// The identity carries the epoch and the generation.
/// `disarm` runs after the confirmed state is stored and before the publisher runs.
#[invariant(true)]
struct AnalysisExitGuard {
    store: DocumentStore,
    uri: Url,
    identity: AnalysisIdentity,
    armed: bool,
}

impl AnalysisExitGuard {
    #[requires(true)]
    #[ensures(true)]
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for AnalysisExitGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.store.note_analysis_failure(&self.uri, self.identity);
    }
}

/// Cancels a detached blocking completion when its protocol future is dropped.
#[invariant(true)]
struct CompletionCancellationGuard {
    cancellation: CompletionCancellationToken,
}

impl Drop for CompletionCancellationGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

#[requires(true)]
#[ensures(ret >= MIN_WORKER_PERMITS)]
#[ensures(ret <= Semaphore::MAX_PERMITS)]
fn worker_permit_limit() -> usize {
    std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(MIN_WORKER_PERMITS)
        .max(MIN_WORKER_PERMITS)
        .min(Semaphore::MAX_PERMITS)
}

/// Run `job` on the blocking pool.
///
/// The permit stays inside the worker.
/// A dropped caller does not release it.
/// The permit ends when `job` returns.
#[requires(true)]
#[ensures(true)]
async fn run_with_worker_permit<T, F>(
    permits: Arc<Semaphore>,
    job: F,
) -> Result<T, tokio::task::JoinError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let permit = Arc::clone(&permits)
        .acquire_owned()
        .await
        .expect("LSP worker semaphore stays open");
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        job()
    })
    .await
}

impl DocumentTable {
    #[requires(true)]
    #[ensures(ret.is_none_or(|d| d.revision.identity == target.identity && d.revision.version == target.version))]
    fn current(&self, target: &FeatureTarget) -> Option<&DocumentState> {
        self.documents.get(&target.uri).filter(|d| {
            d.revision.identity == target.identity && d.revision.version == target.version
        })
    }

    #[requires(true)]
    #[ensures(ret.next_epoch == 1)]
    #[ensures(ret.documents.is_empty())]
    fn empty() -> Self {
        new!(DocumentTable {
            documents: HashMap::new(),
            next_epoch: 1,
        })
    }
}

impl DocumentStore {
    #[requires(worker_permits.available_permits() > 0)]
    #[ensures(true)]
    fn with_worker_permits(worker_permits: Arc<Semaphore>) -> Self {
        DocumentStore {
            documents: Arc::new(Mutex::new(DocumentTable::empty())),
            push_failures: None,
            worker_permits,
        }
    }

    /// Replace the table, apply `edit`, and check the table again.
    ///
    /// Every build checks that the next epoch stays above zero.
    /// The open-epoch walk is an expensive contract.
    /// The check reads the table fields. It does not lock the map.
    #[requires(true)]
    #[ensures(true)]
    fn write_locked_documents<T>(
        mut guard: std::sync::MutexGuard<'_, DocumentTable>,
        edit: impl FnOnce(&mut DocumentTableData) -> T,
    ) -> T {
        let mut data = std::mem::replace(&mut *guard, DocumentTable::empty()).into_data();
        let result = edit(&mut data);
        *guard = DocumentTable::from_data(data);
        result
    }

    /// Lock the open documents.
    ///
    /// A poisoned lock means an update panicked while it held the table.
    /// `write_locked_documents` may have left the empty table in place.
    /// This method panics on that lock.
    /// Each later request panics and gets an error response.
    /// The next open, change, or close notification panics on the loop thread and ends the process.
    /// `note_analysis_failure` is the one exception.
    /// It runs from `Drop`, and a second panic there aborts the process.
    #[requires(true)]
    #[ensures(true)]
    fn lock_documents(&self) -> std::sync::MutexGuard<'_, DocumentTable> {
        self.documents.lock().expect("document store poisoned")
    }

    #[requires(true)]
    #[ensures(true)]
    fn edit_documents<T>(&self, edit: impl FnOnce(&mut DocumentTableData) -> T) -> T {
        let guard = self.lock_documents();
        Self::write_locked_documents(guard, edit)
    }

    #[requires(true)]
    #[ensures(true)]
    fn open(
        &self,
        uri: Url,
        text: String,
        version: i32,
        publisher: DiagnosticsPublisher,
        prepare: impl FnOnce(
            LineIndex,
            i64,
            &CancellationToken,
        ) -> Result<PreparedDocumentAnalysis, Interrupted>
        + Send
        + 'static,
    ) {
        let identity = {
            let guard = self.lock_documents();
            let epoch = guard.next_epoch;
            let next_epoch = epoch
                .checked_add(1)
                .expect("document epochs cannot wrap without reusing diagnostic result IDs");
            Self::write_locked_documents(guard, |data| {
                data.next_epoch = next_epoch;
                if let Some(previous) = data.documents.remove(&uri)
                    && let Some(pending) = previous.into_data().pending_analysis
                {
                    pending.cancel();
                }
                let (confirmed, _) = watch::channel(());
                let (preparation, _) = watch::channel(());
                let identity = AnalysisIdentity::open(epoch);
                data.documents.insert(
                    uri.clone(),
                    new!(DocumentState {
                        words: None,
                        display: DisplayJobs::default(),
                        text_index: LineIndex::new(Arc::from(text)),
                        revision: new!(DocumentRevision {
                            identity,
                            version,
                            latest_diagnostics: None,
                        }),
                        confirmed_snapshot: None,
                        confirmed,
                        preparation,
                        demand: Arc::new(Notify::new()),
                        phase: AnalysisPhase::Preparing,
                        pending_analysis: None,
                    }),
                );
                identity
            })
        };
        self.schedule_analysis(uri, identity, publisher, prepare);
    }

    /// Apply a versioned notification atomically. Stale versions and inverted ranges are rejected.
    #[requires(true)]
    #[ensures(true)]
    fn change(
        &self,
        uri: &Url,
        version: i32,
        changes: Vec<TextDocumentContentChangeEvent>,
        encoding: ServerPositionEncoding,
        publisher: DiagnosticsPublisher,
        prepare: impl FnOnce(
            LineIndex,
            i64,
            &CancellationToken,
        ) -> Result<PreparedDocumentAnalysis, Interrupted>
        + Send
        + 'static,
    ) -> bool {
        let identity = self.edit_documents(|data| {
            let (identity, next_index) = {
                let Some(document) = data.documents.get(uri) else {
                    return None;
                };
                if version <= document.revision.version {
                    return None;
                }
                let Some(next_index) =
                    apply_content_changes(&document.text_index, changes, encoding)
                else {
                    return None;
                };
                (document.revision.identity.edited(), next_index)
            };
            let document = data
                .documents
                .remove(uri)
                .expect("the document stays open until the edit is stored");
            let document = document.edit(|state| {
                if let Some(pending) = state.pending_analysis.take() {
                    pending.cancel();
                }
                state.text_index = next_index;
                state.revision = new!(DocumentRevision {
                    identity,
                    version,
                    latest_diagnostics: None,
                });
                state.phase = AnalysisPhase::Preparing;
                state.words = None;
                state.display = DisplayJobs::default();
                state.confirmed_snapshot = None;
                // Dropping the old senders wakes the retired requests. Their
                // subscriptions must never count as demand for this edit.
                state.demand = Arc::new(Notify::new());
                state.preparation = watch::channel(()).0;
                state.confirmed = watch::channel(()).0;
            });
            let identity = document.revision.identity;
            data.documents.insert(uri.clone(), document);
            Some(identity)
        });
        let Some(identity) = identity else {
            return false;
        };
        self.schedule_analysis(uri.clone(), identity, publisher, prepare);
        true
    }

    #[requires(true)]
    #[ensures(true)]
    fn close(&self, uri: &Url) -> bool {
        self.close_and_send(uri, || {})
    }

    /// Remove the document, then queue `send` before the lock is released.
    ///
    /// `send` uses the same client socket as `DiagnosticPublication::emit`.
    /// A publication that still owns the document queues first.
    /// This close then queues the clear.
    /// `send` does not wait.
    #[requires(true)]
    #[ensures(true)]
    fn close_and_send(&self, uri: &Url, send: impl FnOnce()) -> bool {
        self.edit_documents(|data| {
            let Some(document) = data.documents.remove(uri) else {
                return false;
            };
            if let Some(pending) = document.into_data().pending_analysis {
                pending.cancel();
            }
            send();
            true
        })
    }

    /// `prepare` turns the current text into an analysis.
    ///
    /// Production passes `PreparedDocumentAnalysis::prepare_indexed`.
    /// A test passes its own function.
    /// `prepare` returns `Interrupted` only when the flag that it gets is set.
    /// Generation checks, permits, cancellation, the exit guard, and publication stay in this function.
    #[requires(true)]
    #[ensures(true)]
    fn schedule_analysis(
        &self,
        uri: Url,
        identity: AnalysisIdentity,
        publisher: DiagnosticsPublisher,
        prepare: impl FnOnce(
            LineIndex,
            i64,
            &CancellationToken,
        ) -> Result<PreparedDocumentAnalysis, Interrupted>
        + Send
        + 'static,
    ) {
        let store = self.clone();
        let task_uri = uri.clone();
        let permits = Arc::clone(&self.worker_permits);
        let cancellation = CancellationSource::new();
        let prepare_cancellation = cancellation.token();
        let word_cancellation = cancellation.token();
        let confirm_cancellation = cancellation.token();
        let debounce_deadline = tokio::time::Instant::now() + DEBOUNCE_DELAY;
        let task = tokio::spawn(async move {
            let Some((line_index, version, demand)) = store.analysis_input(&task_uri, identity)
            else {
                return;
            };
            // The guard owns every exit after this identity is current.
            // The task disarms the guard after the confirmed state is stored.
            let guard = AnalysisExitGuard {
                store: store.clone(),
                uri: task_uri.clone(),
                identity,
                armed: true,
            };
            let prepared = match run_with_worker_permit(Arc::clone(&permits), move || {
                prepare(line_index, i64::from(version), &prepare_cancellation)
            })
            .await
            {
                Ok(Ok(prepared)) => prepared,
                // Only `PendingAnalysis::cancel` sets the flag.
                // The owner that called it already replaced this generation.
                Ok(Err(Interrupted)) | Err(_) => return,
            };
            let report = prepared.final_morphology_report();
            let needs_report = report.is_none();
            if !store.finish_preparation(&task_uri, identity, version, report, &publisher) {
                return;
            }
            // Publish the final spelling report before computing spans and colors.
            let Ok(Ok(prepared)) = run_with_worker_permit(Arc::clone(&permits), move || {
                prepared.index_words(&word_cancellation)
            })
            .await
            else {
                return;
            };
            if !store.store_words(&task_uri, identity, Arc::clone(&prepared.words)) {
                return;
            }
            if identity.generation > 1 || !needs_report {
                #[cfg(test)]
                if let Some(ready) = tests::DEBOUNCE_STARTED.take() {
                    let _ = ready.send(());
                }
                // The permit from preparation is already released.
                // This wait holds neither a permit nor the document lock.
                // A notification can outlive the request. Recheck subscriptions
                // under the same lock that protects registration and edits.
                loop {
                    tokio::select! {
                        () = tokio::time::sleep_until(debounce_deadline), if needs_report => break,
                        () = demand.notified() => {
                            let table = store.lock_documents();
                            let Some(document) = table.documents.get(&task_uri) else { return };
                            if document.revision.identity != identity { return; }
                            if document.confirmed.receiver_count() > 0 { break; }
                        }
                    }
                }
            }
            #[cfg(test)]
            tests::GRAMMAR_STARTS.with_borrow(|sender| {
                if let Some(sender) = sender {
                    let _ = sender.send(tokio::time::Instant::now());
                }
            });
            #[cfg(test)]
            let confirmation_hook = if version == tests::CONFIRMATION_HOOK_VERSION.get() {
                tests::CONFIRMATION_HOOK.take()
            } else {
                None
            };
            let snapshot = match run_with_worker_permit(permits, move || {
                // A lifecycle test holds this worker inside its hook.
                #[cfg(test)]
                if let Some(hook) = confirmation_hook {
                    return hook(Box::new(move || prepared.confirm(&confirm_cancellation)));
                }
                prepared.confirm(&confirm_cancellation)
            })
            .await
            {
                Ok(Ok(snapshot)) => Arc::new(snapshot),
                // Only `PendingAnalysis::cancel` sets the flag.
                // The owner that called it already replaced this generation.
                Ok(Err(Interrupted)) | Err(_) => return,
            };
            if let Some(publication) =
                store.store_confirmation(&task_uri, identity, version, snapshot)
            {
                let outgoing = publication::DiagnosticPublication::from_analysis(
                    store.clone(),
                    task_uri.clone(),
                    identity,
                    version,
                    Arc::clone(&publication.snapshot),
                );
                guard.disarm();
                publisher(outgoing);
            } else {
                guard.disarm();
            }
        });
        let pending = PendingAnalysis {
            task: task.abort_handle(),
            cancellation,
        };
        let rejected = self.edit_documents(|data| {
            let current = data.documents.get(&uri).is_some_and(|document| {
                document.revision.identity == identity && document.phase.running()
            });
            if !current {
                return Some(pending);
            }
            let document = data
                .documents
                .remove(&uri)
                .expect("the document stays open until the task is stored");
            let document = document.edit(|state| {
                state.pending_analysis = Some(pending);
            });
            data.documents.insert(uri, document);
            None
        });
        if let Some(pending) = rejected {
            pending.cancel();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analysis_input(
        &self,
        uri: &Url,
        identity: AnalysisIdentity,
    ) -> Option<(LineIndex, i32, Arc<Notify>)> {
        let table = self.lock_documents();
        let document = table.documents.get(uri)?;
        (document.revision.identity == identity && document.phase == AnalysisPhase::Preparing).then(
            || {
                (
                    document.text_index.clone(),
                    document.revision.version,
                    Arc::clone(&document.demand),
                )
            },
        )
    }

    #[requires(report.as_ref().is_none_or(|snapshot| snapshot.version == i64::from(version)))]
    #[ensures(true)]
    fn finish_preparation(
        &self,
        uri: &Url,
        identity: AnalysisIdentity,
        version: i32,
        report: Option<Arc<DiagnosticSnapshot>>,
        publisher: &DiagnosticsPublisher,
    ) -> bool {
        let accepted = self.edit_documents(|data| {
            let document = data.documents.get(uri)?;
            if document.revision.version != version {
                return None;
            }
            let phase = document.phase.advance(
                document.revision.identity,
                identity,
                JobResult::Prepared,
            )?;
            let document = data.documents.remove(uri).expect("current document");
            data.documents.insert(
                uri.clone(),
                document.edit(|state| {
                    state.phase = phase;
                    if let Some(snapshot) = &report {
                        state.install_report(
                            Arc::clone(snapshot),
                            PublishedDiagnosticPhase::Morphology,
                        );
                    }
                    state.preparation.send_replace(());
                }),
            );
            Some(())
        });
        if accepted.is_none() {
            return false;
        }
        if let Some(snapshot) = report {
            publisher(publication::DiagnosticPublication::from_analysis(
                self.clone(),
                uri.clone(),
                identity,
                version,
                snapshot,
            ));
        }
        true
    }

    #[requires(true)]
    #[ensures(true)]
    fn store_words(&self, uri: &Url, identity: AnalysisIdentity, words: Arc<WordSnapshot>) -> bool {
        self.edit_documents(|data| {
            let Some(document) = data.documents.get(uri) else {
                return false;
            };
            if document.revision.identity != identity
                || document.phase != AnalysisPhase::Confirming
                || document.words.is_some()
            {
                return false;
            }
            let document = data.documents.remove(uri).expect("current document");
            data.documents.insert(
                uri.clone(),
                document.edit(|state| {
                    state.words = Some(words);
                    state.preparation.send_replace(());
                }),
            );
            true
        })
    }

    #[requires(snapshot.version == i64::from(version))]
    #[ensures(ret.as_ref().is_none_or(|publication| publication.identity == identity
        && publication.version == version
        && publication.phase == PublishedDiagnosticPhase::Confirmed))]
    fn store_confirmation(
        &self,
        uri: &Url,
        identity: AnalysisIdentity,
        version: i32,
        snapshot: Arc<DocumentSnapshot>,
    ) -> Option<Arc<PublishedDiagnostics>> {
        self.edit_documents(|data| {
            let document = data.documents.get(uri)?;
            if document.revision.version != version {
                return None;
            }
            let phase = document.phase.advance(
                document.revision.identity,
                identity,
                JobResult::Confirmed,
            )?;
            let document = data.documents.remove(uri).expect("current document");
            let mut publication = None;
            data.documents.insert(
                uri.clone(),
                document.edit(|state| {
                    state.phase = phase;
                    state.pending_analysis = None;
                    // A final morphology report already covers this revision.
                    if state.revision.latest_diagnostics.is_none() {
                        publication = Some(state.install_report(
                            Arc::new(DiagnosticSnapshot::from_confirmed(&snapshot)),
                            PublishedDiagnosticPhase::Confirmed,
                        ));
                    }
                    state.confirmed_snapshot = Some(snapshot);
                    state.confirmed.send_replace(());
                }),
            );
            publication
        })
    }

    /// Wake waiters after this generation ends before confirmation.
    ///
    /// A different identity keeps its own result.
    /// A poisoned lock still records the failure, so this drop does not abort the process.
    #[requires(true)]
    #[ensures(true)]
    fn note_analysis_failure(&self, uri: &Url, identity: AnalysisIdentity) {
        let guard = self
            .documents
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::write_locked_documents(guard, |data| {
            let Some(document) = data.documents.remove(uri) else {
                return;
            };
            let Some(phase) =
                document
                    .phase
                    .advance(document.revision.identity, identity, JobResult::Failed)
            else {
                data.documents.insert(uri.clone(), document);
                return;
            };
            if document.revision.latest_diagnostics.is_none()
                && let Some(client) = &self.push_failures
            {
                let status = lsp_types::Diagnostic {
                    source: Some("jbotci".into()),
                    severity: Some(lsp_types::DiagnosticSeverity::WARNING),
                    message: "Document analysis failed. Diagnostics are unavailable.".into(),
                    ..Default::default()
                };
                // Queue under the same lock as close and ordinary publication.
                let _ = client.notify::<notification::PublishDiagnostics>(
                    PublishDiagnosticsParams::new(
                        uri.clone(),
                        vec![status],
                        Some(document.revision.version),
                    ),
                );
            }
            let document = document.edit(|state| {
                state.pending_analysis = None;
                state.phase = phase;
                // `send_replace` wakes a waiter when the value is already the signal.
                state.confirmed.send_replace(());
                state.preparation.send_replace(());
            });
            data.documents.insert(uri.clone(), document);
        });
    }

    /// Capture the open revision for one feature request.
    ///
    /// `None` means that the document is not open.
    /// The caller stores that answer before the request future waits.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|target| target.uri == *uri))]
    fn feature_target(&self, uri: &Url) -> Option<FeatureTarget> {
        let table = self.lock_documents();
        let document = table.documents.get(uri)?;
        Some(FeatureTarget {
            uri: uri.clone(),
            identity: document.revision.identity,
            version: document.revision.version,
        })
    }

    /// Return any committed product before considering failure of a later stage.
    /// Register the wait under the same lock as the check. Only tree consumers
    /// and reports still missing after preparation can bypass the idle timer.
    #[requires(true)]
    #[ensures(true)]
    async fn wait_for<T>(
        &self,
        target: &FeatureTarget,
        demand: Demand,
        read: impl Fn(&DocumentState) -> Option<T>,
    ) -> DocumentWait<T> {
        loop {
            let mut signal = {
                let table = self.lock_documents();
                let Some(document) = table.current(target) else {
                    return DocumentWait::Stale;
                };
                if let Some(product) = read(document) {
                    return DocumentWait::Ready(product);
                }
                if document.phase == AnalysisPhase::Failed {
                    return DocumentWait::Failed;
                }
                if demand == Demand::Words
                    || (demand == Demand::Report && document.phase == AnalysisPhase::Preparing)
                {
                    document.preparation.subscribe()
                } else {
                    document.demand.notify_one();
                    document.confirmed.subscribe()
                }
            };
            if signal.changed().await.is_err() {
                return DocumentWait::Stale;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn classify_bound(&self, target: &FeatureTarget) -> DocumentWait<()> {
        match self.lock_documents().current(target).map(|d| d.phase) {
            Some(AnalysisPhase::Ready) => DocumentWait::Ready(()),
            Some(AnalysisPhase::Failed) => DocumentWait::Failed,
            _ => DocumentWait::Stale,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|words| words.version == i64::from(target.version)))]
    async fn words(&self, target: &FeatureTarget) -> Result<Arc<WordSnapshot>, ResponseError> {
        self.wait_for(target, Demand::Words, |d| d.words.clone())
            .await
            .into_result()
    }

    #[requires(true)]
    #[ensures(true)]
    fn still_current(&self, target: &FeatureTarget) -> Result<(), ResponseError> {
        self.lock_documents()
            .current(target)
            .map(|_| ())
            .ok_or_else(content_modified_response)
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    async fn snapshot_for_features(
        &self,
        target: &FeatureTarget,
    ) -> DocumentWait<Arc<DocumentSnapshot>> {
        self.wait_for(target, Demand::Grammar, |d| d.confirmed_snapshot.clone())
            .await
    }

    #[requires(true)]
    #[ensures(true)]
    async fn ready_for_completion(
        &self,
        target: &FeatureTarget,
    ) -> Result<(Arc<DocumentSnapshot>, watch::Receiver<()>), ResponseError> {
        self.wait_for(target, Demand::Grammar, |d| {
            Some((d.confirmed_snapshot.clone()?, d.confirmed.subscribe()))
        })
        .await
        .into_result()
    }

    #[requires(true)]
    #[ensures(true)]
    async fn projection(
        &self,
        target: &FeatureTarget,
        projection: Projection,
    ) -> Result<Arc<DocumentSnapshot>, ResponseError> {
        let (snapshot, mut job, mut invalidation) = self
            .wait_for(target, Demand::Grammar, |d| {
                let snapshot = d.confirmed_snapshot.as_ref()?;
                Some((
                    Arc::clone(snapshot),
                    d.display
                        .request(projection, snapshot, &self.worker_permits),
                    d.confirmed.subscribe(),
                ))
            })
            .await
            .into_result()?;
        tokio::select! {
            biased;
            _ = invalidation.changed() => Err(content_modified_response()),
            ready = job.wait_for(|ready| *ready) => {
                self.still_current(target)?;
                drop(ready.map_err(|_| analysis_failed_response())?);
                Ok(snapshot)
            }
        }
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    async fn diagnostics_for_current(&self, uri: &Url) -> DocumentWait<Arc<PublishedDiagnostics>> {
        let Some(target) = self.feature_target(uri) else {
            return DocumentWait::Stale;
        };
        self.diagnostics_for_target(&target).await
    }

    #[requires(true)]
    #[ensures(true)]
    async fn diagnostics_for_target(
        &self,
        target: &FeatureTarget,
    ) -> DocumentWait<Arc<PublishedDiagnostics>> {
        self.wait_for(target, Demand::Report, |d| {
            d.revision.latest_diagnostics.clone()
        })
        .await
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn diagnostic_result_id(epoch: u64, generation: u64, version: i32) -> String {
    format!("{epoch}:{generation}:{version}:confirmed")
}

impl ServerState {
    #[requires(true)]
    #[ensures(true)]
    fn new(client: ClientSocket) -> Self {
        Self {
            client,
            documents: DocumentStore::with_worker_permits(Arc::new(Semaphore::new(
                worker_permit_limit(),
            ))),
            position_encoding: ServerPositionEncoding::Utf16,
            pull_diagnostics: true,
            inlay_options: InlayOptions::default(),
            completion_grammar_time_limit: Some(COMPLETION_GRAMMAR_TIME_LIMIT),
            initialization_warnings: Vec::new(),
            diagnostics_publisher: no_diagnostics_publisher(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn initialize(
        &mut self,
        params: InitializeParams,
    ) -> std::result::Result<InitializeResult, ResponseError> {
        let position_encoding = negotiate_position_encoding(&params);
        let pull_diagnostics = supports_pull_diagnostics(&params);
        let inlay_initialization =
            initialization_inlay_options(params.initialization_options.as_ref())?;
        let inlay_initialization = inlay_initialization.into_data();
        self.position_encoding = position_encoding;
        self.pull_diagnostics = pull_diagnostics;
        self.inlay_options = inlay_initialization.options;
        self.completion_grammar_time_limit = inlay_initialization.completion_grammar_time_limit;
        self.initialization_warnings.clear();
        self.initialization_warnings
            .extend(inlay_initialization.deprecation_warning);
        self.documents.push_failures = (!pull_diagnostics).then(|| self.client.clone());
        self.diagnostics_publisher = if pull_diagnostics {
            no_diagnostics_publisher()
        } else {
            push_diagnostics_publisher(self.client.clone(), position_encoding)
        };

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                position_encoding: Some(lsp_position_encoding(position_encoding)),
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::INCREMENTAL),
                        ..TextDocumentSyncOptions::default()
                    },
                )),
                diagnostic_provider: Some(DiagnosticServerCapabilities::Options(
                    lsp_types::DiagnosticOptions {
                        identifier: Some(DIAGNOSTIC_IDENTIFIER.to_owned()),
                        inter_file_dependencies: false,
                        workspace_diagnostics: false,
                        work_done_progress_options: WorkDoneProgressOptions::default(),
                    },
                )),
                hover_provider: Some(true.into()),
                completion_provider: Some(CompletionOptions {
                    resolve_provider: Some(true),
                    // Lojban completion has no punctuation trigger. Identifier
                    // typing and explicit client invocation are sufficient.
                    trigger_characters: None,
                    ..CompletionOptions::default()
                }),
                semantic_tokens_provider: Some(
                    SemanticTokensOptions {
                        work_done_progress_options: WorkDoneProgressOptions::default(),
                        legend: semantic_tokens_legend(),
                        range: None,
                        full: Some(SemanticTokensFullOptions::Bool(true)),
                    }
                    .into(),
                ),
                inlay_hint_provider: Some(OneOf::Right(InlayHintServerCapabilities::Options(
                    InlayHintOptions {
                        work_done_progress_options: WorkDoneProgressOptions::default(),
                        resolve_provider: Some(false),
                    },
                ))),
                selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
                folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
                ..ServerCapabilities::default()
            },
            server_info: Some(ServerInfo {
                name: SERVER_NAME.to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn did_open(&mut self, params: lsp_types::DidOpenTextDocumentParams) {
        let document = params.text_document;
        self.documents.open(
            document.uri,
            document.text,
            document.version,
            Arc::clone(&self.diagnostics_publisher),
            PreparedDocumentAnalysis::prepare_indexed,
        );
    }

    #[requires(true)]
    #[ensures(self.initialization_warnings.is_empty())]
    fn initialized(&mut self) {
        for warning in self.initialization_warnings.drain(..) {
            let _ = self
                .client
                .notify::<notification::LogMessage>(LogMessageParams {
                    typ: MessageType::WARNING,
                    message: warning.to_owned(),
                });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn did_change(&mut self, params: lsp_types::DidChangeTextDocumentParams) {
        self.documents.change(
            &params.text_document.uri,
            params.text_document.version,
            params.content_changes,
            self.position_encoding,
            Arc::clone(&self.diagnostics_publisher),
            PreparedDocumentAnalysis::prepare_indexed,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn did_close(&mut self, params: lsp_types::DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        if self.pull_diagnostics {
            self.documents.close(&uri);
            return;
        }
        close_and_clear(&self.documents, &self.client, &uri);
    }
}

/// Remove the document and queue an empty diagnostic clear.
///
/// The clear uses the same socket as a push publication.
/// Both calls queue under the document-store lock.
#[requires(true)]
#[ensures(true)]
fn close_and_clear(store: &DocumentStore, client: &ClientSocket, uri: &Url) -> bool {
    let clear = PublishDiagnosticsParams::new(uri.clone(), Vec::new(), None);
    let client = client.clone();
    store.close_and_send(uri, move || {
        let _ = client.notify::<notification::PublishDiagnostics>(clear);
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn run() -> Result<()> {
    run_on_runtime(serve_stdio())
}

/// Run `serve` on a new current-thread runtime.
/// After `serve` returns, the runtime waits at most 100 ms for blocking work.
#[requires(true)]
#[ensures(true)]
fn run_on_runtime(serve: impl std::future::Future<Output = Result<()>>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("failed to create the LSP runtime")?;
    let result = runtime.block_on(serve);
    runtime.shutdown_timeout(Duration::from_millis(100));
    result
}

/// The LSP main loop with every handler and service layer.
/// The caller picks the transport.
#[requires(true)]
#[ensures(true)]
fn lsp_main_loop() -> async_lsp::MainLoop<
    impl async_lsp::LspService<Response = serde_json::Value, Error = ResponseError>,
> {
    let (server, _) = async_lsp::MainLoop::new_server(|client| {
        let mut router = Router::new(ServerState::new(client));
        router
            .request::<request::Initialize, _>(|state, params| {
                let result = state.initialize(params);
                async move { result }
            })
            .request::<request::Shutdown, _>(|_, ()| async move { Ok(()) })
            .request::<request::DocumentDiagnosticRequest, _>(|state, params| {
                let documents = state.documents.clone();
                let encoding = state.position_encoding;
                document_diagnostic(documents, encoding, params)
            })
            .request::<request::HoverRequest, _>(|state, params| {
                let documents = state.documents.clone();
                let encoding = state.position_encoding;
                let target = documents.feature_target(
                    &params.text_document_position_params.text_document.uri,
                );
                async move { document_hover(documents, target, encoding, params).await }
            })
            .request::<request::SelectionRangeRequest, _>(|state, params| {
                let documents = state.documents.clone();
                let encoding = state.position_encoding;
                let target = documents.feature_target(&params.text_document.uri);
                async move { document_selection_ranges(documents, target, encoding, params).await }
            })
            .request::<request::FoldingRangeRequest, _>(|state, params| {
                let documents = state.documents.clone();
                let target = documents.feature_target(&params.text_document.uri);
                async move { document_folding_ranges(documents, target, params).await }
            })
            .request::<request::Completion, _>(|state, params| {
                let documents = state.documents.clone();
                let encoding = state.position_encoding;
                let grammar_time_limit = state.completion_grammar_time_limit;
                let target =
                    documents.feature_target(&params.text_document_position.text_document.uri);
                async move {
                    document_completion(documents, target, encoding, params, grammar_time_limit)
                        .await
                }
            })
            .request::<request::ResolveCompletionItem, _>(|_, item| async move {
                Ok(resolve_completion_item(item))
            })
            .request::<request::SemanticTokensFullRequest, _>(|state, params| {
                let documents = state.documents.clone();
                let encoding = state.position_encoding;
                let target = documents.feature_target(&params.text_document.uri);
                async move { document_semantic_tokens(documents, target, encoding, params).await }
            })
            .request::<request::InlayHintRequest, _>(|state, params| {
                let documents = state.documents.clone();
                let encoding = state.position_encoding;
                let options = state.inlay_options.clone();
                let target = documents.feature_target(&params.text_document.uri);
                async move {
                    document_inlay_hints(documents, target, encoding, options, params).await
                }
            })
            .notification::<notification::Initialized>(|state, _| {
                state.initialized();
                ControlFlow::Continue(())
            })
            .notification::<notification::Exit>(|_, ()| ControlFlow::Continue(()))
            .notification::<notification::DidOpenTextDocument>(|state, params| {
                state.did_open(params);
                ControlFlow::Continue(())
            })
            .notification::<notification::DidChangeTextDocument>(|state, params| {
                state.did_change(params);
                ControlFlow::Continue(())
            })
            .notification::<notification::DidCloseTextDocument>(|state, params| {
                state.did_close(params);
                ControlFlow::Continue(())
            })
            // LSP requires servers to ignore notifications they do not handle
            // (editors freely send didSave, willSave, workspace notifications,
            // and extensions). async-lsp's default fallback instead breaks the
            // main loop, which kills the server the first time an editor saves
            // a file — so ignore unknown notifications explicitly. Unknown
            // *requests* keep async-lsp's default METHOD_NOT_FOUND response.
            .unhandled_notification(|_, _| ControlFlow::Continue(()));

        ServiceBuilder::new()
            .layer(LifecycleLayer::default())
            .layer(async_lsp::panic::CatchUnwindLayer::default())
            // Admission cancels a request and forwards poll_ready.
            // A worker permit covers one blocking job.
            .service(lsp_admission::request_admission(router))
    });
    server
}

/// Serve the LSP on the standard input and output of the process.
#[requires(true)]
#[ensures(true)]
async fn serve_stdio() -> Result<()> {
    let server = lsp_main_loop();

    // Editors wire server stdio through pipes, but also through socket pairs,
    // ptys, or even regular files; async-lsp's zero-copy PipeStdin/PipeStdout
    // fast path only accepts genuine pipes. Try it first on unix and fall back
    // to tokio's thread-backed stdio, which accepts any fd type, so the server
    // runs under every spawning strategy instead of dying at startup.
    #[cfg(unix)]
    {
        use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

        // Bind the lock attempt outside the dispatch match: a partially
        // successful pair must be fully dropped (restoring the original fd
        // flags) before the fallback path reads the same fds, and scrutinee
        // temporaries live for the whole match otherwise.
        let pipes = match (
            async_lsp::stdio::PipeStdin::lock_tokio(),
            async_lsp::stdio::PipeStdout::lock_tokio(),
        ) {
            (Ok(stdin), Ok(stdout)) => Some((stdin, stdout)),
            _ => None,
        };
        match pipes {
            Some((stdin, stdout)) => {
                server
                    .run_buffered(stdin, stdout)
                    .await
                    .context("LSP transport failed")?;
            }
            None => {
                server
                    .run_buffered(
                        tokio::io::stdin().compat(),
                        tokio::io::stdout().compat_write(),
                    )
                    .await
                    .context("LSP transport failed")?;
            }
        }
    }

    #[cfg(not(unix))]
    {
        use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

        server
            .run_buffered(
                tokio::io::stdin().compat(),
                tokio::io::stdout().compat_write(),
            )
            .await
            .context("LSP transport failed")?;
    }

    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn negotiate_position_encoding(params: &InitializeParams) -> ServerPositionEncoding {
    if params
        .capabilities
        .general
        .as_ref()
        .and_then(|general| general.position_encodings.as_ref())
        .is_some_and(|encodings| encodings.contains(&PositionEncodingKind::UTF8))
    {
        ServerPositionEncoding::Utf8
    } else {
        ServerPositionEncoding::Utf16
    }
}

#[requires(true)]
#[ensures(true)]
fn supports_pull_diagnostics(params: &InitializeParams) -> bool {
    params
        .capabilities
        .text_document
        .as_ref()
        .and_then(|text_document| text_document.diagnostic.as_ref())
        .is_some()
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| error.code == ErrorCode::INVALID_PARAMS))]
fn initialization_inlay_options(
    initialization_options: Option<&serde_json::Value>,
) -> std::result::Result<ParsedInlayInitialization, ResponseError> {
    let Some(initialization_options) = initialization_options else {
        return Ok(new!(ParsedInlayInitialization {
            options: InlayOptions::default(),
            completion_grammar_time_limit: Some(COMPLETION_GRAMMAR_TIME_LIMIT),
            deprecation_warning: None,
        }));
    };
    let parsed =
        serde_json::from_value::<ServerInitializationOptions>(initialization_options.clone())
            .map_err(|error| {
                ResponseError::new(
                    ErrorCode::INVALID_PARAMS,
                    format!("invalid jbotci initializationOptions: {error}"),
                )
            })?;
    let completion_grammar_time_limit = parsed
        .completion_grammar_time_limit_ms
        .map(Duration::from_millis);
    match (parsed.inlays, parsed.structure_inlays) {
        (Some(_), Some(_)) => Err(ResponseError::new(
            ErrorCode::INVALID_PARAMS,
            "invalid jbotci initializationOptions: inlays and deprecated structureInlays cannot both be set",
        )),
        (Some(inlays), None) => Ok(new!(ParsedInlayInitialization {
            options: inlays.into_options(),
            completion_grammar_time_limit: completion_grammar_time_limit,
            deprecation_warning: None,
        })),
        (None, Some(profile)) => Ok(new!(ParsedInlayInitialization {
            options: InlayOptions {
                structure_brackets: StructureBracketInlayOptions {
                    enabled: true,
                    profile,
                },
                word_boundaries: false,
                rafsi_boundaries: false,
            },
            completion_grammar_time_limit: completion_grammar_time_limit,
            deprecation_warning: Some(LEGACY_STRUCTURE_INLAYS_WARNING),
        })),
        (None, None) => Ok(new!(ParsedInlayInitialization {
            options: InlayOptions::default(),
            completion_grammar_time_limit: completion_grammar_time_limit,
            deprecation_warning: None,
        })),
    }
}

#[requires(true)]
#[ensures(true)]
fn lsp_position_encoding(encoding: ServerPositionEncoding) -> PositionEncodingKind {
    match encoding {
        ServerPositionEncoding::Utf8 => PositionEncodingKind::UTF8,
        ServerPositionEncoding::Utf16 => PositionEncodingKind::UTF16,
    }
}

#[requires(true)]
#[ensures(ret.token_types.len() == SemanticTokenKind::ALL.len())]
#[ensures(ret.token_modifiers.is_empty())]
fn semantic_tokens_legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: SemanticTokenKind::ALL
            .iter()
            .map(|kind| lsp_types::SemanticTokenType::new(kind.lsp_name()))
            .collect(),
        // M1 intentionally leaves modifiers empty. Erased-word and elidable-
        // terminator modifiers belong to a later tree-aware milestone.
        token_modifiers: Vec::new(),
    }
}

#[requires(true)]
#[ensures(true)]
fn no_diagnostics_publisher() -> DiagnosticsPublisher {
    Arc::new(|_publication| {})
}

#[requires(true)]
#[ensures(true)]
fn push_diagnostics_publisher(
    client: ClientSocket,
    encoding: ServerPositionEncoding,
) -> DiagnosticsPublisher {
    Arc::new(move |publication| {
        let diagnostics =
            diagnostic_snapshot_to_lsp(publication.snapshot(), publication.uri(), encoding);
        let params = PublishDiagnosticsParams::new(
            publication.uri().clone(),
            diagnostics,
            Some(publication.version()),
        );
        let client = client.clone();
        publication.emit(move || {
            // `notify` serializes this built message and queues it.
            // `PublishDiagnosticsParams` has no extra data field.
            // The call does not wait.
            let _ = client.notify::<notification::PublishDiagnostics>(params);
        });
    })
}

#[requires(true)]
#[ensures(true)]
fn apply_content_changes(
    previous: &LineIndex,
    changes: Vec<TextDocumentContentChangeEvent>,
    encoding: ServerPositionEncoding,
) -> Option<LineIndex> {
    let encoding = encoding.to_position_encoding();
    let mut index = previous.clone();
    for change in changes {
        let mut text = index.text().to_owned();
        if let Some(range) = change.range {
            let start = index.byte_offset_for_position(
                Position::new(range.start.line as usize, range.start.character as usize),
                encoding,
            );
            let end = index.byte_offset_for_position(
                Position::new(range.end.line as usize, range.end.character as usize),
                encoding,
            );
            if end < start {
                return None;
            }
            text.replace_range(start..end, &change.text);
        } else {
            text = change.text;
        }
        index = LineIndex::new(Arc::from(text));
    }
    Some(index)
}

#[requires(true)]
#[ensures(ret.code == ErrorCode::INTERNAL_ERROR)]
#[ensures(ret.message == ANALYSIS_FAILED_MESSAGE)]
fn analysis_failed_response() -> ResponseError {
    ResponseError::new(ErrorCode::INTERNAL_ERROR, ANALYSIS_FAILED_MESSAGE)
}

#[requires(true)]
#[ensures(ret.code == ErrorCode::CONTENT_MODIFIED)]
#[ensures(ret.message == CONTENT_MODIFIED_MESSAGE)]
fn content_modified_response() -> ResponseError {
    ResponseError::new(ErrorCode::CONTENT_MODIFIED, CONTENT_MODIFIED_MESSAGE)
}

/// Read the bound revision again before a handler returns.
///
/// The check uses the same order as the wait.
/// Pending is not a confirmed tree, so it is content modified.
#[requires(true)]
#[ensures(true)]
fn revision_still_ready(
    documents: &DocumentStore,
    target: &FeatureTarget,
) -> Result<(), ResponseError> {
    match documents.classify_bound(target) {
        DocumentWait::Ready(()) => Ok(()),
        DocumentWait::Failed => Err(analysis_failed_response()),
        DocumentWait::Stale => Err(content_modified_response()),
    }
}

#[requires(true)]
#[ensures(true)]
async fn document_hover(
    documents: DocumentStore,
    target: Option<FeatureTarget>,
    encoding: ServerPositionEncoding,
    params: lsp_types::HoverParams,
) -> Result<Option<lsp_types::Hover>, ResponseError> {
    let Some(target) = target else {
        return Ok(None);
    };
    let encoding = encoding.to_position_encoding();
    let position = params.text_document_position_params.position;
    let snapshot = documents.words(&target).await?;
    let char_offset = snapshot.line_index.char_offset_for_position(
        Position::new(position.line as usize, position.character as usize),
        encoding,
    );
    let Some(hover) = snapshot.hover(char_offset) else {
        documents.still_current(&target)?;
        return Ok(None);
    };
    let hover = hover.into_data();
    let range = snapshot
        .line_index
        .positions_for_span(&hover.span, encoding);
    documents.still_current(&target)?;
    Ok(Some(lsp_types::Hover {
        contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
            kind: lsp_types::MarkupKind::Markdown,
            value: hover.markdown,
        }),
        range: Some(lsp_range(range)),
    }))
}

#[requires(true)]
#[ensures(ret.as_ref().ok().is_none_or(|ranges| ranges.as_ref().is_none_or(|ranges| ranges.len() == params.positions.len())))]
#[ensures(ret.as_ref().err().is_none_or(|error| error.code == ErrorCode::INTERNAL_ERROR || error.code == ErrorCode::CONTENT_MODIFIED))]
async fn document_selection_ranges(
    documents: DocumentStore,
    target: Option<FeatureTarget>,
    encoding: ServerPositionEncoding,
    params: lsp_types::SelectionRangeParams,
) -> Result<Option<Vec<lsp_types::SelectionRange>>, ResponseError> {
    let Some(target) = target else {
        return Ok(None);
    };
    let snapshot = documents.projection(&target, Projection::Regions).await?;
    let offsets = params
        .positions
        .iter()
        .map(|position| {
            snapshot.line_index.char_offset_for_position(
                Position::new(position.line as usize, position.character as usize),
                encoding.to_position_encoding(),
            )
        })
        .collect::<Vec<_>>();
    let ranges = snapshot
        .selection_ranges(&offsets)
        .into_iter()
        .map(|chain| selection_range_to_lsp(&snapshot, encoding, chain))
        .collect();
    revision_still_ready(&documents, &target)?;
    Ok(Some(ranges))
}

#[requires(true)]
#[ensures(true)]
fn selection_range_to_lsp(
    snapshot: &DocumentSnapshot,
    encoding: ServerPositionEncoding,
    chain: SelectionRangeChain,
) -> lsp_types::SelectionRange {
    let encoding = encoding.to_position_encoding();
    chain
        .spans
        .iter()
        .rev()
        .fold(None, |parent, span| {
            Some(Box::new(lsp_types::SelectionRange {
                range: lsp_range(snapshot.line_index.positions_for_span(&span, encoding)),
                parent,
            }))
        })
        .map(|range| *range)
        .expect("selection chain invariants guarantee a document range")
}

#[requires(true)]
#[ensures(ret.as_ref().ok().is_none_or(|ranges| ranges.as_ref().is_none_or(|ranges| ranges.iter().all(|range| range.start_line < range.end_line))))]
#[ensures(ret.as_ref().err().is_none_or(|error| error.code == ErrorCode::INTERNAL_ERROR || error.code == ErrorCode::CONTENT_MODIFIED))]
async fn document_folding_ranges(
    documents: DocumentStore,
    target: Option<FeatureTarget>,
    _params: lsp_types::FoldingRangeParams,
) -> Result<Option<Vec<lsp_types::FoldingRange>>, ResponseError> {
    let Some(target) = target else {
        return Ok(None);
    };
    let snapshot = documents.projection(&target, Projection::Regions).await?;
    let ranges = snapshot
        .folding_ranges()
        .into_iter()
        .map(|range| lsp_types::FoldingRange {
            start_line: range.start_line as u32,
            start_character: None,
            end_line: range.end_line as u32,
            end_character: None,
            kind: None,
            collapsed_text: None,
        })
        .collect();
    revision_still_ready(&documents, &target)?;
    Ok(Some(ranges))
}

#[requires(true)]
#[ensures(true)]
async fn document_completion(
    documents: DocumentStore,
    target: Option<FeatureTarget>,
    encoding: ServerPositionEncoding,
    params: lsp_types::CompletionParams,
    grammar_time_limit: Option<Duration>,
) -> Result<Option<CompletionResponse>, ResponseError> {
    let trace_id = lsp_admission::COMPLETION_TRACE_ID
        .try_with(Clone::clone)
        .ok();
    if let Some(id) = &trace_id {
        eprintln!(
            "LSP completion {}",
            json!({
                "id": id, "uri": params.text_document_position.text_document.uri,
                "position": params.text_document_position.position,
                "target": target.as_ref().map(|key| json!({
                    "epoch": key.identity.epoch, "generation": key.identity.generation,
                    "version": key.version
                }))
            })
        );
    }
    let Some(target) = target else {
        return Ok(None);
    };
    let (snapshot, mut invalidation) = documents.ready_for_completion(&target).await?;
    let position = params.text_document_position.position;
    let char_offset = snapshot.line_index.char_offset_for_position(
        Position::new(position.line as usize, position.character as usize),
        encoding.to_position_encoding(),
    );
    let cancellation = CompletionCancellationToken::new();
    let cancel_on_drop = CompletionCancellationGuard {
        cancellation: cancellation.clone(),
    };
    let worker_permits = Arc::clone(&documents.worker_permits);
    let permit = loop {
        tokio::select! {
            biased;
            changed = invalidation.changed() => {
                if changed.is_err() {
                    drop(cancel_on_drop);
                    return Err(content_modified_response());
                }
                match documents.classify_bound(&target) {
                    DocumentWait::Ready(()) => {}
                    DocumentWait::Failed => {
                        drop(cancel_on_drop);
                        return Err(analysis_failed_response());
                    }
                    DocumentWait::Stale => {
                        drop(cancel_on_drop);
                        return Err(content_modified_response());
                    }
                }
            }
            permit = Arc::clone(&worker_permits).acquire_owned() => {
                break permit.expect("LSP worker semaphore stays open");
            }
        }
    };
    // Take the hook on this thread. The blocking pool has its own thread local.
    #[cfg(test)]
    let completion_hook = tests::COMPLETION_JOB_HOOK.take();
    let cancellation_for_job = cancellation.clone();
    let worker_trace_id = trace_id.clone();
    let mut job = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        #[cfg(test)]
        if let Some(hook) = completion_hook {
            hook();
        }
        let result = snapshot.completions_with_grammar_time_limit_and_cancellation(
            char_offset,
            grammar_time_limit,
            &cancellation_for_job,
        );
        if let Some(id) = worker_trace_id {
            let stop = match result.as_data() {
                data!(CompletionResult::Complete { .. }) => None,
                data!(CompletionResult::Incomplete { reason, .. }) => Some(format!("{reason:?}")),
            };
            eprintln!("LSP completion {}", json!({"id": id, "grammarStop": stop}));
        }
        if cancellation_for_job.is_cancelled() {
            return None;
        }
        Some(completion_result_to_lsp(&snapshot, encoding, result))
    });
    loop {
        tokio::select! {
            biased;
            changed = invalidation.changed() => {
                if changed.is_err() {
                    drop(cancel_on_drop);
                    drop(job);
                    return Err(content_modified_response());
                }
                match documents.classify_bound(&target) {
                    DocumentWait::Ready(()) => {}
                    DocumentWait::Failed => {
                        drop(cancel_on_drop);
                        drop(job);
                        return Err(analysis_failed_response());
                    }
                    DocumentWait::Stale => {
                        drop(cancel_on_drop);
                        drop(job);
                        return Err(content_modified_response());
                    }
                }
            }
            finished = &mut job => {
                if let Some(id) = trace_id {
                    let outcome = match &finished {
                        Ok(Some(_)) => "completed",
                        Ok(None) => "interrupted",
                        Err(error) if error.is_panic() => "panic",
                        Err(_) => "cancelled",
                    };
                    eprintln!("LSP completion {}", json!({"id": id, "join": outcome}));
                }
                drop(cancel_on_drop);
                revision_still_ready(&documents, &target)?;
                return finished.map_err(|_| {
                    ResponseError::new(ErrorCode::INTERNAL_ERROR, "completion worker failed")
                });
            }
        }
    }
}

#[requires(true)]
#[ensures(matches!(ret, CompletionResponse::List(_)))]
fn completion_result_to_lsp(
    snapshot: &DocumentSnapshot,
    encoding: ServerPositionEncoding,
    result: CompletionResult,
) -> CompletionResponse {
    let (items, is_incomplete) = match result.into_data() {
        data!(CompletionResult::Complete { items }) => (items, false),
        data!(CompletionResult::Incomplete { items, reason: _ }) => (items, true),
    };
    CompletionResponse::List(lsp_types::CompletionList {
        is_incomplete,
        items: items
            .into_iter()
            .map(|item| completion_to_lsp(snapshot, encoding, item))
            .collect(),
    })
}

#[requires(true)]
#[ensures(ret.documentation.is_none())]
fn completion_to_lsp(
    snapshot: &DocumentSnapshot,
    encoding: ServerPositionEncoding,
    item: JbotciCompletion,
) -> lsp_types::CompletionItem {
    let encoding = encoding.to_position_encoding();
    let item = item.into_data();
    let range = snapshot
        .line_index
        .positions_for_span(&item.replacement_span, encoding);
    let label = item.label;
    lsp_types::CompletionItem {
        label: label.clone(),
        label_details: item
            .short_gloss
            .map(|description| CompletionItemLabelDetails {
                detail: None,
                description: Some(description),
            }),
        kind: Some(completion_item_kind(item.kind)),
        detail: Some(
            if matches!(
                item.provenance.as_data(),
                data!(jbotci_ide::CompletionProvenance::GrammarUnavailable)
            ) {
                "morphology only: grammar completion did not finish".to_owned()
            } else {
                completion_reason_detail(&item.reason)
            },
        ),
        // With an empty prefix the client renders these two blocks exactly.
        // With typed text, VS Code's fuzzy score can dominate sortText and
        // interleave them; that is accepted client behavior.
        sort_text: Some(format!("{}·{label}", u8::from(!item.document_local))),
        filter_text: Some(label.clone()),
        preselect: item.preselect.then_some(true),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
            range: lsp_range(range),
            // Pause periods are pronunciation/rendering concerns. Completion
            // inserts the morphology word and any separator required by its
            // cursor interpretation.
            new_text: item.replacement_text,
        })),
        data: Some(json!({ (COMPLETION_DATA_WORD): item.documentation.word() })),
        ..lsp_types::CompletionItem::default()
    }
}

#[requires(true)]
#[ensures(true)]
fn resolve_completion_item(mut item: lsp_types::CompletionItem) -> lsp_types::CompletionItem {
    let Some(word) = item
        .data
        .as_ref()
        .and_then(|data| data.get(COMPLETION_DATA_WORD))
        .and_then(serde_json::Value::as_str)
        .filter(|word| !word.is_empty())
    else {
        return item;
    };
    let handle = CompletionDocumentationHandle::new(word.to_owned());
    item.documentation = Some(Documentation::MarkupContent(lsp_types::MarkupContent {
        kind: lsp_types::MarkupKind::Markdown,
        value: completion_documentation_markdown(&handle),
    }));
    item
}

#[requires(true)]
#[ensures(true)]
fn completion_item_kind(kind: CompletionKind) -> CompletionItemKind {
    match kind {
        CompletionKind::Brivla => CompletionItemKind::FUNCTION,
        CompletionKind::ProSumti => CompletionItemKind::VARIABLE,
        CompletionKind::LetterWord | CompletionKind::Cmavo => CompletionItemKind::KEYWORD,
        CompletionKind::Cmevla => CompletionItemKind::VALUE,
        CompletionKind::Terminator => CompletionItemKind::OPERATOR,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn completion_reason_detail(reason: &SyntaxExpectationReason) -> String {
    match reason.as_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { construct }) => {
            format!("continues {construct}")
        }
        data!(SyntaxExpectationReason::StartNested { construct }) => {
            format!("starts {construct}")
        }
        data!(SyntaxExpectationReason::EndThenStart { starts, ends }) if ends.is_empty() => {
            format!("starts {starts}")
        }
        data!(SyntaxExpectationReason::EndThenStart { starts, ends }) => {
            format!("ends {}; starts {starts}", ends.join(", "))
        }
    }
}

#[requires(true)]
#[ensures(true)]
async fn document_semantic_tokens(
    documents: DocumentStore,
    target: Option<FeatureTarget>,
    encoding: ServerPositionEncoding,
    _params: lsp_types::SemanticTokensParams,
) -> Result<Option<lsp_types::SemanticTokensResult>, ResponseError> {
    let Some(target) = target else {
        return Ok(None);
    };
    let snapshot = documents.words(&target).await?;
    let tokens = lsp_types::SemanticTokensResult::Tokens(lsp_types::SemanticTokens {
        result_id: None,
        data: snapshot_semantic_tokens(&snapshot, encoding),
    });
    documents.still_current(&target)?;
    Ok(Some(tokens))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| error.code == ErrorCode::INVALID_PARAMS || error.code == ErrorCode::INTERNAL_ERROR || error.code == ErrorCode::CONTENT_MODIFIED))]
async fn document_inlay_hints(
    documents: DocumentStore,
    target: Option<FeatureTarget>,
    encoding: ServerPositionEncoding,
    options: InlayOptions,
    params: lsp_types::InlayHintParams,
) -> std::result::Result<Option<Vec<InlayHint>>, ResponseError> {
    let encoding = encoding.to_position_encoding();
    let start = Position::new(
        params.range.start.line as usize,
        params.range.start.character as usize,
    );
    let end = Position::new(
        params.range.end.line as usize,
        params.range.end.character as usize,
    );
    if end < start {
        return Err(ResponseError::new(
            ErrorCode::INVALID_PARAMS,
            "textDocument/inlayHint range end precedes its start",
        ));
    }
    let Some(target) = target else {
        return Ok(None);
    };
    let requested_positions = PositionRange::new(start, end);
    let words = documents.words(&target).await?;
    let requested_span = words
        .line_index
        .span_for_positions(&requested_positions, encoding, None);
    let inlays = if options.structure_brackets.enabled {
        documents
            .projection(&target, Projection::Brackets)
            .await?
            .inlays(&options, &requested_span)
    } else {
        words.word_inlays(&options, &requested_span)
    };
    let inlays = inlays
        .into_iter()
        .map(|inlay| {
            let inlay = inlay.into_data();
            let position = words
                .line_index
                .positions_for_span(&inlay.anchor, encoding)
                .start;
            InlayHint {
                position: lsp_types::Position::new(position.line as u32, position.column as u32),
                label: InlayHintLabel::String(inlay.label),
                kind: None,
                text_edits: None,
                tooltip: None,
                padding_left: None,
                padding_right: None,
                data: None,
            }
        })
        .collect();
    documents.still_current(&target)?;
    Ok(Some(inlays))
}

#[requires(true)]
#[ensures(true)]
fn snapshot_semantic_tokens(
    snapshot: &WordSnapshot,
    encoding: ServerPositionEncoding,
) -> Vec<lsp_types::SemanticToken> {
    let encoding = encoding.to_position_encoding();
    let mut result = Vec::new();
    let mut previous = None;
    for token in snapshot.semantic_tokens() {
        let positions = snapshot
            .line_index
            .positions_for_span(&token.span, encoding);
        for line in positions.start.line..=positions.end.line {
            let start = if line == positions.start.line {
                positions.start
            } else {
                Position::new(line, 0)
            };
            let end = if line == positions.end.line {
                positions.end
            } else {
                let offsets = snapshot
                    .line_index
                    .offsets_for_position(Position::new(line, MAX_POSITION_VALUE), encoding);
                snapshot
                    .line_index
                    .position_for_byte(offsets.byte, encoding)
            };
            if start.column < end.column {
                push_lsp_semantic_token(&mut result, &mut previous, start, end, token.kind);
            }
        }
    }
    result
}

#[requires(start.line == end.line && start.column < end.column)]
#[ensures(tokens.len() == old(tokens.len()) + 1)]
fn push_lsp_semantic_token(
    tokens: &mut Vec<lsp_types::SemanticToken>,
    previous: &mut Option<Position>,
    start: Position,
    end: Position,
    kind: SemanticTokenKind,
) {
    let (delta_line, delta_start) = previous.map_or((start.line, start.column), |previous| {
        let delta_line = start
            .line
            .checked_sub(previous.line)
            .expect("semantic tokens are ordered by source position");
        let delta_start = if delta_line == 0 {
            start
                .column
                .checked_sub(previous.column)
                .expect("same-line semantic tokens are ordered by source position")
        } else {
            start.column
        };
        (delta_line, delta_start)
    });
    tokens.push(lsp_types::SemanticToken {
        delta_line: delta_line as u32,
        delta_start: delta_start as u32,
        length: (end.column - start.column) as u32,
        token_type: kind.legend_index(),
        token_modifiers_bitset: 0,
    });
    *previous = Some(start);
}

#[requires(true)]
#[ensures(true)]
fn document_diagnostic(
    documents: DocumentStore,
    encoding: ServerPositionEncoding,
    params: DocumentDiagnosticParams,
) -> impl std::future::Future<Output = Result<DocumentDiagnosticReportResult, ResponseError>> {
    let target = documents.feature_target(&params.text_document.uri);
    async move {
        let Some(target) = target else {
            return Ok(full_diagnostic_report(None, Vec::new()));
        };
        let uri = params.text_document.uri;
        let publication = match documents.diagnostics_for_target(&target).await {
            DocumentWait::Stale => return Err(content_modified_response()),
            DocumentWait::Failed => return Err(analysis_failed_response()),
            DocumentWait::Ready(publication) => publication,
        };
        let result_id = publication.result_id.clone();
        let report = if params.previous_result_id.as_deref() == Some(result_id.as_str()) {
            DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Unchanged(
                RelatedUnchangedDocumentDiagnosticReport {
                    related_documents: None,
                    unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport {
                        result_id,
                    },
                },
            ))
        } else {
            full_diagnostic_report(
                Some(result_id),
                diagnostic_snapshot_to_lsp(&publication.snapshot, &uri, encoding),
            )
        };
        if documents.feature_target(&uri).as_ref() != Some(&target) {
            return Err(content_modified_response());
        }
        Ok(report)
    }
}

#[requires(true)]
#[ensures(true)]
fn full_diagnostic_report(
    result_id: Option<String>,
    diagnostics: Vec<lsp_types::Diagnostic>,
) -> DocumentDiagnosticReportResult {
    DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Full(
        RelatedFullDocumentDiagnosticReport {
            related_documents: None,
            full_document_diagnostic_report: FullDocumentDiagnosticReport {
                result_id,
                items: diagnostics,
            },
        },
    ))
}

#[requires(true)]
#[ensures(ret.len() == snapshot.diagnostics.len())]
fn diagnostic_snapshot_to_lsp(
    snapshot: &DiagnosticSnapshot,
    uri: &Url,
    encoding: ServerPositionEncoding,
) -> Vec<lsp_types::Diagnostic> {
    let encoding = encoding.to_position_encoding();
    snapshot
        .diagnostics(encoding)
        .map(|diagnostic| diagnostic_to_lsp(diagnostic.diagnostic, diagnostic.labels(), uri))
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn diagnostic_to_lsp<'snapshot>(
    diagnostic: &'snapshot JbotciDiagnostic,
    labels: impl ExactSizeIterator<Item = jbotci_ide::ResolvedLabel<'snapshot>>,
    uri: &Url,
) -> lsp_types::Diagnostic {
    let labels = labels.collect::<Vec<_>>();
    let primary = labels
        .iter()
        .find(|resolved| resolved.label.primary)
        .expect("jbotci diagnostic invariants require a primary label");
    let related_information = labels
        .iter()
        .filter(|resolved| !resolved.label.primary)
        .map(|resolved| DiagnosticRelatedInformation {
            location: Location {
                uri: uri.clone(),
                range: lsp_range(resolved.positions),
            },
            message: resolved.label.message.clone(),
        })
        .collect::<Vec<_>>();

    lsp_types::Diagnostic {
        range: lsp_range(primary.positions),
        severity: Some(match diagnostic.severity {
            JbotciSeverity::Error => lsp_types::DiagnosticSeverity::ERROR,
            JbotciSeverity::Warning => lsp_types::DiagnosticSeverity::WARNING,
            JbotciSeverity::Advice => lsp_types::DiagnosticSeverity::HINT,
        }),
        code: Some(NumberOrString::String(diagnostic.code.clone())),
        code_description: None,
        source: Some(match diagnostic.phase {
            DiagnosticPhase::Morphology => "jbotci/morphology".to_owned(),
            DiagnosticPhase::Syntax => "jbotci/syntax".to_owned(),
            DiagnosticPhase::SemanticProjection => "jbotci/semantic-projection".to_owned(),
        }),
        message: plain_diagnostic_message(diagnostic),
        related_information: (!related_information.is_empty()).then_some(related_information),
        tags: None,
        data: None,
    }
}

/// Plain-text diagnostic rendering seam. The hover work can replace this with shared Markdown.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn plain_diagnostic_message(diagnostic: &JbotciDiagnostic) -> String {
    let mut message = diagnostic.message.clone();
    for note in &diagnostic.notes {
        message.push('\n');
        message.push_str(note);
    }
    for note in &diagnostic.styled_notes {
        message.push('\n');
        message.push_str(&diagnostic_text_segments_text(&note.segments));
    }
    message
}

#[requires(true)]
#[ensures(ret.start <= ret.end)]
fn lsp_range(range: jbotci_ide::PositionRange) -> Range {
    Range {
        start: lsp_types::Position::new(range.start.line as u32, range.start.column as u32),
        end: lsp_types::Position::new(range.end.line as u32, range.end.column as u32),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering as AtomicOrdering;

    use super::*;
    use tokio::sync::mpsc;

    pub(super) const SHUTDOWN_CONFIRMATION_VERSION: i32 = 2;
    /// The confirmation job of one analysis.
    /// It returns `Interrupted` when the generation flag stops it.
    type ConfirmationJob = Box<dyn FnOnce() -> Result<DocumentSnapshot, Interrupted> + Send>;
    /// A hook that runs the confirmation job on the worker thread.
    /// The hook can hold the worker before and after the job.
    type ConfirmationHook =
        Box<dyn FnOnce(ConfirmationJob) -> Result<DocumentSnapshot, Interrupted> + Send>;

    /// A test blocks inside the completion worker after the permit is taken.
    pub(super) type CompletionJobHook = Box<dyn FnOnce() + Send>;

    thread_local! {
        /// Confirmation hooks apply only to this document version.
        ///
        /// The default is the shutdown test version, so that test is unchanged.
        pub(super) static GRAMMAR_STARTS: std::cell::RefCell<Option<mpsc::UnboundedSender<tokio::time::Instant>>> = const { std::cell::RefCell::new(None) };
        pub(super) static DEBOUNCE_STARTED: std::cell::Cell<Option<std::sync::mpsc::Sender<()>>> = const { std::cell::Cell::new(None) };
        pub(super) static CONFIRMATION_HOOK_VERSION: std::cell::Cell<i32> =
            const { std::cell::Cell::new(SHUTDOWN_CONFIRMATION_VERSION) };
        pub(super) static CONFIRMATION_HOOK: std::cell::Cell<Option<ConfirmationHook>> =
            const { std::cell::Cell::new(None) };
        pub(super) static DISPLAY_HOOK: std::cell::Cell<Option<CompletionJobHook>> = const { std::cell::Cell::new(None) };
        pub(super) static COMPLETION_JOB_HOOK: std::cell::Cell<Option<CompletionJobHook>> =
            const { std::cell::Cell::new(None) };
    }

    /// Put the confirmation-hook version back when a test ends.
    #[invariant(true)]
    struct ConfirmationVersionGuard;

    impl Drop for ConfirmationVersionGuard {
        #[requires(true)]
        #[ensures(true)]
        fn drop(&mut self) {
            CONFIRMATION_HOOK_VERSION.set(SHUTDOWN_CONFIRMATION_VERSION);
            GRAMMAR_STARTS.take();
            DEBOUNCE_STARTED.take();
            CONFIRMATION_HOOK.take();
            DISPLAY_HOOK.take();
            COMPLETION_JOB_HOOK.take();
        }
    }

    /// Serve the LSP on an in-memory test transport.
    #[requires(true)]
    #[ensures(true)]
    async fn serve_transport(transport: tokio::io::DuplexStream) -> Result<()> {
        use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
        let (input, output) = tokio::io::split(transport);
        lsp_main_loop()
            .run_buffered(input.compat(), output.compat_write())
            .await
            .context("LSP test transport failed")
    }

    #[requires(message.is_object())]
    #[ensures(true)]
    async fn write_lsp_json(
        writer: &mut (impl tokio::io::AsyncWrite + Unpin),
        message: serde_json::Value,
    ) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;

        let body = serde_json::to_vec(&message)?;
        writer
            .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
            .await?;
        writer.write_all(&body).await?;
        writer.flush().await
    }

    #[requires(true)]
    #[ensures(true)]
    async fn shutdown_confirmation_client(
        client: &mut tokio::io::DuplexStream,
        running: tokio::sync::oneshot::Receiver<()>,
    ) -> Result<()> {
        const URI: &str = "file:///confirmation-shutdown.jbo";
        let (input, mut output) = tokio::io::split(client);
        let mut input = tokio::io::BufReader::new(input);

        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"capabilities": {"textDocument": {"diagnostic": {}}}}
            }),
        )
        .await?;
        let reply = read_lsp_json(&mut input)
            .await
            .context("initialize reply")?;
        assert_eq!(reply["id"], 1);
        assert!(reply["result"].is_object());
        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "method": "initialized", "params": {}
            }),
        )
        .await?;

        let old_text = "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do";
        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "method": "textDocument/didOpen",
                "params": {"textDocument": {
                    "uri": URI, "languageId": "lojban", "version": 1, "text": old_text
                }}
            }),
        )
        .await?;
        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "textDocument/diagnostic",
                "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
            }),
        )
        .await?;
        let reply = read_lsp_json(&mut input)
            .await
            .context("initial diagnostics")?;
        assert_eq!(reply["id"], 2);
        assert!(
            reply["result"]["resultId"]
                .as_str()
                .is_some_and(|id| id.ends_with(":1:confirmed"))
        );

        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "method": "textDocument/didChange",
                "params": {"textDocument": {"uri": URI, "version": SHUTDOWN_CONFIRMATION_VERSION},
                "contentChanges": [{
                    "text": old_text.replacen("do cadzu", "do cadzu le zarci", 1)
                }]}
            }),
        )
        .await?;
        running.await.context("confirmation worker starts")?;

        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null
            }),
        )
        .await?;
        let reply = read_lsp_json(&mut input).await.context("shutdown reply")?;
        assert_eq!(reply, json!({"jsonrpc": "2.0", "id": 4, "result": null}));
        write_lsp_json(
            &mut output,
            json!({
                "jsonrpc": "2.0", "method": "exit", "params": null
            }),
        )
        .await?;
        Ok(())
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn shutdown_is_orderly_during_background_confirmation() {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let (started, running) = tokio::sync::oneshot::channel();
        // Dropping the sender releases the worker if the protocol test fails.
        let (release, hold) = std::sync::mpsc::channel();
        CONFIRMATION_HOOK.set(Some(Box::new(move |confirm: ConfirmationJob| {
            let _ = started.send(());
            let _ = hold.recv();
            confirm()
        })));
        let protocol = async {
            tokio::try_join!(
                serve_transport(server),
                shutdown_confirmation_client(&mut client, running)
            )
        };
        tokio::time::timeout(Duration::from_secs(30), protocol)
            .await
            .expect("the LSP test protocol finishes before the deadline")
            .expect("the server responds and exits while confirmation is held");
        release
            .send(())
            .expect("release the running confirmation worker");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn runtime_shutdown_returns_while_confirmation_is_held() {
        let client_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create the LSP client runtime");
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let (started, running) = tokio::sync::oneshot::channel();
        let (returned, stopped) = tokio::sync::oneshot::channel();
        let (release, hold) = std::sync::mpsc::channel::<()>();
        // The hook sends after the confirmation job returns.
        // A panic in the job drops the sender instead.
        let (finished, worker) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let server = scope.spawn(move || {
                CONFIRMATION_HOOK.set(Some(Box::new(move |confirm: ConfirmationJob| {
                    let _ = started.send(());
                    let _ = hold.recv();
                    let snapshot = confirm();
                    let _ = finished.send(snapshot.is_ok());
                    snapshot
                })));
                let result = run_on_runtime(serve_transport(server));
                let _ = returned.send(());
                result
            });

            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                client_runtime.block_on(async {
                    tokio::time::timeout(Duration::from_secs(30), async {
                        shutdown_confirmation_client(&mut client, running).await?;
                        stopped.await.context("LSP runtime returns")?;
                        Ok::<_, anyhow::Error>(())
                    })
                    .await
                    .context("the LSP runtime did not stop while confirmation was held")?
                })
            }));

            // Release and wait for the worker before reporting any protocol failure or panic.
            // The 60-second limit only stops a hang.
            drop(release);
            drop(client);
            let server_result = server.join();
            let worker_result = worker.recv_timeout(Duration::from_secs(60));
            match outcome {
                Ok(result) => result.expect("LSP exits before the confirmation worker is released"),
                Err(panic) => std::panic::resume_unwind(panic),
            }
            server_result
                .expect("the LSP server thread does not panic")
                .expect("run the LSP server");
            let confirmed = worker_result.expect("the confirmation worker completes after release");
            assert!(
                confirmed,
                "the shutdown does not cancel the open document's confirmation"
            );
        });
    }

    impl DocumentStore {
        #[requires(true)]
        #[ensures(true)]
        fn new() -> Self {
            Self::with_worker_permits(Arc::new(Semaphore::new(worker_permit_limit())))
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn document_state_with_snapshot(
        version: i32,
        snapshot: Option<Arc<DocumentSnapshot>>,
    ) -> Result<DocumentState, DocumentStateInvariantError> {
        let (confirmed, _) = watch::channel(());
        let (preparation, _) = watch::channel(());
        bityzba::try_new!(DocumentState {
            words: None,
            display: DisplayJobs::default(),
            text_index: LineIndex::new(Arc::from("coi")),
            revision: new!(DocumentRevision {
                identity: new!(AnalysisIdentity {
                    epoch: 1,
                    generation: 1,
                }),
                version,
                latest_diagnostics: None,
            }),
            confirmed_snapshot: snapshot,
            confirmed,
            preparation,
            demand: Arc::new(Notify::new()),
            phase: AnalysisPhase::Preparing,
            pending_analysis: None,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn document_state_rejects_a_tree_from_another_version() {
        let lagging = Arc::new(DocumentSnapshot::new("coi".to_owned(), 1));
        let current = Arc::new(DocumentSnapshot::new("coi".to_owned(), 2));
        let future = Arc::new(DocumentSnapshot::new("coi".to_owned(), 3));

        assert!(document_state_with_snapshot(2, Some(lagging)).is_err());
        let same = document_state_with_snapshot(2, Some(current))
            .expect("a confirmed tree at the revision version is valid");
        assert_eq!(
            same.confirmed_snapshot
                .as_ref()
                .expect("current tree")
                .version,
            2
        );
        let absent = document_state_with_snapshot(2, None).expect("no confirmed tree is valid");
        assert!(absent.confirmed_snapshot.is_none());
        assert!(
            document_state_with_snapshot(2, Some(future)).is_err(),
            "a confirmed tree newer than the revision is rejected"
        );
    }

    #[requires(!text.is_empty())]
    #[requires(epoch > 0)]
    #[ensures(ret.version == version)]
    #[expensive_ensures(ret.snapshot.text.as_ref() == text)]
    fn published_diagnostics_for_text(
        text: &str,
        version: i32,
        epoch: u64,
    ) -> Arc<PublishedDiagnostics> {
        let snapshot = Arc::new(DocumentSnapshot::new(text.to_owned(), i64::from(version)));
        let diagnostics = Arc::new(DiagnosticSnapshot::from_confirmed(&snapshot));
        let identity = new!(AnalysisIdentity {
            epoch,
            generation: 1,
        });
        Arc::new(new!(PublishedDiagnostics {
            result_id: diagnostic_result_id(identity.epoch, identity.generation, version,),
            identity,
            version,
            phase: PublishedDiagnosticPhase::Confirmed,
            snapshot: diagnostics,
        }))
    }

    #[requires(!text.is_empty())]
    #[requires(epoch > 0)]
    #[ensures(true)]
    fn try_document_state(
        text: &str,
        version: i32,
        epoch: u64,
        snapshot: Option<Arc<DocumentSnapshot>>,
        latest_diagnostics: Option<Arc<PublishedDiagnostics>>,
    ) -> Result<DocumentState, DocumentStateInvariantError> {
        let (confirmed, _) = watch::channel(());
        let (preparation, _) = watch::channel(());
        bityzba::try_new!(DocumentState {
            words: None,
            display: DisplayJobs::default(),
            text_index: LineIndex::new(Arc::from(text)),
            revision: new!(DocumentRevision {
                identity: new!(AnalysisIdentity {
                    epoch,
                    generation: 1,
                }),
                version,
                latest_diagnostics,
            }),
            confirmed_snapshot: snapshot,
            confirmed,
            preparation,
            demand: Arc::new(Notify::new()),
            phase: AnalysisPhase::Preparing,
            pending_analysis: None,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn document_state_requires_the_current_text_at_the_current_version() {
        let stale = Arc::new(DocumentSnapshot::new("stale".to_owned(), 7));
        let same_version = try_document_state("current", 7, 1, Some(stale), None);
        if cfg!(feature = "expensive_contracts") {
            assert!(
                same_version.is_err(),
                "same-version text must match the document"
            );
        } else {
            assert!(
                same_version.is_ok(),
                "the text compare runs with expensive contracts"
            );
        }

        let stale_diagnostics = published_diagnostics_for_text("stale", 7, 1);
        let current_diagnostics =
            try_document_state("current", 7, 1, None, Some(stale_diagnostics));
        if cfg!(feature = "expensive_contracts") {
            assert!(
                current_diagnostics.is_err(),
                "current diagnostics must match the document text"
            );
        } else {
            assert!(
                current_diagnostics.is_ok(),
                "the text compare runs with expensive contracts"
            );
        }

        let older = Arc::new(DocumentSnapshot::new("stale".to_owned(), 6));
        assert!(try_document_state("current", 7, 1, Some(older), None).is_err());

        let matching = published_diagnostics_for_text("current", 7, 1);
        let current_tree = Arc::new(DocumentSnapshot::new("current".to_owned(), 7));
        let accepted = try_document_state("current", 7, 1, Some(current_tree), Some(matching))
            .expect("matching current text is valid");
        assert_eq!(accepted.revision.version, 7);
        assert_eq!(accepted.text_index.text(), "current");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn document_table_rejects_an_open_epoch_that_is_not_below_the_next_epoch() {
        assert!(
            bityzba::try_new!(DocumentTable {
                documents: HashMap::new(),
                next_epoch: 0,
            })
            .is_err(),
            "the next epoch stays above zero"
        );
        let uri = Url::parse("file:///epoch.jbo").expect("valid test URI");
        let document = document_state_with_snapshot(1, None).expect("document");
        assert_eq!(document.revision.identity.epoch, 1);
        let mut documents = HashMap::new();
        documents.insert(uri.clone(), document);
        let equal_epoch = bityzba::try_new!(DocumentTable {
            documents,
            next_epoch: 1,
        });
        if cfg!(feature = "expensive_contracts") {
            assert!(
                equal_epoch.is_err(),
                "an open epoch equal to the next epoch is rejected"
            );
        } else {
            assert!(
                equal_epoch.is_ok(),
                "the epoch relation runs with expensive contracts"
            );
        }
        let document = document_state_with_snapshot(1, None).expect("document");
        let mut documents = HashMap::new();
        documents.insert(uri, document);
        let table = bityzba::try_new!(DocumentTable {
            documents,
            next_epoch: 2,
        })
        .expect("an open epoch below the next epoch is valid");
        assert_eq!(table.next_epoch, 2);
        assert_eq!(
            table
                .documents
                .values()
                .next()
                .expect("open document")
                .revision
                .identity
                .epoch,
            1
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn an_open_document_keeps_its_epoch_below_the_next_epoch() {
        let store = DocumentStore::new();
        let first = Url::parse("file:///epoch-one.jbo").expect("valid test URI");
        let second = Url::parse("file:///epoch-two.jbo").expect("valid test URI");
        store.open(
            first.clone(),
            "coi".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        store.open(
            second.clone(),
            "coi".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let table = store.documents.lock().expect("document store poisoned");
        let first_epoch = table
            .documents
            .get(&first)
            .expect("first document")
            .revision
            .identity
            .epoch;
        let second_epoch = table
            .documents
            .get(&second)
            .expect("second document")
            .revision
            .identity
            .epoch;
        assert_eq!(first_epoch, 1);
        assert_eq!(second_epoch, 2);
        assert_eq!(table.next_epoch, 3);
        assert!(first_epoch < table.next_epoch);
        assert!(second_epoch < table.next_epoch);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn published_diagnostics_reject_a_result_id_for_another_analysis() {
        let snapshot = Arc::new(DocumentSnapshot::new("coi".to_owned(), 1));
        let diagnostics = Arc::new(DiagnosticSnapshot::from_confirmed(&snapshot));
        let identity = new!(AnalysisIdentity {
            epoch: 4,
            generation: 2,
        });
        let published = new!(PublishedDiagnostics {
            result_id: diagnostic_result_id(identity.epoch, identity.generation, 1,),
            identity,
            version: 1,
            phase: PublishedDiagnosticPhase::Confirmed,
            snapshot: Arc::clone(&diagnostics),
        });
        assert_eq!(published.result_id, "4:2:1:confirmed");
        assert!(
            bityzba::try_new!(PublishedDiagnostics {
                result_id: "other".to_owned(),
                identity,
                version: 1,
                phase: PublishedDiagnosticPhase::Confirmed,
                snapshot: diagnostics,
            })
            .is_err(),
            "the result id must name this identity and version"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_limit_initialization_distinguishes_default_unlimited_and_zero() {
        let default = initialization_inlay_options(None).expect("default initialization");
        assert_eq!(
            default.completion_grammar_time_limit,
            Some(COMPLETION_GRAMMAR_TIME_LIMIT)
        );
        let missing = initialization_inlay_options(Some(&json!({}))).expect("missing limit");
        assert_eq!(
            missing.completion_grammar_time_limit,
            Some(COMPLETION_GRAMMAR_TIME_LIMIT)
        );
        let unlimited =
            initialization_inlay_options(Some(&json!({"completionGrammarTimeLimitMs": null})))
                .expect("unlimited");
        assert_eq!(unlimited.completion_grammar_time_limit, None);
        let zero = initialization_inlay_options(Some(&json!({"completionGrammarTimeLimitMs": 0})))
            .expect("zero limit");
        assert_eq!(zero.completion_grammar_time_limit, Some(Duration::ZERO));
        assert!(
            initialization_inlay_options(Some(&json!({"completionGrammarTimeLimitMs": -1})))
                .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dropped_completion_request_cancels_its_worker() {
        let cancellation = CompletionCancellationToken::new();
        {
            let _guard = CompletionCancellationGuard {
                cancellation: cancellation.clone(),
            };
            assert!(!cancellation.is_cancelled());
        }
        assert!(cancellation.is_cancelled());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn initialization_options_toggle_inlay_kinds_independently() {
        for structure_brackets in [false, true] {
            for word_boundaries in [false, true] {
                for rafsi_boundaries in [false, true] {
                    let initialization = initialization_inlay_options(Some(&json!({
                        "inlays": {
                            "structureBrackets": structure_brackets,
                            "wordBoundaries": word_boundaries,
                            "rafsiBoundaries": rafsi_boundaries,
                        }
                    })))
                    .expect("documented kind-keyed inlay options");
                    assert_eq!(
                        initialization.options.structure_brackets.enabled,
                        structure_brackets,
                    );
                    assert_eq!(initialization.options.word_boundaries, word_boundaries);
                    assert_eq!(initialization.options.rafsi_boundaries, rafsi_boundaries);
                    assert!(initialization.deprecation_warning.is_none());
                }
            }
        }

        let initialization = initialization_inlay_options(Some(&json!({
            "inlays": {
                "structureBrackets": {
                    "profile": "raw-brackets",
                    "maxNestingDepth": 3,
                    "constructs": "bridi-tails"
                },
                "wordBoundaries": true,
                "rafsiBoundaries": false
            }
        })))
        .expect("structure profile is the structureBrackets kind value");
        assert!(initialization.options.structure_brackets.enabled);
        assert_eq!(
            serde_json::to_value(&initialization.options.structure_brackets.profile)
                .expect("profile serialization"),
            json!({
                "profile": "raw-brackets",
                "maxNestingDepth": 3,
                "constructs": "bridi-tails"
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn legacy_structure_inlays_shape_is_deprecated_but_unambiguous() {
        let legacy_profile = json!({
            "profile": "raw-brackets",
            "maxNestingDepth": 3,
            "constructs": "bridi-tails"
        });
        let initialization = initialization_inlay_options(Some(&json!({
            "structureInlays": legacy_profile.clone()
        })))
        .expect("legacy structure profile remains accepted for one release");
        assert_eq!(
            initialization.deprecation_warning,
            Some(LEGACY_STRUCTURE_INLAYS_WARNING),
        );
        assert!(initialization.options.structure_brackets.enabled);
        assert!(!initialization.options.word_boundaries);
        assert!(!initialization.options.rafsi_boundaries);
        assert_eq!(
            serde_json::to_value(&initialization.options.structure_brackets.profile)
                .expect("profile serialization"),
            legacy_profile,
        );

        let conflict = initialization_inlay_options(Some(&json!({
            "inlays": {"structureBrackets": false},
            "structureInlays": {"profile": "raw-brackets"}
        })))
        .expect_err("new and legacy shapes must not compete silently");
        assert_eq!(conflict.code, ErrorCode::INVALID_PARAMS);

        let unknown = json!({"inlays": {"structureBrackets": {"profile": "pandi"}}});
        let error = initialization_inlay_options(Some(&unknown))
            .expect_err("unimplemented profiles must not silently change meaning");
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_dropped_worker_future_keeps_the_permit_until_the_job_ends() {
        let permits = Arc::new(Semaphore::new(1));
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker = tokio::spawn(run_with_worker_permit(Arc::clone(&permits), move || {
            started_tx
                .send(())
                .expect("the test waits for worker start");
            release_rx.recv().expect("the test releases the worker job");
        }));
        wait_for_signal(started_rx, "worker did not start").await;
        assert_eq!(permits.available_permits(), 0);
        worker.abort();
        let _ = worker.await;
        assert_eq!(permits.available_permits(), 0);
        release_tx.send(()).expect("release worker");
        let permit = tokio::time::timeout(Duration::from_secs(60), permits.acquire())
            .await
            .expect("worker kept the permit after the job ended")
            .expect("semaphore open");
        drop(permit);
    }

    #[requires(true)]
    #[ensures(true)]
    async fn wait_for_signal(receiver: std::sync::mpsc::Receiver<()>, failure: &'static str) {
        tokio::task::spawn_blocking(move || receiver.recv_timeout(Duration::from_secs(60)))
            .await
            .expect("signal wait")
            .expect(failure);
    }

    #[requires(true)]
    #[ensures(true)]
    fn poll_now<F>(future: std::pin::Pin<&mut F>) -> std::task::Poll<F::Output>
    where
        F: std::future::Future,
    {
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(&waker);
        future.poll(&mut context)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expect_ready<T>(wait: DocumentWait<T>, failure: &'static str) -> T {
        match wait {
            DocumentWait::Ready(value) => value,
            DocumentWait::Failed => panic!("{failure}: the analysis failed"),
            DocumentWait::Stale => panic!("{failure}: the bound revision is gone"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_analysis_failed(error: &ResponseError) {
        assert_eq!(error.code, ErrorCode::INTERNAL_ERROR);
        assert_eq!(error.message, ANALYSIS_FAILED_MESSAGE);
    }

    #[requires(true)]
    #[ensures(true)]
    fn text_document(uri: &Url) -> lsp_types::TextDocumentIdentifier {
        lsp_types::TextDocumentIdentifier { uri: uri.clone() }
    }

    #[requires(true)]
    #[ensures(true)]
    fn position_params(uri: &Url) -> lsp_types::TextDocumentPositionParams {
        lsp_types::TextDocumentPositionParams {
            text_document: text_document(uri),
            position: lsp_types::Position::new(0, 0),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_empty_diagnostic_report(report: DocumentDiagnosticReportResult) {
        match report {
            DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Full(full)) => {
                assert!(full.full_document_diagnostic_report.result_id.is_none());
                assert!(full.full_document_diagnostic_report.items.is_empty());
            }
            DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Unchanged(_))
            | DocumentDiagnosticReportResult::Partial(_) => {
                panic!("a closed document is an empty full report")
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_panicked_analysis_ends_feature_and_diagnostic_waits() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///panicked-analysis.jbo").expect("valid test URI");
        let (arrived_tx, arrived_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        store.open(
            uri.clone(),
            "mi klama".to_owned(),
            1,
            no_diagnostics_publisher(),
            move |_text, _version, _cancellation: &CancellationToken| {
                arrived_tx
                    .send(())
                    .expect("the test waits for the analysis job");
                release_rx
                    .recv()
                    .expect("the test releases the analysis job");
                panic!("test analysis failure");
            },
        );
        wait_for_signal(arrived_rx, "analysis did not reach the failure").await;
        {
            let table = store.documents.lock().expect("document store poisoned");
            let document = table.documents.get(&uri).expect("open document");
            assert!(document.phase != AnalysisPhase::Failed);
            assert!(document.confirmed_snapshot.is_none());
            assert!(document.revision.latest_diagnostics.is_none());
        }
        let target = store
            .feature_target(&uri)
            .expect("the document stays open during the held analysis");
        let mut feature = std::pin::pin!(store.snapshot_for_features(&target));
        let mut diagnostics = std::pin::pin!(store.diagnostics_for_current(&uri));
        assert!(
            poll_now(feature.as_mut()).is_pending(),
            "the feature request must wait before the failure"
        );
        assert!(
            poll_now(diagnostics.as_mut()).is_pending(),
            "the diagnostic request must wait before the failure"
        );

        release_tx.send(()).expect("release the analysis failure");
        let feature = tokio::time::timeout(Duration::from_secs(60), feature)
            .await
            .expect("feature wait ends");
        assert!(matches!(feature, DocumentWait::Failed));
        let diagnostics = tokio::time::timeout(Duration::from_secs(60), diagnostics)
            .await
            .expect("diagnostic wait ends");
        assert!(matches!(diagnostics, DocumentWait::Failed));
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_failed_analysis_is_an_internal_error_for_every_waiting_request() {
        let store = DocumentStore::new();
        let missing = Url::parse("file:///closed-analysis.jbo").expect("valid test URI");
        let closed = document_diagnostic(
            store.clone(),
            ServerPositionEncoding::Utf16,
            DocumentDiagnosticParams {
                text_document: text_document(&missing),
                identifier: None,
                previous_result_id: None,
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
            },
        )
        .await
        .expect("a closed document is an empty report");
        assert_empty_diagnostic_report(closed);
        let closed_hover = document_hover(
            store.clone(),
            None,
            ServerPositionEncoding::Utf16,
            lsp_types::HoverParams {
                text_document_position_params: position_params(&missing),
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
            },
        )
        .await
        .expect("a closed document has no hover");
        assert!(closed_hover.is_none());

        let uri = Url::parse("file:///failed-analysis.jbo").expect("valid test URI");
        let (arrived_tx, arrived_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        store.open(
            uri.clone(),
            "mi klama".to_owned(),
            1,
            no_diagnostics_publisher(),
            move |_text, _version, _cancellation: &CancellationToken| {
                arrived_tx
                    .send(())
                    .expect("the test waits for the analysis job");
                release_rx
                    .recv()
                    .expect("the test releases the analysis job");
                panic!("test analysis failure");
            },
        );
        wait_for_signal(arrived_rx, "analysis did not reach the failure").await;
        release_tx.send(()).expect("release the analysis failure");
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            let failed = {
                let table = store.documents.lock().expect("document store poisoned");
                let document = table.documents.get(&uri).expect("the document stays open");
                document.phase == AnalysisPhase::Failed
            };
            if failed {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "analysis did not record the failure"
            );
            tokio::task::yield_now().await;
        }

        let failed = store
            .feature_target(&uri)
            .expect("the failed document stays open");
        let hover = document_hover(
            store.clone(),
            Some(failed.clone()),
            ServerPositionEncoding::Utf16,
            lsp_types::HoverParams {
                text_document_position_params: position_params(&uri),
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
            },
        )
        .await
        .expect_err("hover reports the failed analysis");
        assert_analysis_failed(&hover);

        let selection = document_selection_ranges(
            store.clone(),
            Some(failed.clone()),
            ServerPositionEncoding::Utf16,
            lsp_types::SelectionRangeParams {
                text_document: text_document(&uri),
                positions: vec![lsp_types::Position::new(0, 0)],
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
            },
        )
        .await
        .expect_err("selection range reports the failed analysis");
        assert_analysis_failed(&selection);

        let folding = document_folding_ranges(
            store.clone(),
            Some(failed.clone()),
            lsp_types::FoldingRangeParams {
                text_document: text_document(&uri),
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
            },
        )
        .await
        .expect_err("folding range reports the failed analysis");
        assert_analysis_failed(&folding);

        let completion = document_completion(
            store.clone(),
            Some(failed.clone()),
            ServerPositionEncoding::Utf16,
            lsp_types::CompletionParams {
                text_document_position: position_params(&uri),
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
                context: None,
            },
            None,
        )
        .await
        .expect_err("completion reports the failed analysis");
        assert_analysis_failed(&completion);

        let tokens = document_semantic_tokens(
            store.clone(),
            Some(failed.clone()),
            ServerPositionEncoding::Utf16,
            lsp_types::SemanticTokensParams {
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
                text_document: text_document(&uri),
            },
        )
        .await
        .expect_err("semantic tokens report the failed analysis");
        assert_analysis_failed(&tokens);

        let inlays = document_inlay_hints(
            store.clone(),
            Some(failed),
            ServerPositionEncoding::Utf16,
            InlayOptions::default(),
            lsp_types::InlayHintParams {
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                text_document: text_document(&uri),
                range: Range::new(
                    lsp_types::Position::new(0, 0),
                    lsp_types::Position::new(0, 0),
                ),
            },
        )
        .await
        .expect_err("inlay hints report the failed analysis");
        assert_analysis_failed(&inlays);

        let diagnostics = document_diagnostic(
            store.clone(),
            ServerPositionEncoding::Utf16,
            DocumentDiagnosticParams {
                text_document: text_document(&uri),
                identifier: None,
                previous_result_id: None,
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
            },
        )
        .await
        .expect_err("diagnostics report the failed analysis");
        assert_analysis_failed(&diagnostics);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_publisher_panic_after_early_publication_ends_the_feature_wait() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///publisher-panic.jbo").expect("valid test URI");
        let old_source = "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do";
        let new_source = "mi klma";
        store.open(
            uri.clone(),
            old_source.to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let initial = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "initial confirmation",
        );
        assert_eq!(initial.phase, PublishedDiagnosticPhase::Confirmed);

        let (job_arrived_tx, job_arrived_rx) = std::sync::mpsc::sync_channel(1);
        let (job_release_tx, job_release_rx) = std::sync::mpsc::channel();
        let (arrived_tx, arrived_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = Mutex::new(Some(release_rx));
        let publisher: DiagnosticsPublisher = Arc::new(move |publication| {
            arrived_tx
                .send(())
                .expect("the test waits for the publisher");
            let release = release_rx
                .lock()
                .expect("publisher release poisoned")
                .take()
                .expect("the publisher runs once");
            release.recv().expect("the test releases the publisher");
            // Production converts here, before `emit`. A bad diagnostic panics here.
            let _message = diagnostic_snapshot_to_lsp(
                publication.snapshot(),
                publication.uri(),
                ServerPositionEncoding::Utf16,
            );
            panic!("test publisher failure");
        });
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: new_source.to_owned(),
            }],
            ServerPositionEncoding::Utf16,
            publisher,
            move |text, version, cancellation: &CancellationToken| {
                job_arrived_tx
                    .send(())
                    .expect("the test waits for the analysis job");
                job_release_rx
                    .recv()
                    .expect("the test releases the analysis job");
                PreparedDocumentAnalysis::prepare_indexed(text, version, cancellation)
            },
        ));
        wait_for_signal(job_arrived_rx, "analysis did not reach the hold").await;
        {
            let table = store.documents.lock().expect("document store poisoned");
            let document = table.documents.get(&uri).expect("open document");
            assert!(document.phase != AnalysisPhase::Failed);
            assert!(document.revision.latest_diagnostics.is_none());
            assert!(document.confirmed_snapshot.is_none());
        }
        let target = store
            .feature_target(&uri)
            .expect("the edited document stays open");
        let mut feature = std::pin::pin!(store.snapshot_for_features(&target));
        let mut diagnostics = std::pin::pin!(store.diagnostics_for_current(&uri));
        assert!(
            poll_now(feature.as_mut()).is_pending(),
            "the feature request must wait before publication"
        );
        assert!(
            poll_now(diagnostics.as_mut()).is_pending(),
            "the diagnostic request must wait before publication"
        );
        job_release_tx.send(()).expect("release the analysis hold");
        wait_for_signal(arrived_rx, "publisher did not arrive").await;
        {
            let table = store.documents.lock().expect("document store poisoned");
            let document = table.documents.get(&uri).expect("open document");
            assert!(
                document.phase != AnalysisPhase::Failed,
                "the failure has not happened"
            );
            assert!(document.confirmed_snapshot.is_none());
            let published = document
                .revision
                .latest_diagnostics
                .as_ref()
                .expect("early diagnostics");
            assert_eq!(published.phase, PublishedDiagnosticPhase::Morphology);
            assert!(published.result_id.ends_with(":2:confirmed"));
        }
        // Morphology publication does not confirm a tree.
        // The feature request is still waiting when the publisher panics.
        assert!(
            poll_now(feature.as_mut()).is_pending(),
            "the feature request must still wait after early publication"
        );
        // `latest_diagnostics` already holds the early publication.
        // A new diagnostic request returns that publication. It is not waiting.
        let mut current = std::pin::pin!(store.diagnostics_for_current(&uri));
        let early = match poll_now(current.as_mut()) {
            std::task::Poll::Ready(wait) => expect_ready(wait, "early diagnostics"),
            std::task::Poll::Pending => {
                panic!("diagnostics already have an early publication")
            }
        };
        assert_eq!(early.phase, PublishedDiagnosticPhase::Morphology);
        assert!(early.result_id.ends_with(":2:confirmed"));

        release_tx.send(()).expect("release the publisher");
        let feature = tokio::time::timeout(Duration::from_secs(60), feature)
            .await
            .expect("feature wait ends");
        assert!(matches!(feature, DocumentWait::Failed));
        // The waiter subscribed before publication.
        // The failure does not remove `latest_diagnostics`.
        // The waiter therefore keeps the early publication.
        let waited = expect_ready(
            tokio::time::timeout(Duration::from_secs(60), diagnostics)
                .await
                .expect("diagnostic wait ends"),
            "the early publication",
        );
        assert_eq!(waited.result_id, early.result_id);
        assert_eq!(waited.phase, PublishedDiagnosticPhase::Morphology);
        let after = expect_ready(
            tokio::time::timeout(Duration::from_secs(60), store.diagnostics_for_current(&uri))
                .await
                .expect("diagnostic read ends"),
            "the early publication remains",
        );
        assert_eq!(after.result_id, early.result_id);

        let report = document_diagnostic(
            store.clone(),
            ServerPositionEncoding::Utf16,
            DocumentDiagnosticParams {
                text_document: text_document(&uri),
                identifier: None,
                previous_result_id: None,
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                partial_result_params: lsp_types::PartialResultParams::default(),
            },
        )
        .await
        .expect("a publisher panic keeps the early report");
        match report {
            DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Full(full)) => {
                assert_eq!(
                    full.full_document_diagnostic_report.result_id.as_deref(),
                    Some(early.result_id.as_str())
                );
            }
            DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Unchanged(_))
            | DocumentDiagnosticReportResult::Partial(_) => {
                panic!("the early answer is a full report")
            }
        }
        let hover = document_hover(
            store.clone(),
            store.feature_target(&uri),
            ServerPositionEncoding::Utf16,
            lsp_types::HoverParams {
                text_document_position_params: position_params(&uri),
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
            },
        )
        .await
        .expect_err("a publisher panic fails the bound revision");
        assert_analysis_failed(&hover);

        let other = Url::parse("file:///publisher-panic-other.jbo").expect("valid test URI");
        store.open(
            other.clone(),
            "coi".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let other_report = expect_ready(
            tokio::time::timeout(
                Duration::from_secs(60),
                store.diagnostics_for_current(&other),
            )
            .await
            .expect("another document answers after the publisher panic"),
            "another document has diagnostics",
        );
        assert_eq!(other_report.phase, PublishedDiagnosticPhase::Confirmed);
        document_hover(
            store.clone(),
            store.feature_target(&other),
            ServerPositionEncoding::Utf16,
            lsp_types::HoverParams {
                text_document_position_params: position_params(&other),
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
            },
        )
        .await
        .expect("another document still answers a hover");
        assert!(
            store.change(
                &other,
                2,
                vec![TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: "coi broda".to_owned(),
                }],
                ServerPositionEncoding::Utf16,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            ),
            "the next change returns"
        );
        assert!(store.close(&uri), "the next close returns");
        store.open(
            Url::parse("file:///publisher-panic-next.jbo").expect("valid test URI"),
            "coi".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    async fn read_lsp_json(
        reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
    ) -> Option<serde_json::Value> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt};
        let mut content_length = None;
        loop {
            let mut line = String::new();
            let size = reader.read_line(&mut line).await.ok()?;
            if size == 0 {
                return None;
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some(value) = line
                .strip_prefix("Content-Length:")
                .or_else(|| line.strip_prefix("content-length:"))
            {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
        let length = content_length?;
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.ok()?;
        serde_json::from_slice(&body).ok()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_close_on_another_thread_does_not_leave_stale_diagnostics() {
        let (input_client, input_server) = tokio::io::duplex(1024);
        let (output_client, output_server) = tokio::io::duplex(1024 * 1024);
        let (main_loop, client) =
            async_lsp::MainLoop::new_server(|_| async_lsp::router::Router::new(()));
        tokio::spawn(async move {
            use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};
            let _ = main_loop
                .run_buffered(input_server.compat(), output_server.compat_write())
                .await;
        });
        let _keep_input = input_client;
        let (message_tx, mut message_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(output_client);
            loop {
                let Some(message) = read_lsp_json(&mut reader).await else {
                    break;
                };
                if message_tx.send(message).is_err() {
                    break;
                }
            }
        });

        for trial in 0..16 {
            let uri =
                Url::parse(&format!("file:///close-race-{trial}.jbo")).expect("valid test URI");
            let store = DocumentStore::new();
            store.open(
                uri.clone(),
                "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do".to_owned(),
                1,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            );
            let published = expect_ready(
                tokio::time::timeout(Duration::from_secs(60), store.diagnostics_for_current(&uri))
                    .await
                    .expect("analysis finishes"),
                "the document has diagnostics",
            );
            let publication = publication::DiagnosticPublication::from_analysis(
                store.clone(),
                uri.clone(),
                published.identity,
                published.version,
                Arc::clone(&published.snapshot),
            );
            let publisher =
                push_diagnostics_publisher(client.clone(), ServerPositionEncoding::Utf16);
            let close_client = client.clone();
            let close_store = store.clone();
            let close_uri = uri.clone();
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let publish_barrier = Arc::clone(&barrier);
            let close_barrier = barrier;
            let publish_task = tokio::task::spawn_blocking(move || {
                publish_barrier.wait();
                publisher(publication);
            });
            let close_task = tokio::task::spawn_blocking(move || {
                close_barrier.wait();
                close_and_clear(&close_store, &close_client, &close_uri);
            });
            publish_task.await.expect("the publish task finishes");
            close_task.await.expect("the close task finishes");

            client
                .notify::<notification::LogMessage>(LogMessageParams {
                    typ: MessageType::INFO,
                    message: uri.to_string(),
                })
                .expect("enqueue the drain marker after both tasks");
            let mut saw_clear = false;
            let mut stale_after_clear = false;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
            loop {
                let message = tokio::time::timeout_at(deadline, message_rx.recv())
                    .await
                    .expect("drain marker arrives")
                    .expect("connection stays open");
                if message["method"] == "window/logMessage"
                    && message["params"]["message"] == uri.as_str()
                {
                    break;
                }
                if message["method"].as_str() != Some("textDocument/publishDiagnostics") {
                    continue;
                }
                if message["params"]["uri"].as_str() != Some(uri.as_str()) {
                    continue;
                }
                let empty = message["params"]["diagnostics"]
                    .as_array()
                    .is_some_and(|items| items.is_empty());
                if saw_clear && !empty {
                    stale_after_clear = true;
                }
                if empty {
                    saw_clear = true;
                }
            }
            assert!(saw_clear, "trial {trial} sends the clear");
            assert!(
                !stale_after_clear,
                "trial {trial} leaves stale diagnostics after the clear"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_old_early_publication_does_not_emit_after_reopen() {
        old_publication_does_not_emit_after_reopen(PublishedDiagnosticPhase::Morphology).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_old_confirmed_publication_does_not_emit_after_reopen() {
        old_publication_does_not_emit_after_reopen(PublishedDiagnosticPhase::Confirmed).await;
    }

    /// Hold one publication, reopen that URI at the same version, then release it.
    ///
    /// The old analysis must not emit. The reopened document has a new epoch.
    #[requires(true)]
    #[ensures(true)]
    async fn old_publication_does_not_emit_after_reopen(held: PublishedDiagnosticPhase) {
        let store = DocumentStore::new();
        let uri = Url::parse(&format!("file:///reopen-{held:?}.jbo")).expect("valid test URI");
        let old_source = "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do";
        let new_source = if held == PublishedDiagnosticPhase::Morphology {
            "mi klma"
        } else {
            "mi klama"
        };
        store.open(
            uri.clone(),
            old_source.to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let initial = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "initial confirmation",
        );
        assert_eq!(initial.phase, PublishedDiagnosticPhase::Confirmed);

        let (arrived_tx, arrived_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (outcome_tx, outcome_rx) = std::sync::mpsc::channel();
        let release_rx = Mutex::new(Some(release_rx));
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let (emitted_tx, mut emitted_rx) = mpsc::unbounded_channel::<(i32, String)>();
        let publisher: DiagnosticsPublisher = Arc::new(move |publication| {
            let call = calls.fetch_add(1, AtomicOrdering::SeqCst);
            let hold = call == 0;
            if hold {
                arrived_tx
                    .send(())
                    .expect("the test waits for the publisher");
                let release = release_rx
                    .lock()
                    .expect("publisher release poisoned")
                    .take()
                    .expect("the held publisher runs once");
                release.recv().expect("the test releases the publisher");
            }
            let version = publication.version();
            let text = publication.snapshot().text.to_string();
            let emitted_tx = emitted_tx.clone();
            let sent = publication.emit(move || {
                if hold {
                    let _ = emitted_tx.send((version, text));
                }
            });
            if hold {
                outcome_tx
                    .send(sent)
                    .expect("the test waits for the emission");
            }
        });
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: new_source.to_owned(),
            }],
            ServerPositionEncoding::Utf16,
            publisher,
            PreparedDocumentAnalysis::prepare_indexed,
        ));
        wait_for_signal(arrived_rx, "publisher did not arrive").await;
        {
            let table = store.documents.lock().expect("document store poisoned");
            let document = table.documents.get(&uri).expect("open document");
            let published = document
                .revision
                .latest_diagnostics
                .as_ref()
                .expect("the held publication is stored");
            assert_eq!(published.phase, held);
            assert_eq!(published.version, 2);
        }
        assert!(store.close(&uri));
        store.open(
            uri.clone(),
            new_source.to_owned(),
            2,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        release_tx.send(()).expect("release the publisher");
        let sent =
            tokio::task::spawn_blocking(move || outcome_rx.recv_timeout(Duration::from_secs(60)))
                .await
                .expect("emission wait")
                .expect("the old publisher finishes");
        assert!(!sent, "an old analysis emitted after reopen");
        assert!(
            emitted_rx.try_recv().is_err(),
            "an old analysis recorded an emission after reopen"
        );
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn superseded_analysis_never_publishes() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///superseded.jbo").expect("valid test URI");
        let (published_tx, mut published_rx) = mpsc::unbounded_channel();
        let publisher: DiagnosticsPublisher = Arc::new(move |publication| {
            let version = publication.version();
            let published_tx = published_tx.clone();
            publication.emit(move || {
                let _ = published_tx.send(version);
            });
        });

        store.open(
            uri.clone(),
            "mi ku i do".to_owned(),
            1,
            Arc::clone(&publisher),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: "mi klama".to_owned(),
            }],
            ServerPositionEncoding::Utf16,
            publisher,
            PreparedDocumentAnalysis::prepare_indexed,
        ));

        let target = store
            .feature_target(&uri)
            .expect("the replacement document stays open");
        let snapshot = expect_ready(
            store.snapshot_for_features(&target).await,
            "replacement snapshot must complete",
        );
        assert_eq!(snapshot.version, 2);
        tokio::time::advance(DEBOUNCE_DELAY).await;
        let mut published = Vec::new();
        while let Ok(version) = published_rx.try_recv() {
            published.push(version);
        }
        assert_eq!(published, vec![2]);
    }

    /// How a test replaces the analysis of an open document.
    #[invariant(true)]
    #[derive(Debug, Clone, Copy)]
    enum Supersession {
        Edit,
        Reopen,
        Close,
    }

    /// A preparation that keeps its worker permit until its flag is set.
    ///
    /// It reports its start and then reads the flag, as the parser does.
    /// It reports the stop when it reads a set flag.
    /// After 60 seconds it panics, so a missing cancellation fails the test.
    #[requires(true)]
    #[ensures(true)]
    fn held_preparation(
        started: std::sync::mpsc::SyncSender<()>,
        stopped: std::sync::mpsc::SyncSender<()>,
    ) -> impl FnOnce(
        LineIndex,
        i64,
        &CancellationToken,
    ) -> Result<PreparedDocumentAnalysis, Interrupted>
    + Send
    + 'static {
        move |_text: LineIndex, _version: i64, cancellation: &CancellationToken| {
            started.send(()).expect("the test waits for the start");
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            while !cancellation.is_cancelled() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "nothing cancelled the held preparation"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            stopped.send(()).expect("the test waits for the stop");
            Err(Interrupted)
        }
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_superseded_or_closed_analysis_releases_its_permit() {
        const NEW_TEXT: &str = "do cadzu";
        for supersession in [
            Supersession::Edit,
            Supersession::Reopen,
            Supersession::Close,
        ] {
            // One permit: the next analysis can run only after the held job releases it.
            let permits = Arc::new(Semaphore::new(1));
            let store = DocumentStore::with_worker_permits(Arc::clone(&permits));
            let uri = Url::parse("file:///held-analysis.jbo").expect("valid test URI");
            let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
            let (stopped_tx, stopped_rx) = std::sync::mpsc::sync_channel(1);
            store.open(
                uri.clone(),
                "mi klama".to_owned(),
                1,
                no_diagnostics_publisher(),
                held_preparation(started_tx, stopped_tx),
            );
            wait_for_signal(started_rx, "the held preparation did not start").await;
            assert_eq!(permits.available_permits(), 0, "{supersession:?}");

            match supersession {
                Supersession::Edit => assert!(store.change(
                    &uri,
                    2,
                    vec![TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text: NEW_TEXT.to_owned(),
                    }],
                    ServerPositionEncoding::Utf16,
                    no_diagnostics_publisher(),
                    PreparedDocumentAnalysis::prepare_indexed,
                )),
                Supersession::Reopen => store.open(
                    uri.clone(),
                    NEW_TEXT.to_owned(),
                    1,
                    no_diagnostics_publisher(),
                    PreparedDocumentAnalysis::prepare_indexed,
                ),
                Supersession::Close => assert!(store.close(&uri)),
            }
            wait_for_signal(stopped_rx, "the replaced preparation did not read its flag").await;

            match supersession {
                Supersession::Edit | Supersession::Reopen => {
                    let target = store
                        .feature_target(&uri)
                        .expect("the replacement document stays open");
                    let snapshot = expect_ready(
                        tokio::time::timeout(
                            Duration::from_secs(60),
                            store.snapshot_for_features(&target),
                        )
                        .await
                        .expect("the replacement analysis gets the released permit"),
                        "the replacement analysis completes",
                    );
                    assert_eq!(snapshot.text.as_ref(), NEW_TEXT, "{supersession:?}");
                }
                Supersession::Close => {}
            }
            let permit = tokio::time::timeout(Duration::from_secs(60), permits.acquire())
                .await
                .expect("the stopped preparation released its permit")
                .expect("semaphore open");
            drop(permit);
        }
    }

    /// A flag set during the bracket walk of a parsed document ends the
    /// display job, and the job releases its worker permit.
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_flag_set_inside_the_bracket_walk_releases_the_permit() {
        for (text, recovered) in [
            ("lo prenu cu broda .i ".repeat(24), false),
            ("ku\n.i mi klama lo\n.i do cadzu lo\n".to_owned(), true),
        ] {
            let permits = Arc::new(Semaphore::new(1));
            let source = CancellationSource::new();
            let token = source.token();
            let prepared = PreparedDocumentAnalysis::prepare_indexed(
                LineIndex::new(Arc::from(text)),
                1,
                &token,
            )
            .expect("the flag is clear during preparation");
            let confirmed = run_with_worker_permit(Arc::clone(&permits), move || {
                // The observer is thread-local, so it starts on the worker thread.
                let stage = jbotci_interrupt::CancellationStage::new("output.sexpr-build");
                let observer = jbotci_interrupt::StageObserver::begin();
                observer.arm_at_first_work(&source, stage);
                let confirmed = prepared.confirm(&token).unwrap().prepare_brackets(&token);
                assert!(observer.trigger_fired(), "recovered={recovered}");
                assert!(
                    observer.work_saw(stage, &token),
                    "recovered={recovered}: the walk must read the generation flag"
                );
                confirmed
            })
            .await
            .expect("the display worker does not panic");
            assert_eq!(confirmed.err(), Some(Interrupted), "recovered={recovered}");
            assert_eq!(
                permits.available_permits(),
                1,
                "recovered={recovered}: the stopped job released its permit"
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_closed_document_cancels_its_running_confirmation() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///held-confirmation.jbo").expect("valid test URI");
        store.open(
            uri.clone(),
            "mi klama".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let first_target = store
            .feature_target(&uri)
            .expect("the first document stays open");
        let first = expect_ready(
            tokio::time::timeout(
                Duration::from_secs(60),
                store.snapshot_for_features(&first_target),
            )
            .await
            .expect("the first analysis completes"),
            "the first analysis completes",
        );
        assert_eq!(first.version, 1);

        // The hook applies to this version only.
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
        // Dropping the sender releases the worker if the test fails.
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        CONFIRMATION_HOOK.set(Some(Box::new(move |confirm: ConfirmationJob| {
            let _ = started_tx.send(());
            let _ = release_rx.recv();
            let confirmed = confirm();
            let _ = result_tx.send(confirmed.as_ref().err().copied());
            confirmed
        })));
        assert!(store.change(
            &uri,
            SHUTDOWN_CONFIRMATION_VERSION,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: "do cadzu".to_owned(),
            }],
            ServerPositionEncoding::Utf16,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        ));
        wait_for_signal(started_rx, "the confirmation did not start").await;

        assert!(store.close(&uri));
        release_tx.send(()).expect("release the held confirmation");
        let stopped = tokio::time::timeout(Duration::from_secs(60), result_rx)
            .await
            .expect("the cancelled confirmation stops")
            .expect("the confirmation job returns to its hook");
        assert_eq!(
            stopped,
            Some(Interrupted),
            "the confirmation must read the flag that the close set"
        );
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn document_state_serves_early_diagnostics_but_confirmed_tree() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///incremental-state.jbo").expect("valid test URI");
        let publisher = no_diagnostics_publisher();
        let old_source = "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do";
        let new_source = "mi klma";

        store.open(
            uri.clone(),
            old_source.to_owned(),
            1,
            Arc::clone(&publisher),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let initial = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "initial confirmation",
        );
        assert_eq!(initial.phase, PublishedDiagnosticPhase::Confirmed);

        let (sent, received) = tokio::sync::oneshot::channel();
        let signal = Mutex::new(Some(sent));
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: new_source.to_owned(),
            }],
            ServerPositionEncoding::Utf16,
            Arc::new(move |_| {
                signal
                    .lock()
                    .unwrap()
                    .take()
                    .expect("publish once")
                    .send(())
                    .unwrap();
            }),
            PreparedDocumentAnalysis::prepare_indexed,
        ));

        jbotci_test_helpers::stub_io::wait_for_worker("morphology report", received)
            .await
            .unwrap();
        let early = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "early diagnostics",
        );
        assert_eq!(early.phase, PublishedDiagnosticPhase::Morphology);
        assert!(early.result_id.ends_with(":2:confirmed"));
        {
            let table = store.documents.lock().expect("document store poisoned");
            let document = table.documents.get(&uri).expect("open document");
            assert_eq!(document.revision.version, 2);
            assert!(document.confirmed_snapshot.is_none());
        }
        // The feature wait demands confirmation, so the 200 ms sleep does not run.
        let target = store
            .feature_target(&uri)
            .expect("the edited document stays open");
        let tree = expect_ready(
            jbotci_test_helpers::stub_io::wait_for_worker(
                "the version 2 feature tree",
                store.snapshot_for_features(&target),
            )
            .await,
            "the feature waits for version 2",
        );
        assert_eq!(tree.version, 2);
        let confirmed = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "confirming diagnostics",
        );
        assert!(Arc::ptr_eq(&confirmed, &early));
        assert!(confirmed.result_id.ends_with(":2:confirmed"));
        assert_eq!(early.snapshot.diagnostics, confirmed.snapshot.diagnostics);

        assert!(store.close(&uri));
        store.open(
            uri.clone(),
            new_source.to_owned(),
            2,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let reopened = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "reopened document confirmation",
        );
        assert_ne!(
            reopened.result_id, confirmed.result_id,
            "the epoch prevents resultId reuse when a URI reopens at the same version",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incremental_changes_use_the_previous_change_index() {
        let initial = LineIndex::new(Arc::from("𝙰«a mi ku"));
        let changed = apply_content_changes(
            &initial,
            vec![
                TextDocumentContentChangeEvent {
                    range: Some(Range::new(
                        lsp_types::Position::new(0, 5),
                        lsp_types::Position::new(0, 7),
                    )),
                    range_length: None,
                    text: "do".to_owned(),
                },
                TextDocumentContentChangeEvent {
                    range: Some(Range::new(
                        lsp_types::Position::new(0, 8),
                        lsp_types::Position::new(0, 10),
                    )),
                    range_length: None,
                    text: "klama".to_owned(),
                },
            ],
            ServerPositionEncoding::Utf16,
        )
        .expect("ordered edits are valid");

        assert_eq!(changed.text(), "𝙰«a do klama");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multiline_quote_payloads_are_split_into_single_line_semantic_tokens() {
        let snapshot = DocumentSnapshot::new("zoi gy one\ntwo gy".to_owned(), 1);
        assert_eq!(
            snapshot_semantic_tokens(&snapshot, ServerPositionEncoding::Utf16),
            vec![
                lsp_types::SemanticToken {
                    delta_line: 0,
                    delta_start: 0,
                    length: 3,
                    token_type: SemanticTokenKind::QuotationMarker.legend_index(),
                    token_modifiers_bitset: 0,
                },
                lsp_types::SemanticToken {
                    delta_line: 0,
                    delta_start: 4,
                    length: 2,
                    token_type: SemanticTokenKind::QuotationMarker.legend_index(),
                    token_modifiers_bitset: 0,
                },
                lsp_types::SemanticToken {
                    delta_line: 0,
                    delta_start: 3,
                    length: 3,
                    token_type: SemanticTokenKind::String.legend_index(),
                    token_modifiers_bitset: 0,
                },
                lsp_types::SemanticToken {
                    delta_line: 1,
                    delta_start: 0,
                    length: 3,
                    token_type: SemanticTokenKind::String.legend_index(),
                    token_modifiers_bitset: 0,
                },
                lsp_types::SemanticToken {
                    delta_line: 0,
                    delta_start: 4,
                    length: 2,
                    token_type: SemanticTokenKind::QuotationMarker.legend_index(),
                    token_modifiers_bitset: 0,
                },
            ]
        );
    }

    const BOUND_TEXT: &str = "mi klama\nni'o\ndo klama .i mi cadzu\nni'o\nmi klama";

    /// The channels for a confirmation hook that waits for the test.
    #[invariant(true)]
    struct HeldConfirmation {
        started: std::sync::mpsc::Receiver<()>,
        release: std::sync::mpsc::Sender<()>,
    }

    #[requires(true)]
    #[ensures(true)]
    fn arm_confirmation_hook(fail: bool) -> HeldConfirmation {
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        CONFIRMATION_HOOK.set(Some(Box::new(move |confirm: ConfirmationJob| {
            let _ = started_tx.send(());
            let _ = release_rx.recv();
            if fail { Err(Interrupted) } else { confirm() }
        })));
        HeldConfirmation {
            started: started_rx,
            release: release_tx,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_content_modified(error: &ResponseError) {
        assert_eq!(error.code, ErrorCode::CONTENT_MODIFIED);
        assert_eq!(error.message, CONTENT_MODIFIED_MESSAGE);
    }

    #[requires(true)]
    #[ensures(true)]
    fn completion_at(uri: &Url, line: u32, character: u32) -> lsp_types::CompletionParams {
        lsp_types::CompletionParams {
            text_document_position: lsp_types::TextDocumentPositionParams {
                text_document: text_document(uri),
                position: lsp_types::Position::new(line, character),
            },
            work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
            partial_result_params: lsp_types::PartialResultParams::default(),
            context: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn hover_at(uri: &Url, line: u32, character: u32) -> lsp_types::HoverParams {
        lsp_types::HoverParams {
            text_document_position_params: lsp_types::TextDocumentPositionParams {
                text_document: text_document(uri),
                position: lsp_types::Position::new(line, character),
            },
            work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
        }
    }

    #[requires(label == "cadzu" || label == "klama" || label == "barda")]
    #[ensures(true)]
    fn assert_labeled_edit(
        result: Option<CompletionResponse>,
        label: &str,
        line: u32,
        start: u32,
        end: u32,
    ) {
        let Some(CompletionResponse::List(list)) = result else {
            panic!("completion list for {label}");
        };
        let item = list
            .items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("missing {label}"));
        let Some(CompletionTextEdit::Edit(edit)) = &item.text_edit else {
            panic!("{label} has no text edit");
        };
        assert_eq!(edit.new_text, label);
        assert_eq!(edit.range.start, lsp_types::Position::new(line, start));
        assert_eq!(edit.range.end, lsp_types::Position::new(line, end));
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_missing_document_stays_null_after_a_later_open() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///later-open.jbo").expect("valid test URI");
        let hover = document_hover(
            store.clone(),
            None,
            ServerPositionEncoding::Utf16,
            hover_at(&uri, 0, 0),
        );
        store.open(
            uri,
            "mi klama".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let hover = hover
            .await
            .expect("a request captured with no document returns null");
        assert!(hover.is_none());
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn an_unpolled_completion_does_not_follow_a_reopen() {
        let _guard = ConfirmationVersionGuard;
        CONFIRMATION_HOOK_VERSION.set(1);
        let held = arm_confirmation_hook(false);
        let store = DocumentStore::new();
        let uri = Url::parse("file:///reopen-epoch.jbo").expect("valid test URI");
        store.open(
            uri.clone(),
            "mi klama".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        wait_for_signal(held.started, "the first open did not reach confirmation").await;
        let old = store
            .feature_target(&uri)
            .expect("the first open is the captured revision");
        let stale = document_completion(
            store.clone(),
            Some(old.clone()),
            ServerPositionEncoding::Utf16,
            completion_at(&uri, 0, 5),
            None,
        );
        assert!(store.close(&uri));
        store.open(
            uri.clone(),
            "do cadzu".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let error = stale
            .await
            .expect_err("the unpolled request keeps the first revision");
        assert_content_modified(&error);
        held.release
            .send(())
            .expect("release the first confirmation");
        let new = store
            .feature_target(&uri)
            .expect("the second open is a new revision");
        assert_eq!(old.version, new.version);
        assert_eq!(old.identity.generation, new.identity.generation);
        assert_ne!(old.identity.epoch, new.identity.epoch);
        let completion = tokio::time::timeout(
            Duration::from_secs(60),
            document_completion(
                store.clone(),
                Some(new),
                ServerPositionEncoding::Utf16,
                completion_at(&uri, 0, 5),
                None,
            ),
        )
        .await
        .expect("the second open completes")
        .expect("the second open returns completion");
        assert_labeled_edit(completion, "cadzu", 0, 3, 8);
        let diagnostics = expect_ready(
            store.diagnostics_for_current(&uri).await,
            "the second open publishes diagnostics",
        );
        assert!(
            diagnostics.result_id.starts_with("2:1:1:"),
            "diagnostic id {}",
            diagnostics.result_id
        );
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn an_inverted_inlay_range_stays_invalid_params_when_the_document_is_closed() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///inverted-inlay.jbo").expect("valid test URI");
        store.open(
            uri.clone(),
            "mi klama".to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let target = store.feature_target(&uri);
        assert!(store.close(&uri));
        let error = document_inlay_hints(
            store,
            target,
            ServerPositionEncoding::Utf16,
            InlayOptions::default(),
            lsp_types::InlayHintParams {
                work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                text_document: text_document(&uri),
                range: Range::new(
                    lsp_types::Position::new(0, 4),
                    lsp_types::Position::new(0, 1),
                ),
            },
        )
        .await
        .expect_err("an inverted range is invalid");
        assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    }

    /// How a held revision is invalidated.
    #[invariant(true)]
    #[derive(Clone, Copy)]
    enum BoundInvalidation {
        Change,
        Close,
        CloseReopen,
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalidate_bound(store: &DocumentStore, uri: &Url, kind: BoundInvalidation) {
        match kind {
            BoundInvalidation::Change => {
                assert!(store.change(
                    uri,
                    3,
                    vec![TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text: "do cadzu".to_owned(),
                    }],
                    ServerPositionEncoding::Utf16,
                    no_diagnostics_publisher(),
                    PreparedDocumentAnalysis::prepare_indexed,
                ));
            }
            BoundInvalidation::Close => {
                assert!(store.close(uri));
            }
            BoundInvalidation::CloseReopen => {
                assert!(store.close(uri));
                store.open(
                    uri.clone(),
                    "do cadzu".to_owned(),
                    2,
                    no_diagnostics_publisher(),
                    PreparedDocumentAnalysis::prepare_indexed,
                );
            }
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn unpolled_features_report_content_modified_before_confirmation_is_released() {
        let _guard = ConfirmationVersionGuard;
        for kind in [
            BoundInvalidation::Change,
            BoundInvalidation::Close,
            BoundInvalidation::CloseReopen,
        ] {
            let held = arm_confirmation_hook(false);
            let store = DocumentStore::new();
            let uri = Url::parse("file:///unpolled-features.jbo").expect("valid test URI");
            store.open(
                uri.clone(),
                BOUND_TEXT.to_owned(),
                1,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            );
            let _ = expect_ready(
                tokio::time::timeout(Duration::from_secs(60), store.diagnostics_for_current(&uri))
                    .await
                    .expect("version 1 confirms"),
                "version 1 confirms",
            );
            assert!(store.change(
                &uri,
                2,
                vec![TextDocumentContentChangeEvent {
                    range: Some(Range::new(
                        lsp_types::Position::new(2, 3),
                        lsp_types::Position::new(2, 8),
                    )),
                    range_length: None,
                    text: "kl".to_owned(),
                }],
                ServerPositionEncoding::Utf16,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            ));
            let pending = store.feature_target(&uri).unwrap();
            let mut tree = Box::pin(store.snapshot_for_features(&pending));
            assert!(poll_now(tree.as_mut()).is_pending());
            wait_for_signal(held.started, "version 2 confirmation did not start").await;
            let target = store
                .feature_target(&uri)
                .expect("version 2 is open while confirmation is held");
            let hover = document_hover(
                store.clone(),
                Some(target.clone()),
                ServerPositionEncoding::Utf16,
                hover_at(&uri, 2, 5),
            );
            let selection = document_selection_ranges(
                store.clone(),
                Some(target.clone()),
                ServerPositionEncoding::Utf16,
                lsp_types::SelectionRangeParams {
                    text_document: text_document(&uri),
                    positions: vec![lsp_types::Position::new(2, 5)],
                    work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                    partial_result_params: lsp_types::PartialResultParams::default(),
                },
            );
            let folding = document_folding_ranges(
                store.clone(),
                Some(target.clone()),
                lsp_types::FoldingRangeParams {
                    text_document: text_document(&uri),
                    work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                    partial_result_params: lsp_types::PartialResultParams::default(),
                },
            );
            let completion = document_completion(
                store.clone(),
                Some(target.clone()),
                ServerPositionEncoding::Utf16,
                completion_at(&uri, 2, 5),
                None,
            );
            let tokens = document_semantic_tokens(
                store.clone(),
                Some(target.clone()),
                ServerPositionEncoding::Utf16,
                lsp_types::SemanticTokensParams {
                    work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                    partial_result_params: lsp_types::PartialResultParams::default(),
                    text_document: text_document(&uri),
                },
            );
            let inlays = document_inlay_hints(
                store.clone(),
                Some(target),
                ServerPositionEncoding::Utf16,
                InlayOptions::default(),
                lsp_types::InlayHintParams {
                    work_done_progress_params: lsp_types::WorkDoneProgressParams::default(),
                    text_document: text_document(&uri),
                    range: Range::new(
                        lsp_types::Position::new(2, 0),
                        lsp_types::Position::new(2, 5),
                    ),
                },
            );
            invalidate_bound(&store, &uri, kind);
            for error in [
                hover.await.expect_err("hover"),
                selection.await.expect_err("selection"),
                folding.await.expect_err("folding"),
                completion.await.expect_err("completion"),
                tokens.await.expect_err("tokens"),
                inlays.await.expect_err("inlays"),
            ] {
                assert_content_modified(&error);
            }
            held.release
                .send(())
                .expect("release version 2 after the errors");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn a_request_captured_while_closed_stays_null_after_reopen() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///closed-between.jbo").expect("valid test URI");
        store.open(
            uri.clone(),
            BOUND_TEXT.to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let _ = expect_ready(
            tokio::time::timeout(Duration::from_secs(60), store.diagnostics_for_current(&uri))
                .await
                .expect("the document confirms"),
            "the document confirms",
        );
        assert!(store.close(&uri));
        let hover = document_hover(
            store.clone(),
            None,
            ServerPositionEncoding::Utf16,
            hover_at(&uri, 2, 5),
        );
        store.open(
            uri,
            "do cadzu".to_owned(),
            2,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let hover = hover.await.expect("a closed capture returns null");
        assert!(hover.is_none());
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn feature_demand_skips_the_debounce_and_silence_waits_for_200ms() {
        let _guard = ConfirmationVersionGuard;
        let clock = tokio::time::Instant::now();
        for demand_before_prepare in [true, false] {
            let store = DocumentStore::new();
            let uri = Url::parse("file:///demand-debounce.jbo").expect("valid test URI");
            store.open(
                uri.clone(),
                BOUND_TEXT.to_owned(),
                1,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            );
            let _ = expect_ready(
                jbotci_test_helpers::stub_io::wait_for_worker(
                    "version 1 confirmation",
                    store.diagnostics_for_current(&uri),
                )
                .await,
                "version 1 confirmation",
            );
            let (prepare_tx, prepare_rx) = std::sync::mpsc::sync_channel(1);
            let (prepare_release_tx, prepare_release_rx) = std::sync::mpsc::channel();
            let held = arm_confirmation_hook(false);
            let (ready, started) = std::sync::mpsc::channel();
            DEBOUNCE_STARTED.set(Some(ready));
            assert!(store.change(
                &uri,
                2,
                vec![TextDocumentContentChangeEvent {
                    range: Some(Range::new(
                        lsp_types::Position::new(2, 3),
                        lsp_types::Position::new(2, 8),
                    )),
                    range_length: None,
                    text: "kl".to_owned(),
                }],
                ServerPositionEncoding::Utf16,
                no_diagnostics_publisher(),
                move |text, version, cancellation: &CancellationToken| {
                    prepare_tx.send(()).expect("the test waits for preparation");
                    prepare_release_rx
                        .recv()
                        .expect("the test releases preparation");
                    PreparedDocumentAnalysis::prepare_indexed(text, version, cancellation)
                },
            ));
            wait_for_signal(prepare_rx, "preparation did not start").await;
            let target = store.feature_target(&uri).expect("version 2 is open");
            if demand_before_prepare {
                let mut tree = std::pin::pin!(store.snapshot_for_features(&target));
                assert!(
                    poll_now(tree.as_mut()).is_pending(),
                    "the feature waits during preparation"
                );
                assert!(
                    held.started.try_recv().is_err(),
                    "confirmation does not start during preparation"
                );
                prepare_release_tx.send(()).expect("release preparation");
                wait_for_signal(
                    held.started,
                    "demand before preparation did not start confirmation",
                )
                .await;
                held.release.send(()).expect("release confirmation");
                let tree =
                    jbotci_test_helpers::stub_io::wait_for_worker("demanded tree", tree).await;
                assert!(matches!(tree, DocumentWait::Ready(_)));
            } else {
                prepare_release_tx.send(()).expect("release preparation");
                wait_for_signal(started, "debounce starts").await;
                tokio::task::yield_now().await;
                assert!(
                    held.started.try_recv().is_err(),
                    "confirmation waits during the debounce"
                );
                let mut tree = std::pin::pin!(store.snapshot_for_features(&target));
                assert!(
                    poll_now(tree.as_mut()).is_pending(),
                    "the feature waits during the debounce"
                );
                wait_for_signal(
                    held.started,
                    "demand during the debounce did not start confirmation",
                )
                .await;
                held.release.send(()).expect("release confirmation");
                let tree =
                    jbotci_test_helpers::stub_io::wait_for_worker("demanded tree", tree).await;
                assert!(matches!(tree, DocumentWait::Ready(_)));
            }
            assert_eq!(clock.elapsed(), Duration::ZERO);
        }

        let store = DocumentStore::new();
        let uri = Url::parse("file:///silent-debounce.jbo").expect("valid test URI");
        store.open(
            uri.clone(),
            BOUND_TEXT.to_owned(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let _ = expect_ready(
            jbotci_test_helpers::stub_io::wait_for_worker(
                "version 1 confirmation",
                store.diagnostics_for_current(&uri),
            )
            .await,
            "version 1 confirmation",
        );
        let held = arm_confirmation_hook(false);
        let (ready, started) = std::sync::mpsc::channel();
        DEBOUNCE_STARTED.set(Some(ready));
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: Some(Range::new(
                    lsp_types::Position::new(2, 3),
                    lsp_types::Position::new(2, 8),
                )),
                range_length: None,
                text: "cadzu".to_owned(),
            }],
            ServerPositionEncoding::Utf16,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        ));
        wait_for_signal(started, "debounce starts").await;
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(199)).await;
        tokio::task::yield_now().await;
        assert!(
            held.started.try_recv().is_err(),
            "confirmation does not start at 199 ms"
        );
        tokio::time::advance(Duration::from_millis(1)).await;
        wait_for_signal(held.started, "confirmation did not start at 200 ms").await;
        held.release.send(()).expect("release confirmation");
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn completion_invalidated_while_waiting_for_a_permit_is_content_modified() {
        for kind in [
            BoundInvalidation::Change,
            BoundInvalidation::Close,
            BoundInvalidation::CloseReopen,
        ] {
            let permits = Arc::new(Semaphore::new(1));
            let store = DocumentStore::with_worker_permits(Arc::clone(&permits));
            let uri = Url::parse("file:///permit-race.jbo").expect("valid test URI");
            store.open(
                uri.clone(),
                "mi klama".to_owned(),
                1,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            );
            let target = store.feature_target(&uri).expect("the document is open");
            let _ = expect_ready(
                tokio::time::timeout(
                    Duration::from_secs(60),
                    store.snapshot_for_features(&target),
                )
                .await
                .expect("confirmation completes"),
                "confirmation completes",
            );
            let held = permits
                .acquire()
                .await
                .expect("the test takes the only permit");
            let mut completion = std::pin::pin!(document_completion(
                store.clone(),
                Some(target),
                ServerPositionEncoding::Utf16,
                completion_at(&uri, 0, 5),
                None,
            ));
            assert!(
                poll_now(completion.as_mut()).is_pending(),
                "completion waits for the permit"
            );
            invalidate_bound(&store, &uri, kind);
            let error = tokio::time::timeout(Duration::from_secs(60), completion)
                .await
                .expect("the invalidated completion returns")
                .expect_err("the closed revision is content modified");
            assert_content_modified(&error);
            assert_eq!(permits.available_permits(), 0);
            drop(held);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn completion_invalidated_inside_the_worker_is_content_modified() {
        let _guard = ConfirmationVersionGuard;
        for kind in [
            BoundInvalidation::Change,
            BoundInvalidation::Close,
            BoundInvalidation::CloseReopen,
        ] {
            let store = DocumentStore::new();
            let uri = Url::parse("file:///worker-race.jbo").expect("valid test URI");
            store.open(
                uri.clone(),
                "mi klama".to_owned(),
                1,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            );
            let target = store.feature_target(&uri).expect("the document is open");
            let _ = expect_ready(
                tokio::time::timeout(
                    Duration::from_secs(60),
                    store.snapshot_for_features(&target),
                )
                .await
                .expect("confirmation completes"),
                "confirmation completes",
            );
            let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            COMPLETION_JOB_HOOK.set(Some(Box::new(move || {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
            })));
            let completion = document_completion(
                store.clone(),
                Some(target),
                ServerPositionEncoding::Utf16,
                completion_at(&uri, 0, 5),
                None,
            );
            let completion = tokio::spawn(completion);
            wait_for_signal(started_rx, "the completion worker did not start").await;
            invalidate_bound(&store, &uri, kind);
            let error = tokio::time::timeout(Duration::from_secs(60), completion)
                .await
                .expect("the completion task returns")
                .expect("the completion task does not panic")
                .expect_err("invalidation inside the worker is content modified");
            assert_content_modified(&error);
            release_tx.send(()).expect("release the completion worker");
        }
    }

    #[requires(message.is_object())]
    #[ensures(true)]
    async fn write_message(
        writer: &mut (impl tokio::io::AsyncWrite + Unpin),
        message: serde_json::Value,
    ) {
        write_lsp_json(writer, message)
            .await
            .expect("write the LSP message");
    }

    #[requires(true)]
    #[ensures(ret.is_object())]
    async fn read_response(
        reader: &mut (impl tokio::io::AsyncBufRead + Unpin),
    ) -> serde_json::Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let message = tokio::time::timeout_at(deadline, read_lsp_json(reader))
                .await
                .expect("an LSP response arrives")
                .expect("the LSP stream stays open");
            if message.get("id").is_some() {
                return message;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_json_error(message: &serde_json::Value, id: i64, code: i64, text: &str) {
        assert!(message.get("result").is_none(), "{message}");
        assert_eq!(message["id"], id);
        assert_eq!(message["error"]["code"], code);
        assert_eq!(message["error"]["message"], text);
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn completion_worker_panic_returns_one_internal_error() {
        use tokio::io::AsyncReadExt;

        let _guard = ConfirmationVersionGuard;
        let (client, server) = tokio::io::duplex(64 * 1024);
        let exchange = async {
            let (input, mut output) = tokio::io::split(client);
            let mut input = tokio::io::BufReader::new(input);
            let uri = "file:///panic.jbo";
            write_message(
                &mut output,
                json!({
                    "jsonrpc":"2.0", "id":1, "method":"initialize",
                    "params":{"capabilities":{"textDocument":{"diagnostic":{}}}}
                }),
            )
            .await;
            assert_eq!(read_response(&mut input).await["id"], 1);
            write_message(
                &mut output,
                json!({
                    "jsonrpc":"2.0", "method":"initialized", "params":{}
                }),
            )
            .await;
            write_message(&mut output, json!({
                "jsonrpc":"2.0", "method":"textDocument/didOpen",
                "params":{"textDocument":{"uri":uri, "languageId":"lojban", "version":1, "text":"mi klama"}}
            })).await;
            COMPLETION_JOB_HOOK.set(Some(Box::new(|| panic!("forced completion panic"))));
            write_message(
                &mut output,
                json!({
                    "jsonrpc":"2.0", "id":2, "method":"textDocument/completion",
                    "params":{"textDocument":{"uri":uri},"position":{"line":0,"character":5}}
                }),
            )
            .await;
            let answer = read_response(&mut input).await;
            write_message(
                &mut output,
                json!({
                    "jsonrpc":"2.0", "id":3, "method":"shutdown", "params":null
                }),
            )
            .await;
            let shutdown = read_response(&mut input).await;
            write_message(
                &mut output,
                json!({"jsonrpc":"2.0","method":"exit","params":null}),
            )
            .await;
            let mut tail = Vec::new();
            input.read_to_end(&mut tail).await.unwrap();
            assert_eq!(shutdown["id"], 3, "{shutdown}");
            assert!(tail.is_empty(), "extra output after shutdown: {tail:?}");
            assert_json_error(&answer, 2, -32603, "completion worker failed");
        };
        tokio::time::timeout(Duration::from_secs(60), async {
            let (served, ()) = tokio::join!(serve_transport(server), exchange);
            served.expect("the server exits");
        })
        .await
        .expect("the protocol exchange finishes");
    }
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn protocol_features_stay_on_the_captured_revision() {
        // The server future is not Send. A local task runs it on this thread.
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {

                let _guard = ConfirmationVersionGuard;
                let (client, server) = tokio::io::duplex(256 * 1024);
                let server = tokio::task::spawn_local(async move { serve_transport(server).await });
                let (input, mut output) = tokio::io::split(client);
                let mut input = tokio::io::BufReader::new(input);
                const URI: &str = "file:///protocol-bound.jbo";

                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": {
                            "capabilities": {"textDocument": {"diagnostic": {}}},
                            "initializationOptions": {"completionGrammarTimeLimitMs": null}
                        }
                    }),
                )
                .await;
                let initialized = read_response(&mut input).await;
                assert_eq!(initialized["id"], 1);
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didOpen",
                        "params": {"textDocument": {
                            "uri": URI, "languageId": "lojban", "version": 1, "text": BOUND_TEXT
                        }}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 2, "method": "textDocument/diagnostic",
                        "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                    }),
                )
                .await;
                let initial = read_response(&mut input).await;
                assert!(
                    initial["result"]["resultId"]
                        .as_str()
                        .is_some_and(|id| id.ends_with(":1:confirmed"))
                );

                let held = arm_confirmation_hook(false);
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": {
                            "textDocument": {"uri": URI, "version": 2},
                            "contentChanges": [{
                                "range": {
                                    "start": {"line": 2, "character": 3},
                                    "end": {"line": 2, "character": 8}
                                },
                                "text": "kl"
                            }]
                        }
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 3, "method": "textDocument/diagnostic",
                        "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                    }),
                )
                .await;


                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 4, "method": "textDocument/hover",
                        "params": {"textDocument": {"uri": URI}, "position": {"line": 2, "character": 5}}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 5, "method": "textDocument/completion",
                        "params": {"textDocument": {"uri": URI}, "position": {"line": 2, "character": 5}}
                    }),
                )
                .await;
                wait_for_signal(held.started, "version 2 confirmation did not start").await;
                held.release
                    .send(())
                    .expect("release version 2 confirmation");
                let mut replies = [read_response(&mut input).await,read_response(&mut input).await,read_response(&mut input).await];
                replies.sort_by_key(|message| message["id"].as_u64().unwrap());
                let [report,hover,completion] = replies;
                assert_eq!(report["id"],3);
                assert_eq!(report["result"]["resultId"],"1:2:2:confirmed");
                assert_eq!(hover["id"], 4);
                assert!(hover["result"].is_null(), "{hover}");
                assert_eq!(completion["id"], 5);
                let item = completion["result"]["items"]
                    .as_array()
                    .expect("completion items")
                    .iter()
                    .find(|item| item["label"] == "klama")
                    .expect("klama");
                assert_eq!(
                    item["textEdit"],
                    json!({
                        "range": {
                            "start": {"line": 2, "character": 3},
                            "end": {"line": 2, "character": 5}
                        },
                        "newText": "klama"
                })
            );
            write_message(
                &mut output,
                json!({
                    "jsonrpc": "2.0", "id": 6, "method": "textDocument/diagnostic",
                    "params": {
                        "textDocument": {"uri": URI},
                        "identifier": "jbotci",
                        "previousResultId": "1:2:2:confirmed"
                    }
                }),
            )
            .await;
            let confirmed = read_response(&mut input).await;
            assert_eq!(confirmed["result"]["resultId"], "1:2:2:confirmed");

            write_message(
                &mut output,
                json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null}),
            )
            .await;
            let _ = read_response(&mut input).await;
            write_message(
                &mut output,
                json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
            )
            .await;
            tokio::time::timeout(Duration::from_secs(30), server)
                .await
                .expect("the server stops")
                .expect("the server task joins")
                .expect("the server exits");
        })
        .await;
    }

    #[requires(!uri.is_empty())]
    #[ensures(true)]
    async fn write_features(
        output: &mut (impl tokio::io::AsyncWrite + Unpin),
        uri: &str,
        first_id: i64,
    ) {
        let requests = [
            (
                "textDocument/hover",
                json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 5}}),
            ),
            (
                "textDocument/selectionRange",
                json!({"textDocument": {"uri": uri}, "positions": [{"line": 2, "character": 5}]}),
            ),
            (
                "textDocument/foldingRange",
                json!({"textDocument": {"uri": uri}}),
            ),
            (
                "textDocument/completion",
                json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 5}}),
            ),
            (
                "textDocument/semanticTokens/full",
                json!({"textDocument": {"uri": uri}}),
            ),
            (
                "textDocument/inlayHint",
                json!({"textDocument": {"uri": uri}, "range": {"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 5}}}),
            ),
        ];
        for (offset, (method, params)) in requests.into_iter().enumerate() {
            write_message(
                output,
                json!({
                    "jsonrpc": "2.0",
                    "id": first_id + offset as i64,
                    "method": method,
                    "params": params
                }),
            )
            .await;
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn protocol_invalidation_failure_and_cancel_use_the_lsp_error_codes() {
        // The server future is not Send. A local task runs it on this thread.
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {

                let _guard = ConfirmationVersionGuard;
                const URI: &str = "file:///protocol-errors.jbo";

                for kind in ["change", "close", "reopen"] {
                    let (client, server) = tokio::io::duplex(256 * 1024);
                    let server = tokio::task::spawn_local(async move { serve_transport(server).await });
                    let (input, mut output) = tokio::io::split(client);
                    let mut input = tokio::io::BufReader::new(input);
                    write_message(
                        &mut output,
                        json!({
                            "jsonrpc": "2.0", "id": 1, "method": "initialize",
                            "params": {
                                "capabilities": {"textDocument": {"diagnostic": {}}},
                                "initializationOptions": {"completionGrammarTimeLimitMs": null}
                            }
                        }),
                    )
                    .await;
                    assert_eq!(read_response(&mut input).await["id"], 1);
                    write_message(
                        &mut output,
                        json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                    )
                    .await;
                    write_message(
                        &mut output,
                        json!({
                            "jsonrpc": "2.0", "method": "textDocument/didOpen",
                            "params": {"textDocument": {
                                "uri": URI, "languageId": "lojban", "version": 1, "text": BOUND_TEXT
                            }}
                        }),
                    )
                    .await;
                    write_message(
                        &mut output,
                        json!({
                            "jsonrpc": "2.0", "id": 2, "method": "textDocument/diagnostic",
                            "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                        }),
                    )
                    .await;
                    assert!(
                        read_response(&mut input).await["result"]["resultId"]
                            .as_str()
                            .is_some_and(|id| id.ends_with(":1:confirmed"))
                    );
                    let held = arm_confirmation_hook(false);
                    write_message(
                        &mut output,
                        json!({
                            "jsonrpc": "2.0", "method": "textDocument/didChange",
                            "params": {
                                "textDocument": {"uri": URI, "version": 2},
                                "contentChanges": [{
                                    "range": {
                                        "start": {"line": 2, "character": 3},
                                        "end": {"line": 2, "character": 8}
                                    },
                                    "text": "kl"
                                }]
                            }
                        }),
                    )
                    .await;
                    write_features(&mut output, URI, 10).await;
                    wait_for_signal(held.started, "version 2 confirmation did not start").await;
                    let mut words = std::collections::BTreeSet::from([10, 14]);
                    while !words.is_empty() {
                        let reply = read_response(&mut input).await;
                        assert!(words.remove(&reply["id"].as_i64().unwrap()), "{reply}");
                        assert!(reply.get("result").is_some(), "{reply}");
                    }
                    match kind {
                        "change" => {
                            write_message(
                                &mut output,
                                json!({
                                    "jsonrpc": "2.0", "method": "textDocument/didChange",
                                    "params": {
                                        "textDocument": {"uri": URI, "version": 3},
                                        "contentChanges": [{"text": "do cadzu"}]
                                    }
                                }),
                            )
                            .await;
                        }
                        "close" => {
                            write_message(
                                &mut output,
                                json!({
                                    "jsonrpc": "2.0", "method": "textDocument/didClose",
                                    "params": {"textDocument": {"uri": URI}}
                                }),
                            )
                            .await;
                        }
                        "reopen" => {
                            write_message(
                                &mut output,
                                json!({
                                    "jsonrpc": "2.0", "method": "textDocument/didClose",
                                    "params": {"textDocument": {"uri": URI}}
                                }),
                            )
                            .await;
                            write_message(
                                &mut output,
                                json!({
                                    "jsonrpc": "2.0", "method": "textDocument/didOpen",
                                    "params": {"textDocument": {
                                        "uri": URI, "languageId": "lojban", "version": 2, "text": "do cadzu"
                                    }}
                                }),
                            )
                            .await;
                        }
                        _ => unreachable!("the loop lists the three invalidations"),
                    }
                    let mut pending = std::collections::BTreeSet::from([11, 12, 13, 15]);
                    while !pending.is_empty() {
                        let message = read_response(&mut input).await;
                        let id = message["id"].as_i64().expect("response id");
                        assert!(pending.remove(&id), "{message}");
                        assert_json_error(&message, id, -32801, CONTENT_MODIFIED_MESSAGE);
                    }
                    held.release.send(()).expect("release confirmation");
                    write_message(
                        &mut output,
                        json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null}),
                    )
                    .await;
                    let _ = read_response(&mut input).await;
                    write_message(
                        &mut output,
                        json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
                    )
                    .await;
                    tokio::time::timeout(Duration::from_secs(30), server)
                        .await
                        .expect("the server stops")
                        .expect("the server task joins")
                        .expect("the server exits");
                }
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_rejected_edit_stays_pending_and_failure_ends_the_pull() {
        // The server future is not Send. A local task runs it on this thread.
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let _guard = ConfirmationVersionGuard;
                const URI: &str = "file:///protocol-failure.jbo";
                let (client, server) = tokio::io::duplex(256 * 1024);
                let server = tokio::task::spawn_local(async move { serve_transport(server).await });
                let (input, mut output) = tokio::io::split(client);
                let mut input = tokio::io::BufReader::new(input);
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": {
                            "capabilities": {"textDocument": {"diagnostic": {}}},
                            "initializationOptions": {"completionGrammarTimeLimitMs": null}
                        }
                    }),
                )
                .await;
                assert_eq!(read_response(&mut input).await["id"], 1);
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didOpen",
                        "params": {"textDocument": {
                            "uri": URI, "languageId": "lojban", "version": 1, "text": BOUND_TEXT
                        }}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 2, "method": "textDocument/diagnostic",
                        "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                    }),
                )
                .await;
                assert!(
                    read_response(&mut input).await["result"]["resultId"]
                        .as_str()
                        .is_some_and(|id| id.ends_with(":1:confirmed"))
                );
                let held = arm_confirmation_hook(true);
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": {
                            "textDocument": {"uri": URI, "version": 2},
                            "contentChanges": [{
                                "range": {
                                    "start": {"line": 2, "character": 3},
                                    "end": {"line": 2, "character": 8}
                                },
                                "text": "cadzu"
                            }]
                        }
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 3, "method": "textDocument/diagnostic",
                        "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                    }),
                )
                .await;
                wait_for_signal(held.started, "version 2 confirmation did not start").await;
                write_features(&mut output, URI, 10).await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didSave",
                        "params": {"textDocument": {"uri": URI}}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": {
                            "textDocument": {"uri": URI, "version": 1},
                            "contentChanges": [{"text": "coi"}]
                        }
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": {
                            "textDocument": {"uri": "file:///other-uri.jbo", "version": 2},
                            "contentChanges": [{"text": "coi"}]
                        }
                    }),
                )
                .await;
                held.release.send(()).expect("fail version 2 confirmation");
                let mut pending = std::collections::BTreeSet::from([3, 10, 11, 12, 13, 14, 15]);
                while !pending.is_empty() {
                    let message = read_response(&mut input).await;
                    let id = message["id"].as_i64().expect("response id");
                    assert!(pending.remove(&id), "{message}");
                    if matches!(id, 10 | 14) {
                        assert!(message.get("result").is_some(), "{message}");
                    } else {
                        assert_json_error(&message, id, -32603, ANALYSIS_FAILED_MESSAGE);
                    }
                }
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 4, "method": "textDocument/diagnostic",
                        "params": {
                            "textDocument": {"uri": URI},
                            "identifier": "jbotci",
                            "previousResultId": "1:2:2:confirmed"
                        }
                    }),
                )
                .await;
                let again = read_response(&mut input).await;
                assert_json_error(&again, 4, -32603, ANALYSIS_FAILED_MESSAGE);
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null}),
                )
                .await;
                let _ = read_response(&mut input).await;
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
                )
                .await;
                tokio::time::timeout(Duration::from_secs(30), server)
                    .await
                    .expect("the server stops")
                    .expect("the server task joins")
                    .expect("the server exits");
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn client_cancel_leaves_confirmation_running() {
        // The server future is not Send. A local task runs it on this thread.
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {

                let _guard = ConfirmationVersionGuard;
                const URI: &str = "file:///protocol-cancel.jbo";
                let (client, server) = tokio::io::duplex(256 * 1024);
                let server = tokio::task::spawn_local(async move { serve_transport(server).await });
                let (input, mut output) = tokio::io::split(client);
                let mut input = tokio::io::BufReader::new(input);
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": {
                            "capabilities": {"textDocument": {"diagnostic": {}}},
                            "initializationOptions": {"completionGrammarTimeLimitMs": null}
                        }
                    }),
                )
                .await;
                assert_eq!(read_response(&mut input).await["id"], 1);
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didOpen",
                        "params": {"textDocument": {
                            "uri": URI, "languageId": "lojban", "version": 1, "text": "mi klama"
                        }}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 2, "method": "textDocument/diagnostic",
                        "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                    }),
                )
                .await;
                assert!(
                    read_response(&mut input).await["result"]["resultId"]
                        .as_str()
                        .is_some_and(|id| id.ends_with(":1:confirmed"))
                );
                let held = arm_confirmation_hook(false);
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": {
                            "textDocument": {"uri": URI, "version": 2},
                            "contentChanges": [{"text": "do cadzu"}]
                        }
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 4, "method": "textDocument/completion",
                        "params": {"textDocument": {"uri": URI}, "position": {"line": 0, "character": 5}}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "$/cancelRequest",
                        "params": {"id": 4}
                    }),
                )
                .await;
                let cancelled = read_response(&mut input).await;
                assert_json_error(&cancelled, 4, -32800, "Client cancelled the request");
                wait_for_signal(held.started, "cancel stopped confirmation").await;
                held.release.send(()).expect("release confirmation");
                    write_message(
                        &mut output,
                        json!({
                            "jsonrpc": "2.0", "id": 5, "method": "textDocument/diagnostic",
                            "params": {"textDocument": {"uri": URI}, "identifier": "jbotci"}
                        }),
                    )
                    .await;
                    let message = read_response(&mut input).await;
                    let result_id = message["result"]["resultId"].as_str().unwrap_or("");
                    assert!(result_id.ends_with(":2:confirmed"), "{message}");
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null}),
                )
                .await;
                let _ = read_response(&mut input).await;
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
                )
                .await;
                tokio::time::timeout(Duration::from_secs(30), server)
                    .await
                    .expect("the server stops")
                    .expect("the server task joins")
                    .expect("the server exits");
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn an_issued_hover_is_not_sent_again_after_a_later_edit() {
        // The server future is not Send. A local task runs it on this thread.
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {

                const URI: &str = "file:///issued-reply.jbo";
                let (client, server) = tokio::io::duplex(64 * 1024);
                let server = tokio::task::spawn_local(async move { serve_transport(server).await });
                let (input, mut output) = tokio::io::split(client);
                let mut input = tokio::io::BufReader::new(input);
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": {"capabilities": {"textDocument": {"hover": {}}}}
                    }),
                )
                .await;
                assert_eq!(read_response(&mut input).await["id"], 1);
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didOpen",
                        "params": {"textDocument": {
                            "uri": URI, "languageId": "lojban", "version": 1, "text": "mi klama"
                        }}
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "id": 2, "method": "textDocument/hover",
                        "params": {"textDocument": {"uri": URI}, "position": {"line": 0, "character": 0}}
                    }),
                )
                .await;
                let hover = read_response(&mut input).await;
                assert_eq!(hover["id"], 2);
                assert!(hover.get("result").is_some(), "{hover}");
                write_message(
                    &mut output,
                    json!({
                        "jsonrpc": "2.0", "method": "textDocument/didChange",
                        "params": {
                            "textDocument": {"uri": URI, "version": 2},
                            "contentChanges": [{"text": "do cadzu"}]
                        }
                    }),
                )
                .await;
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null}),
                )
                .await;
                let shutdown = read_response(&mut input).await;
                assert_eq!(shutdown["id"], 3);
                write_message(
                    &mut output,
                    json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
                )
                .await;
                tokio::time::timeout(Duration::from_secs(30), server)
                    .await
                    .expect("the server stops")
                    .expect("the server task joins")
                    .expect("the server exits");
        })
        .await;
    }
    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn diagnostic_dispatch_binds_open_and_closed_targets() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///bound-pull.jbo").unwrap();
        let pull = || {
            document_diagnostic(
                store.clone(),
                ServerPositionEncoding::Utf16,
                DocumentDiagnosticParams {
                    text_document: text_document(&uri),
                    identifier: None,
                    previous_result_id: None,
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                },
            )
        };
        let closed = pull();
        store.open(
            uri.clone(),
            "mi klama".into(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let old = pull();
        let mut pending = std::pin::pin!(pull());
        assert!(poll_now(pending.as_mut()).is_pending());
        assert!(store.close(&uri));
        store.open(
            uri.clone(),
            "mi ku".into(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        assert_content_modified(&old.await.expect_err("a pull cannot follow a reopen"));
        assert_content_modified(
            &pending
                .await
                .expect_err("pending pull cannot follow a reopen"),
        );
        assert_empty_diagnostic_report(closed.await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_terminal_job_rejects_late_results() {
        let store = DocumentStore::new();
        let uri = Url::parse("file:///late.jbo").unwrap();
        let open = |text: &str| {
            store.open(
                uri.clone(),
                text.into(),
                1,
                no_diagnostics_publisher(),
                PreparedDocumentAnalysis::prepare_indexed,
            );
            store.feature_target(&uri).unwrap()
        };
        let old = open("mi klama");
        let DocumentWait::Ready(first) = store.snapshot_for_features(&old).await else {
            panic!()
        };
        assert!(store.close(&uri));
        let current = open("do klama");
        let DocumentWait::Ready(second) = store.snapshot_for_features(&current).await else {
            panic!()
        };
        store.note_analysis_failure(&uri, old.identity);
        assert!(
            store
                .store_confirmation(&uri, old.identity, 1, first)
                .is_none()
        );
        assert!(matches!(store.classify_bound(&old), DocumentWait::Stale));
        assert!(matches!(
            store.classify_bound(&current),
            DocumentWait::Ready(())
        ));
        store.note_analysis_failure(&uri, current.identity);
        assert!(matches!(
            store.classify_bound(&current),
            DocumentWait::Ready(())
        ));
        assert!(
            store
                .store_confirmation(&uri, current.identity, 1, second)
                .is_none()
        );
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn word_pulls_on_both_sides_of_preparation_leave_grammar_idle() {
        check_edit_demand("mi klma", false, false).await;
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn two_syntax_pulls_share_immediate_grammar() {
        check_edit_demand("mi ku", false, false).await;
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn cancelled_pull_leaves_grammar_idle() {
        check_edit_demand("mi ku", true, false).await;
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn hover_never_demands_grammar_for_a_word_error() {
        check_edit_demand("mi klma", false, true).await;
        check_edit_demand("mi klma", true, true).await;
    }

    #[requires(text == "mi klma" || (text == "mi ku" && !hover))]
    #[ensures(true)]
    async fn check_edit_demand(text: &str, cancel: bool, hover: bool) {
        let _guard = ConfirmationVersionGuard;
        let store = DocumentStore::new();
        let uri = Url::parse("file:///pull-demand.jbo").unwrap();
        store.open(
            uri.clone(),
            "mi klama".into(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        expect_ready(store.diagnostics_for_current(&uri).await, "open");
        let (release, held) = std::sync::mpsc::channel();
        let (ready, prepared) = std::sync::mpsc::channel();
        DEBOUNCE_STARTED.set(Some(ready));
        let (started, mut times) = mpsc::unbounded_channel();
        GRAMMAR_STARTS.replace(Some(started));
        let start = tokio::time::Instant::now();
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: text.into(),
            }],
            ServerPositionEncoding::Utf16,
            no_diagnostics_publisher(),
            move |index, version, token| {
                held.recv().unwrap();
                PreparedDocumentAnalysis::prepare_indexed(index, version, token)
            }
        ));
        let target = store.feature_target(&uri).unwrap();
        // The current-thread executor polls through the first suspension
        // before the test resumes. Preparation must wake the task itself.
        let subscribe = || {
            let store = store.clone();
            let target = target.clone();
            async move {
                let (registered, waiting) = tokio::sync::oneshot::channel();
                let task = tokio::spawn(async move {
                    registered.send(()).unwrap();
                    store.diagnostics_for_target(&target).await
                });
                waiting.await.unwrap();
                task
            }
        };
        let first = subscribe().await;
        let second = if text == "mi ku" && !cancel {
            Some(subscribe().await)
        } else {
            None
        };
        let mut feature = Box::pin(document_hover(
            store.clone(),
            Some(target.clone()),
            ServerPositionEncoding::Utf16,
            hover_at(&uri, 0, 1),
        ));
        if hover {
            assert!(poll_now(feature.as_mut()).is_pending());
        }
        let live = if cancel {
            first.abort();
            assert!(matches!(first.await, Err(error) if error.is_cancelled()));
            drop(feature);
            None
        } else {
            Some((first, feature))
        };
        release.send(()).unwrap();
        wait_for_signal(prepared, "preparation").await;
        if let Some((first, feature)) = live {
            let a = expect_ready(first.await.unwrap(), "first pull");
            let b = expect_ready(
                match second {
                    Some(task) => task.await.unwrap(),
                    None => store.diagnostics_for_target(&target).await,
                },
                "second pull",
            );
            assert!(Arc::ptr_eq(&a, &b));
            assert_eq!(a.snapshot.diagnostics.len(), 1);
            assert_eq!(
                a.phase,
                if text == "mi ku" {
                    PublishedDiagnosticPhase::Confirmed
                } else {
                    PublishedDiagnosticPhase::Morphology
                }
            );
            if hover {
                feature.await.unwrap();
            }
        }
        let immediate = !cancel && text == "mi ku";
        if !immediate {
            assert_eq!(start.elapsed(), Duration::ZERO);
            tokio::time::advance(DEBOUNCE_DELAY).await;
        }
        if text == "mi klma" {
            tokio::task::yield_now().await;
            assert!(times.try_recv().is_err());
            assert!(store.close(&uri));
            return;
        }
        let mut tree = store.lock_documents().documents[&uri].confirmed.subscribe();
        while store.lock_documents().documents[&uri]
            .confirmed_snapshot
            .is_none()
        {
            tree.changed().await.unwrap();
        }
        let expected = if immediate {
            Duration::ZERO
        } else {
            DEBOUNCE_DELAY
        };
        assert_eq!(times.try_recv().unwrap() - start, expected);
        assert!(times.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn alice_hover_and_tokens_precede_grammar() {
        let _guard = ConfirmationVersionGuard;
        let store = DocumentStore::new();
        let uri = Url::parse("file:///chapter.jbo").unwrap();
        store.open(
            uri.clone(),
            "mi klama".into(),
            1,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        expect_ready(store.diagnostics_for_current(&uri).await, "open");
        let chapter = include_str!("../../../tests/fixtures/corpus/alis/texts/full-alice.lojban")
            .split_inclusive('\n')
            .take(179)
            .collect::<String>();
        let text = format!("ku le{}", &chapter[2..]);
        let held = arm_confirmation_hook(false);
        let (ready, prepared) = std::sync::mpsc::channel();
        DEBOUNCE_STARTED.set(Some(ready));
        assert!(store.change(
            &uri,
            2,
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text,
            }],
            ServerPositionEncoding::Utf16,
            no_diagnostics_publisher(),
            PreparedDocumentAnalysis::prepare_indexed
        ));
        let target = store.feature_target(&uri);
        DISPLAY_HOOK.set(Some(Box::new(|| panic!("words started a display walk"))));
        let mut hover = Box::pin(document_hover(
            store.clone(),
            target.clone(),
            ServerPositionEncoding::Utf16,
            hover_at(&uri, 0, 10),
        ));
        assert!(poll_now(hover.as_mut()).is_pending());
        wait_for_signal(prepared, "word commit").await;
        let std::task::Poll::Ready(Ok(Some(card))) = poll_now(hover.as_mut()) else {
            panic!("hover waited for grammar")
        };
        let lsp_types::HoverContents::Markup(markup) = card.contents else {
            panic!()
        };
        assert!(markup.value.contains("selfri"));
        let expected = DocumentSnapshot::new("ku le selfri".into(), 1)
            .hover(10)
            .unwrap();
        assert_eq!(markup.value, expected.markdown);
        assert_eq!(
            card.range,
            Some(Range::new(
                lsp_types::Position::new(0, 6),
                lsp_types::Position::new(0, 12)
            ))
        );
        let mut tokens = Box::pin(document_semantic_tokens(
            store.clone(),
            target.clone(),
            ServerPositionEncoding::Utf16,
            lsp_types::SemanticTokensParams {
                text_document: text_document(&uri),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
        ));
        assert!(matches!(
            poll_now(tokens.as_mut()),
            std::task::Poll::Ready(Ok(Some(_)))
        ));
        assert!(
            CONFIRMATION_HOOK.take().is_some(),
            "word requests started grammar"
        );
        assert!(DISPLAY_HOOK.take().is_some());
        drop(held);
        let params = lsp_types::InlayHintParams {
            text_document: text_document(&uri),
            range: Range::new(
                lsp_types::Position::new(0, 0),
                lsp_types::Position::new(180, 0),
            ),
            work_done_progress_params: Default::default(),
        };
        let hints = || {
            document_inlay_hints(
                store.clone(),
                target.clone(),
                ServerPositionEncoding::Utf16,
                InlayOptions::default(),
                params.clone(),
            )
        };
        let (first, second) = tokio::join!(hints(), hints());
        let first = first.unwrap().unwrap();
        assert_eq!(first.len(), 5078);
        assert_eq!(json!(first), json!(second.unwrap().unwrap()));
    }
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn cancelled_word_waiter_does_not_affect_other_readers() {
        for change in [
            None,
            Some(BoundInvalidation::Change),
            Some(BoundInvalidation::Close),
            Some(BoundInvalidation::CloseReopen),
        ] {
            let store = DocumentStore::new();
            let uri = Url::parse("file:///words.jbo").unwrap();
            let (release, held) = std::sync::mpsc::channel();
            let (started, running) = std::sync::mpsc::channel();
            store.open(
                uri.clone(),
                "mi klama".into(),
                1,
                no_diagnostics_publisher(),
                move |index, version, token| {
                    started.send(()).unwrap();
                    held.recv().unwrap();
                    PreparedDocumentAnalysis::prepare_indexed(index, version, token)
                },
            );
            let target = store.feature_target(&uri).unwrap();
            wait_for_signal(running, "word job").await;
            let mut first = Box::pin(store.words(&target));
            let mut second = Box::pin(store.words(&target));
            assert!(poll_now(first.as_mut()).is_pending());
            assert!(poll_now(second.as_mut()).is_pending());
            drop(first);
            if let Some(change) = change {
                invalidate_bound(&store, &uri, change);
                assert_content_modified(&second.await.unwrap_err());
                let _ = release.send(());
            } else {
                release.send(()).unwrap();
                assert_eq!(second.await.unwrap().version, 1);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn display_jobs_share_success_and_failure_and_retire_with_the_revision() {
        let _guard = ConfirmationVersionGuard;
        for kind in [Projection::Brackets, Projection::Regions] {
            for (change, fail) in [
                (None, false),
                (None, true),
                (Some(BoundInvalidation::Change), false),
                (Some(BoundInvalidation::Close), false),
                (Some(BoundInvalidation::CloseReopen), false),
            ] {
                let store = DocumentStore::new();
                let uri = Url::parse("file:///display.jbo").unwrap();
                store.open(
                    uri.clone(),
                    "mi klama".into(),
                    1,
                    no_diagnostics_publisher(),
                    PreparedDocumentAnalysis::prepare_indexed,
                );
                expect_ready(store.diagnostics_for_current(&uri).await, "open");
                let target = store.feature_target(&uri).unwrap();
                let (release, held) = std::sync::mpsc::channel();
                let (started, running) = std::sync::mpsc::channel();
                DISPLAY_HOOK.set(Some(Box::new(move || {
                    started.send(()).unwrap();
                    held.recv().unwrap();
                    assert!(!fail, "injected display failure");
                })));
                let mut first = Box::pin(store.projection(&target, kind));
                assert!(poll_now(first.as_mut()).is_pending());
                wait_for_signal(running, "display job").await;
                DISPLAY_HOOK.set(Some(Box::new(|| panic!("duplicate display job"))));
                let mut second = Box::pin(store.projection(&target, kind));
                assert!(poll_now(second.as_mut()).is_pending());
                drop(first);
                if let Some(change) = change {
                    invalidate_bound(&store, &uri, change);
                    assert_content_modified(&second.await.unwrap_err());
                    release.send(()).unwrap();
                } else {
                    release.send(()).unwrap();
                    let result = second.await;
                    let again = store.projection(&target, kind).await;
                    if fail {
                        assert_analysis_failed(&result.unwrap_err());
                        assert_analysis_failed(&again.unwrap_err());
                    } else {
                        assert!(Arc::ptr_eq(&result.unwrap(), &again.unwrap()));
                    }
                    assert_eq!(store.words(&target).await.unwrap().version, 1);
                    expect_ready(
                        store.snapshot_for_features(&target).await,
                        "grammar survives",
                    );
                }
                assert!(DISPLAY_HOOK.take().is_some());
                if fail {
                    let other = match kind {
                        Projection::Brackets => Projection::Regions,
                        Projection::Regions => Projection::Brackets,
                    };
                    store
                        .projection(&target, other)
                        .await
                        .expect("independent display");
                }
            }
        }
    }
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn spelling_report_precedes_word_index_and_needs_no_tree() {
        let _guard = ConfirmationVersionGuard;
        let permits = Arc::new(Semaphore::new(1));
        let store = DocumentStore::with_worker_permits(permits.clone());
        let uri = Url::parse("file:///spelling.jbo").unwrap();
        // Hold the only worker slot as soon as the report is published.
        let (sent, mut permit) = mpsc::unbounded_channel();
        let (started, mut grammar) = mpsc::unbounded_channel();
        GRAMMAR_STARTS.replace(Some(started));
        store.open(
            uri.clone(),
            "mi klma".into(),
            1,
            Arc::new(move |_| {
                sent.send(permits.clone().try_acquire_owned().unwrap())
                    .unwrap();
            }),
            PreparedDocumentAnalysis::prepare_indexed,
        );
        let target = store.feature_target(&uri).unwrap();
        let mut words = Box::pin(store.words(&target));
        assert!(poll_now(words.as_mut()).is_pending());
        let held = permit.recv().await.unwrap();
        let report = expect_ready(store.diagnostics_for_target(&target).await, "spelling");
        assert_eq!(report.phase, PublishedDiagnosticPhase::Morphology);
        assert!(poll_now(words.as_mut()).is_pending());
        drop(held);
        assert_eq!(words.await.unwrap().version, 1);
        tokio::time::advance(DEBOUNCE_DELAY).await;
        assert!(grammar.try_recv().is_err());
        assert!(store.close(&uri));
    }
}
