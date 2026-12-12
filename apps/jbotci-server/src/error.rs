//! Stable error codes and messages shared by public adapters.
use bityzba::{invariant, requires};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerErrorCode {
    Busy,
    Deadline,
    Failed,
    OutputLimit,
    OperationLimit,
    MemoryLimit,
}
impl ServerErrorCode {
    pub(crate) const ALL: [Self; 6] = [
        Self::Busy,
        Self::Deadline,
        Self::Failed,
        Self::OutputLimit,
        Self::OperationLimit,
        Self::MemoryLimit,
    ];
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "server_busy",
            Self::Deadline => "work_deadline_exceeded",
            Self::Failed => "work_failed",
            Self::OutputLimit => "output_limit_exceeded",
            Self::OperationLimit => "operation_limit_exceeded",
            Self::MemoryLimit => "memory_limit_exceeded",
        }
    }
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Busy => "The server is busy. Try again later.",
            Self::Deadline => "The operation did not finish before its deadline.",
            Self::Failed => "The operation failed.",
            Self::OutputLimit => "The generated output exceeds the server limit.",
            Self::OperationLimit => "The requested operation exceeds the server limit.",
            Self::MemoryLimit => {
                "The operation exceeded the server memory limit. Try a shorter input."
            }
        }
    }
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Busy | Self::Deadline | Self::MemoryLimit))]
    pub(crate) fn uses_refusal_grace(self) -> bool {
        matches!(self, Self::Busy | Self::Deadline | Self::MemoryLimit)
    }
    #[requires(true)]
    #[ensures(ret.is_client_error() || ret.is_server_error())]
    pub(crate) fn status(self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self {
            Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Self::Deadline => StatusCode::GATEWAY_TIMEOUT,
            Self::Failed => StatusCode::INTERNAL_SERVER_ERROR,
            Self::OutputLimit | Self::OperationLimit | Self::MemoryLimit => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
        }
    }
}
impl From<&crate::work::WorkError> for ServerErrorCode {
    #[requires(true)]
    #[ensures(true)]
    fn from(error: &crate::work::WorkError) -> Self {
        use crate::work::WorkError;
        match error {
            WorkError::OutputLimit => Self::OutputLimit,
            WorkError::Overloaded { .. } | WorkError::WaitTimedOut { .. } => Self::Busy,
            WorkError::TimedOut { .. } => Self::Deadline,
            WorkError::MemoryLimit { .. } => Self::MemoryLimit,
            WorkError::Panicked { .. } => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn work_failures_use_one_public_code_and_message_across_lanes() {
        use crate::work::{WorkError, WorkLane};
        for lane in [WorkLane::Compute, WorkLane::Fetch, WorkLane::Embedding] {
            for error in [
                WorkError::Overloaded { lane },
                WorkError::WaitTimedOut { lane },
            ] {
                let code = ServerErrorCode::from(&error);
                assert_eq!(code, ServerErrorCode::Busy);
                assert_eq!(code.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
                assert_eq!(error.to_string(), "The server is busy. Try again later.");
            }
            assert_eq!(
                ServerErrorCode::from(&WorkError::TimedOut { lane }),
                ServerErrorCode::Deadline
            );
            assert_eq!(
                ServerErrorCode::from(&WorkError::Panicked { lane }),
                ServerErrorCode::Failed
            );
            if lane != WorkLane::Fetch {
                let error = WorkError::MemoryLimit { lane };
                let code = ServerErrorCode::from(&error);
                assert_eq!(code, ServerErrorCode::MemoryLimit);
                assert_eq!(code.as_str(), "memory_limit_exceeded");
                assert_eq!(code.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
                assert!(code.uses_refusal_grace());
                assert_eq!(
                    error.to_string(),
                    "The operation exceeded the server memory limit. Try a shorter input."
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn all_contains_every_public_error_exactly_once() {
        let mut codes = ServerErrorCode::ALL;
        codes.sort_by_key(|code| code.as_str());
        assert!(
            codes
                .windows(2)
                .all(|pair| pair[0].as_str() != pair[1].as_str())
        );
        assert_eq!(ServerErrorCode::ALL.len(), 6);
        assert!(!ServerErrorCode::Failed.uses_refusal_grace());
        assert!(!ServerErrorCode::OutputLimit.uses_refusal_grace());
        assert!(!ServerErrorCode::OperationLimit.uses_refusal_grace());
    }
}
