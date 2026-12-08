//! Outputs that the linear word-end loops of #1253 must keep.
//!
//! Each expectation is the output of main before #1253, read with
//! `jbotci vlasei --turtai json`. The inputs reach the cases where a
//! stress mark follows a `y` hyphen, and where a word starts after a
//! comma and a postfix stress mark.

use bityzba::requires;
use jbotci_morphology::{LujvoPart, MorphologyError, Word, segment_words_with_modifiers_recovered};

/// One output unit: a word with its kind, letters and character span, or
/// an error with its code and character span.
#[requires(true)]
#[ensures(true)]
fn render_word(word: &Word) -> String {
    let span = word.span();
    let letters = match word.lujvo_parts() {
        Some(parts) => parts
            .iter()
            .map(|part| match part {
                LujvoPart::Rafsi(phonemes) => phonemes.as_str().to_owned(),
                LujvoPart::Hyphen(phonemes) => format!("({})", phonemes.as_str()),
            })
            .collect::<Vec<_>>()
            .join("+"),
        None => word.phonemes().as_str().to_owned(),
    };
    format!(
        "{:?} {letters} [{}, {}]",
        word.kind(),
        span.char_start,
        span.char_end
    )
}

#[requires(true)]
#[ensures(true)]
fn render(input: &str) -> Vec<String> {
    let result = segment_words_with_modifiers_recovered(input);
    let words = result.words.iter().map(|word| match word.bare_word() {
        Some(word) => render_word(word),
        None => panic!("{input}: unexpected word {word:?}"),
    });
    let errors = result.errors.iter().map(|error| match error {
        MorphologyError::Invalid {
            kind,
            char_start,
            char_end,
            ..
        } => format!("error {} [{char_start}, {char_end}]", kind.code()),
        other => panic!("{input}: unexpected error {other:?}"),
    });
    words.chain(errors).collect()
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_stress_mark_after_a_y_hyphen_keeps_the_main_output() {
    // An uppercase `Y` and a written `ý` are the same stressed hyphen.
    for input in ["spageIYbróda", "spageIýbróda"] {
        assert_eq!(render(input), ["Lujvo spageĭ+(ý)+bróda [0, 12]"], "{input}");
    }
    // With no stress mark in the whole run, the word has no valid stress.
    assert_eq!(
        render("spageIybroda"),
        ["error morphology.unrecognized-word [0, 12]"]
    );
    assert_eq!(render("ku'arkYklama"), ["Lujvo ku'ark+(ý)+klama [0, 12]"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_word_after_a_comma_and_a_postfix_stress_mark_keeps_the_main_output() {
    // The combining acute accent after the comma has no vowel to mark.
    assert_eq!(
        render("ба,\u{301}иa"),
        ["Cmavo ba [0, 2]", "Cmavo ĭa [3, 6]"]
    );
    // The Zbalermorna stress mark stresses the vowel before the comma.
    assert_eq!(
        render("ба,\u{ed98}иa"),
        ["Cmavo bá [0, 2]", "Cmavo ĭa [3, 6]"]
    );
    assert_eq!(
        render("брОда,\u{301}иa"),
        ["Gismu bróda [0, 5]", "Cmavo ĭa [6, 9]"]
    );
}
