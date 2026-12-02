//! Structural name plans. Dictionary source qualification follows this stage.

use super::name::{NameJointConvention, join_name_with_convention};
use super::*;

#[invariant(pieces.len() >= 2)]
#[invariant(pieces.first().is_some_and(|piece| piece.start == 0))]
#[invariant(pieces.last().is_some_and(|piece| piece.hyphen_end == phonemes.len()))]
#[invariant(pieces.windows(2).all(|pair| pair[0].hyphen_end == pair[1].start))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedRafsiPlan {
    pub phonemes: Vec<char>,
    pub pieces: Vec<RafsiLayout>,
    pub domain: RafsiDomain,
}

impl OwnedRafsiPlan {
    #[requires(true)]
    #[ensures(ret.domain == self.domain)]
    pub fn as_plan(&self) -> RafsiPlan<'_> {
        new!(RafsiPlan {
            phonemes: self.phonemes.as_slice(),
            pieces: self.pieces.as_slice(),
            domain: self.domain,
        })
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|parts| parts.len() >= self.pieces.len()))]
    pub fn parts(&self) -> Option<Vec<crate::LujvoPart>> {
        let mut parts = Vec::with_capacity(self.pieces.len() * 2);
        for piece in &self.pieces {
            parts.push(rafsi_part(&self.phonemes, piece.start, piece.body_end)?);
            if piece.body_end != piece.hyphen_end {
                parts.push(hyphen_part(
                    &self.phonemes,
                    piece.body_end,
                    piece.hyphen_end,
                )?);
            }
        }
        Some(parts)
    }
}

/// Recover intended roles from the morphology parser's exact part boundaries.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|plan| plan.as_ref().is_none_or(|plan| plan.domain == RafsiDomain::Brivla)) || ret.is_err())]
pub fn parse_brivla_rafsi_plan(
    text: &str,
    cancellation: &CancellationToken,
) -> Result<Option<OwnedRafsiPlan>, crate::MorphologyError> {
    let Some(word) = crate::lujvo::single_bare_word(text, cancellation)? else {
        return Ok(None);
    };
    let Some(parts) = word.lujvo_parts() else {
        return Ok(None);
    };
    let mut phonemes = Vec::new();
    let mut pieces = Vec::new();
    let mut remaining = parts.iter().peekable();
    while let Some(part) = remaining.next() {
        let crate::LujvoPart::Rafsi(body) = part else {
            return Ok(None);
        };
        let body = crate::canonicalize_text(body.as_str());
        let start = phonemes.len();
        phonemes.extend(body.chars());
        let body_end = phonemes.len();
        let hyphen = if let Some(crate::LujvoPart::Hyphen(text)) = remaining.peek() {
            let text = crate::canonicalize_text(text.as_str());
            let Some(hyphen) = BondingHyphen::from_text(&text) else {
                return Ok(None);
            };
            phonemes.extend(text.chars());
            remaining.next();
            hyphen
        } else {
            BondingHyphen::None
        };
        let ordinary = ordinary_rafsi_form(&body);
        let kind = if remaining.peek().is_none() {
            match ordinary {
                Some(
                    kind @ (RafsiFormKind::Ccv
                    | RafsiFormKind::DiphthongCvv
                    | RafsiFormKind::ApostropheCvv
                    | RafsiFormKind::FinalGismu),
                ) => kind,
                _ => RafsiFormKind::FinalFuhivla,
            }
        } else {
            match hyphen {
                BondingHyphen::ApostropheY | BondingHyphen::ApostropheYApostrophe => {
                    RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::BrivlaHead,
                    }
                }
                BondingHyphen::Y | BondingHyphen::YApostrophe => match ordinary {
                    Some(kind @ (RafsiFormKind::Cvc | RafsiFormKind::Long)) => kind,
                    _ => RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::FuhivlaOnset,
                    },
                },
                _ => {
                    let Some(kind) = ordinary else {
                        return Ok(None);
                    };
                    kind
                }
            }
        };
        pieces.push(new!(RafsiLayout {
            start,
            body_end,
            hyphen_end: phonemes.len(),
            kind,
            constraint: NameHyphenConstraint::Generated,
        }));
    }
    if pieces.len() < 2 {
        return Ok(None);
    }
    let plan = new!(OwnedRafsiPlan {
        phonemes,
        pieces,
        domain: RafsiDomain::Brivla
    });
    // The word parser already proved these joint boundaries. Its input
    // relaxations, such as experimental mz, do not change construction rules.
    let view = plan.as_plan();
    for (index, piece) in plan.pieces.iter().enumerate() {
        if recognize_rafsi_at(&view.context(index), piece.kind, cancellation)?.is_err() {
            return Ok(None);
        }
    }
    Ok(Some(plan))
}

/// A final borrowing span is a proposal until the source layer qualifies it.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|plans| plans.iter().all(|plan| plan.domain == RafsiDomain::DirectName)) || ret.is_err())]
pub fn parse_name_rafsi_plans(
    text: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<OwnedRafsiPlan>, crate::MorphologyError> {
    let text = crate::canonicalize_text(text);
    if !crate::lujvo::single_bare_word(&text, cancellation)?
        .is_some_and(|word| word.kind() == crate::WordKind::Cmevla)
    {
        return Ok(Vec::new());
    }
    let chars = text_chars(&text);
    let mut plans = Vec::new();
    collect_name_plans(&chars, 0, &mut Vec::new(), &mut plans, cancellation)?;
    Ok(plans)
}

#[requires(start < chars.len())]
#[requires(pieces.last().is_none_or(|piece| piece.hyphen_end == start))]
#[ensures(true)]
fn collect_name_plans(
    chars: &[char],
    start: usize,
    pieces: &mut Vec<RafsiLayout>,
    plans: &mut Vec<OwnedRafsiPlan>,
    cancellation: &CancellationToken,
) -> Result<(), crate::MorphologyError> {
    if cancellation.is_cancelled() {
        return Err(crate::MorphologyError::Interrupted);
    }
    let mut proposals = Vec::new();
    if !pieces.is_empty() {
        let kind = if cvc_rafsi_end(chars, start) == Some(chars.len()) {
            RafsiFormKind::Cvc
        } else if long_rafsi_ends(chars, start).contains(&chars.len()) {
            RafsiFormKind::Long
        } else {
            RafsiFormKind::NameFuhivlaStem
        };
        proposals.push(new!(RafsiLayout {
            start,
            body_end: chars.len(),
            hyphen_end: chars.len(),
            kind,
            constraint: NameHyphenConstraint::Generated,
        }));
    }
    let mut ordinary = Vec::new();
    let mut append = |body_end, kind| {
        ordinary.push(new!(RafsiLayout {
            start,
            body_end,
            hyphen_end: body_end,
            kind,
            constraint: NameHyphenConstraint::Generated
        }))
    };
    if let Some(end) = cvc_rafsi_end(chars, start) {
        append(end, RafsiFormKind::Cvc);
    }
    if let Some(end) = ccv_rafsi_end(chars, start) {
        append(end, RafsiFormKind::Ccv);
    }
    for end in cvv_rafsi_base_ends(chars, start) {
        append(
            end,
            if end == start + 3 {
                RafsiFormKind::DiphthongCvv
            } else {
                RafsiFormKind::ApostropheCvv
            },
        );
    }
    for end in long_rafsi_ends(chars, start) {
        append(end, RafsiFormKind::Long);
    }
    for body in ordinary {
        let body_end = body.body_end;
        let kind = body.kind;
        if body_end >= chars.len() {
            continue;
        }
        proposals.push(new!(RafsiLayout {
            start,
            body_end,
            hyphen_end: body_end,
            kind,
            constraint: NameHyphenConstraint::Generated
        }));
        if let Some(hyphen) = recognize_bonding_hyphen_at(chars, body_end) {
            let hyphen_end = body_end + hyphen.as_str().len();
            if hyphen_end < chars.len() {
                proposals.push(new!(RafsiLayout {
                    start,
                    body_end,
                    hyphen_end,
                    kind,
                    constraint: NameHyphenConstraint::Generated
                }));
            }
        }
    }
    for body_end in start + 1..chars.len() {
        let Some(hyphen) = recognize_bonding_hyphen_at(chars, body_end) else {
            continue;
        };
        let kind = match hyphen {
            BondingHyphen::Y | BondingHyphen::YApostrophe => ExtendedRafsiKind::FuhivlaOnset,
            BondingHyphen::ApostropheY | BondingHyphen::ApostropheYApostrophe => {
                ExtendedRafsiKind::BrivlaHead
            }
            _ => continue,
        };
        let hyphen_end = body_end + hyphen.as_str().len();
        let body = chars[start..body_end].iter().collect::<String>();
        if hyphen_end < chars.len()
            && super::candidate::permits_candidate_roles(
                &body,
                &[RafsiFormKind::Extended { kind }],
                RafsiOrigin::Kept,
            )
        {
            proposals.push(new!(RafsiLayout {
                start,
                body_end,
                hyphen_end,
                kind: RafsiFormKind::Extended { kind },
                constraint: NameHyphenConstraint::Generated
            }));
        }
    }
    for proposal in proposals {
        let final_piece = proposal.hyphen_end == chars.len();
        let right = new!(RafsiContext {
            phonemes: chars,
            start,
            body_end: proposal.body_end,
            hyphen_end: proposal.hyphen_end,
            usage: if final_piece {
                RafsiUse::NameFinal
            } else {
                RafsiUse::NameNonFinal
            },
        });
        if recognize_rafsi_at(&right, proposal.kind, cancellation)?.is_err() {
            continue;
        }
        if let Some(previous) = pieces.last() {
            let left = new!(RafsiContext {
                phonemes: chars,
                start: previous.start,
                body_end: previous.body_end,
                hyphen_end: previous.hyphen_end,
                usage: RafsiUse::NameNonFinal
            });
            if !matches!(
                join_name_with_convention(
                    &left,
                    previous.kind,
                    &right,
                    proposal.kind,
                    NameHyphenConstraint::Generated,
                    NameJointConvention::Reading,
                    cancellation
                )?
                .as_data(),
                data!(JointDecision::Joined { .. })
            ) {
                continue;
            }
        }
        let next = proposal.hyphen_end;
        pieces.push(proposal);
        if final_piece {
            let plan = new!(RafsiPlan {
                phonemes: chars,
                pieces: pieces.as_slice(),
                domain: RafsiDomain::DirectName
            });
            if recognize_name_plan(&plan, cancellation)?.is_some() {
                plans.push(new!(OwnedRafsiPlan {
                    phonemes: chars.to_vec(),
                    pieces: pieces.clone(),
                    domain: RafsiDomain::DirectName
                }));
            }
        } else {
            collect_name_plans(chars, next, pieces, plans, cancellation)?;
        }
        pieces.pop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn name_reader_retains_extended_roles_and_final_stem_boundaries() {
        for (left, kind, ending) in [
            ("sel", RafsiFormKind::Cvc, "y"),
            ("klam", RafsiFormKind::Long, "y"),
            ("bajr", RafsiFormKind::Long, "y"),
            ("lefm", RafsiFormKind::Long, "y"),
            (
                "spageti",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                },
                "'y",
            ),
            (
                "ku'ark",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
            (
                "abniien",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
            (
                "ierx",
                RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::FuhivlaOnset,
                },
                "y",
            ),
        ] {
            for (right, link) in [("enr", "'"), ("ierx", ""), ("ku'ark", ""), ("abniien", "'")] {
                let spelling = format!("{left}{ending}{link}{right}");
                let plans = parse_name_rafsi_plans(&spelling, &CancellationToken::never()).unwrap();
                assert!(
                    plans.iter().any(|plan| plan.pieces.len() == 2
                        && plan.pieces[0].kind == kind
                        && plan.pieces[0].body_end == left.len()
                        && plan.pieces[0].hyphen_end == left.len() + ending.len() + link.len()
                        && plan.pieces[1].kind == RafsiFormKind::NameFuhivlaStem),
                    "{spelling}: {plans:?}"
                );
            }
        }
        for word in [
            "selyklama'ybajr",
            "selyjbobau'ybajr",
            "spageti'yklam",
            "baurok",
        ] {
            assert!(
                !parse_name_rafsi_plans(word, &CancellationToken::never())
                    .unwrap()
                    .is_empty(),
                "{word}"
            );
        }
        let plans = parse_name_rafsi_plans("co'a'y'enr", &CancellationToken::never()).unwrap();
        assert!(plans.iter().any(|plan| plan.pieces.len() == 2
            && plan.pieces[0].kind
                == RafsiFormKind::Extended {
                    kind: ExtendedRafsiKind::BrivlaHead,
                }
            && plan.pieces[0].body_end == 4
            && plan.pieces[0].hyphen_end == 7
            && plan.pieces[1].kind == RafsiFormKind::NameFuhivlaStem));
        for word in ["selybaj", "klamrakt", "spagetirakt", "sely'ierx", "selyenr"] {
            assert!(
                parse_name_rafsi_plans(word, &CancellationToken::never())
                    .unwrap()
                    .is_empty(),
                "{word}"
            );
        }
    }
}
