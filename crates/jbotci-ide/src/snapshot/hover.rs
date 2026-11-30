#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_dictionary::{LookupKey, normalize_lookup_query};
use jbotci_morphology::{LujvoPart, Word, WordKind, WordLike, WordLikeData, canonicalize_text};
use jbotci_output::{render_vlacku_cards_markdown, render_vlacku_headword_markdown};
use jbotci_search::compounds::{cmavo_sequence_containing, compound_cards};
use jbotci_search::vlacku::{
    VlackuCard, VlackuCompositionKind, VlackuCompositionPiece, VlackuRequest, VlackuSearchOptions,
    dictionary_entry_card, run_vlacku_requests, word_like_lookup_text,
};
use jbotci_source::SourceSpan;

use super::DocumentSnapshot;

/// Markdown hover documentation and its full half-open source span.
#[invariant(!markdown.is_empty())]
#[invariant(span.byte_start < span.byte_end && span.char_start < span.char_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverContent {
    pub markdown: String,
    pub span: SourceSpan,
}

#[invariant(word.span().byte_start < word.span().byte_end)]
#[invariant(word.span().char_start < word.span().char_end)]
#[derive(Debug, Clone, Copy)]
struct HoverWord<'snapshot> {
    word: &'snapshot Word,
    semantics: HoverSemantics,
}

#[invariant(!cards.is_empty())]
#[invariant(span.byte_start < span.byte_end && span.char_start < span.char_end)]
#[derive(Debug, Clone, PartialEq)]
struct CmavoSequenceDocumentation {
    cards: Vec<VlackuCard>,
    span: SourceSpan,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoverSemantics {
    Dictionary,
    MorphologyOnly,
}

impl DocumentSnapshot {
    /// Build transport-neutral Markdown documentation for the word at `char_offset`.
    ///
    /// The returned source span remains in source coordinates. Callers choose their
    /// position encoding through [`crate::LineIndex`], as they do for diagnostics.
    /// For a cmavo in a dictionary-attested sequence, the longest containing
    /// sequence replaces the constituent card and supplies the hover span.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|hover| hover.span.char_start <= char_offset && char_offset < hover.span.char_end))]
    pub fn hover(&self, char_offset: usize) -> Option<HoverContent> {
        let word_at = self.word_at(char_offset)?;

        if matches!(word_at.word.as_data(), data!(WordLike::ZeiCompound { .. })) {
            return Some(new!(HoverContent {
                markdown: zei_compound_hover_markdown(word_at.word),
                span: word_at.span.clone(),
            }));
        }

        let target =
            hover_word_in_word_like(word_at.word, char_offset, HoverSemantics::Dictionary)?;
        if target.semantics == HoverSemantics::Dictionary
            && word_at
                .word
                .bare_word()
                .is_some_and(|word| std::ptr::eq(word, target.word))
            && let Some(sequence) = self.cmavo_sequence_documentation(word_at.index)
        {
            let sequence = sequence.into_data();
            return Some(new!(HoverContent {
                markdown: render_vlacku_cards_markdown(&sequence.cards),
                span: sequence.span,
            }));
        }

        let markdown = match target.semantics {
            HoverSemantics::Dictionary => dictionary_hover_markdown(target.word),
            HoverSemantics::MorphologyOnly => word_classification_markdown(target.word),
        };

        Some(new!(HoverContent {
            markdown,
            span: target.word.span().clone(),
        }))
    }

    #[requires(index < self.words.words.len())]
    #[ensures(ret.as_ref().is_none_or(|sequence| !sequence.cards.is_empty()))]
    #[ensures(ret.as_ref().is_none_or(|sequence| sequence.span.char_start <= self.word_spans[index].char_start && self.word_spans[index].char_end <= sequence.span.char_end))]
    fn cmavo_sequence_documentation(&self, index: usize) -> Option<CmavoSequenceDocumentation> {
        let dictionary = jbotci_dictionary_data::english();
        let compound = cmavo_sequence_containing(dictionary, &self.words.words, &self.text, index)?;
        let cards = compound_cards(dictionary, &compound)
            .into_iter()
            .map(cmavo_sequence_card_for_hover)
            .collect();
        Some(new!(CmavoSequenceDocumentation {
            cards,
            span: compound.into_data().span
        }))
    }

    #[requires(index < self.words.words.len())]
    #[ensures(ret.as_ref().is_none_or(|span| span.char_start <= self.word_spans[index].char_start && self.word_spans[index].char_end <= span.char_end))]
    pub(super) fn attested_cmavo_sequence_span(&self, index: usize) -> Option<SourceSpan> {
        self.cmavo_sequence_documentation(index)
            .map(|documentation| documentation.span.clone())
    }
}

#[requires(card.author.is_some())]
#[ensures(ret.word_type == "cmavo sequence")]
fn cmavo_sequence_card_for_hover(card: VlackuCard) -> VlackuCard {
    card.with_data(data! {
        word_type: "cmavo sequence".to_owned(),
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|target| target.word.span().char_start <= offset && offset < target.word.span().char_end))]
fn hover_word_in_word_like<'word>(
    mut word_like: &'word WordLike,
    offset: usize,
    mut semantics: HoverSemantics,
) -> Option<HoverWord<'word>> {
    let mut trailing: Vec<&'word Word> = Vec::new();
    let found = loop {
        match word_like.as_data() {
            data!(WordLike::LerfuWord { base, bu }) => {
                trailing.push(bu);
                word_like = base;
                semantics = HoverSemantics::MorphologyOnly;
            }
            data!(WordLike::ZeiCompound { left, zei, right }) => {
                trailing.push(right);
                trailing.push(zei);
                word_like = left;
                semantics = HoverSemantics::MorphologyOnly;
            }
            data!(WordLike::PlainWord(word)) => break hover_word_at(word, offset, semantics),
            data!(WordLike::QuotedWord { zo, word }) => {
                break hover_word_at(
                    zo,
                    offset,
                    inherited_semantics(semantics, HoverSemantics::Dictionary),
                )
                .or_else(|| {
                    hover_word_at(
                        word,
                        offset,
                        inherited_semantics(semantics, HoverSemantics::Dictionary),
                    )
                });
            }
            data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
                break hover_word_at(
                    mahoi,
                    offset,
                    inherited_semantics(semantics, HoverSemantics::Dictionary),
                )
                .or_else(|| {
                    hover_word_at(
                        word,
                        offset,
                        inherited_semantics(semantics, HoverSemantics::Dictionary),
                    )
                });
            }
            data!(WordLike::DelimitedNonLojbanQuote {
                zoi,
                opening_delimiter,
                closing_delimiter,
                ..
            }) => {
                break hover_word_at(
                    zoi,
                    offset,
                    inherited_semantics(semantics, HoverSemantics::Dictionary),
                )
                .or_else(|| {
                    hover_word_at(opening_delimiter, offset, HoverSemantics::MorphologyOnly)
                })
                .or_else(|| {
                    hover_word_at(closing_delimiter, offset, HoverSemantics::MorphologyOnly)
                });
            }
            data!(WordLike::QuotedWords {
                lohu,
                quoted_words,
                lehu,
            }) => {
                break hover_word_at(
                    lohu,
                    offset,
                    inherited_semantics(semantics, HoverSemantics::Dictionary),
                )
                .or_else(|| {
                    quoted_words.iter().find_map(|word| {
                        hover_word_at(word, offset, HoverSemantics::MorphologyOnly)
                    })
                })
                .or_else(|| {
                    hover_word_at(
                        lehu,
                        offset,
                        inherited_semantics(semantics, HoverSemantics::Dictionary),
                    )
                });
            }
            data!(WordLike::DelimitedWordQuote { marker, .. }) => {
                break hover_word_at(
                    marker,
                    offset,
                    inherited_semantics(semantics, HoverSemantics::Dictionary),
                );
            }
            data!(WordLike::ReplacementQuote { runs, lehai }) => {
                break runs
                    .iter()
                    .find_map(|run| {
                        hover_word_at(
                            &run.marker,
                            offset,
                            inherited_semantics(semantics, HoverSemantics::Dictionary),
                        )
                        .or_else(|| {
                            run.words.iter().find_map(|word| {
                                jbotci_tree::with_tree_stack(|| {
                                    hover_word_in_word_like(
                                        &word.word,
                                        offset,
                                        HoverSemantics::MorphologyOnly,
                                    )
                                })
                            })
                        })
                    })
                    .or_else(|| {
                        hover_word_at(
                            lehai,
                            offset,
                            inherited_semantics(semantics, HoverSemantics::Dictionary),
                        )
                    });
            }
        }
    };
    if found.is_some() {
        return found;
    }
    trailing
        .into_iter()
        .rev()
        .find_map(|word| hover_word_at(word, offset, HoverSemantics::MorphologyOnly))
}

#[requires(true)]
#[ensures(ret.as_ref().is_some() == (word.span().char_start <= offset && offset < word.span().char_end))]
fn hover_word_at(word: &Word, offset: usize, semantics: HoverSemantics) -> Option<HoverWord<'_>> {
    (word.span().char_start <= offset && offset < word.span().char_end)
        .then(|| new!(HoverWord { word, semantics }))
}

#[requires(true)]
#[ensures(matches!(inherited, HoverSemantics::MorphologyOnly) -> ret == HoverSemantics::MorphologyOnly)]
fn inherited_semantics(inherited: HoverSemantics, requested: HoverSemantics) -> HoverSemantics {
    match inherited {
        HoverSemantics::Dictionary => requested,
        HoverSemantics::MorphologyOnly => HoverSemantics::MorphologyOnly,
    }
}

#[requires(matches!(word_like.as_data(), data!(WordLike::ZeiCompound { .. })))]
#[ensures(!ret.is_empty())]
fn zei_compound_hover_markdown(word_like: &WordLike) -> String {
    let lookup_text = word_like_headword(word_like);
    let dictionary = jbotci_dictionary_data::english();
    let own_cards = dictionary
        .exact_definition_indices(&LookupKey::from_stored(&lookup_text))
        .into_iter()
        .map(|index| {
            dictionary_entry_card(
                dictionary,
                dictionary.entry_for_index(index).expect("exact entry"),
                None,
                true,
            )
        })
        .map(zei_compound_card_for_hover)
        .collect::<Vec<_>>();
    if !own_cards.is_empty() {
        return render_vlacku_cards_markdown(&own_cards);
    }

    let mut markdown = render_vlacku_headword_markdown(&lookup_text, "ZEI compound", None);
    let mut component_cards = Vec::new();
    append_zei_component_cards(word_like, &mut component_cards);
    if !component_cards.is_empty() {
        markdown.push_str("\n\n---\n\n");
        markdown.push_str(&render_vlacku_cards_markdown(&component_cards));
    }
    markdown
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_like_headword(word_like: &WordLike) -> String {
    if let Some(lookup_text) = word_like_lookup_text(word_like) {
        return lookup_text;
    }

    let mut suffixes: Vec<(bool, &Word)> = Vec::new();
    let mut current = word_like;
    let mut headword = loop {
        match current.as_data() {
            data!(WordLike::LerfuWord { base, bu }) => {
                suffixes.push((false, bu));
                current = base;
            }
            data!(WordLike::ZeiCompound { left, right, .. }) => {
                suffixes.push((true, right));
                current = left;
            }
            data!(WordLike::PlainWord(word)) => break word.canonical_phonemes(),
            data!(WordLike::QuotedWord { zo, word }) => {
                break format!("{} {}", zo.canonical_phonemes(), word.canonical_phonemes());
            }
            data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
                break format!(
                    "{} {}",
                    mahoi.canonical_phonemes(),
                    word.canonical_phonemes()
                );
            }
            data!(WordLike::DelimitedNonLojbanQuote {
                zoi,
                opening_delimiter,
                quoted_text,
                closing_delimiter,
            }) => {
                break format!(
                    "{} {} {} {}",
                    zoi.canonical_phonemes(),
                    opening_delimiter.canonical_phonemes(),
                    quoted_text.text,
                    closing_delimiter.canonical_phonemes(),
                );
            }
            data!(WordLike::QuotedWords {
                lohu,
                quoted_words,
                lehu,
            }) => {
                let mut headword = lohu.canonical_phonemes();
                for word in quoted_words {
                    headword.push(' ');
                    headword.push_str(&word.canonical_phonemes());
                }
                headword.push(' ');
                headword.push_str(&lehu.canonical_phonemes());
                break headword;
            }
            data!(WordLike::DelimitedWordQuote {
                marker,
                quoted_text,
            }) => break format!("{} {}", marker.canonical_phonemes(), quoted_text.text),
            data!(WordLike::ReplacementQuote { runs, lehai }) => {
                let mut words = Vec::new();
                for run in runs {
                    words.push(run.marker.canonical_phonemes());
                    words.extend(run.words.iter().map(|word| {
                        jbotci_tree::with_tree_stack(|| word_like_headword(&word.word))
                    }));
                }
                words.push(lehai.canonical_phonemes());
                break words.join(" ");
            }
        }
    };
    for (is_zei, word) in suffixes.into_iter().rev() {
        if is_zei {
            headword.push_str(" zei ");
        } else {
            headword.push(' ');
        }
        headword.push_str(&word.canonical_phonemes());
    }
    headword
}

#[requires(card.author.is_some())]
#[ensures(ret.word_type == "ZEI compound")]
fn zei_compound_card_for_hover(card: VlackuCard) -> VlackuCard {
    card.with_data(data! {
        word_type: "ZEI compound".to_owned(),
    })
}

#[requires(true)]
#[ensures(cards.len() >= old(cards.len()))]
fn append_zei_component_cards(mut word_like: &WordLike, cards: &mut Vec<VlackuCard>) {
    let mut rights: Vec<&Word> = Vec::new();
    while let data!(WordLike::ZeiCompound { left, right, .. }) = word_like.as_data() {
        rights.push(right);
        word_like = left;
    }
    cards.extend(dictionary_cards_for_word_like_component(word_like));
    for right in rights.into_iter().rev() {
        cards.extend(dictionary_cards_for_word(right));
    }
}

#[requires(true)]
#[ensures(ret.iter().all(|card| card.author.is_some()))]
fn dictionary_cards_for_word_like_component(word_like: &WordLike) -> Vec<VlackuCard> {
    let Some(lookup_text) = word_like_lookup_text(word_like) else {
        return Vec::new();
    };
    let output = run_vlacku_requests(
        jbotci_dictionary_data::english(),
        &[VlackuRequest::valsi(lookup_text.as_str())],
        &hover_vlacku_options(false),
    )
    .expect("a caller with no deadline holds a token that stays clear");
    output
        .cards
        .into_iter()
        .filter(|card| card.author.is_some() && same_lookup_key(&card.word, &lookup_text))
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn dictionary_hover_markdown(word: &Word) -> String {
    match word.kind() {
        WordKind::Cmevla => word_classification_markdown(word),
        WordKind::Lujvo => lujvo_hover_markdown(word),
        WordKind::Cmavo | WordKind::Gismu | WordKind::Fuhivla => {
            let cards = dictionary_cards_for_word(word);
            if cards.is_empty() {
                word_classification_markdown(word)
            } else {
                render_vlacku_cards_markdown(&cards)
            }
        }
    }
}

#[requires(word.kind() == WordKind::Lujvo)]
#[ensures(!ret.is_empty())]
fn lujvo_hover_markdown(word: &Word) -> String {
    let lookup_text = word.canonical_phonemes();
    let output = run_vlacku_requests(
        jbotci_dictionary_data::english(),
        &[VlackuRequest::lujvo(lookup_text.as_str())],
        &hover_vlacku_options(true),
    )
    .expect("a caller with no deadline holds a token that stays clear");
    let decomposition = morphology_lujvo_decomposition(word, &output.cards);
    let own_cards = output
        .cards
        .iter()
        .filter(|card| card.author.is_some() && same_lookup_key(&card.word, &lookup_text))
        .cloned()
        .map(|card| with_decomposition(card, decomposition.clone()))
        .collect::<Vec<_>>();
    let has_own_cards = !own_cards.is_empty();
    let mut cards = if has_own_cards {
        own_cards
    } else {
        vec![
            output
                .cards
                .iter()
                .find(|card| same_lookup_key(&card.word, &lookup_text))
                .cloned()
                .map(|card| with_decomposition(card, decomposition.clone()))
                .expect("a morphology-valid lujvo search has a classification card"),
        ]
    };
    cards.extend(
        output
            .cards
            .iter()
            .filter(|card| {
                card.author.is_some()
                    && !same_lookup_key(&card.word, &lookup_text)
                    && (!has_own_cards
                        || decomposition
                            .iter()
                            .filter(|piece| piece.kind == VlackuCompositionKind::FuivlaRafsi)
                            .any(|piece| {
                                piece
                                    .sources
                                    .iter()
                                    .any(|source| Some(source.entry_index) == card.entry_index)
                            }))
            })
            .cloned()
            .map(without_decomposition),
    );
    render_vlacku_cards_markdown(&cards)
}

#[requires(true)]
#[ensures(ret.invalid_lojban_word -> ret.decomposition.is_empty())]
#[ensures(!ret.invalid_lojban_word -> ret.decomposition.len() == old(decomposition.len()))]
fn with_decomposition(card: VlackuCard, decomposition: Vec<VlackuCompositionPiece>) -> VlackuCard {
    let decomposition = if card.invalid_lojban_word {
        Vec::new()
    } else {
        decomposition
    };
    card.with_data(data! {
        decomposition: decomposition,
    })
}

#[requires(true)]
#[ensures(ret.decomposition.is_empty())]
fn without_decomposition(card: VlackuCard) -> VlackuCard {
    card.with_data(data! {
        decomposition: Vec::new(),
    })
}

#[requires(word.kind() == WordKind::Lujvo)]
#[ensures(!ret.is_empty())]
fn morphology_lujvo_decomposition(
    word: &Word,
    cards: &[VlackuCard],
) -> Vec<VlackuCompositionPiece> {
    let lookup_text = word.canonical_phonemes();
    let annotated = cards
        .iter()
        .find(|card| same_lookup_key(&card.word, &lookup_text) && !card.decomposition.is_empty());
    let parts = word.lujvo_parts().expect("lujvo words carry parsed parts");
    parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let kind = match part {
                LujvoPart::Rafsi(_)
                    if part.is_fuhivla_rafsi_before(parts.as_slice().get(index + 1)) =>
                {
                    VlackuCompositionKind::FuivlaRafsi
                }
                LujvoPart::Rafsi(_) => VlackuCompositionKind::Rafsi,
                LujvoPart::Hyphen(_) => VlackuCompositionKind::Hyphen,
            };
            let surface = canonicalize_text(part.phonemes().as_str());
            let sources = annotated
                .and_then(|card| card.decomposition.get(index))
                .filter(|piece| piece.kind == kind && same_lookup_key(&piece.surface, &surface))
                .map(|piece| piece.sources.clone())
                .unwrap_or_default();
            VlackuCompositionPiece {
                kind,
                surface,
                sources,
            }
        })
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_classification_markdown(word: &Word) -> String {
    let word_type = match word.kind() {
        WordKind::Cmavo => "cmavo",
        WordKind::Gismu => "gismu",
        WordKind::Lujvo => "lujvo",
        WordKind::Fuhivla => "fu'ivla",
        WordKind::Cmevla => "name word (cmevla)",
    };
    render_vlacku_headword_markdown(&word.canonical_phonemes(), word_type, word.selmaho())
}

#[requires(true)]
#[ensures(ret.iter().all(|card| card.author.is_some()))]
fn dictionary_cards_for_word(word: &Word) -> Vec<VlackuCard> {
    let output = run_vlacku_requests(
        jbotci_dictionary_data::english(),
        &[VlackuRequest::valsi(word.canonical_phonemes().as_str())],
        &hover_vlacku_options(false),
    )
    .expect("a caller with no deadline holds a token that stays clear");
    output
        .cards
        .into_iter()
        .filter(|card| card.author.is_some())
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn same_lookup_key(left: &str, right: &str) -> bool {
    normalize_lookup_query(left) == normalize_lookup_query(right)
}

#[requires(true)]
#[ensures(ret.count == usize::MAX)]
#[ensures(ret.decompose_lujvo == decompose_lujvo)]
fn hover_vlacku_options(decompose_lujvo: bool) -> VlackuSearchOptions {
    VlackuSearchOptions::default().with_data(data! {
        count: usize::MAX,
        decompose_lujvo: decompose_lujvo,
        show_entry_decomposition: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jbotci_dictionary::EntryIndex;
    use jbotci_search::vlacku::VlackuCompositionSource;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cursor_prefers_longest_containing_sequence_and_can_cross_blocks_partition() {
        let snapshot = DocumentSnapshot::new("bi no no vo".to_owned(), 1);
        let selected = snapshot.cmavo_sequence_documentation(1).unwrap();
        assert_eq!(selected.span.byte_start, 0);
        assert_eq!(selected.span.byte_end, 11);
        let snapshot = DocumentSnapshot::new("ba pu ba".to_owned(), 1);
        let selected = snapshot.cmavo_sequence_documentation(2).unwrap();
        assert_eq!(selected.span.byte_start, 3);
        assert_eq!(selected.span.byte_end, 8);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_key_matches_h_and_modifier_apostrophe_cards() {
        assert!(same_lookup_key("nuhempcr", "nu'empcr"));
        assert!(same_lookup_key("gaurkihu", "gaurki'u"));
        assert!(same_lookup_key("gaurki\u{02bc}u", "gaurki'u"));
        assert!(same_lookup_key("gaurki\u{2019}u", "gaurki'u"));
        assert!(!same_lookup_key("jo\u{2018}a", "jo'a"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zei_hover_keeps_the_h_spelling_component_card() {
        for source in [
            "nu'empcr zei klama",
            "nu\u{02bc}empcr zei klama",
            "nuhempcr zei klama",
        ] {
            let markdown = DocumentSnapshot::new(source.to_owned(), 1)
                .hover(0)
                .expect("zei hover")
                .markdown
                .clone();
            assert!(
                markdown.contains("New Hampshire"),
                "{source} dropped the nuhempcr card: {markdown}"
            );
            assert!(markdown.contains("nu'empcr zei klama"), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_hover_shows_fuivla_stem_source() {
        let markdown = DocumentSnapshot::new("ierxydatsi'o".to_owned(), 1)
            .hover(0)
            .expect("lujvo hover")
            .markdown
            .clone();
        assert!(markdown.contains("`ierx` (fu'ivla rafsi)"), "{markdown}");
        assert!(markdown.contains("hierarchy"), "{markdown}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn magic_word_hover_does_not_show_a_false_morphology_warning() {
        let markdown = DocumentSnapshot::new("zo klama".to_owned(), 1)
            .hover(0)
            .expect("magic word hover")
            .markdown
            .clone();
        assert!(markdown.contains("zo"), "{markdown}");
        assert!(
            !markdown.contains(jbotci_search::vlacku::INVALID_LOJBAN_WORD_CARD_MESSAGE),
            "{markdown}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_cards_do_not_gain_hover_decomposition() {
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("fa'onai")],
            &hover_vlacku_options(true),
        )
        .expect("clear cancellation");
        let card = output
            .cards
            .into_iter()
            .find(|card| card.word == "fa'onai")
            .expect("invalid dictionary card");
        let card = with_decomposition(
            card,
            vec![VlackuCompositionPiece {
                kind: VlackuCompositionKind::Rafsi,
                surface: "fa".to_owned(),
                sources: vec![new!(VlackuCompositionSource {
                    entry_index: EntryIndex(0),
                    word: "facki".to_owned(),
                })],
            }],
        );
        assert!(card.invalid_lojban_word);
        assert!(card.decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_hover_keeps_the_best_card_for_apostrophe_spellings() {
        for source in ["gaurki'u", "gaurkihu", "gaurki\u{02bc}u", "gaurki\u{2019}u"] {
            let markdown = DocumentSnapshot::new(source.to_owned(), 1)
                .hover(0)
                .expect("lujvo hover")
                .markdown
                .clone();
            let best = markdown.find("gaurki'u").expect("best lujvo card");
            if let Some(worse) = markdown.find("gaurkihu") {
                assert!(best < worse, "{source}");
            }
        }
    }
}
