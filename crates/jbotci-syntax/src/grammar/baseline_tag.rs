//! Typed ownership classification for corrected camxes-exp tag-atom runs.
//!
//! The extension route runs before the standard tag alternatives so it can
//! consume a complete adjacent atom run. Completed runs that spell exactly one
//! camxes-standard tense-modal are rejected here and reparsed by the standard
//! route. Every generated product and sum used by the proof is destructured
//! exhaustively and without `..`: any later field or alternative addition must
//! force this proof to be revisited. The accepted cases below mirror the
//! standard modal and composite productions atom for atom, including their
//! optional prefix and trailing-KI structure. Therefore a rejected run has the
//! same first and last token as the standard reparse and consumes the identical
//! extent; free modifiers at an atom-internal extension-only boundary prevent
//! rejection.

use std::sync::Arc;

use bityzba::{contract_trait, invariant, requires};

use super::generated_model::{
    BaselineTermConnectedTenseModalContinuationSyntax, BaselineTermConnectedTenseModalSyntax,
    BaselineTermTenseModalAtomSyntax, BaselineTermTenseModalSyntax,
    ConnectedTenseModalContinuationSyntax, ConnectedTenseModalSyntax, TenseModalAtomSyntax,
    TenseModalBodySyntax, TenseModalSyntax, recovered, view,
};
use super::generated_runtime::OutputRejection;
use view::AsView;
use view::valid;

#[invariant(::Faha => true)]
#[invariant(::Roi => true)]
#[invariant(::Tahe => true)]
#[invariant(::Zaho => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtomKind {
    Bai,
    Caha,
    Cuhe,
    Ki,
    Zi,
    Pu,
    Va,
    Faha { mohi: bool },
    Zeha,
    Veha,
    Viha,
    Roi { fehe: bool, baseline_number: bool },
    Tahe { fehe: bool },
    Zaho { fehe: bool },
    Fiho,
    Fa,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct ClassifiedAtom {
    nahe: bool,
    se: bool,
    kind: AtomKind,
}

impl From<BaselineTermTenseModalAtomSyntax> for TenseModalAtomSyntax {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: BaselineTermTenseModalAtomSyntax) -> Self {
        match value {
            BaselineTermTenseModalAtomSyntax::CompositeTense(value) => Self::CompositeTense(value),
            BaselineTermTenseModalAtomSyntax::FihoTense(value) => Self::FihoTense(value),
            BaselineTermTenseModalAtomSyntax::ModalTense(value) => Self::ModalTense(value),
            BaselineTermTenseModalAtomSyntax::StickyTense(value) => Self::StickyTense(value),
        }
    }
}

impl From<BaselineTermConnectedTenseModalContinuationSyntax>
    for ConnectedTenseModalContinuationSyntax
{
    #[requires(true)]
    #[ensures(true)]
    fn from(value: BaselineTermConnectedTenseModalContinuationSyntax) -> Self {
        let BaselineTermConnectedTenseModalContinuationSyntax {
            connective,
            tense_modal,
        } = value;
        Self {
            connective,
            tense_modal: Arc::new(Arc::unwrap_or_clone(tense_modal).into()),
        }
    }
}

impl From<BaselineTermConnectedTenseModalSyntax> for ConnectedTenseModalSyntax {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: BaselineTermConnectedTenseModalSyntax) -> Self {
        let BaselineTermConnectedTenseModalSyntax {
            first,
            continuations,
        } = value;
        let continuations =
            continuations.mapped(|value| Arc::new(Arc::unwrap_or_clone(value).into()));
        Self {
            first: Arc::new(Arc::unwrap_or_clone(first).into()),
            continuations,
        }
    }
}

impl From<BaselineTermTenseModalSyntax> for TenseModalSyntax {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: BaselineTermTenseModalSyntax) -> Self {
        Self(Arc::new(match value {
            BaselineTermTenseModalSyntax::BaselineTermConnectedTenseModal(value) => {
                TenseModalBodySyntax::ConnectedTenseModal(Arc::new(
                    Arc::unwrap_or_clone(value).into(),
                ))
            }
            BaselineTermTenseModalSyntax::BaselineTermTenseModalAtom(value) => {
                TenseModalBodySyntax::TenseModalAtom(Arc::new(Arc::unwrap_or_clone(value).into()))
            }
        }))
    }
}

#[requires(true)]
#[ensures(true)]
fn map_recovered<T, U>(
    value: recovered::Recovered<T>,
    convert: impl FnOnce(T) -> U,
) -> recovered::Recovered<U> {
    match value {
        recovered::Recovered::Valid(value) => recovered::Recovered::valid(convert(*value)),
        recovered::Recovered::Error(error) => recovered::Recovered::error(error),
        recovered::Recovered::Prefix(prefix) => recovered::Recovered::prefix_boxed(
            prefix.errors.into_vec(),
            Box::new(convert(*prefix.value)),
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_baseline_atom_into_tense_modal_atom(
    value: recovered::BaselineTermTenseModalAtomSyntax,
) -> recovered::TenseModalAtomSyntax {
    match value {
        recovered::BaselineTermTenseModalAtomSyntax::CompositeTense(value) => {
            recovered::TenseModalAtomSyntax::CompositeTense(value)
        }
        recovered::BaselineTermTenseModalAtomSyntax::FihoTense(value) => {
            recovered::TenseModalAtomSyntax::FihoTense(value)
        }
        recovered::BaselineTermTenseModalAtomSyntax::ModalTense(value) => {
            recovered::TenseModalAtomSyntax::ModalTense(value)
        }
        recovered::BaselineTermTenseModalAtomSyntax::StickyTense(value) => {
            recovered::TenseModalAtomSyntax::StickyTense(value)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_baseline_continuation_into_continuation(
    value: recovered::BaselineTermConnectedTenseModalContinuationSyntax,
) -> recovered::ConnectedTenseModalContinuationSyntax {
    let recovered::BaselineTermConnectedTenseModalContinuationSyntax {
        connective,
        tense_modal,
        trailing,
    } = value;
    recovered::ConnectedTenseModalContinuationSyntax {
        connective,
        tense_modal: tense_modal.map(|tense_modal| {
            Arc::new(map_recovered(
                Arc::unwrap_or_clone(tense_modal),
                recovered_baseline_atom_into_tense_modal_atom,
            ))
        }),
        trailing,
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_baseline_connected_into_connected(
    value: recovered::BaselineTermConnectedTenseModalSyntax,
) -> recovered::ConnectedTenseModalSyntax {
    let recovered::BaselineTermConnectedTenseModalSyntax {
        first,
        continuations,
        trailing,
    } = value;
    let continuations = continuations.map(|continuations| {
        continuations.mapped(|value| {
            Arc::new(map_recovered(
                Arc::unwrap_or_clone(value),
                recovered_baseline_continuation_into_continuation,
            ))
        })
    });
    recovered::ConnectedTenseModalSyntax {
        first: first.map(|first| {
            Arc::new(map_recovered(
                Arc::unwrap_or_clone(first),
                recovered_baseline_atom_into_tense_modal_atom,
            ))
        }),
        continuations,
        trailing,
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_baseline_body_into_body(
    value: recovered::BaselineTermTenseModalSyntax,
) -> recovered::TenseModalBodySyntax {
    match value {
        recovered::BaselineTermTenseModalSyntax::BaselineTermConnectedTenseModal(value) => {
            recovered::TenseModalBodySyntax::ConnectedTenseModal(Arc::new(map_recovered(
                Arc::unwrap_or_clone(value),
                recovered_baseline_connected_into_connected,
            )))
        }
        recovered::BaselineTermTenseModalSyntax::BaselineTermTenseModalAtom(value) => {
            recovered::TenseModalBodySyntax::TenseModalAtom(Arc::new(map_recovered(
                Arc::unwrap_or_clone(value),
                recovered_baseline_atom_into_tense_modal_atom,
            )))
        }
    }
}

impl From<recovered::Recovered<recovered::BaselineTermTenseModalSyntax>>
    for recovered::TenseModalSyntax
{
    #[requires(true)]
    #[ensures(true)]
    fn from(value: recovered::Recovered<recovered::BaselineTermTenseModalSyntax>) -> Self {
        Self(
            recovered::RecoveredField::clean(Arc::new(map_recovered(
                value,
                recovered_baseline_body_into_body,
            ))),
            recovered::NodeTrailing::empty(),
        )
    }
}

#[requires(true)]
#[ensures(true)]
fn is_time_property(kind: AtomKind) -> bool {
    matches!(
        kind,
        AtomKind::Roi {
            fehe: false,
            baseline_number: true
        } | AtomKind::Tahe { fehe: false }
            | AtomKind::Zaho { fehe: false }
    )
}

#[requires(true)]
#[ensures(true)]
fn is_space_property(kind: AtomKind) -> bool {
    matches!(
        kind,
        AtomKind::Roi {
            fehe: true,
            baseline_number: true
        } | AtomKind::Tahe { fehe: true }
            | AtomKind::Zaho { fehe: true }
    )
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct BaselineTagRejection;

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct PostNaExtensionTagRejection;

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct NonElidedNaheFihoTagTermRejection;

#[requires(true)]
#[ensures(true)]
fn valid_wf<'tree, K: jbotci_tree::view::SourceKind, V: view::Inspect, S, R, P>(
    value: &view::WithFreeModifiersView<
        view::Slot<V>,
        jbotci_tree::view::Sequence<'tree, S, R, view::Slot<view::FreeModifierSyntaxRef<'tree>>, P>,
    >,
) -> bool
where
    P: jbotci_tree::view::Projection<
            'tree,
            S,
            R,
            View = view::Slot<view::FreeModifierSyntaxRef<'tree>>,
        >,
{
    if K::STRICT {
        return true;
    }
    let view::WithFreeModifiersView {
        value,
        free_modifiers,
    } = *value;
    value.valid().is_some()
        && free_modifiers
            .iter()
            .all(|modifier| modifier.valid().is_some())
}

#[requires(true)]
#[ensures(true)]
fn clean_opt_wf<'tree, K: jbotci_tree::view::SourceKind, V: view::Inspect, S, R, P>(
    field: view::FieldView<
        'tree,
        Option<
            view::WithFreeModifiersView<
                view::Slot<V>,
                jbotci_tree::view::Sequence<
                    'tree,
                    S,
                    R,
                    view::Slot<view::FreeModifierSyntaxRef<'tree>>,
                    P,
                >,
            >,
        >,
    >,
) -> Option<bool>
where
    P: jbotci_tree::view::Projection<
            'tree,
            S,
            R,
            View = view::Slot<view::FreeModifierSyntaxRef<'tree>>,
        >,
{
    if !field.is_clean() {
        return None;
    }
    match field.payload {
        Some(value) if valid_wf::<K, _, _, _, _>(&value) => Some(true),
        Some(_) => None,
        None => Some(false),
    }
}

#[requires(true)]
#[ensures(true)]
fn clean_opt_slot<V: view::Inspect>(
    field: view::FieldView<'_, Option<view::Slot<V>>>,
) -> Option<bool> {
    if !field.is_clean() {
        return None;
    }
    match field.payload {
        Some(slot) if slot.valid().is_some() => Some(true),
        Some(_) => None,
        None => Some(false),
    }
}

#[requires(true)]
#[ensures(true)]
fn exp_number_is_baseline(number: view::ExpNumberSyntaxView<'_>) -> bool {
    let view::ExpNumberSyntaxView {
        first,
        additional,
        trailing,
    } = number;
    trailing.is_empty()
        && additional.is_clean()
        && valid(first).is_some_and(exp_number_atom_is_pa)
        && additional
            .payload
            .iter()
            .all(|atom| valid(atom).is_some_and(exp_number_atom_is_pa))
}

#[requires(true)]
#[ensures(true)]
fn exp_number_atom_is_pa(atom: view::ExpNumberAtomSyntaxView<'_>) -> bool {
    match atom {
        view::ExpNumberAtomSyntaxView::ExpPaNumberAtom(atom) => {
            valid(atom).is_some_and(|view::ExpPaNumberAtomSyntaxView(pa, trailing)| {
                trailing.is_empty() && pa.valid().is_some()
            })
        }
        view::ExpNumberAtomSyntaxView::ExpNiheNumberAtom(atom) => valid(atom).is_some_and(
            |view::ExpNiheNumberAtomSyntaxView {
                 nihe: _,
                 selbri: _,
                 tehu: _,
                 trailing: _,
             }| false,
        ),
        view::ExpNumberAtomSyntaxView::ExpMoheNumberAtom(atom) => valid(atom).is_some_and(
            |view::ExpMoheNumberAtomSyntaxView {
                 mohe: _,
                 sumti: _,
                 tehu: _,
                 trailing: _,
             }| false,
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn classify_atom<K: jbotci_tree::view::SourceKind>(
    atom: view::ExpPrefixedTagAtomSyntaxRef<'_>,
) -> Option<ClassifiedAtom> {
    // This pattern requires a decision for each field without projecting the product.
    let _ = |view::ExpPrefixedTagAtomSyntaxView {
                 nahe: _,
                 se: _,
                 atom: _,
                 trailing: _,
             }: view::ExpPrefixedTagAtomSyntaxView<'_>| ();
    if !atom.trailing().is_empty() {
        return None;
    }
    let nahe = clean_opt_wf::<K, _, _, _, _>(atom.field_nahe())?;
    let se = clean_opt_wf::<K, _, _, _, _>(atom.field_se())?;
    let atom = atom.field_atom();
    if !atom.is_clean() {
        return None;
    }
    let atom = atom.payload;
    if !K::STRICT
        && !atom
            .free_modifiers
            .iter()
            .all(|modifier| modifier.valid().is_some())
    {
        return None;
    }
    let kind = match valid(&atom.value)? {
        view::ExpTagAtomSyntaxView::ExpBaiTagAtom(atom) => {
            valid(atom).and_then(|view::ExpBaiTagAtomSyntaxView(bai, trailing)| {
                (trailing.is_empty() && bai.valid().is_some()).then_some(AtomKind::Bai)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpCahaTagAtom(atom) => {
            valid(atom).and_then(|view::ExpCahaTagAtomSyntaxView(caha, trailing)| {
                (trailing.is_empty() && caha.valid().is_some()).then_some(AtomKind::Caha)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpCuheTagAtom(atom) => {
            valid(atom).and_then(|view::ExpCuheTagAtomSyntaxView(cuhe, trailing)| {
                (trailing.is_empty() && cuhe.valid().is_some()).then_some(AtomKind::Cuhe)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpKiTagAtom(atom) => {
            valid(atom).and_then(|view::ExpKiTagAtomSyntaxView(ki, trailing)| {
                (trailing.is_empty() && ki.valid().is_some()).then_some(AtomKind::Ki)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpZiTagAtom(atom) => {
            valid(atom).and_then(|view::ExpZiTagAtomSyntaxView(zi, trailing)| {
                (trailing.is_empty() && zi.valid().is_some()).then_some(AtomKind::Zi)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpPuTagAtom(atom) => {
            valid(atom).and_then(|view::ExpPuTagAtomSyntaxView(pu, trailing)| {
                (trailing.is_empty() && pu.valid().is_some()).then_some(AtomKind::Pu)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpVaTagAtom(atom) => {
            valid(atom).and_then(|view::ExpVaTagAtomSyntaxView(va, trailing)| {
                (trailing.is_empty() && va.valid().is_some()).then_some(AtomKind::Va)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpFahaTagAtom(atom) => valid(atom).and_then(
            |view::ExpFahaTagAtomSyntaxView {
                 mohi,
                 faha,
                 trailing,
             }| {
                let mohi = clean_opt_slot(mohi)?;
                (trailing.is_empty() && faha.valid().is_some()).then_some(AtomKind::Faha { mohi })
            },
        )?,
        view::ExpTagAtomSyntaxView::ExpZehaTagAtom(atom) => {
            valid(atom).and_then(|view::ExpZehaTagAtomSyntaxView(zeha, trailing)| {
                (trailing.is_empty() && zeha.valid().is_some()).then_some(AtomKind::Zeha)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpVehaTagAtom(atom) => {
            valid(atom).and_then(|view::ExpVehaTagAtomSyntaxView(veha, trailing)| {
                (trailing.is_empty() && veha.valid().is_some()).then_some(AtomKind::Veha)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpVihaTagAtom(atom) => {
            valid(atom).and_then(|view::ExpVihaTagAtomSyntaxView(viha, trailing)| {
                (trailing.is_empty() && viha.valid().is_some()).then_some(AtomKind::Viha)
            })?
        }
        view::ExpTagAtomSyntaxView::ExpRoiTagAtom(atom) => valid(atom).and_then(
            |view::ExpRoiTagAtomSyntaxView {
                 fehe,
                 interval,
                 roi,
                 trailing,
             }| {
                if !trailing.is_empty() {
                    return None;
                }
                let interval = valid(interval)?;
                let baseline_number = match interval {
                    view::ExpRoiIntervalSyntaxView::ExpParenthesizedRoiInterval(interval) => {
                        let view::ExpParenthesizedRoiIntervalSyntaxView {
                            vei,
                            expression,
                            veho,
                            trailing,
                        } = valid(interval)?;
                        if !trailing.is_empty()
                            || !vei.is_clean()
                            || !valid_wf::<K, _, _, _, _>(&vei.payload)
                            || expression.valid().is_none()
                            || clean_opt_wf::<K, _, _, _, _>(veho).is_none()
                        {
                            return None;
                        }
                        false
                    }
                    view::ExpRoiIntervalSyntaxView::ExpNumber(number) => {
                        valid(number).is_some_and(exp_number_is_baseline)
                    }
                };
                let fehe = clean_opt_slot(fehe)?;
                roi.valid().is_some().then_some(AtomKind::Roi {
                    fehe,
                    baseline_number,
                })
            },
        )?,
        view::ExpTagAtomSyntaxView::ExpTaheTagAtom(atom) => valid(atom).and_then(
            |view::ExpTaheTagAtomSyntaxView {
                 fehe,
                 tahe,
                 trailing,
             }| {
                let fehe = clean_opt_slot(fehe)?;
                (trailing.is_empty() && tahe.valid().is_some()).then_some(AtomKind::Tahe { fehe })
            },
        )?,
        view::ExpTagAtomSyntaxView::ExpZahoTagAtom(atom) => valid(atom).and_then(
            |view::ExpZahoTagAtomSyntaxView {
                 fehe,
                 zaho,
                 trailing,
             }| {
                let fehe = clean_opt_slot(fehe)?;
                (trailing.is_empty() && zaho.valid().is_some()).then_some(AtomKind::Zaho { fehe })
            },
        )?,
        view::ExpTagAtomSyntaxView::ExpFihoTagAtom(atom) => valid(atom).and_then(
            |view::ExpFihoTagAtomSyntaxView {
                 fiho,
                 selbri,
                 fehu,
                 trailing,
             }| {
                (trailing.is_empty()
                    && fiho.is_clean()
                    && valid_wf::<K, _, _, _, _>(&fiho.payload)
                    && selbri.valid().is_some()
                    && clean_opt_wf::<K, _, _, _, _>(fehu).is_some())
                .then_some(AtomKind::Fiho)
            },
        )?,
        view::ExpTagAtomSyntaxView::ExpFaTagAtom(atom) => {
            valid(atom).and_then(|view::ExpFaTagAtomSyntaxView(fa, trailing)| {
                (trailing.is_empty() && fa.valid().is_some()).then_some(AtomKind::Fa)
            })?
        }
    };
    Some(ClassifiedAtom { nahe, se, kind })
}

#[requires(index <= run.additional.payload.len())]
#[ensures(true)]
fn classified<K: jbotci_tree::view::SourceKind>(
    run: view::ExpTagAtomRunBodySyntaxView<'_>,
    index: usize,
) -> Option<ClassifiedAtom> {
    let view::ExpTagAtomRunBodySyntaxView {
        first,
        additional,
        trailing: _,
    } = run;
    if index == 0 {
        first.valid().and_then(classify_atom::<K>)
    } else {
        additional
            .payload
            .get(index - 1)
            .expect("index is within the run")
            .valid()
            .and_then(classify_atom::<K>)
    }
}

#[requires(start <= end)]
#[requires(end <= run.additional.payload.len() + 1)]
#[ensures(true)]
fn all_unprefixed(run: view::ExpTagAtomRunBodySyntaxView<'_>, start: usize, end: usize) -> bool {
    // The accepted composite already proves each atom. This pass only checks prefixes.
    (start..end).all(|index| {
        if index == 0 {
            valid(run.first).is_some_and(
                |view::ExpPrefixedTagAtomSyntaxView {
                     nahe,
                     se,
                     atom: _,
                     trailing,
                 }| {
                    trailing.is_empty()
                        && nahe.is_clean()
                        && nahe.payload.is_none()
                        && se.is_clean()
                        && se.payload.is_none()
                },
            )
        } else {
            let atom = run
                .additional
                .payload
                .get(index - 1)
                .expect("index is within the run");
            valid(atom).is_some_and(
                |view::ExpPrefixedTagAtomSyntaxView {
                     nahe,
                     se,
                     atom: _,
                     trailing,
                 }| {
                    trailing.is_empty()
                        && nahe.is_clean()
                        && nahe.payload.is_none()
                        && se.is_clean()
                        && se.payload.is_none()
                },
            )
        }
    })
}

/// Peek retains the current classification until the cursor consumes it.
#[requires(true)]
#[ensures(true)]
fn take_kind(
    atoms: &mut std::iter::Peekable<impl Iterator<Item = Option<ClassifiedAtom>>>,
    matches: impl FnOnce(AtomKind) -> bool,
) -> bool {
    if atoms
        .peek()
        .is_some_and(|atom| atom.is_some_and(|atom| matches(atom.kind)))
    {
        atoms.next();
        true
    } else {
        false
    }
}

#[requires(start < end)]
#[requires(end <= run.additional.payload.len() + 1)]
#[ensures(true)]
fn time_slice<K: jbotci_tree::view::SourceKind>(
    run: view::ExpTagAtomRunBodySyntaxView<'_>,
    start: usize,
    end: usize,
) -> bool {
    let mut atoms = (start..end)
        .map(|index| classified::<K>(run, index))
        .peekable();
    let leading_zi = take_kind(&mut atoms, |kind| kind == AtomKind::Zi);
    let mut has_offsets = false;
    while take_kind(&mut atoms, |kind| kind == AtomKind::Pu) {
        has_offsets = true;
        take_kind(&mut atoms, |kind| kind == AtomKind::Zi);
    }
    let interval = take_kind(&mut atoms, |kind| kind == AtomKind::Zeha);
    if interval {
        take_kind(&mut atoms, |kind| kind == AtomKind::Pu);
    }
    let mut has_properties = false;
    while take_kind(&mut atoms, is_time_property) {
        has_properties = true;
    }
    atoms.peek().is_none() && (leading_zi || has_offsets || interval || has_properties)
}

#[requires(start < end)]
#[requires(end <= run.additional.payload.len() + 1)]
#[ensures(true)]
fn space_slice<K: jbotci_tree::view::SourceKind>(
    run: view::ExpTagAtomRunBodySyntaxView<'_>,
    start: usize,
    end: usize,
) -> bool {
    let mut atoms = (start..end)
        .map(|index| classified::<K>(run, index))
        .peekable();
    let leading_va = take_kind(&mut atoms, |kind| kind == AtomKind::Va);
    let mut has_offsets = false;
    while take_kind(&mut atoms, |kind| {
        matches!(kind, AtomKind::Faha { mohi: false })
    }) {
        has_offsets = true;
        take_kind(&mut atoms, |kind| kind == AtomKind::Va);
    }
    let veha = take_kind(&mut atoms, |kind| kind == AtomKind::Veha);
    let viha = take_kind(&mut atoms, |kind| kind == AtomKind::Viha);
    let direction = (veha || viha)
        && take_kind(&mut atoms, |kind| {
            matches!(kind, AtomKind::Faha { mohi: false })
        });
    let mut has_properties = false;
    while take_kind(&mut atoms, is_space_property) {
        has_properties = true;
    }
    let interval = veha || viha || direction || has_properties;
    let mohi = take_kind(&mut atoms, |kind| {
        matches!(kind, AtomKind::Faha { mohi: true })
    });
    if mohi {
        take_kind(&mut atoms, |kind| kind == AtomKind::Va);
    }
    atoms.peek().is_none() && (leading_va || has_offsets || interval || mohi)
}

#[requires(true)]
#[ensures(true)]
fn composite_is_baseline<K: jbotci_tree::view::SourceKind>(
    run: view::ExpTagAtomRunBodySyntaxView<'_>,
    start: usize,
    end: usize,
) -> bool {
    if start >= end {
        return false;
    }
    if end == start + 1 {
        return classified::<K>(run, start).is_some_and(|atom| is_single_composite(atom.kind));
    }
    let without_caha =
        if classified::<K>(run, end - 1).is_some_and(|atom| atom.kind == AtomKind::Caha) {
            end - 1
        } else {
            end
        };
    if without_caha == start {
        return false;
    }
    (start + 1..=without_caha).any(|time_end| {
        time_slice::<K>(run, start, time_end)
            && (time_end == without_caha
                || time_end < without_caha && space_slice::<K>(run, time_end, without_caha))
    }) || (start + 1..=without_caha).any(|space_end| {
        space_slice::<K>(run, start, space_end)
            && (space_end == without_caha
                || space_end < without_caha && time_slice::<K>(run, space_end, without_caha))
    })
}

#[requires(true)]
#[ensures(true)]
fn is_single_composite(kind: AtomKind) -> bool {
    matches!(
        kind,
        AtomKind::Caha
            | AtomKind::Zi
            | AtomKind::Pu
            | AtomKind::Zeha
            | AtomKind::Va
            | AtomKind::Faha { .. }
            | AtomKind::Veha
            | AtomKind::Viha
    ) || is_time_property(kind)
        || is_space_property(kind)
}

#[requires(true)]
#[ensures(true)]
fn is_baseline_tag<K: jbotci_tree::view::SourceKind>(
    run: view::ExpTagAtomRunBodySyntaxView<'_>,
) -> bool {
    if !run.trailing.is_empty() || !run.additional.is_clean() {
        return false;
    }
    let len = run.additional.payload.len() + 1;
    let Some(first) = classified::<K>(run, 0) else {
        return false;
    };
    if first.kind == AtomKind::Fiho {
        return len == 1 && !first.nahe && !first.se;
    }
    if first.kind == AtomKind::Bai {
        return len == 1
            || len == 2
                && classified::<K>(run, 1)
                    .is_some_and(|atom| atom.kind == AtomKind::Ki && !atom.nahe && !atom.se);
    }
    if matches!(first.kind, AtomKind::Cuhe | AtomKind::Ki) {
        return len == 1 && !first.nahe && !first.se;
    }
    if first.se {
        return false;
    }
    if len == 1 {
        return is_single_composite(first.kind);
    }
    let composite_end =
        if len > 1 && classified::<K>(run, len - 1).is_some_and(|atom| atom.kind == AtomKind::Ki) {
            len - 1
        } else {
            len
        };
    composite_is_baseline::<K>(run, 0, composite_end) && all_unprefixed(run, 1, len)
}

#[requires(true)]
#[ensures(true)]
fn exp_run_starts_with_baseline_term<K: jbotci_tree::view::SourceKind>(
    run: view::ExpTagAtomRunBodySyntaxView<'_>,
) -> bool {
    let Some(first) = classified::<K>(run, 0) else {
        return false;
    };
    if first.kind == AtomKind::Fiho {
        return !first.nahe && !first.se;
    }
    if first.kind == AtomKind::Bai {
        return true;
    }
    if matches!(first.kind, AtomKind::Cuhe | AtomKind::Ki) {
        return !first.nahe && !first.se;
    }
    !first.se && is_single_composite(first.kind)
}

#[requires(true)]
#[ensures(true)]
fn atom_is_extension(atom: view::TenseModalAtomSyntaxView<'_>) -> bool {
    match atom {
        view::TenseModalAtomSyntaxView::ExpTagAtomRun(_) => true,
        view::TenseModalAtomSyntaxView::CompositeTense(_)
        | view::TenseModalAtomSyntaxView::FihoTense(_)
        | view::TenseModalAtomSyntaxView::ModalTense(_)
        | view::TenseModalAtomSyntaxView::StickyTense(_) => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn tense_modal_is_extension<K: jbotci_tree::view::SourceKind>(
    output: view::TenseModalSyntaxView<'_>,
) -> bool {
    let view::TenseModalSyntaxView(body, trailing) = output;
    if !trailing.is_empty() {
        return false;
    }
    let Some(body) = valid(body) else {
        return false;
    };
    match body {
        view::TenseModalBodySyntaxView::ConnectedTenseModal(connected) => valid(connected)
            .is_some_and(|connected| {
                let view::ConnectedTenseModalSyntaxView {
                    first,
                    continuations,
                    trailing,
                } = connected;
                if !trailing.is_empty() || !continuations.is_clean() {
                    return false;
                }
                let starts_with_baseline_term = valid(first).is_some_and(|first| match first {
                    view::TenseModalAtomSyntaxView::ExpTagAtomRun(run) => valid(run)
                        .and_then(|view::ExpTagAtomRunSyntaxView(body, trailing)| {
                            trailing.is_empty().then(|| valid(body)).flatten()
                        })
                        .is_some_and(exp_run_starts_with_baseline_term::<K>),
                    view::TenseModalAtomSyntaxView::CompositeTense(_)
                    | view::TenseModalAtomSyntaxView::FihoTense(_)
                    | view::TenseModalAtomSyntaxView::ModalTense(_)
                    | view::TenseModalAtomSyntaxView::StickyTense(_) => true,
                });
                starts_with_baseline_term
                    && (valid(first).is_some_and(atom_is_extension)
                        || continuations.payload.iter().any(|continuation| {
                            valid(continuation).is_some_and(|continuation| {
                                let view::ConnectedTenseModalContinuationSyntaxView {
                                    connective,
                                    tense_modal,
                                    trailing,
                                } = continuation;
                                connective.is_clean()
                                    && trailing.is_empty()
                                    && valid(tense_modal).is_some_and(atom_is_extension)
                            })
                        }))
            }),
        view::TenseModalBodySyntaxView::TenseModalAtom(atom) => {
            valid(atom).is_some_and(|atom| match atom {
                view::TenseModalAtomSyntaxView::ExpTagAtomRun(run) => valid(run)
                    .and_then(|view::ExpTagAtomRunSyntaxView(body, trailing)| {
                        trailing.is_empty().then(|| valid(body)).flatten()
                    })
                    .is_some_and(exp_run_starts_with_baseline_term::<K>),
                view::TenseModalAtomSyntaxView::CompositeTense(_)
                | view::TenseModalAtomSyntaxView::FihoTense(_)
                | view::TenseModalAtomSyntaxView::ModalTense(_)
                | view::TenseModalAtomSyntaxView::StickyTense(_) => false,
            })
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn is_elided_nahe_fiho_tense_modal(tense_modal: view::Slot<view::TenseModalSyntaxRef<'_>>) -> bool {
    let Some(view::TenseModalSyntaxView(body, trailing)) = valid(tense_modal) else {
        return false;
    };
    if !trailing.is_empty() {
        return false;
    }
    let atom = match valid(body) {
        Some(view::TenseModalBodySyntaxView::TenseModalAtom(atom)) => atom,
        Some(view::TenseModalBodySyntaxView::ConnectedTenseModal(_)) | None => return false,
    };
    let run = match valid(atom) {
        Some(view::TenseModalAtomSyntaxView::ExpTagAtomRun(run)) => run,
        Some(
            view::TenseModalAtomSyntaxView::CompositeTense(_)
            | view::TenseModalAtomSyntaxView::FihoTense(_)
            | view::TenseModalAtomSyntaxView::ModalTense(_)
            | view::TenseModalAtomSyntaxView::StickyTense(_),
        )
        | None => return false,
    };
    let Some(run) = valid(run).and_then(|view::ExpTagAtomRunSyntaxView(body, trailing)| {
        trailing.is_empty().then(|| valid(body)).flatten()
    }) else {
        return false;
    };
    let view::ExpTagAtomRunBodySyntaxView {
        first,
        additional,
        trailing,
    } = run;
    if !trailing.is_empty() || !additional.is_clean() || !additional.payload.is_empty() {
        return false;
    }
    let Some(view::ExpPrefixedTagAtomSyntaxView {
        nahe,
        se,
        atom,
        trailing,
    }) = valid(first)
    else {
        return false;
    };
    if !trailing.is_empty() || !nahe.is_clean() || !se.is_clean() || !atom.is_clean() {
        return false;
    }
    let atom = atom.payload;
    let fiho = match valid(atom.value) {
        Some(view::ExpTagAtomSyntaxView::ExpFihoTagAtom(fiho)) => fiho,
        Some(
            view::ExpTagAtomSyntaxView::ExpBaiTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpCahaTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpCuheTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpKiTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpZiTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpPuTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpVaTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpFahaTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpZehaTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpVehaTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpVihaTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpRoiTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpTaheTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpZahoTagAtom(_)
            | view::ExpTagAtomSyntaxView::ExpFaTagAtom(_),
        )
        | None => return false,
    };
    let Some(view::ExpFihoTagAtomSyntaxView {
        fiho,
        selbri,
        fehu,
        trailing,
    }) = valid(fiho)
    else {
        return false;
    };
    trailing.is_empty()
        && selbri.is_clean()
        && nahe
            .payload
            .as_ref()
            .is_some_and(|nahe| nahe.value.valid().is_some() && nahe.free_modifiers.is_empty())
        && se.payload.is_none()
        && atom.value.valid().is_some()
        && atom.free_modifiers.is_empty()
        && fiho.is_clean()
        && fiho.payload.value.valid().is_some()
        && fiho.payload.free_modifiers.is_empty()
        && fehu.is_clean()
        && fehu.payload.is_none()
}

#[contract_trait]
impl<T> OutputRejection<T> for BaselineTagRejection
where
    for<'tree> T: AsView<'tree, Ref = view::ExpTagAtomRunBodySyntaxRef<'tree>>,
{
    fn rejected_name(&self) -> &'static str {
        "baseline tag surface"
    }
    fn rejects(&self, value: &T) -> bool {
        valid(value.as_view()).is_some_and(is_baseline_tag::<<T as AsView<'_>>::Kind>)
    }
}

#[contract_trait]
impl<T> OutputRejection<T> for NonElidedNaheFihoTagTermRejection
where
    for<'tree> T: AsView<'tree, Ref = view::TenseModalSyntaxRef<'tree>>,
{
    fn rejected_name(&self) -> &'static str {
        "non-elided-FEhU or non-NAhE/FIhO final tag term"
    }
    fn rejects(&self, value: &T) -> bool {
        !is_elided_nahe_fiho_tense_modal(value.as_view())
    }
}

#[contract_trait]
impl<T> OutputRejection<T> for PostNaExtensionTagRejection
where
    for<'tree> T: AsView<'tree, Ref = view::SelbriSyntaxRef<'tree>>,
{
    fn rejected_name(&self) -> &'static str {
        "extension tag immediately after selbri negation"
    }
    fn rejects(&self, value: &T) -> bool {
        valid(value.as_view()).is_some_and(|output| match output {
            view::SelbriSyntaxView::TaggedSelbri(tagged) => valid(tagged).is_some_and(|tagged| {
                let view::TaggedSelbriSyntaxView {
                    tense_modal,
                    inner_selbri,
                    trailing,
                } = tagged;
                inner_selbri.is_clean()
                    && trailing.is_empty()
                    && valid(tense_modal)
                        .is_some_and(tense_modal_is_extension::<<T as AsView<'_>>::Kind>)
            }),
            view::SelbriSyntaxView::UntaggedSelbri(_) => false,
        })
    }
}
