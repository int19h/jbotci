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
use bityzba::{contract_trait, data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_morphology::{Cmavo, Selmaho, Word, WordLike, WordLikeData};
use jbotci_tree::FieldRef;
use serde::ser::{SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};
use vec1::Vec1;

#[invariant(::MissingRequiredField => span.is_empty() && !expected.is_empty())]
#[expensive_invariant(::SkippedTokens => syntax_recovery_tokens_have_ordered_source_attribution(tokens))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyntaxRecoveryItem {
    /// Tokens skipped while recovering, in parser-stream order.
    ///
    /// Adjacent tokens may attribute their plain core words to exactly the
    /// same source span because a dialect expansion maps every replacement
    /// back to its one source word. BAhE and indicator spans remain distinct
    /// attribution around that shared core. No other overlap is admitted.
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

impl Serialize for SyntaxRecoveryItemData {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        jbotci_tree::with_tree_stack(|| match self {
            Self::SkippedTokens {
                error_index,
                tokens,
            } => {
                let mut state = serializer.serialize_struct("SyntaxRecoveryItem", 3)?;
                state.serialize_field("kind", "skipped-tokens")?;
                state.serialize_field("error_index", error_index)?;
                state.serialize_field("tokens", tokens)?;
                state.end()
            }
            Self::MissingRequiredField {
                error_index,
                span,
                expected,
            } => {
                let mut state = serializer.serialize_struct("SyntaxRecoveryItem", 4)?;
                state.serialize_field("kind", "missing-required-field")?;
                state.serialize_field("error_index", error_index)?;
                state.serialize_field("span", span)?;
                state.serialize_field("expected", expected)?;
                state.end()
            }
        })
    }
}

impl Serialize for SyntaxRecoveryItem {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_data().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SyntaxRecoveryItemData {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Deserialize directly via MapAccess instead of `#[serde(tag = "kind")]`
        // so deep `Token` payloads inside `SkippedTokens` do not buffer through
        // `serde::__private::de::Content` without stack growth.
        const FIELDS: &[&str] = &["kind", "error_index", "tokens", "span", "expected"];

        #[invariant(true)]
        struct SyntaxRecoveryItemVisitor;

        impl<'de> serde::de::Visitor<'de> for SyntaxRecoveryItemVisitor {
            type Value = SyntaxRecoveryItemData;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a tagged SyntaxRecoveryItem object")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut kind: Option<String> = None;
                let mut error_index: Option<usize> = None;
                let mut tokens: Option<Vec1<Token>> = None;
                let mut span: Option<Arc<jbotci_source::SourceSpan>> = None;
                let mut expected: Option<String> = None;

                while let Some(field) =
                    map.next_key_seed(jbotci_tree::FieldIndexSeed { names: FIELDS })?
                {
                    match field {
                        Some(0) => {
                            if kind.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind = Some(map.next_value()?);
                        }
                        Some(1) => {
                            if error_index.is_some() {
                                return Err(serde::de::Error::duplicate_field("error_index"));
                            }
                            error_index = Some(map.next_value()?);
                        }
                        Some(2) => {
                            if tokens.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokens"));
                            }
                            tokens = Some(map.next_value()?);
                        }
                        Some(3) => {
                            if span.is_some() {
                                return Err(serde::de::Error::duplicate_field("span"));
                            }
                            span = Some(map.next_value()?);
                        }
                        Some(4) => {
                            if expected.is_some() {
                                return Err(serde::de::Error::duplicate_field("expected"));
                            }
                            expected = Some(map.next_value()?);
                        }
                        _ => {
                            let _ = map.next_value::<jbotci_tree::GuardedIgnoredAny>()?;
                        }
                    }
                }

                let kind = kind.ok_or_else(|| serde::de::Error::missing_field("kind"))?;
                match kind.as_str() {
                    "skipped-tokens" => Ok(SyntaxRecoveryItemData::SkippedTokens {
                        error_index: error_index
                            .ok_or_else(|| serde::de::Error::missing_field("error_index"))?,
                        tokens: tokens.ok_or_else(|| serde::de::Error::missing_field("tokens"))?,
                    }),
                    "missing-required-field" => Ok(SyntaxRecoveryItemData::MissingRequiredField {
                        error_index: error_index
                            .ok_or_else(|| serde::de::Error::missing_field("error_index"))?,
                        span: span.ok_or_else(|| serde::de::Error::missing_field("span"))?,
                        expected: expected
                            .ok_or_else(|| serde::de::Error::missing_field("expected"))?,
                    }),
                    other => Err(serde::de::Error::unknown_variant(
                        other,
                        &["skipped-tokens", "missing-required-field"],
                    )),
                }
            }
        }

        jbotci_tree::with_tree_stack(|| deserializer.deserialize_map(SyntaxRecoveryItemVisitor))
    }
}

impl<'de> Deserialize<'de> for SyntaxRecoveryItem {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = SyntaxRecoveryItemData::deserialize(deserializer)?;
        Self::try_from_data(data).map_err(serde::de::Error::custom)
    }
}

#[contract_trait]
impl jbotci_tree::RecoveryItemState for SyntaxRecoveryItem {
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

/// Incremental checker for parser-stream source attribution.
///
/// Spans within one token must never overlap. Across token boundaries, the
/// only admitted overlap is the exact [`SourceSpan`] of both tokens' plain
/// core words, which is how dialect expansion siblings retain attribution to
/// their shared source word. Modifier spans may surround that shared core but
/// may not overlap anything in the adjacent token.
#[invariant(*ordered || previous_token.is_some(), "only a non-empty stream can become invalid")]
#[expensive_invariant(!*ordered || previous_token.as_ref().is_none_or(|token| {
    token
        .source_spans()
        .windows(2)
        .all(|pair| pair[0].byte_end <= pair[1].byte_start)
}))]
#[derive(Debug)]
pub(crate) struct TokenSourceAttributionOrder<'tokens> {
    previous_token: Option<&'tokens Token>,
    ordered: bool,
}

impl<'tokens> TokenSourceAttributionOrder<'tokens> {
    #[requires(true)]
    #[ensures(ret.previous_token.is_none() && ret.ordered)]
    pub(crate) fn new() -> Self {
        new!(TokenSourceAttributionOrder {
            previous_token: None,
            ordered: true,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn observe_token(&mut self, token: &'tokens Token) {
        if !self.ordered {
            return;
        }
        let previous_token = self.previous_token;

        let spans = token.source_spans();
        if spans
            .windows(2)
            .any(|pair| pair[1].byte_start < pair[0].byte_end)
        {
            *self = new!(TokenSourceAttributionOrder {
                previous_token: Some(token),
                ordered: false,
            });
            return;
        }

        if let Some(previous_token) = previous_token {
            let previous_core_span = previous_token.core_word().bare_word().map(Word::span);
            let current_core_span = token.core_word().bare_word().map(Word::span);
            let shared_core_span = previous_core_span
                .filter(|previous_core_span| current_core_span == Some(*previous_core_span));

            for previous_span in previous_token.source_spans() {
                for current_span in &spans {
                    if current_span.byte_start < previous_span.byte_end
                        && shared_core_span.is_none_or(|shared_core_span| {
                            previous_span != shared_core_span || *current_span != shared_core_span
                        })
                    {
                        *self = new!(TokenSourceAttributionOrder {
                            previous_token: Some(token),
                            ordered: false,
                        });
                        return;
                    }
                }
            }
        }

        *self = new!(TokenSourceAttributionOrder {
            previous_token: Some(token),
            ordered: true,
        });
    }

    #[requires(true)]
    #[ensures(ret == self.ordered)]
    pub(crate) fn is_ordered(&self) -> bool {
        self.ordered
    }
}

#[cfg(test)]
mod source_attribution_tests {
    use jbotci_morphology::{Phonemes, WordKind};
    use jbotci_source::{SourceId, SourceSpan};

    use super::*;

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
        let tokens = Vec1::try_from_vec(vec![
            token_with_span("lo", None, 2, 4),
            token_with_span("su'u", None, 2, 4),
            token_with_span("do", None, 5, 7),
        ])
        .expect("non-empty tokens");

        assert!(syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_adjacent_core_attribution_with_bahe_and_ui_is_ordered() {
        let lo = Token::emphasized(
            word_with_span("ba'e", None, 0, 4),
            WordLike::bare(word_with_span("lo", None, 5, 7)),
        );
        let suhu = Token::with_indicator(
            token_with_span("su'u", None, 5, 7),
            word_with_span("ui", None, 8, 10),
            None,
        );
        let tokens = Vec1::try_from_vec(vec![lo, suhu, token_with_span("do", None, 11, 13)])
            .expect("non-empty tokens");

        assert!(syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_core_does_not_mask_overlapping_modifier_attribution() {
        let lo = Token::with_indicator(
            token_with_span("lo", None, 2, 4),
            word_with_span("ui", None, 5, 7),
            None,
        );
        let tokens = Vec1::try_from_vec(vec![lo, token_with_span("su'u", None, 2, 4)])
            .expect("non-empty tokens");

        assert!(!syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nonidentical_overlapping_attribution_is_rejected() {
        let tokens = Vec1::try_from_vec(vec![
            token_with_span("lo", None, 2, 5),
            token_with_span("do", None, 4, 6),
        ])
        .expect("non-empty tokens");

        assert!(!syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn matching_offsets_from_different_sources_are_rejected() {
        let tokens = Vec1::try_from_vec(vec![
            token_with_span("lo", Some("left"), 2, 4),
            token_with_span("do", Some("right"), 2, 4),
        ])
        .expect("non-empty tokens");

        assert!(!syntax_recovery_tokens_have_ordered_source_attribution(
            &tokens
        ));
    }
}

#[invariant(true)]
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

impl<T: Clone, F: Clone> Clone for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        jbotci_tree::with_tree_stack(|| Self {
            value: self.value.clone(),
            free_modifiers: self.free_modifiers.clone(),
        })
    }
}

impl<T: PartialEq, F: PartialEq> PartialEq for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        jbotci_tree::with_tree_stack(|| {
            self.value == other.value && self.free_modifiers == other.free_modifiers
        })
    }
}

impl<T: Eq, F: Eq> Eq for WithFreeModifiers<T, F> {}

impl<T: fmt::Debug, F: fmt::Debug> fmt::Debug for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        jbotci_tree::with_tree_stack(|| {
            formatter
                .debug_struct("WithFreeModifiers")
                .field("value", &self.value)
                .field("free_modifiers", &self.free_modifiers)
                .finish()
        })
    }
}

impl<T: Serialize, F: Serialize> Serialize for WithFreeModifiers<T, F> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        jbotci_tree::with_tree_stack(|| {
            if self.free_modifiers.is_empty() {
                return self.value.serialize(serializer);
            }
            let mut seq = serializer.serialize_seq(Some(1 + self.free_modifiers.len()))?;
            seq.serialize_element(&self.value)?;
            for free_modifier in &self.free_modifiers {
                seq.serialize_element(free_modifier)?;
            }
            seq.end()
        })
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

impl<T: Serialize> Serialize for WithIndicatorsData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::SerializeStructVariant;
        jbotci_tree::with_tree_stack(|| match self {
            Self::Plain(word_like) => {
                serializer.serialize_newtype_variant("WithIndicatorsData", 0, "Plain", word_like)
            }
            Self::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            } => {
                let mut state = serializer.serialize_struct_variant(
                    "WithIndicatorsData",
                    1,
                    "Emphasized",
                    3,
                )?;
                state.serialize_field("bahe", bahe)?;
                state.serialize_field("extra_bahe", extra_bahe)?;
                state.serialize_field("word_like", word_like)?;
                state.end()
            }
            Self::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            } => {
                let mut state = serializer.serialize_struct_variant(
                    "WithIndicatorsData",
                    2,
                    "WithIndicator",
                    5,
                )?;
                state.serialize_field("base", base)?;
                state.serialize_field("indicator_bahe", indicator_bahe)?;
                state.serialize_field("indicator", indicator)?;
                state.serialize_field("nai_bahe", nai_bahe)?;
                state.serialize_field("nai", nai)?;
                state.end()
            }
        })
    }
}

impl<T: Serialize> Serialize for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.as_data().serialize(serializer)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for WithIndicatorsData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const VARIANTS: &[&str] = &["Plain", "Emphasized", "WithIndicator"];
        const EMPHASIZED_FIELDS: &[&str] = &["bahe", "extra_bahe", "word_like"];
        const WITH_INDICATOR_FIELDS: &[&str] =
            &["base", "indicator_bahe", "indicator", "nai_bahe", "nai"];

        #[invariant(true)]
        struct EmphasizedVisitor<T>(std::marker::PhantomData<fn() -> WithIndicatorsData<T>>);

        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for EmphasizedVisitor<T> {
            type Value = WithIndicatorsData<T>;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("struct variant WithIndicatorsData::Emphasized")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let bahe = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(0, &self))?;
                let extra_bahe = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(1, &self))?;
                let word_like = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(2, &self))?;
                Ok(WithIndicatorsData::Emphasized {
                    bahe,
                    extra_bahe,
                    word_like,
                })
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut bahe = None;
                let mut extra_bahe = None;
                let mut word_like = None;
                while let Some(field) = map.next_key_seed(jbotci_tree::FieldIndexSeed {
                    names: EMPHASIZED_FIELDS,
                })? {
                    match field {
                        Some(0) => {
                            if bahe.is_some() {
                                return Err(serde::de::Error::duplicate_field("bahe"));
                            }
                            bahe = Some(map.next_value()?);
                        }
                        Some(1) => {
                            if extra_bahe.is_some() {
                                return Err(serde::de::Error::duplicate_field("extra_bahe"));
                            }
                            extra_bahe = Some(map.next_value()?);
                        }
                        Some(2) => {
                            if word_like.is_some() {
                                return Err(serde::de::Error::duplicate_field("word_like"));
                            }
                            word_like = Some(map.next_value()?);
                        }
                        _ => {
                            let _ = map.next_value::<jbotci_tree::GuardedIgnoredAny>()?;
                        }
                    }
                }
                Ok(WithIndicatorsData::Emphasized {
                    bahe: bahe.ok_or_else(|| serde::de::Error::missing_field("bahe"))?,
                    extra_bahe: extra_bahe
                        .ok_or_else(|| serde::de::Error::missing_field("extra_bahe"))?,
                    word_like: word_like
                        .ok_or_else(|| serde::de::Error::missing_field("word_like"))?,
                })
            }
        }

        #[invariant(true)]
        struct WithIndicatorVisitor<T>(std::marker::PhantomData<fn() -> WithIndicatorsData<T>>);

        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for WithIndicatorVisitor<T> {
            type Value = WithIndicatorsData<T>;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("struct variant WithIndicatorsData::WithIndicator")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let base = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(0, &self))?;
                let indicator_bahe = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(1, &self))?;
                let indicator = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(2, &self))?;
                let nai_bahe = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(3, &self))?;
                let nai = seq
                    .next_element()?
                    .ok_or_else(|| serde::de::Error::invalid_length(4, &self))?;
                Ok(WithIndicatorsData::WithIndicator {
                    base,
                    indicator_bahe,
                    indicator,
                    nai_bahe,
                    nai,
                })
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut base = None;
                let mut indicator_bahe = None;
                let mut indicator = None;
                let mut nai_bahe = None;
                let mut nai = None;
                while let Some(field) = map.next_key_seed(jbotci_tree::FieldIndexSeed {
                    names: WITH_INDICATOR_FIELDS,
                })? {
                    match field {
                        Some(0) => {
                            if base.is_some() {
                                return Err(serde::de::Error::duplicate_field("base"));
                            }
                            base = Some(map.next_value()?);
                        }
                        Some(1) => {
                            if indicator_bahe.is_some() {
                                return Err(serde::de::Error::duplicate_field("indicator_bahe"));
                            }
                            indicator_bahe = Some(map.next_value()?);
                        }
                        Some(2) => {
                            if indicator.is_some() {
                                return Err(serde::de::Error::duplicate_field("indicator"));
                            }
                            indicator = Some(map.next_value()?);
                        }
                        Some(3) => {
                            if nai_bahe.is_some() {
                                return Err(serde::de::Error::duplicate_field("nai_bahe"));
                            }
                            nai_bahe = Some(map.next_value()?);
                        }
                        Some(4) => {
                            if nai.is_some() {
                                return Err(serde::de::Error::duplicate_field("nai"));
                            }
                            nai = Some(map.next_value()?);
                        }
                        _ => {
                            let _ = map.next_value::<jbotci_tree::GuardedIgnoredAny>()?;
                        }
                    }
                }
                Ok(WithIndicatorsData::WithIndicator {
                    base: base.ok_or_else(|| serde::de::Error::missing_field("base"))?,
                    indicator_bahe: indicator_bahe
                        .ok_or_else(|| serde::de::Error::missing_field("indicator_bahe"))?,
                    indicator: indicator
                        .ok_or_else(|| serde::de::Error::missing_field("indicator"))?,
                    nai_bahe: nai_bahe
                        .ok_or_else(|| serde::de::Error::missing_field("nai_bahe"))?,
                    nai: nai.ok_or_else(|| serde::de::Error::missing_field("nai"))?,
                })
            }
        }

        #[invariant(true)]
        struct WithIndicatorsDataVisitor<T>(
            std::marker::PhantomData<fn() -> WithIndicatorsData<T>>,
        );

        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for WithIndicatorsDataVisitor<T> {
            type Value = WithIndicatorsData<T>;

            #[requires(true)]
            #[ensures(true)]
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("enum WithIndicatorsData")
            }

            #[requires(true)]
            #[ensures(true)]
            fn visit_enum<A: serde::de::EnumAccess<'de>>(
                self,
                data: A,
            ) -> Result<Self::Value, A::Error> {
                let (variant_index, variant) =
                    data.variant_seed(jbotci_tree::VariantIndexSeed { names: VARIANTS })?;
                match variant_index {
                    0 => Ok(WithIndicatorsData::Plain(
                        serde::de::VariantAccess::newtype_variant(variant)?,
                    )),
                    1 => serde::de::VariantAccess::struct_variant(
                        variant,
                        EMPHASIZED_FIELDS,
                        EmphasizedVisitor(std::marker::PhantomData),
                    ),
                    2 => serde::de::VariantAccess::struct_variant(
                        variant,
                        WITH_INDICATOR_FIELDS,
                        WithIndicatorVisitor(std::marker::PhantomData),
                    ),
                    _ => unreachable!(),
                }
            }
        }

        jbotci_tree::with_tree_stack(|| {
            deserializer.deserialize_enum(
                "WithIndicatorsData",
                VARIANTS,
                WithIndicatorsDataVisitor(std::marker::PhantomData),
            )
        })
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let data = WithIndicatorsData::<T>::deserialize(deserializer)?;
        Self::try_from_data(data).map_err(serde::de::Error::custom)
    }
}

impl<T> Drop for WithIndicatorsData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let Self::WithIndicator { base, .. } = self else {
            return;
        };
        while let Some(inner) = Arc::get_mut(base) {
            let Self::WithIndicator {
                base: next_base,
                indicator_bahe,
                nai_bahe,
                nai,
                ..
            } = &mut inner.0
            else {
                break;
            };
            drop(std::mem::take(indicator_bahe));
            drop(std::mem::take(nai_bahe));
            drop(nai.take());
            // Clone `next_base` before replacing `*base` so its refcount is at
            // least 2 when the old `inner` drops: the nested `drop` sees
            // `Arc::get_mut(next_base) == None` and returns in O(1) stack, then
            // `inner`'s drop glue brings `next_base` back down to refcount 1.
            let next = Arc::clone(next_base);
            *base = next;
        }
    }
}

impl<T: Clone> Clone for WithIndicatorsData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        jbotci_tree::with_tree_stack(|| match self {
            Self::Plain(word_like) => Self::Plain(word_like.clone()),
            Self::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            } => Self::Emphasized {
                bahe: bahe.clone(),
                extra_bahe: extra_bahe.clone(),
                word_like: word_like.clone(),
            },
            Self::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            } => Self::WithIndicator {
                base: Arc::clone(base),
                indicator_bahe: indicator_bahe.clone(),
                indicator: indicator.clone(),
                nai_bahe: nai_bahe.clone(),
                nai: nai.clone(),
            },
        })
    }
}

impl<T: Clone> Clone for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: PartialEq> PartialEq for WithIndicatorsData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        let mut left = self;
        let mut right = other;
        loop {
            match (left, right) {
                (Self::Plain(lw), Self::Plain(rw)) => {
                    return jbotci_tree::with_tree_stack(|| lw == rw);
                }
                (
                    Self::Emphasized {
                        bahe: lb,
                        extra_bahe: le,
                        word_like: lw,
                    },
                    Self::Emphasized {
                        bahe: rb,
                        extra_bahe: re,
                        word_like: rw,
                    },
                ) => {
                    return lb == rb && le == re && jbotci_tree::with_tree_stack(|| lw == rw);
                }
                (
                    Self::WithIndicator {
                        base: lbase,
                        indicator_bahe: lib,
                        indicator: li,
                        nai_bahe: lnb,
                        nai: ln,
                    },
                    Self::WithIndicator {
                        base: rbase,
                        indicator_bahe: rib,
                        indicator: ri,
                        nai_bahe: rnb,
                        nai: rn,
                    },
                ) => {
                    if lib != rib || li != ri || lnb != rnb || ln != rn {
                        return false;
                    }
                    left = lbase.as_data();
                    right = rbase.as_data();
                }
                _ => return false,
            }
        }
    }
}

impl<T: Eq> Eq for WithIndicatorsData<T> {}

impl<T: PartialEq> PartialEq for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        self.as_data() == other.as_data()
    }
}

impl<T: Eq> Eq for WithIndicators<T> {}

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

impl<T: fmt::Debug> fmt::Debug for WithIndicatorsData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        jbotci_tree::with_tree_stack(|| match self {
            Self::Plain(word_like) => formatter.debug_tuple("Plain").field(word_like).finish(),
            Self::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            } => formatter
                .debug_struct("Emphasized")
                .field("bahe", bahe)
                .field("extra_bahe", extra_bahe)
                .field("word_like", word_like)
                .finish(),
            Self::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            } => formatter
                .debug_struct("WithIndicator")
                .field("base", base)
                .field("indicator_bahe", indicator_bahe)
                .field("indicator", indicator)
                .field("nai_bahe", nai_bahe)
                .field("nai", nai)
                .finish(),
        })
    }
}

impl<T: fmt::Debug> fmt::Debug for WithIndicators<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_data().fmt(formatter)
    }
}

impl<T: Clone> WithIndicators<T> {
    #[requires(is_bahe_modifier_word(&bahe))]
    #[ensures(true)]
    pub fn with_prepended_bahe(&self, bahe: Word) -> Self {
        self.with_prepended_bahes(vec![bahe])
    }

    #[requires(!bahes.is_empty())]
    #[requires(bahes.iter().all(is_bahe_modifier_word))]
    #[ensures(true)]
    pub(crate) fn with_prepended_bahes(&self, bahes: Vec<Word>) -> Self {
        let mut layers: Vec<(&[Word], &Word, &[Word], Option<&Word>)> = Vec::new();
        let mut current = self;
        let mut rebuilt = loop {
            match current.as_data() {
                data!(WithIndicators::WithIndicator {
                    base,
                    indicator_bahe,
                    indicator,
                    nai_bahe,
                    nai,
                }) => {
                    layers.push((indicator_bahe, indicator, nai_bahe, nai.as_ref()));
                    current = base;
                }
                data!(WithIndicators::Plain(word_like)) => {
                    let mut iter = bahes.into_iter();
                    let first = iter.next().expect("non-empty bahes");
                    let extra: Vec<Word> = iter.collect();
                    break Self::emphasized_with_extra_bahe(first, extra, word_like.clone());
                }
                data!(WithIndicators::Emphasized {
                    bahe: first_bahe,
                    extra_bahe,
                    word_like,
                }) => {
                    let mut iter = bahes.into_iter();
                    let first = iter.next().expect("non-empty bahes");
                    let mut new_extra = Vec::with_capacity(iter.len() + 1 + extra_bahe.len());
                    new_extra.extend(iter);
                    new_extra.push(first_bahe.clone());
                    new_extra.extend(extra_bahe.iter().cloned());
                    break Self::emphasized_with_extra_bahe(first, new_extra, word_like.clone());
                }
            }
        };
        for (indicator_bahe, indicator, nai_bahe, nai) in layers.into_iter().rev() {
            rebuilt = new!(WithIndicators::WithIndicator {
                base: Arc::new(rebuilt),
                indicator_bahe: indicator_bahe.to_vec(),
                indicator: indicator.clone(),
                nai_bahe: nai_bahe.to_vec(),
                nai: nai.cloned(),
            });
        }
        rebuilt
    }
}

#[requires(true)]
#[ensures(ret == word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe]))]
fn is_bahe_modifier_word(word: &Word) -> bool {
    word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe])
}

#[invariant(
    match self.as_indicators().as_data() {
        data!(WithIndicators::Plain(word_like))
        | data!(WithIndicators::Emphasized { word_like, .. }) => match word_like.as_data() {
            data!(WordLike::PlainWord(word)) => word.span().char_len() > 0,
            data!(WordLike::QuotedWord { word, .. })
            | data!(WordLike::SelmahoQuotedWord { word, .. })
            | data!(WordLike::DelimitedNonLojbanQuote { zoi: word, .. })
            | data!(WordLike::QuotedWords { lohu: word, .. })
            | data!(WordLike::ReplacementQuote { lehai: word, .. })
            | data!(WordLike::DelimitedWordQuote { marker: word, .. })
            | data!(WordLike::LerfuWord { bu: word, .. })
            | data!(WordLike::ZeiCompound { right: word, .. }) => word.span().char_len() > 0,
        },
        data!(WithIndicators::WithIndicator { indicator, .. }) => indicator.span().char_len() > 0,
    },
    "syntax tokens must cover source bytes"
)]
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

impl Token {
    #[requires(true)]
    #[ensures(true)]
    pub fn from_indicators(indicators: WithIndicators<WordLike>) -> Self {
        new!(Token(Arc::new(indicators)))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn bare(word_like: WordLike) -> Self {
        Self::from_indicators(WithIndicators::bare(word_like))
    }

    #[requires(is_bahe_modifier_word(&bahe))]
    #[ensures(true)]
    pub fn emphasized(bahe: Word, word_like: WordLike) -> Self {
        Self::from_indicators(WithIndicators::emphasized(bahe, word_like))
    }

    #[requires(is_bahe_modifier_word(&bahe))]
    #[ensures(true)]
    pub fn with_prepended_bahe(&self, bahe: Word) -> Self {
        Self::from_indicators(self.as_indicators().with_prepended_bahe(bahe))
    }

    #[requires(!bahes.is_empty())]
    #[requires(bahes.iter().all(is_bahe_modifier_word))]
    #[ensures(true)]
    pub(crate) fn with_prepended_bahes(&self, bahes: Vec<Word>) -> Self {
        Self::from_indicators(self.as_indicators().with_prepended_bahes(bahes))
    }

    #[requires(crate::is_indicator_word(&indicator))]
    #[requires(nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
    #[ensures(true)]
    pub fn with_indicator(base: Token, indicator: Word, nai: Option<Word>) -> Self {
        Self::with_indicator_with_modifiers(base, Vec::new(), indicator, Vec::new(), nai)
    }

    #[requires(indicator_bahe.iter().all(is_bahe_modifier_word))]
    #[requires(crate::is_indicator_word(&indicator))]
    #[requires(nai_bahe.iter().all(is_bahe_modifier_word))]
    #[requires(nai.as_ref().is_none_or(|nai| nai.is_cmavo(Cmavo::Nai)))]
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
        let mut current = self;
        while let data!(WithIndicators::WithIndicator { base, .. }) = current.as_data() {
            current = base;
        }
        match current.as_data() {
            data!(WithIndicators::Plain(word_like))
            | data!(WithIndicators::Emphasized { word_like, .. }) => word_like,
            data!(WithIndicators::WithIndicator { .. }) => {
                unreachable!("indicator chain terminates at a plain or emphasized word")
            }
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
    pub fn source_spans_into<'a>(&'a self, out: &mut Vec<&'a jbotci_source::SourceSpan>) {
        let mut layers: Vec<(&'a [Word], &'a Word, &'a [Word], Option<&'a Word>)> = Vec::new();
        let mut current = self;
        loop {
            match current.as_data() {
                data!(WithIndicators::WithIndicator {
                    base,
                    indicator_bahe,
                    indicator,
                    nai_bahe,
                    nai,
                }) => {
                    layers.push((indicator_bahe, indicator, nai_bahe, nai.as_ref()));
                    current = base;
                }
                data!(WithIndicators::Plain(word_like)) => {
                    word_like.source_spans_into(out);
                    break;
                }
                data!(WithIndicators::Emphasized {
                    bahe,
                    extra_bahe,
                    word_like,
                }) => {
                    out.push(bahe.span());
                    for bahe in extra_bahe {
                        out.push(bahe.span());
                    }
                    word_like.source_spans_into(out);
                    break;
                }
            }
        }
        for (indicator_bahe, indicator, nai_bahe, nai) in layers.into_iter().rev() {
            for bahe in indicator_bahe {
                out.push(bahe.span());
            }
            out.push(indicator.span());
            for bahe in nai_bahe {
                out.push(bahe.span());
            }
            if let Some(nai) = nai {
                out.push(nai.span());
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
        let mut layers: Vec<(&[Word], &Word, &[Word], Option<&Word>)> = Vec::new();
        let mut current = self;
        loop {
            match current.as_data() {
                data!(WithIndicators::WithIndicator {
                    base,
                    indicator_bahe,
                    indicator,
                    nai_bahe,
                    nai,
                }) => {
                    layers.push((indicator_bahe, indicator, nai_bahe, nai.as_ref()));
                    current = base;
                }
                data!(WithIndicators::Plain(word_like)) => {
                    jbotci_tree::with_tree_stack(|| write!(f, "{word_like}"))?;
                    break;
                }
                data!(WithIndicators::Emphasized {
                    bahe,
                    extra_bahe,
                    word_like,
                }) => {
                    write!(f, "{bahe}")?;
                    for bahe in extra_bahe {
                        write!(f, "-{bahe}")?;
                    }
                    jbotci_tree::with_tree_stack(|| write!(f, "-{word_like}"))?;
                    break;
                }
            }
        }
        for (indicator_bahe, indicator, nai_bahe, nai) in layers.into_iter().rev() {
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
        }
        Ok(())
    }
}

#[requires(true)]
#[ensures(true)]
pub fn elidable_terminator_for_absent_field_ref(field: FieldRef) -> Option<Cmavo> {
    let name = field.name?;
    crate::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS
        .iter()
        .find(|terminator| terminator.field == name)
        .map(|terminator| terminator.cmavo)
}
