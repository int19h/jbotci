//! Embedded Lensisku dictionary snapshots.

use bityzba::{invariant, requires};
use jbotci_dictionary::Dictionary;

/// Metadata for a vendored Lensisku dictionary snapshot.
///
/// `definition_count` counts the definitions Lensisku exported and
/// `entry_count` the entries this crate embeds. They differ because an export
/// may carry several definitions of one word, of which the snapshot keeps the
/// one Lensisku's own ranking prefers.
///
/// The type carries no *generated* invariant because its only value is
/// embedded as a `static`, which a validated wrapper cannot initialize.
/// Correctness by construction comes from [`Self::new`] instead: the fields
/// are private, so every value passes its `const` validation — for the
/// embedded `static`, at compile time.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictionarySnapshotMetadata {
    language_tag: &'static str,
    language_realname: &'static str,
    source_language_tag: &'static str,
    format: &'static str,
    positive_scores_only: bool,
    filename: &'static str,
    metadata_url: &'static str,
    download_url: &'static str,
    lensisku_created_at: &'static str,
    sha256: &'static str,
    definition_count: usize,
    entry_count: usize,
}

impl DictionarySnapshotMetadata {
    /// Assemble validated snapshot metadata.
    ///
    /// `const`, so the generated `static` in `dictionary_en.rs` is validated
    /// while it is compiled rather than when it is first read.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per recorded provenance field, in field order; the only caller is machine-generated"
    )]
    #[requires(entry_count <= definition_count, "selection drops definitions, never invents them")]
    #[ensures(ret.entry_count == entry_count && ret.definition_count == definition_count)]
    pub const fn new(
        language_tag: &'static str,
        language_realname: &'static str,
        source_language_tag: &'static str,
        format: &'static str,
        positive_scores_only: bool,
        filename: &'static str,
        metadata_url: &'static str,
        download_url: &'static str,
        lensisku_created_at: &'static str,
        sha256: &'static str,
        definition_count: usize,
        entry_count: usize,
    ) -> Self {
        Self {
            language_tag,
            language_realname,
            source_language_tag,
            format,
            positive_scores_only,
            filename,
            metadata_url,
            download_url,
            lensisku_created_at,
            sha256,
            definition_count,
            entry_count,
        }
    }

    /// Return the tag of the language the definitions are written in.
    #[requires(true)]
    #[ensures(true)]
    pub const fn language_tag(&self) -> &'static str {
        self.language_tag
    }

    /// Return the human-readable name of the definition language.
    #[requires(true)]
    #[ensures(true)]
    pub const fn language_realname(&self) -> &'static str {
        self.language_realname
    }

    /// Return the language of the defined words, `jbo` for every snapshot
    /// jbotci vendors.
    #[requires(true)]
    #[ensures(true)]
    pub const fn source_language_tag(&self) -> &'static str {
        self.source_language_tag
    }

    /// Return the upstream export format.
    #[requires(true)]
    #[ensures(true)]
    pub const fn format(&self) -> &'static str {
        self.format
    }

    /// Report whether the export was restricted to positively scored
    /// definitions.
    #[requires(true)]
    #[ensures(true)]
    pub const fn positive_scores_only(&self) -> bool {
        self.positive_scores_only
    }

    /// Return the vendored snapshot filename.
    #[requires(true)]
    #[ensures(true)]
    pub const fn filename(&self) -> &'static str {
        self.filename
    }

    /// Return the URL the language metadata was resolved from.
    #[requires(true)]
    #[ensures(true)]
    pub const fn metadata_url(&self) -> &'static str {
        self.metadata_url
    }

    /// Return the URL the snapshot was downloaded from.
    #[requires(true)]
    #[ensures(true)]
    pub const fn download_url(&self) -> &'static str {
        self.download_url
    }

    /// Return the moment Lensisku produced the export.
    #[requires(true)]
    #[ensures(true)]
    pub const fn lensisku_created_at(&self) -> &'static str {
        self.lensisku_created_at
    }

    /// Return the SHA-256 of the vendored snapshot file.
    #[requires(true)]
    #[ensures(true)]
    pub const fn sha256(&self) -> &'static str {
        self.sha256
    }

    /// Return the number of definition rows the export carried.
    #[requires(true)]
    #[ensures(ret >= self.entry_count)]
    pub const fn definition_count(&self) -> usize {
        self.definition_count
    }

    /// Return the number of entries this crate embeds.
    #[requires(true)]
    #[ensures(ret <= self.definition_count)]
    pub const fn entry_count(&self) -> usize {
        self.entry_count
    }
}

include!(concat!(env!("OUT_DIR"), "/dictionary_en.rs"));

/// Return the embedded English Lensisku dictionary.
#[requires(true)]
#[ensures(true)]
pub fn english() -> &'static Dictionary<'static> {
    &ENGLISH
}

/// Return metadata for the embedded English Lensisku dictionary snapshot.
#[requires(true)]
#[ensures(ret.entry_count() == ENGLISH.entries().len())]
pub fn english_metadata() -> &'static DictionarySnapshotMetadata {
    &ENGLISH_METADATA
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use bityzba::requires;
    use jbotci_dictionary::{
        DictionaryLujvoEntry, DictionaryLujvoSegment, DictionaryLujvoSegmentKind,
        DictionarySoundEntry, LookupKey, RafsiClaimKind, RafsiSource, WordType,
    };

    use super::*;

    const DICTIONARY_SOUND_INDEX_SKIPS: &str =
        include_str!("../tests/dictionary_sound_index_skips.tsv");

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_dictionary_validates() {
        ENGLISH.validate().expect("embedded dictionary is valid");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_metadata_matches_dictionary() {
        assert_eq!(english_metadata().entry_count(), english().entries().len());
        assert_eq!(
            english_metadata().lensisku_created_at(),
            "2026-12-26T16:08:25Z"
        );
        assert_eq!(english_metadata().definition_count(), 34783);
        assert!(english_metadata().definition_count() > english_metadata().entry_count());
        assert!(!english_metadata().positive_scores_only());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn short_rafsi_candidates_resolve_against_the_embedded_dictionary() {
        let dictionary = english();
        // Every short rafsi `sakli` could claim is already assigned: `sal` to
        // `sakli` itself, and the rest to unrelated official gismu.
        assert_eq!(
            dictionary
                .short_rafsi_candidates("sakli")
                .iter()
                .map(|candidate| (
                    candidate.form.as_str(),
                    candidate.availability.claim_kind(),
                    candidate.availability.claimant_words().to_vec(),
                ))
                .collect::<Vec<_>>(),
            [
                ("kli", "klina"),
                ("sa'i", "sanli"),
                ("sai", "sanmi"),
                ("sak", "sakci"),
                ("sal", "sakli"),
                ("ska", "skari"),
            ]
            .map(|(form, holder)| (
                form,
                Some(RafsiClaimKind::Official),
                vec![holder.to_owned()]
            ))
        );
        assert!(
            dictionary
                .short_rafsi_candidates("nanpe")
                .iter()
                .any(|candidate| candidate.availability.is_free()),
            "the invented gismu nanpe still has free short rafsi"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn short_rafsi_candidates_count_cmavo_claims() {
        // Regression for issue #769: `kam` is the listed rafsi of the cmavo
        // `ka` (CLL 4.6), so it is not available to an invented `kacma`.
        let dictionary = english();
        assert_eq!(
            dictionary
                .short_rafsi_candidates("kacma")
                .iter()
                .map(|candidate| (
                    candidate.form.as_str(),
                    candidate.availability.claim_kind(),
                    candidate.availability.claimant_words().to_vec(),
                ))
                .collect::<Vec<_>>(),
            [
                ("cma", "cmalu"),
                ("ka'a", "katna"),
                ("kac", "kancu"),
                ("kam", "ka"),
            ]
            .map(|(form, holder)| (
                form,
                Some(RafsiClaimKind::Official),
                vec![holder.to_owned()]
            ))
        );
        assert_eq!(
            dictionary
                .lookup_rafsi(&LookupKey::from_stored("kam"))
                .map(|matched| (matched.entry.word, matched.entry.word_type))
                .collect::<Vec<_>>(),
            vec![("ka", WordType::Cmavo)]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refreshed_snapshot_derived_indexes_match_audited_counts() {
        // Sound preprocessing rejects unopened LEhU and unfinished replacement markers.
        // Issue #1093 adds 33 sound entries. Camxes accepts 25 of those fu'ivla.
        // The other 8 are experimental consonant-glide fu'ivla. Camxes rejects those 8.
        assert_eq!(english().sound_index().len(), 31_822);
        assert_eq!(english().lujvo_index().len(), 13_337);

        // The decomposition index is audited by word type and not only in
        // total, because a shift between the two that left the total alone
        // would otherwise pass unnoticed. The lujvo are every lujvo entry
        // except three that morphology rejects: `refgau`, and the new
        // `jarmoldruyzbisna` and `ranmoldruyzbisna` of the 2026-12-24
        // snapshot, which write a `y` after the CCV rafsi `dru`. #1093 adds
        // `islenskygu'e`. Camxes accepts that lujvo. The extended rafsi is
        // `islensky`. The final rafsi is `gu'e`. jbotci stores `islensk`,
        // the hyphen `y`, and `gú'e` from `gugde`. #914 restored 102 cmevla.
        // The 2026-10-30 rename of `zbadjurek` to `zbadjugreku` moves one
        // entry from cmevla to lujvo. The new snapshot labels
        // `xinsovyctisince` as fu'ivla, but its listed rafsi decompose.
        // #1161 round 11 gives the cmevla reader the fu'ivla
        // decomposition, so `no'ordo'yxas` (a whole fu'ivla before its
        // hyphen, then `xas` from `xamsi`, every rafsi sourced) enters
        // the index as one more cmevla. The 2026-12-24 snapshot adds six
        // cmevla that split into rafsi with known sources: `bastip`,
        // `berLIN`, `ladlut`, `mextcad`, `tuksolj`, and `zanxes`. It also
        // adds the phrase `vlali'i fa'o`. `fa'o` ends the text, so the
        // morphology reads that entry as the single lujvo `vlali'i`.
        let entries = english().entries();
        let word_types = english()
            .lujvo_index()
            .iter()
            .map(|entry| entries[entry.entry_index.get()].word_type)
            .collect::<Vec<_>>();

        assert_eq!(
            word_types
                .iter()
                .filter(|word_type| **word_type == WordType::Lujvo)
                .count(),
            13_224
        );
        assert_eq!(
            word_types
                .iter()
                .filter(|word_type| **word_type == WordType::Cmevla)
                .count(),
            111
        );
        assert_eq!(
            english()
                .lujvo_index()
                .iter()
                .map(|row| (&entries[row.entry_index.get()], row.source_words))
                .filter(|(entry, _)| !matches!(entry.word_type, WordType::Lujvo | WordType::Cmevla))
                .map(|(entry, source_words)| (entry.word, entry.word_type, source_words))
                .collect::<Vec<_>>(),
            [
                ("vlali'i fa'o", WordType::Phrase, &["valsi", "linji"][..]),
                (
                    "xinsovyctisince",
                    WordType::Fuivla,
                    &["xindo", "sovda", "citka", "since"][..]
                ),
            ],
            "an unaudited entry entered the decomposition index"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refreshed_snapshot_additions_cover_non_lujvo_word_types() {
        assert_non_lujvo_sound_addition("boxna bu", "phrase", "ˈbox.na bu");
        assert_non_lujvo_sound_addition("gerku bu", "bu-letteral", "ˈger.ku bu");
        assert_non_lujvo_sound_addition("bevda", "experimental gismu", "ˈbev.da");
        assert_non_lujvo_sound_addition("pi'u'i", "experimental cmavo", "pi.ˈhu.hi");
        assert_non_lujvo_sound_addition("plumbago", "fu'ivla", "plum.ˈba.go");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refreshed_snapshot_additions_include_structural_lujvo_derivations() {
        let badjai = lujvo_entry_for_word("badja'i").expect("lujvo entry for badja'i");
        let [bad, jai] = badjai.segments else {
            panic!("badja'i should have two segments");
        };
        assert_lujvo_segment(bad, DictionaryLujvoSegmentKind::Rafsi, "bad", Some("bandu"));
        assert_lujvo_segment(
            jai,
            DictionaryLujvoSegmentKind::Rafsi,
            "já'i",
            Some("jadni"),
        );
        assert_eq!(badjai.source_words, ["bandu", "jadni"]);

        let bendicybia = lujvo_entry_for_word("bendicybi'a").expect("lujvo entry for bendicybi'a");
        let [ben, dic, y, bia] = bendicybia.segments else {
            panic!("bendicybi'a should have four segments");
        };
        assert_lujvo_segment(ben, DictionaryLujvoSegmentKind::Rafsi, "ben", Some("besna"));
        assert_lujvo_segment(dic, DictionaryLujvoSegmentKind::Rafsi, "dic", Some("dikca"));
        assert_lujvo_segment(y, DictionaryLujvoSegmentKind::Hyphen, "y", None);
        assert_lujvo_segment(
            bia,
            DictionaryLujvoSegmentKind::Rafsi,
            "bí'a",
            Some("bilma"),
        );
        assert_eq!(bendicybia.source_words, ["besna", "dikca", "bilma"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refreshed_snapshot_rafsi_enrich_existing_lujvo_derivations() {
        assert_listed_rafsi("jgu", "jguna");
        assert_listed_rafsi("cfo", "jicfo");
        assert_listed_rafsi("jid", "jidge");

        let cemjgu = lujvo_entry_for_word("cemjgu").expect("lujvo entry for cemjgu");
        assert_eq!(cemjgu.source_words, ["cecmu", "jguna"]);
        assert_eq!(
            cemjgu
                .segments
                .last()
                .map(|segment| segment.sources.first().map(|source| source.word)),
            Some(Some("jguna"))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn extracted_rafsi_are_merged_into_the_embedded_dictionary() {
        // The vendored extraction (issue #768) backfills rafsi that the
        // snapshot only ever stated in prose; downstream they are ordinary
        // listed rafsi. Every word named here must still be extraction-only:
        // Lensisku has since recorded structured rafsi for several words the
        // extraction covered (issue #881), and those were dropped from the
        // table, so asserting them here would no longer test the merge.
        assert_extracted_rafsi("celdi", &["cle"]);
        assert_extracted_rafsi("supso", &["sus"]);

        // Losers of the owner-adjudicated conflicts keep no rafsi at all:
        // `dit` went to ditcu and `sus` to supso.
        for word in ["dinti", "smusu"] {
            let entry = english()
                .lookup_word(&LookupKey::from_stored(word))
                .unwrap_or_else(|| panic!("entry for {word}"));
            assert!(
                entry.rafsi.is_empty(),
                "{word} lost its contested rafsi claim and must stay rafsi-free"
            );
        }
        // The extraction's `zam→zai'e` ruling dropped dzama's claim, but
        // Lensisku now records `zam` as dzama's structured experimental
        // rafsi, and `zai'e` holds none; the owner accepted upstream's
        // assignment (2026-10-03), so it arrives as ordinary snapshot data.
        // An entry takes its rafsi from its selected definition only:
        // definitions of one word can be unrelated, so a rafsi proposed by a
        // competing definition is not attached to the one jbotci embeds (owner
        // ruling, 2026-10-03). Lensisku's `maz` sits on a user-contributed
        // definition of `ma`, not on the selected official one.
        let ma = english()
            .lookup_word(&LookupKey::from_stored("ma"))
            .expect("entry for ma");
        assert_eq!(ma.definition_id.get(), 1791);
        assert!(ma.rafsi.is_empty());
        let dzama = english()
            .lookup_word(&LookupKey::from_stored("dzama"))
            .expect("entry for dzama");
        assert_eq!(
            dzama
                .rafsi
                .iter()
                .map(|rafsi| (rafsi.form, rafsi.standing))
                .collect::<Vec<_>>(),
            [("zam", RafsiClaimKind::Experimental)]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn known_entry_is_present() {
        let entry = english()
            .lookup_word(&LookupKey::from_stored("a"))
            .expect("entry for a");
        assert_eq!(entry.word, "a");
        assert_eq!(entry.definition_id.get(), 1339);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn blank_selmaho_fields_are_absent() {
        let entry = english()
            .lookup_word(&LookupKey::from_stored("brode"))
            .expect("entry for brode");
        assert_eq!(entry.selmaho, None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_sound_index_is_sorted_and_tokenized() {
        let mut previous_index = None;
        for sound_entry in english().sound_index() {
            assert!(
                previous_index.is_none_or(|previous| sound_entry.entry_index.get() > previous),
                "sound index entry order regressed at {:?}",
                sound_entry.entry_index
            );
            assert!(!sound_entry.ipa.trim().is_empty());
            assert!(!sound_entry.token_sequence.segments.is_empty());
            assert!(sound_entry.token_sequence.self_similarity.is_finite());
            assert!(sound_entry.token_sequence.self_similarity > 0.0);
            assert!(!sound_entry.pronunciation_targets.targets.is_empty());
            assert!(
                sound_entry
                    .pronunciation_targets
                    .self_similarity
                    .is_finite()
            );
            assert!(sound_entry.pronunciation_targets.self_similarity > 0.0);
            assert_eq!(
                sound_entry.pronunciation_targets.target_count(),
                sound_entry.token_sequence.segment_count()
            );
            previous_index = Some(sound_entry.entry_index.get());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_sound_index_contains_known_standard_ipa() {
        let klama = sound_entry_for_word("klama").expect("sound entry for klama");
        assert_eq!(klama.ipa, "ˈkla.ma");
        assert_eq!(klama.token_sequence.segment_count(), 5);

        let coi = sound_entry_for_word("coi").expect("sound entry for coi");
        assert_eq!(coi.ipa, "ʃoj");
        assert_eq!(coi.token_sequence.segment_count(), 3);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_sound_index_includes_the_pause_after_cy() {
        let entry = sound_entry_for_word("by zei sance").expect("sound entry for by zei sance");
        let ids = [1, 74, 55, 16, 68, 32, 15, 83, 14, 30, 68];
        assert_eq!(entry.ipa, "bə ʔzej ˈsan.ʃe");
        assert_eq!(
            entry.token_sequence.segments,
            ids.map(jbotci_phonetic::IpaSegmentId::from_static_index),
        );
        assert_eq!(
            entry.pronunciation_targets.targets,
            ids.map(jbotci_phonetic::PronunciationTargetId::from_static_index),
        );
        assert_eq!(entry.token_sequence.self_similarity, 305.0);
        assert_eq!(entry.pronunciation_targets.self_similarity, 305.0);

        let rhotic = sound_entry_for_word("ry zei sance").expect("sound entry for ry zei sance");
        assert_eq!(rhotic.token_sequence.segments[0].get(), 17);
        assert_eq!(rhotic.pronunciation_targets.targets[0].get(), 151);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_sound_index_keeps_display_r_separate_from_scoring_target() {
        let prami = sound_entry_for_word("prami").expect("sound entry for prami");
        assert_eq!(
            jbotci_phonetic::ipa_segment_symbol(prami.token_sequence.segments[1]),
            Some("r")
        );
        assert_eq!(
            prami.pronunciation_targets.targets[1],
            jbotci_phonetic::lojban_r_pronunciation_target()
        );
        assert_eq!(
            prami.pronunciation_targets.targets[1].realization_count(),
            7
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_sound_index_skips_match_expected_list() {
        let indexed_entries = english()
            .sound_index()
            .iter()
            .map(|entry| entry.entry_index.get())
            .collect::<BTreeSet<_>>();
        let actual = english()
            .entries()
            .iter()
            .enumerate()
            .filter(|(index, _)| !indexed_entries.contains(index))
            .map(|(_, entry)| format!("{}\t{}", entry.word, entry.word_type.as_str()))
            .collect::<Vec<_>>();
        let expected = expected_sound_index_skips();

        assert_eq!(
            actual, expected,
            "sound-index skip list changed; review standard IPA preprocessing failures"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_lujvo_index_is_sorted_and_structural() {
        let mut previous_index = None;
        let dictionary = english();
        let entries = dictionary.entries();
        let lujvo_index = dictionary.lujvo_index();
        for lujvo_entry in lujvo_index {
            assert!(
                previous_index.is_none_or(|previous| lujvo_entry.entry_index.get() > previous),
                "lujvo index entry order regressed at {:?}",
                lujvo_entry.entry_index
            );
            // The index holds every entry that decomposes, whatever Lensisku
            // classified it as, so only the decomposition's own shape is
            // checked here.
            assert!(lujvo_entry.entry_index.get() < entries.len());
            assert!(!lujvo_entry.segments.is_empty());
            assert!(
                lujvo_entry
                    .segments
                    .iter()
                    .filter(|segment| segment.kind.is_rafsi())
                    .count()
                    >= 2
            );
            assert!(
                lujvo_entry
                    .segments
                    .iter()
                    .all(|segment| !segment.surface.is_empty())
            );
            assert!(lujvo_entry.segments.iter().all(|segment| {
                segment.kind.is_rafsi()
                    || segment.sources.first().map(|source| source.word).is_none()
            }));
            previous_index = Some(lujvo_entry.entry_index.get());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_lujvo_index_contains_cmevla_decompositions() {
        // A name built from rafsi decomposes like any other compound, so the
        // index carries it too rather than stopping at the entries Lensisku
        // typed as lujvo (#914).
        let dictionary = english();
        let entries = dictionary.entries();
        let cmevla_decompositions = dictionary
            .lujvo_index()
            .iter()
            .filter(|lujvo_entry| {
                matches!(
                    entries[lujvo_entry.entry_index.get()].word_type,
                    WordType::Cmevla | WordType::ObsoleteCmevla
                )
            })
            .collect::<Vec<_>>();

        assert!(
            !cmevla_decompositions.is_empty(),
            "no cmevla entry carries a precomputed decomposition"
        );
        // The index only carries a cmevla split whose every rafsi names a
        // word, which is what keeps a name that merely splits cleanly out of
        // the index.
        for lujvo_entry in cmevla_decompositions {
            assert!(
                lujvo_entry
                    .segments
                    .iter()
                    .filter(|segment| segment.kind.is_rafsi())
                    .all(|segment| segment.sources.first().map(|source| source.word).is_some()),
                "{} has an unsourced rafsi",
                entries[lujvo_entry.entry_index.get()].word
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_lujvo_index_contains_known_decomposition() {
        let jbobau = lujvo_entry_for_word("jbobau").expect("lujvo entry for jbobau");
        let segments = jbobau
            .segments
            .iter()
            .map(|segment| {
                (
                    segment.kind,
                    segment.surface,
                    segment.sources.first().map(|source| source.word),
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(
            segments,
            [
                (DictionaryLujvoSegmentKind::Rafsi, "jbó", Some("lojbo")),
                (DictionaryLujvoSegmentKind::Rafsi, "baŭ", Some("bangu")),
            ]
        );
        assert_eq!(jbobau.source_words, ["lojbo", "bangu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_lujvo_index_contains_known_cmevla_decomposition() {
        // `mumymast` is May: `mum` + `mast`, which need the `y` between them
        // because `mm` is not a permissible pair. Nothing about it is
        // borderline, and before #914 the index carried it no parts at all.
        let mumymast = lujvo_entry_for_word("mumymast").expect("lujvo entry for mumymast");
        let segments = mumymast
            .segments
            .iter()
            .map(|segment| {
                (
                    segment.kind,
                    segment.surface,
                    segment.sources.first().map(|source| source.word),
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(
            segments,
            [
                (DictionaryLujvoSegmentKind::Rafsi, "mum", Some("mu")),
                (DictionaryLujvoSegmentKind::Hyphen, "y", None),
                (DictionaryLujvoSegmentKind::Rafsi, "mast", Some("masti")),
            ]
        );
        assert_eq!(mumymast.source_words, ["mu", "masti"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_lujvo_index_splits_r_hyphen_after_initial_cvv_rafsi() {
        let ciartai = lujvo_entry_for_word("ci'artai").expect("lujvo entry for ci'artai");
        let segments = ciartai
            .segments
            .iter()
            .map(|segment| {
                (
                    segment.kind,
                    segment.surface,
                    segment.sources.first().map(|source| source.word),
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(
            segments,
            [
                (DictionaryLujvoSegmentKind::Rafsi, "ci'á", Some("ciska")),
                (DictionaryLujvoSegmentKind::Hyphen, "r", None),
                (DictionaryLujvoSegmentKind::Rafsi, "taĭ", Some("tarmi")),
            ]
        );
        assert_eq!(ciartai.source_words, ["ciska", "tarmi"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalized_word_lookup_preserves_collisions() {
        let words = english()
            .lookup_words(&LookupKey::from_stored("internet"))
            .map(|entry| entry.word)
            .collect::<Vec<_>>();
        assert!(words.contains(&"INternet"));
        assert!(words.contains(&"internet"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rafsi_lookup_includes_listed_and_universal_sources() {
        let listed = english()
            .lookup_rafsi(&LookupKey::from_stored("bau"))
            .map(|matched| (matched.entry.word, matched.source))
            .collect::<Vec<_>>();
        assert!(listed.contains(&(
            "bangu",
            RafsiSource::Listed {
                standing: RafsiClaimKind::Official
            }
        )));

        let universal = english()
            .lookup_rafsi(&LookupKey::from_stored("banl"))
            .map(|matched| (matched.entry.word, matched.source))
            .collect::<Vec<_>>();
        assert!(universal.contains(&("banli", RafsiSource::UniversalShort)));
    }

    #[requires(!word.is_empty())]
    #[ensures(true)]
    fn sound_entry_for_word(word: &str) -> Option<&'static DictionarySoundEntry<'static>> {
        let index = english()
            .entries()
            .iter()
            .position(|entry| entry.word == word)?;
        english()
            .sound_index()
            .iter()
            .find(|entry| entry.entry_index.get() == index)
    }

    #[requires(!word.is_empty())]
    #[ensures(true)]
    fn lujvo_entry_for_word(word: &str) -> Option<&'static DictionaryLujvoEntry<'static>> {
        let index = english()
            .entries()
            .iter()
            .position(|entry| entry.word == word)?;
        english()
            .lujvo_index()
            .iter()
            .find(|entry| entry.entry_index.get() == index)
    }

    #[requires(!word.is_empty() && !word_type.is_empty() && !ipa.is_empty())]
    #[ensures(true)]
    fn assert_non_lujvo_sound_addition(word: &str, word_type: &str, ipa: &str) {
        let entry = english()
            .lookup_word(&LookupKey::from_stored(word))
            .unwrap_or_else(|| panic!("entry for {word}"));
        assert_eq!(entry.word_type.as_str(), word_type);
        assert_eq!(
            sound_entry_for_word(word)
                .unwrap_or_else(|| panic!("sound entry for {word}"))
                .ipa,
            ipa
        );
        assert!(lujvo_entry_for_word(word).is_none());
    }

    #[requires(!surface.is_empty())]
    #[ensures(true)]
    fn assert_lujvo_segment(
        segment: &DictionaryLujvoSegment<'_>,
        kind: DictionaryLujvoSegmentKind,
        surface: &str,
        source_word: Option<&str>,
    ) {
        assert_eq!(segment.kind, kind);
        assert_eq!(segment.surface, surface);
        assert_eq!(
            segment.sources.first().map(|source| source.word),
            source_word
        );
    }

    /// Assert that `word` carries exactly `rafsi`, each resolving back to it.
    #[requires(!word.is_empty() && !rafsi.is_empty())]
    #[ensures(true)]
    fn assert_extracted_rafsi(word: &str, rafsi: &[&str]) {
        let entry = english()
            .lookup_word(&LookupKey::from_stored(word))
            .unwrap_or_else(|| panic!("entry for {word}"));
        assert_eq!(
            entry
                .rafsi
                .iter()
                .map(|value| value.form)
                .collect::<Vec<_>>()
                .as_slice(),
            rafsi,
            "extracted rafsi for {word} did not reach the embedded entry"
        );
        assert!(
            entry
                .rafsi
                .iter()
                .all(|value| value.standing == RafsiClaimKind::Experimental),
            "extracted rafsi for {word} must enter with experimental standing"
        );
        for form in rafsi {
            assert_listed_rafsi(form, word);
        }
    }

    #[requires(!rafsi.is_empty() && !word.is_empty())]
    #[ensures(true)]
    fn assert_listed_rafsi(rafsi: &str, word: &str) {
        assert!(
            english()
                .lookup_rafsi(&LookupKey::from_stored(rafsi))
                .any(|matched| {
                    matched.entry.word == word && matched.source.listed_standing().is_some()
                }),
            "listed rafsi {rafsi} should resolve to {word}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_sound_index_skips() -> Vec<String> {
        DICTIONARY_SOUND_INDEX_SKIPS
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod compound_tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_cmavo_sequence_index_has_audited_coverage() {
        let dictionary = english();
        assert_eq!(dictionary.cmavo_sequence_index().len(), 743);
        assert_eq!(dictionary.max_cmavo_sequence_len(), 8);
        assert!(!dictionary.lookup_cmavo_sequence(&["na", "a"]).is_empty());
        for headword in ["ma;u", "madagasikara", "fa'onai", "o'ebu", "la dontu'u"] {
            assert!(
                dictionary.cmavo_sequence_index().iter().all(|row| row
                    .targets()
                    .iter()
                    .all(|index| dictionary.entry_for_index(*index).unwrap().word != headword)),
                "{headword}"
            );
        }
    }
}
