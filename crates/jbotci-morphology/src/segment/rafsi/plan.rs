//! Immutable intended boundaries for construction and local joint diagnosis.

use super::name::NameJointConvention;
use super::*;
use crate::lujvo::SingleWordFailure;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RafsiDomain {
    Brivla,
    DirectName,
}

#[invariant(*start < *body_end && *body_end <= *hyphen_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RafsiLayout {
    pub start: usize,
    pub body_end: usize,
    pub hyphen_end: usize,
    pub kind: RafsiFormKind,
    pub constraint: NameHyphenConstraint,
}

/// The parts that one piece contributes to a plan: its rafsi, then its
/// hyphen when it writes one.
#[invariant(matches!(rafsi, crate::LujvoPart::Rafsi(_)))]
#[invariant(hyphen.as_ref().is_none_or(|hyphen| matches!(hyphen, crate::LujvoPart::Hyphen(_))))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RafsiPieceParts {
    pub rafsi: crate::LujvoPart,
    pub hyphen: Option<crate::LujvoPart>,
}

impl RafsiLayout {
    /// The parts of this piece over `phonemes`, or `None` when a part is not
    /// canonical phoneme text. `RafsiPlan::parts` joins these parts, so a
    /// caller that decides one piece at a time reads the same parts.
    #[requires(self.hyphen_end <= phonemes.len())]
    #[ensures(ret.as_ref().is_none_or(|parts| parts.hyphen.is_some() == (self.body_end != self.hyphen_end)))]
    pub fn parts(&self, phonemes: &[char]) -> Option<RafsiPieceParts> {
        let rafsi = rafsi_part(phonemes, self.start, self.body_end)?;
        let hyphen = if self.body_end != self.hyphen_end {
            Some(hyphen_part(phonemes, self.body_end, self.hyphen_end)?)
        } else {
            None
        };
        Some(new!(RafsiPieceParts { rafsi, hyphen }))
    }
}

#[invariant(pieces.len() >= 2)]
#[invariant(pieces.first().is_some_and(|piece| piece.start == 0))]
#[invariant(pieces.last().is_some_and(|piece| piece.hyphen_end == phonemes.len()))]
#[invariant(pieces.windows(2).all(|pair| pair[0].hyphen_end == pair[1].start))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RafsiPlan<'a> {
    pub phonemes: &'a [char],
    pub pieces: &'a [RafsiLayout],
    pub domain: RafsiDomain,
}

impl<'a> RafsiPlan<'a> {
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|parts| parts.len() >= self.pieces.len()))]
    pub fn parts(&self) -> Option<Vec<crate::LujvoPart>> {
        let mut parts = Vec::with_capacity(self.pieces.len() * 2);
        for piece in self.pieces {
            let data!(RafsiPieceParts { rafsi, hyphen }) = piece.parts(self.phonemes)?.into_data();
            parts.push(rafsi);
            parts.extend(hyphen);
        }
        Some(parts)
    }

    #[requires(index < self.pieces.len())]
    #[ensures(ret.start == self.pieces[index].start && ret.body_end == self.pieces[index].body_end)]
    pub fn context(&self, index: usize) -> RafsiContext<'a> {
        let piece = &self.pieces[index];
        let last = index + 1 == self.pieces.len();
        let usage = match (self.domain, last) {
            (RafsiDomain::DirectName, true) => RafsiUse::NameFinal,
            (RafsiDomain::DirectName, false) => RafsiUse::NameNonFinal,
            (RafsiDomain::Brivla, true) => RafsiUse::FinalCore,
            (RafsiDomain::Brivla, false) => {
                let final_suffix = &self.phonemes[piece.hyphen_end..];
                if index + 2 == self.pieces.len()
                    && let [_, _, _] = final_suffix
                    && is_unaccented_short_final_rafsi_slice(
                        NucleusIndex::new(final_suffix).read(),
                        0,
                        final_suffix.len(),
                    )
                {
                    RafsiUse::StressedBeforeShortFinal
                } else {
                    RafsiUse::Initial
                }
            }
        };
        new!(RafsiContext {
            phonemes: self.phonemes,
            start: piece.start,
            body_end: piece.body_end,
            hyphen_end: piece.hyphen_end,
            usage
        })
    }

    #[requires(index + 1 < self.pieces.len())]
    #[ensures(true)]
    pub fn diagnose_joint(
        &self,
        index: usize,
        session: &RafsiRecognitionSession<'a, '_>,
    ) -> Result<JointDecision<'a>, crate::MorphologyError> {
        self.diagnose_joint_with_name_convention(index, NameJointConvention::Construction, session)
    }

    #[requires(index + 1 < self.pieces.len())]
    #[ensures(true)]
    fn diagnose_joint_with_name_convention(
        &self,
        index: usize,
        convention: NameJointConvention,
        session: &RafsiRecognitionSession<'a, '_>,
    ) -> Result<JointDecision<'a>, crate::MorphologyError> {
        let constraint = self.pieces[index].constraint;
        let decision = session.join_rafsi_in_context(
            &self.context(index),
            self.pieces[index].kind,
            &self.context(index + 1),
            self.pieces[index + 1].kind,
            constraint,
            convention,
        )?;
        if self.domain == RafsiDomain::Brivla
            && let NameHyphenConstraint::Prescribed { hyphen: prescribed } = constraint
            && let data!(JointDecision::Joined { hyphen, .. }) = decision.as_data()
            && *hyphen != prescribed
        {
            return Ok(new!(JointDecision::ContextFailure {
                reason: new!(JointContextFailure::Prescription {
                    prescribed,
                    actual: *hyphen
                })
            }));
        }
        Ok(decision)
    }
}

#[invariant(parts.len() >= 2)]
#[invariant(parts.first().is_some_and(|part| part.context.start == 0))]
#[expensive_invariant(parts.windows(2).all(|pair| pair[0].context.hyphen_end == pair[1].context.start && std::ptr::eq(pair[0].context.phonemes, pair[1].context.phonemes)))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecognizedRafsiPlan<'a> {
    domain: RafsiDomain,
    parts: Vec<RecognizedRafsi<'a>>,
}

impl<'a> RecognizedRafsiPlan<'a> {
    #[requires(true)]
    #[ensures(true)]
    pub fn domain(&self) -> RafsiDomain {
        self.domain
    }

    #[requires(true)]
    #[ensures(ret.len() >= 2)]
    pub fn parts(&self) -> &[RecognizedRafsi<'a>] {
        &self.parts
    }
}

/// A joint that a plan could not make. The two variants keep the
/// switch-authorizing classification of [`JointDecision`]: a block is local
/// to the left form, and a context failure is not.
#[invariant(::Blocked { .. } => true)]
#[invariant(::ContextFailure { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JointRefusal {
    Blocked { reason: JointBlockReason },
    ContextFailure { reason: JointContextFailure },
}

/// One part of the intended layout of a plan: the body of a piece, or the
/// link that the piece writes after its body.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanPartKind {
    Body,
    Link,
}

/// A part that the whole-word parse returned, as a character range.
#[invariant(*start < *end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedPart {
    pub kind: PlanPartKind,
    pub start: usize,
    pub end: usize,
}

/// Why a complete spelling does not carry its intended plan. Offsets are
/// character offsets in the spelling, and `piece` and `index` are layout
/// indexes into [`RafsiPlan::pieces`].
#[invariant(::PartMismatch { expected_start, expected_end, actual, .. } => expected_start < expected_end && actual.is_none_or(|actual| actual.start == *expected_start))]
#[invariant(::ExtraPart { .. } => true)]
#[invariant(::PrescribedFinalLink { .. } => true)]
#[invariant(::WrongWordKind { domain, actual } => match domain {
    RafsiDomain::Brivla => *actual != crate::WordKind::Lujvo,
    RafsiDomain::DirectName => *actual != crate::WordKind::Cmevla,
})]
#[invariant(::Joint { .. } => true)]
#[invariant(::NotOneWord { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanRejection {
    /// The last piece carries the prescribed link `prescribed`. A link
    /// after the last piece has no joint to bond.
    PrescribedFinalLink { prescribed: BondingHyphen },
    /// The joint after piece `index` fails.
    Joint { index: usize, refusal: JointRefusal },
    /// The spelling is not one bare word.
    NotOneWord { failure: SingleWordFailure },
    /// The spelling is one word of the `actual` kind, and the domain needs
    /// another kind.
    WrongWordKind {
        domain: RafsiDomain,
        actual: crate::WordKind,
    },
    /// The parse of the spelling divides it differently from the plan. The
    /// first difference is at the `part` of `piece`, which the plan puts at
    /// `expected_start..expected_end`. `actual` is the part that the parse
    /// gave there, or `None` when the parse had no more parts.
    PartMismatch {
        piece: usize,
        part: PlanPartKind,
        expected_start: usize,
        expected_end: usize,
        actual: Option<ParsedPart>,
    },
    /// The parse has a part after the last piece of the plan.
    ExtraPart { part: ParsedPart },
}

/// Whole-word validity never substitutes for the intended roles and boundaries.
#[requires(true)]
#[ensures(true)]
pub fn recognize_rafsi_plan<'a>(
    plan: &RafsiPlan<'a>,
    cancellation: &CancellationToken,
) -> Result<Option<RecognizedRafsiPlan<'a>>, crate::MorphologyError> {
    let session = RafsiSpellingSession::new(cancellation);
    Ok(
        recognize_plan_with_name_convention(plan, NameJointConvention::Construction, &session)?
            .ok(),
    )
}

impl RafsiSpellingSession<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub fn recognize_plan<'a>(
        &self,
        plan: &RafsiPlan<'a>,
    ) -> Result<Option<RecognizedRafsiPlan<'a>>, crate::MorphologyError> {
        Ok(self.recognize_plan_detailed(plan)?.ok())
    }

    /// The same recognition as [`Self::recognize_plan`], with the first rule
    /// that rejects the plan. The outer error is only an interruption.
    #[requires(true)]
    #[ensures(ret.as_ref().is_err_and(|error| error.is_interrupted()) || ret.is_ok())]
    pub fn recognize_plan_detailed<'a>(
        &self,
        plan: &RafsiPlan<'a>,
    ) -> Result<Result<RecognizedRafsiPlan<'a>, PlanRejection>, crate::MorphologyError> {
        recognize_plan_with_name_convention(plan, NameJointConvention::Construction, self)
    }
}

#[requires(true)]
#[ensures(match &ret { Ok(Ok(recognized)) => recognized.parts.len() == plan.pieces.len(), _ => true })]
fn recognize_plan_with_name_convention<'a>(
    plan: &RafsiPlan<'a>,
    convention: NameJointConvention,
    spelling: &RafsiSpellingSession<'_>,
) -> Result<Result<RecognizedRafsiPlan<'a>, PlanRejection>, crate::MorphologyError> {
    if let NameHyphenConstraint::Prescribed { hyphen } = plan.pieces.last().unwrap().constraint {
        return Ok(Err(new!(PlanRejection::PrescribedFinalLink {
            prescribed: hyphen
        })));
    }
    let cancellation = spelling.cancellation();
    let session = spelling.for_plan(plan.phonemes);
    let mut parts = Vec::with_capacity(plan.pieces.len());
    for index in 0..plan.pieces.len() - 1 {
        let decision = plan.diagnose_joint_with_name_convention(index, convention, &session)?;
        let evidence = match decision.into_data() {
            data!(JointDecision::Joined { evidence, .. }) => evidence,
            data!(JointDecision::Blocked { reason }) => {
                return Ok(Err(new!(PlanRejection::Joint {
                    index,
                    refusal: JointRefusal::Blocked { reason },
                })));
            }
            data!(JointDecision::ContextFailure { reason }) => {
                return Ok(Err(new!(PlanRejection::Joint {
                    index,
                    refusal: JointRefusal::ContextFailure { reason },
                })));
            }
        };
        let evidence = evidence.into_data();
        parts.push(evidence.left);
        if index + 2 == plan.pieces.len() {
            parts.push(evidence.right);
        }
    }
    let spelling = plan.phonemes.iter().collect::<String>();
    let word = match crate::lujvo::single_bare_word_detailed_with_cache(
        &spelling,
        cancellation,
        Some(session.shared_cache()),
    )? {
        Ok(word) => word,
        Err(failure) => return Ok(Err(new!(PlanRejection::NotOneWord { failure }))),
    };
    match plan.domain {
        RafsiDomain::DirectName if word.kind() != crate::WordKind::Cmevla => {
            return Ok(Err(new!(PlanRejection::WrongWordKind {
                domain: plan.domain,
                actual: word.kind(),
            })));
        }
        RafsiDomain::Brivla => {
            let Some(parsed) = word.lujvo_parts() else {
                return Ok(Err(new!(PlanRejection::WrongWordKind {
                    domain: plan.domain,
                    actual: word.kind(),
                })));
            };
            if let Some(rejection) = first_part_difference(plan, parsed) {
                return Ok(Err(rejection));
            }
        }
        _ => {}
    }
    Ok(Ok(new!(RecognizedRafsiPlan {
        domain: plan.domain,
        parts
    })))
}

/// The first place where the parsed lujvo parts differ from the plan.
///
/// The parts are compared in order, each body and each link as one part.
/// A parsed body is compared in canonical spelling, and a link as written.
/// Each parsed part has text, so each part advances the offset by its own
/// length, and the offsets stay those of the spelling.
#[bityzba::expensive_requires(parsed.iter().all(|part| match part {
    crate::LujvoPart::Rafsi(phonemes) => !crate::canonicalize_text(phonemes.as_str()).is_empty(),
    crate::LujvoPart::Hyphen(phonemes) => !phonemes.as_str().is_empty(),
}), "every parsed part has text")]
#[ensures(ret.is_none_or(|rejection| matches!(rejection.as_data(), data!(PlanRejection::PartMismatch { .. }) | data!(PlanRejection::ExtraPart { .. }))))]
fn first_part_difference(
    plan: &RafsiPlan<'_>,
    parsed: &[crate::LujvoPart],
) -> Option<PlanRejection> {
    let mut actual = parsed.iter();
    // The parsed parts tile the spelling, so each one starts where the
    // previous one ended.
    let mut offset = 0;
    let mut next_part = |offset: &mut usize| {
        actual.next().map(|part| {
            let (kind, text) = match part {
                crate::LujvoPart::Rafsi(phonemes) => (
                    PlanPartKind::Body,
                    crate::canonicalize_text(phonemes.as_str()),
                ),
                crate::LujvoPart::Hyphen(phonemes) => {
                    (PlanPartKind::Link, phonemes.as_str().to_owned())
                }
            };
            // The part constructor refuses an empty range, so an empty part
            // cannot skew the later offsets.
            let start = *offset;
            let end = start + text.chars().count();
            *offset = end;
            (new!(ParsedPart { kind, start, end }), text)
        })
    };
    for (index, piece) in plan.pieces.iter().enumerate() {
        let expected = [
            (PlanPartKind::Body, piece.start, piece.body_end),
            (PlanPartKind::Link, piece.body_end, piece.hyphen_end),
        ];
        for (part, expected_start, expected_end) in expected {
            if expected_start == expected_end {
                continue;
            }
            let found = next_part(&mut offset);
            let matches = found.as_ref().is_some_and(|(found, text)| {
                found.kind == part
                    && text
                        .chars()
                        .eq(plan.phonemes[expected_start..expected_end].iter().copied())
            });
            if !matches {
                return Some(new!(PlanRejection::PartMismatch {
                    piece: index,
                    part,
                    expected_start,
                    expected_end,
                    actual: found.map(|(found, _)| found),
                }));
            }
        }
    }
    next_part(&mut offset).map(|(part, _)| new!(PlanRejection::ExtraPart { part }))
}

impl RecognizedRafsiPlan<'_> {
    /// This name uses the already recognized brivla base with its own word end.
    #[requires(self.domain == RafsiDomain::Brivla)]
    #[ensures(true)]
    pub fn accepts_added_s(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<bool, crate::MorphologyError> {
        let mut name = self.parts[0].context.phonemes.iter().collect::<String>();
        name.push('s');
        Ok(crate::lujvo::single_bare_word(&name, cancellation)?
            .is_some_and(|word| word.kind() == crate::WordKind::Cmevla))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plan `tos·y·mabru`: a CVC with a `y` link and a final gismu.
    #[requires(true)]
    #[ensures(ret.0.len() == 9 && ret.1.len() == 2)]
    fn tosymabru() -> (Vec<char>, [RafsiLayout; 2]) {
        (
            "tosymabru".chars().collect(),
            [
                new!(RafsiLayout {
                    start: 0,
                    body_end: 3,
                    hyphen_end: 4,
                    kind: RafsiFormKind::Cvc,
                    constraint: NameHyphenConstraint::Prescribed {
                        hyphen: BondingHyphen::Y
                    }
                }),
                new!(RafsiLayout {
                    start: 4,
                    body_end: 9,
                    hyphen_end: 9,
                    kind: RafsiFormKind::FinalGismu,
                    constraint: NameHyphenConstraint::Generated
                }),
            ],
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn rafsi_part(text: &str) -> crate::LujvoPart {
        crate::LujvoPart::Rafsi(crate::Phonemes::from_canonical(text.to_owned()).unwrap())
    }

    #[requires(true)]
    #[ensures(true)]
    fn link_part(text: &str) -> crate::LujvoPart {
        crate::LujvoPart::Hyphen(crate::Phonemes::from_canonical(text.to_owned()).unwrap())
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn part_comparison_names_the_first_difference_with_its_offset() {
        let (phonemes, pieces) = tosymabru();
        let plan = new!(RafsiPlan {
            phonemes: phonemes.as_slice(),
            pieces: pieces.as_slice(),
            domain: RafsiDomain::Brivla
        });
        let mismatch = |piece, part, expected_start, expected_end, actual| {
            Some(new!(PlanRejection::PartMismatch {
                piece,
                part,
                expected_start,
                expected_end,
                actual,
            }))
        };
        let parsed = |kind, start, end| Some(new!(ParsedPart { kind, start, end }));
        // The same parts.
        assert_eq!(
            first_part_difference(
                &plan,
                &[rafsi_part("tos"), link_part("y"), rafsi_part("mabru")]
            ),
            None
        );
        // The parse has no `y`: the body `mabru` stands where the link was.
        assert_eq!(
            first_part_difference(&plan, &[rafsi_part("tos"), rafsi_part("mabru")]),
            mismatch(
                0,
                PlanPartKind::Link,
                3,
                4,
                parsed(PlanPartKind::Body, 3, 8)
            )
        );
        // A different link.
        assert_eq!(
            first_part_difference(
                &plan,
                &[rafsi_part("tos"), link_part("r"), rafsi_part("mabru")]
            ),
            mismatch(
                0,
                PlanPartKind::Link,
                3,
                4,
                parsed(PlanPartKind::Link, 3, 4)
            )
        );
        // A different first body.
        assert_eq!(
            first_part_difference(
                &plan,
                &[rafsi_part("tob"), link_part("y"), rafsi_part("mabru")]
            ),
            mismatch(
                0,
                PlanPartKind::Body,
                0,
                3,
                parsed(PlanPartKind::Body, 0, 3)
            )
        );
        // The parse ends before the last body.
        assert_eq!(
            first_part_difference(&plan, &[rafsi_part("tos"), link_part("y")]),
            mismatch(1, PlanPartKind::Body, 4, 9, None)
        );
        // One extra part after the plan.
        assert_eq!(
            first_part_difference(
                &plan,
                &[
                    rafsi_part("tos"),
                    link_part("y"),
                    rafsi_part("mabru"),
                    rafsi_part("lo"),
                ]
            ),
            Some(new!(PlanRejection::ExtraPart {
                part: new!(ParsedPart {
                    kind: PlanPartKind::Body,
                    start: 9,
                    end: 11
                })
            }))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn detailed_recognition_reports_each_plan_exit() {
        let token = CancellationToken::never();
        let session = RafsiSpellingSession::new(&token);
        let (phonemes, pieces) = tosymabru();
        let plan = new!(RafsiPlan {
            phonemes: phonemes.as_slice(),
            pieces: pieces.as_slice(),
            domain: RafsiDomain::Brivla
        });
        // Success, and the old projection agrees.
        assert!(session.recognize_plan_detailed(&plan).unwrap().is_ok());
        assert!(session.recognize_plan(&plan).unwrap().is_some());

        // A link after the last piece.
        let final_link = [
            pieces[0].clone(),
            new!(RafsiLayout {
                start: 4,
                body_end: 8,
                hyphen_end: 9,
                kind: RafsiFormKind::Long,
                constraint: NameHyphenConstraint::Prescribed {
                    hyphen: BondingHyphen::Y
                }
            }),
        ];
        let final_link_phonemes = "tosymabry".chars().collect::<Vec<_>>();
        let rejection = session
            .recognize_plan_detailed(&new!(RafsiPlan {
                phonemes: final_link_phonemes.as_slice(),
                pieces: final_link.as_slice(),
                domain: RafsiDomain::Brivla
            }))
            .unwrap()
            .unwrap_err();
        assert!(matches!(
            rejection.as_data(),
            data!(PlanRejection::PrescribedFinalLink {
                prescribed: BondingHyphen::Y
            })
        ));
        assert!(
            session
                .recognize_plan(&new!(RafsiPlan {
                    phonemes: final_link_phonemes.as_slice(),
                    pieces: final_link.as_slice(),
                    domain: RafsiDomain::Brivla
                }))
                .unwrap()
                .is_none()
        );

        // In the name domain a final gismu cannot end the word, so the
        // first joint refuses its right context.
        let rejection = session
            .recognize_plan_detailed(&new!(RafsiPlan {
                phonemes: phonemes.as_slice(),
                pieces: pieces.as_slice(),
                domain: RafsiDomain::DirectName
            }))
            .unwrap()
            .unwrap_err();
        assert_eq!(
            rejection,
            new!(PlanRejection::Joint {
                index: 0,
                refusal: JointRefusal::ContextFailure {
                    reason: new!(JointContextFailure::RightProduction {
                        failure: RafsiFailure::FinalContext
                    })
                }
            })
        );

        // `tos` + `mabru` with no link: the joint passes, but the spelling
        // `tosmabru` reads as two words, `to` and `smabru`.
        let joined = [
            new!(RafsiLayout {
                start: 0,
                body_end: 3,
                hyphen_end: 3,
                kind: RafsiFormKind::Cvc,
                constraint: NameHyphenConstraint::Generated
            }),
            new!(RafsiLayout {
                start: 3,
                body_end: 8,
                hyphen_end: 8,
                kind: RafsiFormKind::FinalGismu,
                constraint: NameHyphenConstraint::Generated
            }),
        ];
        let joined_phonemes = "tosmabru".chars().collect::<Vec<_>>();
        let rejection = session
            .recognize_plan_detailed(&new!(RafsiPlan {
                phonemes: joined_phonemes.as_slice(),
                pieces: joined.as_slice(),
                domain: RafsiDomain::Brivla
            }))
            .unwrap()
            .unwrap_err();
        let data!(PlanRejection::NotOneWord { failure }) = rejection.as_data() else {
            panic!("tosmabru: {rejection:?}");
        };
        assert!(
            matches!(
                failure.as_data(),
                data!(crate::lujvo::SingleWordFailure::UnitCount {
                    count: 2,
                    first_unit_end: 2,
                })
            ),
            "{failure:?}"
        );

        // A cancelled session reports the interruption, not a refusal.
        let source = jbotci_interrupt::CancellationSource::new();
        source.cancel();
        let cancelled = source.token();
        let session = RafsiSpellingSession::new(&cancelled);
        assert!(
            session
                .recognize_plan_detailed(&plan)
                .is_err_and(|error| error.is_interrupted())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn name_reading_omits_only_the_initial_rn_hyphen_before_r() {
        for (left, kind, written, right, right_kind, reading, construction) in [
            (
                "bau",
                RafsiFormKind::DiphthongCvv,
                "",
                "rok",
                RafsiFormKind::Cvc,
                true,
                false,
            ),
            (
                "bau",
                RafsiFormKind::DiphthongCvv,
                "n",
                "rok",
                RafsiFormKind::Cvc,
                true,
                true,
            ),
            (
                "bau",
                RafsiFormKind::DiphthongCvv,
                "",
                "baj",
                RafsiFormKind::Cvc,
                false,
                false,
            ),
            (
                "klam",
                RafsiFormKind::Long,
                "",
                "rakt",
                RafsiFormKind::Long,
                false,
                false,
            ),
            (
                "spageti",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                "",
                "rakt",
                RafsiFormKind::Long,
                false,
                false,
            ),
            (
                "ku'ark",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "",
                "rakt",
                RafsiFormKind::Long,
                false,
                false,
            ),
            (
                "sel",
                RafsiFormKind::Cvc,
                "y",
                "baj",
                RafsiFormKind::Cvc,
                false,
                false,
            ),
            (
                "sel",
                RafsiFormKind::Cvc,
                "",
                "baj",
                RafsiFormKind::Cvc,
                true,
                true,
            ),
        ] {
            let spelling = format!("{left}{written}{right}");
            let chars = spelling.chars().collect::<Vec<_>>();
            let start = left.len() + written.len();
            let pieces = [
                new!(RafsiLayout {
                    start: 0,
                    body_end: left.len(),
                    hyphen_end: start,
                    kind,
                    constraint: NameHyphenConstraint::Generated
                }),
                new!(RafsiLayout {
                    start,
                    body_end: chars.len(),
                    hyphen_end: chars.len(),
                    kind: right_kind,
                    constraint: NameHyphenConstraint::Generated
                }),
            ];
            let plan = new!(RafsiPlan {
                phonemes: chars.as_slice(),
                pieces: pieces.as_slice(),
                domain: RafsiDomain::DirectName
            });
            assert_eq!(
                recognize_plan_with_name_convention(
                    &plan,
                    NameJointConvention::Reading,
                    &RafsiSpellingSession::new(&CancellationToken::never()),
                )
                .unwrap()
                .is_ok(),
                reading,
                "read {spelling}"
            );
            assert_eq!(
                recognize_rafsi_plan(&plan, &CancellationToken::never())
                    .unwrap()
                    .is_some(),
                construction,
                "build {spelling}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn added_s_uses_exact_brivla_roles_in_every_final_column() {
        let rows = [
            ("sel", RafsiFormKind::Cvc, ["", "y", "y'"]),
            ("cla", RafsiFormKind::Ccv, ["", "!", "!"]),
            ("bau", RafsiFormKind::DiphthongCvv, ["r", "!", "!"]),
            ("co'a", RafsiFormKind::ApostropheCvv, ["r", "!", "!"]),
            ("klam", RafsiFormKind::Long, ["y", "y", "y'"]),
            ("bajr", RafsiFormKind::Long, ["y", "y", "y'"]),
            (
                "spageti",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                ["'y", "'y", "'y'"],
            ),
            (
                "ku'ark",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                ["y", "y", "y'"],
            ),
            (
                "barbekei",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                ["y", "y", "y'"],
            ),
        ];
        for (left_text, left_kind, hyphens) in rows {
            for (right_text, right_kind, column) in [
                ("kla", RafsiFormKind::Ccv, 0),
                ("bau", RafsiFormKind::DiphthongCvv, 0),
                ("co'a", RafsiFormKind::ApostropheCvv, 0),
                ("klama", RafsiFormKind::FinalGismu, 0),
                ("spageti", RafsiFormKind::FinalFuhivla, 1),
                ("iismu", RafsiFormKind::FinalFuhivla, 1),
                ("enri", RafsiFormKind::FinalFuhivla, 2),
            ] {
                let expected = hyphens[column];
                let hyphen = if expected == "!" {
                    "'y"
                } else if matches!(
                    left_kind,
                    RafsiFormKind::DiphthongCvv | RafsiFormKind::ApostropheCvv
                ) && right_kind == RafsiFormKind::Ccv
                {
                    ""
                } else {
                    expected
                };
                let word = format!("{left_text}{hyphen}{right_text}");
                let chars = word.chars().collect::<Vec<_>>();
                let right_start = left_text.len() + hyphen.len();
                let pieces = [
                    new!(RafsiLayout {
                        start: 0,
                        body_end: left_text.len(),
                        hyphen_end: right_start,
                        kind: left_kind,
                        constraint: NameHyphenConstraint::Generated
                    }),
                    new!(RafsiLayout {
                        start: right_start,
                        body_end: chars.len(),
                        hyphen_end: chars.len(),
                        kind: right_kind,
                        constraint: NameHyphenConstraint::Generated
                    }),
                ];
                let plan = new!(RafsiPlan {
                    phonemes: chars.as_slice(),
                    pieces: pieces.as_slice(),
                    domain: RafsiDomain::Brivla
                });
                let token = CancellationToken::never();
                let result = recognize_rafsi_plan(&plan, &token)
                    .unwrap()
                    .filter(|base| base.accepts_added_s(&token).unwrap());
                if expected == "!" {
                    assert!(result.is_none(), "{word}: {result:?}");
                } else {
                    let base = result.unwrap_or_else(|| panic!("{word}"));
                    assert_eq!(base.parts()[0].kind(), left_kind, "{word}");
                    assert_eq!(base.parts()[1].kind(), right_kind, "{word}");
                    assert_eq!(base.parts()[1].stress(), None);
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_added_s_base_cannot_split_a_pinned_borrowing_stem() {
        let chars = "spageti'yspagei".chars().collect::<Vec<_>>();
        let pieces = [
            new!(RafsiLayout {
                start: 0,
                body_end: 7,
                hyphen_end: 9,
                kind: RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead
                },
                constraint: NameHyphenConstraint::Generated
            }),
            new!(RafsiLayout {
                start: 9,
                body_end: chars.len(),
                hyphen_end: chars.len(),
                kind: RafsiFormKind::FinalFuhivla,
                constraint: NameHyphenConstraint::Generated
            }),
        ];
        let plan = new!(RafsiPlan {
            phonemes: chars.as_slice(),
            pieces: pieces.as_slice(),
            domain: RafsiDomain::Brivla
        });
        assert!(
            recognize_rafsi_plan(&plan, &CancellationToken::never())
                .unwrap()
                .is_none_or(|base| !base.accepts_added_s(&CancellationToken::never()).unwrap())
        );
        assert!(matches!(
            plan.diagnose_joint(
                0,
                &RafsiRecognitionSession::new(&chars, &CancellationToken::never())
            )
            .unwrap()
            .as_data(),
            data!(JointDecision::ContextFailure { reason })
                if matches!(reason.as_data(), data!(JointContextFailure::RightProduction { .. }))
        ));
    }
}
