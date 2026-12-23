//! Source authorization is separate from a name's grammatical joints.

use super::*;
use bityzba::contract_trait;
use jbotci_dictionary::is_plain_lookup_key;
use jbotci_morphology::{
    NameFinalKind, NamePiecePolicy, RafsiLayout, RafsiPiecePartsData, RafsiProof, RecognizedRafsi,
};

#[cfg(test)]
thread_local! {
    /// The letters that the source decisions of a name search copy or read
    /// letter by letter: piece parts, final source keys and piece forms.
    static NAME_SOURCE_LETTERS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count letters for `take_name_source_letters`.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(super) fn record_name_source_letters(letters: usize) {
    NAME_SOURCE_LETTERS.with(|count| count.set(count.get() + letters as u64));
}

/// The letters counted since the last call, for work-count tests.
#[cfg(test)]
#[requires(true)]
#[ensures(NAME_SOURCE_LETTERS.with(std::cell::Cell::get) == 0)]
pub(super) fn take_name_source_letters() -> u64 {
    NAME_SOURCE_LETTERS.with(|count| count.replace(0))
}

/// The source rules of jvozba for the pieces of a name (#1268).
///
/// Each decision is the decision of `decomposition_piece` for one piece, so
/// the name search accepts a plan exactly when the plan's decomposition
/// gives pieces. The policy only adds a cheap test before that decision.
///
/// The spelling is `Word::canonical_phonemes` of the cmevla that the
/// morphology recognized, never the query text, so the lookup key of each
/// body is the body itself. `Phonemes` holds only phoneme characters
/// (`is_valid_phoneme`): Lojban letters with stress and glide marks,
/// apostrophes, commas and digits. The canonical form removes commas, stress
/// marks and breves, so it is plain lookup-key text. A query can hold
/// pauses, punctuation or other words around the name, and those never
/// reach the search.
///
/// A body of more than four letters needs a row in the word index or the
/// rafsi index: every source lookup of `segment_with_sources` and
/// `resolve_name_final_source` reads one of these rows, and the only pieces
/// with no source are a long gismu stem before `y` and the
/// `UnlistedGismuStem` final, which both have four letters
/// (`is_long_gismu_stem`, `RafsiFormKind::Long`). The test borrows the body,
/// so a name with a long unlisted suffix copies no suffix.
#[invariant(
    is_plain_lookup_key(spelling),
    "the canonical phonemes of a cmevla have only Lojban letters, apostrophes and digits"
)]
pub(super) struct NameSourcePolicy<'request, 'dictionary> {
    dictionary: &'request Dictionary<'dictionary>,
    spelling: &'request str,
    cancellation: &'request CancellationToken,
}

impl<'request, 'dictionary> NameSourcePolicy<'request, 'dictionary> {
    /// The policy for the canonical phonemes of one recognized cmevla.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new(
        dictionary: &'request Dictionary<'dictionary>,
        spelling: &'request str,
        cancellation: &'request CancellationToken,
    ) -> Self {
        new!(NameSourcePolicy {
            dictionary,
            spelling,
            cancellation,
        })
    }

    /// Whether the body of `layout` can have a dictionary source or be a
    /// four-letter piece with none. `false` proves that the decision of the
    /// piece fails.
    #[requires(layout.body_end <= phonemes.len())]
    #[requires(phonemes.len() == self.spelling.len())]
    #[expensive_requires(phonemes.iter().copied().eq(self.spelling.chars()))]
    #[ensures(true)]
    fn may_have_source(&self, phonemes: &[char], layout: &RafsiLayout) -> bool {
        if layout.body_end - layout.start <= 4 {
            return true;
        }
        // A plain spelling is ASCII, so its letter offsets are byte offsets.
        self.dictionary
            .has_canonical_index_key(&self.spelling[layout.start..layout.body_end])
    }

    /// The decision of `decomposition_piece` for one name piece. The final
    /// piece carries its source binding.
    #[requires(layout.hyphen_end <= phonemes.len())]
    #[requires(position_is_last == final_source.is_some())]
    #[ensures(true)]
    fn piece_is_accepted(
        &self,
        phonemes: &[char],
        layout: &RafsiLayout,
        position_is_last: bool,
        final_source: Option<SourceBinding>,
    ) -> Result<bool, jbotci_morphology::MorphologyError> {
        #[cfg(test)]
        record_name_source_letters(layout.hyphen_end - layout.start);
        let Some(parts) = layout.parts(phonemes) else {
            return Ok(false);
        };
        let data!(RafsiPieceParts { rafsi, hyphen }) = parts.into_data();
        let Some(segment) =
            segment_with_sources(self.dictionary, &rafsi, Some(layout.kind), final_source)
        else {
            return Ok(false);
        };
        let position = if position_is_last {
            PiecePosition::Last
        } else {
            PiecePosition::Inner {
                hyphen_after: hyphen
                    .as_ref()
                    .and_then(|hyphen| BondingHyphen::from_text(hyphen.phonemes().as_str())),
            }
        };
        match decomposition_piece(
            self.dictionary,
            &segment,
            position,
            LujvoDecompositionOrigin::Cmevla,
            self.cancellation,
        ) {
            Ok(_) => Ok(true),
            Err(refusal) => match refusal.into_data() {
                data!(PieceRefusal::Interrupted) => {
                    Err(jbotci_morphology::MorphologyError::Interrupted)
                }
                data!(PieceRefusal::WithoutSource { .. })
                | data!(PieceRefusal::AmbiguousFuivla { .. }) => Ok(false),
            },
        }
    }
}

#[contract_trait]
impl NamePiecePolicy for NameSourcePolicy<'_, '_> {
    type Final = SourceBinding;

    fn admits(&mut self, phonemes: &[char], layout: &RafsiLayout) -> bool {
        self.may_have_source(phonemes, layout)
    }

    fn accepts_nonfinal(
        &mut self,
        phonemes: &[char],
        layout: &RafsiLayout,
        _piece: &RecognizedRafsi<'_>,
    ) -> Result<bool, jbotci_morphology::MorphologyError> {
        self.piece_is_accepted(phonemes, layout, false, None)
    }

    fn accepts_final(
        &mut self,
        phonemes: &[char],
        layout: &RafsiLayout,
        piece: &RecognizedRafsi<'_>,
    ) -> Result<Option<SourceBinding>, jbotci_morphology::MorphologyError> {
        let Ok(binding) = resolve_name_final_source(piece, self.dictionary) else {
            return Ok(None);
        };
        Ok(self
            .piece_is_accepted(phonemes, layout, true, Some(binding))?
            .then_some(binding))
    }
}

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
    #[cfg(test)]
    record_name_source_letters(surface.len());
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

/// The name decomposition before #1268: the first structural plan, in
/// reader order, whose whole decomposition gives pieces. It visits every
/// plan through the callback search and builds each decomposition, so its
/// work can grow as the square of the name length. The expensive
/// postcondition of `decompose_word_with_session` compares each name
/// decomposition with it, and the tests use it as the reference. The search
/// runs in `recognition`, so it reuses the recognition cache that the name
/// search of the call filled.
#[requires(!spelling.is_empty())]
#[bityzba::expensive_requires(canonicalize_text(spelling) == spelling)]
#[ensures(ret.as_ref().is_err_and(|error| *error == JvozbaError::Interrupted) || ret.is_ok())]
pub(super) fn reference_name_decomposition<'dictionary>(
    dictionary: &Dictionary<'dictionary>,
    spelling: &str,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<LujvoDecomposition<'dictionary>>, JvozbaError> {
    let cancellation = recognition.cancellation();
    let found = recognition
        .find_name_plan(spelling, |plan, final_form| {
            let binding = resolve_name_final_source(final_form, dictionary).ok()?;
            let decomposition =
                decomposition_from_parts(dictionary, plan, &plan.parts()?, Some(binding))?;
            decomposition_pieces(dictionary, spelling, &decomposition, cancellation)
                .ok()
                .map(|_| decomposition)
        })
        .map_err(interrupted)?;
    // A refusal of `decomposition_pieces` on an interruption looks like a
    // plan without pieces, so the answer counts only if the token is clear.
    if cancellation.is_cancelled() {
        return Err(JvozbaError::Interrupted);
    }
    Ok(found)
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

    /// The reference search without a session, for the tests.
    #[requires(!spelling.is_empty())]
    #[ensures(true)]
    fn reference_name_decomposition<'a>(
        dictionary: &Dictionary<'a>,
        spelling: &str,
    ) -> Option<LujvoDecomposition<'a>> {
        let token = CancellationToken::never();
        super::reference_name_decomposition(
            dictionary,
            spelling,
            &RafsiSpellingSession::new(&token),
        )
        .unwrap()
    }

    /// Names for the comparison with the reference search: the cases of the
    /// #1268 design, the growth families at small sizes, and short chains of
    /// pieces with every joint and source kind that the tests above name.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn comparison_names() -> Vec<String> {
        let mut names = [
            "sely'enr",
            "co'a'y'enr",
            "sely'onj",
            "kladotfrak",
            "ta'arklam",
            "sel,klam",
            "selklAm",
            "sely'esk",
            "eskyku'arkyklam",
            "selyklama'ybajr",
            "selyjbobau'ybajr",
            "spageti'yklam",
            "baurok",
            "selybaj",
            "klamrakt",
            "spagetirakt",
            "sely'ierx",
            "selyenr",
        ]
        .map(str::to_owned)
        .to_vec();
        for k in 1..=6 {
            for (body, ending) in [
                ("ku'arky", "klam"),
                ("bacy", "klam"),
                ("sel", "yspageti'yklam"),
                ("sel", "spageti'yklam"),
                ("lefmy", "klam"),
                ("sely", "enr"),
            ] {
                names.push(format!("{}{ending}", body.repeat(k)));
            }
        }
        let pieces = [
            "sel",
            "sely",
            "sely'",
            "ku'arky",
            "bacy",
            "spageti'y",
            "co'a'y'",
            "jbobau'y",
            "lefmy",
            "kla",
            "dot",
            "ta'a",
            "klama'y",
            "abniieny",
            "ierxy",
            "esky",
        ];
        let finals = [
            "klam",
            "enr",
            "ierx",
            "ku'ark",
            "abniien",
            "esk",
            "zzzz",
            "frak",
            "jimn",
            "lef",
            "onj",
            "bajr",
            "rak",
            "ku'arkyklam",
        ];
        for first in pieces {
            for second in pieces {
                for last in finals {
                    names.push(format!("{first}{last}"));
                    names.push(format!("{first}{second}{last}"));
                }
            }
        }
        names
    }

    /// The search of #1268 gives the same decomposition as the reference,
    /// for each name above and for each cmevla headword of the dictionary.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn qualified_name_search_matches_the_reference_search() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let headwords = dictionary
            .entries()
            .iter()
            .filter(|entry| entry.word_type == jbotci_dictionary::WordType::Cmevla)
            .map(|entry| entry.word.to_owned());
        let (mut compared, mut found) = (0, 0);
        for name in comparison_names().into_iter().chain(headwords) {
            let normalized = normalize_lujvo_like_input(&name);
            if normalized.is_empty()
                || !single_bare_word(&normalized, &token)
                    .unwrap()
                    .is_some_and(|word| word.kind() == WordKind::Cmevla)
            {
                continue;
            }
            let actual = decompose_lujvo_like(dictionary, &name, &token).unwrap();
            let expected = reference_name_decomposition(dictionary, &normalized);
            assert_eq!(actual, expected, "{name}");
            compared += 1;
            found += usize::from(actual.is_some());
        }
        eprintln!("compared {compared} names, {found} with a decomposition");
        assert!(compared > 1000 && found > 100, "{compared} {found}");
    }

    /// Every phoneme character becomes a plain lookup-key letter, or
    /// nothing, in the canonical form. So `Word::canonical_phonemes` of a
    /// cmevla, which the name search reads, is plain lookup-key text (the
    /// invariant of `NameSourcePolicy`). The test reads each character of
    /// the Basic Multilingual Plane and keeps those that `Phonemes` accepts.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn canonical_phonemes_have_only_plain_key_letters() {
        let mut phonemes = 0;
        for character in '\0'..='\u{ffff}' {
            if character == ',' || character.is_control() {
                continue;
            }
            let text = character.to_string();
            if jbotci_morphology::Phonemes::from_canonical(text.clone()).is_err() {
                continue;
            }
            phonemes += 1;
            let canonical = canonicalize_text(&text);
            assert!(
                canonical.is_empty() || is_plain_lookup_key(&canonical),
                "{text:?} gives {canonical:?}"
            );
        }
        assert!(phonemes >= 30, "{phonemes}");
    }

    /// Names with stress marks, commas, breves, Cyrillic letters, `h` and
    /// other apostrophe spellings decompose exactly as their canonical
    /// spelling does, and the reference search agrees.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decorated_names_decompose_like_their_canonical_spelling() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let mut names = [
            ("kú'ar,kyklám", "ku'arkyklam"),
            ("kŭ'arkyklam", "ku'arkyklam"),
            ("куһаркыклам", "ku'arkyklam"),
            ("KUHARKYKLAM", "ku'arkyklam"),
            ("ku\u{2019}arkyku\u{a78c}arkyklam", "ku'arkyku'arkyklam"),
            ("sel,klam", "selklam"),
            ("sél,klam", "selklam"),
            ("сел,клам", "selklam"),
            ("bácy,bácy,klam", "bacybacyklam"),
            ("sél,sél,yspagéti'yklam", "selselyspageti'yklam"),
            ("sél,sél,spagéti'yklam", "selselspageti'yklam"),
            ("kuĭarkyklam", "kuiarkyklam"),
            ("sely'énr", "sely'enr"),
            ("có'a'y'enr", "co'a'y'enr"),
        ]
        .map(|(raw, canonical)| (raw.to_owned(), canonical.to_owned()))
        .to_vec();
        let long = "kú'ar,ky".repeat(40) + "klám";
        names.push((long, "ku'arky".repeat(40) + "klam"));
        let mut found = 0;
        for (raw, canonical) in names {
            assert_eq!(normalize_lujvo_like_input(&raw), canonical, "{raw}");
            let actual = decompose_lujvo_like(dictionary, &raw, &token).unwrap();
            assert_eq!(
                actual,
                decompose_lujvo_like(dictionary, &canonical, &token).unwrap(),
                "{raw}"
            );
            assert_eq!(
                actual,
                reference_name_decomposition(dictionary, &canonical),
                "{raw}"
            );
            found += usize::from(actual.is_some());
        }
        assert!(found >= 10, "{found}");
    }

    /// The name `ku'arkyklam` with a Zbalermorna pause before and after it.
    const ZBALERMORNA_PAUSED_NAME: &str = "\u{ed89}\u{ed82}\u{edb4}\u{ed8a}\u{edb0}\u{ed94}\u{ed82}\u{edb5}\u{ed82}\u{ed84}\u{edb0}\u{ed87}\u{ed89}";

    /// A query can keep pauses (ASCII periods with spaces, Cyrillic and
    /// Zbalermorna pause letters) or punctuation around a name. The name
    /// search reads the canonical phonemes of the recognized word, so such a
    /// query decomposes and builds exactly as the bare name does, and no
    /// separator reaches `NameSourcePolicy`. Before this fix these inputs
    /// broke the invariant of the policy and panicked.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn names_with_pauses_or_punctuation_decompose_like_the_bare_name() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let bare = decompose_lujvo_like(dictionary, "ku'arkyklam", &token).unwrap();
        assert!(bare.is_some());
        for raw in [
            ". ku'arkyklam .",
            ".ku'arkyklam .",
            "\u{4cf}ku'arkyklam\u{4cf}",
            ZBALERMORNA_PAUSED_NAME,
            "(ku'arkyklam)",
            "ku'arkyklam!",
        ] {
            assert_eq!(
                decompose_lujvo_like(dictionary, raw, &token).unwrap(),
                bare,
                "{raw:?}"
            );
        }
        for raw in [
            ".ku'arkyklam.",
            ". ku'arkyklam .",
            ".ku'arkyklam .",
            "\u{4cf}ku'arkyklam\u{4cf}",
            ZBALERMORNA_PAUSED_NAME,
        ] {
            let inputs = [
                JvozbaInput::Word("se".to_owned()),
                JvozbaInput::Word(raw.to_owned()),
            ];
            let built = build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &inputs, &token)
                .unwrap_or_else(|error| panic!("{raw:?}: {error:?}"));
            assert_eq!(built.word, "selyku'arkyklam", "{raw:?}");
        }
    }

    /// The borrowed index probe agrees with the lookups that read sources.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_index_probe_agrees_with_the_source_lookups() {
        let dictionary = jbotci_dictionary_data::english();
        for key in [
            "klama",
            "ku'ark",
            "ku'arka",
            "ierx",
            "zzzz",
            "enr",
            "esk",
            "sel",
            "lef",
            "klamrakt",
            "spageti",
            "ku'arkyklam",
            "co'a",
            "selsel",
        ] {
            assert!(is_plain_lookup_key(key), "{key}");
            let lookup = LookupKey::from_stored(key);
            assert_eq!(
                dictionary.has_canonical_index_key(key),
                dictionary.lookup_words(&lookup).next().is_some()
                    || dictionary.lookup_rafsi(&lookup).next().is_some(),
                "{key}"
            );
        }
        for text in ["", "klAma", "sel,klam", "ku'ark y", "hai", "co.a"] {
            assert!(!is_plain_lookup_key(text), "{text}");
        }
    }

    /// A listed final borrowing that is longer than any English key, or that
    /// contains `y`, is found by the search, and its listing changes the
    /// first path exactly as in the reference search.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn listed_long_final_borrowings_choose_the_same_path_as_the_reference() {
        use jbotci_dictionary::{DictionaryEntry, WordType};

        let english = jbotci_dictionary_data::english();
        let lookup = |word: &str| *english.lookup_word(&LookupKey::from_stored(word)).unwrap();
        let (kuarka, klama) = (lookup("ku'arka"), lookup("klama"));
        let token = CancellationToken::never();
        let long = "ku'arky".repeat(60) + "klam";
        for full in ["ku'arkyklam", long.as_str()] {
            let name = format!("ku'arky{full}");
            let bodies = |dictionary: &Dictionary<'_>| {
                let actual = decompose_lujvo_like(dictionary, &name, &token)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    Some(&actual),
                    reference_name_decomposition(dictionary, &name).as_ref()
                );
                actual
                    .segments
                    .iter()
                    .filter(|segment| segment.kind.is_rafsi())
                    .map(|segment| segment.segment.phonemes().as_str().to_owned())
                    .collect::<Vec<_>>()
            };
            let listed = DictionaryEntry {
                word: full,
                word_type: WordType::Fuivla,
                rafsi: &[],
                ..kuarka
            };
            crate::tests::with_source_dictionary(&[kuarka, klama, listed], |dictionary| {
                assert_eq!(bodies(dictionary), ["ku'ark", full]);
            });
            crate::tests::with_source_dictionary(&[kuarka, klama], |dictionary| {
                let mut expected = vec!["ku'ark"; full.matches('y').count() + 1];
                expected.push("klam");
                assert_eq!(bodies(dictionary), expected);
            });
        }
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
