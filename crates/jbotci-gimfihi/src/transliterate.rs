//! IPA → Lojban phoneme transliteration for gimfihi source words.
//!
//! Implements `docs/source-word-transliteration.md`. A source word given as a
//! phonetic IPA transcription within the supported inventory is reduced to
//! Lojban scoring letters. The scorer matches candidates against these letters.
//! We normalize the IPA
//! (NFD, drop the affricate tie bar, drop suprasegmentals and quality
//! diacritics, decompose palatalization/labialization/nasalization/rhoticity),
//! collapse stop-plus-fricative affricates to the fricative, snap every
//! remaining phoneme to the nearest Lojban letter, and reject a bare schwa so
//! the caller must commit to a real vowel.

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::{is_consonant, is_vowel};
use unicode_normalization::UnicodeNormalization;

use crate::GimfihiError;

#[requires(true)]
#[ensures(true)]
const fn is_ascii_vowel(byte: u8) -> bool {
    matches!(byte, b'a' | b'e' | b'i' | b'o' | b'u')
}

#[requires(true)]
#[ensures(true)]
const fn is_ascii_consonant(byte: u8) -> bool {
    matches!(
        byte,
        b'b' | b'c'
            | b'd'
            | b'f'
            | b'g'
            | b'j'
            | b'k'
            | b'l'
            | b'm'
            | b'n'
            | b'p'
            | b'r'
            | b's'
            | b't'
            | b'v'
            | b'x'
            | b'z'
    )
}

/// What a base IPA segment snaps to in Lojban.
#[invariant(::Consonant(letters) => !letters.is_empty() && letters.chars().next().is_some_and(is_consonant) && letters.chars().all(|letter| is_consonant(letter) || is_vowel(letter)))]
#[invariant(::Vowel(letters) => !letters.is_empty() && letters.chars().next().is_some_and(is_vowel) && letters.chars().all(|letter| is_consonant(letter) || is_vowel(letter)))]
#[invariant(::Glide(letter) => matches!(*letter, 'i' | 'u'))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Snap {
    /// A consonant base (including `ɲ` → `ni` and `ʎ` → `li`).
    Consonant(&'static str),
    /// A vowel base (including r-colored `ɚ` and `ɝ` → `er`).
    Vowel(&'static str),
    /// A glide (`j ʝ ɥ` → `'i'`, `w ʍ` → `'u'`).
    Glide(char),
    /// No gismu-scoring target: the glottal stop `ʔ` and ʿayn `ʕ`.
    Drop,
    /// The bare schwa `ə`: reject so the caller resolves it to a full vowel.
    RejectSchwa,
}

impl Snap {
    #[requires(true)]
    #[ensures(true)]
    const fn consonant(letters: &'static str) -> Self {
        let bytes = letters.as_bytes();
        assert!(!bytes.is_empty());
        assert!(is_ascii_consonant(bytes[0]));
        let mut index = 0;
        while index < bytes.len() {
            assert!(is_ascii_consonant(bytes[index]) || is_ascii_vowel(bytes[index]));
            index += 1;
        }
        Self(data!(Snap::Consonant(letters)))
    }

    #[requires(true)]
    #[ensures(true)]
    const fn vowel(letters: &'static str) -> Self {
        let bytes = letters.as_bytes();
        assert!(!bytes.is_empty());
        assert!(is_ascii_vowel(bytes[0]));
        let mut index = 0;
        while index < bytes.len() {
            assert!(is_ascii_consonant(bytes[index]) || is_ascii_vowel(bytes[index]));
            index += 1;
        }
        Self(data!(Snap::Vowel(letters)))
    }

    #[requires(true)]
    #[ensures(true)]
    const fn glide(letter: char) -> Self {
        assert!(matches!(letter, 'i' | 'u'));
        Self(data!(Snap::Glide(letter)))
    }

    #[requires(true)]
    #[ensures(true)]
    const fn drop_segment() -> Self {
        Self(data!(Snap::Drop))
    }

    #[requires(true)]
    #[ensures(true)]
    const fn reject_schwa() -> Self {
        Self(data!(Snap::RejectSchwa))
    }
}

/// How a trailing IPA modifier affects the segment it attaches to.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    /// Length, aspiration, emphasis, voicing/quality/tone marks: snap the base.
    Ignore,
    /// Palatalization `ʲ` → an `'i'` glide event.
    Palatalize,
    /// Labialization `ʷ` → a `'u'` glide event.
    Labialize,
    /// Nasalization `◌̃` → a nasal consonant after the unit or consonant.
    Nasalize,
    /// Rhoticity `˞` → a following `'r'` inside a vowel unit.
    Rhotic,
    /// Non-syllabic `◌̯` (`U+032F`) or `◌̑` (`U+0311`) → turns a non-rhotic vowel into a glide.
    NonSyllabic,
}

/// Base IPA segment → Lojban snap. Matched greedily longest-first, so the
/// affricate digraphs (`tʃ`, `ts`, …) win over their leading stop.
const IPA_SNAPS: &[(&str, Snap)] = &[
    // Affricates (a stop plus its matching fricative) collapse to the fricative.
    ("tʃ", Snap::consonant("c")),
    ("dʒ", Snap::consonant("j")),
    ("tɕ", Snap::consonant("c")),
    ("dʑ", Snap::consonant("j")),
    ("ʈʂ", Snap::consonant("c")),
    ("ɖʐ", Snap::consonant("j")),
    ("ts", Snap::consonant("s")),
    ("dz", Snap::consonant("z")),
    ("pf", Snap::consonant("f")),
    // Plosives (dental/alveolar/retroflex and uvular all neutralize).
    ("p", Snap::consonant("p")),
    ("b", Snap::consonant("b")),
    ("t", Snap::consonant("t")),
    ("ʈ", Snap::consonant("t")),
    ("d", Snap::consonant("d")),
    ("ɖ", Snap::consonant("d")),
    ("k", Snap::consonant("k")),
    ("q", Snap::consonant("k")),
    ("g", Snap::consonant("g")),
    ("ɡ", Snap::consonant("g")),
    // Labial fricatives.
    ("f", Snap::consonant("f")),
    ("ɸ", Snap::consonant("f")),
    ("v", Snap::consonant("v")),
    ("ʋ", Snap::consonant("v")),
    // Coronal fricatives (θ → s, ð → z).
    ("s", Snap::consonant("s")),
    ("θ", Snap::consonant("s")),
    ("z", Snap::consonant("z")),
    ("ð", Snap::consonant("z")),
    // Sibilants — postalveolar/alveolo-palatal/retroflex → c / j.
    ("ʃ", Snap::consonant("c")),
    ("ɕ", Snap::consonant("c")),
    ("ʂ", Snap::consonant("c")),
    ("ʒ", Snap::consonant("j")),
    ("ʑ", Snap::consonant("j")),
    ("ʐ", Snap::consonant("j")),
    // Every fricative at or behind the velum → x.
    ("x", Snap::consonant("x")),
    ("ɣ", Snap::consonant("x")),
    ("χ", Snap::consonant("x")),
    ("c\u{0327}", Snap::consonant("x")), // ç, NFD-decomposed to c + combining cedilla
    ("ħ", Snap::consonant("x")),
    ("h", Snap::consonant("x")),
    ("ɦ", Snap::consonant("x")),
    // Nasals (palatal ɲ → n + i-glide).
    ("m", Snap::consonant("m")),
    ("ɱ", Snap::consonant("m")),
    ("n", Snap::consonant("n")),
    ("ŋ", Snap::consonant("n")),
    ("ɳ", Snap::consonant("n")),
    ("ɴ", Snap::consonant("n")),
    ("ɲ", Snap::consonant("ni")),
    // Liquids (palatal ʎ → l + i-glide; every rhotic → r).
    ("l", Snap::consonant("l")),
    ("ɫ", Snap::consonant("l")),
    ("ɭ", Snap::consonant("l")),
    ("ʎ", Snap::consonant("li")),
    ("r", Snap::consonant("r")),
    ("ɾ", Snap::consonant("r")),
    ("ɹ", Snap::consonant("r")),
    ("ɻ", Snap::consonant("r")),
    ("ʀ", Snap::consonant("r")),
    ("ʁ", Snap::consonant("r")),
    ("ɽ", Snap::consonant("r")),
    // Glides.
    ("j", Snap::glide('i')),
    ("ʝ", Snap::glide('i')),
    ("ɥ", Snap::glide('i')),
    ("w", Snap::glide('u')),
    ("ʍ", Snap::glide('u')),
    // No scoring target.
    ("ʔ", Snap::drop_segment()),
    ("ʕ", Snap::drop_segment()),
    // Vowels: front, front-rounded, and central-unrounded → i/e; back and
    // central-rounded → u/o; open → a.
    ("i", Snap::vowel("i")),
    ("ɪ", Snap::vowel("i")),
    ("ɨ", Snap::vowel("i")),
    ("y", Snap::vowel("i")),
    ("ʏ", Snap::vowel("i")),
    ("u", Snap::vowel("u")),
    ("ʊ", Snap::vowel("u")),
    ("ɯ", Snap::vowel("u")),
    ("ʉ", Snap::vowel("u")),
    ("e", Snap::vowel("e")),
    ("ɛ", Snap::vowel("e")),
    ("ø", Snap::vowel("e")),
    ("œ", Snap::vowel("e")),
    ("ɘ", Snap::vowel("e")),
    ("ɜ", Snap::vowel("e")),
    ("o", Snap::vowel("o")),
    ("ɔ", Snap::vowel("o")),
    ("ɤ", Snap::vowel("o")),
    ("ɵ", Snap::vowel("o")),
    ("ɒ", Snap::vowel("o")),
    ("a", Snap::vowel("a")),
    ("æ", Snap::vowel("a")),
    ("ɐ", Snap::vowel("a")),
    ("ɑ", Snap::vowel("a")),
    ("ʌ", Snap::vowel("a")),
    // r-coloured mid-central vowels → e + r.
    ("ɚ", Snap::vowel("er")),
    ("ɝ", Snap::vowel("er")),
    // The bare schwa is rejected.
    ("ə", Snap::reject_schwa()),
];

#[requires(true)]
#[ensures(true)]
fn is_tie_bar(value: char) -> bool {
    matches!(value, '\u{0361}' | '\u{035C}')
}

#[requires(true)]
#[ensures(true)]
fn is_phrase_separator(value: char) -> bool {
    value.is_whitespace() || matches!(value, '/' | '|' | '‖')
}

#[requires(true)]
#[ensures(true)]
fn is_ignored_mark(value: char) -> bool {
    matches!(value, '.' | 'ˈ' | 'ˌ') || ('\u{02E5}'..='\u{02E9}').contains(&value) // tone letters ˥ ˦ ˧ ˨ ˩
}

#[requires(true)]
#[ensures(true)]
fn classify_modifier(value: char) -> Option<Modifier> {
    match value {
        '\u{0303}' => Some(Modifier::Nasalize), // combining tilde ◌̃
        '\u{032F}' | '\u{0311}' => Some(Modifier::NonSyllabic), // non-syllabic ◌̯ / ◌̑
        'ʲ' => Some(Modifier::Palatalize),
        'ʷ' => Some(Modifier::Labialize),
        '˞' => Some(Modifier::Rhotic),
        // Other combining marks (quality, voicing, syllabicity, tone, length).
        marker if ('\u{0300}'..='\u{036F}').contains(&marker) => Some(Modifier::Ignore),
        // Spacing modifier letters (aspiration, length, emphasis, …). Stress
        // and tone marks in this block break segment matching in the main loop.
        marker
            if ('\u{02B0}'..='\u{02FF}').contains(&marker)
                && !is_phrase_separator(marker)
                && !is_ignored_mark(marker) =>
        {
            Some(Modifier::Ignore)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_labial_consonant(value: char) -> bool {
    matches!(value, 'p' | 'b' | 'm' | 'f' | 'v')
}

/// Pending nasal and delayed glide run between surviving IPA segments.
///
/// A consonant tilde never coexists with buffered glides: it settles before
/// any separate glide enters `Glides`.
#[invariant(::Glides => !letters.is_empty() && letters.chars().all(is_vowel))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingState {
    Idle,
    ConsonantNasal,
    VowelNasal,
    Glides {
        letters: String,
        before_nasal: bool,
        glide_nasal: bool,
    },
}

impl PendingState {
    /// Emit a consonant base after settling any preceding nasal or off-glide.
    #[requires(!letters.is_empty() && letters.chars().next().is_some_and(is_consonant))]
    #[ensures(true)]
    fn push_consonant(&mut self, letters: &str, nasal: bool, out: &mut String) {
        let first = letters
            .chars()
            .next()
            .expect("the precondition guarantees a leading consonant");
        let nasal_letter = if is_labial_consonant(first) { 'm' } else { 'n' };
        match std::mem::replace(self, new!(PendingState::Idle)).into_data() {
            data!(PendingState::Idle) => {}
            data!(PendingState::ConsonantNasal) | data!(PendingState::VowelNasal) => {
                out.push(nasal_letter);
            }
            data!(PendingState::Glides {
                letters: glide_letters,
                before_nasal,
                glide_nasal,
            }) => {
                out.push_str(&glide_letters);
                if before_nasal || glide_nasal {
                    out.push(nasal_letter);
                }
            }
        }
        out.push_str(letters);
        if nasal {
            *self = new!(PendingState::ConsonantNasal);
        }
    }

    /// Emit a vowel unit after assigning any buffered glides to this vowel.
    #[requires(!letters.is_empty() && letters.chars().next().is_some_and(is_vowel))]
    #[ensures(true)]
    fn push_vowel(&mut self, letters: &str, rhotic_count: usize, nasal: bool, out: &mut String) {
        let onset_nasal = match std::mem::replace(self, new!(PendingState::Idle)).into_data() {
            data!(PendingState::Idle) => false,
            data!(PendingState::ConsonantNasal) | data!(PendingState::VowelNasal) => {
                out.push('n');
                false
            }
            data!(PendingState::Glides {
                letters: glide_letters,
                before_nasal,
                glide_nasal,
            }) => {
                if before_nasal {
                    out.push('n');
                }
                out.push_str(&glide_letters);
                glide_nasal
            }
        };
        out.push_str(letters);
        for _ in 0..rhotic_count {
            out.push('r');
        }
        if onset_nasal || nasal {
            *self = new!(PendingState::VowelNasal);
        }
    }

    /// Buffer a glide until the next surviving segment or stop decides whether
    /// it belongs to a following vowel or to the preceding unit.
    #[requires(is_vowel(letter))]
    #[ensures(true)]
    fn push_glide(&mut self, letter: char, nasal: bool, out: &mut String) {
        *self = match std::mem::replace(self, new!(PendingState::Idle)).into_data() {
            data!(PendingState::Idle) => new!(PendingState::Glides {
                letters: String::from(letter),
                before_nasal: false,
                glide_nasal: nasal,
            }),
            data!(PendingState::ConsonantNasal) => {
                out.push('n');
                new!(PendingState::Glides {
                    letters: String::from(letter),
                    before_nasal: false,
                    glide_nasal: nasal,
                })
            }
            data!(PendingState::VowelNasal) => new!(PendingState::Glides {
                letters: String::from(letter),
                before_nasal: true,
                glide_nasal: nasal,
            }),
            data!(PendingState::Glides {
                mut letters,
                before_nasal,
                glide_nasal,
            }) => {
                letters.push(letter);
                new!(PendingState::Glides {
                    letters,
                    before_nasal,
                    glide_nasal: glide_nasal || nasal,
                })
            }
        };
    }

    /// Finish any off-glide and pending nasal at a phrase separator or end.
    #[requires(true)]
    #[ensures(true)]
    fn finish_stop(&mut self, out: &mut String) {
        match std::mem::replace(self, new!(PendingState::Idle)).into_data() {
            data!(PendingState::Idle) => {}
            data!(PendingState::ConsonantNasal) | data!(PendingState::VowelNasal) => {
                out.push('n');
            }
            data!(PendingState::Glides {
                letters,
                before_nasal,
                glide_nasal,
            }) => {
                out.push_str(&letters);
                if before_nasal || glide_nasal {
                    out.push('n');
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn apply_trailing_glide_or_rhotic(
    modifier: Modifier,
    pending_glide: &mut Option<(char, bool)>,
    state: &mut PendingState,
    out: &mut String,
) {
    match modifier {
        Modifier::Ignore | Modifier::NonSyllabic => {}
        Modifier::Nasalize => {
            if let Some((_, nasal)) = pending_glide {
                *nasal = true;
            }
        }
        Modifier::Palatalize => {
            if let Some((letter, nasal)) = pending_glide.take() {
                state.push_glide(letter, nasal, out);
            }
            *pending_glide = Some(('i', false));
        }
        Modifier::Labialize => {
            if let Some((letter, nasal)) = pending_glide.take() {
                state.push_glide(letter, nasal, out);
            }
            *pending_glide = Some(('u', false));
        }
        Modifier::Rhotic => {
            if let Some((letter, nasal)) = pending_glide.take() {
                state.push_glide(letter, nasal, out);
            }
            state.push_consonant("r", false, out);
        }
    }
}

#[requires(!remaining.is_empty())]
#[ensures(ret.is_none_or(|(length, _)| length > 0 && length <= remaining.len()))]
fn match_longest(remaining: &str) -> Option<(usize, Snap)> {
    IPA_SNAPS
        .iter()
        .filter(|(symbol, _)| remaining.starts_with(symbol))
        .max_by_key(|(symbol, _)| symbol.len())
        .map(|(symbol, snap)| (symbol.len(), *snap))
}

/// Drop a glide that immediately precedes the identical vowel (`i`-glide + `i`
/// → `i`), which Lojban writes as a single letter; no other doubled vowel
/// sequence arises from the snap.
#[requires(true)]
#[ensures(ret.chars().all(|letter| word.contains(letter)))]
fn collapse_glide_doubles(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut previous = '\0';
    for letter in word.chars() {
        if matches!(letter, 'i' | 'u') && letter == previous {
            continue;
        }
        out.push(letter);
        previous = letter;
    }
    out
}

/// Transliterate supported phonetic IPA into a Lojban gismu-scoring word.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|word| !word.is_empty() && word.chars().all(|letter| is_consonant(letter) || is_vowel(letter))) || ret.is_err())]
pub fn transliterate_ipa_to_lojban(ipa: &str) -> Result<String, GimfihiError> {
    // NFD so precomposed letters (ã, ä, é, …) become base + combining mark, then
    // drop the affricate tie bar so t͡ʃ reads as the digraph tʃ.
    let normalized: String = ipa
        .nfd()
        .filter(|character| !is_tie_bar(*character))
        .collect();

    let invalid = |reason: &str| GimfihiError::InvalidIpa {
        ipa: ipa.to_owned(),
        reason: reason.to_owned(),
    };

    let mut out = String::new();
    let mut state = new!(PendingState::Idle);
    let mut remaining = normalized.as_str();
    while let Some(next) = remaining.chars().next() {
        if is_phrase_separator(next) {
            state.finish_stop(&mut out);
            remaining = &remaining[next.len_utf8()..];
            continue;
        }
        if is_ignored_mark(next) {
            remaining = &remaining[next.len_utf8()..];
            continue;
        }
        // A modifier with no preceding base segment to attach to: drop it.
        if classify_modifier(next).is_some() {
            remaining = &remaining[next.len_utf8()..];
            continue;
        }
        let Some((length, snap)) = match_longest(remaining) else {
            let near: String = remaining.chars().take(8).collect();
            return Err(invalid(&format!(
                "unsupported IPA segment `{next}` near `{near}`. Use narrow phonetic IPA. Only the inventory listed in the gimfihi word instructions is supported."
            )));
        };
        remaining = &remaining[length..];
        match snap.into_data() {
            data!(Snap::RejectSchwa) => {
                return Err(invalid(
                    "the neutral schwa `ə` has no Lojban vowel — transcribe the full vowel it is actually pronounced as",
                ));
            }
            data!(Snap::Drop) => {
                let mut pending_glide = None;
                while let Some(modifier_char) = remaining.chars().next() {
                    let Some(modifier) = classify_modifier(modifier_char) else {
                        break;
                    };
                    apply_trailing_glide_or_rhotic(
                        modifier,
                        &mut pending_glide,
                        &mut state,
                        &mut out,
                    );
                    remaining = &remaining[modifier_char.len_utf8()..];
                }
                if let Some((letter, nasal)) = pending_glide {
                    state.push_glide(letter, nasal, &mut out);
                }
            }
            data!(Snap::Consonant(letters)) => {
                let mut consonant_nasal = false;
                let mut base_emitted = false;
                let mut pending_glide = None;
                while let Some(modifier_char) = remaining.chars().next() {
                    let Some(modifier) = classify_modifier(modifier_char) else {
                        break;
                    };
                    if !base_emitted {
                        match modifier {
                            Modifier::Ignore | Modifier::NonSyllabic => {}
                            Modifier::Nasalize => consonant_nasal = true,
                            Modifier::Palatalize | Modifier::Labialize | Modifier::Rhotic => {
                                state.push_consonant(letters, consonant_nasal, &mut out);
                                base_emitted = true;
                                apply_trailing_glide_or_rhotic(
                                    modifier,
                                    &mut pending_glide,
                                    &mut state,
                                    &mut out,
                                );
                            }
                        }
                    } else {
                        apply_trailing_glide_or_rhotic(
                            modifier,
                            &mut pending_glide,
                            &mut state,
                            &mut out,
                        );
                    }
                    remaining = &remaining[modifier_char.len_utf8()..];
                }
                if !base_emitted {
                    state.push_consonant(letters, consonant_nasal, &mut out);
                }
                if let Some((letter, nasal)) = pending_glide {
                    state.push_glide(letter, nasal, &mut out);
                }
            }
            data!(Snap::Vowel(letters)) => {
                let mut vowel_nasal = false;
                let mut rhotic_count = 0usize;
                let mut non_syllabic = false;
                let mut base_emitted = false;
                let mut pending_glide = None;
                let emit_vowel_base = |state: &mut PendingState,
                                       out: &mut String,
                                       rhotic_count: usize,
                                       vowel_nasal: bool,
                                       non_syllabic: bool| {
                    if non_syllabic && rhotic_count == 0 && letters.len() == 1 {
                        let vowel_letter = letters
                            .chars()
                            .next()
                            .expect("a single-byte vowel mapping has one vowel letter");
                        state.push_glide(vowel_letter, vowel_nasal, out);
                    } else {
                        state.push_vowel(letters, rhotic_count, vowel_nasal, out);
                    }
                };
                while let Some(modifier_char) = remaining.chars().next() {
                    let Some(modifier) = classify_modifier(modifier_char) else {
                        break;
                    };
                    if !base_emitted {
                        match modifier {
                            Modifier::Ignore => {}
                            Modifier::Nasalize => vowel_nasal = true,
                            Modifier::Rhotic => rhotic_count += 1,
                            Modifier::NonSyllabic => non_syllabic = true,
                            Modifier::Palatalize | Modifier::Labialize => {
                                emit_vowel_base(
                                    &mut state,
                                    &mut out,
                                    rhotic_count,
                                    vowel_nasal,
                                    non_syllabic,
                                );
                                base_emitted = true;
                                apply_trailing_glide_or_rhotic(
                                    modifier,
                                    &mut pending_glide,
                                    &mut state,
                                    &mut out,
                                );
                            }
                        }
                    } else {
                        apply_trailing_glide_or_rhotic(
                            modifier,
                            &mut pending_glide,
                            &mut state,
                            &mut out,
                        );
                    }
                    remaining = &remaining[modifier_char.len_utf8()..];
                }
                if !base_emitted {
                    emit_vowel_base(
                        &mut state,
                        &mut out,
                        rhotic_count,
                        vowel_nasal,
                        non_syllabic,
                    );
                }
                if let Some((letter, nasal)) = pending_glide {
                    state.push_glide(letter, nasal, &mut out);
                }
            }
            data!(Snap::Glide(letter)) => {
                let mut pending_glide = Some((letter, false));
                while let Some(modifier_char) = remaining.chars().next() {
                    let Some(modifier) = classify_modifier(modifier_char) else {
                        break;
                    };
                    apply_trailing_glide_or_rhotic(
                        modifier,
                        &mut pending_glide,
                        &mut state,
                        &mut out,
                    );
                    remaining = &remaining[modifier_char.len_utf8()..];
                }
                if let Some((letter, nasal)) = pending_glide {
                    state.push_glide(letter, nasal, &mut out);
                }
            }
        }
    }
    state.finish_stop(&mut out);
    let collapsed = collapse_glide_doubles(&out);
    if collapsed.is_empty() {
        return Err(invalid(
            "no Lojban-scoring sounds remain after transliteration",
        ));
    }
    Ok(collapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[requires(true)]
    #[ensures(true)]
    fn lojban(ipa: &str) -> String {
        transliterate_ipa_to_lojban(ipa).expect("valid IPA")
    }

    #[requires(true)]
    #[ensures(true)]
    fn code_spans(text: &str) -> Vec<&str> {
        let parts: Vec<_> = text.split('`').collect();
        assert_eq!(parts.len() % 2, 1, "unclosed code span");
        let spans: Vec<_> = parts.into_iter().skip(1).step_by(2).collect();
        assert!(
            spans.iter().all(|span| !span.trim().is_empty()),
            "empty code span"
        );
        spans
    }

    #[requires(true)]
    #[ensures(true)]
    fn section<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
        assert_eq!(
            text.matches(start).count(),
            1,
            "missing or repeated section start"
        );
        assert_eq!(
            text.matches(end).count(),
            1,
            "missing or repeated section end"
        );
        text.split_once(start)
            .unwrap()
            .1
            .split_once(end)
            .expect("section order")
            .0
    }

    #[requires(true)]
    #[ensures(true)]
    fn tool_ipa_documentation() -> String {
        let source = include_str!("../../../apps/jbotci/src/tool.rs");
        let source = section(
            source,
            "pub struct ToolGimfihiSource {",
            "pub word: String,",
        );
        let word = source.split_once("pub language: String,").unwrap().1;
        word.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                line.trim()
                    .strip_prefix("///")
                    .expect("unrecognized word docstring structure")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Code spans contain IPA. Source spelling uses italics.
    #[requires(true)]
    #[ensures(true)]
    fn assert_documented_ipa(text: &str) {
        let tool = tool_ipa_documentation();
        let documentation = section(
            &tool,
            "Use standard IPA from this inventory;",
            "Reason carefully",
        );
        let supported: std::collections::BTreeSet<_> = code_spans(documentation)
            .into_iter()
            .flat_map(|span| span.nfd())
            .collect();
        let spans = code_spans(text);
        assert!(!spans.is_empty(), "the document must contain IPA examples");
        for span in spans {
            for symbol in span.split_whitespace() {
                let symbol = symbol.trim_matches(['[', ']', '(', ')']).replace('◌', "a");
                assert!(!symbol.is_empty(), "empty IPA symbol");
                assert!(
                    symbol.nfd().all(|part| supported.contains(&part)),
                    "documented IPA `{symbol}` is outside the tool inventory and examples"
                );
                // A vowel supplies a base for standalone modifiers and tie bars.
                transliterate_ipa_to_lojban(&format!("a{symbol}")).unwrap_or_else(|error| {
                    panic!("documented IPA `{symbol}` was rejected: {error}")
                });
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_ipa_examples(text: &str) {
        assert_documented_ipa(text);
        assert!(text.contains('→'), "missing IPA example");
        for target in text.split('→').skip(1) {
            let target = target
                .trim_start()
                .strip_prefix('`')
                .expect("IPA example must be a code span");
            let value = target.split_once('`').expect("unclosed IPA example").0;
            transliterate_ipa_to_lojban(value.trim_matches(['[', ']'])).unwrap();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_skill_table(text: &str) {
        let mut rows = text.lines().filter(|line| !line.trim().is_empty());
        assert_eq!(rows.next().unwrap().trim(), "| Lang | Word | IPA | note |");
        assert_eq!(rows.next().unwrap().trim(), "|------|------|-----|------|");
        let mut count = 0;
        for row in rows {
            let row = row.trim();
            let cells: Vec<_> = row
                .strip_prefix('|')
                .and_then(|row| row.strip_suffix('|'))
                .expect("unrecognized table row")
                .split('|')
                .map(str::trim)
                .collect();
            assert_eq!(cells.len(), 4, "unrecognized table columns");
            assert!(
                !cells[0].is_empty() && !cells[1].is_empty(),
                "empty source cell"
            );
            let ipa = cells[2]
                .strip_prefix('`')
                .and_then(|value| value.strip_suffix('`'))
                .expect("IPA cell must be a code span");
            assert!(!ipa.contains('`'), "unrecognized IPA cell");
            assert_documented_ipa(cells[2]);
            transliterate_ipa_to_lojban(ipa).unwrap();
            let notes = code_spans(cells[3]);
            if !notes.is_empty() {
                assert_documented_ipa(cells[3]);
            }
            count += 1;
        }
        assert!(count > 0, "missing table data rows");
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_skill_json(text: &str) {
        let parts: Vec<_> = text.split("```").collect();
        assert!(parts.len() > 1, "missing JSON examples");
        assert_eq!(parts.len() % 2, 1, "unclosed JSON example");
        for block in parts.into_iter().skip(1).step_by(2) {
            let json = block
                .strip_prefix("json\n")
                .expect("unrecognized example fence");
            // The introductory example contains a full-line placeholder comment.
            let json = json
                .lines()
                .filter(|line| {
                    if line.trim_start().starts_with("//") {
                        assert_eq!(
                            line.trim(),
                            "// ... one per preset language",
                            "unrecognized JSON comment"
                        );
                        false
                    } else {
                        true
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let value: serde_json::Value =
                serde_json::from_str(&json).expect("unrecognized JSON example");
            let sources = value
                .get("sources")
                .and_then(serde_json::Value::as_array)
                .expect("missing JSON sources");
            assert!(!sources.is_empty(), "empty JSON sources");
            for source in sources {
                let word = source
                    .get("word")
                    .and_then(serde_json::Value::as_str)
                    .expect("unrecognized JSON source");
                assert_documented_ipa(&format!("`{word}`"));
                transliterate_ipa_to_lojban(word).unwrap();
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_reference_layout(reference: &str) {
        let sections: Vec<_> = reference.split("## ").skip(1).collect();
        // Pin paragraph structure without copying IPA symbols. A markup change
        // must update the reader, so it cannot silently remove a transcription.
        let layouts: &[&[usize]] = &[
            &[0, 9, 2, 2, 0, 0, 0],
            &[7, 0, 8, 0, 5, 0],
            &[0, 11, 8, 6, 6, 8, 5, 4, 4, 10, 4],
            &[10],
        ];
        assert_eq!(
            sections.len(),
            layouts.len(),
            "unrecognized reference sections"
        );
        for (section, layout) in sections.into_iter().zip(layouts) {
            let body = section.split_once('\n').unwrap().1.trim();
            let paragraphs: Vec<_> = body.split("\n\n").collect();
            assert_eq!(
                paragraphs.len(),
                layout.len(),
                "unrecognized reference paragraphs"
            );
            for (paragraph, count) in paragraphs.into_iter().zip(*layout) {
                assert_eq!(
                    code_spans(paragraph).len(),
                    *count,
                    "unrecognized reference paragraph"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tool_word_inventory_and_examples_are_accepted() {
        let word = tool_ipa_documentation();
        let inventory = section(
            &word,
            "Use standard IPA from this inventory;",
            "Examples (word → IPA):",
        );
        // Pin the layout, not the symbols. Missing quotes and extra rows must fail.
        let lines: Vec<_> = inventory
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let counts = [2, 4, 1, 2, 3, 3, 3, 2];
        assert_eq!(lines.len(), counts.len(), "unrecognized inventory rows");
        for (line, count) in lines.into_iter().zip(counts) {
            assert_eq!(code_spans(line).len(), count, "unrecognized inventory row");
        }
        assert_documented_ipa(inventory);
        let examples = section(&word, "Examples (word → IPA):", "Reason carefully");
        assert_eq!(code_spans(examples).len(), 9, "unrecognized tool examples");
        assert_ipa_examples(examples);
        let prefix = word
            .split_once("Use standard IPA from this inventory;")
            .unwrap()
            .0;
        let spans = code_spans(prefix);
        assert_eq!(spans.len(), 2, "unrecognized word instructions");
        for span in spans {
            if span == "ə" {
                assert!(transliterate_ipa_to_lojban(span).is_err());
            } else {
                assert_documented_ipa(&format!("`{span}`"));
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn skill_transcriptions_are_accepted() {
        let reference = include_str!(
            "../../../apps/jbotci-server/resources/skills/gismu-making/references/ipa-transcription.md"
        );
        let headings: Vec<_> = reference
            .lines()
            .filter(|line| line.starts_with("## "))
            .collect();
        assert_eq!(
            headings,
            [
                "## The rules",
                "## Supported IPA inventory",
                "## Per-language gotchas",
                "## Examples (word → IPA)"
            ]
        );
        assert_reference_layout(reference);
        let (prefix, body) = reference.split_once("## The rules").unwrap();
        assert_eq!(
            code_spans(prefix).len(),
            3,
            "unrecognized reference introduction"
        );
        assert!(
            code_spans(prefix).iter().all(|span| *span == "gimfihi"),
            "unrecognized reference introduction code span"
        );
        assert_documented_ipa(body);
        let examples = body.split_once("## Examples (word → IPA)").unwrap().1;
        let mut count = 0;
        for line in examples.lines().filter(|line| !line.trim().is_empty()) {
            if line.starts_with("- ") {
                assert_ipa_examples(line);
                count += 1;
            } else {
                assert!(line.starts_with("  "), "unrecognized example row");
            }
        }
        assert!(count > 0, "missing example rows");
        assert_ipa_examples(examples);
        let skill =
            include_str!("../../../apps/jbotci-server/resources/skills/gismu-making/SKILL.md");
        let worked = section(skill, "## Worked example — a gismu for \"cat\"", "\nCall:");
        let start = worked
            .find("| Lang | Word | IPA | note |")
            .expect("missing IPA table");
        assert!(
            !worked[..start].contains('|'),
            "unrecognized data before table header"
        );
        assert_skill_table(&worked[start..]);
        assert_skill_json(skill);
    }

    #[test]
    #[should_panic(expected = "documented IPA `aβa` is outside")]
    #[requires(true)]
    #[ensures(true)]
    fn skill_table_rejects_ipa_with_an_unquoted_language_cell() {
        assert_skill_table(
            "| Lang | Word | IPA | note |\n|------|------|-----|------|\n| spa | gato | `aβa` | noun |",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn drift_readers_refuse_unrecognized_structure() {
        assert!(
            std::panic::catch_unwind(|| assert_skill_table(
                "| Lang | Word | IPA | note |\n|------|------|-----|------|\nspa gato `gat`"
            ))
            .is_err()
        );
        assert!(std::panic::catch_unwind(|| assert_skill_table("| Lang | Word | IPA | note |\n|------|------|-----|------|\n| spa | gato | gat | noun |")).is_err());
        assert!(std::panic::catch_unwind(|| assert_documented_ipa("`a` `")).is_err());
        assert!(std::panic::catch_unwind(|| assert_documented_ipa("`a` ``")).is_err());
        assert!(
            std::panic::catch_unwind(|| assert_ipa_examples("cat → `kat`; dog → aβa")).is_err()
        );
        assert!(std::panic::catch_unwind(|| section("start end start", "start", "end")).is_err());
        assert!(
            std::panic::catch_unwind(|| assert_skill_json(
                "```json\n{\"sources\":[{\"language\":\"spa\"}]}\n```"
            ))
            .is_err()
        );
        assert!(
            std::panic::catch_unwind(|| assert_skill_json(
                "```json\n{\"sources\":[{\"word\":\"aβa\"}]}\n```"
            ))
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_layout_refuses_missing_quotes_and_extra_content() {
        let reference = include_str!(
            "../../../apps/jbotci-server/resources/skills/gismu-making/references/ipa-transcription.md"
        );
        let inventory = section(
            reference,
            "## Supported IPA inventory",
            "## Per-language gotchas",
        );
        let span = code_spans(inventory)[0];
        let changed = reference.replacen(&format!("`{span}`"), span, 1);
        assert!(std::panic::catch_unwind(|| assert_reference_layout(&changed)).is_err());
        let changed = format!("{reference}\n\nNew data row without a code span.");
        assert!(std::panic::catch_unwind(|| assert_reference_layout(&changed)).is_err());
        assert!(std::panic::catch_unwind(|| assert_skill_json("``` json\n{}\n```")).is_err());
        assert!(
            std::panic::catch_unwind(|| assert_skill_json(
                "```json\n// hidden source row\n{}\n```"
            ))
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unsupported_segment_error_states_the_inventory_contract() {
        let error = transliterate_ipa_to_lojban("aβa").unwrap_err().to_string();
        assert!(error.contains("unsupported IPA segment `β`"));
        assert!(error.contains("Use narrow phonetic IPA."));
        assert!(
            error.contains(
                "Only the inventory listed in the gimfihi word instructions is supported."
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worked_examples_from_the_spec() {
        assert_eq!(lojban("jʊŋɕin"), "iuncin");
        assert_eq!(lojban("ɕy"), "ci");
        assert_eq!(lojban("kæt"), "kat");
        assert_eq!(lojban("ɡat"), "gat");
        assert_eq!(lojban("haʊs"), "xaus");
        assert_eq!(lojban("spasʲiba"), "spasiba");
        assert_eq!(lojban("kitaːb"), "kitab");
        assert_eq!(lojban("ħasan"), "xasan");
        assert_eq!(lojban("bɔ̃"), "bon");
        assert_eq!(lojban("ty"), "ti");
        assert_eq!(lojban("ʃøːn"), "cen");
        assert_eq!(lojban("ɡʁyːn"), "grin");
        assert_eq!(lojban("sɯɕi"), "suci");
        assert_eq!(lojban("t͡ʃaːj"), "cai");
        assert_eq!(lojban("pɐ̃w̃"), "paun");
        assert_eq!(lojban("bʱalo"), "balo");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phonetic_tokenizer_accepts_every_classic_transliterator_base_symbol() {
        for (symbol, _) in IPA_SNAPS {
            jbotci_phonetic::tokenize_ipa_text(symbol).unwrap_or_else(|error| {
                panic!("phonetic scorer rejected classic IPA base `{symbol}`: {error}")
            });
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phonetic_tokenizer_accepts_twelve_language_inventory_spot_checks() {
        for (language, transcriptions) in [
            ("cmn", &["ɕi", "tɕʰi", "ʈʂʰa"][..]),
            ("hin", &["ɖʱɑ̃l"][..]),
            ("eng", &["bɪt", "ʃʊd", "bɝd"][..]),
            ("spa", &["kaθa", "aɲo", "kaʎe"][..]),
            ("rus", &["nʲet"][..]),
            ("ara", &["sˤaːd", "ħaːl"][..]),
            ("fra", &["ɥi", "bɔ̃"][..]),
            ("ben", &["bʱɑ̃lo"][..]),
            ("por", &["pɐ̃w̃"][..]),
            ("msa", &["ʔəmas"][..]),
            ("jpn", &["sɯ̟ɕiː"][..]),
            ("deu", &["pfaɪ̯f", "ʃøːn"][..]),
        ] {
            for transcription in transcriptions {
                jbotci_phonetic::tokenize_ipa_text(transcription).unwrap_or_else(|error| {
                    panic!(
                        "phonetic scorer rejected {language} transcription `{transcription}`: {error}"
                    )
                });
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_back_fricative_snaps_to_x() {
        for fricative in ["x", "ɣ", "χ", "ç", "ħ", "h", "ɦ"] {
            assert_eq!(lojban(&format!("{fricative}a")), "xa", "{fricative}a");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn affricates_collapse_to_the_fricative() {
        assert_eq!(lojban("t͡ʃa"), "ca");
        assert_eq!(lojban("tʃa"), "ca");
        assert_eq!(lojban("d͡ʒa"), "ja");
        assert_eq!(lojban("t͡sa"), "sa");
        assert_eq!(lojban("p͡fa"), "fa");
        assert_eq!(lojban("t͡ɕa"), "ca");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn front_rounded_unrounds_and_back_unrounded_stays_back() {
        assert_eq!(lojban("y"), "i");
        assert_eq!(lojban("ø"), "e");
        assert_eq!(lojban("œ"), "e");
        assert_eq!(lojban("ɯ"), "u");
        assert_eq!(lojban("ɤ"), "o");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nasal_vowels_decompose_with_place_assimilation() {
        assert_eq!(lojban("ɑ̃"), "an");
        assert_eq!(lojban("ɛ̃"), "en");
        assert_eq!(lojban("ɔ̃"), "on");
        assert_eq!(lojban("ɑ̃pa"), "ampa"); // m before a labial
        assert_eq!(lojban("ɑ̃ta"), "anta"); // n otherwise
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nasal_unit_grouping_matches_every_table_row() {
        let rows: &[(&str, Option<&str>)] = &[
            // Labials and non-labials across dots, stress, tone, and length.
            ("kã.pa", Some("kampa")),
            ("kã.ba", Some("kamba")),
            ("kã.ma", Some("kamma")),
            ("kã.fa", Some("kamfa")),
            ("kã.va", Some("kamva")),
            ("kã.pfa", Some("kamfa")),
            ("kã.ɸa", Some("kamfa")),
            ("kã.ʋa", Some("kamva")),
            ("kã.ɱa", Some("kamma")),
            ("kã.ta", Some("kanta")),
            ("kã.ɲa", Some("kannia")),
            ("kã.ʎa", Some("kanlia")),
            ("kãˈpa", Some("kampa")),
            ("kãˌpa", Some("kampa")),
            ("kã˥pa", Some("kampa")),
            ("kã˦pa", Some("kampa")),
            ("kã˧pa", Some("kampa")),
            ("kã˨pa", Some("kampa")),
            ("kã˩pa", Some("kampa")),
            ("kã.ˌ˥pa", Some("kampa")),
            ("kãpa", Some("kampa")),
            ("kãːpa", Some("kampa")),
            // Vowel hiatus and multiple nasal vowels (marked and plain).
            ("ɑ̃.o", Some("ano")),
            ("ɑ̃.u", Some("anu")),
            ("ɑ̃o", Some("ano")),
            ("ɑ̃u", Some("anu")),
            ("ɑ̃i", Some("ani")),
            ("ɑ̃ɪ", Some("ani")),
            ("sɐ̃.ˈa.ba", Some("sanaba")),
            ("sɐ̃aba", Some("sanaba")),
            ("ĩ.ˈɐ̃.mi", Some("inammi")),
            ("ˈĩ.ɐ̃", Some("inan")),
            ("ĩɐ̃mi", Some("inammi")),
            ("ĩɐ̃", Some("inan")),
            // R-colored vowels and attached rhoticity.
            ("kã.ɚ", Some("kaner")),
            ("kã.ɝ", Some("kaner")),
            ("kãɚ", Some("kaner")),
            ("kãɝ", Some("kaner")),
            ("kãe˞", Some("kaner")),
            ("kɚ̃a", Some("kerna")),
            ("kẽ˞a", Some("kerna")),
            ("kẽ˞pa", Some("kermpa")),
            ("kã˞a", Some("karna")),
            ("kɝ̃pa", Some("kermpa")),
            // Off-glides (final or before consonant).
            ("mɐ̃j", Some("main")),
            ("mɐ̃.j", Some("main")),
            ("mɐ̃j̃", Some("main")),
            ("mɐ̃w", Some("maun")),
            ("mɐ̃.w", Some("maun")),
            ("pɐ̃w̃", Some("paun")),
            ("kãj", Some("kain")),
            ("kãʝ", Some("kain")),
            ("kãɥ", Some("kain")),
            ("kãʍ", Some("kaun")),
            ("kã.w̃pa", Some("kaumpa")),
            ("kãwpa", Some("kaumpa")),
            ("kã.jta", Some("kainta")),
            ("kãjta", Some("kainta")),
            // Onset glides before a following vowel.
            ("œ̃.ja.uʁ", Some("eniaur")),
            ("kã.wa", Some("kanua")),
            ("kãwˈa", Some("kanua")),
            ("œ̃jauʁ", Some("eniaur")),
            ("kãja", Some("kania")),
            ("kãʝa", Some("kania")),
            ("kãɥa", Some("kania")),
            ("kãwa", Some("kanua")),
            ("kãʍa", Some("kanua")),
            ("kãj̃a", Some("kanian")),
            ("kãw̃a", Some("kanuan")),
            ("kãwãpa", Some("kanuampa")),
            ("kãw̃ãpa", Some("kanuampa")),
            ("kãwɚ", Some("kanuer")),
            ("kãwi", Some("kanui")),
            ("kãji", Some("kani")),
            ("kãjwa", Some("kaniua")),
            // Dropped sounds (ʔ, ʕ) and final marks.
            ("kã.ʔpa", Some("kampa")),
            ("kã.ʕpa", Some("kampa")),
            ("kãʔa", Some("kana")),
            ("kãʔwa", Some("kanua")),
            ("kãwʔa", Some("kanua")),
            ("kãwʕpa", Some("kaumpa")),
            ("kãʔ", Some("kan")),
            ("kã.", Some("kan")),
            ("kã", Some("kan")),
            // Phrase separators and raw whitespace.
            ("kã/pa", Some("kanpa")),
            ("kã|pa", Some("kanpa")),
            ("kã‖pa", Some("kanpa")),
            ("kã pa", Some("kanpa")),
            ("kãw/a", Some("kauna")),
            ("kãw/pa", Some("kaunpa")),
            // Consonant tildes and palatalization/labialization glides.
            ("k̃a", Some("kna")),
            ("kãp̃a", Some("kampna")),
            ("k̃pa", Some("kmpa")),
            ("kãpʲa", Some("kampia")),
            ("kãpʷa", Some("kampua")),
            ("kãtʲa", Some("kantia")),
            ("kãkʷa", Some("kankua")),
            ("kãʲa", Some("kania")),
            ("kãʷa", Some("kanua")),
            ("kãʲˈa", Some("kania")),
            ("kãʷˈa", Some("kanua")),
            ("kãʲpa", Some("kaimpa")),
            ("kãʷpa", Some("kaumpa")),
            ("kãʲ", Some("kain")),
            ("kãʷ", Some("kaun")),
            // Affricate break, tie bar, schwa rejection, and CLI example words.
            ("at.sa", Some("atsa")),
            ("at͡sa", Some("asa")),
            ("kã.ə", None),
            ("ˈkɐ̃.pu", Some("kampu")),
            ("ˈkɐ̃pu", Some("kampu")),
            // Non-syllabic vowels (U+032F / U+0311): off-glides, onset glides,
            // homorganic collapse, and no-op controls on non-vowels / rhotics.
            ("ˈpɐ̃ʊ̯̃", Some("paun")),
            ("ˈpɐ̃.ʊ̯̃", Some("paun")),
            ("ˈmɐ̃ɪ̯̃", Some("main")),
            ("ˈmɐ̃.ɪ̯̃", Some("main")),
            ("kɐ̃ˈsɐ̃ʊ̯̃", Some("kansaun")),
            ("ˈpõɪ̯̃", Some("poin")),
            ("pɐ̃y̑̃", Some("pain")),
            ("ˈmũɪ̯̃.tu", Some("muintu")),
            ("ˈmũɪ̯̃tu", Some("muintu")),
            ("ˈlĩɪ̯̃.pu", Some("limpu")),
            ("ˈsĩɪ̯̃", Some("sin")),
            ("ˈũʊ̯̃", Some("un")),
            ("ˈpɐ̃ʊ̯", Some("paun")),
            ("ˈmɐ̃ɪ̯", Some("main")),
            ("ˈɡão̯", Some("gaon")),
            ("kãʊ̯pa", Some("kaumpa")),
            ("kã.ʊ̯pa", Some("kaumpa")),
            ("pɐʊ̯̃", Some("paun")),
            ("kãʊ̯a", Some("kanua")),
            ("kã.ʊ̯a", Some("kanua")),
            ("kãʊ̯̃a", Some("kanuan")),
            ("ˈpõɪ̯̃.ẽɪ̯̃", Some("poniein")),
            ("u̯ebo", Some("uebo")),
            ("kã.pu̯a", Some("kampua")),
            ("leɪ̯t", Some("leit")),
            ("aʊ̯ɚ̯", Some("auer")),
            ("kãp̯a", Some("kampa")),
            ("kãj̯a", Some("kania")),
            ("kãʔ̯a", Some("kana")),
            ("kãe˞̯", Some("kaner")),
        ];

        for &(input, expected) in rows {
            match expected {
                Some(word) => assert_eq!(lojban(input), word, "{input}"),
                None => assert!(
                    matches!(
                        transliterate_ipa_to_lojban(input),
                        Err(GimfihiError::InvalidIpa { .. })
                    ),
                    "{input} must fail with InvalidIpa"
                ),
            }
        }

        // CLI whitespace removal resolves `[kã pa]` to `kampa`.
        let resolved = crate::resolve_source_word("[kã pa]").expect("CLI bracketed input");
        assert_eq!(resolved.word, "kampa");
    }

    #[requires(!ipa.chars().any(is_phrase_separator))]
    #[ensures(!ret.is_empty())]
    fn dot_between_complete_segments(ipa: &str) -> String {
        let normalized: String = ipa
            .nfd()
            .filter(|character| !is_tie_bar(*character))
            .collect();
        let mut segments = Vec::new();
        let mut remaining = normalized.as_str();
        while let Some(next) = remaining.chars().next() {
            if is_ignored_mark(next) || classify_modifier(next).is_some() {
                remaining = &remaining[next.len_utf8()..];
                continue;
            }
            let (base_len, _) = match_longest(remaining).expect("valid IPA segment");
            let mut end = base_len;
            while let Some(modifier_char) = remaining[end..].chars().next() {
                if classify_modifier(modifier_char).is_some() {
                    end += modifier_char.len_utf8();
                } else {
                    break;
                }
            }
            segments.push(&remaining[..end]);
            remaining = &remaining[end..];
        }
        segments.join(".")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dotted_and_undotted_spellings_agree_across_every_separator_free_table_input() {
        let separator_free_inputs: &[&str] = &[
            "kã.pa",
            "kã.ba",
            "kã.ma",
            "kã.fa",
            "kã.va",
            "kã.pfa",
            "kã.ɸa",
            "kã.ʋa",
            "kã.ɱa",
            "kã.ta",
            "kã.ɲa",
            "kã.ʎa",
            "kãˈpa",
            "kãˌpa",
            "kã˥pa",
            "kã˦pa",
            "kã˧pa",
            "kã˨pa",
            "kã˩pa",
            "kã.ˌ˥pa",
            "kãpa",
            "kãːpa",
            "ɑ̃.o",
            "ɑ̃.u",
            "ɑ̃o",
            "ɑ̃u",
            "ɑ̃i",
            "ɑ̃ɪ",
            "sɐ̃.ˈa.ba",
            "sɐ̃aba",
            "ĩ.ˈɐ̃.mi",
            "ˈĩ.ɐ̃",
            "ĩɐ̃mi",
            "ĩɐ̃",
            "kã.ɚ",
            "kã.ɝ",
            "kãɚ",
            "kãɝ",
            "kãe˞",
            "kɚ̃a",
            "kẽ˞a",
            "kẽ˞pa",
            "kã˞a",
            "kɝ̃pa",
            "mɐ̃j",
            "mɐ̃.j",
            "mɐ̃j̃",
            "mɐ̃w",
            "mɐ̃.w",
            "pɐ̃w̃",
            "kãj",
            "kãʝ",
            "kãɥ",
            "kãʍ",
            "kã.w̃pa",
            "kãwpa",
            "kã.jta",
            "kãjta",
            "œ̃.ja.uʁ",
            "kã.wa",
            "kãwˈa",
            "œ̃jauʁ",
            "kãja",
            "kãʝa",
            "kãɥa",
            "kãwa",
            "kãʍa",
            "kãj̃a",
            "kãw̃a",
            "kãwãpa",
            "kãw̃ãpa",
            "kãwɚ",
            "kãwi",
            "kãji",
            "kãjwa",
            "kã.ʔpa",
            "kã.ʕpa",
            "kãʔa",
            "kãʔwa",
            "kãwʔa",
            "kãwʕpa",
            "kãʔ",
            "kã.",
            "kã",
            "k̃a",
            "kãp̃a",
            "k̃pa",
            "kãpʲa",
            "kãpʷa",
            "kãtʲa",
            "kãkʷa",
            "kãʲa",
            "kãʷa",
            "kãʲˈa",
            "kãʷˈa",
            "kãʲpa",
            "kãʷpa",
            "kãʲ",
            "kãʷ",
            "at.sa",
            "at͡sa",
            "kã.ə",
            "ˈkɐ̃.pu",
            "ˈkɐ̃pu",
            "ˈpɐ̃ʊ̯̃",
            "ˈpɐ̃.ʊ̯̃",
            "ˈmɐ̃ɪ̯̃",
            "ˈmɐ̃.ɪ̯̃",
            "kɐ̃ˈsɐ̃ʊ̯̃",
            "ˈpõɪ̯̃",
            "pɐ̃y̑̃",
            "ˈmũɪ̯̃.tu",
            "ˈmũɪ̯̃tu",
            "ˈlĩɪ̯̃.pu",
            "ˈsĩɪ̯̃",
            "ˈũʊ̯̃",
            "ˈpɐ̃ʊ̯",
            "ˈmɐ̃ɪ̯",
            "ˈɡão̯",
            "kãʊ̯pa",
            "kã.ʊ̯pa",
            "pɐʊ̯̃",
            "kãʊ̯a",
            "kã.ʊ̯a",
            "kãʊ̯̃a",
            "ˈpõɪ̯̃.ẽɪ̯̃",
            "u̯ebo",
            "kã.pu̯a",
            "leɪ̯t",
            "aʊ̯ɚ̯",
            "kãp̯a",
            "kãj̯a",
            "kãʔ̯a",
            "kãe˞̯",
        ];

        for &input in separator_free_inputs {
            let dotted = dot_between_complete_segments(input);
            let original = transliterate_ipa_to_lojban(input);
            let with_dots = transliterate_ipa_to_lojban(&dotted);
            match (&original, &with_dots) {
                (Ok(left), Ok(right)) => {
                    assert_eq!(left, right, "input `{input}` vs dotted `{dotted}`");
                }
                (Err(GimfihiError::InvalidIpa { .. }), Err(GimfihiError::InvalidIpa { .. })) => {}
                _ => panic!("mismatch for `{input}` ({original:?}) vs `{dotted}` ({with_dots:?})"),
            }
            if input != "at.sa" {
                let undotted: String = input
                    .chars()
                    .filter(|character| !is_ignored_mark(*character))
                    .collect();
                let without_marks = transliterate_ipa_to_lojban(&undotted);
                match (&original, &without_marks) {
                    (Ok(left), Ok(right)) => {
                        assert_eq!(left, right, "input `{input}` vs undotted `{undotted}`");
                    }
                    (
                        Err(GimfihiError::InvalidIpa { .. }),
                        Err(GimfihiError::InvalidIpa { .. }),
                    ) => {}
                    _ => panic!(
                        "mismatch for `{input}` ({original:?}) vs `{undotted}` ({without_marks:?})"
                    ),
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn palatalization_and_labialization_become_glides() {
        assert_eq!(lojban("nʲe"), "nie");
        assert_eq!(lojban("kʷa"), "kua");
        assert_eq!(lojban("ɲa"), "nia"); // palatal nasal
        assert_eq!(lojban("ʎa"), "lia"); // palatal lateral
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn suprasegmentals_and_diacritics_are_stripped() {
        assert_eq!(lojban("ˈka.ma"), "kama"); // stress + syllable break
        assert_eq!(lojban("pʰa"), "pa"); // aspiration
        assert_eq!(lojban("sˤa"), "sa"); // emphasis
        assert_eq!(lojban("kʰ ʈʰ"), "kt"); // aspiration + retroflex + space
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn precomposed_letters_are_decomposed() {
        assert_eq!(lojban("ã"), "an"); // precomposed nasal a
        assert_eq!(lojban("ä"), "a"); // precomposed centralized a
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_schwa_is_rejected() {
        let error = transliterate_ipa_to_lojban("əbaut").unwrap_err();
        assert!(matches!(error, GimfihiError::InvalidIpa { .. }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unsupported_and_empty_inputs_are_rejected() {
        assert!(transliterate_ipa_to_lojban("ka•ma").is_err()); // • is not IPA
        assert!(transliterate_ipa_to_lojban("").is_err());
        assert!(transliterate_ipa_to_lojban("ʔ").is_err()); // only a dropped sound
    }
}
