//! Typed evidence for a build that found no word.
//!
//! The search records why it refused each spelling that it evaluated. It
//! keeps one count and one example (a witness) for each distinct rule, in the
//! order in which the rules first occur. A witness shows one spelling that
//! broke the rule. It does not show that every other spelling broke it too.

use super::*;
use jbotci_morphology::{
    BorrowingShapeRule, JointBlockReasonData, JointContextFailureData, JointRefusal,
    MorphologyErrorKind, PlanPartKind, PlanRejection, PlanRejectionData, RafsiFailure, RafsiLayout,
    SingleWordFailureData,
};

/// One input as the user gave it.
#[invariant(*ordinal >= 1, "input ordinals count from one")]
#[invariant(!text.is_empty())]
#[invariant(source.as_ref().is_none_or(|source| !source.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedInput {
    /// The position of the input in the request, from one.
    pub ordinal: usize,
    /// The input as the user gave it.
    pub text: String,
    /// The dictionary word that the failing piece of this input names, when
    /// that word differs from the input text: the source of one rafsi of an
    /// input lujvo or name, or the headword of a typed spelling.
    pub source: Option<String>,
}

/// A form that the builder offered for one piece, with every role that its
/// shape allows.
#[invariant(!form.is_empty() && !roles.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedForm {
    pub form: String,
    pub roles: Vec<RafsiFormKind>,
}

/// A selected dictionary entry whose headword has no Lojban reading, such as
/// `語`. Such a spelling is never a pronounceable form, so the entry offers
/// only the listed rafsi that do have a reading. `unread_rafsi` holds the
/// listed rafsi that have none either, in their stored order.
#[invariant(!word.is_empty())]
#[expensive_invariant(unread_rafsi.iter().all(|form| !form.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadEntry {
    pub word: String,
    pub unread_rafsi: Vec<String>,
}

/// The text of a refusal for an entry with no reading. The text names each
/// spelling that has no reading and no rule, because no rule ever ran.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn render_unread_entry(entry: &UnreadEntry) -> String {
    let word = &entry.word;
    if entry.unread_rafsi.is_empty() {
        format!("The dictionary word `{word}` has no Lojban reading, so jvozba cannot use it.")
    } else {
        let forms = entry
            .unread_rafsi
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        format!(
            "The dictionary word `{word}` and its listed rafsi {} have no Lojban reading, so jvozba cannot use them.",
            quote_list(&forms)
        )
    }
}

/// Why a build found no word.
#[invariant(::NoRoleAtPosition { offered, .. } => !offered.is_empty())]
#[invariant(::KeptRoleRejected { form, .. } => !form.is_empty())]
#[invariant(::Exhausted { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JvozbaFailure {
    /// No offered form of this input can take a role at its position, so no
    /// spelling exists. `final_position` tells whether the input ends the
    /// word.
    NoRoleAtPosition {
        input: FailedInput,
        final_position: bool,
        offered: Vec<OfferedForm>,
    },
    /// The input kept a form with a role that the form cannot take.
    KeptRoleRejected {
        input: FailedInput,
        form: String,
        role: RafsiFormKind,
    },
    /// Every spelling was evaluated, and each one broke a rule.
    Exhausted { summary: SearchSummary },
}

/// The rule of a piece production that a form failed, without offsets. A
/// final borrowing that fails its body has a finer rule, so it has its own
/// [`FailedRule::FinalBorrowingShape`].
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceRule {
    Body,
    Hyphen,
    ExtendedLookahead,
    StressContext,
    FinalContext,
}

/// The reason that a spelling is not one bare word, without offsets.
#[invariant(::Invalid { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordRule {
    Invalid { kind: MorphologyErrorKind },
    Unparsed,
    UnitCount,
    NotBareWord,
}

/// How a form fails the ordinary rafsi index and the full-word index. These
/// indexes give a form all the words that it names, so a form never names
/// more than one word ambiguously there.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryMismatch {
    /// The form names no dictionary word.
    Missing,
    /// The form names other words, and not the requested one.
    Different,
}

/// How a recognized borrowing form fails to name its requested source.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMismatchKind {
    /// The form names no dictionary word.
    Missing,
    /// The form names other words, and not the requested one.
    Different,
    /// The form names more than one borrowing, so it names no single word.
    Ambiguous,
}

/// The source test that a recognized form failed, and how it failed. Each
/// lookup carries only the outcomes that it can give.
#[invariant(::Ordinary { .. } => true)]
#[invariant(::Borrowing { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRule {
    /// The ordinary rafsi index or the full-word index.
    Ordinary { kind: OrdinaryMismatch },
    /// The borrowing forms: full fu'ivla and their derived stems.
    Borrowing { kind: SourceMismatchKind },
    /// A kept form with no dictionary source must stay as it was written,
    /// and the form differs from it.
    Kept,
}

/// A joint whose link differs from the link that a rule requires.
#[invariant(required != actual)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HyphenMismatch {
    /// The link that the rule requires: the written link for a
    /// prescription, or the name link for a name joint.
    pub required: BondingHyphen,
    /// The link that the joint has.
    pub actual: BondingHyphen,
}

/// A rule that a left form can break by itself, whatever follows it: the
/// rules of [`RafsiFailure`] other than the two context rules. A left form
/// has a nonfinal role, and only a final borrowing has a finer body rule, so
/// the body rule has no borrowing rule here.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeftRule {
    Body,
    Hyphen,
    ExtendedLookahead,
}

impl From<LeftRule> for PieceRule {
    #[requires(true)]
    #[ensures(true)]
    fn from(rule: LeftRule) -> Self {
        match rule {
            LeftRule::Body => Self::Body,
            LeftRule::Hyphen => Self::Hyphen,
            LeftRule::ExtendedLookahead => Self::ExtendedLookahead,
        }
    }
}

/// A spelling that is one word of the `actual` kind in a domain that needs
/// another kind.
#[invariant(match domain {
    RafsiDomain::Brivla => *actual != WordKind::Lujvo,
    RafsiDomain::DirectName => *actual != WordKind::Cmevla,
})]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordKindMismatch {
    pub domain: RafsiDomain,
    pub actual: WordKind,
}

/// A rule that a left form can break only with its whole right context:
/// the two context rules of [`RafsiFailure`]. The type holds no other rule,
/// so a [`FailedRule::StressOrFinalCore`] cannot name one.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreRule {
    StressContext,
    FinalContext,
}

impl From<CoreRule> for PieceRule {
    #[requires(true)]
    #[ensures(true)]
    fn from(rule: CoreRule) -> Self {
        match rule {
            CoreRule::StressContext => Self::StressContext,
            CoreRule::FinalContext => Self::FinalContext,
        }
    }
}

/// The form on the left of a joint breaks a rule by itself. The form is not
/// the last piece, so its role is one that a nonfinal piece can take.
#[invariant(!matches!(role, RafsiFormKind::FinalGismu | RafsiFormKind::FinalFuhivla | RafsiFormKind::NameFuhivlaStem), "a left form has a nonfinal role")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftFailure {
    pub role: RafsiFormKind,
    pub rule: LeftRule,
}

/// The form on the left of a joint breaks a rule with its whole right
/// context. The form is not the last piece, so its role is one that a
/// nonfinal piece can take.
#[invariant(!matches!(role, RafsiFormKind::FinalGismu | RafsiFormKind::FinalFuhivla | RafsiFormKind::NameFuhivlaStem), "a left form has a nonfinal role")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreFailure {
    pub role: RafsiFormKind,
    pub rule: CoreRule,
}

/// The form on the right of a joint breaks a rule of its production. A
/// final borrowing whose body fails is a [`FailedRule::FinalBorrowingShape`]
/// instead, because its body test names a finer rule.
#[invariant(*rule == PieceRule::Body -> *role != RafsiFormKind::FinalFuhivla, "a final borrowing body failure names its borrowing rule")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RightFailure {
    pub role: RafsiFormKind,
    pub rule: PieceRule,
}

/// One rule that a spelling broke. This is the grouping key of a summary: it
/// is finite and keeps no input number, spelling or offset. The witness of
/// its group keeps those.
#[invariant(::PrescribedFinalLink { .. } => true)]
#[invariant(::LeftProduction { .. } => true)]
#[invariant(::NameHyphen { .. } => true)]
#[invariant(::RightProduction { .. } => true)]
#[invariant(::FinalBorrowingShape { .. } => true)]
#[invariant(::StressOrFinalCore { .. } => true)]
#[invariant(::Prescription { .. } => true)]
#[invariant(::NotOneWord { .. } => true)]
#[invariant(::WrongWordKind { .. } => true)]
#[invariant(::PartMismatch { .. } => true)]
#[invariant(::Source { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedRule {
    /// The last piece carries the prescribed link `prescribed`, and the last
    /// piece has no joint after it.
    PrescribedFinalLink {
        prescribed: BondingHyphen,
    },
    LeftProduction {
        failure: LeftFailure,
    },
    NameHyphen {
        mismatch: HyphenMismatch,
    },
    ExtendedSeparation,
    ConsonantPair,
    RightProduction {
        failure: RightFailure,
    },
    /// The final borrowing on the right of a joint fails the borrowing
    /// shape rule `rule`.
    FinalBorrowingShape {
        rule: BorrowingShapeRule,
    },
    StressOrFinalCore {
        failure: CoreFailure,
    },
    /// The joint after a kept form has a link other than its written one.
    Prescription {
        mismatch: HyphenMismatch,
    },
    NotOneWord {
        failure: WordRule,
    },
    WrongWordKind {
        mismatch: WordKindMismatch,
    },
    PartMismatch {
        part: PlanPartKind,
        missing: bool,
    },
    ExtraPart,
    Source {
        rule: SourceRule,
    },
    /// A name spelling with an added `s` is not one name.
    AddedS,
    /// After a kept form was switched, a piece had no role at its position.
    NoRoleAtPosition,
}

/// A form that a source test or a joint rejected.
#[invariant(!required.as_ref().is_some_and(String::is_empty))]
#[invariant(*rule == SourceRule::Kept -> required.is_none(), "a kept form with no source names no word")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMismatch {
    pub rule: SourceRule,
    /// The dictionary word that the piece must name, when it has one.
    pub required: Option<String>,
}

/// The full evidence of one refused spelling.
#[invariant(::Recognition { .. } => true)]
#[invariant(::Source { .. } => true)]
#[invariant(::NoRoleAtPosition { offered, .. } => !offered.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateFailure {
    /// The spelling does not carry its plan.
    Recognition { rejection: PlanRejection },
    /// A recognized form does not name its requested source.
    Source { mismatch: SourceMismatch },
    /// The spelling with an added `s` is not one name.
    AddedS,
    /// After a kept form was switched, a piece had no role at its position.
    NoRoleAtPosition {
        final_position: bool,
        offered: Vec<OfferedForm>,
    },
}

/// The piece of a refused spelling that a rule names.
#[invariant(!form.is_empty())]
#[invariant(neighbour.as_ref().is_none_or(|neighbour| !neighbour.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessPiece {
    pub input: FailedInput,
    /// The form of the piece in the spelling.
    pub form: String,
    pub role: RafsiFormKind,
    /// The link that the spelling writes after the form. It is empty when
    /// there is none.
    pub link: String,
    /// The form on the other side of the joint, when the rule is about a
    /// joint.
    pub neighbour: Option<String>,
}

/// One refused spelling: the first one that broke its rule.
#[invariant(spelling.as_ref().is_none_or(|spelling| !spelling.is_empty()))]
#[invariant(matches!(failure.as_data(), data!(CandidateFailure::NoRoleAtPosition { .. })) == spelling.is_none(), "only a position failure has no spelling")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureWitness {
    pub spelling: Option<String>,
    pub piece: Option<WitnessPiece>,
    pub failure: CandidateFailure,
}

/// The refusals of one rule.
#[invariant(*count > 0)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleGroup {
    pub rule: FailedRule,
    /// How many evaluated spellings broke this rule first. For
    /// [`FailedRule::NoRoleAtPosition`] it counts the searched contexts that
    /// had no spelling at all.
    pub count: usize,
    /// Whether every refusal in the group names one piece, the same one.
    /// Then the input of that piece is common to the group. A refusal that
    /// names no piece, such as an added `s`, makes it false.
    pub same_piece: bool,
    pub witness: FailureWitness,
}

/// Every rule that the evaluated spellings broke, in the order in which the
/// rules first occurred.
#[invariant(!groups.is_empty())]
#[expensive_invariant(groups.iter().enumerate().all(|(index, group)| groups[..index].iter().all(|earlier| earlier.rule != group.rule)), "each rule has one group")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSummary {
    groups: Vec<RuleGroup>,
}

impl SearchSummary {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn groups(&self) -> &[RuleGroup] {
        &self.groups
    }

    /// The number of evaluated spellings, which excludes the position
    /// certificates of switched contexts.
    #[requires(true)]
    #[ensures(true)]
    pub fn evaluated_spellings(&self) -> usize {
        self.groups
            .iter()
            .filter(|group| group.rule != FailedRule::NoRoleAtPosition)
            .map(|group| group.count)
            .sum()
    }
}

/// The finite rule of a plan rejection. It reads the role of at most one
/// piece of `pieces`, the layout of the rejected plan.
#[requires(match rejection.as_data() {
    data!(PlanRejection::Joint { index, .. }) => *index + 1 < pieces.len(),
    _ => true,
}, "a joint has a piece on each side")]
#[ensures(true)]
fn rejection_rule(rejection: &PlanRejection, pieces: &[RafsiLayout]) -> FailedRule {
    match rejection.as_data() {
        data!(PlanRejection::PrescribedFinalLink { prescribed }) => {
            FailedRule::PrescribedFinalLink {
                prescribed: *prescribed,
            }
        }
        data!(PlanRejection::Joint { index, refusal }) => match refusal {
            JointRefusal::Blocked { reason } => match reason.as_data() {
                data!(JointBlockReason::LeftProduction { failure }) => FailedRule::LeftProduction {
                    failure: new!(LeftFailure {
                        role: pieces[*index].kind,
                        rule: match *failure {
                            // Only a final borrowing has a finer body rule,
                            // and a left form is never final.
                            RafsiFailure::Body { borrowing: None } => LeftRule::Body,
                            RafsiFailure::Hyphen => LeftRule::Hyphen,
                            RafsiFailure::ExtendedLookahead => LeftRule::ExtendedLookahead,
                            other => {
                                unreachable!("the left production invariant admits no {other:?}")
                            }
                        },
                    }),
                },
                data!(JointBlockReason::NameHyphen { required, actual }) => {
                    FailedRule::NameHyphen {
                        mismatch: new!(HyphenMismatch {
                            required: *required,
                            actual: *actual,
                        }),
                    }
                }
                data!(JointBlockReason::ExtendedSeparation) => FailedRule::ExtendedSeparation,
                data!(JointBlockReason::ConsonantPair) => FailedRule::ConsonantPair,
            },
            JointRefusal::ContextFailure { reason } => match reason.as_data() {
                data!(JointContextFailure::RightProduction { failure }) => {
                    let role = pieces[*index + 1].kind;
                    let rule = match *failure {
                        RafsiFailure::Body {
                            borrowing: Some(borrowing),
                        } => {
                            return FailedRule::FinalBorrowingShape {
                                rule: borrowing.rule,
                            };
                        }
                        RafsiFailure::Body { borrowing: None } => PieceRule::Body,
                        RafsiFailure::Hyphen => PieceRule::Hyphen,
                        RafsiFailure::ExtendedLookahead => PieceRule::ExtendedLookahead,
                        RafsiFailure::StressContext => PieceRule::StressContext,
                        RafsiFailure::FinalContext => PieceRule::FinalContext,
                    };
                    FailedRule::RightProduction {
                        failure: new!(RightFailure { role, rule }),
                    }
                }
                data!(JointContextFailure::StressOrFinalCore { failure }) => {
                    FailedRule::StressOrFinalCore {
                        failure: new!(CoreFailure {
                            role: pieces[*index].kind,
                            rule: match failure {
                                RafsiFailure::StressContext => CoreRule::StressContext,
                                RafsiFailure::FinalContext => CoreRule::FinalContext,
                                other => unreachable!(
                                    "the stress or final core invariant admits no {other:?}"
                                ),
                            },
                        }),
                    }
                }
                data!(JointContextFailure::Prescription { prescribed, actual }) => {
                    FailedRule::Prescription {
                        mismatch: new!(HyphenMismatch {
                            required: *prescribed,
                            actual: *actual,
                        }),
                    }
                }
            },
        },
        data!(PlanRejection::NotOneWord { failure }) => FailedRule::NotOneWord {
            failure: match failure.as_data() {
                data!(SingleWordFailure::Invalid { kind, .. }) => WordRule::Invalid { kind: *kind },
                data!(SingleWordFailure::Unparsed) => WordRule::Unparsed,
                data!(SingleWordFailure::UnitCount { .. }) => WordRule::UnitCount,
                data!(SingleWordFailure::NotBareWord) => WordRule::NotBareWord,
            },
        },
        data!(PlanRejection::WrongWordKind { domain, actual }) => FailedRule::WrongWordKind {
            mismatch: new!(WordKindMismatch {
                domain: *domain,
                actual: *actual,
            }),
        },
        data!(PlanRejection::PartMismatch { part, actual, .. }) => FailedRule::PartMismatch {
            part: *part,
            missing: actual.is_none(),
        },
        data!(PlanRejection::ExtraPart { .. }) => FailedRule::ExtraPart,
    }
}

/// The layout index of the piece that a plan rejection names, if any.
#[requires(true)]
#[ensures(ret.is_none_or(|piece| piece < pieces))]
fn rejection_piece(rejection: &PlanRejection, pieces: usize) -> Option<usize> {
    match rejection.as_data() {
        data!(PlanRejection::PrescribedFinalLink { .. }) => Some(pieces - 1),
        data!(PlanRejection::Joint { index, refusal }) => Some(match refusal {
            JointRefusal::ContextFailure { reason }
                if matches!(
                    reason.as_data(),
                    data!(JointContextFailure::RightProduction { .. })
                ) =>
            {
                *index + 1
            }
            _ => *index,
        }),
        data!(PlanRejection::PartMismatch { piece, .. }) => Some(*piece),
        _ => None,
    }
}

/// Everything that a witness needs to name its input, borrowed from the
/// request.
#[invariant(origins.len() == inputs.len())]
#[expensive_invariant(origins.iter().all(|origin| *origin < raw_inputs.len()))]
pub(crate) struct WitnessContext<'request, 'dictionary> {
    pub(crate) dictionary: &'request Dictionary<'dictionary>,
    pub(crate) raw_inputs: &'request [JvozbaInput],
    /// The raw input index of each expanded piece.
    pub(crate) origins: &'request [usize],
    pub(crate) inputs: &'request [ExpandedInput<'request>],
}

impl WitnessContext<'_, '_> {
    /// The input that piece `piece` comes from.
    #[requires(piece < self.origins.len() && self.origins[piece] < self.raw_inputs.len())]
    #[ensures(ret.ordinal == self.origins[piece] + 1)]
    pub(crate) fn failed_input(&self, piece: usize) -> FailedInput {
        failed_input(
            self.dictionary,
            self.origins[piece],
            &self.raw_inputs[self.origins[piece]],
            self.inputs.get(piece),
        )
    }
}

/// The input at raw index `index`, with the source word of `piece` when that
/// word differs from the input text.
#[requires(true)]
#[ensures(ret.ordinal == index + 1)]
pub(crate) fn failed_input(
    dictionary: &Dictionary<'_>,
    index: usize,
    raw: &JvozbaInput,
    piece: Option<&ExpandedInput<'_>>,
) -> FailedInput {
    let text = match raw {
        JvozbaInput::Word(text) | JvozbaInput::FixedRafsi(text) => text.trim(),
        JvozbaInput::DictionaryWord { word, .. } => word.as_str(),
    };
    let source_index = match piece {
        Some(ExpandedInput::DictionaryWord(index)) => Some(*index),
        Some(ExpandedInput::KeptRafsi(kept)) => kept.source,
        Some(ExpandedInput::FinalPart(part)) => part.source,
        _ => None,
    };
    let source = source_index
        .and_then(|index| dictionary.entry_for_index(index))
        .map(|entry| entry.word)
        .filter(|word| !word.is_empty() && *word != text)
        .map(str::to_owned);
    new!(FailedInput {
        ordinal: index + 1,
        text: text.to_owned(),
        source,
    })
}

#[cfg(test)]
thread_local! {
    /// Source lookups: one call of an ordinary or a borrowing source search.
    pub(crate) static SOURCE_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Copies of the required headword of a source witness.
    pub(crate) static HEADWORD_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Witnesses built for new rule groups.
    pub(crate) static WITNESS_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The refusals of one request, shared by every searched context.
///
/// A record costs one scan of the groups, which are few, and builds a
/// witness only for the first refusal of a rule.
#[invariant(groups.len() == first_pieces.len())]
#[invariant(*evaluated == groups.iter().filter(|group| group.rule != FailedRule::NoRoleAtPosition).map(|group| group.count).sum::<usize>())]
#[derive(Debug)]
pub(crate) struct RejectionLog {
    groups: Vec<RuleGroup>,
    /// The piece of the witness of each group, if it names one.
    first_pieces: Vec<Option<usize>>,
    evaluated: usize,
}

impl RejectionLog {
    #[requires(true)]
    #[ensures(ret.groups.is_empty() && ret.evaluated == 0)]
    pub(crate) fn new() -> Self {
        new!(RejectionLog {
            groups: Vec::new(),
            first_pieces: Vec::new(),
            evaluated: 0,
        })
    }

    #[requires(true)]
    #[ensures(self.groups.iter().any(|group| group.rule == rule))]
    #[ensures(rule != FailedRule::NoRoleAtPosition -> self.evaluated == old(self.evaluated) + 1)]
    fn record(
        &mut self,
        rule: FailedRule,
        piece: Option<usize>,
        witness: impl FnOnce() -> FailureWitness,
    ) {
        let mut data = std::mem::replace(self, Self::new()).into_data();
        if rule != FailedRule::NoRoleAtPosition {
            data.evaluated += 1;
        }
        match data.groups.iter().position(|group| group.rule == rule) {
            Some(index) => {
                // The groups are few, so moving the later ones is cheap.
                let group = data.groups.remove(index);
                // Two refusals without a piece name nothing in common.
                let same_piece = group.same_piece
                    && matches!((data.first_pieces[index], piece), (Some(first), Some(this)) if first == this);
                let count = group.count + 1;
                data.groups.insert(
                    index,
                    group.with_data(data! {
                        count: count,
                        same_piece: same_piece,
                    }),
                );
            }
            None => {
                #[cfg(test)]
                WITNESS_BUILDS.set(WITNESS_BUILDS.get() + 1);
                data.groups.push(new!(RuleGroup {
                    rule,
                    count: 1,
                    same_piece: piece.is_some(),
                    witness: witness(),
                }));
                data.first_pieces.push(piece);
            }
        }
        *self = Self::from_data(data);
    }

    /// Record a refused evaluated spelling.
    #[requires(plan.pieces.len() == context.inputs.len())]
    #[ensures(self.evaluated == old(self.evaluated) + 1)]
    pub(crate) fn record_rejection(
        &mut self,
        context: &WitnessContext<'_, '_>,
        plan: &RafsiPlan<'_>,
        rejection: PlanRejection,
    ) {
        let rule = rejection_rule(&rejection, plan.pieces);
        let piece = rejection_piece(&rejection, plan.pieces.len());
        let neighbour = match rule {
            FailedRule::RightProduction { .. } | FailedRule::FinalBorrowingShape { .. } => {
                piece.and_then(|piece| piece.checked_sub(1))
            }
            _ => piece.map(|piece| piece + 1),
        };
        self.record(rule, piece, || {
            new!(FailureWitness {
                spelling: Some(plan.phonemes.iter().collect()),
                piece: piece.map(|piece| witness_piece(context, plan, piece, neighbour)),
                failure: new!(CandidateFailure::Recognition { rejection }),
            })
        });
    }

    /// Record a recognized spelling whose piece `piece` does not name its
    /// source.
    #[requires(piece < plan.pieces.len() && plan.pieces.len() == context.inputs.len())]
    #[ensures(self.evaluated == old(self.evaluated) + 1)]
    pub(crate) fn record_source(
        &mut self,
        context: &WitnessContext<'_, '_>,
        plan: &RafsiPlan<'_>,
        piece: usize,
        fault: SourceFault,
    ) {
        let rule = FailedRule::Source { rule: fault.rule };
        self.record(rule, Some(piece), || {
            new!(FailureWitness {
                spelling: Some(plan.phonemes.iter().collect()),
                piece: Some(witness_piece(context, plan, piece, None)),
                failure: new!(CandidateFailure::Source {
                    mismatch: fault.mismatch(context.dictionary),
                }),
            })
        });
    }

    /// Record a name spelling that is not one name with its added `s`.
    #[requires(true)]
    #[ensures(self.evaluated == old(self.evaluated) + 1)]
    pub(crate) fn record_added_s(&mut self, plan: &RafsiPlan<'_>) {
        self.record(FailedRule::AddedS, None, || {
            let mut spelling = plan.phonemes.iter().collect::<String>();
            spelling.push('s');
            new!(FailureWitness {
                spelling: Some(spelling),
                piece: None,
                failure: new!(CandidateFailure::AddedS),
            })
        });
    }

    /// Record a switched context in which row `row` had no role at its
    /// position.
    #[requires(row < choices.len() && choices.len() == context.inputs.len())]
    #[ensures(self.evaluated == old(self.evaluated))]
    pub(crate) fn record_position(
        &mut self,
        context: &WitnessContext<'_, '_>,
        choices: &[Vec<LujvoBuildPart>],
        row: usize,
    ) {
        self.record(FailedRule::NoRoleAtPosition, Some(row), || {
            let first = &choices[row][0];
            new!(FailureWitness {
                spelling: None,
                piece: Some(new!(WitnessPiece {
                    input: context.failed_input(row),
                    form: first.as_text().to_owned(),
                    role: first.permitted_roles()[0],
                    link: String::new(),
                    neighbour: None,
                })),
                failure: new!(CandidateFailure::NoRoleAtPosition {
                    final_position: row + 1 == choices.len(),
                    offered: offered_forms(&choices[row]),
                }),
            })
        });
    }

    /// The number of evaluated spellings that were refused so far.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret == self.evaluated)]
    pub(crate) fn evaluated(&self) -> usize {
        self.evaluated
    }

    /// The summary of a search that found no word, or `None` when nothing
    /// was refused.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|summary| summary.evaluated_spellings() == old(self.evaluated)))]
    pub(crate) fn into_summary(self) -> Option<SearchSummary> {
        let data = self.into_data();
        (!data.groups.is_empty()).then(|| {
            new!(SearchSummary {
                groups: data.groups
            })
        })
    }
}

/// The forms of one row, with their offered roles.
#[requires(!row.is_empty())]
#[ensures(ret.len() == row.len())]
pub(crate) fn offered_forms(row: &[LujvoBuildPart]) -> Vec<OfferedForm> {
    row.iter()
        .map(|candidate| {
            new!(OfferedForm {
                form: candidate.as_text().to_owned(),
                roles: candidate.permitted_roles().to_vec(),
            })
        })
        .collect()
}

#[requires(piece < plan.pieces.len() && plan.pieces.len() == context.inputs.len())]
#[ensures(true)]
fn witness_piece(
    context: &WitnessContext<'_, '_>,
    plan: &RafsiPlan<'_>,
    piece: usize,
    neighbour: Option<usize>,
) -> WitnessPiece {
    let layout = &plan.pieces[piece];
    let text = |start: usize, end: usize| plan.phonemes[start..end].iter().collect::<String>();
    new!(WitnessPiece {
        input: context.failed_input(piece),
        form: text(layout.start, layout.body_end),
        role: layout.kind,
        link: text(layout.body_end, layout.hyphen_end),
        neighbour: neighbour
            .and_then(|index| plan.pieces.get(index))
            .map(|layout| text(layout.start, layout.body_end)),
    })
}

/// The name of a role in a diagnostic.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn role_name(role: RafsiFormKind) -> &'static str {
    match role {
        RafsiFormKind::Cvc => "CVC",
        RafsiFormKind::Ccv => "CCV",
        RafsiFormKind::DiphthongCvv => "CVV",
        RafsiFormKind::ApostropheCvv => "CV'V",
        RafsiFormKind::Long => "long",
        RafsiFormKind::Extended {
            kind: jbotci_morphology::ExtendedRafsiKind::BrivlaHead,
        } => "extended brivla",
        RafsiFormKind::Extended {
            kind: jbotci_morphology::ExtendedRafsiKind::FuhivlaOnset,
        } => "extended fu'ivla",
        RafsiFormKind::FinalGismu => "final gismu",
        RafsiFormKind::FinalFuhivla => "final fu'ivla",
        RafsiFormKind::NameFuhivlaStem => "name fu'ivla stem",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_noun(mode: JvozbaMode) -> &'static str {
    match mode {
        JvozbaMode::Lujvo => "lujvo",
        JvozbaMode::Cmevla => "name",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn article(noun: &str) -> &'static str {
    if noun.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn quote_list(forms: &[&str]) -> String {
    let quoted = forms
        .iter()
        .map(|form| format!("`{form}`"))
        .collect::<Vec<_>>();
    match quoted.as_slice() {
        [] => "nothing".to_owned(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// `Input N (`text`)`.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn input_label(input: &FailedInput) -> String {
    format!("Input {} (`{}`)", input.ordinal, input.text)
}

/// The text of a refusal.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn render_failure(mode: JvozbaMode, failure: &JvozbaFailure) -> String {
    match failure.as_data() {
        data!(JvozbaFailure::NoRoleAtPosition {
            input,
            final_position,
            offered,
        }) => render_position(mode, input, *final_position, offered),
        data!(JvozbaFailure::KeptRoleRejected { input, form, role }) => format!(
            "{} keeps the form `{form}` as {} {} rafsi, a role that this form cannot take.",
            input_label(input),
            article(role_name(*role)),
            role_name(*role)
        ),
        data!(JvozbaFailure::Exhausted { summary }) => render_summary(mode, summary),
    }
}

#[requires(!offered.is_empty())]
#[ensures(!ret.is_empty())]
fn render_position(
    mode: JvozbaMode,
    input: &FailedInput,
    final_position: bool,
    offered: &[OfferedForm],
) -> String {
    let forms = offered
        .iter()
        .map(|offer| offer.form.as_str())
        .collect::<Vec<_>>();
    let label = input_label(input);
    let source = input
        .source
        .as_ref()
        .map(|source| format!(", a rafsi of `{source}`"))
        .unwrap_or_default();
    if !final_position {
        let verb = if forms.len() == 1 { "has" } else { "have" };
        return format!(
            "{label} offers no nonfinal rafsi. Its {} {}{source} {verb} only a final role.",
            if forms.len() == 1 { "form" } else { "forms" },
            quote_list(&forms)
        );
    }
    let noun = word_noun(mode);
    let mut rules = Vec::new();
    for role in offered.iter().flat_map(|offer| offer.roles.iter().copied()) {
        let sentence = match role {
            RafsiFormKind::NameFuhivlaStem => "A name fu'ivla stem can end only a name.".to_owned(),
            role => {
                let name = role_name(role);
                let article = if article(name) == "an" { "An" } else { "A" };
                format!("{article} {name} rafsi cannot end a {noun}.")
            }
        };
        if !rules.contains(&sentence) {
            rules.push(sentence);
        }
    }
    format!(
        "{label} offers {}{source}. {}",
        quote_list(&forms),
        rules.join(" ")
    )
}

/// The subject and the predicate of one refusal. The predicate does not end
/// with a period and does not name the spelling. `reason` is a verb phrase
/// that names the failed borrowing rule, when there is one.
#[invariant(!subject.is_empty() && !predicate.is_empty())]
#[invariant(reason.as_ref().is_none_or(|reason| !reason.is_empty()))]
struct Clause {
    subject: String,
    predicate: String,
    reason: Option<String>,
}

#[requires(true)]
#[ensures(true)]
fn witness_clause(mode: JvozbaMode, rule: FailedRule, witness: &FailureWitness) -> Clause {
    let subject = witness
        .piece
        .as_ref()
        .map(|piece| input_label(&piece.input))
        .unwrap_or_else(|| {
            witness
                .spelling
                .as_ref()
                .map(|spelling| format!("`{spelling}`"))
                .unwrap_or_else(|| "The spelling".to_owned())
        });
    let form = witness
        .piece
        .as_ref()
        .map_or("", |piece| piece.form.as_str());
    let neighbour = witness
        .piece
        .as_ref()
        .and_then(|piece| piece.neighbour.as_deref())
        .unwrap_or("");
    let link = witness
        .piece
        .as_ref()
        .map_or("", |piece| piece.link.as_str());
    let noun = word_noun(mode);
    let predicate = match rule {
        // The spelling writes no link after its last piece, so the witness
        // link is empty. The rule keeps the link that the piece prescribed.
        FailedRule::PrescribedFinalLink { prescribed } => format!(
            "keeps the written link `{}` after `{form}`, but the last piece has no joint",
            prescribed.as_str()
        ),
        FailedRule::LeftProduction { failure } => format!(
            "{} before `{neighbour}`",
            piece_rule_phrase(failure.role, failure.rule.into(), form, link)
        ),
        FailedRule::NameHyphen { mismatch } => format!(
            "needs the link `{}` after `{form}` before `{neighbour}` in a name, not `{}`",
            mismatch.required.as_str(),
            mismatch.actual.as_str()
        ),
        FailedRule::ExtendedSeparation => {
            format!("cannot join `{form}` to `{neighbour}` without a `y` link")
        }
        FailedRule::ConsonantPair => format!(
            "cannot join `{form}` to `{neighbour}`: the consonants that meet are a forbidden pair"
        ),
        FailedRule::FinalBorrowingShape { .. } => "cannot serve as the final fu'ivla".to_owned(),
        FailedRule::RightProduction { failure } => format!(
            "{} after `{neighbour}`",
            piece_rule_phrase(failure.role, failure.rule, form, link)
        ),
        FailedRule::StressOrFinalCore { failure } => format!(
            "{} before `{neighbour}`",
            piece_rule_phrase(failure.role, failure.rule.into(), form, link)
        ),
        FailedRule::Prescription { mismatch } => format!(
            "keeps its written link `{}` after `{form}`, but the joint with `{neighbour}` needs `{}`",
            mismatch.required.as_str(),
            mismatch.actual.as_str()
        ),
        FailedRule::NotOneWord { failure } => not_one_word_phrase(failure, witness),
        FailedRule::WrongWordKind { mismatch } => format!(
            "reads as a {} and not as a {noun}",
            word_kind_name(mismatch.actual)
        ),
        FailedRule::PartMismatch { part, missing } => {
            let part = match part {
                PlanPartKind::Body => "form",
                PlanPartKind::Link => "link after it",
            };
            if missing {
                format!("does not keep its {part} `{form}{link}`: the word ends before it")
            } else {
                format!("does not keep its {part} `{form}{link}`: the word divides differently")
            }
        }
        FailedRule::ExtraPart => "reads with a part after the last piece".to_owned(),
        FailedRule::Source { .. } => source_phrase(witness, form),
        FailedRule::AddedS => format!("is not one {noun} with its added `s`"),
        FailedRule::NoRoleAtPosition => {
            "has no form for its position after a kept form was switched".to_owned()
        }
    };
    let reason = match rule {
        FailedRule::FinalBorrowingShape { rule } => {
            Some(format!("fails the rule that {}", rule.description()))
        }
        _ => None,
    };
    new!(Clause {
        subject,
        predicate,
        reason
    })
}

/// The predicate that a rule proves for every refusal of its group. It names
/// only what the rule key holds: no form, neighbour, link, source word, word
/// split or offset of one spelling. Those vary inside a group, so only the
/// example clause of [`witness_clause`] names them.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn general_predicate(mode: JvozbaMode, rule: FailedRule) -> String {
    let noun = word_noun(mode);
    match rule {
        FailedRule::PrescribedFinalLink { prescribed } => format!(
            "keeps the written link `{}` after the last piece, but the last piece has no joint",
            prescribed.as_str()
        ),
        FailedRule::LeftProduction { failure } => {
            general_piece_rule_phrase(failure.role, failure.rule.into())
        }
        FailedRule::NameHyphen { mismatch } => format!(
            "needs the link `{}` at a joint in a name, not `{}`",
            mismatch.required.as_str(),
            mismatch.actual.as_str()
        ),
        FailedRule::ExtendedSeparation => {
            "cannot join its form to the next piece without a `y` link".to_owned()
        }
        FailedRule::ConsonantPair => {
            "cannot join its form to the next piece: the consonants that meet are a forbidden pair"
                .to_owned()
        }
        FailedRule::FinalBorrowingShape { .. } => "cannot serve as the final fu'ivla".to_owned(),
        FailedRule::RightProduction { failure } => {
            general_piece_rule_phrase(failure.role, failure.rule)
        }
        FailedRule::StressOrFinalCore { failure } => {
            general_piece_rule_phrase(failure.role, failure.rule.into())
        }
        FailedRule::Prescription { mismatch } => format!(
            "keeps its written link `{}`, but the joint needs `{}`",
            mismatch.required.as_str(),
            mismatch.actual.as_str()
        ),
        FailedRule::NotOneWord {
            failure: WordRule::Invalid { kind },
        } => format!("is not one word: {}", kind.message()),
        FailedRule::NotOneWord { .. } => "is not one word".to_owned(),
        FailedRule::WrongWordKind { mismatch } => format!(
            "reads as a {} and not as a {noun}",
            word_kind_name(mismatch.actual)
        ),
        FailedRule::PartMismatch { part, missing } => {
            let part = match part {
                PlanPartKind::Body => "form",
                PlanPartKind::Link => "link after its form",
            };
            if missing {
                format!("does not keep its {part}: the word ends before it")
            } else {
                format!("does not keep its {part}: the word divides differently")
            }
        }
        FailedRule::ExtraPart => "reads with a part after the last piece".to_owned(),
        FailedRule::Source { rule } => match rule {
            SourceRule::Kept => {
                "cannot keep its form: the form differs from the form that the input wrote"
                    .to_owned()
            }
            SourceRule::Borrowing {
                kind: SourceMismatchKind::Ambiguous,
            } => "uses a borrowing form that names more than one fu'ivla".to_owned(),
            SourceRule::Ordinary {
                kind: OrdinaryMismatch::Missing,
            } => "uses a form that names no dictionary word".to_owned(),
            SourceRule::Borrowing {
                kind: SourceMismatchKind::Missing,
            } => "uses a borrowing form that names no dictionary word".to_owned(),
            SourceRule::Ordinary {
                kind: OrdinaryMismatch::Different,
            } => "uses a form that names another word and not its source".to_owned(),
            SourceRule::Borrowing {
                kind: SourceMismatchKind::Different,
            } => "uses a borrowing form that names another word and not its source".to_owned(),
        },
        FailedRule::AddedS => format!("is not one {noun} with its added `s`"),
        FailedRule::NoRoleAtPosition => {
            "has no form for its position after a kept form was switched".to_owned()
        }
    }
}

/// [`piece_rule_phrase`] without the form and the link of one spelling.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn general_piece_rule_phrase(role: RafsiFormKind, failure: PieceRule) -> String {
    let role = role_name(role);
    match failure {
        PieceRule::Body => format!("fails the {role} body rule"),
        PieceRule::Hyphen => format!("cannot take its link as a {role} rafsi"),
        PieceRule::ExtendedLookahead => {
            format!("would continue into an extended rafsi as a {role} rafsi")
        }
        PieceRule::StressContext => format!("fails the stress rule of a {role} rafsi"),
        PieceRule::FinalContext => format!("fails the final-position rule of a {role} rafsi"),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn piece_rule_phrase(role: RafsiFormKind, failure: PieceRule, form: &str, link: &str) -> String {
    let role = role_name(role);
    match failure {
        PieceRule::Body => format!("fails the {role} body rule"),
        PieceRule::Hyphen => {
            format!("cannot take the link `{link}` after `{form}` as a {role} rafsi")
        }
        PieceRule::ExtendedLookahead => {
            format!("would continue into an extended rafsi as a {role} rafsi")
        }
        PieceRule::StressContext => format!("fails the stress rule of a {role} rafsi"),
        PieceRule::FinalContext => format!("fails the final-position rule of a {role} rafsi"),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn not_one_word_phrase(failure: WordRule, witness: &FailureWitness) -> String {
    let data!(CandidateFailure::Recognition { rejection }) = witness.failure.as_data() else {
        return "is not one word".to_owned();
    };
    let data!(PlanRejection::NotOneWord { failure: detail }) = rejection.as_data() else {
        return "is not one word".to_owned();
    };
    let spelling = witness.spelling.as_deref().unwrap_or("");
    match (failure, detail.as_data()) {
        (
            WordRule::UnitCount,
            data!(SingleWordFailure::UnitCount {
                count,
                first_unit_end,
            }),
        ) => {
            let first = spelling.chars().take(*first_unit_end).collect::<String>();
            format!("is not one word: it reads as {count} words, the first being `{first}`")
        }
        (WordRule::Invalid { kind }, data!(SingleWordFailure::Invalid { char_start, .. })) => {
            format!(
                "is not one word: {} at character {}",
                kind.message(),
                char_start + 1
            )
        }
        _ => "is not one word".to_owned(),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn source_phrase(witness: &FailureWitness, form: &str) -> String {
    let data!(CandidateFailure::Source { mismatch }) = witness.failure.as_data() else {
        return format!("uses the form `{form}`, which does not name its source");
    };
    let required = mismatch
        .required
        .as_ref()
        .map(|word| format!("`{word}`"))
        .unwrap_or_else(|| "its source".to_owned());
    let missing = |noun: &str| {
        format!(
            "uses the {noun} `{form}`, which names no dictionary word, so it does not identify {required}"
        )
    };
    let different = |noun: &str| {
        format!("uses the {noun} `{form}`, which names another word and not {required}")
    };
    match mismatch.rule {
        SourceRule::Kept => {
            format!("cannot keep the form `{form}`: it differs from the form that the input wrote")
        }
        SourceRule::Borrowing {
            kind: SourceMismatchKind::Ambiguous,
        } => format!(
            "uses the borrowing form `{form}`, which names more than one fu'ivla, so it does not identify {required}"
        ),
        SourceRule::Ordinary {
            kind: OrdinaryMismatch::Missing,
        } => missing("form"),
        SourceRule::Borrowing {
            kind: SourceMismatchKind::Missing,
        } => missing("borrowing form"),
        SourceRule::Ordinary {
            kind: OrdinaryMismatch::Different,
        } => different("form"),
        SourceRule::Borrowing {
            kind: SourceMismatchKind::Different,
        } => different("borrowing form"),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_kind_name(kind: WordKind) -> &'static str {
    match kind {
        WordKind::Cmavo => "cmavo",
        WordKind::Gismu => "gismu",
        WordKind::Lujvo => "lujvo",
        WordKind::Fuhivla => "fu'ivla",
        WordKind::Cmevla => "name",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn render_summary(mode: JvozbaMode, summary: &SearchSummary) -> String {
    let groups = summary.groups();
    let spellings = summary.evaluated_spellings();
    if let [group] = groups {
        let data!(Clause {
            subject,
            predicate,
            reason,
        }) = witness_clause(mode, group.rule, &group.witness).into_data();
        let Some(spelling) = group.witness.spelling.as_ref() else {
            // A group without a spelling counts switched contexts. Their
            // pieces can differ, and then the subject is one example.
            return if group.count == 1 || group.same_piece {
                format!("{subject} {predicate}.")
            } else {
                format!(
                    "In all {} switched contexts, a piece {}. For example, {} {predicate}.",
                    group.count,
                    general_predicate(mode, group.rule),
                    lowercase_first(&subject)
                )
            };
        };
        let example = format!("`{spelling}`");
        return match (group.count, group.same_piece, reason) {
            (1, _, None) => format!("{subject} {predicate} in {example}."),
            (1, _, Some(reason)) => format!("{subject} {predicate} in {example}. It {reason}."),
            (count, true, reason) => {
                // The key and the one common piece prove the subject and the
                // general predicate for every spelling. Everything else is
                // one spelling's detail, so only the example names it.
                let quantity = if count == 2 {
                    "either spelling".to_owned()
                } else {
                    format!("all {count} spellings")
                };
                let general = general_predicate(mode, group.rule);
                let claim = format!("{subject} {general} in {quantity}.");
                match (general == predicate, reason) {
                    (true, None) => format!("{claim} For example, {example}."),
                    (true, Some(reason)) => {
                        format!("{claim} For example, in {example} it {reason}.")
                    }
                    (false, None) => format!("{claim} For example, in {example} it {predicate}."),
                    (false, Some(reason)) => {
                        format!("{claim} For example, in {example} it {predicate}. It {reason}.")
                    }
                }
            }
            (count, false, reason) => {
                let lead = format!(
                    "All {count} spellings fail. For example, {} {predicate} in {example}.",
                    lowercase_first(&subject)
                );
                match reason {
                    None => lead,
                    Some(reason) => format!("{lead} It {reason}."),
                }
            }
        };
    }
    let noun = word_noun(mode);
    let reasons = groups
        .iter()
        .map(|group| {
            let data!(Clause {
                subject,
                predicate,
                reason,
            }) = witness_clause(mode, group.rule, &group.witness).into_data();
            let example = group
                .witness
                .spelling
                .as_ref()
                .map(|spelling| format!(" in `{spelling}`"))
                .unwrap_or_default();
            let reason = reason
                .map(|reason| format!(" (it {reason})"))
                .unwrap_or_default();
            let lead = if group.rule == FailedRule::NoRoleAtPosition {
                format!(
                    "{} switched {}",
                    group.count,
                    if group.count == 1 {
                        "context"
                    } else {
                        "contexts"
                    }
                )
            } else {
                format!("{} of {spellings}", group.count)
            };
            let example_marker = if group.count == 1 {
                ""
            } else {
                "for example, "
            };
            format!(
                "{lead}: {example_marker}{} {predicate}{example}{reason}",
                lowercase_first(&subject)
            )
        })
        .collect::<Vec<_>>();
    format!(
        "No spelling of these inputs is a valid {noun}. The spellings fail these rules: {}.",
        reasons.join("; ")
    )
}

/// `Input` becomes `input`. Other subjects keep their case.
#[requires(true)]
#[ensures(ret.len() == subject.len())]
fn lowercase_first(subject: &str) -> String {
    match subject.strip_prefix("Input ") {
        Some(rest) => format!("input {rest}"),
        None => subject.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[requires(true)]
    #[ensures(true)]
    fn inputs(words: &[&str]) -> Vec<JvozbaInput> {
        let mut inputs = Vec::new();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            if *word == "-r" {
                let form = words.next().expect("a form after -r");
                inputs.push(JvozbaInput::FixedRafsi((*form).to_owned()));
            } else {
                inputs.push(JvozbaInput::Word((*word).to_owned()));
            }
        }
        inputs
    }

    #[requires(true)]
    #[ensures(true)]
    fn build(mode: JvozbaMode, words: &[&str]) -> Result<JvozbaBuildResult, JvozbaError> {
        build_best_jvozba_detailed(
            mode,
            jbotci_dictionary_data::english(),
            &inputs(words),
            &CancellationToken::never(),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn refusal(mode: JvozbaMode, words: &[&str]) -> JvozbaFailure {
        match build(mode, words) {
            Err(JvozbaError::Rejected {
                mode: actual,
                failure,
            }) if actual == mode => failure,
            other => panic!("{words:?}: {other:?}"),
        }
    }

    /// The single-cause texts of the design table, with their typed
    /// fields.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_final_form_with_no_role_names_its_input_and_form() {
        for (words, ordinal, text, source, form) in [
            (&["klama", "mi"][..], 2, "mi", None, "mib"),
            (&["klama", "ce'i"], 2, "ce'i", None, "cez"),
            (&["klama", "jai"], 2, "jai", None, "jax"),
            (&["klama", "jegvon"], 2, "jegvon", Some("vo"), "von"),
            (
                &["klama", "relcibjolmib"],
                2,
                "relcibjolmib",
                Some("mi"),
                "mib",
            ),
            (&["klama", "xa!"], 2, "xa!", Some("xa"), "xav"),
        ] {
            let failure = refusal(JvozbaMode::Lujvo, words);
            let data!(JvozbaFailure::NoRoleAtPosition {
                input,
                final_position: true,
                offered,
            }) = failure.as_data()
            else {
                panic!("{words:?}: {failure:?}");
            };
            assert_eq!(input.ordinal, ordinal, "{words:?}");
            assert_eq!(input.text, text, "{words:?}");
            assert_eq!(input.source.as_deref(), source, "{words:?}");
            assert_eq!(
                offered
                    .iter()
                    .map(|offer| offer.form.as_str())
                    .collect::<Vec<_>>(),
                [form],
                "{words:?}"
            );
            assert_eq!(offered[0].roles, [RafsiFormKind::Cvc], "{words:?}");
            let source = source
                .map(|source| format!(", a rafsi of `{source}`"))
                .unwrap_or_default();
            assert_eq!(
                render_failure(JvozbaMode::Lujvo, &failure),
                format!(
                    "Input {ordinal} (`{text}`) offers `{form}`{source}. A CVC rafsi cannot end a lujvo."
                )
            );
        }
        // A CVC can end a name.
        assert_eq!(
            build(JvozbaMode::Cmevla, &["klama", "mi"]).unwrap().word,
            "klamib"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_form_with_only_a_final_role_cannot_start_a_word() {
        for (words, ordinal, text, form) in [
            (&["tarksako", "klama"][..], 1, "tarksako", "tarksako"),
            (&["-r", "kerl", "-r", "u'u", "kerlo"], 2, "u'u", "u'u"),
        ] {
            for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                let failure = refusal(mode, words);
                let data!(JvozbaFailure::NoRoleAtPosition {
                    input,
                    final_position: false,
                    offered,
                }) = failure.as_data()
                else {
                    panic!("{words:?}: {failure:?}");
                };
                assert_eq!((input.ordinal, input.text.as_str()), (ordinal, text));
                assert_eq!(offered.len(), 1);
                assert_eq!(offered[0].form, form);
                assert_eq!(
                    render_failure(mode, &failure),
                    format!(
                        "Input {ordinal} (`{text}`) offers no nonfinal rafsi. Its form `{form}` has only a final role."
                    )
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_final_borrowing_names_the_rule_that_it_fails() {
        for (words, text, example, rule) in [
            (
                &["klama", "martio"][..],
                "martio",
                "klamartio",
                BorrowingShapeRule::NoInitialRafsiContinuation,
            ),
            (
                &["klama", "sparipeastru"],
                "sparipeastru",
                "klasparipeastru",
                BorrowingShapeRule::NoVowelHiatus,
            ),
        ] {
            let failure = refusal(JvozbaMode::Lujvo, words);
            let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
                panic!("{words:?}: {failure:?}");
            };
            let [group] = summary.groups() else {
                panic!("{words:?}: {summary:?}");
            };
            assert_eq!(group.rule, FailedRule::FinalBorrowingShape { rule });
            // Two evaluated spellings, and diagnosis adds nothing.
            assert_eq!((group.count, summary.evaluated_spellings()), (2, 2));
            assert!(group.same_piece);
            assert_eq!(group.witness.spelling.as_deref(), Some(example));
            let piece = group.witness.piece.as_ref().unwrap();
            assert_eq!((piece.input.ordinal, piece.input.text.as_str()), (2, text));
            assert_eq!(
                render_failure(JvozbaMode::Lujvo, &failure),
                format!(
                    "Input 2 (`{text}`) cannot serve as the final fu'ivla in either spelling. For example, in `{example}` it fails the rule that {}.",
                    rule.description()
                )
            );
        }
        // The same words build in the other order, and as a whole word.
        for (words, word) in [
            (&["martio", "klama"][..], "martio'ykla"),
            (&["norykarncau", "klama"], "norykarncau'ykla"),
            (&["klama", "norykarncau"], "klanorykarncau"),
            (&["-r", "tos", "-r", "mabru"], "tosymabru"),
        ] {
            assert_eq!(build(JvozbaMode::Lujvo, words).unwrap().word, word);
        }
    }

    /// A last piece writes no link, so its witness link is empty. The text
    /// names the link that the piece prescribed. No build reaches this rule
    /// today, so the test builds the witness by hand.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_prescribed_final_link_names_the_prescribed_hyphen() {
        let witness = new!(FailureWitness {
            spelling: Some("klatosy".to_owned()),
            piece: Some(new!(WitnessPiece {
                input: new!(FailedInput {
                    ordinal: 2,
                    text: "tos".to_owned(),
                    source: None,
                }),
                form: "tos".to_owned(),
                role: RafsiFormKind::Cvc,
                link: String::new(),
                neighbour: None,
            })),
            failure: new!(CandidateFailure::Recognition {
                rejection: new!(PlanRejection::PrescribedFinalLink {
                    prescribed: BondingHyphen::Y,
                }),
            }),
        });
        let clause = witness_clause(
            JvozbaMode::Lujvo,
            FailedRule::PrescribedFinalLink {
                prescribed: BondingHyphen::Y,
            },
            &witness,
        );
        assert_eq!(clause.subject, "Input 2 (`tos`)");
        assert_eq!(
            clause.predicate,
            "keeps the written link `y` after `tos`, but the last piece has no joint"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_left_body_failure_names_its_neighbour() {
        let failure = refusal(JvozbaMode::Lujvo, &["-r", "kla", "onji"]);
        let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
            panic!("{failure:?}");
        };
        let [group] = summary.groups() else {
            panic!("{summary:?}");
        };
        assert_eq!(
            group.rule,
            FailedRule::LeftProduction {
                failure: new!(LeftFailure {
                    role: RafsiFormKind::Ccv,
                    rule: LeftRule::Body,
                }),
            }
        );
        assert_eq!(group.count, 1);
        assert_eq!(
            render_failure(JvozbaMode::Lujvo, &failure),
            "Input 1 (`kla`) fails the CCV body rule before `onji` in `klaonji`."
        );
    }

    /// A group of several refusals states only what its rule and its one
    /// common piece prove. The middle input `onji` has the forms `onji` and
    /// `onj`, so the neighbour of the failed joint differs between the
    /// spellings, and only the example names it. A single spelling keeps
    /// every detail.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_group_names_a_varying_detail_only_in_its_example() {
        for (mode, words, expected) in [
            (
                JvozbaMode::Lujvo,
                &["-r", "kla", "onji", "-r", "kla"][..],
                "Input 1 (`kla`) fails the CCV body rule in either spelling. For example, in `klaonji'ykla` it fails the CCV body rule before `onji`.",
            ),
            (
                JvozbaMode::Cmevla,
                &["-r", "kla", "onji", "klama"],
                "Input 1 (`kla`) cannot join its form to the next piece without a `y` link in either spelling. For example, in `klaonji'yklam` it cannot join `kla` to `onji` without a `y` link.",
            ),
            // The controls: one spelling each, with `onji` and with `onj`.
            (
                JvozbaMode::Lujvo,
                &["-r", "kla", "-r", "onji", "-r", "kla"],
                "Input 1 (`kla`) fails the CCV body rule before `onji` in `klaonji'ykla`.",
            ),
            (
                JvozbaMode::Lujvo,
                &["-r", "kla", "-r", "onj", "-r", "kla"],
                "Input 1 (`kla`) fails the CCV body rule before `onj` in `klaonjykla`.",
            ),
        ] {
            let failure = refusal(mode, words);
            assert_eq!(render_failure(mode, &failure), expected, "{words:?}");
        }
        // The group of the first case names `onji` in one spelling and
        // `onj` in the other.
        let failure = refusal(JvozbaMode::Lujvo, &["-r", "kla", "onji", "-r", "kla"]);
        let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
            panic!("{failure:?}");
        };
        let [group] = summary.groups() else {
            panic!("{summary:?}");
        };
        assert_eq!((group.count, group.same_piece), (2, true));
    }

    /// A group is about one piece only when every refusal names that same
    /// piece. Two pieces of one input differ, and two refusals that name no
    /// piece have nothing in common.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_refusals_of_one_piece_share_a_piece() {
        let witness = || {
            new!(FailureWitness {
                spelling: Some("klakla".to_owned()),
                piece: None,
                failure: new!(CandidateFailure::AddedS),
            })
        };
        let same_piece = |pieces: &[Option<usize>]| {
            let mut log = RejectionLog::new();
            for piece in pieces {
                log.record(FailedRule::AddedS, *piece, witness);
            }
            let groups = log.into_data().groups;
            let [group] = &groups[..] else {
                panic!("{groups:?}");
            };
            assert_eq!(group.count, pieces.len());
            group.same_piece
        };
        assert!(same_piece(&[Some(1), Some(1), Some(1)]));
        // Two pieces of one dictionary lujvo come from one input.
        assert!(!same_piece(&[Some(1), Some(2)]));
        assert!(!same_piece(&[Some(1), Some(1), Some(2)]));
        assert!(!same_piece(&[None, None]));
        assert!(!same_piece(&[None]));
        assert!(!same_piece(&[Some(1), None]));
    }

    /// Switched contexts without a role can name different pieces. Then the
    /// summary names one of them only as an example.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn switched_contexts_of_different_pieces_name_one_only_as_an_example() {
        let witness = |ordinal: usize, text: &str| {
            new!(FailureWitness {
                spelling: None,
                piece: Some(new!(WitnessPiece {
                    input: new!(FailedInput {
                        ordinal,
                        text: text.to_owned(),
                        source: None,
                    }),
                    form: "mib".to_owned(),
                    role: RafsiFormKind::Cvc,
                    link: String::new(),
                    neighbour: None,
                })),
                failure: new!(CandidateFailure::NoRoleAtPosition {
                    final_position: true,
                    offered: vec![new!(OfferedForm {
                        form: "mib".to_owned(),
                        roles: vec![RafsiFormKind::Cvc],
                    })],
                }),
            })
        };
        let render = |pieces: &[(usize, usize, &str)]| {
            let mut log = RejectionLog::new();
            for (piece, ordinal, text) in pieces {
                log.record(FailedRule::NoRoleAtPosition, Some(*piece), || {
                    witness(*ordinal, text)
                });
            }
            render_summary(JvozbaMode::Lujvo, &log.into_summary().unwrap())
        };
        assert_eq!(
            render(&[(1, 2, "mi"), (1, 2, "mi")]),
            "Input 2 (`mi`) has no form for its position after a kept form was switched."
        );
        assert_eq!(
            render(&[(1, 2, "mi"), (2, 3, "do")]),
            "In all 2 switched contexts, a piece has no form for its position after a kept form was switched. For example, input 2 (`mi`) has no form for its position after a kept form was switched."
        );
    }

    /// `k` copies of `klama` and a final `mi`. The last row offers only
    /// `mib`, which cannot end a lujvo. The preflight counts 256
    /// placements for each of the 9 pieces at `k = 8`, and the position
    /// test runs only after it passes.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_position_test_runs_after_the_preflight_limits() {
        let dictionary = jbotci_dictionary_data::english();
        let mut words = vec!["klama"; 8];
        words.push("mi");
        let raw = inputs(&words);
        let within = |max_placements| {
            build_best_jvozba_detailed_within(
                JvozbaMode::Lujvo,
                dictionary,
                &raw,
                new!(JvozbaBuildLimits {
                    max_pieces: 9,
                    max_placements,
                    max_spelling_letters: 256,
                }),
                &CancellationToken::never(),
            )
        };
        assert!(matches!(
            within(2303),
            Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::Placements,
                limit: 2303,
                ..
            })
        ));
        let Err(JvozbaError::Rejected { failure, .. }) = within(2304) else {
            panic!("2304 placements");
        };
        let data!(JvozbaFailure::NoRoleAtPosition { input, offered, .. }) = failure.as_data()
        else {
            panic!("{failure:?}");
        };
        assert_eq!((input.ordinal, input.text.as_str()), (9, "mi"));
        assert_eq!(offered[0].form, "mib");
    }

    /// The `klama` growth family of the design: `k` copies of `klama` and a
    /// final `mi`. Each `klama` row offers `kla` and `klam`, and the `mi` row
    /// offers only `mib`. The row pre-scan reads `2k+1` roles, and the
    /// request makes no selection call and no diagnosis pass. On main the
    /// evaluation and the diagnosis each made `2^(k+1)-1` selection calls.
    /// The control ends with `klama` instead, and the same counters see its
    /// selections and its word.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_klama_growth_family_reads_each_role_once_and_selects_nothing() {
        let dictionary = jbotci_dictionary_data::english();
        for k in [1usize, 2, 4, 8] {
            for last in ["mi", "klama"] {
                let mut words = vec!["klama"; k];
                words.push(last);
                let raw = inputs(&words);
                let _ = crate::kept_joints::take_diagnosis_passes();
                let (result, work) = jbotci_morphology::with_realization_work(|| {
                    build_best_jvozba_detailed(
                        JvozbaMode::Lujvo,
                        dictionary,
                        &raw,
                        &CancellationToken::never(),
                    )
                });
                let diagnosis = crate::kept_joints::take_diagnosis_passes();
                if last == "mi" {
                    let Err(JvozbaError::Rejected { failure, .. }) = result else {
                        panic!("k={k}: {result:?}");
                    };
                    let data!(JvozbaFailure::NoRoleAtPosition { input, .. }) = failure.as_data()
                    else {
                        panic!("k={k}: {failure:?}");
                    };
                    assert_eq!(input.ordinal, k + 1);
                    assert_eq!(work.inspected_roles, 2 * k + 1, "k={k}");
                    assert_eq!(work.selection_calls, 0, "k={k}");
                    assert_eq!(diagnosis, 0, "k={k}");
                } else {
                    assert_eq!(result.unwrap().word, "kla".repeat(k + 1));
                    assert!(work.inspected_roles > 2 * k + 1, "k={k}: {work:?}");
                    assert!(work.selection_calls > k + 1, "k={k}: {work:?}");
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_kept_form_with_a_role_it_cannot_take_is_refused_before_the_search() {
        let dictionary = jbotci_dictionary_data::english();
        let index = |word| {
            dictionary
                .lookup_word_index(&LookupKey::from_stored(word))
                .unwrap()
        };
        let pieces = [
            ExpandedInput::KeptRafsi(new!(KeptRafsi {
                role: RafsiFormKind::Extended {
                    kind: jbotci_morphology::ExtendedRafsiKind::BrivlaHead,
                },
                form: "sel".to_owned(),
                source: Some(index("se")),
                hyphen_after: Some(BondingHyphen::ApostropheY),
            })),
            ExpandedInput::DictionaryWord(index("klama")),
        ];
        let raw = inputs(&["selbroda", "klama"]);
        let context = new!(WitnessContext {
            dictionary,
            raw_inputs: &raw,
            origins: &[0, 1],
            inputs: &pieces,
        });
        let error = build_candidate_lists(
            JvozbaMode::Lujvo,
            &context,
            &RafsiSpellingSession::new(&CancellationToken::never()),
        )
        .unwrap_err();
        let JvozbaError::Rejected { failure, .. } = &error else {
            panic!("{error:?}");
        };
        let data!(JvozbaFailure::KeptRoleRejected { input, form, role }) = failure.as_data() else {
            panic!("{error:?}");
        };
        assert_eq!(
            (input.ordinal, input.text.as_str(), input.source.as_deref()),
            (1, "selbroda", Some("se"))
        );
        assert_eq!(form, "sel");
        assert_eq!(
            *role,
            RafsiFormKind::Extended {
                kind: jbotci_morphology::ExtendedRafsiKind::BrivlaHead,
            }
        );
        assert_eq!(
            error.to_string(),
            "Input 1 (`selbroda`) keeps the form `sel` as an extended brivla rafsi, a role that this form cannot take."
        );
    }

    /// Each spelling of `bangu` before `iu` fails the stress rule of its
    /// own role, so the summary has one group for each role. The group
    /// counts add up to the evaluated spellings.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mixed_reasons_give_one_group_each_and_their_counts_add_up() {
        for (words, per_group) in [
            (&["-r", "kla", "bangu", "-r", "iu"][..], 1),
            (&["klama", "bangu", "-r", "iu"], 2),
        ] {
            let failure = refusal(JvozbaMode::Lujvo, words);
            let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
                panic!("{words:?}: {failure:?}");
            };
            let roles = summary
                .groups()
                .iter()
                .map(|group| match group.rule {
                    FailedRule::RightProduction { failure }
                        if failure.rule == PieceRule::StressContext =>
                    {
                        (failure.role, group.count)
                    }
                    other => panic!("{words:?}: {other:?}"),
                })
                .collect::<Vec<_>>();
            assert_eq!(
                roles,
                [
                    (RafsiFormKind::Cvc, per_group),
                    (RafsiFormKind::DiphthongCvv, per_group),
                    (RafsiFormKind::Long, per_group),
                ],
                "{words:?}"
            );
            assert_eq!(
                summary
                    .groups()
                    .iter()
                    .map(|group| group.count)
                    .sum::<usize>(),
                summary.evaluated_spellings()
            );
            assert_eq!(summary.evaluated_spellings(), 3 * per_group);
        }
        assert_eq!(
            render_failure(
                JvozbaMode::Lujvo,
                &refusal(JvozbaMode::Lujvo, &["-r", "kla", "bangu", "-r", "iu"])
            ),
            "No spelling of these inputs is a valid lujvo. The spellings fail these rules: \
             1 of 3: input 2 (`bangu`) fails the stress rule of a CVC rafsi after `kla` in `klabanyiu`; \
             1 of 3: input 2 (`bangu`) fails the stress rule of a CVV rafsi after `kla` in `klabauiu`; \
             1 of 3: input 2 (`bangu`) fails the stress rule of a long rafsi after `kla` in `klabangyiu`."
        );
        // A word with refused spellings still builds when a later spelling
        // is valid.
        assert_eq!(
            build(JvozbaMode::Lujvo, &["gerku", "-r", "ognji"])
                .unwrap()
                .word,
            "gery'ognji"
        );
    }

    /// `klaklama` decomposes into `kla` and `klam`, and both name `klama`.
    /// The witness names the typed input once, with its source, and the
    /// neighbour is the other piece of the same input.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_decomposed_input_with_repeated_sources_is_named_once() {
        let failure = refusal(JvozbaMode::Lujvo, &["klaklama", "-r", "iu"]);
        let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
            panic!("{failure:?}");
        };
        let [group] = summary.groups() else {
            panic!("{summary:?}");
        };
        let piece = group.witness.piece.as_ref().unwrap();
        assert_eq!(
            (
                piece.input.ordinal,
                piece.input.text.as_str(),
                piece.input.source.as_deref(),
                piece.form.as_str(),
                piece.neighbour.as_deref(),
            ),
            (1, "klaklama", Some("klama"), "klam", Some("kla"))
        );
        assert_eq!(
            render_failure(JvozbaMode::Lujvo, &failure),
            "Input 1 (`klaklama`) fails the stress rule of a long rafsi after `kla` in `klaklamyiu`."
        );
    }

    /// A refused build that is cancelled before or during its work ends
    /// with `Interrupted`, never with a partial summary.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cancelled_refusal_reports_the_interruption() {
        let dictionary = jbotci_dictionary_data::english();
        let raw = inputs(&["klama", "martio"]);
        let (counting, checks) = CancellationToken::counting();
        assert!(matches!(
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &raw, &counting),
            Err(JvozbaError::Rejected { .. })
        ));
        let checks = checks.load(std::sync::atomic::Ordering::SeqCst);
        assert!(checks > 1);
        // A trip after load `n` cancels load `n + 1`, so every load after
        // the first one that the token makes can stop the build.
        let step = (checks / 64).max(1);
        for trip in (1..checks).step_by(step).chain([checks - 1]) {
            let token = CancellationToken::trip_after_checks(trip);
            assert_eq!(
                build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &raw, &token),
                Err(JvozbaError::Interrupted),
                "trip after {trip} of {checks} checks"
            );
        }
    }
}
