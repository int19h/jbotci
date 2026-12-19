//! One request's logical output accounts and shared live-capacity root.
use crate::{
    ByteLimit, CapacityReservation, CapacityReservationError, CapacityRoot, CapacitySnapshot,
    OutputBudget, RenderLimits, TextScope,
};
#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use std::alloc::Layout;
use std::sync::{Arc, atomic::AtomicBool};

#[invariant(true)]
#[derive(Debug, Clone)]
pub struct RequestOutput {
    text: OutputBudget,
    projection: OutputBudget,
    response: OutputBudget,
    capacity: std::sync::Arc<CapacityRoot>,
    text_failed: Arc<AtomicBool>,
}

impl RequestOutput {
    #[requires(true)]
    #[ensures(ret.text().limit() == limits.text && ret.projection().limit() == limits.projection && ret.response().limit() == response)]
    pub fn new(limits: RenderLimits, response: ByteLimit) -> Self {
        let capacity = CapacityRoot::new();
        Self {
            text: OutputBudget::with_capacity(limits.text, &capacity),
            projection: OutputBudget::with_capacity(limits.projection, &capacity),
            response: OutputBudget::with_capacity(response, &capacity),
            capacity,
            text_failed: Arc::new(AtomicBool::new(false)),
        }
    }

    #[requires(true)]
    #[ensures(ret.text().limit() == limit)]
    pub fn for_text(limit: ByteLimit) -> Self {
        Self::new(RenderLimits::new(limit, limit), limit)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn text(&self) -> OutputBudget {
        self.text.clone()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn text_scope(&self) -> TextScope {
        TextScope::from_budget(self.text(), Arc::clone(&self.text_failed))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn projection(&self) -> OutputBudget {
        self.projection.clone()
    }

    /// An independent logical debit on this request's shared capacity root.
    #[requires(true)]
    #[ensures(ret.limit() == limit)]
    pub fn account(&self, limit: ByteLimit) -> OutputBudget {
        OutputBudget::with_capacity(limit, &self.capacity)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn response(&self) -> OutputBudget {
        self.response.clone()
    }

    /// Track one requested layout. Compatibility mode imposes no new ceiling.
    #[requires(true)]
    #[ensures(true)]
    pub fn reserve_capacity(
        &self,
        layout: Layout,
    ) -> Result<CapacityReservation, CapacityReservationError> {
        self.capacity.reserve(layout)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn capacity(&self) -> CapacitySnapshot {
        self.capacity.snapshot()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sibling_streams_share_text_and_capacity_roots() {
        let request = RequestOutput::for_text(ByteLimit::new(5).unwrap());
        let mut stdout = request.text().writer();
        let mut stderr = request.text().writer();
        stdout.write_all(b"abc").unwrap();
        stderr.write_all(b"de").unwrap();
        assert_eq!(request.text().remaining(), 0);
        assert!(stdout.write_all(b"x").is_err());
        assert_eq!(stderr.as_bytes(), b"de");
        let stdout = stdout.into_output();
        let stderr = stderr.into_output();
        assert!(request.capacity().current >= 5);
        drop(stdout);
        drop(stderr);
        assert_eq!(request.capacity().current, 0);
        assert_eq!(request.text().used(), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_text_document_rejects_every_scope_and_destination() {
        let request = RequestOutput::for_text(ByteLimit::new(2).unwrap());
        let first = request.text_scope();
        let mut output = first.buffer_with("ab");
        output.push_str("x");
        assert!(first.is_exceeded());
        let piece = output.into_text_piece();
        assert!(request.clone().text_scope().finish_piece(piece).is_err());

        let first = request.text_scope();
        let mut output = first.buffer_with("ab");
        output.push_str("x");
        let piece = output.into_text_piece();
        let second = request.text_scope();
        let mut destination = second.buffer();
        destination.append(piece);
        assert!(second.finish_piece(destination.into_text_piece()).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failed_pieces_cannot_move_into_another_document() {
        for early in [false, true] {
            let source = RequestOutput::for_text(ByteLimit::new(2).unwrap());
            let destination = RequestOutput::for_text(ByteLimit::new(6).unwrap());
            let source_scope = source.text_scope();
            let destination_scope = destination.text_scope();
            let mut source_buffer = source_scope.buffer_with("ab");
            let mut destination_buffer = destination_scope.buffer_with("Q");
            let piece = if early {
                let piece = source_buffer.take_text_piece();
                source_buffer.push_str("x");
                piece
            } else {
                source_buffer.push_str("x");
                source_buffer.into_text_piece()
            };
            destination_buffer.append(piece);
            assert!(destination_scope.is_exceeded());
            assert_eq!(&*destination_buffer, "Q");
            assert!(
                destination_scope
                    .finish_piece(destination_buffer.into_text_piece())
                    .is_err()
            );
        }
    }

    #[test]
    #[should_panic]
    #[requires(true)]
    #[ensures(true)]
    fn failed_piece_cannot_convert_to_output() {
        let request = RequestOutput::for_text(ByteLimit::new(2).unwrap());
        let scope = request.text_scope();
        let mut buffer = scope.buffer_with("ab");
        buffer.push_str("x");
        let _ = buffer.into_text_piece().into_output();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_remaining_accepts_an_empty_piece_and_rejects_a_nonempty_one() {
        let request = RequestOutput::for_text(ByteLimit::new(1).unwrap());
        let mut output = request.text().writer();
        output.write_all(b"x").unwrap();
        output.write_all(b"").unwrap();
        assert!(output.write_all(b"y").is_err());
        assert_eq!(request.text().used(), 1);
    }
}
