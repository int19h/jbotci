//! Request identity and safe diagnostics for internal failures.
use std::backtrace::Backtrace;
use std::fmt;
use std::future::Future;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};

pub(crate) const REFERENCE_ALPHABET: &[u8] = b"34679ACDEFGHJKMNPQRTUVWXY";

/// Fixed diagnostics that never contain request text.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cause {
    Panic,
    WorkerLost,
    EncodingFailed,
    DeliveryFailed,
    PageMetadataFailed,
    PictureFailed,
    ParsingFailed,
    MorphologyFailed,
    BookFailed,
    WordBuildingFailed,
    InternalFailure,
    IndexStale,
    IndexMissing,
    IndexDamaged,
    ModelUnavailable,
}

impl Cause {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn is_search_unavailable(self) -> bool {
        matches!(
            self,
            Self::IndexStale | Self::IndexMissing | Self::IndexDamaged | Self::ModelUnavailable
        )
    }
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Background,
    PageCukta,
    PageVlacku,
    PageGentufa,
    PageGimfihi,
    PageSettings,
    ApiHealth,
    ApiGentufa,
    ApiGimfihi,
    Mcp,
    McpCukta,
    McpVlacku,
    McpGentufa,
    McpVlasei,
    McpJvozba,
    McpGimfihi,
    Discord,
    DiscordGentufa,
    DiscordVlasei,
    DiscordVlatai,
    DiscordVlacku,
    DiscordCukta,
    DiscordJvozba,
    DiscordGimfihi,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn discord_operation(tool: crate::discord::request::DiscordTool) -> Operation {
    use crate::discord::request::DiscordTool;
    match tool {
        DiscordTool::Gentufa => Operation::DiscordGentufa,
        DiscordTool::Vlasei => Operation::DiscordVlasei,
        DiscordTool::Vlatai => Operation::DiscordVlatai,
        DiscordTool::Vlacku => Operation::DiscordVlacku,
        DiscordTool::Cukta => Operation::DiscordCukta,
        DiscordTool::Jvozba => Operation::DiscordJvozba,
        DiscordTool::Gimfihi => Operation::DiscordGimfihi,
    }
}

#[invariant(reference.iter().all(|byte| REFERENCE_ALPHABET.contains(byte)))]
#[derive(Clone, Debug)]
pub(crate) struct FailureContext {
    pub(crate) operation: Operation,
    reference: [u8; 8],
    // A panic hook and the response for that panic share this flag. The hook
    // writes the line first, so the response must not write it a second time.
    logged: Arc<AtomicBool>,
}

impl FailureContext {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(operation: Operation) -> Self {
        let radix = REFERENCE_ALPHABET.len() as u64;
        let mut random = rand::random_range(0..radix.pow(8));
        let mut reference = [0; 8];
        for byte in &mut reference {
            *byte = REFERENCE_ALPHABET[(random % radix) as usize];
            random /= radix;
        }
        new!(FailureContext {
            operation,
            reference,
            logged: Arc::new(AtomicBool::new(false))
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == 8)]
    pub(crate) fn reference(&self) -> &str {
        std::str::from_utf8(&self.reference).expect("reference alphabet is ASCII")
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn with_operation(self, operation: Operation) -> Self {
        self.with_data(data! { operation: operation })
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn message(code: crate::error::ServerErrorCode) -> String {
    if code == crate::error::ServerErrorCode::Failed {
        let context = current();
        failure_text(context.reference())
    } else {
        code.message().to_owned()
    }
}

#[requires(reference.len() == 8)]
#[ensures(!ret.is_empty())]
pub(crate) fn failure_text(reference: &str) -> String {
    format!("The operation failed. Reference: {reference}.")
}

#[requires(true)]
#[ensures(true)]
#[track_caller]
pub(crate) fn record(code: crate::error::ServerErrorCode) {
    if code == crate::error::ServerErrorCode::Failed {
        log(current(), Cause::InternalFailure, None);
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn search_advice() -> String {
    format!(
        "Meaning search is not available now. Word search still works. Reference: {}.",
        current().reference()
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn embedding_cause(error: &jbotci_embeddings::EmbeddingError) -> Cause {
    use jbotci_embeddings::{EmbeddingError, SearchIndexFailure};
    match error {
        EmbeddingError::SearchIndex {
            kind: SearchIndexFailure::Stale,
            ..
        } => Cause::IndexStale,
        EmbeddingError::SearchIndex {
            kind: SearchIndexFailure::Missing,
            ..
        }
        | EmbeddingError::MissingCompatiblePack { .. } => Cause::IndexMissing,
        EmbeddingError::SearchIndex {
            kind: SearchIndexFailure::Damaged,
            ..
        }
        | EmbeddingError::InvalidIndex { .. } => Cause::IndexDamaged,
        _ => Cause::ModelUnavailable,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn embedding_load_cause(error: &jbotci_cli::ToolEmbeddingLoadError) -> Cause {
    error
        .0
        .downcast_ref::<jbotci_embeddings::EmbeddingError>()
        .map(embedding_cause)
        .unwrap_or(Cause::ModelUnavailable)
}

tokio::task_local! { static REQUEST: FailureContext; }

#[requires(true)]
#[ensures(true)]
pub(crate) async fn scope<T>(context: FailureContext, future: impl Future<Output = T>) -> T {
    REQUEST.scope(context, future).await
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn request_scope(
    axum::extract::Extension(state): axum::extract::Extension<std::sync::Arc<crate::AppState>>,
    request: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> axum::http::Response<axum::body::Body> {
    use jbotci_web_core::WebRoute;
    let path = crate::strip_base_path(request.uri().path(), &state.base_path)
        .unwrap_or_else(|| request.uri().path().to_owned());
    let operation = match path.as_str() {
        "/api/health" => Operation::ApiHealth,
        "/api/gentufa" => Operation::ApiGentufa,
        "/api/gimfihi" => Operation::ApiGimfihi,
        "/mcp" => Operation::Mcp,
        "/discord" => Operation::Discord,
        _ => match crate::parse_web_route(&path, "") {
            WebRoute::Cukta(_) => Operation::PageCukta,
            WebRoute::Vlacku(_) => Operation::PageVlacku,
            WebRoute::Gentufa(_) => Operation::PageGentufa,
            WebRoute::Gimfihi(_) => Operation::PageGimfihi,
            WebRoute::Settings => Operation::PageSettings,
        },
    };
    let mut response = scope(FailureContext::new(operation), next.run(request)).await;
    response.headers_mut().insert(
        axum::http::header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    response
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn current() -> FailureContext {
    REQUEST
        .try_with(Clone::clone)
        .unwrap_or_else(|_| FailureContext::new(Operation::Background))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn in_worker<T>(context: FailureContext, f: impl FnOnce() -> T) -> T {
    REQUEST.sync_scope(context, f)
}

#[requires(true)]
#[ensures(true)]
#[track_caller]
pub(crate) fn log(
    context: FailureContext,
    cause: Cause,
    crash: Option<&std::panic::PanicHookInfo<'_>>,
) {
    if context.logged.swap(true, Ordering::Relaxed) && crash.is_none() {
        return;
    }
    #[invariant(true)]
    struct Detail<'a>(Option<&'a std::panic::PanicHookInfo<'a>>);
    impl fmt::Display for Detail<'_> {
        #[requires(true)]
        #[ensures(true)]
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            if let Some(info) = self.0 {
                if let Some(location) = info.location() {
                    write!(
                        f,
                        " at {}:{}:{}",
                        location.file(),
                        location.line(),
                        location.column()
                    )?;
                }
                if let Some(message) = info.payload().downcast_ref::<&'static str>() {
                    write!(f, " panic={message:?}")?;
                }
                write!(f, " backtrace={:?}", Backtrace::force_capture())?;
            }
            Ok(())
        }
    }
    let location = std::panic::Location::caller();
    let place = if crash.is_none() {
        format!(
            " at {}:{}:{}",
            location.file(),
            location.line(),
            location.column()
        )
    } else {
        String::new()
    };
    eprintln!(
        "operation={:?} error={:?} version={} reference={}{}{}",
        context.operation,
        cause,
        env!("CARGO_PKG_VERSION"),
        context.reference(),
        place,
        Detail(crash)
    );
}

#[requires(true)]
#[ensures(true)]
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| log(current(), Cause::Panic, Some(info))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn panic_hook_redacts_owned_messages_and_keeps_reference() {
        const CHILD: &str = "JBOTCI_FAILURE_HOOK_CHILD";
        const SECRET: &str = "marked-private-word-1637";
        if std::env::var_os(CHILD).is_some() {
            install_panic_hook();
            let context = FailureContext::new(Operation::ApiGentufa);
            let reference = context.reference().to_owned();
            let _ = std::panic::catch_unwind(|| {
                in_worker(context, || std::panic::panic_any(SECRET.to_owned()))
            });
            println!("Reference: {reference}.");
            return;
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "failure::tests::panic_hook_redacts_owned_messages_and_keeps_reference",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        let stdout = String::from_utf8(child.stdout).unwrap();
        let stderr = String::from_utf8(child.stderr).unwrap();
        assert!(!stdout.contains(SECRET));
        assert!(!stderr.contains(SECRET));
        let reference = stdout
            .split("Reference: ")
            .nth(1)
            .unwrap()
            .split('.')
            .next()
            .unwrap();
        assert_eq!(reference.len(), 8);
        assert!(stderr.contains(&format!("reference={reference}")));
        assert!(stderr.contains("operation=ApiGentufa error=Panic"));
        assert!(stderr.contains("backtrace="));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn formatting_failure_does_not_log() {
        const CHILD: &str = "JBOTCI_FORMAT_FAILURE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let context = FailureContext::new(Operation::Discord);
            in_worker(context, || {
                let error = crate::work::WorkError::Panicked {
                    lane: crate::work::WorkLane::Compute,
                };
                assert!(error.to_string().contains("Reference:"));
                let discord = crate::discord::operations::OperationError::Internal {
                    message: "private".to_owned(),
                    cause: Cause::InternalFailure,
                };
                assert!(discord.to_string().contains("Reference:"));
            });
            return;
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "failure::tests::formatting_failure_does_not_log",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(child.status.success());
        assert!(
            child.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_context_is_restored_on_unwind() {
        let previous = FailureContext::new(Operation::Mcp);
        let inner = FailureContext::new(Operation::ApiGentufa);
        in_worker(previous.clone(), || {
            let _ = std::panic::catch_unwind(|| in_worker(inner, || panic!("worker guard test")));
            assert_eq!(current().reference(), previous.reference());
        });
        assert_eq!(current().operation, Operation::Background);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn directly_formatted_work_failure_keeps_the_request_reference() {
        let context = FailureContext::new(Operation::Discord);
        let reference = context.reference().to_owned();
        in_worker(context, || {
            let error = crate::work::WorkError::Panicked {
                lane: crate::work::WorkLane::Fetch,
            };
            assert_eq!(
                error.to_string(),
                format!("The operation failed. Reference: {reference}.")
            );
        });
    }
}
