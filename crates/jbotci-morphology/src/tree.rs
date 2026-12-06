//! Morphology parse tree model.

use std::{fmt, sync::Arc};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, requires};
use jbotci_source::SourceSpan;
use jbotci_tree::pretty_debug::{PrettyDebug, PrettyDebugWriter};
use jbotci_tree::tree_model;
use serde::{Deserialize, Serialize};
use vec1::Vec1;

use crate::{Cmavo, Phonemes, Selmaho};

/// A word span with the original source span of its dialect expansion, if any.
///
/// The crate root exports this type. The generated tree `AtomRef` exposes it
/// to other crates, so they must be able to name it in their own signatures.
#[invariant(true)]
#[derive(Clone, Serialize, Deserialize)]
pub struct WordSource {
    span: Arc<SourceSpan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dialect_origin: Option<Arc<SourceSpan>>,
}

impl WordSource {
    #[requires(true)]
    #[ensures(ret.dialect_origin().is_none())]
    pub(crate) fn original(span: SourceSpan) -> Self {
        Self {
            span: Arc::new(span),
            dialect_origin: None,
        }
    }

    #[requires(true)]
    #[ensures(ret.span() == self.span() && ret.dialect_origin() == Some(self.span()))]
    pub(crate) fn expanded(&self) -> Self {
        Self {
            span: Arc::clone(&self.span),
            dialect_origin: Some(Arc::clone(&self.span)),
        }
    }

    #[requires(true)]
    #[ensures(ret.dialect_origin() == old(self.dialect_origin.clone()).as_deref())]
    pub(crate) fn with_span(self, span: SourceSpan) -> Self {
        Self {
            span: Arc::new(span),
            dialect_origin: self.dialect_origin,
        }
    }

    /// The span attributed to the word at its current location.
    #[requires(true)]
    #[ensures(true)]
    pub fn span(&self) -> &SourceSpan {
        &self.span
    }

    /// Return the shared span at the current source location.
    #[requires(true)]
    #[ensures(Arc::as_ptr(&ret) == old(Arc::as_ptr(&self.span)))]
    pub(crate) fn into_span_arc(self) -> Arc<SourceSpan> {
        self.span
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn dialect_origin(&self) -> Option<&SourceSpan> {
        self.dialect_origin.as_deref()
    }
}

impl fmt::Debug for WordSource {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.span.fmt(formatter)
    }
}

#[bityzba::contract_trait]
impl PrettyDebug for WordSource {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        self.span.fmt_pretty(out)
    }
}

// A remapped word compares with the same word read at its new location.
impl PartialEq for WordSource {
    #[requires(true)]
    #[ensures(ret == (self.span() == other.span()))]
    fn eq(&self, other: &Self) -> bool {
        self.span == other.span
    }
}

impl Eq for WordSource {}

tree_model! {
    #![tree_pretty_debug]

    #[invariant(::Cmavo => span.span().char_len() > 0)]
    #[invariant(::Gismu => span.span().char_len() > 0)]
    #[invariant(::Lujvo => span.span().char_len() > 0)]
    #[invariant(::Fuhivla => span.span().char_len() > 0)]
    #[invariant(::Cmevla => span.span().char_len() > 0)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub enum Word {
        Cmavo {
            phonemes: Phonemes,
            #[serde(flatten)]
            span: WordSource,
        },
        Gismu {
            phonemes: Phonemes,
            #[serde(flatten)]
            span: WordSource,
        },
        Lujvo {
            #[tree_child(primary)]
            parts: Vec1<LujvoPart>,
            #[serde(flatten)]
            span: WordSource,
        },
        Fuhivla {
            phonemes: Phonemes,
            #[serde(flatten)]
            span: WordSource,
        },
        Cmevla {
            phonemes: Phonemes,
            #[serde(flatten)]
            span: WordSource,
        },
    }

    #[invariant(::Rafsi(_) => true)]
    #[invariant(::Hyphen(_) => true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub enum LujvoPart {
        Rafsi(Phonemes),
        Hyphen(Phonemes),
    }

    #[invariant(span.char_len() == text.chars().count(), "verbatim text must match span length")]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Verbatim {
        pub span: Arc<SourceSpan>,
        pub text: String,
    }

    /// One raw word, with the shared Y+BU reader exception.
    #[invariant(match word.as_data() {
        data!(WordLike::PlainWord(word)) => !word.is_selmaho(Selmaho::Lohai) && !word.is_selmaho(Selmaho::Lehai),
        data!(WordLike::LerfuWord { base, bu }) => bu.is_cmavo(Cmavo::Bu) && base.bare_word().is_some_and(Word::is_hesitation),
        _ => false,
    })]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct ReplacementQuoteWord {
        #[tree_child(primary)]
        pub word: WordLike,
    }

    /// One run of raw words in a replacement quote.
    #[invariant(marker.is_selmaho(Selmaho::Lohai))]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct ReplacementQuoteRun {
        pub marker: Word,
        #[tree_child(primary)]
        pub words: Vec<ReplacementQuoteWord>,
    }

    #[invariant(::PlainWord(_) => true)]
    #[invariant(::QuotedWord => zo.is_cmavo(Cmavo::Zo))]
    #[invariant(::SelmahoQuotedWord => mahoi.is_cmavo(Cmavo::Mahoi))]
    #[invariant(::DelimitedNonLojbanQuote => zoi.is_selmaho(Selmaho::Zoi)
        && crate::canonical_text_eq(
            opening_delimiter.phonemes().as_str(),
            closing_delimiter.phonemes().as_str(),
        )
        && opening_delimiter.span().byte_end <= quoted_text.span.byte_start
        && quoted_text.span.byte_end <= closing_delimiter.span().byte_start)]
    #[invariant(::QuotedWords => lohu.is_cmavo(Cmavo::Lohu) && lehu.is_cmavo(Cmavo::Lehu))]
    #[invariant(::ReplacementQuote => runs.len() <= 2 && lehai.is_cmavo(Cmavo::Lehai)
        && runs.first().is_none_or(|run| {
            run.marker.span().byte_end <= lehai.span().byte_start
                && run.marker.span().char_end <= lehai.span().char_start
        }))]
    #[bityzba::expensive_invariant(match self.as_data() {
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            crate::replacement_quote_spans_in_source_order(runs, lehai)
        },
        _ => true,
    })]
    // The spans inside one word must have ordered source attribution. This
    // invariant makes a word with overlapping parts impossible to construct
    // in an expensive-contract build, instead of failing later in `Token`.
    #[bityzba::expensive_invariant(crate::word_like_has_ordered_source_attribution(self))]
    #[invariant(::DelimitedWordQuote => super::is_single_word_quote_marker(marker))]
    #[invariant(::LerfuWord => bu.is_cmavo(Cmavo::Bu))]
    #[invariant(::ZeiCompound => zei.is_cmavo(Cmavo::Zei))]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
    pub enum WordLike {
        PlainWord(#[tree_child(primary)] Word),
        QuotedWord {
            zo: Box<Word>,
            #[tree_child(primary)]
            word: Box<Word>,
        },
        SelmahoQuotedWord {
            mahoi: Box<Word>,
            #[tree_child(primary)]
            word: Box<Word>,
        },
        DelimitedNonLojbanQuote {
            zoi: Box<Word>,
            opening_delimiter: Box<Word>,
            quoted_text: Box<Verbatim>,
            closing_delimiter: Box<Word>,
        },
        QuotedWords {
            lohu: Box<Word>,
            #[tree_child(primary)]
            quoted_words: Vec<Word>,
            lehu: Box<Word>,
        },
        ReplacementQuote {
            #[tree_child(primary)]
            runs: Vec<ReplacementQuoteRun>,
            lehai: Box<Word>,
        },
        DelimitedWordQuote {
            marker: Box<Word>,
            #[tree_child(primary)]
            quoted_text: Box<Verbatim>,
        },
        LerfuWord {
            #[tree_child(primary)]
            base: Box<WordLike>,
            bu: Box<Word>,
        },
        ZeiCompound {
            left: Box<WordLike>,
            zei: Box<Word>,
            #[tree_child(primary)]
            right: Box<Word>,
        },
    }
}
