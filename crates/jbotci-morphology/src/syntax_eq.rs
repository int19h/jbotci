use bityzba::data;
#[allow(unused_imports)]
use bityzba::ensures;
use bityzba::requires;

use crate::{Verbatim, Word, WordLike, WordLikeData, folded_lojban_diacritics_eq};

#[requires(true)]
#[ensures(true)]
pub fn word_like_syntax_eq(mut left: &WordLike, mut right: &WordLike) -> bool {
    loop {
        match (left.as_data(), right.as_data()) {
            (
                data!(WordLike::LerfuWord {
                    base: left_base,
                    bu: left_bu,
                }),
                data!(WordLike::LerfuWord {
                    base: right_base,
                    bu: right_bu,
                }),
            ) => {
                if !word_syntax_eq(left_bu, right_bu) {
                    return false;
                }
                left = left_base;
                right = right_base;
            }
            (
                data!(WordLike::ZeiCompound {
                    left: left_left,
                    zei: left_zei,
                    right: left_right,
                }),
                data!(WordLike::ZeiCompound {
                    left: right_left,
                    zei: right_zei,
                    right: right_right,
                }),
            ) => {
                if !word_syntax_eq(left_zei, right_zei) || !word_syntax_eq(left_right, right_right)
                {
                    return false;
                }
                left = left_left;
                right = right_left;
            }
            (data!(WordLike::PlainWord(left)), data!(WordLike::PlainWord(right))) => {
                return word_syntax_eq(left, right);
            }
            (
                data!(WordLike::QuotedWord {
                    zo: left_zo,
                    word: left_word,
                }),
                data!(WordLike::QuotedWord {
                    zo: right_zo,
                    word: right_word,
                }),
            ) => return word_syntax_eq(left_zo, right_zo) && word_syntax_eq(left_word, right_word),
            (
                data!(WordLike::SelmahoQuotedWord {
                    mahoi: left_mahoi,
                    word: left_word,
                }),
                data!(WordLike::SelmahoQuotedWord {
                    mahoi: right_mahoi,
                    word: right_word,
                }),
            ) => {
                return word_syntax_eq(left_mahoi, right_mahoi)
                    && word_syntax_eq(left_word, right_word);
            }
            (
                data!(WordLike::DelimitedNonLojbanQuote {
                    zoi: left_zoi,
                    opening_delimiter: left_opening,
                    quoted_text: left_quoted,
                    closing_delimiter: left_closing,
                }),
                data!(WordLike::DelimitedNonLojbanQuote {
                    zoi: right_zoi,
                    opening_delimiter: right_opening,
                    quoted_text: right_quoted,
                    closing_delimiter: right_closing,
                }),
            ) => {
                return word_syntax_eq(left_zoi, right_zoi)
                    && word_syntax_eq(left_opening, right_opening)
                    && verbatim_syntax_eq(left_quoted, right_quoted)
                    && word_syntax_eq(left_closing, right_closing);
            }
            (
                data!(WordLike::QuotedWords {
                    lohu: left_lohu,
                    quoted_words: left_words,
                    lehu: left_lehu,
                }),
                data!(WordLike::QuotedWords {
                    lohu: right_lohu,
                    quoted_words: right_words,
                    lehu: right_lehu,
                }),
            ) => {
                return word_syntax_eq(left_lohu, right_lohu)
                    && left_words.len() == right_words.len()
                    && left_words
                        .iter()
                        .zip(right_words.iter())
                        .all(|(left, right)| word_syntax_eq(left, right))
                    && word_syntax_eq(left_lehu, right_lehu);
            }
            (
                data!(WordLike::ReplacementQuote {
                    runs: left,
                    lehai: lc
                }),
                data!(WordLike::ReplacementQuote {
                    runs: right,
                    lehai: rc
                }),
            ) => {
                return left.len() == right.len()
                    && word_syntax_eq(lc, rc)
                    && left.iter().zip(right).all(|(l, r)| {
                        word_syntax_eq(&l.marker, &r.marker)
                            && l.words.len() == r.words.len()
                            && l.words.iter().zip(&r.words).all(|(l, r)| {
                                jbotci_tree::with_tree_stack(|| {
                                    word_like_syntax_eq(&l.word, &r.word)
                                })
                            })
                    });
            }
            (
                data!(WordLike::DelimitedWordQuote {
                    marker: left_marker,
                    quoted_text: left_quoted,
                }),
                data!(WordLike::DelimitedWordQuote {
                    marker: right_marker,
                    quoted_text: right_quoted,
                }),
            ) => {
                return word_syntax_eq(left_marker, right_marker)
                    && verbatim_syntax_eq(left_quoted, right_quoted);
            }
            _ => return false,
        }
    }
}

#[requires(true)]
#[ensures(ret == (left.text == right.text))]
fn verbatim_syntax_eq(left: &Verbatim, right: &Verbatim) -> bool {
    left.text == right.text
}

#[requires(true)]
#[ensures(true)]
pub fn word_syntax_eq(left: &Word, right: &Word) -> bool {
    if left.kind() != right.kind() {
        return false;
    }
    match (left.phonemes_ref(), right.phonemes_ref()) {
        (Some(left), Some(right)) => folded_lojban_diacritics_eq(left.as_str(), right.as_str()),
        _ => folded_lojban_diacritics_eq(left.phonemes().as_str(), right.phonemes().as_str()),
    }
}
