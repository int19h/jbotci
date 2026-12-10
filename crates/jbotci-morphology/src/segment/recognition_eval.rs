use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;

use bityzba::{invariant, requires};

#[invariant(::Evaluating => true)]
#[invariant(::Complete(_) => true)]
#[derive(Debug, Clone, Copy)]
enum Entry<Value> {
    Evaluating,
    Complete(Value),
}

#[invariant(::Complete(_) => true)]
#[invariant(::Read => true)]
pub(super) enum Step<Key, Value, Continuation> {
    Complete(Value),
    Read {
        child: Key,
        continuation: Continuation,
    },
}

#[invariant(true)]
struct Pending<Key, Continuation> {
    key: Key,
    continuation: Continuation,
}

/// A forward recurrence stores each completed state before it resumes its caller.
#[invariant(true)]
#[derive(Debug)]
pub(super) struct ForwardMemo<Key, Value> {
    entries: RefCell<HashMap<Key, Entry<Value>>>,
    checked: super::reference_checks::Checked<Key>,
}

impl<Key, Value> ForwardMemo<Key, Value>
where
    Key: Copy + Eq + Hash,
    Value: Copy,
{
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self {
            entries: RefCell::new(HashMap::new()),
            checked: Default::default(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn check_once(
        &self,
        cache: &super::MorphologyRecognitionCache,
        key: Key,
        check: impl FnOnce() -> bool,
    ) -> bool {
        super::reference_checks::once(cache, &self.checked, key, check)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> usize {
        self.entries.borrow().capacity()
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> usize {
        self.entries.borrow().len()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn completed(&self, key: Key) -> Option<Value> {
        match self.entries.borrow().get(&key).copied() {
            Some(Entry::Complete(value)) => Some(value),
            _ => None,
        }
    }

    /// Run the body for each new key. `note` runs once for each new key,
    /// before its body. Each table records its work count and its context
    /// there. The method takes the callback as an argument, so a new
    /// table cannot compile without it.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn evaluate<Continuation>(
        &self,
        root: Key,
        is_cancelled: impl Fn() -> bool,
        mut note: impl FnMut(Key),
        mut start: impl FnMut(Key) -> Step<Key, Value, Continuation>,
        mut resume: impl FnMut(Key, Continuation, Value) -> Step<Key, Value, Continuation>,
    ) -> Option<Value> {
        let mut evaluation = Evaluation {
            memo: self,
            active: None,
            parents: Vec::new(),
        };
        let mut key = root;
        let mut returned = None;
        loop {
            if is_cancelled() {
                return None;
            }
            let step = if let Some((continuation, value)) = returned.take() {
                resume(key, continuation, value)
            } else {
                let existing = self.entries.borrow().get(&key).copied();
                match existing {
                    Some(Entry::Complete(value)) => Step::Complete(value),
                    Some(Entry::Evaluating) => {
                        panic!("recognizer depends on a state under evaluation")
                    }
                    None => {
                        self.entries.borrow_mut().insert(key, Entry::Evaluating);
                        evaluation.active = Some(key);
                        note(key);
                        start(key)
                    }
                }
            };
            if is_cancelled() {
                return None;
            }
            match step {
                Step::Read {
                    child,
                    continuation,
                } => {
                    let parent = evaluation
                        .active
                        .take()
                        .expect("only an active state can read a child");
                    evaluation.parents.push(Pending {
                        key: parent,
                        continuation,
                    });
                    key = child;
                }
                Step::Complete(value) => {
                    if let Some(active) = evaluation.active.take() {
                        self.entries
                            .borrow_mut()
                            .insert(active, Entry::Complete(value));
                    }
                    let Some(parent) = evaluation.parents.pop() else {
                        return Some(value);
                    };
                    evaluation.active = Some(parent.key);
                    key = parent.key;
                    returned = Some((parent.continuation, value));
                }
            }
        }
    }
}

#[invariant(true)]
struct Evaluation<'a, Key: Copy + Eq + Hash, Value, Continuation> {
    memo: &'a ForwardMemo<Key, Value>,
    active: Option<Key>,
    parents: Vec<Pending<Key, Continuation>>,
}

impl<Key: Copy + Eq + Hash, Value, Continuation> Drop for Evaluation<'_, Key, Value, Continuation> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if self.active.is_none() && self.parents.is_empty() {
            return;
        }
        let mut entries = self.memo.entries.borrow_mut();
        if let Some(key) = self.active {
            entries.remove(&key);
        }
        for parent in &self.parents {
            entries.remove(&parent.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{ForwardMemo, Step};
    use bityzba::requires;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interruption_discards_active_states_and_allows_a_fresh_evaluation() {
        let memo = ForwardMemo::new();
        let cancelled = Cell::new(false);
        let result = memo.evaluate(
            0,
            || cancelled.get(),
            |_| {},
            |at| {
                if at < 3 {
                    Step::Read {
                        child: at + 1,
                        continuation: (),
                    }
                } else {
                    cancelled.set(true);
                    Step::Complete(true)
                }
            },
            |_, (), value| Step::Complete(value),
        );
        assert_eq!(result, None);
        assert!(memo.entries.borrow().is_empty());
        let result = memo.evaluate(
            0,
            || false,
            |_| {},
            |at| {
                if at < 3 {
                    Step::Read {
                        child: at + 1,
                        continuation: (),
                    }
                } else {
                    Step::Complete(true)
                }
            },
            |_, (), value| Step::Complete(value),
        );
        assert_eq!(result, Some(true));
        assert_eq!(memo.entries.borrow().len(), 4);
    }
}
