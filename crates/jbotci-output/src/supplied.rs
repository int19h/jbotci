//! The cmavo that an output writes without a source word.
//!
//! The grammar names the terminator that an absent field stands for, and a
//! place label can name the cmavo `fai`. The canonical text of a cmavo does
//! not say which of its vowels are glides. Only morphology knows that. So
//! each word here comes from one morphology reading of the canonical text,
//! and every output writes it from that reading, as it writes a typed word.
//! The reading also gives the identity of the word. A dictionary lookup uses
//! this identity and never the text that an output shows.

use std::collections::BTreeMap;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use jbotci_morphology::{
    Cmavo, MorphologyOptions, PhonemeRenderOptions, WordKey, WordKind, lex_single_word_shape,
};
use jbotci_orthography::{LojbanOrthography, phoneme_render_options_for_orthography};
use jbotci_process_table::ProcessTable;
use jbotci_syntax::elidable_terminator_for_field;
use jbotci_syntax::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS;
use jbotci_tree::FieldRef;

use crate::surface::render_phonemes;
use crate::tree::word_leaf_in_orthography;

/// A cmavo that an output supplies, with the identity that morphology gives
/// its canonical text.
#[invariant(key.kind == WordKind::Cmavo, "a supplied word is a cmavo")]
#[invariant(
    Cmavo::from_text(key.phonemes.as_str()) == Some(*cmavo),
    "the phonemes spell the supplied cmavo"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuppliedCmavo {
    pub cmavo: Cmavo,
    /// The key that a typed occurrence of the same word has.
    pub key: WordKey,
}

impl SuppliedCmavo {
    /// Read the canonical text of `cmavo` with the lexical word reader.
    ///
    /// The result depends only on `cmavo`, so a process table can hold it.
    #[requires(true)]
    #[ensures(ret.cmavo == cmavo)]
    fn read(cmavo: Cmavo) -> Self {
        let text = cmavo.canonical_text();
        let word = lex_single_word_shape(text, &MorphologyOptions::default())
            .ok()
            .flatten()
            .filter(|word| word.span().byte_start == 0 && word.span().byte_end == text.len())
            .unwrap_or_else(|| panic!("the canonical text of the cmavo {text} is one word"));
        new!(SuppliedCmavo {
            cmavo,
            key: word.key(),
        })
    }

    /// The text of the word in `orthography`, as a word leaf writes it.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn text(&self, orthography: LojbanOrthography, phonemes: PhonemeRenderOptions) -> String {
        let latin = render_phonemes(
            &self.key.phonemes,
            phoneme_render_options_for_orthography(orthography, phonemes),
        );
        word_leaf_in_orthography(WordKind::Cmavo, latin, orthography)
    }
}

/// Every elidable terminator of the grammar, and `fai`, which a place label
/// supplies. An output must not run morphology for each word, because the web
/// view renders on its UI thread. The table is built outside every request
/// account (#1335). Its builder reads only the generated grammar metadata and
/// the default morphology options.
static SUPPLIED_CMAVO: ProcessTable<BTreeMap<Cmavo, SuppliedCmavo>> = ProcessTable::new(|| {
    let mut table = BTreeMap::new();
    for cmavo in GENERATED_MODEL_ELIDABLE_TERMINATORS
        .iter()
        .map(|terminator| terminator.cmavo)
        .chain([Cmavo::Fai])
    {
        table
            .entry(cmavo)
            .or_insert_with(|| SuppliedCmavo::read(cmavo));
    }
    table
});

/// The terminator that an absent `field` stands for, or `None` if the grammar
/// does not let the field be elided.
#[requires(true)]
#[ensures(ret.map(|supplied| supplied.cmavo) == elidable_terminator_for_field(field))]
pub fn supplied_terminator(field: FieldRef) -> Option<&'static SuppliedCmavo> {
    let cmavo = elidable_terminator_for_field(field)?;
    Some(
        SUPPLIED_CMAVO
            .get(&cmavo)
            .expect("the table holds every elidable terminator"),
    )
}

/// The cmavo `fai`, which a place label names.
#[requires(true)]
#[ensures(ret.cmavo == Cmavo::Fai)]
pub(crate) fn supplied_fai() -> &'static SuppliedCmavo {
    SUPPLIED_CMAVO
        .get(&Cmavo::Fai)
        .expect("the table holds the cmavo fai")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use jbotci_morphology::{GlideMark, StressMark, segment_words_with_modifiers};

    use super::*;

    /// The table holds the grammar's terminators and `fai`, and nothing else.
    /// Each entry has the key of the same word in ordinary text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn each_supplied_cmavo_has_the_key_of_the_typed_word() {
        let expected = GENERATED_MODEL_ELIDABLE_TERMINATORS
            .iter()
            .map(|terminator| terminator.cmavo)
            .chain([Cmavo::Fai])
            .collect::<BTreeSet<_>>();
        assert_eq!(
            SUPPLIED_CMAVO.keys().copied().collect::<BTreeSet<_>>(),
            expected
        );
        for (cmavo, supplied) in SUPPLIED_CMAVO.iter() {
            assert_eq!(supplied.cmavo, *cmavo);
            let words = segment_words_with_modifiers(cmavo.canonical_text()).expect("typed word");
            let [word] = words.as_slice() else {
                panic!("{cmavo} is one word: {words:?}");
            };
            let word = word.bare_word().expect("a plain word");
            assert_eq!(supplied.key, word.key(), "{cmavo}");
        }
    }

    /// The marked spellings are written out here, so this test does not
    /// repeat the reading that it checks.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn supplied_words_mark_the_glides_that_the_view_shows() {
        let marked = [
            ("boi", "boĭ", "бой"),
            ("fai", "faĭ", "фай"),
            ("kei", "keĭ", "кей"),
            ("ku'au", "ku'aŭ", "куаў"),
            ("ku'oi", "ku'oĭ", "куой"),
            ("toi", "toĭ", "той"),
            ("vau", "vaŭ", "ваў"),
        ];
        let unmarked = [
            "be'o", "do'u", "fe'u", "ge'u", "ke'e", "ku", "ku'e", "ku'o", "li'u", "lo'o", "lu'u",
            "me'u", "nu'u", "se'u", "te'u", "tu'u", "ve'o",
        ];
        assert_eq!(SUPPLIED_CMAVO.len(), marked.len() + unmarked.len());

        let plain = PhonemeRenderOptions {
            mark_stress: StressMark::None,
            mark_glides: GlideMark::None,
        };
        let caps = PhonemeRenderOptions {
            mark_stress: StressMark::Caps,
            mark_glides: GlideMark::Breve,
        };
        for supplied in SUPPLIED_CMAVO.values() {
            let canonical = supplied.cmavo.canonical_text();
            let entry = marked.iter().find(|(latin, _, _)| *latin == canonical);
            assert_eq!(
                entry.is_none(),
                unmarked.contains(&canonical),
                "{canonical}"
            );
            let latin = entry.map_or(canonical, |(_, latin, _)| latin);
            for options in [PhonemeRenderOptions::default(), caps] {
                assert_eq!(supplied.text(LojbanOrthography::Latin, options), latin);
            }
            assert_eq!(supplied.text(LojbanOrthography::Latin, plain), canonical);
            if let Some((_, _, cyrillic)) = entry {
                // Another orthography always writes the glide.
                for options in [PhonemeRenderOptions::default(), plain] {
                    assert_eq!(
                        supplied.text(LojbanOrthography::Cyrillic, options),
                        *cyrillic
                    );
                }
            }
        }
        let vau = &SUPPLIED_CMAVO[&Cmavo::Vau];
        assert_eq!(
            vau.text(
                LojbanOrthography::Zbalermorna,
                PhonemeRenderOptions::default()
            ),
            "\u{ed93}\u{eda9}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_an_elidable_field_supplies_a_terminator() {
        for terminator in GENERATED_MODEL_ELIDABLE_TERMINATORS {
            let field = FieldRef::new(Some(terminator.field), 0, false);
            assert_eq!(
                supplied_terminator(field).map(|supplied| supplied.cmavo),
                Some(terminator.cmavo)
            );
        }
        assert_eq!(
            supplied_terminator(FieldRef::new(Some("fai"), 0, false)),
            None
        );
        assert_eq!(supplied_terminator(FieldRef::new(None, 0, false)), None);
    }
}
