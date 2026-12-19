//! Contextual combining-form recognition shared by readers and builders.

use super::*;
#[allow(unused_imports)]
use bityzba::{ensures, expensive_invariant};
use jbotci_interrupt::CancellationToken;
use std::collections::HashMap;

mod session;
pub use session::{RafsiRecognitionSession, RafsiSpellingSession};

mod search;
pub use search::*;
mod reader;
pub use reader::*;
mod candidate;
pub use candidate::*;
mod name;
pub use name::*;
mod plan;
pub use plan::*;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RafsiUse {
    Initial,
    StressedBeforeShortFinal,
    FinalCore,
    NameNonFinal,
    NameFinal,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtendedRafsiKind {
    BrivlaHead,
    FuhivlaOnset,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RafsiStressEvidence {
    UnstressedRule,
    StressedRule,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BondingHyphen {
    None,
    Y,
    YApostrophe,
    ApostropheY,
    ApostropheYApostrophe,
    R,
    N,
}

/// The most letters that a bonding hyphen has. `'y'` is the longest.
pub(crate) const MAX_HYPHEN_LETTERS: usize = 3;

impl BondingHyphen {
    /// The letters of the hyphen. All of them are ASCII, so the byte length
    /// is the letter count.
    #[requires(true)]
    #[ensures(ret.is_ascii() && ret.len() <= MAX_HYPHEN_LETTERS)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Y => "y",
            Self::YApostrophe => "y'",
            Self::ApostropheY => "'y",
            Self::ApostropheYApostrophe => "'y'",
            Self::R => "r",
            Self::N => "n",
        }
    }

    #[requires(true)]
    #[ensures(ret.is_some_and(|hyphen| hyphen.as_str() == text) || ret.is_none())]
    pub fn from_text(text: &str) -> Option<Self> {
        match text {
            "" => Some(Self::None),
            "y" => Some(Self::Y),
            "y'" => Some(Self::YApostrophe),
            "'y" => Some(Self::ApostropheY),
            "'y'" => Some(Self::ApostropheYApostrophe),
            "r" => Some(Self::R),
            "n" => Some(Self::N),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn is_y_family(self) -> bool {
        matches!(
            self,
            Self::Y | Self::YApostrophe | Self::ApostropheY | Self::ApostropheYApostrophe
        )
    }
}

#[invariant(::Extended => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RafsiFormKind {
    Cvc,
    Ccv,
    DiphthongCvv,
    ApostropheCvv,
    Long,
    Extended { kind: ExtendedRafsiKind },
    FinalGismu,
    FinalFuhivla,
    NameFuhivlaStem,
}

/// Positions refer to one immutable spelling, including its real suffix.
#[invariant(*start < *body_end && *body_end <= *hyphen_end && *hyphen_end <= phonemes.len())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RafsiContext<'a> {
    pub phonemes: &'a [char],
    pub start: usize,
    pub body_end: usize,
    pub hyphen_end: usize,
    pub usage: RafsiUse,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RafsiOnset {
    Consonant,
    Glide,
    Nucleus,
    Unrecognized,
}

/// Production evidence belongs to one output domain and position.
#[invariant(::BrivlaNonFinal => true)]
#[invariant(::NameNonFinal => true)]
#[invariant(::NameFinal => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RafsiProof<'a> {
    BrivlaNonFinal { stress: RafsiStressEvidence },
    BrivlaFinal,
    NameNonFinal { boundary: NameBoundaryProof<'a> },
    NameFinal { kind: NameFinalKind },
}

/// This evidence belongs only to the borrowed spelling and its full suffix.
#[invariant(context.hyphen_end - context.body_end == hyphen.as_str().len())]
#[invariant(matches!((context.usage, proof),
    (RafsiUse::Initial | RafsiUse::StressedBeforeShortFinal, RafsiProof::BrivlaNonFinal { .. })
    | (RafsiUse::FinalCore, RafsiProof::BrivlaFinal)
    | (RafsiUse::NameNonFinal, RafsiProof::NameNonFinal { .. })
    | (RafsiUse::NameFinal, RafsiProof::NameFinal { .. })))]
#[expensive_invariant(context.phonemes[context.body_end..context.hyphen_end].iter().copied().eq(hyphen.as_str().chars()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecognizedRafsi<'a> {
    context: RafsiContext<'a>,
    kind: RafsiFormKind,
    proof: RafsiProof<'a>,
    hyphen: BondingHyphen,
}

impl RecognizedRafsi<'_> {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn body(&self) -> &[char] {
        &self.context.phonemes[self.context.start..self.context.body_end]
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn name_boundary(&self) -> Option<&NameBoundaryProof<'_>> {
        match &self.proof {
            RafsiProof::NameNonFinal { boundary } => Some(boundary),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn kind(&self) -> RafsiFormKind {
        self.kind
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn stress(&self) -> Option<RafsiStressEvidence> {
        match &self.proof {
            RafsiProof::BrivlaNonFinal { stress } => Some(*stress),
            RafsiProof::NameNonFinal { boundary } => Some(boundary.stress),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn proof(&self) -> &RafsiProof<'_> {
        &self.proof
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn hyphen(&self) -> BondingHyphen {
        self.hyphen
    }
}

#[requires(index <= chars.len())]
#[ensures(true)]
pub fn rafsi_onset(chars: &[char], index: usize) -> RafsiOnset {
    rafsi_onset_with(chars, index, |index| starts_with_nucleus(chars, index))
}

#[requires(index <= nuclei.chars.len())]
#[ensures(true)]
fn indexed_rafsi_onset(nuclei: NucleusLookahead<'_>, index: usize) -> RafsiOnset {
    rafsi_onset_with(nuclei.chars, index, |index| nuclei.starts(index))
}

#[requires(index <= chars.len())]
#[ensures(true)]
fn rafsi_onset_with(
    chars: &[char],
    index: usize,
    starts_nucleus: impl Fn(usize) -> bool,
) -> RafsiOnset {
    if chars.get(index).is_some_and(|value| is_consonant(*value)) {
        RafsiOnset::Consonant
    } else if chars.get(index).is_some_and(|&value| can_be_glide(value))
        && starts_nucleus(index + 1)
    {
        RafsiOnset::Glide
    } else if starts_nucleus(index) {
        RafsiOnset::Nucleus
    } else {
        RafsiOnset::Unrecognized
    }
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|hyphen| index + hyphen.as_str().len() <= nuclei.chars.len()))]
fn recognize_indexed_bonding_hyphen_at(
    nuclei: NucleusLookahead<'_>,
    index: usize,
) -> Option<BondingHyphen> {
    let chars = nuclei.chars;
    if let Some(end) = hy_rafsi_hyphen_end(nuclei, index) {
        if !recognize_y_at(nuclei, index + 1, chars.len()) {
            return None;
        }
        return Some(if end == index + 3 {
            BondingHyphen::ApostropheYApostrophe
        } else {
            BondingHyphen::ApostropheY
        });
    }
    if let Some(end) = rafsi_hyphen_end(nuclei, index) {
        if !recognize_y_at(nuclei, index, chars.len()) {
            return None;
        }
        return Some(if end == index + 2 {
            BondingHyphen::YApostrophe
        } else {
            BondingHyphen::Y
        });
    }
    if r_hyphen_end(chars, index).is_some() {
        return Some(BondingHyphen::R);
    }
    if n_hyphen_end(chars, index).is_some() {
        return Some(BondingHyphen::N);
    }
    None
}

/// BPFK `y` excludes a following non-y nucleus in the actual continuation.
#[requires(index < lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn recognize_y_at(nuclei: NucleusLookahead<'_>, index: usize, lookahead_end: usize) -> bool {
    let nuclei = nuclei.slice(0, lookahead_end);
    is_y(nuclei.chars[index])
        && !nuclei
            .next(index + 1)
            .is_some_and(|next| !is_y(nuclei.chars[next]) && nuclei.starts(next))
}

#[requires(start < body_end && body_end <= hyphen_end && hyphen_end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
pub(super) fn recognize_brivla_rafsi_at(
    start: usize,
    body_end: usize,
    hyphen_end: usize,
    lookahead_end: usize,
    stress: RafsiStressEvidence,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let nuclei = cache.nuclei();
    if body_end + 1 >= lookahead_end || !recognize_y_at(nuclei, body_end + 1, lookahead_end) {
        return false;
    }
    match stress {
        RafsiStressEvidence::UnstressedRule => {
            hy_rafsi_hyphen_end(nuclei, body_end)
                .is_some_and(|end| end == hyphen_end || hyphen_end == body_end + 2)
                && heads::two_syllables(cache, start, lookahead_end)
                && cache.ranges().y_count(start, body_end) == 0
                && heads::accepts(
                    cache,
                    start,
                    body_end,
                    lookahead_end,
                    heads::HeadKind::Brivla,
                    heads::HeadTailKind::ExactEnd,
                )
        }
        RafsiStressEvidence::StressedRule => {
            hyphen_end == body_end + 2
                && stressed_brivla_rafsi_slice_with_cache(start, hyphen_end, lookahead_end, cache)
        }
    }
}

#[requires(start < body_end && body_end <= hyphen_end && hyphen_end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
pub(super) fn recognize_fuhivla_rafsi_at(
    start: usize,
    body_end: usize,
    hyphen_end: usize,
    lookahead_end: usize,
    stress: RafsiStressEvidence,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let nuclei = cache.nuclei();
    if body_end >= lookahead_end || !recognize_y_at(nuclei, body_end, lookahead_end) {
        return false;
    }
    match stress {
        RafsiStressEvidence::UnstressedRule => {
            rafsi_hyphen_end(nuclei, body_end)
                .is_some_and(|end| end == hyphen_end || hyphen_end == body_end + 1)
                && fuhivla_rafsi_base_slice_with_cache(start, body_end, lookahead_end, cache)
        }
        RafsiStressEvidence::StressedRule => {
            hyphen_end == body_end + 1
                && stressed_fuhivla_rafsi_slice_with_cache(start, hyphen_end, lookahead_end, cache)
        }
    }
}

#[requires(std::ptr::eq(session.phonemes(), context.phonemes))]
#[ensures(true)]
fn recognize_extended_rafsi_at<'a>(
    context: &RafsiContext<'a>,
    kind: ExtendedRafsiKind,
    session: &RafsiRecognitionSession<'a, '_>,
) -> Result<Option<RecognizedRafsi<'a>>, crate::MorphologyError> {
    let cache = session.cache();
    let cancellation = session.cancellation;
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let nuclei = cache.nuclei();
    if context.usage == RafsiUse::StressedBeforeShortFinal
        && !is_unaccented_short_final_rafsi_slice(
            nuclei,
            context.hyphen_end,
            context.phonemes.len(),
        )
    {
        return Ok(None);
    }
    let variants: &[RafsiStressEvidence] = match context.usage {
        RafsiUse::Initial => &[RafsiStressEvidence::UnstressedRule],
        RafsiUse::StressedBeforeShortFinal => &[RafsiStressEvidence::StressedRule],
        RafsiUse::NameNonFinal => &[
            RafsiStressEvidence::UnstressedRule,
            RafsiStressEvidence::StressedRule,
        ],
        RafsiUse::FinalCore | RafsiUse::NameFinal => &[],
    };
    for &stress in variants {
        let matched = match kind {
            ExtendedRafsiKind::BrivlaHead => recognize_brivla_rafsi_at(
                context.start,
                context.body_end,
                context.hyphen_end,
                context.phonemes.len(),
                stress,
                cache,
            ),
            ExtendedRafsiKind::FuhivlaOnset => recognize_fuhivla_rafsi_at(
                context.start,
                context.body_end,
                context.hyphen_end,
                context.phonemes.len(),
                stress,
                cache,
            ),
        };
        if cancellation.is_cancelled() {
            return Err(crate::MorphologyError::Interrupted);
        }
        if matched {
            let hyphen = recognize_indexed_bonding_hyphen_at(nuclei, context.body_end)
                .expect("an extended production includes its hyphen");
            if context.body_end + hyphen.as_str().len() != context.hyphen_end {
                continue;
            }
            return Ok(Some(new!(RecognizedRafsi {
                context: context.clone(),
                kind: RafsiFormKind::Extended { kind },
                proof: RafsiProof::BrivlaNonFinal { stress },
                hyphen,
            })));
        }
    }
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    Ok(None)
}

/// Shape recognition does not assign a word boundary or a dictionary source.
#[requires(true)]
#[ensures(true)]
pub fn ordinary_rafsi_form(text: &str) -> Option<RafsiFormKind> {
    use crate::ShortRafsiShape;
    if ShortRafsiShape::Cvc.matches_form(text) {
        Some(RafsiFormKind::Cvc)
    } else if ShortRafsiShape::Ccv.matches_form(text) {
        Some(RafsiFormKind::Ccv)
    } else if ShortRafsiShape::Cvv.matches_form(text) {
        Some(if text.contains('\'') {
            RafsiFormKind::ApostropheCvv
        } else {
            RafsiFormKind::DiphthongCvv
        })
    } else {
        let chars = text.chars().collect::<Vec<_>>();
        if long_rafsi_ends(NucleusIndex::new(&chars).read(), 0).contains(&chars.len()) {
            Some(RafsiFormKind::Long)
        } else if is_gismu_slice(&chars, 0, chars.len()) {
            Some(RafsiFormKind::FinalGismu)
        } else {
            None
        }
    }
}

/// Why one form does not take one role in one context.
#[invariant(::Body { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RafsiFailure {
    /// The letters do not have the shape of the role. For a final
    /// borrowing, `borrowing` names the first borrowing test that failed.
    /// Other roles have no finer test, so they leave it `None`.
    Body {
        borrowing: Option<BorrowingShapeFailure>,
    },
    Hyphen,
    ExtendedLookahead,
    StressContext,
    FinalContext,
}

impl RafsiFailure {
    /// A body failure with no finer borrowing test.
    pub const BODY: Self = Self::Body { borrowing: None };
}

#[requires(std::ptr::eq(session.phonemes(), context.phonemes))]
#[ensures(true)]
fn recognize_piece<'a>(
    context: &RafsiContext<'a>,
    kind: RafsiFormKind,
    session: &RafsiRecognitionSession<'a, '_>,
) -> Result<Result<RecognizedRafsi<'a>, RafsiFailure>, crate::MorphologyError> {
    let cache = session.cache();
    let cancellation = session.cancellation;
    if context.usage == RafsiUse::NameNonFinal {
        let nuclei = cache.nuclei();
        let Some(form) =
            NameNonFinalKind::from_form_kind(kind, context.start, context.body_end, nuclei)
        else {
            return Ok(Err(RafsiFailure::BODY));
        };
        return Ok(recognize_name_boundary(context, form, session)?.ok_or(RafsiFailure::BODY));
    }
    if let RafsiFormKind::Extended { kind } = kind {
        return Ok(recognize_extended_rafsi_at(context, kind, session)?.ok_or(RafsiFailure::BODY));
    }
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let chars = context.phonemes;
    let nuclei = cache.nuclei();
    let start = context.start;
    let body_end = context.body_end;
    let end = context.hyphen_end;
    let hyphen = if body_end == end {
        BondingHyphen::None
    } else if let Some(hyphen) = recognize_indexed_bonding_hyphen_at(nuclei, body_end)
        && body_end + hyphen.as_str().len() == end
    {
        hyphen
    } else {
        return Ok(Err(RafsiFailure::Hyphen));
    };
    let mut borrowing = None;
    let body_matches = match kind {
        RafsiFormKind::Cvc => cvc_rafsi_end(nuclei, start) == Some(body_end),
        RafsiFormKind::Ccv => ccv_rafsi_end(nuclei, start) == Some(body_end),
        RafsiFormKind::DiphthongCvv => {
            body_end == start + 3 && cvv_rafsi_base_ends(nuclei, start).contains(&body_end)
        }
        RafsiFormKind::ApostropheCvv => {
            body_end == start + 4 && cvv_rafsi_base_ends(nuclei, start).contains(&body_end)
        }
        RafsiFormKind::Long => long_rafsi_ends(nuclei, start).contains(&body_end),
        RafsiFormKind::FinalGismu => is_gismu_slice(chars, start, body_end),
        RafsiFormKind::FinalFuhivla => {
            // A cancelled test gives no verdict. The poll below reports the
            // interruption before any failure is published.
            match borrowing_shape_failure_with_cache(start, body_end, cache) {
                Some(Ok(())) => true,
                Some(Err(failure)) => {
                    borrowing = Some(failure);
                    false
                }
                None => false,
            }
        }
        // The supported name-final form is offered by the source-form
        // predicate. It is not a BPFK final borrowing production.
        RafsiFormKind::NameFuhivlaStem => {
            context.usage == RafsiUse::NameFinal
                && chars.get(body_end - 1).is_some_and(|c| is_consonant(*c))
        }
        RafsiFormKind::Extended { .. } => {
            unreachable!("extended forms use the shared production recognizers")
        }
    };
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    if !body_matches {
        return Ok(Err(RafsiFailure::Body { borrowing }));
    }
    let stress = if matches!(context.usage, RafsiUse::FinalCore | RafsiUse::NameFinal) {
        if end != chars.len() || hyphen != BondingHyphen::None {
            return Ok(Err(RafsiFailure::FinalContext));
        }
        if context.usage == RafsiUse::NameFinal
            && !matches!(
                kind,
                RafsiFormKind::Cvc | RafsiFormKind::Long | RafsiFormKind::NameFuhivlaStem
            )
        {
            return Ok(Err(RafsiFailure::FinalContext));
        }
        if context.usage == RafsiUse::FinalCore
            && !matches!(
                kind,
                RafsiFormKind::FinalGismu | RafsiFormKind::FinalFuhivla
            )
            && !is_unaccented_short_final_rafsi_slice(nuclei, start, end)
            && !is_cvv_final_rafsi_slice(nuclei, start, end)
        {
            return Ok(Err(RafsiFailure::FinalContext));
        }
        RafsiStressEvidence::UnstressedRule
    } else {
        let uses_y = matches!(hyphen, BondingHyphen::Y | BondingHyphen::YApostrophe);
        let structural = if uses_y {
            matches!(kind, RafsiFormKind::Cvc | RafsiFormKind::Long)
                && y_rafsi_slice(nuclei, start, end)
        } else {
            matches!(
                hyphen,
                BondingHyphen::None | BondingHyphen::R | BondingHyphen::N
            ) && y_less_rafsi_ends(nuclei, start).contains(&end)
                && (hyphen == BondingHyphen::None
                    || matches!(
                        kind,
                        RafsiFormKind::DiphthongCvv | RafsiFormKind::ApostropheCvv
                    ))
        };
        if !structural {
            return Ok(Err(RafsiFailure::Hyphen));
        }
        if !uses_y
            && (context.usage != RafsiUse::StressedBeforeShortFinal)
            && (any_extended_rafsi_starts_until_with_cache(start, chars.len(), cache)
                || any_extended_rafsi_starts_until_with_cache(end, chars.len(), cache))
        {
            if cancellation.is_cancelled() {
                return Err(crate::MorphologyError::Interrupted);
            }
            return Ok(Err(RafsiFailure::ExtendedLookahead));
        }
        let unstressed = if uses_y {
            y_rafsi_vowel_is_unstressed_in_context(start, end, chars.len(), cache)
        } else {
            y_less_rafsi_is_unstressed_in_context(start, end, chars.len(), cache)
        };
        match context.usage {
            RafsiUse::Initial if !unstressed => return Ok(Err(RafsiFailure::StressContext)),
            RafsiUse::StressedBeforeShortFinal
                if unstressed
                    || !is_unaccented_short_final_rafsi_slice(nuclei, end, chars.len())
                    || hyphen == BondingHyphen::YApostrophe =>
            {
                return Ok(Err(RafsiFailure::StressContext));
            }
            _ => {}
        }
        if unstressed {
            RafsiStressEvidence::UnstressedRule
        } else {
            RafsiStressEvidence::StressedRule
        }
    };
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let proof = match context.usage {
        RafsiUse::FinalCore => RafsiProof::BrivlaFinal,
        RafsiUse::NameFinal => RafsiProof::NameFinal {
            kind: match kind {
                RafsiFormKind::Cvc => NameFinalKind::Ordinary,
                RafsiFormKind::Long => NameFinalKind::GismuStem {
                    shape: if initial_pair_chars(chars[start], chars[start + 1]) {
                        NameLongShape::Ccvc
                    } else {
                        NameLongShape::Cvcc
                    },
                },
                RafsiFormKind::NameFuhivlaStem => NameFinalKind::BorrowingStem,
                _ => unreachable!("name-final roles were checked above"),
            },
        },
        _ => RafsiProof::BrivlaNonFinal { stress },
    };
    Ok(Ok(new!(RecognizedRafsi {
        context: context.clone(),
        kind,
        proof,
        hyphen,
    })))
}

/// A joint that the left form cannot make. Each variant is a local block:
/// another form of the left piece may join.
#[invariant(::LeftProduction { failure } => !matches!(failure, RafsiFailure::StressContext | RafsiFailure::FinalContext))]
#[invariant(::NameHyphen { required, actual } => required != actual)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JointBlockReason {
    /// The left form fails its own production with its actual hyphen.
    LeftProduction { failure: RafsiFailure },
    /// The name joint needs the `required` hyphen, and the left form is
    /// spelled with the `actual` one.
    NameHyphen {
        required: BondingHyphen,
        actual: BondingHyphen,
    },
    /// No ordinary ending can separate the left form from the extended
    /// form or borrowing on its right.
    ExtendedSeparation,
    /// The two consonants that meet at the joint are a forbidden pair.
    ConsonantPair,
}

/// A joint whose result depends on more than the left form.
#[invariant(::RightProduction { .. } => true)]
#[invariant(::StressOrFinalCore { failure } => matches!(failure, RafsiFailure::StressContext | RafsiFailure::FinalContext))]
#[invariant(::Prescription { prescribed, actual } => prescribed != actual)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JointContextFailure {
    /// The right form fails its own production in this spelling.
    RightProduction { failure: RafsiFailure },
    /// The left form fails the stress or final-core rule of its position.
    StressOrFinalCore { failure: RafsiFailure },
    /// The written hyphen is `prescribed`, and the joint needs `actual`.
    Prescription {
        prescribed: BondingHyphen,
        actual: BondingHyphen,
    },
}

#[invariant(left.context.hyphen_end == right.context.start)]
#[expensive_invariant(std::ptr::eq(left.context.phonemes, right.context.phonemes))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JointEvidence<'a> {
    left: RecognizedRafsi<'a>,
    right: RecognizedRafsi<'a>,
}

#[invariant(::Joined => *hyphen == evidence.left.hyphen)]
#[invariant(::Blocked => true)]
#[invariant(::ContextFailure => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JointDecision<'a> {
    Joined {
        hyphen: BondingHyphen,
        evidence: JointEvidence<'a>,
    },
    Blocked {
        reason: JointBlockReason,
    },
    ContextFailure {
        reason: JointContextFailure,
    },
}

#[cfg(test)]
#[requires(left.hyphen_end == right.start)]
#[requires(std::ptr::eq(left.phonemes, right.phonemes))]
#[requires(matches!(left.usage, RafsiUse::Initial | RafsiUse::StressedBeforeShortFinal | RafsiUse::NameNonFinal))]
#[ensures(true)]
fn join_rafsi_in_context<'a>(
    left: &RafsiContext<'a>,
    left_kind: RafsiFormKind,
    right: &RafsiContext<'a>,
    right_kind: RafsiFormKind,
    cancellation: &CancellationToken,
) -> Result<JointDecision<'a>, crate::MorphologyError> {
    RafsiRecognitionSession::new(left.phonemes, cancellation).join_rafsi_in_context(
        left,
        left_kind,
        right,
        right_kind,
        NameHyphenConstraint::Generated,
        NameJointConvention::Construction,
    )
}

#[requires(left.hyphen_end == right.start)]
#[requires(left.usage != RafsiUse::NameNonFinal)]
#[ensures(true)]
fn join_brivla_pieces<'a>(
    session: &RafsiRecognitionSession<'a, '_>,
    left: &RafsiContext<'a>,
    left_kind: RafsiFormKind,
    right: &RafsiContext<'a>,
    right_kind: RafsiFormKind,
) -> Result<JointDecision<'a>, crate::MorphologyError> {
    let right_evidence = match session.recognize(right, right_kind)? {
        Ok(evidence) => evidence,
        Err(failure) => {
            return Ok(new!(JointDecision::ContextFailure {
                reason: new!(JointContextFailure::RightProduction { failure })
            }));
        }
    };
    let left_evidence = match session.recognize(left, left_kind)? {
        Ok(evidence) => evidence,
        Err(failure @ (RafsiFailure::StressContext | RafsiFailure::FinalContext)) => {
            return Ok(new!(JointDecision::ContextFailure {
                reason: new!(JointContextFailure::StressOrFinalCore { failure })
            }));
        }
        Err(failure) => {
            return Ok(new!(JointDecision::Blocked {
                reason: new!(JointBlockReason::LeftProduction { failure })
            }));
        }
    };
    let hyphen = left_evidence.hyphen;
    // BPFK initial-rafsi ends its y-less arm with !extended-rafsi.
    // See gencmu grammars/lojban/bpfk/morphology.md, sourced from
    // ilmentufa camxes.peg (778ea138f7). The name matrix in name.rs
    // also applies the separation to the project's final borrowing stem.
    if matches!(
        right_kind,
        RafsiFormKind::Extended { .. }
            | RafsiFormKind::FinalFuhivla
            | RafsiFormKind::NameFuhivlaStem
    ) && !hyphen.is_y_family()
    {
        return Ok(new!(JointDecision::Blocked {
            reason: new!(JointBlockReason::ExtendedSeparation)
        }));
    }
    if hyphen == BondingHyphen::None {
        let a = left.phonemes[left.body_end - 1];
        let b = right.phonemes[right.start];
        if is_consonant(a)
            && is_consonant(b)
            && (consonant_pair_class(a, b) == Some(ConsonantPairClass::Forbidden)
                || (a == 'n'
                    && matches!(
                        right.phonemes.get(right.start..right.start + 2),
                        Some(['t', 's' | 'c'] | ['d', 'z' | 'j'])
                    )))
        {
            return Ok(new!(JointDecision::Blocked {
                reason: new!(JointBlockReason::ConsonantPair)
            }));
        }
    }
    Ok(new!(JointDecision::Joined {
        hyphen,
        evidence: new!(JointEvidence {
            left: left_evidence,
            right: right_evidence
        }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "morphology_work_test_hook")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_rafsi_lookahead_has_linear_nucleus_work() {
        use crate::segment::nucleus::{FORWARD_WORK, NUCLEUS_WORK};

        let cancellation = CancellationToken::never();
        for repeats in [128, 256, 512] {
            // The final o leaves an even vowel count after every y.
            let chars = "yuoo"
                .repeat(repeats)
                .chars()
                .chain(['o'])
                .collect::<Vec<_>>();
            FORWARD_WORK.set(0);
            NUCLEUS_WORK.set(0);
            let session = RafsiRecognitionSession::new(&chars, &cancellation);
            for index in (0..repeats * 4).step_by(4) {
                let lookahead = session.nuclei();
                assert_eq!(
                    recognize_indexed_bonding_hyphen_at(lookahead, index),
                    Some(BondingHyphen::Y),
                );
                assert_eq!(indexed_rafsi_onset(lookahead, index + 1), RafsiOnset::Glide);
            }
            let work = NUCLEUS_WORK.get();
            assert!(
                (chars.len()..=2 * chars.len()).contains(&work),
                "{repeats}: {work}"
            );
            assert_eq!(FORWARD_WORK.get(), 0);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_y_joint_requires_its_actual_link_before_a_nucleus() {
        for (word, body_end, hyphen_end, kind) in [
            (
                "spageti'yonji",
                7,
                9,
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
            ),
            (
                "abniienyonji",
                7,
                8,
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
            ),
            ("selyonji", 3, 4, RafsiFormKind::Cvc),
        ] {
            let chars = word.chars().collect::<Vec<_>>();
            let left = new!(RafsiContext {
                phonemes: chars.as_slice(),
                start: 0,
                body_end,
                hyphen_end,
                usage: RafsiUse::Initial
            });
            let right = new!(RafsiContext {
                phonemes: chars.as_slice(),
                start: hyphen_end,
                body_end: chars.len(),
                hyphen_end: chars.len(),
                usage: RafsiUse::FinalCore
            });
            let decision = join_rafsi_in_context(
                &left,
                kind,
                &right,
                RafsiFormKind::FinalFuhivla,
                &CancellationToken::never(),
            )
            .unwrap();
            assert!(
                matches!(decision.as_data(), data!(JointDecision::Blocked { .. })),
                "{word}: {decision:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn joint_diagnosis_keeps_the_real_suffix_and_nonfinal_roles() {
        let chars = "lefmybajrybanybauonji".chars().collect::<Vec<_>>();
        let left = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 5,
            body_end: 9,
            hyphen_end: 10,
            usage: RafsiUse::Initial,
        });
        let right = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 10,
            body_end: 13,
            hyphen_end: 14,
            usage: RafsiUse::Initial,
        });
        let decision = join_rafsi_in_context(
            &left,
            RafsiFormKind::Long,
            &right,
            RafsiFormKind::Cvc,
            &CancellationToken::never(),
        )
        .unwrap();
        assert!(matches!(
            decision.as_data(),
            data!(JointDecision::Joined { .. })
        ));

        let chars = "bacybauklama'ybajra".chars().collect::<Vec<_>>();
        let left = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 4,
            body_end: 7,
            hyphen_end: 7,
            usage: RafsiUse::Initial,
        });
        let right = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 7,
            body_end: 12,
            hyphen_end: 14,
            usage: RafsiUse::Initial,
        });
        let decision = join_rafsi_in_context(
            &left,
            RafsiFormKind::DiphthongCvv,
            &right,
            RafsiFormKind::Extended {
                kind: ExtendedRafsiKind::BrivlaHead,
            },
            &CancellationToken::never(),
        )
        .unwrap();
        assert!(matches!(
            decision.as_data(),
            data!(JointDecision::Blocked { .. })
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_joint_does_not_require_a_brivla_short_final() {
        let chars = "spageti'yklam".chars().collect::<Vec<_>>();
        let left = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 0,
            body_end: 7,
            hyphen_end: 9,
            usage: RafsiUse::NameNonFinal,
        });
        let right = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 9,
            body_end: 13,
            hyphen_end: 13,
            usage: RafsiUse::NameFinal,
        });
        let decision = join_rafsi_in_context(
            &left,
            RafsiFormKind::Extended {
                kind: ExtendedRafsiKind::BrivlaHead,
            },
            &right,
            RafsiFormKind::Long,
            &CancellationToken::never(),
        )
        .unwrap();
        assert!(matches!(
            decision.as_data(),
            data!(JointDecision::Joined { .. })
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn extended_roles_use_the_actual_name_suffix() {
        for (word, start, body_end, hyphen_end, kind, stress) in [
            (
                "spageti'yklam",
                0,
                7,
                9,
                ExtendedRafsiKind::BrivlaHead,
                RafsiStressEvidence::StressedRule,
            ),
            (
                "spageti'ybajr",
                0,
                7,
                9,
                ExtendedRafsiKind::BrivlaHead,
                RafsiStressEvidence::UnstressedRule,
            ),
            (
                "selyspageti'yklam",
                4,
                11,
                13,
                ExtendedRafsiKind::BrivlaHead,
                RafsiStressEvidence::StressedRule,
            ),
            (
                "dutyku'arkyklam",
                4,
                10,
                11,
                ExtendedRafsiKind::FuhivlaOnset,
                RafsiStressEvidence::StressedRule,
            ),
            (
                "dutyku'arkybajr",
                4,
                10,
                11,
                ExtendedRafsiKind::FuhivlaOnset,
                RafsiStressEvidence::UnstressedRule,
            ),
            (
                "selyvelski'y'eskus",
                4,
                10,
                13,
                ExtendedRafsiKind::BrivlaHead,
                RafsiStressEvidence::UnstressedRule,
            ),
        ] {
            let chars = word.chars().collect::<Vec<_>>();
            let context = new!(RafsiContext {
                phonemes: chars.as_slice(),
                start,
                body_end,
                hyphen_end,
                usage: RafsiUse::NameNonFinal,
            });
            let token = CancellationToken::never();
            let session = RafsiRecognitionSession::new(&chars, &token);
            let recognized = session
                .recognize(&context, RafsiFormKind::Extended { kind })
                .unwrap()
                .unwrap_or_else(|error| panic!("{word}: {error:?}"));
            assert_eq!(recognized.stress(), Some(stress), "{word}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn extended_roles_keep_contextual_grammar_distinct_from_generation_policy() {
        for (word, body_end, hyphen_end, kind, accepted) in [
            ("gu'e'y'onji", 4, 7, ExtendedRafsiKind::BrivlaHead, true),
            ("gu'e'yspageti", 4, 6, ExtendedRafsiKind::BrivlaHead, false),
            ("spageiybroda", 6, 7, ExtendedRafsiKind::FuhivlaOnset, true),
            ("spagei'ybroda", 6, 8, ExtendedRafsiKind::BrivlaHead, true),
            ("kla'yspageti", 3, 5, ExtendedRafsiKind::BrivlaHead, false),
        ] {
            let chars = word.chars().collect::<Vec<_>>();
            let context = new!(RafsiContext {
                phonemes: chars.as_slice(),
                start: 0,
                body_end,
                hyphen_end,
                usage: RafsiUse::Initial,
            });
            assert_eq!(
                RafsiRecognitionSession::new(&chars, &CancellationToken::never())
                    .recognize(&context, RafsiFormKind::Extended { kind })
                    .unwrap()
                    .is_ok(),
                accepted,
                "{word}"
            );
        }
    }
}
