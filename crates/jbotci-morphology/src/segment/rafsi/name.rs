//! Project name joints compose a BPFK combining rule with a separate link.

use super::*;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOrdinaryShape {
    Cvc,
    Ccv,
    Cvv,
    CvhV,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameLongShape {
    Ccvc,
    Cvcc,
}

#[invariant(::GismuStem => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameFinalKind {
    Ordinary,
    GismuStem { shape: NameLongShape },
    BorrowingStem,
}

#[invariant(::Ordinary => true)]
#[invariant(::Long => true)]
#[invariant(::Extended => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameNonFinalKind {
    Ordinary { shape: NameOrdinaryShape },
    Long { shape: NameLongShape },
    Extended { kind: ExtendedRafsiKind },
}

impl NameNonFinalKind {
    #[requires(start < body_end && body_end <= nuclei.chars.len())]
    #[ensures(true)]
    pub(super) fn from_form_kind(
        kind: RafsiFormKind,
        start: usize,
        body_end: usize,
        nuclei: NucleusLookahead<'_>,
    ) -> Option<Self> {
        Some(match kind {
            RafsiFormKind::Cvc => Self::Ordinary {
                shape: NameOrdinaryShape::Cvc,
            },
            RafsiFormKind::Ccv => Self::Ordinary {
                shape: NameOrdinaryShape::Ccv,
            },
            RafsiFormKind::DiphthongCvv => Self::Ordinary {
                shape: NameOrdinaryShape::Cvv,
            },
            RafsiFormKind::ApostropheCvv => Self::Ordinary {
                shape: NameOrdinaryShape::CvhV,
            },
            RafsiFormKind::Extended { kind } => Self::Extended { kind },
            RafsiFormKind::Long => {
                if !long_rafsi_ends(nuclei, start).contains(&body_end) {
                    return None;
                }
                Self::Long {
                    shape: if initial_pair_chars(nuclei.chars[start], nuclei.chars[start + 1]) {
                        NameLongShape::Ccvc
                    } else {
                        NameLongShape::Cvcc
                    },
                }
            }
            _ => return None,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn form_kind(self) -> RafsiFormKind {
        match self {
            Self::Ordinary { shape } => match shape {
                NameOrdinaryShape::Cvc => RafsiFormKind::Cvc,
                NameOrdinaryShape::Ccv => RafsiFormKind::Ccv,
                NameOrdinaryShape::Cvv => RafsiFormKind::DiphthongCvv,
                NameOrdinaryShape::CvhV => RafsiFormKind::ApostropheCvv,
            },
            Self::Long { .. } => RafsiFormKind::Long,
            Self::Extended { kind } => RafsiFormKind::Extended { kind },
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameEnding {
    None,
    Y,
    ApostropheY,
    R,
    N,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameLink {
    None,
    H,
}

#[invariant(*link == NameLink::None || matches!(ending, NameEnding::Y | NameEnding::ApostropheY))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameJoint {
    pub ending: NameEnding,
    pub link: NameLink,
}

impl NameJoint {
    #[requires(true)]
    #[ensures(true)]
    pub fn hyphen(&self) -> BondingHyphen {
        match (self.ending, self.link) {
            (NameEnding::Y, NameLink::H) => BondingHyphen::YApostrophe,
            (NameEnding::ApostropheY, NameLink::H) => BondingHyphen::ApostropheYApostrophe,
            (NameEnding::Y, _) => BondingHyphen::Y,
            (NameEnding::ApostropheY, _) => BondingHyphen::ApostropheY,
            (NameEnding::R, _) => BondingHyphen::R,
            (NameEnding::N, _) => BondingHyphen::N,
            (NameEnding::None, _) => BondingHyphen::None,
        }
    }
}

#[invariant(::Generated => true)]
#[invariant(::Prescribed => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameHyphenConstraint {
    Generated,
    Prescribed { hyphen: BondingHyphen },
}

#[invariant(context.usage == RafsiUse::NameNonFinal)]
#[invariant(context.body_end <= *core_end && *core_end <= context.hyphen_end)]
#[invariant(context.hyphen_end == *core_end + usize::from(joint.link == NameLink::H))]
#[invariant(context.hyphen_end - context.body_end == joint.hyphen().as_str().len())]
#[invariant((joint.link == NameLink::H) == (matches!(joint.ending, NameEnding::Y | NameEnding::ApostropheY) && *right_onset == RafsiOnset::Nucleus))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameBoundaryProof<'a> {
    pub context: RafsiContext<'a>,
    pub form: NameNonFinalKind,
    pub core_end: usize,
    pub stress: RafsiStressEvidence,
    pub joint: NameJoint,
    pub right_onset: RafsiOnset,
}

/// The source inventory qualifies a borrowing stem separately from this proof.
#[requires(context.usage == RafsiUse::NameNonFinal)]
#[requires(std::ptr::eq(session.phonemes(), context.phonemes))]
#[ensures(true)]
pub(super) fn recognize_name_boundary<'a>(
    context: &RafsiContext<'a>,
    form: NameNonFinalKind,
    session: &RafsiRecognitionSession<'a, '_>,
) -> Result<Option<RecognizedRafsi<'a>>, crate::MorphologyError> {
    let cache = session.cache();
    let cancellation = session.cancellation;
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let chars = context.phonemes;
    let start = context.start;
    let body_end = context.body_end;
    let end = context.hyphen_end;
    if end == chars.len() {
        return Ok(None);
    }
    let nuclei = cache.nuclei();
    let hyphen = if body_end == end {
        BondingHyphen::None
    } else if let Some(hyphen) = recognize_indexed_bonding_hyphen_at(nuclei, body_end)
        && body_end + hyphen.as_str().len() == end
    {
        hyphen
    } else {
        return Ok(None);
    };
    let joint = match hyphen {
        BondingHyphen::None => new!(NameJoint {
            ending: NameEnding::None,
            link: NameLink::None
        }),
        BondingHyphen::Y => new!(NameJoint {
            ending: NameEnding::Y,
            link: NameLink::None
        }),
        BondingHyphen::YApostrophe => new!(NameJoint {
            ending: NameEnding::Y,
            link: NameLink::H
        }),
        BondingHyphen::ApostropheY => new!(NameJoint {
            ending: NameEnding::ApostropheY,
            link: NameLink::None
        }),
        BondingHyphen::ApostropheYApostrophe => new!(NameJoint {
            ending: NameEnding::ApostropheY,
            link: NameLink::H
        }),
        BondingHyphen::R => new!(NameJoint {
            ending: NameEnding::R,
            link: NameLink::None
        }),
        BondingHyphen::N => new!(NameJoint {
            ending: NameEnding::N,
            link: NameLink::None
        }),
    };
    let core_end = end - usize::from(joint.link == NameLink::H);
    let right_onset = indexed_rafsi_onset(nuclei, end);
    if (joint.link == NameLink::H) != (hyphen.is_y_family() && right_onset == RafsiOnset::Nucleus)
        || (joint.link == NameLink::H && optional_rafsi_h_end(nuclei, core_end, chars.len()) != end)
    {
        return Ok(None);
    }
    let mut matched = None;
    for stress in [
        RafsiStressEvidence::UnstressedRule,
        RafsiStressEvidence::StressedRule,
    ] {
        let accepted = match form {
            NameNonFinalKind::Extended {
                kind: ExtendedRafsiKind::BrivlaHead,
            } => {
                joint.ending == NameEnding::ApostropheY
                    && recognize_brivla_rafsi_at(
                        start,
                        body_end,
                        core_end,
                        chars.len(),
                        stress,
                        cache,
                    )
            }
            NameNonFinalKind::Extended {
                kind: ExtendedRafsiKind::FuhivlaOnset,
            } => {
                joint.ending == NameEnding::Y
                    && recognize_fuhivla_rafsi_at(
                        start,
                        body_end,
                        core_end,
                        chars.len(),
                        stress,
                        cache,
                    )
            }
            _ => {
                let body_matches = match form {
                    NameNonFinalKind::Ordinary {
                        shape: NameOrdinaryShape::Cvc,
                    } => cvc_rafsi_end(nuclei, start) == Some(body_end),
                    NameNonFinalKind::Ordinary {
                        shape: NameOrdinaryShape::Ccv,
                    } => ccv_rafsi_end(nuclei, start) == Some(body_end),
                    NameNonFinalKind::Ordinary {
                        shape: NameOrdinaryShape::Cvv,
                    } => {
                        body_end == start + 3
                            && cvv_rafsi_base_ends(nuclei, start).contains(&body_end)
                    }
                    NameNonFinalKind::Ordinary {
                        shape: NameOrdinaryShape::CvhV,
                    } => {
                        body_end == start + 4
                            && cvv_rafsi_base_ends(nuclei, start).contains(&body_end)
                    }
                    NameNonFinalKind::Long { shape } => {
                        long_rafsi_ends(nuclei, start).contains(&body_end)
                            && (shape == NameLongShape::Ccvc)
                                == initial_pair_chars(chars[start], chars[start + 1])
                    }
                    _ => false,
                };
                let uses_y = joint.ending == NameEnding::Y;
                let shape_allows_y = matches!(
                    form,
                    NameNonFinalKind::Long { .. }
                        | NameNonFinalKind::Ordinary {
                            shape: NameOrdinaryShape::Cvc
                        }
                );
                body_matches
                    && if uses_y {
                        shape_allows_y
                            && match stress {
                                RafsiStressEvidence::UnstressedRule => {
                                    y_rafsi_vowel_is_unstressed_in_context(
                                        start,
                                        core_end,
                                        chars.len(),
                                        cache,
                                    )
                                }
                                RafsiStressEvidence::StressedRule => {
                                    stressed_y_rafsi_ends_in_context(start, chars.len(), cache)
                                        .contains(&core_end)
                                }
                            }
                    } else {
                        matches!(
                            joint.ending,
                            NameEnding::None | NameEnding::R | NameEnding::N
                        ) && match stress {
                            RafsiStressEvidence::UnstressedRule => {
                                y_less_rafsi_ends(nuclei, start).contains(&core_end)
                                    && y_less_rafsi_is_unstressed_in_context(
                                        start,
                                        core_end,
                                        chars.len(),
                                        cache,
                                    )
                            }
                            RafsiStressEvidence::StressedRule => {
                                stressed_y_less_rafsi_ends_in_context(start, chars.len(), cache)
                                    .contains(&core_end)
                            }
                        }
                    }
            }
        };
        if accepted {
            matched = Some(stress);
            break;
        }
    }
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let Some(stress) = matched else {
        return Ok(None);
    };
    let kind = form.form_kind();
    Ok(Some(new!(RecognizedRafsi {
        context: context.clone(),
        kind,
        hyphen,
        proof: RafsiProof::NameNonFinal {
            boundary: new!(NameBoundaryProof {
                context: context.clone(),
                form,
                core_end,
                stress,
                joint,
                right_onset
            })
        },
    })))
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum NameJointConvention {
    Construction,
    Reading,
}

#[cfg(test)]
#[requires(left.usage == RafsiUse::NameNonFinal && left.hyphen_end == right.start)]
#[requires(std::ptr::eq(left.phonemes, right.phonemes))]
#[ensures(true)]
fn join_name_rafsi_in_context<'a>(
    left: &RafsiContext<'a>,
    left_kind: RafsiFormKind,
    right: &RafsiContext<'a>,
    right_kind: RafsiFormKind,
    constraint: NameHyphenConstraint,
    cancellation: &CancellationToken,
) -> Result<JointDecision<'a>, crate::MorphologyError> {
    RafsiRecognitionSession::new(left.phonemes, cancellation).join_rafsi_in_context(
        left,
        left_kind,
        right,
        right_kind,
        constraint,
        NameJointConvention::Construction,
    )
}

#[requires(left.usage == RafsiUse::NameNonFinal && left.hyphen_end == right.start)]
#[requires(std::ptr::eq(left.phonemes, right.phonemes))]
#[ensures(true)]
pub(super) fn join_name_with_convention<'a>(
    session: &RafsiRecognitionSession<'a, '_>,
    left: &RafsiContext<'a>,
    left_kind: RafsiFormKind,
    right: &RafsiContext<'a>,
    right_kind: RafsiFormKind,
    constraint: NameHyphenConstraint,
    convention: NameJointConvention,
) -> Result<JointDecision<'a>, crate::MorphologyError> {
    let right_evidence = match session.recognize(right, right_kind)? {
        Ok(evidence) => evidence,
        Err(failure) => {
            return Ok(new!(JointDecision::ContextFailure {
                reason: new!(JointContextFailure::RightProduction { failure })
            }));
        }
    };
    let chars = left.phonemes;
    let Some(joint) = canonical_name_joint(
        left_kind,
        right_kind,
        left.start == 0,
        chars[left.body_end - 1],
        NameRight::Indexed(session.nuclei().slice(right.start, chars.len())),
    ) else {
        return Ok(new!(JointDecision::Blocked {
            reason: new!(JointBlockReason::ExtendedSeparation)
        }));
    };
    let hyphen = joint.hyphen();
    if let NameHyphenConstraint::Prescribed { hyphen: prescribed } = constraint
        && prescribed != hyphen
    {
        return Ok(new!(JointDecision::ContextFailure {
            reason: new!(JointContextFailure::Prescription {
                prescribed,
                actual: hyphen
            })
        }));
    }
    let left_evidence = match session.recognize(left, left_kind)? {
        Ok(evidence) => evidence,
        Err(failure) => {
            return Ok(new!(JointDecision::Blocked {
                reason: new!(JointBlockReason::LeftProduction { failure })
            }));
        }
    };
    // The input convention permits only the omitted initial r/n separator.
    // Required Y/B/F endings still need their complete written joint.
    let omitted_rn = convention == NameJointConvention::Reading
        && hyphen == BondingHyphen::N
        && chars[right.start] == 'r'
        && left_evidence.hyphen == BondingHyphen::None
        && constraint == NameHyphenConstraint::Generated;
    if left_evidence.hyphen != hyphen && !omitted_rn {
        return Ok(new!(JointDecision::Blocked {
            reason: new!(JointBlockReason::NameHyphen {
                required: hyphen,
                actual: left_evidence.hyphen
            })
        }));
    }
    Ok(new!(JointDecision::Joined {
        hyphen: left_evidence.hyphen,
        evidence: new!(JointEvidence {
            left: left_evidence,
            right: right_evidence
        })
    }))
}

/// The spelling and its onset always come from the same view.
#[invariant(::Indexed(_) => true)]
#[invariant(::Raw(_) => true)]
pub(super) enum NameRight<'a> {
    Indexed(NucleusLookahead<'a>),
    Raw(&'a [char]),
}

impl<'a> NameRight<'a> {
    #[requires(true)]
    #[ensures(true)]
    fn chars(&self) -> &'a [char] {
        match self {
            Self::Indexed(view) => view.chars,
            Self::Raw(chars) => chars,
        }
    }

    #[requires(!self.chars().is_empty())]
    #[ensures(true)]
    fn onset(&self) -> RafsiOnset {
        match self {
            Self::Indexed(view) => indexed_rafsi_onset(*view, 0),
            Self::Raw(chars) => rafsi_onset(chars, 0),
        }
    }
}

/// The matrix chooses a spelling. Recognition supplies its grammatical proof.
#[requires(!right.chars().is_empty())]
#[ensures(true)]
pub(super) fn canonical_name_joint(
    left_kind: RafsiFormKind,
    right_kind: RafsiFormKind,
    initial: bool,
    left_last: char,
    right: NameRight<'_>,
) -> Option<NameJoint> {
    let right_suffix = right.chars();
    // Use the BPFK initial-rafsi separation rule documented at join_brivla_pieces.
    let extended_right = matches!(
        right_kind,
        RafsiFormKind::Extended { .. }
            | RafsiFormKind::NameFuhivlaStem
            | RafsiFormKind::FinalFuhivla
    );
    let ending = match left_kind {
        RafsiFormKind::Cvc => {
            let a = left_last;
            let b = right_suffix[0];
            let needs_y = extended_right
                || consonant_pair_class(a, b) == Some(ConsonantPairClass::Forbidden)
                || (a == 'n'
                    && matches!(
                        right_suffix.get(..2),
                        Some(['t', 's' | 'c'] | ['d', 'z' | 'j'])
                    ));
            if needs_y {
                NameEnding::Y
            } else {
                NameEnding::None
            }
        }
        RafsiFormKind::Long
        | RafsiFormKind::Extended {
            kind: ExtendedRafsiKind::FuhivlaOnset,
        } => NameEnding::Y,
        RafsiFormKind::Extended {
            kind: ExtendedRafsiKind::BrivlaHead,
        } => NameEnding::ApostropheY,
        RafsiFormKind::Ccv | RafsiFormKind::DiphthongCvv | RafsiFormKind::ApostropheCvv
            if extended_right =>
        {
            return None;
        }
        RafsiFormKind::DiphthongCvv | RafsiFormKind::ApostropheCvv if initial => {
            if right_suffix[0] == 'r' {
                NameEnding::N
            } else {
                NameEnding::R
            }
        }
        _ => NameEnding::None,
    };
    Some(new!(NameJoint {
        ending,
        link: if matches!(ending, NameEnding::Y | NameEnding::ApostropheY)
            && right.onset() == RafsiOnset::Nucleus
        {
            NameLink::H
        } else {
            NameLink::None
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn name_joint_uses_each_nonfinal_right_role_and_real_suffix() {
        for (right_text, right_hyphen, right_kind, left_hyphen) in [
            ("sel", "", RafsiFormKind::Cvc, ""),
            ("cla", "", RafsiFormKind::Ccv, ""),
            ("bau", "", RafsiFormKind::DiphthongCvv, ""),
            ("co'a", "", RafsiFormKind::ApostropheCvv, ""),
            ("klam", "y", RafsiFormKind::Long, ""),
            ("bajr", "y", RafsiFormKind::Long, ""),
            (
                "spageti",
                "'y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                "y",
            ),
            (
                "ierxi",
                "'y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                "y",
            ),
            (
                "abniiena",
                "'y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                "y'",
            ),
            (
                "ku'ark",
                "y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
            (
                "ierx",
                "y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
            (
                "abniien",
                "y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y'",
            ),
            (
                "barbekei",
                "y",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
        ] {
            for (left_text, left_kind, ordinary, extended) in [
                ("sel", RafsiFormKind::Cvc, "", "y"),
                ("cla", RafsiFormKind::Ccv, "", "!"),
                ("bau", RafsiFormKind::DiphthongCvv, "r", "!"),
                ("co'a", RafsiFormKind::ApostropheCvv, "r", "!"),
                ("klam", RafsiFormKind::Long, "y", "y"),
                ("bajr", RafsiFormKind::Long, "y", "y"),
                ("frak", RafsiFormKind::Long, "y", "y"),
                ("jimn", RafsiFormKind::Long, "y", "y"),
                (
                    "spageti",
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::BrivlaHead,
                    },
                    "'y",
                    "'y",
                ),
                (
                    "ku'ark",
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::FuhivlaOnset,
                    },
                    "y",
                    "y",
                ),
                (
                    "ierx",
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::FuhivlaOnset,
                    },
                    "y",
                    "y",
                ),
                (
                    "abniien",
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::FuhivlaOnset,
                    },
                    "y",
                    "y",
                ),
                (
                    "barbekei",
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::FuhivlaOnset,
                    },
                    "y",
                    "y",
                ),
            ] {
                let ending = if left_hyphen.is_empty() {
                    ordinary
                } else {
                    extended
                };
                let blocked = ending == "!";
                let ending = if blocked { "'y" } else { ending };
                let link = if ending.contains('y') && left_hyphen == "y'" {
                    "'"
                } else {
                    ""
                };
                let spelling = format!("{ending}{link}");
                let word = format!("{left_text}{spelling}{right_text}{right_hyphen}klam");
                let chars = word.chars().collect::<Vec<_>>();
                let start = left_text.len() + spelling.len();
                let body_end = start + right_text.len();
                let end = body_end + right_hyphen.len();
                let left = new!(RafsiContext {
                    phonemes: chars.as_slice(),
                    start: 0,
                    body_end: left_text.len(),
                    hyphen_end: start,
                    usage: RafsiUse::NameNonFinal
                });
                let right = new!(RafsiContext {
                    phonemes: chars.as_slice(),
                    start,
                    body_end,
                    hyphen_end: end,
                    usage: RafsiUse::NameNonFinal
                });
                let decision = join_name_rafsi_in_context(
                    &left,
                    left_kind,
                    &right,
                    right_kind,
                    NameHyphenConstraint::Generated,
                    &CancellationToken::never(),
                )
                .unwrap();
                if blocked {
                    assert!(
                        matches!(decision.as_data(), data!(JointDecision::Blocked { .. })),
                        "{word}: {decision:?}"
                    );
                    continue;
                }
                let data!(JointDecision::Joined { evidence, .. }) = decision.as_data() else {
                    panic!("{word}: {decision:?}")
                };
                assert_eq!(
                    evidence.left.stress(),
                    Some(RafsiStressEvidence::UnstressedRule),
                    "{word}"
                );
                assert_eq!(evidence.right.kind, right_kind);
                let proof = evidence.left.name_boundary().unwrap();
                assert_eq!(proof.core_end, left_text.len() + ending.len(), "{word}");
                assert_eq!(proof.context.hyphen_end, start);
                assert_eq!(proof.joint.hyphen().as_str(), spelling);
                for prescribed in [
                    BondingHyphen::None,
                    BondingHyphen::Y,
                    BondingHyphen::YApostrophe,
                    BondingHyphen::ApostropheY,
                    BondingHyphen::ApostropheYApostrophe,
                    BondingHyphen::R,
                    BondingHyphen::N,
                ] {
                    let decision = join_name_rafsi_in_context(
                        &left,
                        left_kind,
                        &right,
                        right_kind,
                        NameHyphenConstraint::Prescribed { hyphen: prescribed },
                        &CancellationToken::never(),
                    )
                    .unwrap();
                    if prescribed.as_str() == spelling {
                        assert!(
                            matches!(decision.as_data(), data!(JointDecision::Joined { .. })),
                            "{word}: {decision:?}"
                        );
                    } else {
                        assert!(
                            matches!(
                                decision.as_data(),
                                data!(JointDecision::ContextFailure { reason })
                                    if matches!(reason.as_data(), data!(JointContextFailure::Prescription { .. }))
                            ),
                            "{word}: {decision:?}"
                        );
                    }
                }

                let final_context = new!(RafsiContext {
                    phonemes: chars.as_slice(),
                    start: end,
                    body_end: chars.len(),
                    hyphen_end: chars.len(),
                    usage: RafsiUse::NameFinal
                });
                let decision = join_name_rafsi_in_context(
                    &right,
                    right_kind,
                    &final_context,
                    RafsiFormKind::Long,
                    NameHyphenConstraint::Generated,
                    &CancellationToken::never(),
                )
                .unwrap();
                assert!(
                    matches!(decision.as_data(), data!(JointDecision::Joined { .. })),
                    "{word}: {decision:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn direct_name_role_and_prescription_matrix() {
        // Columns are ordinary, extended consonant/glide, and extended nucleus.
        let rows = [
            ("sel", RafsiFormKind::Cvc, ["", "y", "y'"]),
            ("cla", RafsiFormKind::Ccv, ["", "!", "!"]),
            ("bau", RafsiFormKind::DiphthongCvv, ["r", "!", "!"]),
            ("co'a", RafsiFormKind::ApostropheCvv, ["r", "!", "!"]),
            ("klam", RafsiFormKind::Long, ["y", "y", "y'"]),
            ("bajr", RafsiFormKind::Long, ["y", "y", "y'"]),
            ("lefm", RafsiFormKind::Long, ["y", "y", "y'"]),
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
                "abniien",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                ["y", "y", "y'"],
            ),
            (
                "ierx",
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
        let rights = [
            ("baj", RafsiFormKind::Cvc, 0),
            ("klam", RafsiFormKind::Long, 0),
            ("bajr", RafsiFormKind::Long, 0),
            ("frak", RafsiFormKind::Long, 0),
            ("jimn", RafsiFormKind::Long, 0),
            ("ku'ark", RafsiFormKind::NameFuhivlaStem, 1),
            ("ierx", RafsiFormKind::NameFuhivlaStem, 1),
            ("enr", RafsiFormKind::NameFuhivlaStem, 2),
            ("abniien", RafsiFormKind::NameFuhivlaStem, 2),
        ];
        for (left_text, left_kind, endings) in rows {
            for (right_text, right_kind, column) in rights {
                let expected = endings[column];
                let spelling = if expected == "!" { "'y'" } else { expected };
                let word = format!("{left_text}{spelling}{right_text}");
                let chars = word.chars().collect::<Vec<_>>();
                let body_end = left_text.len();
                let joint_end = body_end + spelling.len();
                let left = new!(RafsiContext {
                    phonemes: chars.as_slice(),
                    start: 0,
                    body_end,
                    hyphen_end: joint_end,
                    usage: RafsiUse::NameNonFinal
                });
                let right = new!(RafsiContext {
                    phonemes: chars.as_slice(),
                    start: joint_end,
                    body_end: chars.len(),
                    hyphen_end: chars.len(),
                    usage: RafsiUse::NameFinal
                });
                let decision = join_name_rafsi_in_context(
                    &left,
                    left_kind,
                    &right,
                    right_kind,
                    NameHyphenConstraint::Generated,
                    &CancellationToken::never(),
                )
                .unwrap();
                if expected == "!" {
                    assert!(
                        matches!(decision.as_data(), data!(JointDecision::Blocked { .. })),
                        "{word}: {decision:?}"
                    );
                    continue;
                }
                let data!(JointDecision::Joined { evidence, hyphen }) = decision.as_data() else {
                    panic!("{word}: {decision:?}")
                };
                assert_eq!(hyphen.as_str(), expected, "{word}");
                let proof = evidence.left.name_boundary().unwrap();
                assert_eq!(
                    proof.core_end,
                    joint_end - usize::from(expected.ends_with('\'')),
                    "{word}"
                );
                assert_eq!(proof.context.hyphen_end, joint_end);
                assert_eq!(proof.right_onset, rafsi_onset(&chars, joint_end));
                assert_eq!(evidence.right.kind, right_kind);
                for prescribed in [
                    BondingHyphen::None,
                    BondingHyphen::Y,
                    BondingHyphen::YApostrophe,
                    BondingHyphen::ApostropheY,
                    BondingHyphen::ApostropheYApostrophe,
                    BondingHyphen::R,
                    BondingHyphen::N,
                ] {
                    let decision = join_name_rafsi_in_context(
                        &left,
                        left_kind,
                        &right,
                        right_kind,
                        NameHyphenConstraint::Prescribed { hyphen: prescribed },
                        &CancellationToken::never(),
                    )
                    .unwrap();
                    if prescribed.as_str() == expected {
                        assert!(
                            matches!(decision.as_data(), data!(JointDecision::Joined { .. })),
                            "{word}: {prescribed:?}"
                        );
                    } else {
                        assert!(
                            matches!(
                                decision.as_data(),
                                data!(JointDecision::ContextFailure { reason })
                                    if matches!(reason.as_data(), data!(JointContextFailure::Prescription { .. }))
                            ),
                            "{word}: {prescribed:?}"
                        );
                    }
                }
            }
        }
    }
}
