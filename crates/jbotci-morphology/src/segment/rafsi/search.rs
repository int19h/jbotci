//! Enumerate complete proposed spellings before recognizing any joint.

use super::name::{NameRight, canonical_name_joint};
use super::*;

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
        SuffixBuffer::for_pieces(selected),
        &mut vec![BondingHyphen::None; selected.len()],
        cancellation,
        visitor,
    )
    .map(drop)
}

/// The letters of the right part of a spelling, filled from the back.
///
/// `select_forms` fixes the pieces before it builds a spelling. So the
/// buffer can hold the longest spelling of those pieces: their letters and a
/// hyphen of at most `MAX_HYPHEN_LETTERS` letters at each joint. A push at
/// the front moves the cursor down by one, and a pop moves it up, so neither
/// moves the letters after the cursor. The letters before the cursor are not
/// part of the suffix.
#[invariant(*cursor <= letters.len())]
#[derive(Debug)]
struct SuffixBuffer {
    letters: Vec<char>,
    cursor: usize,
}

impl SuffixBuffer {
    #[requires(!selected.is_empty())]
    #[ensures(ret.suffix().is_empty())]
    fn for_pieces<S>(selected: &[RafsiSelection<'_, S>]) -> Self {
        let letters = selected
            .iter()
            .map(|selection| selection.candidate.as_text().chars().count())
            .sum::<usize>()
            + MAX_HYPHEN_LETTERS * (selected.len() - 1);
        new!(SuffixBuffer {
            letters: vec![' '; letters],
            cursor: letters,
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.letters.len() - self.cursor)]
    fn suffix(&self) -> &[char] {
        &self.letters[self.cursor..]
    }

    /// Put `text` before the suffix.
    #[requires(text.chars().count() <= self.cursor)]
    #[ensures(ret.suffix().len() == old(self.suffix().len()) + text.chars().count())]
    fn push_front(self, text: &str) -> Self {
        let mut data = self.into_data();
        for value in text.chars().rev() {
            count_recognition_work!(Emission, Emit);
            data.cursor -= 1;
            data.letters[data.cursor] = value;
        }
        Self::from_data(data)
    }

    /// Remove the letters before the last `len` letters of the suffix.
    #[requires(len <= self.suffix().len())]
    #[ensures(ret.suffix().len() == len)]
    fn truncate_front(self, len: usize) -> Self {
        let mut data = self.into_data();
        let cursor = data.letters.len() - len;
        count_recognition_work!(Emission, Emit, (cursor - data.cursor) as u64);
        data.cursor = cursor;
        Self::from_data(data)
    }
}

/// Spell the pieces before `remaining` in front of `suffix` with each choice
/// of hyphens, and give each spelling to `visitor`. The buffer comes back
/// with the suffix that it had.
#[requires(!selected.is_empty() && remaining <= selected.len() && hyphens.len() == selected.len())]
#[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|buffer| buffer.suffix().len() == old(suffix.suffix().len())))]
fn realize_suffix<S, E: From<crate::MorphologyError>>(
    selected: &[RafsiSelection<'_, S>],
    remaining: usize,
    domain: RafsiDomain,
    suffix: SuffixBuffer,
    hyphens: &mut [BondingHyphen],
    cancellation: &CancellationToken,
    visitor: &mut impl FnMut(&RafsiPlan<'_>, &[RafsiSelection<'_, S>]) -> Result<(), E>,
) -> Result<SuffixBuffer, E> {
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
            phonemes: suffix.suffix(),
            pieces: pieces.as_slice(),
            domain
        });
        // One charge per assembled spelling. Outside a budget scope the counter is
        // uncapped and unread; a normal build leaves it off.
        #[cfg(any(test, feature = "lujvo_search_counter"))]
        crate::lujvo::charge_lujvo_search();
        visitor(&plan, selected)?;
        return Ok(suffix);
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
        generated_hyphens(selected, index, domain, suffix.suffix())
    };
    let previous_len = suffix.suffix().len();
    let mut suffix = suffix;
    for hyphen in choices {
        hyphens[index] = hyphen;
        suffix = suffix
            .push_front(hyphen.as_str())
            .push_front(selected[index].candidate.as_text());
        suffix = realize_suffix(
            selected,
            index,
            domain,
            suffix,
            hyphens,
            cancellation,
            visitor,
        )?;
        suffix = suffix.truncate_front(previous_len);
    }
    Ok(suffix)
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
        NameRight::Raw(right_suffix),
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
