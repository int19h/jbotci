//! Lojban text inside prose views, such as the book and dictionary entries.
//!
//! A prose view writes Lojban words among text in other languages. It marks
//! no stress, and it writes glides with a breve, the same as every non-Latin
//! orthography must (`phoneme_render_options_for_orthography`). The web
//! reader, the CLI and the MCP tool all use these helpers, so a word reads
//! the same in each of them.

use std::borrow::Cow;

use bityzba::requires;
use jbotci_morphology::{GlideMark, PhonemeRenderOptions, StressMark};

use crate::{
    LojbanOrthography, LujvoFragmentKind, render_lojban_text_for_orthography,
    render_lujvo_fragment_for_orthography,
};

/// The phoneme options of a prose view: no stress marks, and breve glides.
#[requires(true)]
#[ensures(ret.mark_stress == StressMark::None)]
#[ensures(ret.mark_glides == GlideMark::Breve)]
pub fn display_lojban_phoneme_options() -> PhonemeRenderOptions {
    PhonemeRenderOptions {
        mark_stress: StressMark::None,
        mark_glides: GlideMark::Breve,
    }
}

/// `text`, which is Lojban, in `orthography`.
///
/// The morphology finds the words. Text that the morphology rejects stays
/// as it is written, so the reader still sees it. A Latin text is the text
/// itself, and it needs no morphology.
#[requires(true)]
#[ensures(orthography == LojbanOrthography::Latin -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
pub fn display_lojban_text(orthography: LojbanOrthography, text: &str) -> Cow<'_, str> {
    if orthography == LojbanOrthography::Latin {
        return Cow::Borrowed(text);
    }
    render_lojban_text_for_orthography(text, orthography, display_lojban_phoneme_options())
        .map_or(Cow::Borrowed(text), Cow::Owned)
}

/// `text` in `orthography` when it is Lojban, and as it is written when it
/// is not.
#[requires(true)]
#[ensures(!lojban -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
#[ensures(orthography == LojbanOrthography::Latin -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
pub fn display_lojban_text_if(
    orthography: LojbanOrthography,
    text: &str,
    lojban: bool,
) -> Cow<'_, str> {
    if lojban {
        display_lojban_text(orthography, text)
    } else {
        Cow::Borrowed(text)
    }
}

/// One rafsi or bonding hyphen, written alone, in `orthography`.
///
/// A fragment that is not a rafsi or a hyphen shows the error, because no
/// whole word gives it a reading.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn display_lujvo_fragment(
    orthography: LojbanOrthography,
    text: &str,
    kind: LujvoFragmentKind,
) -> String {
    render_lujvo_fragment_for_orthography(text, kind, orthography, display_lojban_phoneme_options())
        .unwrap_or_else(|error| format!("⟨{error}: {text}⟩"))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::ensures;
    use bityzba::requires;

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_text_comes_back_borrowed() {
        // The text is not Lojban. A Latin result is still the text itself,
        // borrowed, and the morphology never sees it.
        let text = "[ not Lojban ]";
        assert!(matches!(
            display_lojban_text(LojbanOrthography::Latin, text),
            Cow::Borrowed(written) if written == text
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_text_stays_as_written() {
        // A run of consonants with no vowel is no Lojban word.
        let text = "zzzz";
        assert!(
            render_lojban_text_for_orthography(
                text,
                LojbanOrthography::Cyrillic,
                display_lojban_phoneme_options()
            )
            .is_err()
        );
        assert!(matches!(
            display_lojban_text(LojbanOrthography::Cyrillic, text),
            Cow::Borrowed(written) if written == text
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lojban_text_uses_the_orthography_with_breve_glides() {
        assert_eq!(
            display_lojban_text(LojbanOrthography::Cyrillic, "coi"),
            "шой"
        );
        assert_eq!(
            display_lojban_text_if(LojbanOrthography::Cyrillic, "coi", false),
            "coi"
        );
    }
}
