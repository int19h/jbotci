//! Source-backed syntax AST model and generated tree traversal.

// The syntax AST mirrors the source grammar and v0 constructors.
// Boxing only for enum-size symmetry would obscure that shape during the port.
#![allow(clippy::large_enum_variant)]

use std::{
    fmt,
    hash::{Hash, Hasher},
    sync::Arc,
};

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, expensive_requires,
    invariant, new, requires,
};
use jbotci_morphology::{Cmavo, Selmaho, SourceAttributionOrder, Word, WordLike};
use jbotci_source::SourceSpan;
use jbotci_tree::FieldRef;
use jbotci_tree::pretty_debug::{PrettyDebug, PrettyDebugWriter};
use serde::ser::{SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};
use vec1::Vec1;

#[invariant(::MissingRequiredField => span.is_empty() && !expected.is_empty())]
#[expensive_invariant(::SkippedTokens => syntax_recovery_tokens_have_ordered_source_attribution(tokens))]
#[derive(Debug, jbotci_tree::PrettyDebug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SyntaxRecoveryItem {
    /// Tokens skipped while recovering, in parser-stream order.
    ///
    /// Words from the same dialect expansion can share one source span.
    /// This includes core words and modifiers.
    SkippedTokens {
        error_index: usize,
        tokens: Vec1<Token>,
    },
    MissingRequiredField {
        error_index: usize,
        span: Arc<jbotci_source::SourceSpan>,
        expected: String,
    },
}

#[contract_trait]
impl jbotci_tree::RecoveryItemState for SyntaxRecoveryItem {
    type JsonWord = WordLike;

    #[requires(true)]
    #[ensures(true)]
    fn recovery_item_kind(&self) -> jbotci_tree::RecoveryItemKind {
        match self.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens { .. }) => {
                jbotci_tree::RecoveryItemKind::Invalid
            }
            data!(SyntaxRecoveryItem::MissingRequiredField { .. }) => {
                jbotci_tree::RecoveryItemKind::Missing
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_source_spans(&self, visitor: &mut dyn FnMut(&jbotci_source::SourceSpan)) {
        match self.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens { tokens, .. }) => {
                for token in tokens {
                    for span in token.source_spans() {
                        visitor(span);
                    }
                }
            }
            data!(SyntaxRecoveryItem::MissingRequiredField { span, .. }) => visitor(span),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_json_payload<V>(&self, visitor: &mut V) -> Option<V::Handle>
    where
        V: jbotci_tree::RecoveryItemJsonVisitor<Word = Self::JsonWord>,
    {
        let mut fields = Vec::new();
        match self.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens {
                error_index,
                tokens
            }) => {
                fields.push(("kind".to_owned(), visitor.serialize(&"skipped-tokens")?));
                fields.push(("error_index".to_owned(), visitor.serialize(error_index)?));
                let mut encoded = Vec::with_capacity(tokens.len());
                for token in tokens {
                    encoded.push(token.visit_json_payload(visitor)?);
                }
                fields.push(("tokens".to_owned(), visitor.array(encoded)));
            }
            data!(SyntaxRecoveryItem::MissingRequiredField {
                error_index,
                span,
                expected,
            }) => {
                fields.push((
                    "kind".to_owned(),
                    visitor.serialize(&"missing-required-field")?,
                ));
                fields.push(("error_index".to_owned(), visitor.serialize(error_index)?));
                fields.push(("span".to_owned(), visitor.serialize(span)?));
                fields.push(("expected".to_owned(), visitor.serialize(expected)?));
            }
        }
        Some(visitor.object(fields))
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_error_index(&self) -> Option<usize> {
        match self.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens { error_index, .. }) => Some(*error_index),
            data!(SyntaxRecoveryItem::MissingRequiredField { error_index, .. }) => {
                Some(*error_index)
            }
        }
    }
}

impl SyntaxRecoveryItem {
    /// Return the syntax tokens retained by a skipped-token recovery item.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self.as_data(), data!(SyntaxRecoveryItem::SkippedTokens { .. })))]
    pub fn skipped_tokens(&self) -> Option<&[Token]> {
        match self.as_data() {
            data!(SyntaxRecoveryItem::SkippedTokens { tokens, .. }) => Some(tokens.as_slice()),
            data!(SyntaxRecoveryItem::MissingRequiredField { .. }) => None,
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn syntax_recovery_tokens_have_ordered_source_attribution(tokens: &Vec1<Token>) -> bool {
    let mut order = TokenSourceAttributionOrder::new();
    for token in tokens {
        order.observe_token(token);
    }
    order.is_ordered()
}

/// Visit syntax tokens with the same attribution rule as morphology words.
#[invariant(true)]
#[derive(Debug)]
pub(crate) struct TokenSourceAttributionOrder<'tokens>(SourceAttributionOrder<'tokens>);

impl<'tokens> TokenSourceAttributionOrder<'tokens> {
    #[requires(true)]
    #[ensures(ret.is_ordered())]
    pub(crate) fn new() -> Self {
        Self(SourceAttributionOrder::new())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn observe_token(&mut self, token: &'tokens Token) {
        token
            .as_indicators()
            .visit_source_attributions(&mut |span, origin| self.0.observe(span, origin));
    }

    #[requires(true)]
    #[ensures(ret == self.conflict().is_none())]
    pub(crate) fn is_ordered(&self) -> bool {
        self.conflict().is_none()
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|(previous_end, start)| start < previous_end))]
    pub(crate) fn conflict(&self) -> Option<(usize, usize)> {
        self.0.conflict()
    }
}

#[cfg(test)]
mod source_attribution_tests {
    use jbotci_morphology::{
        MorphologyOptions, Phonemes, WordKind,
        segment_words_with_modifiers_with_options_and_source_id,
    };
    use jbotci_source::{SourceId, SourceSpan};

    use super::*;
    use crate::{ContinuationError, ParseOptions, PreparedTokenOrderError, SyntaxError};

    #[requires(!phonemes.is_empty())]
    #[requires(byte_start < byte_end)]
    #[ensures(ret.span().byte_start == byte_start && ret.span().byte_end == byte_end)]
    fn word_with_span(
        phonemes: &str,
        source_id: Option<&str>,
        byte_start: usize,
        byte_end: usize,
    ) -> Word {
        let span = SourceSpan::new(
            source_id.map(|source_id| SourceId(source_id.to_owned())),
            byte_start,
            byte_end,
            byte_start,
            byte_end,
        )
        .expect("ordered test span");
        let phonemes = Phonemes::from_canonical(phonemes.to_owned()).expect("canonical phonemes");
        Word::from_kind(WordKind::Cmavo, phonemes, span)
    }

    #[requires(!phonemes.is_empty())]
    #[requires(byte_start < byte_end)]
    #[ensures(ret.source_spans().len() == 1)]
    fn token_with_span(
        phonemes: &str,
        source_id: Option<&str>,
        byte_start: usize,
        byte_end: usize,
    ) -> Token {
        Token::bare(WordLike::bare(word_with_span(
            phonemes, source_id, byte_start, byte_end,
        )))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expanded_tokens(input: &str, formula: &str) -> Vec<Token> {
        let dialect = jbotci_dialect::parse_dialect_definition(formula).unwrap();
        let cancellation = jbotci_interrupt::CancellationToken::trip_after_checks(1_000_000);
        let options = MorphologyOptions::default()
            .with_dialect_definition(&dialect)
            .with_cancellation(&cancellation);
        let words = segment_words_with_modifiers_with_options_and_source_id(input, &options, None)
            .expect("valid morphology");
        crate::syntax_tokens(&words).expect("ordered dialect expansion")
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_rejected_words(words: &[WordLike], expected: PreparedTokenOrderError) {
        let budget = jbotci_interrupt::CancellationToken::trip_after_checks(1_000_000);
        let options = ParseOptions::default().with_cancellation(&budget);
        assert_eq!(crate::syntax_tokens(words).unwrap_err(), expected);
        assert_eq!(
            crate::expected_continuations(words, &options),
            Err(ContinuationError::InvalidPreparedTokenOrder(expected)),
        );
        let error = SyntaxError::InvalidPreparedTokenOrder(expected);
        assert_eq!(
            crate::parse_syntax_tree_with_options(words, &options).unwrap_err(),
            error
        );
        assert_eq!(
            crate::parse_syntax_tree_recovered_with_source_and_options(words, "", &options)
                .unwrap_err(),
            error,
        );
        assert_eq!(
            crate::parse_syntax_tree_recovered_with_source_and_options_attempt(words, "", &options)
                .result
                .unwrap_err(),
            error,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_rejected_tokens(tokens: &[Token], expected: PreparedTokenOrderError) {
        assert!(!syntax_recovery_tokens_have_ordered_source_attribution(
            &Vec1::try_from_vec(tokens.to_vec()).unwrap(),
        ));
        assert_eq!(crate::syntax_text_structure(tokens).unwrap_err(), expected,);
        let words = tokens
            .iter()
            .map(|token| token.core_word().clone())
            .collect::<Vec<_>>();
        assert_rejected_words(&words, expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn with_indicators_derive_matches_debug() {
        use jbotci_tree::pretty_debug::RawDebug;

        let bare = WithIndicators::bare(25usize);
        let emphasized = WithIndicators::emphasized(word_with_span("ba'e", None, 0, 4), 25usize);
        let indicated = WithIndicators::with_indicator(
            emphasized.clone(),
            word_with_span("ui", None, 5, 7),
            Some(word_with_span("nai", None, 8, 11)),
        );
        for value in [bare, emphasized, indicated] {
            let mut actual = String::new();
            RawDebug(&value)
                .write(&mut actual)
                .expect("write to string");
            assert_eq!(actual, format!("{value:#?}"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_stream_is_vacuously_ordered() {
        assert!(TokenSourceAttributionOrder::new().is_ordered());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_adjacent_core_attribution_is_ordered() {
        let tokens =
            Vec1::try_from_vec(expanded_tokens("po do", "(jboponei)")).expect("non-empty tokens");

        assert!(syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_adjacent_core_attribution_with_bahe_and_ui_is_ordered() {
        let tokens = Vec1::try_from_vec(expanded_tokens("ba'e po ui do", "(jboponei)"))
            .expect("non-empty tokens");

        assert!(syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_core_does_not_mask_overlapping_modifier_attribution() {
        let mut expanded = expanded_tokens("po", "(jboponei)").into_iter();
        let lo = expanded.next().unwrap();
        let suhu = expanded.next().unwrap();
        let lo = Token::with_indicator(lo, word_with_span("ui", None, 5, 7), None);
        let tokens = Vec1::try_from_vec(vec![lo, suhu]).expect("non-empty tokens");

        assert!(!syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_modifiers_share_attribution_with_their_core_and_siblings() {
        let mut tokens = expanded_tokens("ko'oi", "((ko'oi -> lo ba'e ku ui))");
        assert_eq!(tokens.len(), 2);
        let terminator = tokens.pop().unwrap();
        let head = tokens.pop().unwrap();
        let spans = terminator.source_spans();
        assert_eq!(spans, vec![head.source_spans()[0]; 3]);
        assert!(syntax_recovery_tokens_have_ordered_source_attribution(
            &Vec1::new(terminator.clone())
        ));
        assert!(syntax_recovery_tokens_have_ordered_source_attribution(
            &Vec1::try_from_vec(vec![head, terminator]).unwrap(),
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_word_cannot_reuse_an_expansion_span() {
        let mut tokens = expanded_tokens("po", "(jboponei)");
        let span = tokens[0].source_spans()[0].clone();
        let ordinary = Word::from_kind(
            WordKind::Cmavo,
            Phonemes::from_canonical("do".to_owned()).unwrap(),
            span,
        );
        tokens[1] = Token::bare(WordLike::bare(ordinary));
        assert_eq!(tokens[0].source_spans(), tokens[1].source_spans());
        assert!(!syntax_recovery_tokens_have_ordered_source_attribution(
            &Vec1::try_from_vec(tokens).unwrap(),
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn remapped_words_from_distinct_expansions_cannot_share_a_span() {
        let tokens = expanded_tokens("po po", "(jboponei)");
        let first = tokens[0].clone();
        let second = tokens[2].core_word().bare_word().unwrap().clone();
        let same_span = first.source_spans()[0];
        let second = jbotci_morphology::map_word_spans(second, &|_| Ok(same_span.clone())).unwrap();
        assert_eq!(second.span(), same_span);
        assert_ne!(
            first.core_word().bare_word().unwrap().dialect_origin(),
            second.dialect_origin()
        );
        assert_rejected_tokens(
            &[first, Token::bare(WordLike::bare(second))],
            new!(PreparedTokenOrderError {
                token_index: 1,
                previous_byte_end: 2,
                byte_start: 0,
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_words_cannot_share_a_span() {
        assert_rejected_tokens(
            &[
                token_with_span("mi", None, 0, 2),
                token_with_span("do", None, 0, 2),
            ],
            new!(PreparedTokenOrderError {
                token_index: 1,
                previous_byte_end: 2,
                byte_start: 0,
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nonidentical_overlapping_attribution_is_rejected() {
        assert_rejected_tokens(
            &[
                token_with_span("lo", None, 2, 5),
                token_with_span("do", None, 4, 6),
            ],
            new!(PreparedTokenOrderError {
                token_index: 1,
                previous_byte_end: 5,
                byte_start: 4,
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn matching_offsets_from_different_sources_are_rejected() {
        assert_rejected_tokens(
            &[
                token_with_span("lo", Some("left"), 2, 4),
                token_with_span("do", Some("right"), 2, 4),
            ],
            new!(PreparedTokenOrderError {
                token_index: 1,
                previous_byte_end: 4,
                byte_start: 2,
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn out_of_order_bahe_is_rejected_before_attachment() {
        let span = SourceSpan::new(None, 3, 8, 3, 8).unwrap();
        let phonemes = Phonemes::from_canonical("viska".to_owned()).unwrap();
        let viska = Word::from_kind(WordKind::Gismu, phonemes, span);
        assert_rejected_tokens(
            &[
                token_with_span("mi", None, 0, 2),
                Token::bare(WordLike::bare(viska)),
                token_with_span("ba'e", None, 18, 22),
                token_with_span("lo", None, 9, 11),
                token_with_span("ku", None, 12, 14),
            ],
            new!(PreparedTokenOrderError {
                token_index: 3,
                previous_byte_end: 22,
                byte_start: 9,
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn continuation_rejects_out_of_order_trailing_bahe() {
        let span = SourceSpan::new(None, 4, 9, 4, 9).unwrap();
        let phonemes = Phonemes::from_canonical("klama".to_owned()).unwrap();
        let klama = Word::from_kind(WordKind::Gismu, phonemes, span);
        assert_rejected_words(
            &[
                WordLike::bare(klama),
                WordLike::bare(word_with_span("ba'e", None, 2, 12)),
            ],
            new!(PreparedTokenOrderError {
                token_index: 1,
                previous_byte_end: 9,
                byte_start: 2,
            }),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_validation_checks_spans_inside_one_word_like() {
        let base = WordLike::bare(word_with_span("mi", None, 0, 2));
        let letter = WordLike::letter(base, word_with_span("bu", None, 1, 3));
        assert_rejected_words(
            &[letter],
            new!(PreparedTokenOrderError {
                token_index: 0,
                previous_byte_end: 2,
                byte_start: 1,
            }),
        );
    }
}

#[invariant(true)]
#[derive(Debug, jbotci_tree::PrettyDebug, Clone, PartialEq, Eq)]
pub struct WithFreeModifiers<T, F> {
    pub value: T,
    pub free_modifiers: Vec<F>,
}

impl<T, F> WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    pub fn new(value: T, free_modifiers: Vec<F>) -> Self {
        Self {
            value,
            free_modifiers,
        }
    }
}

impl<T: Serialize, F: Serialize> Serialize for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if self.free_modifiers.is_empty() {
            return self.value.serialize(serializer);
        }
        let mut seq = serializer.serialize_seq(Some(1 + self.free_modifiers.len()))?;
        seq.serialize_element(&self.value)?;
        for free_modifier in &self.free_modifiers {
            seq.serialize_element(free_modifier)?;
        }
        seq.end()
    }
}

#[invariant(::Plain(_) => true)]
#[invariant(::Emphasized { bahe, extra_bahe, .. } =>
    is_bahe_modifier_word(bahe)
        && extra_bahe.iter().all(is_bahe_modifier_word))]
#[invariant(::WithIndicator {
    indicator_bahe,
    indicator,
    nai_bahe,
    nai,
    ..
} =>
    indicator_bahe.iter().all(is_bahe_modifier_word)
        && crate::is_indicator_word(indicator)
        && nai_bahe.iter().all(is_bahe_modifier_word)
        && nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
#[derive(jbotci_tree::PrettyDebug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WithIndicators<T> {
    Plain(T),
    Emphasized {
        bahe: Word,
        extra_bahe: Vec<Word>,
        word_like: T,
    },
    WithIndicator {
        base: Arc<WithIndicators<T>>,
        indicator_bahe: Vec<Word>,
        indicator: Word,
        nai_bahe: Vec<Word>,
        nai: Option<Word>,
    },
}

impl<T> WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    pub fn bare(word_like: T) -> Self {
        new!(WithIndicators::Plain(word_like))
    }

    #[requires(is_bahe_modifier_word(&bahe))]
    #[ensures(true)]
    pub fn emphasized(bahe: Word, word_like: T) -> Self {
        new!(WithIndicators::Emphasized {
            bahe,
            extra_bahe: Vec::new(),
            word_like,
        })
    }

    #[requires(is_bahe_modifier_word(&bahe))]
    #[requires(extra_bahe.iter().all(is_bahe_modifier_word))]
    #[ensures(true)]
    pub fn emphasized_with_extra_bahe(bahe: Word, extra_bahe: Vec<Word>, word_like: T) -> Self {
        new!(WithIndicators::Emphasized {
            bahe,
            extra_bahe,
            word_like,
        })
    }

    #[requires(crate::is_indicator_word(&indicator))]
    #[requires(nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
    #[ensures(true)]
    pub fn with_indicator(base: WithIndicators<T>, indicator: Word, nai: Option<Word>) -> Self {
        Self::with_indicator_with_modifiers(base, Vec::new(), indicator, Vec::new(), nai)
    }

    #[requires(indicator_bahe.iter().all(is_bahe_modifier_word))]
    #[requires(crate::is_indicator_word(&indicator))]
    #[requires(nai_bahe.iter().all(is_bahe_modifier_word))]
    #[requires(nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
    #[ensures(true)]
    pub fn with_indicator_with_modifiers(
        base: WithIndicators<T>,
        indicator_bahe: Vec<Word>,
        indicator: Word,
        nai_bahe: Vec<Word>,
        nai: Option<Word>,
    ) -> Self {
        new!(WithIndicators::WithIndicator {
            base: Arc::new(base),
            indicator_bahe,
            indicator,
            nai_bahe,
            nai,
        })
    }
}

// Match derived Debug with a bound on T. A bound on the recursive field
// type would require WithIndicators<T> to implement Debug first.
impl<T: fmt::Debug> fmt::Debug for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_data() {
            data!(WithIndicators::Plain(word_like)) => {
                formatter.debug_tuple("Plain").field(word_like).finish()
            }
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => formatter
                .debug_struct("Emphasized")
                .field("bahe", bahe)
                .field("extra_bahe", extra_bahe)
                .field("word_like", word_like)
                .finish(),
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => formatter
                .debug_struct("WithIndicator")
                .field("base", base)
                .field("indicator_bahe", indicator_bahe)
                .field("indicator", indicator)
                .field("nai_bahe", nai_bahe)
                .field("nai", nai)
                .finish(),
        }
    }
}

impl<T: Clone> WithIndicators<T> {
    #[requires(is_bahe_modifier_word(&bahe))]
    #[ensures(true)]
    pub fn with_prepended_bahe(&self, bahe: Word) -> Self {
        match self.as_data() {
            data!(WithIndicators::Plain(word_like)) => Self::emphasized(bahe, word_like.clone()),
            data!(WithIndicators::Emphasized {
                bahe: first_bahe,
                extra_bahe,
                word_like,
            }) => {
                let mut new_extra = Vec::with_capacity(extra_bahe.len() + 1);
                new_extra.push(first_bahe.clone());
                new_extra.extend(extra_bahe.iter().cloned());
                Self::emphasized_with_extra_bahe(bahe, new_extra, word_like.clone())
            }
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => new!(WithIndicators::WithIndicator {
                base: Arc::new(base.with_prepended_bahe(bahe)),
                indicator_bahe: indicator_bahe.clone(),
                indicator: indicator.clone(),
                nai_bahe: nai_bahe.clone(),
                nai: nai.clone(),
            }),
        }
    }
}

#[requires(true)]
#[ensures(ret == word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe]))]
fn is_bahe_modifier_word(word: &Word) -> bool {
    word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe])
}

/// Source attribution has two cases. A malformed token is a contract
/// violation by the caller: the `expensive_requires` on the constructors
/// below cover the spans inside one word and the modifier words around it,
/// so building a `Token` from overlapping spans panics in an
/// expensive-contract build. A malformed sequence of valid tokens is not a
/// contract violation. The syntax entry points validate the word stream
/// first and return the typed `PreparedTokenOrderError` for that case, so
/// entry-point callers get the typed error instead of the panic. `WordLike`
/// has no general attribution invariant: it is the entry points' input type.
/// Two quote variants keep their own older order invariants:
/// `DelimitedNonLojbanQuote` and `ReplacementQuote`. `DelimitedNonLojbanQuote`
/// panics in every build. `ReplacementQuote` panics in every build for its
/// first marker and `lehai`, and in an expensive-contract build for its other
/// spans. A caller-built word of any other shape with overlapping spans
/// reaches the typed error in every build.
#[invariant(self.core_word().byte_range().is_some(), "syntax tokens must cover source bytes")]
#[expensive_invariant(self.as_indicators().has_ordered_source_attribution())]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(Arc<WithIndicators<WordLike>>);

/// Parser-local identity for a token allocation.
///
/// This owns an `Arc` so its pointer cannot be reused while it is a cache key.
/// Equality and hashing deliberately use allocation identity, not the token's
/// structural contents or source attribution.
#[invariant(true)]
#[derive(Clone)]
pub(crate) struct TokenIdentity(Arc<WithIndicators<WordLike>>);

impl PartialEq for TokenIdentity {
    #[requires(true)]
    #[ensures(ret == Arc::ptr_eq(&self.0, &other.0))]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for TokenIdentity {}

impl Hash for TokenIdentity {
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl fmt::Debug for TokenIdentity {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("TokenIdentity")
            .field(&Arc::as_ptr(&self.0))
            .finish()
    }
}

#[requires(true)]
#[ensures(true)]
fn indicated_has_ordered_source_attribution(
    base: &Token,
    indicator_bahe: &[Word],
    indicator: &Word,
    nai_bahe: &[Word],
    nai: Option<&Word>,
) -> bool {
    let mut order = SourceAttributionOrder::new();
    base.as_indicators()
        .visit_source_attributions(&mut |span, origin| order.observe(span, origin));
    for bahe in indicator_bahe {
        order.observe(bahe.span(), bahe.dialect_origin());
    }
    order.observe(indicator.span(), indicator.dialect_origin());
    for bahe in nai_bahe {
        order.observe(bahe.span(), bahe.dialect_origin());
    }
    if let Some(nai) = nai {
        order.observe(nai.span(), nai.dialect_origin());
    }
    order.conflict().is_none()
}

impl Token {
    #[requires(true)]
    #[expensive_requires(indicators.has_ordered_source_attribution())]
    #[ensures(true)]
    pub fn from_indicators(indicators: WithIndicators<WordLike>) -> Self {
        new!(Token(Arc::new(indicators)))
    }

    #[requires(true)]
    #[expensive_requires({
        let mut order = SourceAttributionOrder::new();
        word_like.visit_source_attributions(&mut |span, origin| order.observe(span, origin));
        order.conflict().is_none()
    })]
    #[ensures(true)]
    pub fn bare(word_like: WordLike) -> Self {
        Self::from_indicators(WithIndicators::bare(word_like))
    }

    #[requires(is_bahe_modifier_word(&bahe))]
    #[expensive_requires({
        let mut order = SourceAttributionOrder::new();
        order.observe(bahe.span(), bahe.dialect_origin());
        word_like.visit_source_attributions(&mut |span, origin| order.observe(span, origin));
        order.conflict().is_none()
    })]
    #[ensures(true)]
    pub fn emphasized(bahe: Word, word_like: WordLike) -> Self {
        Self::from_indicators(WithIndicators::emphasized(bahe, word_like))
    }

    #[requires(is_bahe_modifier_word(&bahe))]
    #[expensive_requires({
        let mut order = SourceAttributionOrder::new();
        order.observe(bahe.span(), bahe.dialect_origin());
        self.as_indicators()
            .visit_source_attributions(&mut |span, origin| order.observe(span, origin));
        order.conflict().is_none()
    })]
    #[ensures(true)]
    pub fn with_prepended_bahe(&self, bahe: Word) -> Self {
        Self::from_indicators(self.as_indicators().with_prepended_bahe(bahe))
    }

    #[requires(crate::is_indicator_word(&indicator))]
    #[requires(nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
    #[expensive_requires(indicated_has_ordered_source_attribution(&base, &[], &indicator, &[], nai.as_ref()))]
    #[ensures(true)]
    pub fn with_indicator(base: Token, indicator: Word, nai: Option<Word>) -> Self {
        Self::with_indicator_with_modifiers(base, Vec::new(), indicator, Vec::new(), nai)
    }

    #[requires(indicator_bahe.iter().all(is_bahe_modifier_word))]
    #[requires(crate::is_indicator_word(&indicator))]
    #[requires(nai_bahe.iter().all(is_bahe_modifier_word))]
    #[requires(nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
    #[expensive_requires(indicated_has_ordered_source_attribution(&base, &indicator_bahe, &indicator, &nai_bahe, nai.as_ref()))]
    #[ensures(true)]
    pub fn with_indicator_with_modifiers(
        base: Token,
        indicator_bahe: Vec<Word>,
        indicator: Word,
        nai_bahe: Vec<Word>,
        nai: Option<Word>,
    ) -> Self {
        let indicators = new!(WithIndicators::WithIndicator {
            base: Arc::clone(base.as_data()),
            indicator_bahe,
            indicator,
            nai_bahe,
            nai,
        });
        new!(Token(Arc::new(indicators)))
    }

    /// Visit the derived JSON representation without recursive serializer calls.
    #[requires(true)]
    #[ensures(true)]
    pub fn visit_json_payload<V>(&self, visitor: &mut V) -> Option<V::Handle>
    where
        V: jbotci_tree::RecoveryItemJsonVisitor<Word = WordLike>,
    {
        let mut layers = vec![self.as_indicators()];
        while let WithIndicatorsData::WithIndicator { base, .. } =
            layers.last().expect("one indicator layer").as_data()
        {
            layers.push(base);
        }
        let mut value = match layers.last().expect("one indicator layer").as_data() {
            WithIndicatorsData::Plain(word) => {
                let payload = visitor.word(word)?;
                visitor.object(vec![("Plain".to_owned(), payload)])
            }
            WithIndicatorsData::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            } => {
                let bahe = visitor.serialize(bahe)?;
                let extra_bahe = Self::visit_json_words(extra_bahe, visitor)?;
                let word_like = visitor.word(word_like)?;
                let payload = visitor.object(vec![
                    ("bahe".to_owned(), bahe),
                    ("extra_bahe".to_owned(), extra_bahe),
                    ("word_like".to_owned(), word_like),
                ]);
                visitor.object(vec![("Emphasized".to_owned(), payload)])
            }
            WithIndicatorsData::WithIndicator { .. } => {
                unreachable!("indicator chains end in plain or emphasized words")
            }
        };
        for layer in layers.into_iter().rev().skip(1) {
            let WithIndicatorsData::WithIndicator {
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
                ..
            } = layer.as_data()
            else {
                unreachable!("only indicator layers were collected")
            };
            let indicator_bahe = Self::visit_json_words(indicator_bahe, visitor)?;
            let indicator = visitor.serialize(indicator)?;
            let nai_bahe = Self::visit_json_words(nai_bahe, visitor)?;
            let nai = match nai {
                Some(nai) => visitor.serialize(nai)?,
                None => visitor.serialize(&())?,
            };
            let payload = visitor.object(vec![
                ("base".to_owned(), value),
                ("indicator_bahe".to_owned(), indicator_bahe),
                ("indicator".to_owned(), indicator),
                ("nai_bahe".to_owned(), nai_bahe),
                ("nai".to_owned(), nai),
            ]);
            value = visitor.object(vec![("WithIndicator".to_owned(), payload)]);
        }
        Some(value)
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_json_words<V: jbotci_tree::RecoveryItemJsonVisitor>(
        words: &[Word],
        visitor: &mut V,
    ) -> Option<V::Handle> {
        let mut items = Vec::with_capacity(words.len());
        for word in words {
            items.push(visitor.serialize(word)?);
        }
        Some(visitor.array(items))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn as_indicators(&self) -> &WithIndicators<WordLike> {
        self.as_data().as_ref()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn ptr_eq(left: &Self, right: &Self) -> bool {
        Arc::ptr_eq(left.as_data(), right.as_data())
    }

    /// Return the stable identity of this token's shared backing allocation.
    ///
    /// Source ranges are attribution rather than identity: one dialect source
    /// word can expand into several distinct tokens with the same range. Token
    /// clones retain this identity through their shared `Arc`, so parser-local
    /// caches can distinguish expansion siblings without retaining extra data.
    #[requires(true)]
    #[ensures(Arc::ptr_eq(&ret.0, self.as_data()))]
    pub(crate) fn identity(&self) -> TokenIdentity {
        TokenIdentity(Arc::clone(self.as_data()))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn core_word(&self) -> &WordLike {
        self.as_indicators().core_word()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn quote_marker_cmavo(&self) -> Option<Cmavo> {
        self.as_indicators().quote_marker_cmavo()
    }

    #[requires(true)]
    #[ensures(ret == (self.cmavo() == Some(cmavo)))]
    pub fn is_cmavo(&self, cmavo: Cmavo) -> bool {
        self.cmavo() == Some(cmavo)
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|actual| cmavo.contains(&actual)))]
    pub fn is_one_of_cmavo(&self, cmavo: &[Cmavo]) -> bool {
        self.cmavo().is_some_and(|actual| cmavo.contains(&actual))
    }

    #[requires(true)]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo)))]
    pub fn is_selmaho(&self, selmaho: Selmaho) -> bool {
        self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo))
    }

    #[requires(!selmaho.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo))))]
    pub fn is_one_of_selmaho(&self, selmaho: &[Selmaho]) -> bool {
        self.cmavo()
            .is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo)))
    }

    #[requires(true)]
    #[ensures(ret == (self.quote_marker_cmavo() == Some(cmavo)))]
    pub fn is_quote_marker_cmavo(&self, cmavo: Cmavo) -> bool {
        self.quote_marker_cmavo() == Some(cmavo)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn cmavo(&self) -> Option<Cmavo> {
        self.as_indicators().cmavo()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source_spans(&self) -> Vec<&jbotci_source::SourceSpan> {
        self.as_indicators().source_spans()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source_spans_into<'a>(&'a self, out: &mut Vec<&'a jbotci_source::SourceSpan>) {
        self.as_indicators().source_spans_into(out);
    }
}

impl fmt::Debug for Token {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_indicators().fmt(formatter)
    }
}

#[::bityzba::contract_trait]
impl PrettyDebug for Token {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        self.as_indicators().fmt_pretty(out)
    }
}

impl fmt::Display for Token {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_indicators().fmt(formatter)
    }
}

impl AsRef<WithIndicators<WordLike>> for Token {
    #[requires(true)]
    #[ensures(true)]
    fn as_ref(&self) -> &WithIndicators<WordLike> {
        self.as_indicators()
    }
}

impl WithIndicators<WordLike> {
    #[requires(true)]
    #[ensures(true)]
    pub fn core_word(&self) -> &WordLike {
        match self.as_data() {
            data!(WithIndicators::Plain(word_like))
            | data!(WithIndicators::Emphasized { word_like, .. }) => word_like,
            data!(WithIndicators::WithIndicator { base, .. }) => base.core_word(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn quote_marker_cmavo(&self) -> Option<Cmavo> {
        self.core_word().quote_marker_cmavo()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn cmavo(&self) -> Option<Cmavo> {
        self.core_word().cmavo()
    }

    #[requires(true)]
    #[ensures(ret == (self.cmavo() == Some(cmavo)))]
    pub fn is_cmavo(&self, cmavo: Cmavo) -> bool {
        self.cmavo() == Some(cmavo)
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|actual| cmavo.contains(&actual)))]
    pub fn is_one_of_cmavo(&self, cmavo: &[Cmavo]) -> bool {
        self.cmavo().is_some_and(|actual| cmavo.contains(&actual))
    }

    #[requires(true)]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo)))]
    pub fn is_selmaho(&self, selmaho: Selmaho) -> bool {
        self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo))
    }

    #[requires(!selmaho.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo))))]
    pub fn is_one_of_selmaho(&self, selmaho: &[Selmaho]) -> bool {
        self.cmavo()
            .is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo)))
    }

    #[requires(true)]
    #[ensures(ret == (self.quote_marker_cmavo() == Some(cmavo)))]
    pub fn is_quote_marker_cmavo(&self, cmavo: Cmavo) -> bool {
        self.quote_marker_cmavo() == Some(cmavo)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source_spans(&self) -> Vec<&jbotci_source::SourceSpan> {
        let mut spans = Vec::new();
        self.source_spans_into(&mut spans);
        spans
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source_spans_into<'a>(&'a self, out: &mut Vec<&'a SourceSpan>) {
        self.visit_source_attributions(&mut |span, _| out.push(span));
    }

    /// The byte range of the whole token. Indicators and a final nai
    /// belong to the token, so the range runs past the core word.
    #[requires(true)]
    #[ensures(ret.is_some())]
    #[expensive_ensures(ret.as_ref().is_some_and(|range| {
        let mut contains_every_span = true;
        let mut span_reaches_start = false;
        let mut span_reaches_end = false;
        self.visit_source_attributions(&mut |span, _| {
            contains_every_span &= range.start <= span.byte_start && span.byte_end <= range.end;
            span_reaches_start |= span.byte_start == range.start;
            span_reaches_end |= span.byte_end == range.end;
        });
        contains_every_span && span_reaches_start && span_reaches_end
    }))]
    pub fn byte_range(&self) -> Option<std::ops::Range<usize>> {
        let mut byte_start = usize::MAX;
        let mut byte_end = 0;
        let mut saw_span = false;
        self.visit_source_attributions(&mut |span, _| {
            saw_span = true;
            byte_start = byte_start.min(span.byte_start);
            byte_end = byte_end.max(span.byte_end);
        });
        saw_span.then_some(byte_start..byte_end)
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_ordered_source_attribution(&self) -> bool {
        let mut order = SourceAttributionOrder::new();
        self.visit_source_attributions(&mut |span, origin| order.observe(span, origin));
        order.conflict().is_none()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn visit_source_attributions<'a>(
        &'a self,
        visitor: &mut impl FnMut(&'a SourceSpan, Option<&'a SourceSpan>),
    ) {
        match self.as_data() {
            data!(WithIndicators::Plain(word_like)) => word_like.visit_source_attributions(visitor),
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                visitor(bahe.span(), bahe.dialect_origin());
                for bahe in extra_bahe {
                    visitor(bahe.span(), bahe.dialect_origin());
                }
                word_like.visit_source_attributions(visitor);
            }
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => {
                base.visit_source_attributions(visitor);
                for bahe in indicator_bahe {
                    visitor(bahe.span(), bahe.dialect_origin());
                }
                visitor(indicator.span(), indicator.dialect_origin());
                for bahe in nai_bahe {
                    visitor(bahe.span(), bahe.dialect_origin());
                }
                if let Some(nai) = nai {
                    visitor(nai.span(), nai.dialect_origin());
                }
            }
        }
    }
}

impl<F> WithFreeModifiers<Token, F> {
    #[requires(true)]
    #[ensures(true)]
    pub fn core_word(&self) -> &WordLike {
        self.value.core_word()
    }

    #[requires(true)]
    #[ensures(ret == self.value.quote_marker_cmavo())]
    pub fn quote_marker_cmavo(&self) -> Option<Cmavo> {
        self.value.quote_marker_cmavo()
    }

    #[requires(true)]
    #[ensures(ret == self.value.cmavo())]
    pub fn cmavo(&self) -> Option<Cmavo> {
        self.value.cmavo()
    }

    #[requires(true)]
    #[ensures(ret == self.value.is_cmavo(cmavo))]
    pub fn is_cmavo(&self, cmavo: Cmavo) -> bool {
        self.value.is_cmavo(cmavo)
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(ret == self.value.is_one_of_cmavo(cmavo))]
    pub fn is_one_of_cmavo(&self, cmavo: &[Cmavo]) -> bool {
        self.value.is_one_of_cmavo(cmavo)
    }

    #[requires(true)]
    #[ensures(ret == self.value.is_selmaho(selmaho))]
    pub fn is_selmaho(&self, selmaho: Selmaho) -> bool {
        self.value.is_selmaho(selmaho)
    }

    #[requires(!selmaho.is_empty())]
    #[ensures(ret == self.value.is_one_of_selmaho(selmaho))]
    pub fn is_one_of_selmaho(&self, selmaho: &[Selmaho]) -> bool {
        self.value.is_one_of_selmaho(selmaho)
    }

    #[requires(true)]
    #[ensures(ret == self.value.is_quote_marker_cmavo(cmavo))]
    pub fn is_quote_marker_cmavo(&self, cmavo: Cmavo) -> bool {
        self.value.is_quote_marker_cmavo(cmavo)
    }
}

impl<T: fmt::Display> fmt::Display for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_data() {
            data!(WithIndicators::Plain(word_like)) => write!(f, "{word_like}"),
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                write!(f, "{bahe}")?;
                for bahe in extra_bahe {
                    write!(f, "-{bahe}")?;
                }
                write!(f, "-{word_like}")
            }
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => {
                write!(f, "{base}")?;
                for bahe in indicator_bahe {
                    write!(f, "-{bahe}")?;
                }
                write!(f, "-{indicator}")?;
                if let Some(nai) = nai {
                    for bahe in nai_bahe {
                        write!(f, "-{bahe}")?;
                    }
                    write!(f, "-{nai}")?;
                }
                Ok(())
            }
        }
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|cmavo| crate::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS.iter().any(|terminator| Some(terminator.field) == field.declared_name() && terminator.cmavo == cmavo)))]
#[ensures(ret.is_some() == crate::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS.iter().any(|terminator| Some(terminator.field) == field.declared_name()))]
pub fn elidable_terminator_for_field(field: FieldRef) -> Option<Cmavo> {
    let name = field.declared_name()?;
    crate::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS
        .iter()
        .find(|terminator| terminator.field == name)
        .map(|terminator| terminator.cmavo)
}
