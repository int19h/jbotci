//! Bounded text preparation for renderers with infallible formatting callbacks.
use crate::{
    ByteLimit, CapacityReservation, ChargeGuard, OutputBudget, OutputLimitError, OutputPiece,
};
use bityzba::{data, invariant, requires};
use std::alloc::Layout;
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// All buffers and finished pieces share one logical allowance. One failure rejects the render.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct TextScope {
    budget: OutputBudget,
    failed: Arc<AtomicBool>,
}
impl TextScope {
    #[requires(true)]
    #[ensures(ret.limit() == limit)]
    pub fn new(limit: ByteLimit) -> Self {
        Self::from_budget(OutputBudget::new(limit), Arc::new(AtomicBool::new(false)))
    }

    #[requires(true)]
    #[ensures(ret.limit() == old(budget.limit()))]
    pub(crate) fn from_budget(budget: OutputBudget, failed: Arc<AtomicBool>) -> Self {
        Self { budget, failed }
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn is_exceeded(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    #[requires(true)]
    #[ensures(ret == self.budget.limit())]
    pub fn limit(&self) -> ByteLimit {
        self.budget.limit()
    }
    #[requires(true)]
    #[ensures(self.is_exceeded())]
    pub fn reject(&self) {
        self.failed.store(true, Ordering::Release);
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn buffer(&self) -> TextBuffer {
        TextBuffer {
            scope: self.clone(),
            piece: Some(TextPiece::from_data(data!(TextPiece {
                text: String::new(),
                charge: self.budget.guard(),
                reservation: None,
                failed: Arc::clone(&self.failed),
            }))),
        }
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn buffer_with(&self, text: &str) -> TextBuffer {
        let mut output = self.buffer();
        output.push_str(text);
        output
    }
    #[requires(true)]
    #[ensures(ret.len() <= self.limit().get())]
    pub fn format(&self, arguments: fmt::Arguments<'_>) -> String {
        if self.failed.load(Ordering::Acquire) {
            return String::new();
        }
        let mut output = self.buffer();
        if fmt::write(&mut output, arguments).is_err() {
            self.failed.store(true, Ordering::Release);
        }
        output.into_piece()
    }
    #[requires(true)]
    #[ensures(ret.len() <= self.limit().get())]
    pub fn copy(&self, text: &str) -> String {
        let mut output = self.buffer();
        output.push_str(text);
        output.into_piece()
    }
    #[requires(true)]
    #[ensures(ret.len() <= self.limit().get())]
    pub fn repeat(&self, text: &str, count: usize) -> String {
        if self.is_exceeded() || text.is_empty() || count == 0 {
            return String::new();
        }
        let mut output = self.buffer();
        if text
            .len()
            .checked_mul(count)
            .is_none_or(|bytes| bytes > self.limit().get())
        {
            self.failed.store(true, Ordering::Release);
        } else {
            for _ in 0..count {
                output.push_str(text);
            }
        }
        output.into_piece()
    }
    #[requires(true)]
    #[ensures(ret.len() <= self.limit().get())]
    pub fn join<T: AsRef<str>>(
        &self,
        pieces: impl IntoIterator<Item = T>,
        separator: &str,
    ) -> String {
        let mut output = self.buffer();
        let mut pieces = pieces.into_iter();
        let mut first = true;
        while !self.is_exceeded() {
            let Some(piece) = pieces.next() else {
                break;
            };
            if !first {
                output.push_str(separator);
            }
            first = false;
            output.push_str(piece.as_ref());
        }
        output.into_piece()
    }
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| text.len() <= self.limit().get()) || ret.is_err())]
    pub fn finish(&self, text: String) -> Result<String, OutputLimitError> {
        if self.failed.load(Ordering::Acquire) {
            Err(OutputLimitError {
                limit: self.limit(),
            })
        } else {
            self.budget.charge(text.len()).map(|()| text)
        }
    }

    #[requires(piece.charge.same_account(&self.budget.guard()))]
    #[ensures(true)]
    pub fn finish_piece(&self, piece: TextPiece) -> Result<TextPiece, OutputLimitError> {
        if self.is_exceeded() || piece.is_failed() {
            Err(OutputLimitError {
                limit: self.limit(),
            })
        } else {
            Ok(piece)
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| text.len() <= self.limit().get()) || ret.is_err())]
    pub fn finish_intermediate(&self, text: String) -> Result<String, OutputLimitError> {
        if self.failed.load(Ordering::Acquire) || text.len() > self.limit().get() {
            Err(OutputLimitError {
                limit: self.limit(),
            })
        } else {
            Ok(text)
        }
    }
}

#[invariant(charge.bytes() == text.len())]
#[derive(Debug)]
pub struct TextPiece {
    text: String,
    charge: ChargeGuard,
    reservation: Option<CapacityReservation>,
    failed: Arc<AtomicBool>,
}

impl TextPiece {
    #[requires(true)]
    #[ensures(ret == self.failed.load(Ordering::Acquire))]
    fn is_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    #[requires(true)]
    #[ensures(ret == self.text.len())]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    #[requires(true)]
    #[ensures(ret == self.text.is_empty())]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn into_string(self) -> String {
        let data = self.into_data();
        data.charge.commit();
        data.text
    }

    #[requires(!self.failed.load(Ordering::Acquire))]
    #[ensures(true)]
    pub fn into_output(self) -> OutputPiece {
        let data = self.into_data();
        OutputPiece::from_owned(data.text.into_bytes(), data.charge, data.reservation)
    }
}

/// The optional piece closes a buffer after a panic without copying its text.
#[invariant(true)]
#[derive(Debug)]
pub struct TextBuffer {
    scope: TextScope,
    piece: Option<TextPiece>,
}
impl TextBuffer {
    /// ```compile_fail,E0308
    /// use jbotci_budget::{ByteLimit, TextScope};
    /// let scope = TextScope::new(ByteLimit::new(8).unwrap());
    /// let mut buffer = scope.buffer();
    /// let piece = scope.buffer().into_text_piece();
    /// buffer.push_str(&piece);
    /// ```
    #[requires(true)]
    #[ensures(true)]
    pub fn push_str(&mut self, text: &str) {
        if self.scope.failed.load(Ordering::Acquire) {
            return;
        }
        let Some(piece) = self.piece.take() else {
            self.scope.failed.store(true, Ordering::Release);
            return;
        };
        let mut piece = piece.into_data();
        let result = (|| {
            piece.charge.grow(text.len())?;
            if let Err(error) = reserve_text(
                &mut piece.text,
                &self.scope.budget,
                &mut piece.reservation,
                text.len(),
            ) {
                piece.charge.shrink(text.len());
                return Err(error);
            }
            piece.text.push_str(text);
            Ok(())
        })();
        if result.is_err() {
            self.scope.failed.store(true, Ordering::Release);
        }
        self.piece = Some(TextPiece::from_data(piece));
    }
    /// ```compile_fail,E0308
    /// use jbotci_budget::{ByteLimit, OutputBudget, TextScope};
    /// let scope = TextScope::new(ByteLimit::new(8).unwrap());
    /// let budget = OutputBudget::new(ByteLimit::new(8).unwrap());
    /// let mut buffer = scope.buffer();
    /// buffer.append(budget.writer().into_output());
    /// ```
    #[requires(true)]
    #[ensures(true)]
    pub fn append(&mut self, incoming: TextPiece) {
        if self.scope.failed.load(Ordering::Acquire) {
            return;
        }
        if incoming.is_failed() {
            self.scope.reject();
            return;
        }
        let Some(piece) = self.piece.take() else {
            self.scope.failed.store(true, Ordering::Release);
            return;
        };
        let mut piece = piece.into_data();
        let mut incoming = incoming.into_data();
        let same_account = piece.charge.same_account(&incoming.charge);
        let result = (|| {
            if !same_account {
                piece.charge.grow(incoming.text.len())?;
            }
            if piece.text.is_empty()
                && (same_account || incoming.text.capacity() <= self.scope.limit().get())
            {
                piece.text = incoming.text;
                piece.reservation = incoming.reservation;
            } else {
                if let Err(error) = reserve_text(
                    &mut piece.text,
                    &self.scope.budget,
                    &mut piece.reservation,
                    incoming.text.len(),
                ) {
                    if !same_account {
                        piece.charge.shrink(incoming.text.len());
                    }
                    return Err(error);
                }
                piece.text.push_str(&incoming.text);
            }
            if same_account {
                piece.charge.absorb(&mut incoming.charge);
            }
            Ok(())
        })();
        if result.is_err() {
            self.scope.failed.store(true, Ordering::Release);
        }
        self.piece = Some(TextPiece::from_data(piece));
    }

    #[requires(self.piece.as_ref().is_some_and(|piece| initial_len <= piece.text.len() && initial_charge <= piece.charge.bytes()))]
    #[ensures(self.piece.as_ref().is_some_and(|piece| piece.text.len() == initial_len && piece.charge.bytes() == initial_charge))]
    fn rollback(&mut self, initial_len: usize, initial_charge: usize) {
        let Some(piece) = self.piece.take() else {
            return;
        };
        let mut piece = piece.into_data();
        piece.text.truncate(initial_len);
        piece.charge.shrink(piece.charge.bytes() - initial_charge);
        self.piece = Some(TextPiece::from_data(piece));
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn push_fmt(&mut self, arguments: fmt::Arguments<'_>) {
        if self.scope.is_exceeded() {
            return;
        }
        let Some(piece) = self.piece.as_ref() else {
            self.scope.reject();
            return;
        };
        let initial_len = piece.text.len();
        let initial_charge = piece.charge.bytes();
        if fmt::write(self, arguments).is_err() {
            self.rollback(initial_len, initial_charge);
            self.scope.failed.store(true, Ordering::Release);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn push_repeat(&mut self, text: &str, count: usize) {
        if self.scope.is_exceeded() || text.is_empty() || count == 0 {
            return;
        }
        let Some(bytes) = text
            .len()
            .checked_mul(count)
            .filter(|bytes| *bytes <= self.scope.limit().get())
        else {
            self.scope.reject();
            return;
        };
        let Some(piece) = self.piece.take() else {
            self.scope.reject();
            return;
        };
        let mut piece = piece.into_data();
        let result = (|| {
            piece.charge.grow(bytes)?;
            if let Err(error) = reserve_text(
                &mut piece.text,
                &self.scope.budget,
                &mut piece.reservation,
                bytes,
            ) {
                piece.charge.shrink(bytes);
                return Err(error);
            }
            for _ in 0..count {
                piece.text.push_str(text);
            }
            Ok(())
        })();
        if result.is_err() {
            self.scope.reject();
        }
        self.piece = Some(TextPiece::from_data(piece));
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn push_join<T: AsRef<str>>(
        &mut self,
        pieces: impl IntoIterator<Item = T>,
        separator: &str,
    ) {
        if self.scope.is_exceeded() {
            return;
        }
        let Some(piece) = self.piece.as_ref() else {
            self.scope.reject();
            return;
        };
        let initial_len = piece.text.len();
        let initial_charge = piece.charge.bytes();
        let mut pieces = pieces.into_iter();
        let mut first = true;
        while !self.scope.is_exceeded() {
            let Some(piece) = pieces.next() else {
                break;
            };
            if !first {
                self.push_str(separator);
            }
            first = false;
            self.push_str(piece.as_ref());
        }
        if self.scope.is_exceeded() {
            self.rollback(initial_len, initial_charge);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn push(&mut self, character: char) {
        let mut bytes = [0; 4];
        self.push_str(character.encode_utf8(&mut bytes));
    }
    #[requires(true)]
    #[ensures(ret.len() <= old(self.scope.limit().get()))]
    pub fn into_text_piece(mut self) -> TextPiece {
        self.piece.take().unwrap_or_else(|| {
            TextPiece::from_data(data!(TextPiece {
                text: String::new(),
                charge: self.scope.budget.guard(),
                reservation: None,
                failed: Arc::clone(&self.scope.failed),
            }))
        })
    }
    #[requires(true)]
    #[ensures(ret.len() <= old(self.scope.limit().get()))]
    pub fn into_piece(self) -> String {
        self.into_text_piece().into_data().text
    }
    #[requires(self.piece.is_some())]
    #[ensures(true)]
    pub fn scope(&self) -> TextScope {
        self.scope.clone()
    }
    #[requires(self.piece.is_some())]
    #[ensures(true)]
    pub fn take_text_piece(&mut self) -> TextPiece {
        let replacement = self.scope.buffer();
        std::mem::replace(self, replacement).into_text_piece()
    }
    #[requires(self.piece.is_some())]
    #[ensures(true)]
    pub fn take_piece(&mut self) -> String {
        let replacement = self.scope.buffer();
        std::mem::replace(self, replacement).into_piece()
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn pop(&mut self) -> Option<char> {
        let piece = self.piece.take()?;
        let mut piece = piece.into_data();
        let character = piece.text.pop();
        if let Some(character) = character {
            piece.charge.shrink(character.len_utf8());
        }
        self.piece = Some(TextPiece::from_data(piece));
        character
    }
}
impl std::ops::Deref for TextBuffer {
    type Target = str;
    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &str {
        self.piece.as_ref().map_or("", |piece| piece.text.as_str())
    }
}
impl fmt::Write for TextBuffer {
    #[requires(true)]
    #[ensures(true)]
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push_str(text);
        if self.scope.failed.load(Ordering::Acquire) {
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}
impl fmt::Display for TextBuffer {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self)
    }
}
impl AsRef<str> for TextBuffer {
    #[requires(true)]
    #[ensures(true)]
    fn as_ref(&self) -> &str {
        self
    }
}

#[requires(text.capacity() <= budget.limit().get() && additional <= budget.limit().get() - text.len())]
#[ensures(ret.is_ok() -> text.capacity() <= budget.limit().get())]
fn reserve_text(
    text: &mut String,
    budget: &OutputBudget,
    reservation: &mut Option<CapacityReservation>,
    additional: usize,
) -> Result<(), OutputLimitError> {
    let needed = text.len() + additional;
    if needed > text.capacity() {
        let capacity = needed
            .max(text.capacity().saturating_mul(2))
            .min(budget.limit().get());
        let next = Layout::array::<u8>(capacity)
            .ok()
            .and_then(|layout| budget.reserve_capacity(layout).ok())
            .ok_or(OutputLimitError {
                limit: budget.limit(),
            })?;
        text.try_reserve_exact(capacity - text.len())
            .map_err(|_| OutputLimitError {
                limit: budget.limit(),
            })?;
        *reservation = Some(next);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_text_refuses_an_overflow_without_a_truncated_success() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut parent = scope.buffer();
        parent.push_str("a");
        parent.push_str(&scope.format(format_args!("{}", "😀")));
        assert_eq!(scope.finish(parent.into_piece()).unwrap(), "a😀");
        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let mut parent = scope.buffer();
        parent.push_str("a");
        parent.push_str(&scope.format(format_args!("{}", "😀")));
        assert!(scope.finish(parent.into_piece()).is_err());
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_temporary_rejects_the_whole_render() {
        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let _temporary = scope.copy("12345");
        let mut parent = scope.buffer();
        parent.push_str("ok");
        assert!(scope.finish(parent.into_piece()).is_err());
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn joining_charges_utf8_separators() {
        let scope = TextScope::new(ByteLimit::new(6).unwrap());
        assert_eq!(scope.finish(scope.join(["a", "b"], "😀")).unwrap(), "a😀b");
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        assert!(scope.finish(scope.join(["a", "b"], "😀")).is_err());
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn removing_a_character_preserves_the_exact_utf8_boundary() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut text = scope.buffer();
        text.push_str("ab\\");
        assert_eq!(text.pop(), Some('\\'));
        text.push('…');
        assert_eq!(scope.finish(text.into_piece()).unwrap(), "ab…");
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn joining_stops_requesting_pieces_after_the_first_overflow() {
        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let pieces = (0..).map(|index| {
            assert!(
                index < 3,
                "the renderer requested a piece after its budget failed"
            );
            "ab"
        });
        assert!(scope.finish(scope.join(pieces, "")).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn finished_siblings_share_one_allowance_and_rejected_write_is_atomic() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let stdout = scope.finish(scope.copy("abc")).unwrap();
        {
            let mut rejected = scope.buffer();
            rejected.push_str("de");
            rejected.push_str("x");
            assert!(scope.is_exceeded());
        }
        assert!(scope.finish(scope.copy("de")).is_err());
        drop(stdout);

        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let _stdout = scope.finish(scope.copy("abc")).unwrap();
        let _stderr = scope.finish(scope.copy("de")).unwrap();
        assert!(scope.finish(String::new()).is_ok());
        assert!(scope.finish(scope.copy("x")).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exhaustive_sequences_conserve_two_accounts() {
        #[requires(ops.len() == 7)]
        #[ensures(true)]
        fn run(ops: &[u8]) {
            let a = TextScope::new(ByteLimit::new(6).unwrap());
            let b = TextScope::new(ByteLimit::new(6).unwrap());
            let mut buffers = Vec::new();
            let mut pieces = Vec::new();
            let mut committed = [0usize; 2];
            for op in ops {
                match op {
                    0 => buffers.push(a.buffer()),
                    1 => buffers.push(b.buffer()),
                    2 => {
                        if let Some(buffer) = buffers.last_mut() {
                            buffer.push_str("xy");
                        }
                    }
                    3 => {
                        if let Some(buffer) = buffers.last_mut() {
                            buffer.pop();
                        }
                    }
                    4 => {
                        if let Some(buffer) = buffers.pop() {
                            pieces.push(buffer.into_text_piece());
                        }
                    }
                    5 => {
                        if let (Some(piece), Some(buffer)) = (pieces.pop(), buffers.last_mut()) {
                            buffer.append(piece);
                        }
                    }
                    6 => {
                        pieces.pop();
                    }
                    7 => {
                        buffers.pop();
                    }
                    8 => {
                        if let Some(piece) = pieces.pop() {
                            let which = if piece.charge.same_account(&a.budget.guard()) {
                                0
                            } else {
                                assert!(piece.charge.same_account(&b.budget.guard()));
                                1
                            };
                            committed[which] += piece.len();
                            piece.into_string();
                        }
                    }
                    _ => unreachable!(),
                }
                for (which, scope) in [&a, &b].into_iter().enumerate() {
                    let mut live = 0;
                    for piece in buffers
                        .iter()
                        .filter_map(|buffer| buffer.piece.as_ref())
                        .chain(pieces.iter())
                    {
                        if piece.charge.same_account(&scope.budget.guard()) {
                            assert_eq!(piece.charge.bytes(), piece.text.len());
                            live += piece.text.len();
                        }
                    }
                    assert_eq!(scope.budget.used(), committed[which] + live, "ops {ops:?}");
                    assert!(scope.budget.used() <= 6);
                }
            }
            drop(buffers);
            drop(pieces);
            assert_eq!(a.budget.used(), committed[0]);
            assert_eq!(b.budget.used(), committed[1]);
            assert_eq!(a.budget.capacity().current, 0);
            assert_eq!(b.budget.capacity().current, 0);
        }

        let mut count = 0u64;
        let mut ops = [0u8; 7];
        loop {
            run(&ops);
            count += 1;
            let mut index = 0;
            loop {
                if index == ops.len() {
                    assert_eq!(count, 4_782_969);
                    return;
                }
                ops[index] += 1;
                if ops[index] < 9 {
                    break;
                }
                ops[index] = 0;
                index += 1;
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_append_moves_the_inner_charge() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut parent = scope.buffer();
        parent.push_str("a");
        let mut inner = scope.buffer();
        inner.push_str("😀");
        parent.append(inner.into_text_piece());
        assert_eq!(scope.budget.used(), 5);
        let output = scope.finish_piece(parent.into_text_piece()).unwrap();
        assert_eq!(output.as_str(), "a😀");
        assert_eq!(scope.budget.used(), 5);
        drop(output);
        assert_eq!(scope.budget.used(), 0);

        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let mut parent = scope.buffer();
        parent.push_str("a");
        let mut inner = scope.buffer();
        inner.push_str("😀");
        parent.append(inner.into_text_piece());
        let error = scope.finish_piece(parent.into_text_piece()).unwrap_err();
        assert_eq!(error.limit, scope.limit());
        assert!(error.to_string().contains("4-byte"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_push_fmt_charges_the_parent_once() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut parent = scope.buffer();
        parent.push_str("a");
        parent.push_fmt(format_args!("{}", "😀"));
        let output = scope.finish_piece(parent.into_text_piece()).unwrap();
        assert_eq!(output.as_str(), "a😀");
        assert_eq!(scope.budget.used(), 5);

        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let mut parent = scope.buffer();
        parent.push_str("a");
        parent.push_fmt(format_args!("{}", "😀"));
        let error = scope.finish_piece(parent.into_text_piece()).unwrap_err();
        assert_eq!(error.limit, scope.limit());
        assert!(error.to_string().contains("4-byte"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn three_layers_keep_one_charge() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut one = scope.buffer();
        one.push_str("a😀");
        let mut two = scope.buffer();
        two.append(one.into_text_piece());
        assert_eq!(scope.budget.used(), 5);
        let mut three = scope.buffer();
        three.append(two.into_text_piece());
        assert_eq!(scope.budget.used(), 5);
        let output = scope.finish_piece(three.into_text_piece()).unwrap();
        assert_eq!(output.as_str(), "a😀");
        assert_eq!(scope.budget.used(), 5);

        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let mut one = scope.buffer();
        one.push_str("a😀");
        let mut two = scope.buffer();
        two.append(one.into_text_piece());
        let mut three = scope.buffer();
        three.append(two.into_text_piece());
        let error = scope.finish_piece(three.into_text_piece()).unwrap_err();
        assert_eq!(error.limit, scope.limit());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn borrowing_a_live_piece_charges_a_second_appearance() {
        let scope = TextScope::new(ByteLimit::new(10).unwrap());
        let mut source = scope.buffer();
        source.push_str("abc");
        let source = source.into_text_piece();
        let mut output = scope.buffer();
        output.push_str(source.as_str());
        assert_eq!(scope.budget.used(), 6);
        drop(source);
        assert_eq!(scope.budget.used(), 3);
        assert_eq!(&*output, "abc");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn append_between_accounts_moves_the_charge() {
        let a = TextScope::new(ByteLimit::new(4).unwrap());
        let b = TextScope::new(ByteLimit::new(4).unwrap());
        let mut source = a.buffer();
        source.push_str("abc");
        let source = source.into_text_piece();
        let mut destination = b.buffer();
        destination.push_str("x");
        destination.append(source);
        assert_eq!(a.budget.used(), 0);
        assert_eq!(b.budget.used(), 4);
        assert_eq!(&*destination, "xabc");

        let a = TextScope::new(ByteLimit::new(4).unwrap());
        let b = TextScope::new(ByteLimit::new(2).unwrap());
        let mut source = a.buffer();
        source.push_str("abc");
        let source = source.into_text_piece();
        let mut destination = b.buffer();
        destination.push_str("x");
        destination.append(source);
        assert_eq!(a.budget.used(), 0);
        assert_eq!(b.budget.used(), 1);
        assert_eq!(&*destination, "x");
        assert!(b.is_exceeded());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cross_account_append_bounds_the_destination_capacity() {
        let a = TextScope::new(ByteLimit::new(10).unwrap());
        let b = TextScope::new(ByteLimit::new(5).unwrap());
        let mut source = a.buffer();
        source.push_str("abc");
        source.push_str("de");
        let source = source.into_text_piece();
        assert!(source.text.capacity() > 5);
        let mut destination = b.buffer();
        destination.append(source);
        assert_eq!(&*destination, "abcde");
        assert!(destination.piece.as_ref().unwrap().text.capacity() <= 5);
        assert_eq!(a.budget.used(), 0);
        assert_eq!(b.budget.used(), 5);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_append_moves_the_original_allocation() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut source = scope.buffer();
        source.push_str("abcde");
        let piece = source.take_text_piece();
        let pointer = piece.as_str().as_ptr();
        let capacity = scope.budget.capacity().current;
        let mut destination = scope.buffer();
        destination.append(piece);
        assert_eq!(destination.as_ptr(), pointer);
        assert_eq!(scope.budget.capacity().current, capacity);
        assert_eq!(scope.budget.used(), 5);
    }

    #[invariant(true)]
    struct PanicDisplay;
    impl fmt::Display for PanicDisplay {
        #[requires(true)]
        #[ensures(true)]
        fn fmt(&self, _formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            if std::hint::black_box(false) {
                Ok(())
            } else {
                panic!("display panic")
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn drops_and_unwinding_release_live_charges_and_capacity() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut buffer = scope.buffer();
        buffer.push_str("ab");
        drop(buffer);
        assert_eq!(scope.budget.used(), 0);
        assert_eq!(scope.budget.capacity().current, 0);
        let mut buffer = scope.buffer();
        buffer.push_str("abc");
        let piece = buffer.into_text_piece();
        drop(piece);
        assert_eq!(scope.budget.used(), 0);
        assert_eq!(scope.budget.capacity().current, 0);

        let budget = OutputBudget::new(ByteLimit::new(5).unwrap());
        let mut writer = budget.writer();
        std::io::Write::write_all(&mut writer, b"abcd").unwrap();
        drop(writer);
        assert_eq!(budget.used(), 0);
        assert_eq!(budget.capacity().current, 0);

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut buffer = scope.buffer();
            buffer.push_str("ab");
            buffer.push_fmt(format_args!("{}", PanicDisplay));
        }));
        assert!(result.is_err());
        assert_eq!(scope.budget.used(), 0);
        assert_eq!(scope.budget.capacity().current, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn extraction_commits_the_charge() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut buffer = scope.buffer();
        buffer.push_str("abc");
        let text = buffer.into_text_piece().into_string();
        assert_eq!(text, "abc");
        assert_eq!(scope.budget.used(), 3);
        let mut rejected = scope.buffer();
        rejected.push_str("def");
        let error = scope.finish_piece(rejected.into_text_piece()).unwrap_err();
        assert_eq!(error.limit, scope.limit());
        assert_eq!(scope.budget.used(), 3);
        drop(text);
        assert_eq!(scope.budget.used(), 3);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_balance_accepts_empty_and_rejects_one_byte() {
        let scope = TextScope::new(ByteLimit::new(1).unwrap());
        let mut full = scope.buffer();
        full.push_str("x");
        let full = scope.finish_piece(full.into_text_piece()).unwrap();
        let empty = scope.buffer().into_text_piece();
        assert!(scope.finish_piece(empty).is_ok());
        assert_eq!(scope.budget.used(), 1);
        let mut rejected = scope.buffer();
        rejected.push_str("y");
        let error = scope.finish_piece(rejected.into_text_piece()).unwrap_err();
        assert_eq!(error.limit, scope.limit());
        drop(full);
        assert_eq!(scope.budget.used(), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn direct_repeat_and_join_charge_the_final_text() {
        let scope = TextScope::new(ByteLimit::new(11).unwrap());
        let mut output = scope.buffer();
        output.push_repeat("😀", 2);
        output.push_join(["a", "b"], ",");
        let output = scope.finish_piece(output.into_text_piece()).unwrap();
        assert_eq!(output.as_str(), "😀😀a,b");
        assert_eq!(scope.budget.used(), 11);
    }

    #[invariant(true)]
    struct ThreeChunks;
    impl fmt::Display for ThreeChunks {
        #[requires(true)]
        #[ensures(true)]
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("xy")?;
            formatter.write_str("abc")
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refused_push_fmt_restores_the_initial_text_and_guard() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut output = scope.buffer_with("a");
        output.push_fmt(format_args!("{}", ThreeChunks));
        assert!(scope.is_exceeded());
        assert_eq!(&*output, "a");
        assert_eq!(scope.budget.used(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refused_push_join_restores_the_initial_text_and_guard() {
        let scope = TextScope::new(ByteLimit::new(5).unwrap());
        let mut output = scope.buffer_with("a");
        output.push_join(["xy", "abc"], ",");
        assert!(scope.is_exceeded());
        assert_eq!(&*output, "a");
        assert_eq!(scope.budget.used(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_piece_into_output_preserves_bytes_and_charge() {
        let scope = TextScope::new(ByteLimit::new(4).unwrap());
        let mut buffer = scope.buffer();
        buffer.push_str("😀");
        let output = buffer.into_text_piece().into_output();
        assert_eq!(output.as_bytes(), "😀".as_bytes());
        assert_eq!(scope.budget.used(), 4);
        assert_eq!(output.into_bytes(), "😀".as_bytes());
        assert_eq!(scope.budget.used(), 4);
    }
}
