//! Enumerate complete proposed spellings before recognizing any joint.

use super::name::canonical_name_joint;
use super::*;
use std::collections::VecDeque;

#[invariant(candidate.permitted_roles().contains(kind))]
#[derive(Debug)]
pub struct RafsiSelection<'a, S> {
    pub candidate: &'a RafsiCandidate<S>,
    pub kind: RafsiFormKind,
}

/// The visitor sees the complete suffix and the source of every chosen form.
#[requires(true)]
#[ensures(true)]
pub fn visit_rafsi_realizations<S, E: From<crate::MorphologyError>>(
    mode: crate::LujvoBuildMode,
    choices: &[Vec<RafsiCandidate<S>>],
    cancellation: &CancellationToken,
    mut visitor: impl FnMut(&RafsiPlan<'_>, &[RafsiSelection<'_, S>]) -> Result<(), E>,
) -> Result<(), E> {
    if choices.len() < 2 {
        return Ok(());
    }
    select_forms(mode, choices, &mut Vec::new(), cancellation, &mut visitor)
}

#[requires(true)]
#[ensures(true)]
fn select_forms<'a, S, E: From<crate::MorphologyError>>(
    mode: crate::LujvoBuildMode,
    choices: &'a [Vec<RafsiCandidate<S>>],
    selected: &mut Vec<RafsiSelection<'a, S>>,
    cancellation: &CancellationToken,
    visitor: &mut impl FnMut(&RafsiPlan<'_>, &[RafsiSelection<'_, S>]) -> Result<(), E>,
) -> Result<(), E> {
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted.into());
    }
    if let Some((choices, rest)) = choices.split_first() {
        for candidate in choices {
            for &kind in candidate.permitted_roles() {
                let final_piece = rest.is_empty();
                let permitted = match kind {
                    RafsiFormKind::FinalGismu | RafsiFormKind::FinalFuhivla => final_piece,
                    RafsiFormKind::NameFuhivlaStem => {
                        final_piece && mode == crate::LujvoBuildMode::Cmevla
                    }
                    RafsiFormKind::Extended { .. } => !final_piece,
                    RafsiFormKind::Cvc | RafsiFormKind::Long => {
                        !final_piece || mode == crate::LujvoBuildMode::Cmevla
                    }
                    _ => true,
                };
                if !permitted {
                    continue;
                }
                selected.push(new!(RafsiSelection { candidate, kind }));
                select_forms(mode, rest, selected, cancellation, visitor)?;
                selected.pop();
            }
        }
        return Ok(());
    }
    let final_kind = selected.last().unwrap().kind;
    let domain = if mode == crate::LujvoBuildMode::Cmevla
        && matches!(
            final_kind,
            RafsiFormKind::Cvc | RafsiFormKind::Long | RafsiFormKind::NameFuhivlaStem
        ) {
        RafsiDomain::DirectName
    } else {
        RafsiDomain::Brivla
    };
    realize_suffix(
        selected,
        selected.len(),
        domain,
        &mut VecDeque::new(),
        &mut vec![BondingHyphen::None; selected.len()],
        cancellation,
        visitor,
    )
}

#[requires(!selected.is_empty() && remaining <= selected.len() && hyphens.len() == selected.len())]
#[ensures(true)]
fn realize_suffix<S, E: From<crate::MorphologyError>>(
    selected: &[RafsiSelection<'_, S>],
    remaining: usize,
    domain: RafsiDomain,
    suffix: &mut VecDeque<char>,
    hyphens: &mut [BondingHyphen],
    cancellation: &CancellationToken,
    visitor: &mut impl FnMut(&RafsiPlan<'_>, &[RafsiSelection<'_, S>]) -> Result<(), E>,
) -> Result<(), E> {
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted.into());
    }
    if remaining == 0 {
        let mut start = 0;
        let pieces = selected
            .iter()
            .zip(hyphens.iter())
            .map(|(selection, hyphen)| {
                let body_end = start + selection.candidate.as_text().chars().count();
                let hyphen_end = body_end + hyphen.as_str().len();
                let piece = new!(RafsiLayout {
                    start,
                    body_end,
                    hyphen_end,
                    kind: selection.kind,
                    constraint: selection.candidate.constraint()
                });
                start = hyphen_end;
                piece
            })
            .collect::<Vec<_>>();
        let plan = new!(RafsiPlan {
            phonemes: suffix.make_contiguous(),
            pieces: pieces.as_slice(),
            domain
        });
        // One charge per assembled spelling. The cell is unset outside the
        // jvozba refusal test, so this call does nothing there.
        #[cfg(any(test, feature = "lujvo_search_counter"))]
        crate::lujvo::charge_lujvo_search();
        return visitor(&plan, selected);
    }
    let index = remaining - 1;
    let final_piece = remaining == selected.len();
    let choices = if final_piece {
        vec![BondingHyphen::None]
    } else if let NameHyphenConstraint::Prescribed { hyphen } =
        selected[index].candidate.constraint()
    {
        vec![hyphen]
    } else {
        generated_hyphens(selected, index, domain, suffix.make_contiguous())
    };
    for hyphen in choices {
        hyphens[index] = hyphen;
        let previous_len = suffix.len();
        for value in hyphen.as_str().chars().rev() {
            suffix.push_front(value);
        }
        for value in selected[index].candidate.as_text().chars().rev() {
            suffix.push_front(value);
        }
        realize_suffix(
            selected,
            index,
            domain,
            suffix,
            hyphens,
            cancellation,
            visitor,
        )?;
        while suffix.len() > previous_len {
            suffix.pop_front();
        }
    }
    Ok(())
}

/// These are proposals. The contextual recognizer still proves each occurrence.
#[requires(index + 1 < selected.len() && !right_suffix.is_empty())]
#[ensures(!ret.is_empty())]
fn generated_hyphens<S>(
    selected: &[RafsiSelection<'_, S>],
    index: usize,
    domain: RafsiDomain,
    right_suffix: &[char],
) -> Vec<BondingHyphen> {
    let left = &selected[index];
    let right = &selected[index + 1];
    let Some(joint) = canonical_name_joint(
        left.kind,
        right.kind,
        index == 0,
        left.candidate.as_text().chars().next_back().unwrap(),
        right_suffix,
        || rafsi_onset(right_suffix, 0),
    ) else {
        // No ordinary ending can separate this short form from an extended form.
        // Keep its actual unhyphenated spelling for the blocked-joint diagnosis.
        return vec![BondingHyphen::None];
    };
    let hyphen = joint.hyphen();
    if domain == RafsiDomain::Brivla
        && left.kind == RafsiFormKind::Cvc
        && hyphen == BondingHyphen::None
    {
        // A real extended lookahead or word-start exclusion can require Y.
        vec![BondingHyphen::None, BondingHyphen::Y]
    } else if index == 0
        && selected.len() == 2
        && right.kind == RafsiFormKind::Ccv
        && matches!(
            left.kind,
            RafsiFormKind::DiphthongCvv | RafsiFormKind::ApostropheCvv
        )
    {
        vec![BondingHyphen::None]
    } else {
        vec![hyphen]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn realization_keeps_the_full_plan_and_every_source() {
        let choices = [
            ("lefm", RafsiFormKind::Long),
            ("bajr", RafsiFormKind::Long),
            ("ban", RafsiFormKind::Cvc),
            ("bau", RafsiFormKind::DiphthongCvv),
            ("onji", RafsiFormKind::FinalFuhivla),
        ]
        .into_iter()
        .enumerate()
        .map(|(source, (text, kind))| {
            vec![
                RafsiCandidate::propose(
                    text.to_owned(),
                    vec![kind],
                    source,
                    RafsiOrigin::Kept,
                    NameHyphenConstraint::Generated,
                )
                .unwrap(),
            ]
        })
        .collect::<Vec<_>>();
        let mut witnessed = false;
        visit_rafsi_realizations::<_, crate::MorphologyError>(
            crate::LujvoBuildMode::Lujvo,
            &choices,
            &CancellationToken::never(),
            |plan, selected| {
                assert_eq!(
                    selected
                        .iter()
                        .map(|selection| *selection.candidate.source())
                        .collect::<Vec<_>>(),
                    vec![0, 1, 2, 3, 4]
                );
                let spelling = plan.phonemes.iter().collect::<String>();
                if spelling == "lefmybajrybanybauonji" {
                    assert!(matches!(
                        plan.diagnose_joint(
                            1,
                            &RafsiRecognitionSession::new(
                                plan.phonemes,
                                &CancellationToken::never()
                            )
                        )?
                        .as_data(),
                        data!(JointDecision::Joined { .. })
                    ));
                    assert!(matches!(
                        plan.diagnose_joint(
                            3,
                            &RafsiRecognitionSession::new(
                                plan.phonemes,
                                &CancellationToken::never()
                            )
                        )?
                        .as_data(),
                        data!(JointDecision::Blocked { .. })
                    ));
                    assert!(recognize_rafsi_plan(plan, &CancellationToken::never())?.is_none());
                    witnessed = true;
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(witnessed);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn realization_selects_the_name_domain_from_the_actual_final_role() {
        for (right, kind, expected, added_s) in [
            ("enr", RafsiFormKind::NameFuhivlaStem, "sely'enr", false),
            ("kla", RafsiFormKind::Ccv, "selkla", true),
        ] {
            let choices = vec![
                vec![
                    RafsiCandidate::propose(
                        "sel".to_owned(),
                        vec![RafsiFormKind::Cvc],
                        (),
                        RafsiOrigin::Pinned,
                        NameHyphenConstraint::Generated,
                    )
                    .unwrap(),
                ],
                vec![
                    RafsiCandidate::propose(
                        right.to_owned(),
                        vec![kind],
                        (),
                        RafsiOrigin::Pinned,
                        NameHyphenConstraint::Generated,
                    )
                    .unwrap(),
                ],
            ];
            let mut found = false;
            visit_rafsi_realizations::<_, crate::MorphologyError>(
                crate::LujvoBuildMode::Cmevla,
                &choices,
                &CancellationToken::never(),
                |plan, _| {
                    if plan.phonemes.iter().copied().eq(expected.chars()) {
                        assert_eq!(plan.domain == RafsiDomain::Brivla, added_s);
                        if added_s {
                            assert!(
                                recognize_rafsi_plan(plan, &CancellationToken::never())?
                                    .unwrap()
                                    .accepts_added_s(&CancellationToken::never())?
                            );
                        } else {
                            assert!(
                                recognize_rafsi_plan(plan, &CancellationToken::never())?.is_some()
                            );
                        }
                        found = true;
                    }
                    Ok(())
                },
            )
            .unwrap();
            assert!(found, "{expected}");
        }
    }
}
