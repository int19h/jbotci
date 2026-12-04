//! Immutable intended boundaries for construction and local joint diagnosis.

use super::name::NameJointConvention;
use super::*;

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
            parts.push(rafsi_part(self.phonemes, piece.start, piece.body_end)?);
            if piece.body_end != piece.hyphen_end {
                parts.push(hyphen_part(
                    self.phonemes,
                    piece.body_end,
                    piece.hyphen_end,
                )?);
            }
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
                        NucleusIndex::new(final_suffix).read(final_suffix),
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
                reason: JointContextFailure::Prescription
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

/// Whole-word validity never substitutes for the intended roles and boundaries.
#[requires(true)]
#[ensures(true)]
pub fn recognize_rafsi_plan<'a>(
    plan: &RafsiPlan<'a>,
    cancellation: &CancellationToken,
) -> Result<Option<RecognizedRafsiPlan<'a>>, crate::MorphologyError> {
    recognize_plan_with_name_convention(plan, NameJointConvention::Construction, cancellation, None)
}

impl RafsiSpellingSession<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub fn recognize_plan<'a>(
        &self,
        plan: &RafsiPlan<'a>,
    ) -> Result<Option<RecognizedRafsiPlan<'a>>, crate::MorphologyError> {
        recognize_plan_with_name_convention(
            plan,
            NameJointConvention::Construction,
            self.cancellation,
            Some(self),
        )
    }
}

#[requires(true)]
#[ensures(true)]
fn recognize_plan_with_name_convention<'a>(
    plan: &RafsiPlan<'a>,
    convention: NameJointConvention,
    cancellation: &CancellationToken,
    spelling: Option<&RafsiSpellingSession<'_>>,
) -> Result<Option<RecognizedRafsiPlan<'a>>, crate::MorphologyError> {
    if !matches!(
        plan.pieces.last().unwrap().constraint,
        NameHyphenConstraint::Generated
    ) {
        return Ok(None);
    }
    let session = spelling.map_or_else(
        || RafsiRecognitionSession::new(plan.phonemes, cancellation),
        |spelling| spelling.for_plan(plan.phonemes),
    );
    let mut parts = Vec::with_capacity(plan.pieces.len());
    for index in 0..plan.pieces.len() - 1 {
        let decision = plan.diagnose_joint_with_name_convention(index, convention, &session)?;
        let data!(JointDecision::Joined { evidence, .. }) = decision.into_data() else {
            return Ok(None);
        };
        let evidence = evidence.into_data();
        parts.push(evidence.left);
        if index + 2 == plan.pieces.len() {
            parts.push(evidence.right);
        }
    }
    let spelling = plan.phonemes.iter().collect::<String>();
    let Some(word) = crate::lujvo::single_bare_word_with_cache(
        &spelling,
        cancellation,
        Some(session.shared_cache()),
    )?
    else {
        return Ok(None);
    };
    match plan.domain {
        RafsiDomain::DirectName if word.kind() != crate::WordKind::Cmevla => return Ok(None),
        RafsiDomain::Brivla => {
            let Some(parsed) = word.lujvo_parts() else {
                return Ok(None);
            };
            let mut actual = parsed.iter();
            for piece in plan.pieces {
                let Some(crate::LujvoPart::Rafsi(phonemes)) = actual.next() else {
                    return Ok(None);
                };
                if !crate::canonicalize_text(phonemes.as_str())
                    .chars()
                    .eq(plan.phonemes[piece.start..piece.body_end].iter().copied())
                {
                    return Ok(None);
                }
                if piece.body_end != piece.hyphen_end {
                    let Some(crate::LujvoPart::Hyphen(phonemes)) = actual.next() else {
                        return Ok(None);
                    };
                    if !phonemes
                        .as_str()
                        .chars()
                        .eq(plan.phonemes[piece.body_end..piece.hyphen_end]
                            .iter()
                            .copied())
                    {
                        return Ok(None);
                    }
                }
            }
            if actual.next().is_some() {
                return Ok(None);
            }
        }
        _ => {}
    }
    Ok(Some(new!(RecognizedRafsiPlan {
        domain: plan.domain,
        parts
    })))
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
                    &CancellationToken::never(),
                    None,
                )
                .unwrap()
                .is_some(),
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
            data!(JointDecision::ContextFailure {
                reason: JointContextFailure::RightProduction
            })
        ));
    }
}
