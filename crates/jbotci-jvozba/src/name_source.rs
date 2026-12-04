//! Source authorization is separate from a name's grammatical joints.

use super::*;
use jbotci_morphology::{NameFinalKind, RafsiProof, RecognizedRafsi};

#[invariant(true)]
#[invariant(::Ordinary => true)]
#[invariant(::UniqueBorrowing => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SourceBinding {
    Ordinary { entry_index: EntryIndex },
    UniqueBorrowing { entry_index: EntryIndex },
    UnlistedGismuStem,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameSourceFailure {
    Unknown,
    Ambiguous,
}

/// A final borrowing stem uses its inventory entry without an outgoing hyphen.
#[requires(matches!(form.proof(), RafsiProof::NameFinal { .. }))]
#[ensures(ret.as_ref().is_ok_and(|binding| match binding {
    SourceBinding::Ordinary { entry_index } | SourceBinding::UniqueBorrowing { entry_index } => entry_index.0 < dictionary.entries().len(),
    SourceBinding::UnlistedGismuStem => matches!(form.proof(), RafsiProof::NameFinal { kind: NameFinalKind::GismuStem { .. } }),
}) || ret.is_err())]
pub(super) fn resolve_name_final_source(
    form: &RecognizedRafsi<'_>,
    dictionary: &Dictionary<'_>,
) -> Result<SourceBinding, NameSourceFailure> {
    let RafsiProof::NameFinal { kind } = form.proof() else {
        unreachable!("the caller supplies a name-final occurrence")
    };
    let surface = form.body().iter().collect::<String>();
    match kind {
        NameFinalKind::BorrowingStem => {
            let sources = fuivla_rafsi_source_set(dictionary, &surface);
            let Some(first) = sources.first() else {
                return Err(NameSourceFailure::Unknown);
            };
            if single_word_key(&sources).is_none() {
                return Err(NameSourceFailure::Ambiguous);
            }
            Ok(SourceBinding::UniqueBorrowing {
                entry_index: first.entry_index,
            })
        }
        NameFinalKind::Ordinary | NameFinalKind::GismuStem { .. } => {
            match primary_rafsi_source_text(dictionary, &surface) {
                Some(source) => Ok(SourceBinding::Ordinary {
                    entry_index: source.entry_index,
                }),
                None if matches!(kind, NameFinalKind::GismuStem { .. }) => {
                    Ok(SourceBinding::UnlistedGismuStem)
                }
                None => Err(NameSourceFailure::Unknown),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jbotci_morphology::{RafsiContext, RafsiFormKind, RafsiRecognitionSession, RafsiUse};

    #[requires(!stem.is_empty())]
    #[ensures(true)]
    fn resolve_stem(stem: &str, kind: RafsiFormKind) -> Result<SourceBinding, NameSourceFailure> {
        let chars = stem.chars().collect::<Vec<_>>();
        let context = new!(RafsiContext {
            phonemes: chars.as_slice(),
            start: 0,
            body_end: chars.len(),
            hyphen_end: chars.len(),
            usage: RafsiUse::NameFinal,
        });
        let token = CancellationToken::never();
        let session = RafsiRecognitionSession::new(&chars, &token);
        let form = session.recognize(&context, kind).unwrap().unwrap();
        resolve_name_final_source(&form, jbotci_dictionary_data::english())
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn known_final_borrowing_stems_retain_their_unique_sources() {
        let dictionary = jbotci_dictionary_data::english();
        for (stem, word) in [
            ("enr", "enri"),
            ("ierx", "ierxi"),
            ("ku'ark", "ku'arka"),
            ("abniien", "abniiena"),
        ] {
            let binding = resolve_stem(stem, RafsiFormKind::NameFuhivlaStem).unwrap();
            let SourceBinding::UniqueBorrowing { entry_index } = binding else {
                panic!("{stem}: {binding:?}")
            };
            assert_eq!(
                normalize_lookup_query(dictionary.entry_for_index(entry_index).unwrap().word),
                word
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_shape_does_not_supply_an_unknown_or_ambiguous_source() {
        for (stem, expected) in [
            ("esk", NameSourceFailure::Ambiguous),
            ("zzzz", NameSourceFailure::Unknown),
        ] {
            assert_eq!(
                resolve_stem(stem, RafsiFormKind::NameFuhivlaStem),
                Err(expected),
                "{stem}"
            );
        }
        assert_eq!(
            resolve_stem("lef", RafsiFormKind::Cvc),
            Err(NameSourceFailure::Unknown)
        );
        for stem in ["frak", "jimn"] {
            assert_eq!(
                resolve_stem(stem, RafsiFormKind::Long),
                Ok(SourceBinding::UnlistedGismuStem)
            );
        }
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn all_known_final_stem_cells_have_exact_name_plans_and_sources() {
        use jbotci_morphology::{
            ExtendedRafsiKind, NameHyphenConstraint, RafsiDomain, RafsiLayout, RafsiPlan,
            recognize_rafsi_plan,
        };
        let dictionary = jbotci_dictionary_data::english();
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
            for (stem, source, link) in [
                ("enr", "enri", "'"),
                ("ierx", "ierxi", ""),
                ("ku'ark", "ku'arka", ""),
                ("abniien", "abniiena", "'"),
            ] {
                let spelling = format!("{left}{ending}{link}{stem}");
                let chars = spelling.chars().collect::<Vec<_>>();
                let start = left.len() + ending.len() + link.len();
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
                        kind: RafsiFormKind::NameFuhivlaStem,
                        constraint: NameHyphenConstraint::Generated
                    }),
                ];
                let plan = new!(RafsiPlan {
                    phonemes: chars.as_slice(),
                    pieces: pieces.as_slice(),
                    domain: RafsiDomain::DirectName
                });
                let recognized = recognize_rafsi_plan(&plan, &CancellationToken::never())
                    .unwrap()
                    .unwrap_or_else(|| panic!("{spelling}"));
                assert_eq!(
                    recognized.parts()[0].body().iter().collect::<String>(),
                    left
                );
                let boundary = recognized.parts()[0].name_boundary().unwrap();
                assert_eq!(boundary.core_end, left.len() + ending.len());
                assert_eq!(boundary.context.hyphen_end, start);
                let SourceBinding::UniqueBorrowing { entry_index } =
                    resolve_name_final_source(&recognized.parts()[1], dictionary).unwrap()
                else {
                    panic!("{spelling}: expected a borrowing source")
                };
                assert_eq!(
                    normalize_lookup_query(dictionary.entry_for_index(entry_index).unwrap().word),
                    source
                );
            }
        }
    }
}
