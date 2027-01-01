//! Glyph rendering of definition and notes lines with indexed places.
//!
//! The rendering-independent core — jbovlaste variable-block parsing, place
//! assignment, and line segmentation — lives in
//! [`jbotci_dictionary::places`]; this module maps the typed
//! [`DefinitionPlaceSegment`] runs onto glyph-styled text spans. The public
//! signatures and rendered bytes are unchanged from when the core lived here.

use bityzba::{data, invariant, new, requires};
use jbotci_dictionary::places::{
    DefinitionPlaceSegment, DefinitionPlaceSegmentData,
    definition_place_segments_for_definition_line, definition_place_segments_for_notes_line,
};

pub use jbotci_dictionary::places::DefinitionPlaceMap;

use crate::GlyphStyle;

/// Presentation of numbered places in dictionary cards and reference trees.
#[invariant(true)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PlaceNotation {
    #[default]
    Display,
    Model,
}

#[invariant(!text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedPlaceSpan {
    pub text: String,
    pub place: Option<usize>,
}

/// Render one definition line using its entry's prebuilt place map.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn format_definition_line_with_indexed_places(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
) -> String {
    indexed_place_spans_for_definition_line(input, place_map, glyphs)
        .into_iter()
        .map(|span| span.into_data().text)
        .collect()
}

/// Render a definition using an explicit place notation.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn format_definition_line_with_place_notation(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
    notation: PlaceNotation,
) -> String {
    indexed_place_spans_for_segments(
        &definition_place_segments_for_definition_line(input, place_map),
        glyphs,
        notation,
    )
    .into_iter()
    .map(|span| span.into_data().text)
    .collect()
}

/// Render one notes line without deriving any new place assignments from it.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn format_notes_line_with_indexed_places(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
) -> String {
    indexed_place_spans_for_notes_line(input, place_map, glyphs)
        .into_iter()
        .map(|span| span.into_data().text)
        .collect()
}

/// Render notes using an explicit place notation and the definition's map.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn format_notes_line_with_place_notation(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
    notation: PlaceNotation,
) -> String {
    indexed_place_spans_for_segments(
        &definition_place_segments_for_notes_line(input, place_map),
        glyphs,
        notation,
    )
    .into_iter()
    .map(|span| span.into_data().text)
    .collect()
}

/// Split a definition line into plain and indexed-place spans.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn indexed_place_spans_for_definition_line(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
) -> Vec<IndexedPlaceSpan> {
    indexed_place_spans_for_segments(
        &definition_place_segments_for_definition_line(input, place_map),
        glyphs,
        PlaceNotation::Display,
    )
}

/// Split a notes line, leaving unmapped variables in plain spans with no place metadata.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn indexed_place_spans_for_notes_line(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
) -> Vec<IndexedPlaceSpan> {
    indexed_place_spans_for_segments(
        &definition_place_segments_for_notes_line(input, place_map),
        glyphs,
        PlaceNotation::Display,
    )
}

#[requires(true)]
#[ensures(segments.is_empty() -> ret.is_empty())]
fn indexed_place_spans_for_segments(
    segments: &[DefinitionPlaceSegment],
    glyphs: GlyphStyle,
    notation: PlaceNotation,
) -> Vec<IndexedPlaceSpan> {
    let mut output = Vec::new();
    for segment in segments {
        match segment.as_data() {
            data!(DefinitionPlaceSegment::Text(text)) => {
                push_indexed_place_span(&mut output, text.clone(), None);
            }
            data!(DefinitionPlaceSegment::Place(place)) => {
                push_indexed_place_span(
                    &mut output,
                    match notation {
                        PlaceNotation::Display => {
                            format!("{}{place}{}", glyphs.slot_open(), glyphs.slot_close())
                        }
                        PlaceNotation::Model => format!("x{place}"),
                    },
                    Some(*place),
                );
            }
            data!(DefinitionPlaceSegment::UnmappedVariable { letter, index }) => {
                push_indexed_place_span(
                    &mut output,
                    format_unmapped_place_id(letter, *index, glyphs),
                    None,
                );
            }
        }
    }
    output
}

#[requires(!letter.is_empty())]
#[requires(index > 0)]
#[ensures(ret.starts_with(letter))]
fn format_unmapped_place_id(letter: &str, index: usize, glyphs: GlyphStyle) -> String {
    match glyphs {
        GlyphStyle::Unicode => format!("{letter}{}", subscript_number(index)),
        GlyphStyle::Ascii => format!("{letter}_{index}"),
    }
}

#[requires(true)]
#[ensures(output.len() >= old(output.len()))]
fn push_indexed_place_span(output: &mut Vec<IndexedPlaceSpan>, text: String, place: Option<usize>) {
    if text.is_empty() {
        return;
    }
    if output.last().is_some_and(|last| last.place == place) {
        let last = output
            .pop()
            .expect("a matching last span was observed immediately before pop");
        let mut merged_text = last.into_data().text;
        merged_text.push_str(&text);
        output.push(new!(IndexedPlaceSpan {
            text: merged_text,
            place,
        }));
        return;
    }
    output.push(new!(IndexedPlaceSpan { text, place }));
}

#[requires(true)]
#[ensures(value == 0 || !ret.is_empty())]
fn subscript_number(value: usize) -> String {
    value.to_string().chars().map(subscript_digit).collect()
}

#[requires(character.is_ascii_digit())]
#[ensures(true)]
fn subscript_digit(character: char) -> char {
    match character {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        _ => unreachable!("requires ASCII digit"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn model_places_preserve_literals_and_mapped_order() {
        let definition = "$x_{12}$ sees ⟨2⟩ and $x_1 + x_2$";
        let map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            format_definition_line_with_place_notation(
                definition,
                &map,
                GlyphStyle::Unicode,
                PlaceNotation::Model
            ),
            "x12 sees ⟨2⟩ and $x_1 + x_2$"
        );
        let definition = "$p_3$ makes an image of $p_2$ (object/concept) with result $p_1$ (picture) in medium $p_4$.";
        let map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            format_definition_line_with_place_notation(
                definition,
                &map,
                GlyphStyle::Unicode,
                PlaceNotation::Model
            ),
            "x1 makes an image of x2 (object/concept) with result x3 (picture) in medium x4."
        );
        let scope = crate::budget::TextScope::new(
            crate::budget::ByteLimit::new(4096).expect("positive limit"),
        );
        assert_eq!(
            format_definition_line_with_place_notation_in_scope(
                definition,
                &map,
                GlyphStyle::Unicode,
                PlaceNotation::Model,
                &scope,
            ),
            "x1 makes an image of x2 (object/concept) with result x3 (picture) in medium x4."
        );
        assert_eq!(
            format_notes_line_with_place_notation_in_scope(
                "$p_3$ and $p_4$; $z_8$",
                &map,
                GlyphStyle::Unicode,
                PlaceNotation::Model,
                &scope,
            ),
            "x1 and x4; z₈"
        );
        let aliases = "$c_1=b_1$ is an elbow of body $x_2=c_3=b_2$.";
        let alias_map = DefinitionPlaceMap::from_definition(aliases);
        assert_eq!(
            format_definition_line_with_place_notation(
                aliases,
                &alias_map,
                GlyphStyle::Unicode,
                PlaceNotation::Model,
            ),
            "x1 is an elbow of body x2."
        );
        assert_eq!(
            format_notes_line_with_place_notation(
                "$b_2$ $b_2$ $z_3$",
                &alias_map,
                GlyphStyle::Unicode,
                PlaceNotation::Model,
            ),
            "x2 x2 z₃"
        );
        scope.finish(String::new()).expect("within limit");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn preserves_terxra_appearance_order() {
        let definition = concat!(
            "$p_3$ makes an image of $p_2$ (object/concept) with result $p_1$ ",
            "(picture) in medium $p_4$."
        );
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            concat!(
                "⟨1⟩ makes an image of ⟨2⟩ (object/concept) with result ⟨3⟩ ",
                "(picture) in medium ⟨4⟩."
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fills_baldakyxahi_blocks_around_reserved_pin() {
        let definition = "$xa_1$ is a great sword for use against $xa_2$ by $x_3$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            "⟨1⟩ is a great sword for use against ⟨2⟩ by ⟨3⟩."
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn maps_bircidni_blocks_and_all_aliases() {
        let definition = "$c_1=b_1$ is an elbow of body $x_2=c_3=b_2$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            "⟨1⟩ is an elbow of body ⟨2⟩."
        );
        assert_eq!(
            format_notes_line_with_indexed_places("$b_2$", &place_map, GlyphStyle::Unicode),
            "⟨2⟩"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notes_leave_unmapped_variables_unindexed() {
        let definition = "$x_1$ is a porch attached to building $x_2$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            indexed_place_spans_for_notes_line(
                "$x_2$ = $bartu_2$.",
                &place_map,
                GlyphStyle::Unicode,
            ),
            vec![
                new!(IndexedPlaceSpan {
                    text: "⟨2⟩".to_owned(),
                    place: Some(2),
                }),
                new!(IndexedPlaceSpan {
                    text: " = bartu₂.".to_owned(),
                    place: None,
                }),
            ]
        );
        assert_eq!(
            format_notes_line_with_indexed_places(
                "deleting $b_3$ must retain its source place",
                &place_map,
                GlyphStyle::Unicode,
            ),
            "deleting b₃ must retain its source place"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shares_one_place_map_across_definition_lines() {
        let definition = "$a_1$ first.\n$c_1$ third.\n$x_2=b_1$ pinned second.";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        let rendered = definition
            .lines()
            .map(|line| {
                format_definition_line_with_indexed_places(line, &place_map, GlyphStyle::Unicode)
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert_eq!(rendered, "⟨1⟩ first.\n⟨3⟩ third.\n⟨2⟩ pinned second.");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn formats_mapped_and_unmapped_places_as_ascii() {
        let definition = "$x_{12}$ and $p_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Ascii),
            "<12> and <1>"
        );
        assert_eq!(
            format_notes_line_with_indexed_places(
                "$p_1$ / $x_7$ / $bartu_2$",
                &place_map,
                GlyphStyle::Ascii,
            ),
            "<1> / <7> / bartu_2"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_first_id_does_not_consume_another_place() {
        let definition = "$d_1=c_1$ is today; $d_1=c_1$ is the day of $c_2$, standard $d_3$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            "⟨1⟩ is today; ⟨1⟩ is the day of ⟨2⟩, standard ⟨3⟩."
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn definition_blocks_and_note_aliases_use_their_distinct_places() {
        let definition = concat!(
            "$b_1=c_2$ is a wind from direction $b_2$ with speed $b_3$, ",
            "shoving $c_2$ at locus $c_3$."
        );
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            concat!(
                "⟨1⟩ is a wind from direction ⟨2⟩ with speed ⟨3⟩, ",
                "shoving ⟨4⟩ at locus ⟨5⟩."
            )
        );
        assert_eq!(
            format_notes_line_with_indexed_places("$c_2$", &place_map, GlyphStyle::Unicode),
            "⟨1⟩"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn preserves_malformed_blocks_and_normalizes_dollar_equals_typos() {
        let definition = "$bad$ $x_0$ $x_1$=$p_2$";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            "$bad$ $x_0$ ⟨1⟩"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exposes_indexed_place_spans_for_repeated_places() {
        let definition = "$x_1$ sees $x_2$; $x_1$ again.";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        let spans =
            indexed_place_spans_for_definition_line(definition, &place_map, GlyphStyle::Unicode);

        assert_eq!(
            spans,
            vec![
                new!(IndexedPlaceSpan {
                    text: "⟨1⟩".to_owned(),
                    place: Some(1),
                }),
                new!(IndexedPlaceSpan {
                    text: " sees ".to_owned(),
                    place: None,
                }),
                new!(IndexedPlaceSpan {
                    text: "⟨2⟩".to_owned(),
                    place: Some(2),
                }),
                new!(IndexedPlaceSpan {
                    text: "; ".to_owned(),
                    place: None,
                }),
                new!(IndexedPlaceSpan {
                    text: "⟨1⟩".to_owned(),
                    place: Some(1),
                }),
                new!(IndexedPlaceSpan {
                    text: " again.".to_owned(),
                    place: None,
                }),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn resolves_x_subscript_markers_in_plain_prose() {
        let definition = "$x_1$ sees x₂ and x₁₂.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode),
            "⟨1⟩ sees ⟨2⟩ and ⟨12⟩."
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn formula_spans_carry_no_place_metadata() {
        for definition in [
            r"$\frac{(x_1 - x_2)}{x_3}$",
            r"$x_1 = x_2 \times {x_3}^{x_4}$",
            r"$x_1 = x_2 \times 10^{x_3}$",
            "$x_1 + x_2$",
        ] {
            let place_map = DefinitionPlaceMap::from_definition(definition);
            let spans = indexed_place_spans_for_definition_line(
                definition,
                &place_map,
                GlyphStyle::Unicode,
            );
            assert_eq!(
                spans,
                vec![new!(IndexedPlaceSpan {
                    text: definition.to_owned(),
                    place: None,
                })],
                "{definition}"
            );
            assert_eq!(
                format_definition_line_with_indexed_places(
                    definition,
                    &place_map,
                    GlyphStyle::Unicode
                ),
                definition
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_whole_formulas_and_kept_numbering() {
        let cases = [
            ("$a_1$ $(1/x_{2})$ $b_1$", "⟨1⟩ $(1/x_{2})$ ⟨3⟩"),
            (
                "$a_1$ $x_3 = b_2 + x_{1}$ $c_1$",
                "⟨2⟩ $x_3 = b_2 + x_{1}$ ⟨4⟩",
            ),
            (
                "$a_1$ $ax_1 + x_0 + x_2$ $b_1$",
                "⟨1⟩ $ax_1 + x_0 + x_2$ ⟨4⟩",
            ),
            ("$x_0 + a_1$ $b_1$", "$x_0 + a_1$ ⟨1⟩"),
            ("$c_1=d=1$ $d_2$ $d_3$", "$c_1=d=1$ ⟨2⟩ ⟨3⟩"),
            (
                "Computer $j=1=s_1$ is connected to computer $j_2=s_1$ via medium $j_3$.",
                "Computer $j=1=s_1$ is connected to computer ⟨2⟩ via medium ⟨3⟩.",
            ),
            ("$a_1 + a_2$ $(a_1)$ $b_1$", "$a_1 + a_2$ $(a_1)$ ⟨2⟩"),
            ("$x_1 = $ka$_1$", "⟨1⟩ = ka$_1$"),
            ("$b_1$", "⟨1⟩"),
            (
                "x1 x_1 x₀ x₁ x₁₂ $x_0$ $x_{2$",
                "x1 x_1 x₀ ⟨1⟩ ⟨12⟩ $x_0$ $x_{2$",
            ),
            (
                "$x_1 = x_2 - x_3$ $x_1=x_2$ $x_3",
                "$x_1 = x_2 - x_3$ ⟨1⟩ $x_3",
            ),
            ("$b_1=x_2$ $c_1$ $d_1$", "⟨1⟩ ⟨2⟩ ⟨3⟩"),
            ("$ b_1 = xa_{1}=g_1 $ ${x_3}$ $xa_1$", "⟨1⟩ ⟨3⟩ ⟨2⟩"),
        ];
        for (definition, expected) in cases {
            let place_map = DefinitionPlaceMap::from_definition(definition);
            assert_eq!(
                format_definition_line_with_indexed_places(
                    definition,
                    &place_map,
                    GlyphStyle::Unicode
                ),
                expected,
                "{definition}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_notes_formulas_aliases_and_suffixes() {
        let cases = [
            ("$a_1$ $x_3 = b_2 + x_{1}$ $c_1$", "$b_2$", "b₂"),
            ("$c_1=d=1$ $d_2$ $d_3$", "$c_1$", "⟨1⟩"),
            ("$a_1 + a_2$ $(a_1)$ $b_1$", "$a_2$", "a₂"),
            ("$x_1 = $ka$_1$", "$x_1 =$ A", "⟨1⟩ = A"),
            ("$b_1$", "$ x_1 > 0 $ $b_1$ $z_3=$", "$ x_1 > 0 $ ⟨1⟩ z₃="),
            ("", "$1/|x_2|$", "$1/|x_2|$"),
            ("$b_1=x_2$ $c_1$ $d_1$", "$b_1$ $x_2$", "⟨1⟩ ⟨2⟩"),
            (
                "$ b_1 = xa_{1}=g_1 $ ${x_3}$ $xa_1$",
                "$xa_1$ $g_1$",
                "⟨1⟩ ⟨1⟩",
            ),
        ];
        for (definition, notes, expected) in cases {
            let place_map = DefinitionPlaceMap::from_definition(definition);
            assert_eq!(
                format_notes_line_with_indexed_places(notes, &place_map, GlyphStyle::Unicode),
                expected,
                "{notes}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ascii_glyphs_render_formulas_and_unmapped_notes() {
        let definition = "$a_1$ $x_3 = b_2 + x_{1}$ $c_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Ascii),
            "<2> $x_3 = b_2 + x_{1}$ <4>"
        );
        assert_eq!(
            format_notes_line_with_indexed_places("$b_2$", &place_map, GlyphStyle::Ascii),
            "b_2"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn in_scope_paths_pass_whole_formulas_through() {
        let scope = crate::budget::TextScope::new(
            crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        );
        let definition = "$a_1$ $(1/x_{2})$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            format_definition_line_with_indexed_places_in_scope(
                definition,
                &place_map,
                GlyphStyle::Unicode,
                &scope,
            ),
            "⟨1⟩ $(1/x_{2})$ ⟨3⟩"
        );
        assert_eq!(
            format_notes_line_with_indexed_places_in_scope(
                "$ x_1 > 0 $ $b_1$ $z_3=$",
                &DefinitionPlaceMap::from_definition("$b_1$"),
                GlyphStyle::Unicode,
                &scope,
            ),
            "$ x_1 > 0 $ ⟨1⟩ z₃="
        );
        scope.finish(String::new()).expect("unrestricted scope");
    }
}

/// Render definition places into a bounded text scope.
#[requires(true)]
#[ensures(ret.len() <= scope.limit().get())]
pub fn format_definition_line_with_indexed_places_in_scope(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
    scope: &crate::budget::TextScope,
) -> String {
    format_definition_line_with_place_notation_in_scope(
        input,
        place_map,
        glyphs,
        PlaceNotation::Display,
        scope,
    )
}

#[requires(true)]
#[ensures(ret.len() <= scope.limit().get())]
pub fn format_definition_line_with_place_notation_in_scope(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
    notation: PlaceNotation,
    scope: &crate::budget::TextScope,
) -> String {
    render_segments_in_scope(
        &definition_place_segments_for_definition_line(input, place_map),
        glyphs,
        notation,
        scope,
    )
}
/// Render notes places into a bounded text scope.
#[requires(true)]
#[ensures(ret.len() <= scope.limit().get())]
pub fn format_notes_line_with_indexed_places_in_scope(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
    scope: &crate::budget::TextScope,
) -> String {
    format_notes_line_with_place_notation_in_scope(
        input,
        place_map,
        glyphs,
        PlaceNotation::Display,
        scope,
    )
}

#[requires(true)]
#[ensures(ret.len() <= scope.limit().get())]
pub fn format_notes_line_with_place_notation_in_scope(
    input: &str,
    place_map: &DefinitionPlaceMap,
    glyphs: GlyphStyle,
    notation: PlaceNotation,
    scope: &crate::budget::TextScope,
) -> String {
    render_segments_in_scope(
        &definition_place_segments_for_notes_line(input, place_map),
        glyphs,
        notation,
        scope,
    )
}
#[requires(true)]
#[ensures(ret.len() <= scope.limit().get())]
fn render_segments_in_scope(
    segments: &[DefinitionPlaceSegment],
    glyphs: GlyphStyle,
    notation: PlaceNotation,
    scope: &crate::budget::TextScope,
) -> String {
    let mut output = scope.buffer();
    for segment in segments {
        if scope.is_exceeded() {
            break;
        }
        match segment.as_data() {
            data!(DefinitionPlaceSegment::Text(text)) => output.push_str(text),
            data!(DefinitionPlaceSegment::Place(place)) => match notation {
                PlaceNotation::Display => output.push_str(&scope.format(format_args!(
                    "{}{place}{}",
                    glyphs.slot_open(),
                    glyphs.slot_close()
                ))),
                PlaceNotation::Model => output.push_str(&scope.format(format_args!("x{place}"))),
            },
            data!(DefinitionPlaceSegment::UnmappedVariable { letter, index }) => match glyphs {
                GlyphStyle::Unicode => output
                    .push_str(&scope.format(format_args!("{letter}{}", subscript_number(*index)))),
                GlyphStyle::Ascii => {
                    output.push_str(&scope.format(format_args!("{letter}_{index}")))
                }
            },
        }
    }
    output.into_piece()
}
