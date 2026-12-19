//! Byte budgets shared by renderers and server adapters.
mod bytes;
mod capacity;
mod json_text;
mod request;
mod text;
#[cfg(any(test, feature = "test_work_counter"))]
mod work_counter;
pub use bytes::*;
pub(crate) use capacity::CapacityRoot;
pub use capacity::{CapacityReservation, CapacityReservationError, CapacitySnapshot};
pub use json_text::{
    JsonOutput, bounded_json_with_text_budget, bounded_json_with_text_budget_in_request,
    check_json_text_budget, check_json_text_budget_with_budget,
};
pub use request::RequestOutput;
pub use text::{TextBuffer, TextPiece, TextScope};
#[cfg(any(test, feature = "test_work_counter"))]
pub use work_counter::{WorkCounter, WorkCounterGuard};

use bityzba::{invariant, requires};

/// Separate limits for human text and an intermediate serialized projection.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderLimits {
    pub text: ByteLimit,
    pub projection: ByteLimit,
}
impl RenderLimits {
    #[requires(true)]
    #[ensures(ret.text == text && ret.projection == projection)]
    pub fn new(text: ByteLimit, projection: ByteLimit) -> Self {
        Self { text, projection }
    }
}
