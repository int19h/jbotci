//! Word formatting for the renderers of this crate. The orthography surface
//! API lives in `jbotci_orthography`.

use bityzba::requires;
use jbotci_morphology::{
    LeadingPauseContext, LeadingPauseVowelMode, PhonemeRenderOptions, Phonemes, Word, WordKind,
    word_needs_leading_pause_in_context,
};

#[requires(true)]
#[ensures(true)]
pub(crate) fn format_word_with_options_in_context(
    word: &Word,
    options: PhonemeRenderOptions,
    context: LeadingPauseContext,
) -> String {
    render_word(word, options, context)
}

#[requires(true)]
#[ensures(true)]
fn render_word(word: &Word, options: PhonemeRenderOptions, context: LeadingPauseContext) -> String {
    render_visible_word_surface(word, options, context)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_word_phonemes_without_pause_with_options(
    _kind: WordKind,
    phonemes: &Phonemes,
    options: PhonemeRenderOptions,
) -> String {
    render_phonemes(phonemes, options)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_phonemes(phonemes: &Phonemes, options: PhonemeRenderOptions) -> String {
    #[cfg(test)]
    crate::measurement::phoneme_conversion();
    phonemes.render(options)
}

#[requires(true)]
#[ensures(true)]
fn render_visible_word_surface(
    word: &Word,
    options: PhonemeRenderOptions,
    context: LeadingPauseContext,
) -> String {
    let phonemes = word.phonemes();
    let mut rendered =
        render_word_phonemes_without_pause_with_options(word.kind(), &phonemes, options);
    if word_needs_leading_pause_in_context(word, LeadingPauseVowelMode::FoldedVowels, context) {
        rendered.insert(0, '.');
    }
    if word.kind() == WordKind::Cmevla {
        rendered.push('.');
    }
    rendered
}
