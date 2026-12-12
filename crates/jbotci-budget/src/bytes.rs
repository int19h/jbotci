//! Byte budgets checked before output buffers grow.
use crate::{CapacityReservation, CapacityRoot, CapacitySnapshot};
#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures, invariant, new, requires};
use std::alloc::Layout;
use std::io::{self, Write};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use thiserror::Error;

#[invariant(*bytes > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteLimit {
    bytes: usize,
}
impl ByteLimit {
    #[requires(true)]
    #[ensures(ret.is_some() == (bytes > 0))]
    pub fn new(bytes: usize) -> Option<Self> {
        (bytes > 0).then(|| new!(ByteLimit { bytes }))
    }
    #[requires(true)]
    #[ensures(ret > 0)]
    pub fn get(self) -> usize {
        self.bytes
    }
}

#[invariant(used.load(Ordering::Relaxed) <= limit.get())]
#[derive(Debug)]
struct BudgetState {
    limit: ByteLimit,
    used: AtomicUsize,
    capacity: std::sync::Arc<CapacityRoot>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
pub struct OutputBudget {
    state: Arc<BudgetState>,
}
impl OutputBudget {
    #[requires(true)]
    #[ensures(ret.remaining() == limit.get())]
    pub fn new(limit: ByteLimit) -> Self {
        Self::with_capacity(limit, &CapacityRoot::new())
    }

    #[requires(true)]
    #[ensures(ret.remaining() == limit.get())]
    pub(crate) fn with_capacity(limit: ByteLimit, capacity: &Arc<CapacityRoot>) -> Self {
        Self {
            state: Arc::new(new!(BudgetState {
                limit,
                used: AtomicUsize::new(0),
                capacity: Arc::clone(capacity),
            })),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn reserve_capacity(
        &self,
        layout: Layout,
    ) -> Result<CapacityReservation, crate::CapacityReservationError> {
        self.state.capacity.reserve(layout)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn capacity(&self) -> CapacitySnapshot {
        self.state.capacity.snapshot()
    }
    #[requires(true)]
    #[ensures(ret <= self.state.limit.get())]
    pub fn remaining(&self) -> usize {
        self.state.limit.get() - self.state.used.load(Ordering::Acquire)
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn limit(&self) -> ByteLimit {
        self.state.limit
    }
    #[requires(true)]
    #[ensures(ret <= self.state.limit.get())]
    pub fn used(&self) -> usize {
        self.state.used.load(Ordering::Acquire)
    }

    /// A budget that accepts every charge that fits in `usize`.
    #[requires(true)]
    #[ensures(ret.remaining() == usize::MAX)]
    pub fn unlimited() -> Self {
        Self::new(ByteLimit::new(usize::MAX).expect("the maximum byte count is positive"))
    }

    /// Keep `text` and charge `bytes`.
    ///
    /// `bytes` is the size of the form this copy adds to the document.
    /// That size is the escaped length when the renderer escapes `text`.
    /// The charge is at most the remaining budget.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|copied| copied.len() == text.len() && bytes <= old(self.remaining())) || ret.is_err())]
    #[expensive_ensures(ret.as_ref().is_ok_and(|copied| copied.as_str() == text) || ret.is_err())]
    pub fn copy_accounted(&self, text: &str, bytes: usize) -> Result<String, OutputLimitError> {
        let layout = Layout::array::<u8>(text.len()).map_err(|_| OutputLimitError {
            limit: self.limit(),
        })?;
        self.charge(bytes)?;
        let reservation = match self.reserve_capacity(layout) {
            Ok(reservation) => reservation,
            Err(_) => {
                self.release(bytes);
                return Err(OutputLimitError {
                    limit: self.limit(),
                });
            }
        };
        let mut copied = String::new();
        if copied.try_reserve_exact(text.len()).is_err() {
            self.release(bytes);
            return Err(OutputLimitError {
                limit: self.limit(),
            });
        }
        copied.push_str(text);
        drop(reservation);
        Ok(copied)
    }

    #[requires(bytes <= self.used())]
    #[ensures(true)]
    pub(crate) fn release(&self, bytes: usize) {
        self.state.used.fetch_sub(bytes, Ordering::AcqRel);
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn charge(&self, bytes: usize) -> Result<(), OutputLimitError> {
        self.state
            .used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes)
                    .filter(|next| *next <= self.state.limit.get())
            })
            .map(|_| ())
            .map_err(|_| OutputLimitError {
                limit: self.state.limit,
            })
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn writer(&self) -> BudgetedWriter {
        BudgetedWriter {
            state: Some(new!(WriterState {
                bytes: Vec::new(),
                budget: self.clone(),
                reservation: None,
            })),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Error)]
#[error("The generated output exceeds the {}-byte limit.", limit.get())]
pub struct OutputLimitError {
    pub limit: ByteLimit,
}

#[invariant(true)]
#[derive(Debug)]
pub struct OutputPiece {
    bytes: Vec<u8>,
    budget: Option<OutputBudget>,
    text_budget: Option<OutputBudget>,
    text_bytes: usize,
    reservation: Option<CapacityReservation>,
}

impl OutputPiece {
    #[requires(true)]
    #[ensures(true)]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn into_bytes(mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }

    #[requires(bytes <= budget.used())]
    #[ensures(true)]
    pub fn with_text_budget(mut self, budget: OutputBudget, bytes: usize) -> Self {
        self.text_budget = Some(budget);
        self.text_bytes = bytes;
        self
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn capacity_reservation(&self) -> Option<&CapacityReservation> {
        self.reservation.as_ref()
    }
}

impl AsRef<[u8]> for OutputPiece {
    #[requires(true)]
    #[ensures(true)]
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl Drop for OutputPiece {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if let Some(budget) = self.budget.take() {
            budget.release(self.bytes.len());
        }
        if let Some(budget) = self.text_budget.take() {
            budget.release(self.text_bytes);
        }
    }
}

#[invariant(bytes.len() <= budget.state.used.load(Ordering::Acquire))]
#[invariant(bytes.capacity() <= budget.state.limit.get())]
#[derive(Debug)]
struct WriterState {
    bytes: Vec<u8>,
    budget: OutputBudget,
    reservation: Option<CapacityReservation>,
}

/// The optional state lets writes move the validated buffer without copying it.
/// A panic closes the writer and releases its buffer.
#[invariant(true)]
#[derive(Debug)]
pub struct BudgetedWriter {
    state: Option<WriterState>,
}
impl BudgetedWriter {
    #[requires(true)]
    #[ensures(true)]
    pub fn into_output(mut self) -> OutputPiece {
        self.state.take().map_or_else(
            || OutputPiece {
                bytes: Vec::new(),
                budget: None,
                text_budget: None,
                text_bytes: 0,
                reservation: None,
            },
            |state| {
                let state = state.into_data();
                OutputPiece {
                    bytes: state.bytes,
                    budget: Some(state.budget),
                    text_budget: None,
                    text_bytes: 0,
                    reservation: state.reservation,
                }
            },
        )
    }

    #[requires(true)]
    #[ensures(ret.len() <= old(self.state.as_ref().map_or(0, |state| state.budget.state.limit.get())))]
    pub fn into_bytes(self) -> Vec<u8> {
        self.into_output().into_bytes()
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn into_string(self) -> Result<String, std::string::FromUtf8Error> {
        String::from_utf8(self.into_bytes())
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn repeat(&mut self, byte: u8, count: usize) -> io::Result<()> {
        let Some(state) = self.state.take() else {
            return Err(io::Error::other("output writer is closed"));
        };
        let mut state = state.into_data();
        let result = (|| {
            state
                .budget
                .charge(count)
                .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))?;
            if let Err(error) = reserve_output(
                &mut state.bytes,
                &state.budget,
                &mut state.reservation,
                count,
            ) {
                state.budget.release(count);
                return Err(error);
            }
            state.bytes.resize(state.bytes.len() + count, byte);
            Ok(())
        })();
        self.state = Some(WriterState::from_data(state));
        result
    }

    #[requires(true)]
    #[ensures(self.state.is_none() -> ret.is_empty())]
    pub fn as_bytes(&self) -> &[u8] {
        self.state
            .as_ref()
            .map_or(&[], |state| state.bytes.as_slice())
    }
}
impl Drop for BudgetedWriter {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            let state = state.into_data();
            state.budget.release(state.bytes.len());
        }
    }
}
impl Write for BudgetedWriter {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|written| *written == bytes.len()) || ret.is_err())]
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(state) = self.state.take() else {
            return Err(io::Error::other("output writer is closed"));
        };
        let mut state = state.into_data();
        let result = (|| {
            state
                .budget
                .charge(bytes.len())
                .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))?;
            if let Err(error) = reserve_output(
                &mut state.bytes,
                &state.budget,
                &mut state.reservation,
                bytes.len(),
            ) {
                state.budget.release(bytes.len());
                return Err(error);
            }
            state.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        })();
        self.state = Some(WriterState::from_data(state));
        result
    }
    #[requires(true)]
    #[ensures(ret.is_ok() == self.state.is_some())]
    fn flush(&mut self) -> io::Result<()> {
        if self.state.is_some() {
            Ok(())
        } else {
            Err(io::Error::other("output writer is closed"))
        }
    }
}

impl std::fmt::Write for BudgetedWriter {
    #[requires(true)]
    #[ensures(true)]
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.write_all(text.as_bytes()).map_err(|_| std::fmt::Error)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn bounded_format(arguments: std::fmt::Arguments<'_>, limit: ByteLimit) -> io::Result<String> {
    bounded_format_with(limit, |output| output.write_fmt(arguments))
}

/// Write UTF-8 text within the byte limit. Return an error for invalid UTF-8.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn bounded_format_with(
    limit: ByteLimit,
    write: impl FnOnce(&mut BudgetedWriter) -> io::Result<()>,
) -> io::Result<String> {
    let mut output = OutputBudget::new(limit).writer();
    write(&mut output)?;
    output
        .into_string()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

impl BudgetedWriter {
    #[requires(true)]
    #[ensures(self.state.as_ref().is_none_or(|state| ret <= state.budget.state.limit.get()))]
    pub fn remaining(&self) -> usize {
        self.state
            .as_ref()
            .map_or(0, |state| state.budget.remaining())
    }

    #[requires(true)]
    #[ensures(ret.is_none() == self.as_bytes().is_empty())]
    pub fn last_byte(&self) -> Option<u8> {
        self.as_bytes().last().copied()
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|bytes| bytes.len() <= limit.get()) || ret.is_err())]
pub fn bounded_json<T: serde::Serialize>(
    value: &T,
    limit: ByteLimit,
) -> Result<Vec<u8>, serde_json::Error> {
    let budget = OutputBudget::new(limit);
    let mut writer = budget.writer();
    let serializer = serde_json::Serializer::new(&mut writer);
    let mut serializer = serializer;
    let serializer = serde_stacker::Serializer::new(&mut serializer);
    value.serialize(serializer)?;
    Ok(writer.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn utf8_and_diagnostics_share_one_exact_byte_budget() {
        let budget = OutputBudget::new(ByteLimit::new(6).unwrap());
        let mut stdout = budget.writer();
        let mut stderr = budget.writer();
        stdout.write_all("😀".as_bytes()).unwrap();
        stderr.write_all(b"ok").unwrap();
        assert_eq!(budget.remaining(), 0);
        let stdout_capacity = stdout.state.as_ref().unwrap().bytes.capacity();
        assert!(stdout.write_all(b"x").is_err());
        assert_eq!(
            stdout.state.as_ref().unwrap().bytes.capacity(),
            stdout_capacity
        );
        assert_eq!(stdout.into_bytes(), "😀".as_bytes());
        assert_eq!(stderr.into_bytes(), b"ok");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn copies_share_one_budget_and_charge_the_given_length() {
        let budget = OutputBudget::new(ByteLimit::new(4).unwrap());
        assert_eq!(budget.copy_accounted("abcd", 4).unwrap(), "abcd");
        assert!(budget.copy_accounted("abcd", 4).is_err());
        assert_eq!(budget.used(), 4);
        let escaped = OutputBudget::new(ByteLimit::new(6).unwrap());
        assert_eq!(escaped.copy_accounted("a", 6).unwrap(), "a");
        assert!(escaped.copy_accounted("b", 1).is_err());
        assert_eq!(escaped.remaining(), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn json_charges_escaping_before_the_encoded_buffer_grows() {
        assert_eq!(
            bounded_json(&"\n", ByteLimit::new(4).unwrap()).unwrap(),
            b"\"\\n\""
        );
        assert!(bounded_json(&"\n", ByteLimit::new(3).unwrap()).is_err());
        assert_eq!(
            bounded_json(&"😀", ByteLimit::new(6).unwrap())
                .unwrap()
                .len(),
            6
        );
        assert!(bounded_json(&"😀", ByteLimit::new(5).unwrap()).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raw_formatting_stops_at_the_exact_utf8_boundary() {
        let expected = "[\n    \"😀\",\n]";
        let value = ["😀"];
        assert_eq!(
            bounded_format(
                format_args!("{value:#?}"),
                ByteLimit::new(expected.len()).unwrap()
            )
            .unwrap(),
            expected
        );
        assert!(
            bounded_format(
                format_args!("{value:#?}"),
                ByteLimit::new(expected.len() - 1).unwrap()
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn giant_repetition_is_refused_in_a_constrained_child() {
        if std::env::var_os("JBOTCI_BUDGET_CHILD").is_some() {
            let mut writer = OutputBudget::new(ByteLimit::new(8).unwrap()).writer();
            assert!(writer.repeat(b' ', usize::MAX / 2).is_err());
            assert_eq!(writer.state.as_ref().unwrap().bytes.capacity(), 0);
            assert_eq!(writer.remaining(), 8);
            assert_eq!(writer.state.as_ref().unwrap().budget.used(), 0);
            assert!(writer.into_bytes().is_empty());
            let scope = crate::TextScope::new(ByteLimit::new(8).unwrap());
            assert!(scope.repeat(" ", usize::MAX).is_empty());
            assert!(scope.finish(String::new()).is_err());
            let empty = crate::TextScope::new(ByteLimit::new(8).unwrap());
            assert!(empty.repeat("", usize::MAX).is_empty());
            assert!(empty.finish(String::new()).is_ok());
            return;
        }
        let status = std::process::Command::new("timeout")
            .arg("10s")
            .arg("bash")
            .arg("-c")
            .arg("ulimit -v 524288; ulimit -t 5; exec \"$1\" --exact bytes::tests::giant_repetition_is_refused_in_a_constrained_child --nocapture")
            .arg("budget-test")
            .arg(std::env::current_exe().unwrap())
            .env("JBOTCI_BUDGET_CHILD", "1")
            .status().unwrap();
        assert!(
            status.success(),
            "bounded repetition failed under the child memory limit"
        );
    }
}

/// Count serialized bytes without collecting them.
#[invariant(true)]
struct CountingWriter {
    budget: OutputBudget,
}
impl Write for CountingWriter {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|count| *count == bytes.len()) || ret.is_err())]
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.budget
            .charge(bytes.len())
            .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))?;
        Ok(bytes.len())
    }
    #[requires(true)]
    #[ensures(ret.is_ok())]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|bytes| *bytes <= limit.get()) || ret.is_err())]
pub fn bounded_json_size<T: serde::Serialize>(
    value: &T,
    limit: ByteLimit,
) -> Result<usize, serde_json::Error> {
    let budget = OutputBudget::new(limit);
    let mut writer = CountingWriter {
        budget: budget.clone(),
    };
    let mut serializer = serde_json::Serializer::new(&mut writer);
    value.serialize(serde_stacker::Serializer::new(&mut serializer))?;
    Ok(limit.get() - budget.remaining())
}

/// Grow geometrically without reserving beyond the byte limit.
#[requires(bytes.capacity() <= budget.limit().get() && additional <= budget.limit().get() - bytes.len())]
#[ensures(ret.is_ok() -> bytes.capacity() <= budget.limit().get())]
fn reserve_output(
    bytes: &mut Vec<u8>,
    budget: &OutputBudget,
    reservation: &mut Option<CapacityReservation>,
    additional: usize,
) -> io::Result<()> {
    let needed = bytes.len() + additional;
    if needed > bytes.capacity() {
        let capacity = needed
            .max(bytes.capacity().saturating_mul(2))
            .min(budget.limit().get());
        let layout = Layout::array::<u8>(capacity).map_err(io::Error::other)?;
        let next = budget.reserve_capacity(layout).map_err(io::Error::other)?;
        bytes
            .try_reserve_exact(capacity - bytes.len())
            .map_err(io::Error::other)?;
        *reservation = Some(next);
    }
    Ok(())
}

#[cfg(test)]
mod count_tests {
    use super::*;
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn counting_and_collecting_use_the_same_encoded_boundary() {
        let value = serde_json::json!({"text": "😀\n\""});
        let bytes = bounded_json(&value, ByteLimit::new(128).unwrap()).unwrap();
        let exact = ByteLimit::new(bytes.len()).unwrap();
        assert_eq!(bounded_json_size(&value, exact).unwrap(), bytes.len());
        let error =
            bounded_json_size(&value, ByteLimit::new(bytes.len() - 1).unwrap()).unwrap_err();
        assert_eq!(error.io_error_kind(), Some(io::ErrorKind::FileTooLarge));
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn geometric_capacity_never_exceeds_the_limit() {
        for bytes in 1..65 {
            let mut writer = OutputBudget::new(ByteLimit::new(bytes).unwrap()).writer();
            for _ in 0..bytes {
                writer.write_all(b"a").unwrap();
                assert!(writer.state.as_ref().unwrap().bytes.capacity() <= bytes);
            }
            assert!(writer.write_all(b"a").is_err());
        }
    }
}
