//! The identity of a stored spelling in the exact indexes.
//!
//! Most stored spellings have a lookup key: the text that
//! [`crate::normalize_lookup_query`] makes from them. Some nonempty spellings
//! have no letter that the key converter can read, for example a headword in
//! a script that it does not support (`語`) or punctuation (`#`). Such a
//! spelling is identified by its exact text, in a separate literal variant.
//! A literal key is never a pronounceable form: its searchable text is empty,
//! and its text never goes to a normalizer as a reading. No key is empty, so
//! two spellings with no readable letters never share one index row.

use bityzba::{invariant, new, requires};

/// Which rule made a stored key. A literal key sorts before every canonical
/// key, so the literal rows come first in an index, where the shared empty
/// row was before.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoredKeyKind {
    /// The exact original spelling, which has no readable letters.
    Literal,
    /// The nonempty lookup key of the spelling.
    Canonical,
}

/// A borrowed stored key. Generated static index rows use this type.
///
/// The const constructors refuse empty text. A static row with a nonempty
/// key compiles:
///
/// ```
/// static KEY: jbotci_dictionary::StoredKeyRef<'static> =
///     jbotci_dictionary::StoredKeyRef::canonical("klama");
/// assert_eq!(KEY.text(), "klama");
/// ```
///
/// A static row with an empty key does not compile:
///
/// ```compile_fail
/// static KEY: jbotci_dictionary::StoredKeyRef<'static> =
///     jbotci_dictionary::StoredKeyRef::canonical("");
/// ```
#[invariant(true, "private fields are validated by the const constructors")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoredKeyRef<'a> {
    kind: StoredKeyKind,
    text: &'a str,
}

impl<'a> StoredKeyRef<'a> {
    /// The key of a spelling whose lookup key is `text`.
    #[requires(!text.is_empty())]
    #[ensures(ret.text.len() == text.len())]
    pub const fn canonical(text: &'a str) -> Self {
        assert!(!text.is_empty(), "a stored key is never empty");
        Self {
            kind: StoredKeyKind::Canonical,
            text,
        }
    }

    /// The key of a spelling with no readable letters, which is `text`.
    #[requires(!text.is_empty())]
    #[ensures(ret.text.len() == text.len())]
    pub const fn literal(text: &'a str) -> Self {
        assert!(!text.is_empty(), "a stored key is never empty");
        Self {
            kind: StoredKeyKind::Literal,
            text,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn kind(self) -> StoredKeyKind {
        self.kind
    }

    /// The exact text of the key: the lookup key, or the original spelling
    /// of a literal key.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn text(self) -> &'a str {
        self.text
    }

    /// The lookup key, or `None` for a literal key.
    #[requires(true)]
    #[ensures(ret.is_some() == (self.kind == StoredKeyKind::Canonical))]
    pub fn canonical_text(self) -> Option<&'a str> {
        (self.kind == StoredKeyKind::Canonical).then_some(self.text)
    }

    /// The text that a pattern search reads. A literal key has none, as
    /// the empty key had before.
    #[requires(true)]
    #[ensures(ret.is_empty() == (self.kind == StoredKeyKind::Literal))]
    pub fn searchable_text(self) -> &'a str {
        self.canonical_text().unwrap_or("")
    }

    #[requires(true)]
    #[ensures(ret.kind == self.kind && ret.text == self.text)]
    pub fn to_owned(self) -> StoredKey {
        new!(StoredKey {
            kind: self.kind,
            text: self.text.to_owned(),
        })
    }
}

#[cfg(test)]
thread_local! {
    static LITERAL_BYTES_COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The bytes that literal keys copied from their spellings on this thread
/// since the last call, which resets the count.
#[cfg(test)]
#[requires(true)]
#[ensures(LITERAL_BYTES_COPIED.get() == 0)]
pub(crate) fn take_literal_bytes_copied() -> usize {
    LITERAL_BYTES_COPIED.replace(0)
}

/// An owned stored key. The owned index builder makes these.
#[invariant(!text.is_empty(), "a stored key is never empty")]
#[expensive_invariant(
    match kind {
        StoredKeyKind::Canonical => crate::normalize_lookup_query(text) == *text,
        StoredKeyKind::Literal => crate::normalize_lookup_query(text).is_empty(),
    },
    "the kind is the one that the spelling gives"
)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoredKey {
    kind: StoredKeyKind,
    text: String,
}

impl StoredKey {
    /// The key of a stored spelling, or `None` for empty text.
    #[requires(true)]
    #[ensures(ret.is_some() == !raw.is_empty())]
    #[ensures(ret.as_ref().is_none_or(|key| key.kind == StoredKeyKind::Canonical || key.text == raw))]
    pub fn of(raw: &str) -> Option<Self> {
        Self::of_cancellable(raw, &jbotci_interrupt::CancellationToken::never())
            .expect("a never-cancelled token never interrupts stored key normalization")
    }

    /// Cooperatively cancellable form of [`Self::of`].
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|key| key.is_some() == !raw.is_empty()))]
    pub fn of_cancellable(
        raw: &str,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Result<Option<Self>, jbotci_interrupt::Interrupted> {
        if raw.is_empty() {
            return Ok(None);
        }
        let canonical = crate::normalize_lookup_query_cancellable(raw, cancellation)?;
        Ok(Some(if canonical.is_empty() {
            let text = raw.to_owned();
            #[cfg(test)]
            LITERAL_BYTES_COPIED.set(LITERAL_BYTES_COPIED.get() + text.len());
            new!(StoredKey {
                kind: StoredKeyKind::Literal,
                text,
            })
        } else {
            new!(StoredKey {
                kind: StoredKeyKind::Canonical,
                text: canonical,
            })
        }))
    }

    #[requires(true)]
    #[ensures(ret.kind() == self.kind && ret.text() == self.text)]
    pub fn as_key_ref(&self) -> StoredKeyRef<'_> {
        StoredKeyRef {
            kind: self.kind,
            text: &self.text,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn kind(&self) -> StoredKeyKind {
        self.kind
    }

    /// See [`StoredKeyRef::text`].
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Leak the text, for a table that lives as long as the program, such
    /// as a table that a build script generates.
    #[requires(true)]
    #[ensures(ret.kind() == old(self.kind))]
    pub fn into_leaked(self) -> StoredKeyRef<'static> {
        let data = self.into_data();
        StoredKeyRef {
            kind: data.kind,
            text: Box::leak(data.text.into_boxed_str()),
        }
    }

    /// See [`StoredKeyRef::searchable_text`].
    #[requires(true)]
    #[ensures(ret.is_empty() == (self.kind == StoredKeyKind::Literal))]
    pub fn searchable_text(&self) -> &str {
        self.as_key_ref().searchable_text()
    }
}
