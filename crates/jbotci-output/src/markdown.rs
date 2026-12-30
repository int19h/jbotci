use std::fmt::Write;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_diagnostics::{DiagnosticTextLink, DiagnosticTextRole, DiagnosticTextSegment};
use jbotci_github_markdown::{GithubLinePosition, write_github_text};
use jbotci_search::vlacku::{
    INVALID_LOJBAN_WORD_CARD_MESSAGE, VlackuCard, VlackuCompositionKind, VlackuCompositionPiece,
};

use crate::unicode_math;
use crate::{DefinitionPlaceMap, GlyphStyle, indexed_place_spans_for_definition_line};

/// Canonical public jbotci base used for links in transport-neutral Markdown.
pub const DEFAULT_MARKDOWN_LINK_BASE: &str = "https://jbotci.app";

/// Render diagnostic rich-text runs as CommonMark using the canonical jbotci links.
///
/// Specific Lojban words use code spans. Selma'o and word categories use strong
/// emphasis, while grammar constructs and explanatory keywords use ordinary
/// emphasis. Punctuation and plain prose remain unstyled. Any typed link on a
/// segment wraps that styled run without discarding its role-specific markup.
#[requires(true)]
#[ensures(segments.is_empty() -> ret.is_empty())]
pub fn render_diagnostic_text_segments_markdown(segments: &[DiagnosticTextSegment]) -> String {
    render_diagnostic_text_segments_markdown_with_link_base(segments, DEFAULT_MARKDOWN_LINK_BASE)
}

/// Render diagnostic rich-text runs with links rooted at `link_base`.
#[requires(!link_base.trim_end_matches('/').is_empty())]
#[ensures(segments.is_empty() -> ret.is_empty())]
pub fn render_diagnostic_text_segments_markdown_with_link_base(
    segments: &[DiagnosticTextSegment],
    link_base: &str,
) -> String {
    let mut output = String::new();
    // The rendered run is a standalone string, so its first segment may start
    // a line wherever a caller puts it.
    let mut position = GithubLinePosition::DOCUMENT_START;
    for segment in segments {
        if let Some(href) = segment
            .link
            .as_ref()
            .and_then(|link| diagnostic_link_href(link_base, link))
        {
            // The label of a link follows its `[`, so it never starts a line.
            let mut label_position = GithubLinePosition::AFTER_TEXT;
            let styled =
                render_diagnostic_segment_role(segment.role, &segment.text, &mut label_position);
            push_markdown_link(&mut output, &styled, &href);
            position = GithubLinePosition::AFTER_TEXT;
        } else {
            output.push_str(&render_diagnostic_segment_role(
                segment.role,
                &segment.text,
                &mut position,
            ));
        }
    }
    output
}

/// Render one dictionary card as a compact Markdown documentation block.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn render_vlacku_card_markdown(card: &VlackuCard) -> String {
    render_vlacku_card_markdown_with_link_base(card, DEFAULT_MARKDOWN_LINK_BASE)
}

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

/// Renders one diagnostic segment and moves `position` past it. Only an
/// unstyled segment can start a line: a styled one starts with its own
/// emphasis or code marker.
#[requires(!text.is_empty())]
#[ensures(!ret.is_empty())]
#[ensures(!matches!(role, DiagnosticTextRole::Punctuation | DiagnosticTextRole::Plain) -> *position == GithubLinePosition::AFTER_TEXT)]
fn render_diagnostic_segment_role(
    role: DiagnosticTextRole,
    text: &str,
    position: &mut GithubLinePosition,
) -> String {
    let mut output = String::new();
    let (open, close) = match role {
        DiagnosticTextRole::Punctuation | DiagnosticTextRole::Plain => {
            push_markdown_text(&mut output, text, position);
            return output;
        }
        DiagnosticTextRole::SpecificWord => {
            *position = GithubLinePosition::AFTER_TEXT;
            return inline_code(text);
        }
        DiagnosticTextRole::Selmaho | DiagnosticTextRole::WordCategory => ("**", "**"),
        DiagnosticTextRole::Construct | DiagnosticTextRole::Keyword => ("*", "*"),
    };
    output.push_str(open);
    push_markdown_text_mid_line(&mut output, text);
    output.push_str(close);
    *position = GithubLinePosition::AFTER_TEXT;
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
        let spans = indexed_place_spans_for_definition_line(line, place_map, GlyphStyle::Unicode);
        for span in spans {
            let span = span.into_data();
            if let Some(place) = span.place {
                output.push_str(&mathematical_place_variable(place));
                position = GithubLinePosition::AFTER_TEXT;
            } else {
                push_vlacku_text_with_links(&mut output, &span.text, link_base, &mut position);
            }
        }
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
) {
    let mut remaining = input;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('$') else {
            push_vlacku_text_links_only(output, remaining, link_base, position);
            break;
        };
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('$') else {
            push_vlacku_text_links_only(output, remaining, link_base, position);
            break;
        };
        push_vlacku_text_links_only(output, &remaining[..open_index], link_base, position);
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
) {
    let mut remaining = input;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('{') else {
            push_markdown_text(output, remaining, position);
            break;
        };
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('}') else {
            push_markdown_text(output, remaining, position);
            break;
        };
        push_markdown_text(output, &remaining[..open_index], position);
        let inside = &after_open[..close_index];
        let word = inside.trim();
        if !word.is_empty() && !word.chars().any(char::is_whitespace) {
            let href = format!(
                "{}/vlacku/{}",
                link_base.trim_end_matches('/'),
                percent_encode_path_component(word),
            );
            push_markdown_link(output, &inline_code(word), &href);
            *position = GithubLinePosition::AFTER_TEXT;
        } else {
            push_markdown_text(
                output,
                &remaining[open_index..open_index + close_index + 2],
                position,
            );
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
#[ensures(ret.as_ref().is_none_or(|href| !href.is_empty()))]
fn diagnostic_link_href(link_base: &str, link: &DiagnosticTextLink) -> Option<String> {
    let base = link_base.trim_end_matches('/');
    if let Some(word) = link.vlacku_word() {
        return Some(format!(
            "{base}/vlacku/{}",
            percent_encode_path_component(word)
        ));
    }
    if let Some((section_id, anchor)) = link.cll_section() {
        let mut href = format!(
            "{base}/cukta/section/{}",
            percent_encode_path_component(section_id),
        );
        if let Some(anchor) = anchor {
            href.push('#');
            href.push_str(&percent_encode_fragment(anchor.trim_start_matches('#')));
        }
        return Some(href);
    }
    if let Some(rule_name) = link.ebnf_rule() {
        let location = jbotci_cll::ebnf_rule_location(rule_name)?;
        return Some(format!(
            "{base}/cukta/section/{}#{}",
            percent_encode_path_component(location.section_id),
            percent_encode_fragment(location.anchor_id),
        ));
    }
    unreachable!("diagnostic text link variants are exhaustive")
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
fn percent_encode_fragment(input: &str) -> String {
    percent_encode(input, is_fragment_byte)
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

#[requires(true)]
#[ensures(true)]
fn is_fragment_byte(byte: u8) -> bool {
    is_path_component_byte(byte) || matches!(byte, b':' | b'@' | b'/' | b'?')
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_diagnostics::DiagnosticTextRole;
    use jbotci_search::vlacku::{VlackuRequest, VlackuSearchOptions, run_vlacku_requests};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn free_modifier_markdown_link_opens_section_21_3_12_at_the_rule() {
        let segment =
            DiagnosticTextSegment::new(DiagnosticTextRole::Construct, "free modifier".to_owned());
        let markdown = render_diagnostic_text_segments_markdown(&[segment]);
        let expected_href = "https://jbotci.app/cukta/section/ebnf-free#ebnf-rule-free";
        assert_eq!(markdown, format!("[*free modifier*]({expected_href})"));

        let site = jbotci_cll::embedded_cll_site().expect("embedded CLL loads");
        let section =
            jbotci_cll::cll_lookup_section(site, "ebnf-free").expect("ebnf-free section exists");
        assert_eq!(
            section.number.map(|number| number.to_string()).as_deref(),
            Some("21.3.12")
        );
        let matches = section
            .blocks
            .iter()
            .filter_map(|block| match block {
                jbotci_cll::CllBlock::Ebnf { entries, .. } => Some(entries),
                _ => None,
            })
            .flatten()
            .filter(|entry| entry.anchor_id == "ebnf-rule-free")
            .count();
        assert_eq!(matches, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_diagnostic_ebnf_rule_markdown_link_matches_an_imported_anchor_or_omits_link() {
        let site = jbotci_cll::embedded_cll_site().expect("embedded CLL loads");
        let mut checked = 0usize;
        for mapping in jbotci_diagnostics::diagnostic_ebnf_rule_mappings() {
            checked += 1;
            let segment = DiagnosticTextSegment::new(mapping.role, mapping.text.to_owned());
            let markdown = render_diagnostic_text_segments_markdown(std::slice::from_ref(&segment));
            let mut label_position = GithubLinePosition::AFTER_TEXT;
            let expected_label =
                render_diagnostic_segment_role(mapping.role, mapping.text, &mut label_position);
            let mut plain_position = GithubLinePosition::DOCUMENT_START;
            let expected_plain =
                render_diagnostic_segment_role(mapping.role, mapping.text, &mut plain_position);
            if markdown == expected_plain {
                continue;
            }
            let prefix = format!("[{expected_label}](https://jbotci.app/cukta/section/");
            let target = markdown
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(')'))
                .unwrap_or_else(|| {
                    panic!(
                        "unexpected Markdown link for {:?} ({}): {markdown}",
                        mapping.text, mapping.rule_name
                    )
                });
            let (section_id, anchor_id) = target.split_once('#').unwrap_or_else(|| {
                panic!("link missing anchor for {}: {target}", mapping.rule_name)
            });
            let section = jbotci_cll::cll_lookup_section(site, section_id).unwrap_or_else(|| {
                panic!(
                    "section {section_id:?} not found in imported book for rule {:?}",
                    mapping.rule_name
                )
            });
            let anchor_matches = section
                .blocks
                .iter()
                .filter_map(|block| match block {
                    jbotci_cll::CllBlock::Ebnf { entries, .. } => Some(entries),
                    _ => None,
                })
                .flatten()
                .filter(|entry| entry.anchor_id == anchor_id)
                .count();
            assert_eq!(
                anchor_matches, 1,
                "section {section_id:?} must contain exactly one anchor {anchor_id:?} for rule {:?}",
                mapping.rule_name
            );
        }
        assert!(
            checked > 0,
            "diagnostic EBNF rule mappings must be non-empty"
        );

        let missing_segment = DiagnosticTextSegment::from_data(bityzba::data!(
            struct jbotci_diagnostics::DiagnosticTextSegment {
                role: DiagnosticTextRole::Construct,
                text: "missing rule".to_owned(),
                link: Some(bityzba::new!(jbotci_diagnostics::DiagnosticTextLink::EbnfRule {
                    rule_name: "not-a-book-rule".to_owned(),
                })),
            }
        ));
        assert_eq!(
            render_diagnostic_text_segments_markdown(&[missing_segment]),
            "*missing rule*"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_segments_render_every_role_and_preserve_links() {
        let segments = [
            DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "klama".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, " / ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Selmaho, "KOhA".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, " / ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::WordCategory, "BRIVLA".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, " / ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, "expected".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, " / ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Construct, "sumti".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ":".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, " plain".to_owned()),
        ];

        assert_eq!(
            render_diagnostic_text_segments_markdown(&segments),
            "[`klama`](https://jbotci.app/vlacku/klama) / [**KOhA**](https://jbotci.app/cukta/section/section-index#KOhA) / [**BRIVLA**](https://jbotci.app/cukta/section/section-morphology-brivla) / *expected* / [*sumti*](https://jbotci.app/cukta/section/ebnf-sumti#ebnf-rule-sumti): plain",
        );
    }

    /// Diagnostic text goes through the escaper that cukta and gentufa share:
    /// a list marker that starts the run, `&`, `~` and `(` are literal, and
    /// styled text keeps its markers outside the escaped text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_segments_use_the_shared_escaper() {
        let segments = [
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "1. a & ~b~ (".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, "<c>".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, ")".to_owned()),
        ];
        assert_eq!(
            render_diagnostic_text_segments_markdown(&segments),
            "1\\. a \\& \\~b\\~ \\(*\\<c\\>*\\)",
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
        let markdown = render_vlacku_card_markdown(card);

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
        let markdown = render_vlacku_card_markdown(card);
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
        let markdown = render_vlacku_card_markdown(card);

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
        let markdown = render_vlacku_card_markdown(card);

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
