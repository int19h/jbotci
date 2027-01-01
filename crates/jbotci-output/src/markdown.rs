use std::fmt::Write;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_github_markdown::{GithubLinePosition, GithubTextBuffer, write_github_text};
use jbotci_search::vlacku::{
    INVALID_LOJBAN_WORD_CARD_MESSAGE, VlackuCard, VlackuCompositionKind, VlackuCompositionPiece,
};

use crate::unicode_math;
use crate::{DefinitionPlaceMap, GlyphStyle, indexed_place_spans_for_definition_line};

/// Canonical public jbotci base used for links in transport-neutral Markdown.
pub const DEFAULT_MARKDOWN_LINK_BASE: &str = "https://jbotci.app";

/// Render one dictionary card with inline dictionary links rooted at `link_base`.
#[requires(!link_base.trim_end_matches('/').is_empty())]
#[ensures(!ret.is_empty())]
pub fn render_vlacku_card_markdown_with_link_base(card: &VlackuCard, link_base: &str) -> String {
    let place_map = DefinitionPlaceMap::from_definition(&card.definition);
    let mut output = render_vlacku_headword_markdown(
        &card.word,
        card.word_type.as_deref(),
        card.selmaho
            .as_deref()
            .filter(|selmaho| !selmaho.trim().is_empty()),
    );

    if card.invalid_lojban_word {
        output.push_str("\n\n**Morphology:** ");
        output.push_str(INVALID_LOJBAN_WORD_CARD_MESSAGE);
    }
    if !card.decomposition.is_empty() {
        output.push_str("\n\n**Decomposition:** ");
        output.push_str(&render_vlacku_decomposition_markdown(&card.decomposition));
    }
    if !card.definition.trim().is_empty() {
        output.push_str("\n\n");
        output.push_str(&render_vlacku_detail_markdown(
            &card.definition,
            &place_map,
            link_base,
        ));
    }
    if !card.glosses.is_empty() {
        output.push_str("\n\n**Glosses:** ");
        push_code_list(&mut output, &card.glosses);
    }
    if !card.rafsi.is_empty() {
        output.push_str("\n\n**Rafsi:** ");
        push_code_list(&mut output, &card.rafsi);
    }
    output
}

/// Render the compact headword line shared by dictionary and classification cards.
#[requires(!word.is_empty())]
#[requires(word_type.is_none_or(|value| !value.trim().is_empty()))]
#[requires(selmaho.is_none_or(|value| !value.trim().is_empty()))]
#[ensures(!ret.is_empty())]
pub fn render_vlacku_headword_markdown(
    word: &str,
    word_type: Option<&str>,
    selmaho: Option<&str>,
) -> String {
    let mut output = String::from("### ");
    output.push_str(&inline_code(word));
    if let Some(word_type) = word_type {
        output.push_str(" — *");
        push_markdown_text_mid_line(&mut output, word_type);
        output.push('*');
    }
    if let Some(selmaho) = selmaho {
        output.push_str(" · **");
        push_markdown_text_mid_line(&mut output, selmaho);
        output.push_str("**");
    }
    output
}

/// Render dictionary cards as independently separated Markdown blocks.
#[requires(true)]
#[ensures(cards.is_empty() -> ret.is_empty())]
pub fn render_vlacku_cards_markdown(cards: &[VlackuCard]) -> String {
    render_vlacku_cards_markdown_with_link_base(cards, DEFAULT_MARKDOWN_LINK_BASE)
}

/// Render dictionary cards with inline links rooted at `link_base`.
#[requires(!link_base.trim_end_matches('/').is_empty())]
#[ensures(cards.is_empty() -> ret.is_empty())]
pub fn render_vlacku_cards_markdown_with_link_base(
    cards: &[VlackuCard],
    link_base: &str,
) -> String {
    let mut output = String::new();
    for (index, card) in cards.iter().enumerate() {
        if index > 0 {
            output.push_str("\n\n---\n\n");
        }
        output.push_str(&render_vlacku_card_markdown_with_link_base(card, link_base));
    }
    output
}

/// Render a lujvo decomposition as `rafsi·rafsi → source + source`.
#[requires(true)]
#[ensures(pieces.is_empty() -> ret.is_empty())]
pub fn render_vlacku_decomposition_markdown(pieces: &[VlackuCompositionPiece]) -> String {
    let mut output = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        if index > 0 {
            output.push('·');
        }
        output.push_str(&inline_code(&piece.surface));
        if piece.kind == VlackuCompositionKind::FuivlaRafsi {
            output.push_str(" (fu'ivla rafsi)");
        }
    }

    let mut source_count = 0usize;
    for piece in pieces {
        if piece.sources.is_empty() {
            continue;
        }
        if source_count == 0 {
            output.push_str(" → ");
        } else {
            output.push_str(" + ");
        }
        for (index, source) in piece.sources.iter().enumerate() {
            if index > 0 {
                output.push_str(" / ");
            }
            output.push_str(&inline_code(&source.word));
        }
        source_count += 1;
    }
    output
}

#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
fn render_vlacku_detail_markdown(
    input: &str,
    place_map: &DefinitionPlaceMap,
    link_base: &str,
) -> String {
    let mut output = String::new();
    for (line_index, line) in input.lines().enumerate() {
        if line_index > 0 {
            output.push_str("\n\n");
        }
        // Each definition line is its own paragraph, after a blank line.
        let mut position = GithubLinePosition::DOCUMENT_START;
        let mut pending = GithubTextBuffer::default();
        let spans = indexed_place_spans_for_definition_line(line, place_map, GlyphStyle::Unicode);
        for span in spans {
            let span = span.into_data();
            if let Some(place) = span.place {
                pending
                    .flush(&mut output, &mut position)
                    .expect("writing to a String cannot fail");
                output.push_str(&mathematical_place_variable(place));
                position = GithubLinePosition::AFTER_TEXT;
            } else {
                push_vlacku_text_with_links(
                    &mut output,
                    &span.text,
                    link_base,
                    &mut position,
                    &mut pending,
                );
            }
        }
        pending
            .flush(&mut output, &mut position)
            .expect("writing to a String cannot fail");
    }
    output
}

#[requires(place > 0)]
#[ensures(ret.starts_with('𝑥'))]
fn mathematical_place_variable(place: usize) -> String {
    format!("𝑥{}", GlyphStyle::Unicode.numeric_suffix(place))
}

#[requires(true)]
#[ensures(true)]
fn push_vlacku_text_with_links(
    output: &mut String,
    input: &str,
    link_base: &str,
    position: &mut GithubLinePosition,
    pending: &mut GithubTextBuffer,
) {
    let mut remaining = input;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('$') else {
            push_vlacku_text_links_only(output, remaining, link_base, position, pending);
            break;
        };
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('$') else {
            push_vlacku_text_links_only(output, remaining, link_base, position, pending);
            break;
        };
        push_vlacku_text_links_only(
            output,
            &remaining[..open_index],
            link_base,
            position,
            pending,
        );
        pending
            .flush(output, position)
            .expect("writing to a String cannot fail");
        let source = &after_open[..close_index];
        if let Some(rendered) = unicode_math::render(source) {
            output.push_str(&rendered);
        } else if source.is_empty() {
            output.push_str(&inline_code("$$"));
        } else {
            output.push_str(&inline_code(source));
        }
        *position = GithubLinePosition::AFTER_TEXT;
        remaining = &after_open[close_index + 1..];
    }
}

#[requires(true)]
#[ensures(true)]
fn push_vlacku_text_links_only(
    output: &mut String,
    input: &str,
    link_base: &str,
    position: &mut GithubLinePosition,
    pending: &mut GithubTextBuffer,
) {
    let mut remaining = input;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('{') else {
            pending.push(remaining);
            break;
        };
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('}') else {
            pending.push(remaining);
            break;
        };
        pending.push(&remaining[..open_index]);
        let inside = &after_open[..close_index];
        let word = inside.trim();
        if !word.is_empty() && !word.chars().any(char::is_whitespace) {
            let href = format!(
                "{}/vlacku/{}",
                link_base.trim_end_matches('/'),
                percent_encode_path_component(word),
            );
            pending
                .flush(output, position)
                .expect("writing to a String cannot fail");
            push_markdown_link(output, &inline_code(word), &href);
            *position = GithubLinePosition::AFTER_TEXT;
        } else {
            pending.push(&remaining[open_index..open_index + close_index + 2]);
        }
        remaining = &after_open[close_index + 1..];
    }
}

#[requires(true)]
#[ensures(true)]
fn push_code_list(output: &mut String, values: &[String]) {
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            output.push_str(", ");
        }
        output.push_str(&inline_code(value));
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn inline_code(text: &str) -> String {
    let longest_run = longest_backtick_run(text);
    let fence = "`".repeat(longest_run + 1);
    let needs_padding = text.starts_with(['`', ' ']) || text.ends_with(['`', ' ']);
    if needs_padding {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

#[requires(true)]
#[ensures(true)]
fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0usize;
    let mut current = 0usize;
    for character in text.chars() {
        if character == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

/// Writes text that follows other text on its line, such as text after an
/// emphasis marker, through [`push_markdown_text`].
#[requires(true)]
#[ensures(text.is_empty() == (output.len() == old(output.len())))]
fn push_markdown_text_mid_line(output: &mut String, text: &str) {
    let mut position = GithubLinePosition::AFTER_TEXT;
    push_markdown_text(output, text, &mut position);
}

/// Writes dictionary or diagnostic text as literal Markdown through the
/// escaper that cukta and gentufa share, and moves `position` past it.
#[requires(true)]
#[ensures(text.is_empty() == (output.len() == old(output.len())))]
fn push_markdown_text(output: &mut String, text: &str, position: &mut GithubLinePosition) {
    write_github_text(output, text, position).expect("writing to a String cannot fail");
}

#[requires(!label.is_empty())]
#[requires(!href.is_empty())]
#[ensures(true)]
fn push_markdown_link(output: &mut String, label: &str, href: &str) {
    output.push('[');
    output.push_str(label);
    output.push_str("](");
    output.push_str(href);
    output.push(')');
}

#[requires(true)]
#[ensures(true)]
fn percent_encode_path_component(input: &str) -> String {
    percent_encode(input, is_path_component_byte)
}

#[requires(true)]
#[ensures(true)]
fn percent_encode(input: &str, permitted: fn(u8) -> bool) -> String {
    let mut output = String::with_capacity(input.len());
    for byte in input.bytes() {
        if permitted(byte) {
            output.push(char::from(byte));
        } else {
            write!(&mut output, "%{byte:02X}").expect("writing to String cannot fail");
        }
    }
    output
}

#[requires(true)]
#[ensures(true)]
fn is_path_component_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'\'')
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_search::vlacku::{VlackuRequest, VlackuSearchOptions, run_vlacku_requests};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_url_keeps_the_address_inside_quotes() {
        let definition = "window.location.replace('https://mw.lojban.org');";
        let map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            render_vlacku_detail_markdown(definition, &map, DEFAULT_MARKDOWN_LINK_BASE),
            "window.location.replace\\('<https://mw.lojban.org>'\\);"
        );
    }

    /// Each definition line starts a paragraph, so a line marker at its start
    /// is literal. Dictionary text and the headword fields go through the
    /// shared escaper.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_text_uses_the_shared_escaper() {
        let definition = "1. x & {klama} (y)\n- z ~w~";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            render_vlacku_detail_markdown(definition, &place_map, DEFAULT_MARKDOWN_LINK_BASE),
            "1\\. x \\& [`klama`](https://jbotci.app/vlacku/klama) \\(y\\)\n\n\\- z \\~w\\~",
        );
        assert_eq!(
            render_vlacku_headword_markdown("blable", Some("a & b"), Some("A_B")),
            "### `blable` — *a \\& b* · **A\\_B**",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_card_markdown_indexes_places_and_renders_dictionary_fields() {
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("klama")],
            &VlackuSearchOptions::default(),
        )
        .expect("the test token stays clear");
        let card = output.cards.first().expect("klama has a dictionary card");
        let markdown = render_vlacku_card_markdown_with_link_base(card, DEFAULT_MARKDOWN_LINK_BASE);

        assert_eq!(
            markdown,
            concat!(
                "### `klama` — *gismu*\n\n",
                "𝑥₁ comes/goes to destination 𝑥₂ from origin 𝑥₃ via route 𝑥₄ ",
                "using means/vehicle 𝑥₅.\n\n",
                "**Glosses:** `come`\n\n",
                "**Rafsi:** `kla`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_card_markdown_for_a_classless_card_shows_no_class() {
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("blable fa'o")],
            &VlackuSearchOptions::default(),
        )
        .expect("the test token stays clear");
        let card = output
            .cards
            .first()
            .expect("a modifier-changed missing word yields a card");
        assert!(!card.known && card.word_type.is_none(), "{card:?}");
        let markdown = render_vlacku_card_markdown_with_link_base(card, DEFAULT_MARKDOWN_LINK_BASE);
        assert_eq!(markdown, "### `blable`");
    }

    #[test]
    #[should_panic]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_headword_markdown_refuses_a_blank_word_class() {
        let _ = render_vlacku_headword_markdown("blable", Some("  "), None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_card_markdown_uses_the_whole_definition_place_map() {
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("baldakyxa'i")],
            &VlackuSearchOptions::default(),
        )
        .expect("the test token stays clear");
        let card = output
            .cards
            .first()
            .expect("baldakyxa'i has a dictionary card");
        let markdown = render_vlacku_card_markdown_with_link_base(card, DEFAULT_MARKDOWN_LINK_BASE);

        assert!(
            markdown.contains("𝑥₁ is a great sword for use against 𝑥₂ by 𝑥₃."),
            "{markdown}"
        );
        assert!(!markdown.contains("𝑥₄"), "{markdown}");
        assert!(!markdown.contains("𝑥₅"), "{markdown}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_card_markdown_renders_avgadro_unicode_math() {
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("avgadro")],
            &VlackuSearchOptions::default(),
        )
        .expect("the test token stays clear");
        let card = output.cards.first().expect("avgadro has a dictionary card");
        let markdown = render_vlacku_card_markdown_with_link_base(card, DEFAULT_MARKDOWN_LINK_BASE);

        assert_eq!(
            markdown,
            concat!(
                "### `avgadro` — *fu'ivla*\n\n",
                "𝑥₁ is Avogadro constant `N_{A}` \\[approximately equal to: ",
                "6.02214129(27)×10²³ mol⁻¹\\], expressed in units 𝑥₂ in ",
                "paradigm/system/metaphysics/universe 𝑥₃ \\(default: this, our actual, ",
                "physical universe\\).\n\n",
                "**Glosses:** ",
                "`6.02214129(27)×10^23 mol^(−1) (approximately Avogadro constant N_A)`, ",
                "`Avogadro constant (N_A; approximately 6.02214129(27)×10^23 mol^(−1))`, ",
                "`Avogadro's number (Avogadro constant N_A; approximately ",
                "6.02214129(27)×10^23 mol^(−1))`, ",
                "`N_A (Avogadro constant; approximately 6.02214129(27)×10^23 mol^(−1))`",
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_card_markdown_preserves_unmappable_latex_in_code() {
        let definition = r"before $\sqrt{x}$ and $N_{A}$ after";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            render_vlacku_detail_markdown(definition, &place_map, DEFAULT_MARKDOWN_LINK_BASE),
            r"before `\sqrt{x}` and `N_{A}` after",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_detail_markdown_renders_formulas_not_single_places() {
        let definition = r"$x_1 + x_2$ $\frac{(x_1 - x_2)}{x_3}$";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            render_vlacku_detail_markdown(definition, &place_map, DEFAULT_MARKDOWN_LINK_BASE),
            r"𝑥₁+𝑥₂ `\frac{(x_1 - x_2)}{x_3}`",
        );
    }
}
