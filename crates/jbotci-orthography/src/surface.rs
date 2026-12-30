//! Lojban text written in an orthography: the source surface that a view
//! draws, and the typed path for one lujvo fragment.

use bityzba::{data, invariant, new, requires};
pub use jbotci_morphology::LujvoFragmentError as LujvoFragmentRenderError;
use jbotci_morphology::{
    GlideMark, LujvoPart, MorphologyError, MorphologyOptions, PhonemeRenderOptions, Phonemes,
    StressMark, Word, WordKind, WordLike, WordLikeData, is_faho_tail_orthography_character,
    segment_words_for_display_with_options_and_source_id,
};

use crate::{LojbanOrthography, render_latin_word_surface_for_orthography};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LujvoFragmentKind {
    Rafsi,
    BondingHyphen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(::LojbanWord { .. } => true)]
#[invariant(::VerbatimText { .. } => true)]
enum DisplaySpan {
    LojbanWord {
        kind: WordKind,
        phonemes: Phonemes,
        byte_start: usize,
        byte_end: usize,
    },
    VerbatimText {
        byte_start: usize,
        byte_end: usize,
    },
}

impl DisplaySpan {
    #[requires(true)]
    #[ensures(ret.start <= ret.end)]
    fn byte_range(&self) -> std::ops::Range<usize> {
        match self {
            Self::LojbanWord {
                byte_start,
                byte_end,
                ..
            } => *byte_start..*byte_end,
            Self::VerbatimText {
                byte_start,
                byte_end,
            } => *byte_start..*byte_end,
        }
    }
}

/// The phoneme options of a view in `orthography`.
///
/// Every view in Cyrillic or Zbalermorna gets its options from here before
/// it writes a word. These orthographies spell a glide with its own letter,
/// so they always mark glides. They write stress with their own mark, which
/// they make from the acute Latin form, so caps means acute there. No stress
/// stays no stress. Latin keeps the options as they are.
#[requires(true)]
#[ensures(orthography == LojbanOrthography::Latin -> ret == options)]
#[ensures(orthography != LojbanOrthography::Latin -> ret.mark_glides == GlideMark::Breve)]
#[ensures(orthography != LojbanOrthography::Latin -> ret.mark_stress == match options.mark_stress {
    StressMark::None => StressMark::None,
    StressMark::Acute | StressMark::Caps => StressMark::Acute,
})]
pub fn phoneme_render_options_for_orthography(
    orthography: LojbanOrthography,
    options: PhonemeRenderOptions,
) -> PhonemeRenderOptions {
    match orthography {
        LojbanOrthography::Latin => options,
        LojbanOrthography::Cyrillic | LojbanOrthography::Zbalermorna => PhonemeRenderOptions {
            mark_stress: match options.mark_stress {
                StressMark::None => StressMark::None,
                StressMark::Acute | StressMark::Caps => StressMark::Acute,
            },
            mark_glides: GlideMark::Breve,
        },
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|rendered| !rendered.is_empty() || text.is_empty()) || ret.is_err())]
pub fn render_lojban_text_for_orthography(
    text: &str,
    orthography: LojbanOrthography,
    options: PhonemeRenderOptions,
) -> Result<String, MorphologyError> {
    render_lojban_text_for_orthography_with_options(
        text,
        orthography,
        &MorphologyOptions::default(),
        options,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|rendered| !rendered.is_empty() || text.is_empty()) || ret.is_err())]
pub fn render_lojban_text_for_orthography_with_options(
    text: &str,
    orthography: LojbanOrthography,
    morphology_options: &MorphologyOptions,
    options: PhonemeRenderOptions,
) -> Result<String, MorphologyError> {
    Ok(SourceSurface::new(text, orthography, morphology_options, options)?.render())
}

/// A source text that a view writes in one orthography. The view can write
/// the whole text, or the text of one byte range.
///
/// A Latin surface is the source text itself, so it keeps no word spans.
/// Another orthography uses the display segmentation of the whole text. A
/// range is never segmented alone, because the words of a range can depend
/// on the text around it, for example through quotes and erasure.
///
/// The display segmentation reads the same words as morphology. It also keeps
/// the words that erasure removes, and the hesitation words that a quote
/// reader skips. It stops at `fa'o`. The text after `fa'o` is not Lojban, so
/// the surface copies it as it is.
#[invariant(*orthography == LojbanOrthography::Latin -> spans.is_empty(), "a Latin surface needs no word spans")]
#[expensive_invariant(
    spans.windows(2).all(|pair| pair[0].byte_range().start <= pair[1].byte_range().start),
    "word spans are in source order"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSurface<'source> {
    source: &'source str,
    orthography: LojbanOrthography,
    phonemes: PhonemeRenderOptions,
    spans: Vec<DisplaySpan>,
}

impl<'source> SourceSurface<'source> {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|surface| std::ptr::eq(surface.source, source) && surface.orthography == orthography) || ret.is_err())]
    pub fn new(
        source: &'source str,
        orthography: LojbanOrthography,
        morphology_options: &MorphologyOptions,
        phonemes: PhonemeRenderOptions,
    ) -> Result<Self, MorphologyError> {
        let mut spans = Vec::new();
        if orthography != LojbanOrthography::Latin {
            let segmentation = segment_words_for_display_with_options_and_source_id(
                source,
                morphology_options,
                None,
            )?;
            collect_display_spans(&segmentation.words, &mut spans);
            for word in &segmentation.noise_words {
                push_word_display_span(&mut spans, word);
            }
            spans.sort_by_key(|span| {
                let range = span.byte_range();
                (range.start, range.end)
            });
            if let Some(terminator) = &segmentation.faho_terminator {
                // The separators right after `fa'o` are a gap, as after any
                // other word. The rest of the text is one verbatim span.
                let tail = &source[terminator.byte_end..];
                let tail_start = source.len()
                    - tail
                        .trim_start_matches(is_faho_tail_orthography_character)
                        .len();
                if tail_start < source.len() {
                    spans.push(DisplaySpan::VerbatimText {
                        byte_start: tail_start,
                        byte_end: source.len(),
                    });
                }
            }
        }
        Ok(new!(SourceSurface {
            source,
            orthography,
            phonemes: phoneme_render_options_for_orthography(orthography, phonemes),
            spans,
        }))
    }

    /// The surface that a view of the text uses.
    ///
    /// If the display segmentation fails, the surface is the source text as
    /// typed, the same as a Latin surface. That happens for a text with a
    /// morphology error, which a view can still show after recovery. Then
    /// the whole text and every range keep the typed letters, so one view
    /// never mixes the two forms. An interrupt stays an error.
    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(MorphologyError::is_interrupted))]
    #[ensures(ret.as_ref().is_ok_and(|surface| std::ptr::eq(surface.source, source) && (surface.orthography == orthography || surface.orthography == LojbanOrthography::Latin)) || ret.is_err())]
    pub fn new_or_latin(
        source: &'source str,
        orthography: LojbanOrthography,
        morphology_options: &MorphologyOptions,
        phonemes: PhonemeRenderOptions,
    ) -> Result<Self, MorphologyError> {
        match Self::new(source, orthography, morphology_options, phonemes) {
            Err(error) if !error.is_interrupted() => Self::new(
                source,
                LojbanOrthography::Latin,
                morphology_options,
                phonemes,
            ),
            result => result,
        }
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret, self.source))]
    pub fn source(&self) -> &'source str {
        self.source
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn orthography(&self) -> LojbanOrthography {
        self.orthography
    }

    /// A source range can be written separately if neither edge cuts a span.
    #[requires(true)]
    #[ensures(ret -> self.source.get(start..end).is_some())]
    pub fn can_render_range(&self, start: usize, end: usize) -> bool {
        self.source.get(start..end).is_some()
            && [start, end].into_iter().all(|edge| {
                let before = self
                    .spans
                    .partition_point(|span| span.byte_range().start < edge);
                before == 0 || self.spans[before - 1].byte_range().end <= edge
            })
    }

    /// The whole text in the orthography.
    #[requires(true)]
    #[ensures(self.orthography == LojbanOrthography::Latin -> ret.len() == self.source.len())]
    #[expensive_ensures(self.orthography == LojbanOrthography::Latin -> ret == self.source)]
    #[ensures(!ret.is_empty() || self.source.is_empty())]
    pub fn render(&self) -> String {
        self.render_range(0, self.source.len())
            .expect("the whole source is a valid range")
    }

    /// The text of the byte range `byte_start..byte_end` in the orthography.
    /// The range is `None` when it is not a range of the source text, the
    /// same as for [`str::get`].
    ///
    /// No word span may cross an end of the range. The ranges of parse
    /// tokens obey this, because the parse and the display segmentation read
    /// the same words, and neither puts pause periods in a word span. The
    /// writer seeks the first span of the range and stops at its end, so a
    /// short range of a long text visits only its own spans.
    #[requires(true)]
    #[expensive_requires(
        self.spans.iter().all(|span| {
            let range = span.byte_range();
            !(range.start < byte_start && byte_start < range.end)
                && !(range.start < byte_end && byte_end < range.end)
        }),
        "no word span crosses an end of the range"
    )]
    #[ensures(ret.is_some() == self.source.get(byte_start..byte_end).is_some())]
    #[ensures(self.orthography == LojbanOrthography::Latin -> ret.as_ref().map(String::len) == self.source.get(byte_start..byte_end).map(str::len))]
    #[expensive_ensures(self.orthography == LojbanOrthography::Latin -> ret.as_deref() == self.source.get(byte_start..byte_end))]
    pub fn render_range(&self, byte_start: usize, byte_end: usize) -> Option<String> {
        let text = self.source.get(byte_start..byte_end)?;
        if self.orthography == LojbanOrthography::Latin {
            return Some(text.to_owned());
        }
        let mut output = String::new();
        let mut cursor = byte_start;
        let first = self
            .spans
            .partition_point(|span| span.byte_range().start < byte_start);
        for span in &self.spans[first..] {
            #[cfg(test)]
            crate::measurement::surface_span_visit();
            let range = span.byte_range();
            if range.end > byte_end {
                break;
            }
            // The words of one dialect expansion share the span of their
            // source word. The first of them is written.
            if range.start < cursor {
                continue;
            }
            output.push_str(&render_display_gap_for_orthography(
                self.orthography,
                self.source.get(cursor..range.start).unwrap_or_default(),
            ));
            match span {
                DisplaySpan::LojbanWord { kind, phonemes, .. } => {
                    let latin = phonemes.render(self.phonemes);
                    output.push_str(&render_latin_word_surface_for_orthography(
                        self.orthography,
                        *kind,
                        &latin,
                    ));
                }
                DisplaySpan::VerbatimText {
                    byte_start,
                    byte_end,
                } => output.push_str(self.source.get(*byte_start..*byte_end).unwrap_or_default()),
            }
            cursor = range.end;
        }
        output.push_str(&render_display_gap_for_orthography(
            self.orthography,
            self.source.get(cursor..byte_end).unwrap_or_default(),
        ));
        Some(output)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|rendered| !rendered.is_empty()) || ret.is_err())]
pub fn render_lujvo_fragment_for_orthography(
    text: &str,
    kind: LujvoFragmentKind,
    orthography: LojbanOrthography,
    options: PhonemeRenderOptions,
) -> Result<String, LujvoFragmentRenderError> {
    let part = match kind {
        LujvoFragmentKind::Rafsi => LujvoPart::parse_bare_rafsi(text),
        LujvoFragmentKind::BondingHyphen => LujvoPart::parse_bonding_hyphen(text),
    }?;
    let latin = part
        .phonemes()
        .render(phoneme_render_options_for_orthography(orthography, options));
    // A fuhivla-shaped rafsi is still displayed as a piece of a lujvo, not as
    // a standalone fu'ivla. Using lujvo vowel forms keeps its zbalermorna
    // letters visually identical to the same letters in the displayed whole
    // lujvo instead of switching the isolated piece to full-vowel forms.
    Ok(render_latin_word_surface_for_orthography(
        orthography,
        WordKind::Lujvo,
        &latin,
    ))
}

#[requires(true)]
#[ensures(true)]
fn collect_display_spans(words: &[WordLike], spans: &mut Vec<DisplaySpan>) {
    for word in words {
        collect_word_like_display_spans(word, spans);
    }
}

#[requires(true)]
#[ensures(true)]
fn collect_word_like_display_spans(word_like: &WordLike, spans: &mut Vec<DisplaySpan>) {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => push_word_display_span(spans, word),
        data!(WordLike::QuotedWord { zo, word }) => {
            push_word_display_span(spans, zo);
            push_word_display_span(spans, word);
        }
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
            push_word_display_span(spans, mahoi);
            push_word_display_span(spans, word);
        }
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter,
        }) => {
            push_word_display_span(spans, zoi);
            push_word_display_span(spans, opening_delimiter);
            spans.push(DisplaySpan::VerbatimText {
                byte_start: quoted_text.span.byte_start,
                byte_end: quoted_text.span.byte_end,
            });
            push_word_display_span(spans, closing_delimiter);
        }
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu,
        }) => {
            push_word_display_span(spans, lohu);
            for word in quoted_words {
                push_word_display_span(spans, word);
            }
            push_word_display_span(spans, lehu);
        }
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text,
        }) => {
            push_word_display_span(spans, marker);
            spans.push(DisplaySpan::VerbatimText {
                byte_start: quoted_text.span.byte_start,
                byte_end: quoted_text.span.byte_end,
            });
        }
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            for run in runs {
                push_word_display_span(spans, &run.marker);
                for word in &run.words {
                    collect_word_like_display_spans(&word.word, spans);
                }
            }
            push_word_display_span(spans, lehai);
        }
        data!(WordLike::LerfuWord { base, bu }) => {
            collect_word_like_display_spans(base, spans);
            push_word_display_span(spans, bu);
        }
        data!(WordLike::ZeiCompound { left, zei, right }) => {
            collect_word_like_display_spans(left, spans);
            push_word_display_span(spans, zei);
            push_word_display_span(spans, right);
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn push_word_display_span(spans: &mut Vec<DisplaySpan>, word: &Word) {
    spans.push(DisplaySpan::LojbanWord {
        kind: word.kind(),
        phonemes: word.phonemes().clone(),
        byte_start: word.span().byte_start,
        byte_end: word.span().byte_end,
    });
}

#[requires(true)]
#[ensures(true)]
fn render_display_gap_for_orthography(orthography: LojbanOrthography, gap: &str) -> String {
    match orthography {
        LojbanOrthography::Latin | LojbanOrthography::Cyrillic => gap.to_owned(),
        LojbanOrthography::Zbalermorna => gap
            .chars()
            .map(|ch| if ch == '.' { '\u{ed89}' } else { ch })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::ensures;
    use bityzba::requires;

    use super::*;
    use jbotci_dictionary::{RafsiSource, WordType, universal_gismu_rafsi_forms};
    use jbotci_jvozba::decompose_lujvo_like;
    use jbotci_morphology::{GlideMark, StressMark};

    #[requires(true)]
    #[ensures(true)]
    fn display_options() -> PhonemeRenderOptions {
        PhonemeRenderOptions {
            mark_stress: StressMark::None,
            mark_glides: GlideMark::None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn surface(source: &str, orthography: LojbanOrthography) -> SourceSurface<'_> {
        SourceSurface::new(
            source,
            orthography,
            &MorphologyOptions::default(),
            PhonemeRenderOptions::default(),
        )
        .unwrap_or_else(|error| panic!("{source:?} in {orthography}: {error}"))
    }

    #[requires(source.contains(part))]
    #[ensures(true)]
    fn range_of(source: &str, part: &str) -> (usize, usize) {
        let start = source.find(part).expect("the part is in the source");
        (start, start + part.len())
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn view_phoneme_options_mark_glides_and_turn_caps_into_acute() {
        for (stress, glides) in [
            (StressMark::None, GlideMark::None),
            (StressMark::Acute, GlideMark::None),
            (StressMark::Caps, GlideMark::Breve),
        ] {
            let options = PhonemeRenderOptions {
                mark_stress: stress,
                mark_glides: glides,
            };
            assert_eq!(
                phoneme_render_options_for_orthography(LojbanOrthography::Latin, options),
                options
            );
            for orthography in [LojbanOrthography::Cyrillic, LojbanOrthography::Zbalermorna] {
                assert_eq!(
                    phoneme_render_options_for_orthography(orthography, options),
                    PhonemeRenderOptions {
                        mark_stress: if stress == StressMark::None {
                            StressMark::None
                        } else {
                            StressMark::Acute
                        },
                        mark_glides: GlideMark::Breve,
                    }
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_range_inside_zoi_keeps_the_payload_verbatim() {
        let source = "mi cusku zoi gy Steve gy";
        let surface = surface(source, LojbanOrthography::Cyrillic);
        let (start, end) = range_of(source, "zoi gy Steve gy");
        assert_eq!(
            surface.render_range(start, end).as_deref(),
            Some("зой гъ Steve гъ")
        );
        let (start, end) = range_of(source, "Steve");
        assert_eq!(surface.render_range(start, end).as_deref(), Some("Steve"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_range_across_erasure_writes_the_erased_words() {
        let source = "mi klama lo zarci si mlatu";
        let surface = surface(source, LojbanOrthography::Cyrillic);
        let (start, end) = range_of(source, "lo zarci si mlatu");
        assert_eq!(
            surface.render_range(start, end).as_deref(),
            Some("ло за\u{301}рши си мла\u{301}ту")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_writes_pause_periods_as_zbalermorna_periods() {
        let source = "la .alis. klama";
        let surface = surface(source, LojbanOrthography::Zbalermorna);
        let (start, end) = range_of(source, "la .alis.");
        let range = surface.render_range(start, end).expect("a source range");
        assert!(!range.contains('.'), "{range:?}");
        assert_eq!(range.matches('\u{ED89}').count(), 2, "{range:?}");
        assert!(range.ends_with('\u{ED89}'), "{range:?}");
        assert!(surface.render().starts_with(&range), "{range:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_copies_the_text_after_faho_verbatim() {
        let source = "mi klama fa'o hello world!";
        assert_eq!(surface(source, LojbanOrthography::Latin).render(), source);
        assert_eq!(
            surface(source, LojbanOrthography::Cyrillic).render(),
            "ми кла\u{301}ма фао hello world!"
        );
        let zbalermorna = surface(source, LojbanOrthography::Zbalermorna).render();
        assert!(zbalermorna.ends_with(" hello world!"), "{zbalermorna:?}");
        assert!(
            !zbalermorna
                .trim_end_matches(" hello world!")
                .chars()
                .any(|ch| ch.is_ascii_alphabetic()),
            "{zbalermorna:?}"
        );
        // The separators right after `fa'o` are a gap, so a pause period
        // there is written in the orthography. Periods in the tail stay.
        let source = "mi klama fa'o. hello. world";
        let zbalermorna = surface(source, LojbanOrthography::Zbalermorna).render();
        assert!(
            zbalermorna.ends_with("\u{ED89} hello. world"),
            "{zbalermorna:?}"
        );
        // A tail of separators only is no verbatim text.
        assert_eq!(
            surface("mi klama fa'o.", LojbanOrthography::Zbalermorna)
                .render()
                .matches('\u{ED89}')
                .count(),
            1
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_reads_the_word_after_zei_as_morphology_does() {
        // Morphology reads the word after ZEI as a plain word, so `zoi` and
        // `fa'o` there are parts of the compound, not a quote or the end.
        for source in [
            "lo broda zei zoi cu klama",
            "lo broda zei la'o cu klama",
            "lo broda zei y zoi cu klama",
            "lo broda zei fa'o cu klama",
        ] {
            let rendered = surface(source, LojbanOrthography::Cyrillic).render();
            assert!(
                !rendered.chars().any(|ch| ch.is_ascii_alphabetic()),
                "{source:?} gives {rendered:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_writes_a_hesitation_that_a_quote_reader_skips() {
        for (source, cyrillic) in [
            ("zo .y. valsi", "зо .ъ. ва\u{301}лси"),
            ("ma'oi .y. si", "маой .ъ. си"),
            ("zo y y si", "зо ъ ъ си"),
            ("zo .ybu", "зо .ъбу"),
            (
                "lo'ai y broda sa'ai y brode le'ai",
                "лоай ъ бро\u{301}да саай ъ бро\u{301}де леай",
            ),
            ("sa'ai y le'ai", "саай ъ леай"),
            ("lo'ai y bu y le'ai", "лоай ъ бу ъ леай"),
            ("lo'ai y zei broda", "лоай ъ зей бро\u{301}да"),
            (
                "lo broda zei y zoi cu klama",
                "ло бро\u{301}да зей ъ зой шу кла\u{301}ма",
            ),
            ("zo y si si", "зо ъ си си"),
            ("zoi gy. y .gy. fa'o y", "зой гъ. y .гъ. фао y"),
        ] {
            assert_eq!(
                surface(source, LojbanOrthography::Cyrillic).render(),
                cyrillic,
                "{source:?}"
            );
            assert_eq!(surface(source, LojbanOrthography::Latin).render(), source);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_range_can_be_a_skipped_hesitation() {
        let source = "zo .y. valsi";
        assert_eq!(
            surface(source, LojbanOrthography::Cyrillic)
                .render_range(4, 5)
                .as_deref(),
            Some("ъ")
        );
        assert_eq!(
            surface(source, LojbanOrthography::Zbalermorna)
                .render_range(3, 6)
                .as_deref(),
            Some("\u{ed89}\u{eda5}\u{ed89}")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_dialect_changes_the_hesitation_after_zei_and_no_skipped_one() {
        let options = MorphologyOptions::default()
            .try_with_dialect_definition(
                &jbotci_dialect::parse_dialect_definition("((y -> mi))").expect("a dialect"),
            )
            .expect("a dialect");
        for (source, cyrillic) in [
            (
                "lo broda zei y zoi cu klama",
                "ло бро\u{301}да зей ми зой шу кла\u{301}ма",
            ),
            ("zo .y. valsi", "зо .ъ. ва\u{301}лси"),
        ] {
            assert_eq!(
                render_lojban_text_for_orthography_with_options(
                    source,
                    LojbanOrthography::Cyrillic,
                    &options,
                    PhonemeRenderOptions::default(),
                )
                .as_deref(),
                Ok(cyrillic),
                "{source:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_view_surface_of_a_quote_without_a_target_keeps_the_typed_text() {
        let source = "zo y";
        let surface = SourceSurface::new_or_latin(
            source,
            LojbanOrthography::Cyrillic,
            &MorphologyOptions::default(),
            PhonemeRenderOptions::default(),
        )
        .expect("no interrupt");
        assert_eq!(surface.render(), "zo y");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surface_range_visits_only_the_spans_of_the_range() {
        let source = format!("{}mi klama", "mi klama .i ".repeat(64));
        let surface = surface(&source, LojbanOrthography::Cyrillic);
        let mut targets = 0;
        for (start, _) in source.match_indices("mi klama") {
            let end = start + "mi klama".len();
            let (range, visits) = crate::measurement::measure_surface_span_visits(|| {
                surface.render_range(start, end)
            });
            assert_eq!(range.as_deref(), Some("ми кла\u{301}ма"));
            // The two words of the range, and the first span after it.
            assert!(visits <= 3, "{start}: {visits} visits");
            targets += 1;
        }
        assert_eq!(targets, 65);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_view_surface_of_a_text_with_a_morphology_error_keeps_the_typed_text() {
        let source = "mi klama aa";
        let surface = SourceSurface::new_or_latin(
            source,
            LojbanOrthography::Cyrillic,
            &MorphologyOptions::default(),
            PhonemeRenderOptions::default(),
        )
        .expect("no interrupt");
        assert_eq!(surface.orthography(), LojbanOrthography::Latin);
        assert_eq!(surface.render(), source);
        assert_eq!(surface.render_range(3, 8).as_deref(), Some("klama"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_cyrillic_glides_from_morphology() {
        let rendered = render_lojban_text_for_orthography(
            "coi",
            LojbanOrthography::Cyrillic,
            display_options(),
        )
        .expect("valid Lojban text");

        assert_eq!(rendered, "шой");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_zbalermorna_glides_from_morphology() {
        let rendered = render_lojban_text_for_orthography(
            "coi",
            LojbanOrthography::Zbalermorna,
            display_options(),
        )
        .expect("valid Lojban text");

        assert_eq!(rendered, "\u{ed86}\u{eda8}");
        assert_eq!(
            render_lojban_text_for_orthography(
                "kei",
                LojbanOrthography::Zbalermorna,
                display_options()
            )
            .expect("valid Lojban text"),
            "\u{ed82}\u{eda7}"
        );
        assert_eq!(
            render_lojban_text_for_orthography(
                "co'i",
                LojbanOrthography::Zbalermorna,
                display_options()
            )
            .expect("valid Lojban text"),
            "\u{ed86}\u{eda3}\u{ed8a}\u{eda2}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn preserves_punctuation_and_protected_quote_payload() {
        let rendered = render_lojban_text_for_orthography(
            "zoi gy Steve gy .djan.",
            LojbanOrthography::Cyrillic,
            display_options(),
        )
        .expect("valid Lojban text");

        assert!(rendered.contains("Steve"));
        assert!(!rendered.contains("Стеве"));
        assert!(rendered.ends_with(".джан."));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_zbalermorna_pause_dots_in_lojban_gaps() {
        let rendered = render_lojban_text_for_orthography(
            ".djan.",
            LojbanOrthography::Zbalermorna,
            display_options(),
        )
        .expect("valid Lojban text");

        assert_eq!(rendered, "\u{ed89}\u{ed91}\u{ed96}\u{edb0}\u{ed97}\u{ed89}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_display_text_returns_morphology_error() {
        let error = render_lojban_text_for_orthography(
            "hello!",
            LojbanOrthography::Cyrillic,
            display_options(),
        )
        .expect_err("invalid Lojban text should not be transliterated loosely");

        assert!(!error.to_string().is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_bare_rafsis_exactly_in_cyrillic() {
        let render = |text| {
            render_lujvo_fragment_for_orthography(
                text,
                LujvoFragmentKind::Rafsi,
                LojbanOrthography::Cyrillic,
                display_options(),
            )
            .expect("valid bare rafsi")
        };

        assert_eq!(render("lob"), "лоб");
        assert_eq!(render("jbo"), "жбо");
        assert_eq!(render("gism"), "гисм");
        assert_eq!(render("gau"), "гаў");
        assert_eq!(render("spaget"), "спагет");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_bare_rafsis_exactly_in_zbalermorna_regular_vowel_mode() {
        let render = |text| {
            render_lujvo_fragment_for_orthography(
                text,
                LujvoFragmentKind::Rafsi,
                LojbanOrthography::Zbalermorna,
                display_options(),
            )
            .expect("valid bare rafsi")
        };

        assert_eq!(render("lob"), "\u{ed84}\u{eda3}\u{ed90}");
        assert_eq!(render("jbo"), "\u{ed96}\u{ed90}\u{eda3}");
        assert_eq!(render("gism"), "\u{ed92}\u{eda2}\u{ed85}\u{ed87}");
        assert_eq!(render("gau"), "\u{ed92}\u{eda9}");
        assert_eq!(
            render("spaget"),
            "\u{ed85}\u{ed80}\u{eda0}\u{ed92}\u{eda1}\u{ed81}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalized_diacritic_fragments_use_the_validated_canonical_form() {
        for text in ["gáu", "ga\u{301}u"] {
            let part = LujvoPart::parse_bare_rafsi(text)
                .expect("a diacritic rafsi accepted by shape validation must remain fallible");
            assert_eq!(part.phonemes().as_str(), "gaŭ");
            assert_eq!(
                render_lujvo_fragment_for_orthography(
                    text,
                    LujvoFragmentKind::Rafsi,
                    LojbanOrthography::Cyrillic,
                    display_options(),
                )
                .expect("valid normalized diacritic rafsi"),
                "гаў"
            );
            assert_eq!(
                render_lujvo_fragment_for_orthography(
                    text,
                    LujvoFragmentKind::Rafsi,
                    LojbanOrthography::Zbalermorna,
                    display_options(),
                )
                .expect("valid normalized diacritic rafsi"),
                "\u{ed92}\u{eda9}"
            );
        }

        let hyphen = LujvoPart::parse_bonding_hyphen("ý")
            .expect("a diacritic hyphen accepted by validation must remain fallible");
        assert_eq!(hyphen.phonemes().as_str(), "y");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_each_bonding_hyphen_through_the_typed_fragment_path() {
        for (text, cyrillic) in [
            ("y", "ъ"),
            ("y'", "ъ"),
            ("'y", "ъ"),
            ("'y'", "ъ"),
            ("r", "р"),
            ("n", "н"),
        ] {
            assert_eq!(
                render_lujvo_fragment_for_orthography(
                    text,
                    LujvoFragmentKind::BondingHyphen,
                    LojbanOrthography::Cyrillic,
                    display_options(),
                )
                .expect("valid bonding hyphen"),
                cyrillic
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_fragments_return_typed_errors_without_latin_fallback() {
        assert!(matches!(
            render_lujvo_fragment_for_orthography(
                "hello",
                LujvoFragmentKind::Rafsi,
                LojbanOrthography::Cyrillic,
                display_options(),
            ),
            Err(LujvoFragmentRenderError::InvalidRafsi)
        ));
        assert!(matches!(
            render_lujvo_fragment_for_orthography(
                "x",
                LujvoFragmentKind::BondingHyphen,
                LojbanOrthography::Cyrillic,
                display_options(),
            ),
            Err(LujvoFragmentRenderError::InvalidBondingHyphen)
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_dictionary_rafsi_transliterates_without_ascii_latin_output() {
        let mut listed_count = 0;
        let mut universal_count = 0;
        let mut banl_universal_short_count = 0;

        for entry in jbotci_dictionary_data::english().entries() {
            for rafsi in entry.rafsi {
                assert_dictionary_rafsi_transliterates(
                    rafsi.form,
                    entry.word,
                    RafsiSource::Listed {
                        standing: rafsi.standing,
                    },
                );
                listed_count += 1;
            }

            if entry.word_type.is_gismu_like() {
                for (rafsi, source) in universal_gismu_rafsi_forms(entry.word) {
                    assert_dictionary_rafsi_transliterates(&rafsi, entry.word, source);
                    universal_count += 1;
                    if rafsi == "banl" && source == RafsiSource::UniversalShort {
                        banl_universal_short_count += 1;
                    }
                }
            }
        }

        assert!(
            listed_count > 0,
            "the listed rafsi sweep must be non-vacuous"
        );
        assert!(
            universal_count > 0,
            "the generated universal rafsi sweep must be non-vacuous"
        );
        assert_eq!(
            banl_universal_short_count, 1,
            "banl must be covered exactly once as a generated UniversalShort rafsi"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_dictionary_lujvo_decomposition_part_transliterates_without_fallback() {
        let mut attempted_lujvo_count = 0;
        let mut decomposed_lujvo_count = 0;
        let mut part_count = 0;

        let dictionary = jbotci_dictionary_data::english();
        for entry in dictionary.entries() {
            if entry.word_type != WordType::Lujvo {
                continue;
            }
            attempted_lujvo_count += 1;
            let Some(decomposition) = decompose_lujvo_like(
                dictionary,
                entry.word,
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("dictionary transliteration is not cancelled") else {
                continue;
            };
            for segment in &decomposition.segments {
                assert_dictionary_lujvo_part_transliterates(&segment.segment, entry.word);
                part_count += 1;
            }
            decomposed_lujvo_count += 1;
        }

        assert!(
            attempted_lujvo_count > 0,
            "the dictionary lujvo sweep must attempt at least one entry"
        );
        assert!(
            decomposed_lujvo_count > 0,
            "the dictionary lujvo sweep must produce at least one decomposition"
        );
        assert!(
            part_count >= decomposed_lujvo_count * 2,
            "every decomposed dictionary lujvo must contribute at least two parts"
        );
    }

    #[requires(!rafsi.is_empty())]
    #[requires(!word.is_empty())]
    #[ensures(true)]
    fn assert_dictionary_rafsi_transliterates(rafsi: &str, word: &str, source: RafsiSource) {
        for orthography in [LojbanOrthography::Cyrillic, LojbanOrthography::Zbalermorna] {
            let rendered = render_lujvo_fragment_for_orthography(
                rafsi,
                LujvoFragmentKind::Rafsi,
                orthography,
                display_options(),
            )
            .unwrap_or_else(|error| {
                panic!(
                    "dictionary rafsi {rafsi:?} ({source:?}) for {word:?} failed in {orthography:?}: {error}"
                )
            });
            assert!(
                !rendered.chars().any(|ch| ch.is_ascii_alphabetic()),
                "dictionary rafsi {rafsi:?} ({source:?}) for {word:?} retained ASCII Latin in {orthography:?}: {rendered:?}"
            );
        }
    }

    #[requires(!word.is_empty())]
    #[ensures(true)]
    fn assert_dictionary_lujvo_part_transliterates(part: &LujvoPart, word: &str) {
        let kind = match part {
            LujvoPart::Rafsi(_) => LujvoFragmentKind::Rafsi,
            LujvoPart::Hyphen(_) => LujvoFragmentKind::BondingHyphen,
        };
        let text = part.phonemes().as_str();
        for orthography in [LojbanOrthography::Cyrillic, LojbanOrthography::Zbalermorna] {
            let rendered =
                render_lujvo_fragment_for_orthography(text, kind, orthography, display_options())
                    .unwrap_or_else(|error| {
                        panic!(
                            "decomposition part {text:?} of dictionary lujvo {word:?} failed in {orthography:?}: {error}"
                        )
                    });
            assert!(
                !rendered.chars().any(|ch| ch.is_ascii_alphabetic()),
                "decomposition part {text:?} of dictionary lujvo {word:?} retained ASCII Latin in {orthography:?}: {rendered:?}"
            );
            assert!(
                !rendered.contains("⟨invalid "),
                "decomposition part {text:?} of dictionary lujvo {word:?} produced an error marker in {orthography:?}: {rendered:?}"
            );
        }
    }
}
