//! Byte budgets checked before output buffers grow.
use crate::{CapacityReservation, CapacityReservationError, CapacityRoot, CapacitySnapshot};
#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use std::alloc::Layout;
use std::io::{self, Write};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use thiserror::Error;

#[cfg(any(test, feature = "test_work_counter"))]
thread_local! {
    static SINK_EVENTS: crate::WorkCounter =
        const { crate::WorkCounter::new("successful output sink writes") };
}

#[cfg(any(test, feature = "test_work_counter"))]
#[requires(true)]
#[ensures(true)]
pub fn measure_sink_events<R>(run: impl FnOnce() -> R) -> (R, usize) {
    crate::WorkCounter::with_usize_budget(&SINK_EVENTS, usize::MAX, run)
}

#[cfg(any(test, feature = "test_work_counter"))]
#[requires(true)]
#[ensures(true)]
fn record_sink_event() {
    SINK_EVENTS.with(crate::WorkCounter::charge);
}

#[cfg(test)]
static COPY_ACCOUNTED_ENTRY_BARRIER: std::sync::Mutex<
    Option<(std::thread::ThreadId, std::sync::Arc<std::sync::Barrier>)>,
> = std::sync::Mutex::new(None);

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
#[derive(Debug)]
pub(crate) struct ChargeGuard {
    account: OutputBudget,
    bytes: usize,
}

impl ChargeGuard {
    #[requires(true)]
    #[ensures(ret.is_ok() -> self.bytes >= old(self.bytes))]
    pub(crate) fn grow(&mut self, bytes: usize) -> Result<(), OutputLimitError> {
        self.account.charge(bytes)?;
        self.bytes += bytes;
        Ok(())
    }

    #[requires(bytes <= self.bytes)]
    #[ensures(true)]
    pub(crate) fn shrink(&mut self, bytes: usize) {
        self.bytes -= bytes;
        self.account.state.used.fetch_sub(bytes, Ordering::AcqRel);
    }

    #[requires(self.same_account(other))]
    #[ensures(true)]
    pub(crate) fn absorb(&mut self, other: &mut Self) {
        self.bytes += other.bytes;
        other.bytes = 0;
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn same_account(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.account.state, &other.account.state)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn commit(mut self) {
        self.bytes = 0;
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
}

impl Drop for ChargeGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.account
            .state
            .used
            .fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

/// A string whose live payload is charged to its originating capacity root.
#[invariant(true)]
pub struct AccountedString {
    text: String,
    reservation: Option<CapacityReservation>,
}

#[invariant(self.reservation.as_ref().is_none_or(|reservation| reservation.bytes() >= self.text.capacity()), "a tracked string's reservation covers its capacity")]
impl AccountedString {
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
    pub fn try_push_str(&mut self, suffix: &str) -> Result<(), CapacityReservationError> {
        let needed = self
            .text
            .len()
            .checked_add(suffix.len())
            .ok_or(CapacityReservationError)?;
        if needed > self.text.capacity() {
            let capacity = needed.max(self.text.capacity().saturating_mul(2));
            let next = match self.reservation.as_ref() {
                Some(reservation) => Some(reservation.duplicate(
                    Layout::array::<u8>(capacity).map_err(|_| CapacityReservationError)?,
                )?),
                None => None,
            };
            self.text
                .try_reserve_exact(capacity - self.text.len())
                .map_err(|_| CapacityReservationError)?;
            if next.is_some() {
                self.reservation = next;
            }
        }
        self.text.push_str(suffix);
        Ok(())
    }
}

// The consuming boundary has no live tracked string to check after the move.
impl AccountedString {
    /// End capacity accounting at an untracked public-string boundary.
    #[requires(true)]
    #[ensures(true)]
    pub fn into_string(self) -> String {
        self.text
    }
}

impl std::fmt::Debug for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.text, formatter)
    }
}

impl Clone for AccountedString {
    #[requires(true)]
    #[ensures(ret.len() == self.len())]
    #[expensive_ensures(ret == *self)]
    fn clone(&self) -> Self {
        let reservation = self.reservation.as_ref().map(|reservation| {
            reservation
                .duplicate(Layout::array::<u8>(self.text.capacity()).expect("string layout"))
                .expect("output capacity accounting overflowed")
        });
        Self {
            text: self.text.clone(),
            reservation,
        }
    }
}

impl Default for AccountedString {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        String::new().into()
    }
}

impl From<String> for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn from(text: String) -> Self {
        Self {
            text,
            reservation: None,
        }
    }
}

impl From<&str> for AccountedString {
    #[requires(true)]
    #[ensures(ret.len() == text.len())]
    #[expensive_ensures(ret.as_str() == text)]
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl std::ops::Deref for AccountedString {
    type Target = str;

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl AsRef<str> for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Display for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl PartialEq for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for AccountedString {}

impl PartialEq<str> for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl PartialEq<String> for AccountedString {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &String) -> bool {
        self.text == *other
    }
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
    pub(crate) fn guard(&self) -> ChargeGuard {
        ChargeGuard {
            account: self.clone(),
            bytes: 0,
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

    /// Copy text onto this account's capacity root without a logical output debit.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|copied| copied.len() == text.len()) || ret.is_err())]
    pub fn copy_capacity(&self, text: &str) -> Result<AccountedString, CapacityReservationError> {
        let layout = Layout::array::<u8>(text.len()).map_err(|_| CapacityReservationError)?;
        let reservation = self.reserve_capacity(layout)?;
        let mut copied = String::new();
        copied
            .try_reserve_exact(text.len())
            .map_err(|_| CapacityReservationError)?;
        copied.push_str(text);
        Ok(AccountedString {
            text: copied,
            reservation: Some(reservation),
        })
    }

    /// Keep `text` and charge `bytes`.
    ///
    /// `bytes` is the size of the form this copy adds to the document.
    /// That size is the escaped length when the renderer escapes `text`.
    /// The charge is at most the remaining budget.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|copied| copied.len() == text.len()) || ret.is_err())]
    #[expensive_ensures(ret.as_ref().is_ok_and(|copied| copied.as_str() == text) || ret.is_err())]
    pub fn copy_accounted(
        &self,
        text: &str,
        bytes: usize,
    ) -> Result<AccountedString, OutputLimitError> {
        #[cfg(test)]
        let barrier = COPY_ACCOUNTED_ENTRY_BARRIER
            .lock()
            .expect("copy barrier lock")
            .as_ref()
            .and_then(|(thread, barrier)| {
                (*thread == std::thread::current().id()).then(|| std::sync::Arc::clone(barrier))
            });
        #[cfg(test)]
        if let Some(barrier) = barrier {
            barrier.wait();
            barrier.wait();
        }
        let mut charge = self.guard();
        charge.grow(bytes)?;
        let copied = match self.copy_capacity(text) {
            Ok(copied) => copied,
            Err(_) => {
                charge.shrink(bytes);
                return Err(OutputLimitError {
                    limit: self.limit(),
                });
            }
        };
        charge.commit();
        Ok(copied)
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
            account: self.clone(),
            piece: Some(OutputPiece::from_owned(Vec::new(), self.guard(), None)),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Error)]
#[error("The generated output exceeds the {}-byte limit.", limit.get())]
pub struct OutputLimitError {
    pub limit: ByteLimit,
}

#[invariant(charge.bytes() == bytes.len())]
#[invariant(bytes.capacity() <= charge.account.limit().get())]
#[derive(Debug)]
pub struct OutputPiece {
    bytes: Vec<u8>,
    charge: ChargeGuard,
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
    pub fn into_bytes(self) -> Vec<u8> {
        let data = self.into_data();
        data.charge.commit();
        data.bytes
    }

    #[requires(charge.bytes() == bytes.len())]
    #[ensures(true)]
    pub(crate) fn from_owned(
        bytes: Vec<u8>,
        charge: ChargeGuard,
        reservation: Option<CapacityReservation>,
    ) -> Self {
        Self::from_data(data!(OutputPiece {
            bytes,
            charge,
            reservation,
        }))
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

#[invariant(true)]
#[derive(Debug)]
pub struct BudgetedWriter {
    account: OutputBudget,
    piece: Option<OutputPiece>,
}
impl BudgetedWriter {
    #[requires(true)]
    #[ensures(true)]
    pub fn into_output(mut self) -> OutputPiece {
        self.piece
            .take()
            .unwrap_or_else(|| OutputPiece::from_owned(Vec::new(), self.account.guard(), None))
    }

    #[requires(true)]
    #[ensures(ret.len() <= old(self.account.limit().get()))]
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
        let Some(piece) = self.piece.take() else {
            return Err(io::Error::other("output writer is closed"));
        };
        let mut piece = piece.into_data();
        let result = (|| {
            piece
                .charge
                .grow(count)
                .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))?;
            if let Err(error) = reserve_output(
                &mut piece.bytes,
                &piece.charge.account,
                &mut piece.reservation,
                count,
            ) {
                piece.charge.shrink(count);
                return Err(error);
            }
            piece.bytes.resize(piece.bytes.len() + count, byte);
            Ok(())
        })();
        self.piece = Some(OutputPiece::from_data(piece));
        #[cfg(any(test, feature = "test_work_counter"))]
        if result.is_ok() {
            record_sink_event();
        }
        result
    }

    #[requires(true)]
    #[ensures(self.piece.is_none() -> ret.is_empty())]
    pub fn as_bytes(&self) -> &[u8] {
        self.piece
            .as_ref()
            .map_or(&[], |piece| piece.bytes.as_slice())
    }
}
impl Write for BudgetedWriter {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|written| *written == bytes.len()) || ret.is_err())]
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(piece) = self.piece.take() else {
            return Err(io::Error::other("output writer is closed"));
        };
        let mut piece = piece.into_data();
        let result = (|| {
            piece
                .charge
                .grow(bytes.len())
                .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))?;
            if let Err(error) = reserve_output(
                &mut piece.bytes,
                &piece.charge.account,
                &mut piece.reservation,
                bytes.len(),
            ) {
                piece.charge.shrink(bytes.len());
                return Err(error);
            }
            piece.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        })();
        self.piece = Some(OutputPiece::from_data(piece));
        #[cfg(any(test, feature = "test_work_counter"))]
        if result.is_ok() {
            record_sink_event();
        }
        result
    }
    #[requires(true)]
    #[ensures(ret.is_ok() == self.piece.is_some())]
    fn flush(&mut self) -> io::Result<()> {
        if self.piece.is_some() {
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
    #[ensures(ret <= self.account.limit().get())]
    pub fn remaining(&self) -> usize {
        self.account.remaining()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn append(&mut self, incoming: OutputPiece) -> io::Result<()> {
        let Some(piece) = self.piece.take() else {
            return Err(io::Error::other("output writer is closed"));
        };
        let mut piece = piece.into_data();
        let mut incoming = incoming.into_data();
        let same_account = piece.charge.same_account(&incoming.charge);
        let result = (|| {
            if !same_account {
                piece
                    .charge
                    .grow(incoming.bytes.len())
                    .map_err(|error| io::Error::new(io::ErrorKind::FileTooLarge, error))?;
            }
            if piece.bytes.is_empty()
                && (same_account || incoming.bytes.capacity() <= self.account.limit().get())
            {
                piece.bytes = incoming.bytes;
                piece.reservation = incoming.reservation;
            } else {
                if let Err(error) = reserve_output(
                    &mut piece.bytes,
                    &piece.charge.account,
                    &mut piece.reservation,
                    incoming.bytes.len(),
                ) {
                    if !same_account {
                        piece.charge.shrink(incoming.bytes.len());
                    }
                    return Err(error);
                }
                piece.bytes.extend_from_slice(&incoming.bytes);
            }
            if same_account {
                piece.charge.absorb(&mut incoming.charge);
            }
            Ok(())
        })();
        self.piece = Some(OutputPiece::from_data(piece));
        #[cfg(any(test, feature = "test_work_counter"))]
        if result.is_ok() {
            record_sink_event();
        }
        result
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

#[cfg(all(test, unix))]
#[path = "../../../tests/support/test_child_deadline.rs"]
mod test_child_deadline;
#[cfg(all(test, unix))]
#[path = "../../../tests/support/test_child_limits.rs"]
mod test_child_limits;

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
        let stdout_capacity = stdout.piece.as_ref().unwrap().bytes.capacity();
        assert!(stdout.write_all(b"x").is_err());
        assert_eq!(
            stdout.piece.as_ref().unwrap().bytes.capacity(),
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
    fn live_copies_keep_independent_capacity_reservations() {
        let budget = OutputBudget::new(ByteLimit::new(8).unwrap());
        let first = budget.copy_accounted("abc", 3).unwrap();
        assert_eq!(budget.capacity().current, 3);
        let second = budget.copy_accounted("de", 2).unwrap();
        assert_eq!(budget.capacity().current, 5);
        assert_eq!(budget.capacity().peak, 5);
        drop(first);
        assert_eq!(budget.capacity().current, 2);
        assert_eq!(second.as_str(), "de");
        drop(second);
        assert_eq!(budget.capacity().current, 0);
        assert_eq!(budget.used(), 5);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cloned_and_capacity_only_copies_share_the_root_without_a_second_debit() {
        let budget = OutputBudget::new(ByteLimit::new(8).unwrap());
        let first = budget.copy_accounted("abc", 3).unwrap();
        let second = first.clone();
        assert_eq!(budget.capacity().current, 6);
        assert_eq!(budget.used(), 3);
        let third = budget.copy_capacity("de").unwrap();
        assert_eq!(budget.capacity().current, 8);
        assert_eq!(budget.used(), 3);
        drop(first);
        assert_eq!(budget.capacity().current, 5);
        assert_eq!(second.as_str(), "abc");
        drop(second);
        drop(third);
        assert_eq!(budget.capacity().current, 0);
        assert_eq!(budget.used(), 3);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tracked_growth_reserves_full_capacity_and_keeps_spare_space() {
        let budget = OutputBudget::new(ByteLimit::new(8).unwrap());
        let mut text = budget.copy_capacity("abc").unwrap();
        assert_eq!(budget.capacity().current, 3);
        text.try_push_str("d").unwrap();
        assert_eq!(text.as_str(), "abcd");
        assert_eq!(text.text.capacity(), 6);
        assert_eq!(text.reservation.as_ref().unwrap().bytes(), 6);
        assert_eq!(
            budget.capacity(),
            CapacitySnapshot {
                current: 6,
                peak: 9
            }
        );
        text.try_push_str("e").unwrap();
        assert_eq!(text.as_str(), "abcde");
        assert_eq!(text.text.capacity(), 6);
        assert_eq!(
            budget.capacity(),
            CapacitySnapshot {
                current: 6,
                peak: 9
            }
        );
        let cloned = text.clone();
        assert_eq!(cloned.text.capacity(), 5);
        assert_eq!(cloned.reservation.as_ref().unwrap().bytes(), 6);
        assert_eq!(budget.capacity().current, 12);
        drop(cloned);
        assert_eq!(budget.capacity().current, 6);
        drop(text);
        assert_eq!(budget.capacity().current, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tracked_growth_failure_keeps_the_old_string_and_reservation() {
        let budget = OutputBudget::new(ByteLimit::new(8).unwrap());
        let mut text = budget.copy_capacity("abc").unwrap();
        let blocker_layout = Layout::from_size_align(isize::MAX as usize - 1, 1).unwrap();
        let blockers = [
            budget.reserve_capacity(blocker_layout).unwrap(),
            budget.reserve_capacity(blocker_layout).unwrap(),
        ];
        assert_eq!(budget.capacity().current, usize::MAX);
        assert!(text.try_push_str("d").is_err());
        assert_eq!(text.as_str(), "abc");
        assert_eq!(text.text.capacity(), 3);
        assert_eq!(text.reservation.as_ref().unwrap().bytes(), 3);
        drop(blockers);
        assert_eq!(budget.capacity().current, 3);
        text.try_push_str("d").unwrap();
        assert_eq!(text.as_str(), "abcd");
        assert_eq!(text.text.capacity(), 6);
        assert_eq!(text.reservation.as_ref().unwrap().bytes(), 6);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marker_growth_covers_the_moved_string_capacity() {
        let budget = OutputBudget::new(ByteLimit::new(8).unwrap());
        let mut text = budget.copy_capacity("‼").unwrap();
        text.try_push_str("‼").unwrap();
        assert_eq!(
            budget.capacity(),
            CapacitySnapshot {
                current: 6,
                peak: 9
            }
        );
        let text = text.into_string();
        assert_eq!(text, "‼‼");
        assert_eq!(text.capacity(), 6);
        assert_eq!(budget.capacity().current, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn concurrent_release_does_not_invalidate_copy_admission() {
        let budget = OutputBudget::new(ByteLimit::new(1).unwrap());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut writer = budget.writer();
        writer.write_all(b"x").unwrap();
        std::thread::scope(|scope| {
            let copy = scope.spawn(|| {
                *COPY_ACCOUNTED_ENTRY_BARRIER
                    .lock()
                    .expect("copy barrier lock") =
                    Some((std::thread::current().id(), std::sync::Arc::clone(&barrier)));
                budget.copy_accounted("x", 1)
            });
            barrier.wait();
            drop(writer);
            barrier.wait();
            let copied = copy.join();
            *COPY_ACCOUNTED_ENTRY_BARRIER
                .lock()
                .expect("copy barrier lock") = None;
            assert!(copied.is_ok(), "copy admission must not panic");
            assert_eq!(copied.unwrap().unwrap(), "x");
        });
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

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn legacy_writer_extraction_commits_the_charge() {
        let budget = OutputBudget::new(ByteLimit::new(4).unwrap());
        let mut writer = budget.writer();
        writer.write_all(b"ab").unwrap();
        assert_eq!(writer.into_bytes(), b"ab");
        assert_eq!(budget.used(), 2);
        assert!(budget.writer().write_all(b"cde").is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn writer_append_moves_charges_with_their_bytes() {
        let budget = OutputBudget::new(ByteLimit::new(5).unwrap());
        let mut first = budget.writer();
        first.write_all(b"ab").unwrap();
        let mut second = budget.writer();
        second.write_all(b"cde").unwrap();
        let mut output = budget.writer();
        output.append(first.into_output()).unwrap();
        output.append(second.into_output()).unwrap();
        assert_eq!(output.as_bytes(), b"abcde");
        assert_eq!(budget.used(), 5);
        assert!(budget.capacity().current >= 5);
        drop(output);
        assert_eq!(budget.used(), 0);
        assert_eq!(budget.capacity().current, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cross_account_writer_append_bounds_the_destination_capacity() {
        let source = OutputBudget::new(ByteLimit::new(10).unwrap());
        let mut input = source.writer();
        input.write_all(b"abc").unwrap();
        input.write_all(b"de").unwrap();
        let input = input.into_output();
        assert!(input.bytes.capacity() > 5);
        let destination = OutputBudget::new(ByteLimit::new(5).unwrap());
        let mut output = destination.writer();
        output.append(input).unwrap();
        assert_eq!(output.as_bytes(), b"abcde");
        assert!(output.piece.as_ref().unwrap().bytes.capacity() <= 5);
        assert_eq!(source.used(), 0);
        assert_eq!(destination.used(), 5);
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn giant_repetition_is_refused_in_a_constrained_child() {
        const CHILD_FLAG: &str = "JBOTCI_BUDGET_CHILD";
        if std::env::var_os(CHILD_FLAG).is_some() {
            super::test_child_limits::limit_test_child(512 * 1024 * 1024, 5)
                .expect("limit the test child's address space and CPU time");
            let mut writer = OutputBudget::new(ByteLimit::new(8).unwrap()).writer();
            assert!(writer.repeat(b' ', usize::MAX / 2).is_err());
            assert_eq!(writer.piece.as_ref().unwrap().bytes.capacity(), 0);
            assert_eq!(writer.remaining(), 8);
            assert_eq!(writer.account.used(), 0);
            assert!(writer.into_bytes().is_empty());
            let scope = crate::TextScope::new(ByteLimit::new(8).unwrap());
            assert!(scope.repeat(" ", usize::MAX).is_empty());
            assert!(scope.finish(String::new()).is_err());
            let empty = crate::TextScope::new(ByteLimit::new(8).unwrap());
            assert!(empty.repeat("", usize::MAX).is_empty());
            assert!(empty.finish(String::new()).is_ok());
            std::process::exit(super::test_child_deadline::TEST_CHILD_PASSED);
        }
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "bytes::tests::giant_repetition_is_refused_in_a_constrained_child",
                "--nocapture",
            ])
            .env(CHILD_FLAG, "1")
            .spawn()
            .expect("start the constrained child");
        let status = super::test_child_deadline::wait_for_test_child(
            &mut child,
            std::time::Duration::from_secs(120),
        )
        .expect("the constrained child exits before its deadline");
        assert_eq!(
            status.code(),
            Some(super::test_child_deadline::TEST_CHILD_PASSED),
            "bounded repetition failed under the child memory limit: {status}"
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
                assert!(writer.piece.as_ref().unwrap().bytes.capacity() <= bytes);
            }
            assert!(writer.write_all(b"a").is_err());
        }
    }
}
