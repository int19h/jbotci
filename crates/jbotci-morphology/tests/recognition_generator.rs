//! Generated inputs for the word recognition contracts of #1253.
//!
//! The test segments named, exhaustive and random inputs in three modes:
//! strict, permissive, and strict with `uppercase_marks_stress` off. It
//! checks no output by itself. Run it with the `expensive_contracts`
//! feature. The contracts then compare each suffix view, stress end list,
//! cmavo end enumerator and extended rafsi bound with the full computation
//! that it replaces:
//!
//! ```text
//! cargo test -r -p jbotci-morphology --features expensive_contracts \
//!     --test recognition_generator -- --ignored
//! ```
//!
//! If `JBOTCI_RECOGNITION_GENERATOR_INPUTS` names a file, the test also
//! writes each input to that file, one line for each input: the mode
//! (`strict`, `permissive` or `unmarked-upper-case`), a tab, and the input.
//! A differential run of two builds of the command-line tool reads that
//! file. No token contains a tab or a line break.

use bityzba::{invariant, requires};
use jbotci_morphology::{
    MorphologyOptions, segment_words_with_modifiers_recovered_with_options_and_source_id,
};

/// Single characters and short strings that reach each character kind of
/// the converter and the recognizers: Latin, Cyrillic and Zbalermorna
/// letters, stress marks, combining marks, separators, digits and the
/// upper-case forms.
const CHARACTER_TOKENS: &[&str] = &[
    "b", "r", "d", "l", "k", "n", "s", "m", "a", "e", "i", "o", "u", "y", "á", "a\u{301}", "'",
    ",", " ", ".", "1", "и", "а", "О", "б", "\u{ed8c}", "\u{ed9a}", "\u{ed98}", "\u{eda6}",
    "\u{ed90}", "\u{ed8b}", "ý", "í", "\u{306}", "\u{323}", "\u{345}", "#", "I", "U", "ú", "Y",
    "Ý", "y\u{301}",
];

/// Lujvo pieces, `y` hyphens and magic words. The generator puts a space
/// before and after each magic word.
const WORD_TOKENS: &[&str] = &[
    "ku'a",
    "rky",
    "kla",
    "ma",
    "bra",
    "ty",
    "y",
    "'y",
    "ba",
    "lo",
    "nu",
    "r",
    "n",
    "kai",
    "sel",
    "ger",
    "zda",
    "ny",
    "á",
    "bró",
    "da",
    "ry",
    "'",
    ",",
    " ",
    "ui",
    "i",
    "a",
    "brá",
    "mly",
    "pai",
    "ky",
    "Iiiib",
    "spage",
    "Iy",
    "bróda",
    "#",
    "tIá",
    "\u{306}",
    "\u{345}",
    "I",
    "kY",
    "rkY",
    "IY",
    "Iý",
    "ý",
    "Ý",
    "y\u{301}",
    "'Y",
    "Y",
    "ky\u{301}",
    ",\u{301}",
    "и",
    "а",
    "ба",
];

const MAGIC_WORDS: &[&str] = &["bu", "zei", "zoi", "lo'ai", "le'ai", "sa", "si", "su", "y"];

/// Canonical letters for the stress end lists.
const STRESS_LETTERS: &[&str] = &[
    "b", "r", "a", "i", "u", "e", "o", "y", "ý", "á", "í", "ú", "é", "'",
];

/// Inputs from the design reviews of #1253.
const NAMED_INPUTS: &[&str] = &[
    "spageIybróda",
    "Iiiib Iiiib Iiiib Iiiib Iiiib",
    "IiiibIiiibIiiibIiiibIiiib",
    "babababaIiiibIiiibIiiib",
    "i\u{306}\u{345}",
    "spagéIykla",
    "spageti'y'onji",
    ".an,iis.",
    "melxi,or",
    "mi bu mi bu mi bu",
    "mi y y y zei # zei # zei #",
    "zoi gy a gy",
    "lo'ai mi le'ai",
    "mi sa do",
    "mi si",
    "mi su",
    "spageIYbróda",
    "spageIýbróda",
    "spageIÝbróda",
    "spageIy\u{301}bróda",
    "spageIybroda",
    "spageIYbroda",
    "ku'arkYklama",
    "ku'arkýklama",
    "ku'arkÝklama",
    "ku'arky\u{301}klama",
    "ku'arkYku'arkYklama",
    "mi ku'arkYklama do",
    "ба,\u{301}иa",
    "ба,\u{ed98}иa",
    "брОда,\u{301}иa",
    "ба,\u{300}иa",
    "ба,,\u{301}иa",
    "mi ба,\u{301}иa do",
];

/// The number of random inputs of each kind.
const RANDOM_INPUTS: usize = 100_000;

/// A fixed splitmix64 sequence, so that each run tests the same inputs.
#[invariant(true)]
struct Random {
    state: u64,
}

impl Random {
    #[requires(true)]
    #[ensures(true)]
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    #[requires(low < high)]
    #[ensures(low <= ret && ret < high)]
    fn below(&mut self, low: usize, high: usize) -> usize {
        low + (self.next() % (high - low) as u64) as usize
    }

    #[requires(!items.is_empty())]
    #[ensures(true)]
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(0, items.len())]
    }
}

/// The three option sets: strict, permissive, and strict with upper case
/// that does not mark stress. Each run reads every recovery error.
#[requires(true)]
#[ensures(true)]
fn modes() -> [MorphologyOptions; 3] {
    let strict = MorphologyOptions::default().with_max_recovery_errors(usize::MAX);
    let permissive = MorphologyOptions {
        permissive_lexer: true,
        ..strict.clone()
    };
    let unmarked_upper_case = MorphologyOptions {
        uppercase_marks_stress: false,
        ..strict.clone()
    };
    [strict, permissive, unmarked_upper_case]
}

/// The three option sets and their names in the input file.
const MODE_NAMES: [&str; 3] = ["strict", "permissive", "unmarked-upper-case"];

/// Segments each input, and writes it to the input file if there is one.
///
/// Slot `mode` of `modes` is the option set that `MODE_NAMES[mode]` names
/// in the input file.
#[invariant(modes.iter().all(|options| options.max_recovery_errors.get() == usize::MAX), "each run reads every recovery error")]
#[invariant(!modes[0].permissive_lexer && modes[0].uppercase_marks_stress, "slot 0 is strict")]
#[invariant(modes[1].permissive_lexer && modes[1].uppercase_marks_stress, "slot 1 is permissive")]
#[invariant(!modes[2].permissive_lexer && !modes[2].uppercase_marks_stress, "slot 2 is strict with upper case that does not mark stress")]
struct Segmenter {
    modes: [MorphologyOptions; 3],
    /// The input file. The cell lets `segment` write through the validated
    /// wrapper, which gives only shared access to its fields.
    inputs: Option<std::cell::RefCell<std::io::BufWriter<std::fs::File>>>,
}

impl Segmenter {
    #[requires(true)]
    #[ensures(true)]
    fn new() -> Self {
        let inputs = std::env::var_os("JBOTCI_RECOGNITION_GENERATOR_INPUTS").map(|path| {
            std::cell::RefCell::new(std::io::BufWriter::new(
                std::fs::File::create(path).expect("the input file opens"),
            ))
        });
        bityzba::new!(Segmenter {
            modes: modes(),
            inputs: inputs,
        })
    }

    #[requires(mode < 3)]
    #[ensures(true)]
    fn segment(&self, input: &str, mode: usize) {
        use std::io::Write;

        let _ = segment_words_with_modifiers_recovered_with_options_and_source_id(
            input,
            &self.modes[mode],
            None,
        );
        if let Some(inputs) = &self.inputs {
            writeln!(inputs.borrow_mut(), "{}\t{input}", MODE_NAMES[mode])
                .expect("the input file writes");
        }
    }
}

/// Append every string of `length` tokens to `inputs`.
#[requires(true)]
#[ensures(inputs.len() >= old(inputs.len()))]
fn every_string(tokens: &[&str], length: u32, inputs: &mut Vec<String>) {
    let count = tokens.len().pow(length);
    for mut index in 0..count {
        let mut input = String::new();
        for _ in 0..length {
            input.push_str(tokens[index % tokens.len()]);
            index /= tokens.len();
        }
        inputs.push(input);
    }
}

#[test]
#[ignore = "generator for the expensive contracts of #1253"]
#[requires(true)]
#[ensures(true)]
fn generated_inputs_pass_the_recognition_contracts() {
    let segmenter = Segmenter::new();
    let mut random = Random {
        state: 0x1253_1253_1253_1253,
    };
    for input in NAMED_INPUTS {
        for mode in 0..3 {
            segmenter.segment(input, mode);
        }
    }
    let mut exhaustive = Vec::new();
    for length in 1..=3 {
        every_string(CHARACTER_TOKENS, length, &mut exhaustive);
    }
    for input in &exhaustive {
        segmenter.segment(input, 0);
    }
    // A quarter of the random inputs run in permissive mode, and a quarter
    // with upper case that does not mark stress.
    let pick_mode = |random: &mut Random| match random.below(0, 4) {
        0 => 1,
        1 => 2,
        _ => 0,
    };
    for _ in 0..RANDOM_INPUTS {
        let length = random.below(4, 15);
        let input = (0..length)
            .map(|_| random.pick(CHARACTER_TOKENS))
            .collect::<String>();
        let mode = pick_mode(&mut random);
        segmenter.segment(&input, mode);
    }
    for _ in 0..RANDOM_INPUTS {
        let length = random.below(2, 11);
        let mut input = String::new();
        for _ in 0..length {
            if random.below(0, 8) == 0 {
                input.push(' ');
                input.push_str(random.pick(MAGIC_WORDS));
                input.push(' ');
            } else {
                input.push_str(random.pick(WORD_TOKENS));
            }
        }
        let mode = pick_mode(&mut random);
        segmenter.segment(&input, mode);
    }
    for _ in 0..RANDOM_INPUTS {
        let length = random.below(1, 21);
        let input = (0..length)
            .map(|_| random.pick(STRESS_LETTERS))
            .collect::<String>();
        segmenter.segment(&input, 0);
    }
}
