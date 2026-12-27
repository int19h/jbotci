//! Unicode superscript and subscript forms of digits and a few signs.
//!
//! Plain-text math writes a short script, such as the `2` of `x²` or the
//! `1` of `x₁`, with these characters. This helper supports the decimal
//! digits and the signs `+ - − = ( )`, and nothing else. Unicode also has
//! script forms for some letters, such as ⁿ (U+207F), ₙ (U+2099) and ₓ
//! (U+2093), but only for part of the alphabet. So the helper leaves out
//! every letter: a script that holds a letter always takes the caller's other
//! form, and the output does not mix the two forms.

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

/// Whether a script sits above or below its base.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptPosition {
    Subscript,
    Superscript,
}

/// The script form of `character` in `position`, if this helper supports
/// the character. `None` means that it does not: the caller must write the
/// script in another way.
///
/// The ASCII hyphen-minus and U+2212 MINUS SIGN both map to the script
/// minus sign.
#[requires(true)]
#[ensures(ret.is_some() == (character.is_ascii_digit() || matches!(character, '+' | '-' | '\u{2212}' | '=' | '(' | ')')))]
pub fn script_character(character: char, position: ScriptPosition) -> Option<char> {
    match position {
        ScriptPosition::Superscript => match character {
            '0' => Some('\u{2070}'),
            '1' => Some('\u{00b9}'),
            '2' => Some('\u{00b2}'),
            '3' => Some('\u{00b3}'),
            '4' => Some('\u{2074}'),
            '5' => Some('\u{2075}'),
            '6' => Some('\u{2076}'),
            '7' => Some('\u{2077}'),
            '8' => Some('\u{2078}'),
            '9' => Some('\u{2079}'),
            '+' => Some('\u{207a}'),
            '-' | '\u{2212}' => Some('\u{207b}'),
            '=' => Some('\u{207c}'),
            '(' => Some('\u{207d}'),
            ')' => Some('\u{207e}'),
            _ => None,
        },
        ScriptPosition::Subscript => match character {
            '0' => Some('\u{2080}'),
            '1' => Some('\u{2081}'),
            '2' => Some('\u{2082}'),
            '3' => Some('\u{2083}'),
            '4' => Some('\u{2084}'),
            '5' => Some('\u{2085}'),
            '6' => Some('\u{2086}'),
            '7' => Some('\u{2087}'),
            '8' => Some('\u{2088}'),
            '9' => Some('\u{2089}'),
            '+' => Some('\u{208a}'),
            '-' | '\u{2212}' => Some('\u{208b}'),
            '=' => Some('\u{208c}'),
            '(' => Some('\u{208d}'),
            ')' => Some('\u{208e}'),
            _ => None,
        },
    }
}
