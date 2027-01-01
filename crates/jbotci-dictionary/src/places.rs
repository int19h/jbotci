//! Definition place maps: the jbovlaste `$x_{1}$`-style variable blocks in
//! dictionary definition and notes text, resolved to one-based dictionary
//! places.
//!
//! This module is the rendering-independent core shared by every surface that
//! presents definition text: it parses the variable blocks of one definition
//! into a [`DefinitionPlaceMap`] and segments definition/notes lines into
//! typed [`DefinitionPlaceSegment`] runs (prose text, resolved place, or an
//! unmapped variable). Glyph styling and final text rendering live in
//! `jbotci-output`, which is implemented on top of these segments.
//!
//! Display and numbering are separate. A `$...$` block is shown as a place
//! marker only when the whole block is a chain of one or more aliases
//! (`$x_1$`, `$x_1=b_1$`, `$x_1 = $`), optionally ending in an open equals sign
//! whose trailing text is preserved. Any other block — a formula such as
//! `$x_1 + x_2$` or a malformed block such as `$j=1=s_1$` — is kept whole as
//! literal [`DefinitionPlaceSegment::Text`] and is never scanned as prose.
//!
//! A kept-whole block still counts for numbering. It contributes the first
//! complete variable in it, unless the index of that variable is zero or
//! overflows. It also reserves every explicit positive `x_N` index that it
//! contains, but it supplies no secondary aliases. A whole-marker block
//! contributes all of its IDs. The first variable of a block leads its
//! displayed place; a later block led by the same ID reuses that place.
//!
//! The two line kinds follow different alias rules, matching jbovlaste
//! conventions: an exact group of distinct names resolves to its assigned place
//! in both lines. Otherwise, definition lines use leading IDs, while notes
//! resolve every ID unless it belongs to more than one place. Unmapped variables are preserved
//! verbatim in definition lines but surface as
//! [`DefinitionPlaceSegment::UnmappedVariable`] in notes lines so callers can
//! decide how to present them.

use bityzba::{data, invariant, new, requires};

#[requires(true)]
#[ensures(true)]
fn same_place_names(left: &[PlaceId], right: &[PlaceId]) -> bool {
    left.iter().all(|id| right.contains(id)) && right.iter().all(|id| left.contains(id))
}

#[invariant(!letter.is_empty())]
#[invariant(*index > 0, "dictionary place indices are one-based")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlaceId {
    letter: String,
    index: usize,
}

#[invariant(!ids.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct DefinitionPlaceBlock {
    ids: Vec<PlaceId>,
}

#[invariant(!ids.is_empty() && *place > 0)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct AssignedPlaceGroup {
    ids: Vec<PlaceId>,
    place: usize,
}

impl AssignedPlaceGroup {
    #[requires(true)]
    #[ensures(true)]
    fn has_names(&self, ids: &[PlaceId]) -> bool {
        same_place_names(&self.ids, ids)
    }
}

#[invariant(::One(place) => *place > 0)]
#[invariant(::Several => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum AliasPlace {
    One(usize),
    Several,
}

#[invariant(id.letter != "x")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlaceAlias {
    id: PlaceId,
    place: AliasPlace,
}

/// Place assignments and aliases established by all variable blocks in one definition.
#[invariant(!groups.is_empty() || aliases.is_empty(), "aliases require a definition group")]
#[expensive_invariant(
    aliases.iter().enumerate().all(|(index, mapping)| {
        aliases[..index]
            .iter()
            .all(|earlier| earlier.id != mapping.id)
    }),
    "definition place aliases must be unique"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionPlaceMap {
    // Notes use every ID in every definition block unless it is ambiguous.
    aliases: Vec<PlaceAlias>,
    groups: Vec<AssignedPlaceGroup>,
}

impl DefinitionPlaceMap {
    /// Build the single place map shared by every definition and notes line in an entry.
    #[requires(true)]
    #[ensures(true)]
    pub fn from_definition(definition: &str) -> Self {
        let normalized = normalize_place_block_separators(definition);
        let (blocks, reserved_indices) = collect_definition_place_blocks(&normalized);
        build_definition_place_map(&blocks, &reserved_indices)
    }

    #[requires(true)]
    #[ensures(id.letter == "x" -> ret == Some(id.index))]
    fn place_for(&self, id: &PlaceId) -> Option<usize> {
        if id.letter == "x" {
            return Some(id.index);
        }
        self.aliases
            .iter()
            .find(|mapping| mapping.id == *id)
            .and_then(|mapping| match mapping.place.as_data() {
                data!(AliasPlace::One(place)) => Some(*place),
                data!(AliasPlace::Several) => None,
            })
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|place| place > 0))]
    fn definition_place_for(&self, id: &PlaceId) -> Option<usize> {
        if id.letter == "x" {
            return Some(id.index);
        }
        self.groups
            .iter()
            .find(|group| group.ids.first() == Some(id))
            .map(|group| group.place)
    }
}

/// One typed segment of a definition or notes line.
///
/// Segments never carry rendered glyphs: `Place` is the one-based dictionary
/// place the `$...$` variable block or `x<N>` subscript marker resolved to,
/// and `UnmappedVariable` is a notes-line variable that the entry's
/// definition blocks never mapped, preserved so each consumer can render it
/// in its own style. Adjacent `Place` segments are deliberately not merged:
/// `$x_1$$x_1$` is two markers in the source and must stay distinguishable
/// from a single one. Adjacent `Text` runs are merged.
#[invariant(::Text(text) => !text.is_empty())]
#[invariant(::Place(place) => *place > 0, "dictionary place indices are one-based")]
#[invariant(::UnmappedVariable { letter, index } => !letter.is_empty() && *index > 0)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefinitionPlaceSegment {
    /// Verbatim prose (with `$=$` block-separator typos normalized to `=`).
    Text(String),
    /// A variable block or subscript marker resolved to a one-based place.
    Place(usize),
    /// A notes-line variable the definition's blocks never mapped.
    UnmappedVariable { letter: String, index: usize },
}

/// Split one definition line into typed segments using its entry's prebuilt place map.
///
/// Unmapped variables in definition lines stay verbatim `$...$` text: a
/// definition block that does not lead with a mapped ID establishes nothing.
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn definition_place_segments_for_definition_line(
    input: &str,
    place_map: &DefinitionPlaceMap,
) -> Vec<DefinitionPlaceSegment> {
    definition_place_segments_for_line(input, place_map, DefinitionPlaceLineKind::Definition)
}

/// Split one notes line into typed segments without deriving any new place
/// assignments from it. Variables the definition never mapped surface as
/// [`DefinitionPlaceSegment::UnmappedVariable`].
#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
pub fn definition_place_segments_for_notes_line(
    input: &str,
    place_map: &DefinitionPlaceMap,
) -> Vec<DefinitionPlaceSegment> {
    definition_place_segments_for_line(input, place_map, DefinitionPlaceLineKind::Notes)
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DefinitionPlaceLineKind {
    Definition,
    Notes,
}

#[requires(true)]
#[ensures(input.is_empty() -> ret.is_empty())]
fn definition_place_segments_for_line(
    input: &str,
    place_map: &DefinitionPlaceMap,
    line_kind: DefinitionPlaceLineKind,
) -> Vec<DefinitionPlaceSegment> {
    let normalized = normalize_place_block_separators(input);
    let mut output = Vec::new();
    let mut remaining = normalized.as_str();
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('$') else {
            append_text_segments(&mut output, remaining);
            break;
        };
        append_text_segments(&mut output, &remaining[..open_index]);
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('$') else {
            append_text_segments(&mut output, &remaining[open_index..]);
            break;
        };
        let block_text = &after_open[..close_index];
        let marker = classify_marker(block_text).and_then(|(ids, suffix)| {
            // An exact group takes precedence; otherwise the leading ID applies.
            let first_id = ids
                .first()
                .expect("a classified marker holds at least one atom");
            let exact = if matches!(line_kind, DefinitionPlaceLineKind::Definition)
                || ids.iter().any(|id| id != first_id)
            {
                place_map
                    .groups
                    .iter()
                    .find(|group| group.has_names(&ids))
                    .map(|group| group.place)
            } else {
                None
            };
            let segment = match line_kind {
                DefinitionPlaceLineKind::Definition => {
                    // An unmapped definition variable has no marker. Its block
                    // stays verbatim below.
                    let place = exact.or_else(|| place_map.definition_place_for(first_id))?;
                    new!(DefinitionPlaceSegment::Place(place))
                }
                DefinitionPlaceLineKind::Notes => {
                    match exact.or_else(|| place_map.place_for(first_id)) {
                        Some(place) => new!(DefinitionPlaceSegment::Place(place)),
                        None => {
                            let data = first_id.clone().into_data();
                            new!(DefinitionPlaceSegment::UnmappedVariable {
                                letter: data.letter,
                                index: data.index,
                            })
                        }
                    }
                }
            };
            Some((segment, suffix))
        });
        match marker {
            Some((segment, suffix)) => {
                push_segment(&mut output, segment);
                // The marker replaces only the atoms, so an open final equals
                // sign follows it as text.
                push_text_segment(&mut output, suffix.to_owned());
            }
            // The whole block is literal text, and its body is never prose. It
            // already contains any final equals sign.
            None => push_text_segment(&mut output, format!("${block_text}$")),
        }
        remaining = &after_open[close_index + 1..];
    }
    output
}

/// Split plain prose at `x<N>` subscript markers, which are an alternative
/// jbovlaste spelling of `$x_{N}$` and resolve to the same one-based place.
#[requires(true)]
#[ensures(input.is_empty() -> output.len() == old(output.len()))]
fn append_text_segments(output: &mut Vec<DefinitionPlaceSegment>, input: &str) {
    let mut text = String::new();
    let mut remaining = input;
    while !remaining.is_empty() {
        if let Some(after_x) = remaining.strip_prefix('x') {
            let (subscripts, rest) = span_subscript_digits(after_x);
            if subscripts.is_empty() {
                text.push('x');
                remaining = after_x;
                continue;
            }
            if let Some(place_index) = decode_subscript_digits(subscripts) {
                push_text_segment(output, std::mem::take(&mut text));
                push_segment(output, new!(DefinitionPlaceSegment::Place(place_index)));
            } else {
                text.push('x');
                text.push_str(subscripts);
            }
            remaining = rest;
            continue;
        }
        let mut chars = remaining.chars();
        if let Some(character) = chars.next() {
            text.push(character);
        }
        remaining = chars.as_str();
    }
    push_text_segment(output, text);
}

/// Append one text run, merging with a trailing [`DefinitionPlaceSegment::Text`].
#[requires(true)]
#[ensures(output.len() >= old(output.len()))]
fn push_text_segment(output: &mut Vec<DefinitionPlaceSegment>, text: String) {
    if text.is_empty() {
        return;
    }
    if matches!(
        output.last().map(DefinitionPlaceSegment::as_data),
        Some(data!(DefinitionPlaceSegment::Text(_)))
    ) {
        let last = output
            .pop()
            .expect("a trailing text segment was observed immediately before pop");
        let data!(DefinitionPlaceSegment::Text(mut merged_text)) = last.into_data() else {
            unreachable!("the trailing segment was observed to be text");
        };
        merged_text.push_str(&text);
        output.push(new!(DefinitionPlaceSegment::Text(merged_text)));
        return;
    }
    push_segment(output, new!(DefinitionPlaceSegment::Text(text)));
}

#[requires(true)]
#[ensures(output.len() == old(output.len()) + 1)]
fn push_segment(output: &mut Vec<DefinitionPlaceSegment>, segment: DefinitionPlaceSegment) {
    output.push(segment);
}

#[requires(true)]
#[ensures(true)]
fn span_subscript_digits(input: &str) -> (&str, &str) {
    let end = input
        .char_indices()
        .find_map(|(index, character)| (!is_subscript_digit(character)).then_some(index))
        .unwrap_or(input.len());
    input.split_at(end)
}

#[requires(true)]
#[ensures(ret.is_none_or(|value| value > 0))]
fn decode_subscript_digits(input: &str) -> Option<usize> {
    if input.is_empty() {
        return None;
    }
    let mut value = 0usize;
    for character in input.chars() {
        let digit = subscript_digit_value(character)?;
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    // A zero subscript is not a one-based place; keep it as prose like overflow.
    if value == 0 {
        return None;
    }
    Some(value)
}

#[requires(true)]
#[ensures(true)]
fn subscript_digit_value(character: char) -> Option<usize> {
    match character {
        '₀' => Some(0),
        '₁' => Some(1),
        '₂' => Some(2),
        '₃' => Some(3),
        '₄' => Some(4),
        '₅' => Some(5),
        '₆' => Some(6),
        '₇' => Some(7),
        '₈' => Some(8),
        '₉' => Some(9),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_subscript_digit(character: char) -> bool {
    matches!(
        character,
        '₀' | '₁' | '₂' | '₃' | '₄' | '₅' | '₆' | '₇' | '₈' | '₉'
    )
}

#[requires(true)]
#[ensures(true)]
fn normalize_place_block_separators(input: &str) -> String {
    input.replace("$=$", "=")
}

#[requires(true)]
#[ensures(input.is_empty() -> ret.0.is_empty() && ret.1.is_empty())]
#[expensive_ensures(ret.1.iter().all(|index| *index > 0))]
fn collect_definition_place_blocks(input: &str) -> (Vec<DefinitionPlaceBlock>, Vec<usize>) {
    let mut blocks = Vec::new();
    let mut reserved_indices = Vec::new();
    let mut remaining = input;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('$') else {
            break;
        };
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('$') else {
            break;
        };
        let body = &after_open[..close_index];
        if let Some((ids, _suffix)) = classify_marker(body) {
            blocks.push(new!(DefinitionPlaceBlock { ids }));
        } else {
            // A kept-whole block reserves every explicit positive x_N index and
            // counts only its first complete variable, if any. It supplies no
            // secondary aliases.
            for index in collect_x_reservations(body) {
                if !reserved_indices.contains(&index) {
                    reserved_indices.push(index);
                }
            }
            if let Some(first_id) = find_first_place_id(body) {
                blocks.push(new!(DefinitionPlaceBlock {
                    ids: vec![first_id],
                }));
            }
        }
        remaining = &after_open[close_index + 1..];
    }
    (blocks, reserved_indices)
}

#[requires(true)]
#[ensures(ret.iter().all(|index| *index > 0))]
#[expensive_ensures(ret.iter().enumerate().all(|(index, value)| {
    ret[..index].iter().all(|earlier| earlier != value)
}))]
fn collect_x_reservations(body: &str) -> Vec<usize> {
    let mut reserved = Vec::new();
    let mut remaining = body;
    while !remaining.is_empty() {
        let (letters, after_letters) = span_ascii_letters(remaining);
        if letters.is_empty() {
            let mut chars = remaining.chars();
            chars.next();
            remaining = chars.as_str();
            continue;
        }
        // Only a whole ASCII letter run of exactly `x` supplies a reservation:
        // neither `ax_2` nor `\max_2` supplies `x_2`.
        if letters == "x"
            && let Some((digits, _rest)) = read_index_digits(after_letters)
            && let Some(index) = parse_positive_index(digits)
            && !reserved.contains(&index)
        {
            reserved.push(index);
        }
        remaining = after_letters;
    }
    reserved
}

#[requires(true)]
#[ensures(true)]
fn build_definition_place_map(
    blocks: &[DefinitionPlaceBlock],
    reserved_indices: &[usize],
) -> DefinitionPlaceMap {
    let blocks: Vec<_> = blocks
        .iter()
        .enumerate()
        .filter(|(index, block)| {
            !blocks[..*index]
                .iter()
                .any(|earlier| same_place_names(&earlier.ids, &block.ids))
        })
        .map(|(_, block)| block)
        .collect();
    let mut used_places = reserved_indices.to_vec();
    for block in &blocks {
        let first_id = block
            .ids
            .first()
            .expect("definition place blocks are non-empty by invariant");
        if first_id.letter == "x" && !used_places.contains(&first_id.index) {
            used_places.push(first_id.index);
        }
    }

    let mut aliases: Vec<PlaceAlias> = Vec::new();
    let mut groups: Vec<AssignedPlaceGroup> = Vec::new();
    let mut next_place = 1usize;
    for block in blocks {
        let first_id = block
            .ids
            .first()
            .expect("definition place blocks are non-empty by invariant");
        let existing_place = groups
            .iter()
            .find(|group| group.ids.first() == Some(first_id))
            .map(|group| group.place);
        let block_place = if let Some(existing_place) = existing_place {
            existing_place
        } else if first_id.letter == "x" {
            first_id.index
        } else {
            while used_places.contains(&next_place) {
                next_place = next_place
                    .checked_add(1)
                    .expect("the number of definition place blocks cannot exhaust usize");
            }
            let place = next_place;
            used_places.push(place);
            next_place = next_place
                .checked_add(1)
                .expect("the number of definition place blocks cannot exhaust usize");
            place
        };

        groups.push(new!(AssignedPlaceGroup {
            ids: block.ids.clone(),
            place: block_place
        }));

        for id in &block.ids {
            if id.letter == "x" {
                continue;
            }
            if let Some(index) = aliases.iter().position(|alias| alias.id == *id) {
                if matches!(aliases[index].place.as_data(), data!(AliasPlace::One(place)) if *place != block_place)
                {
                    let alias = aliases.remove(index);
                    aliases.insert(
                        index,
                        alias.with_data(data! { place: new!(AliasPlace::Several) }),
                    );
                }
            } else {
                aliases.push(new!(PlaceAlias {
                    id: id.clone(),
                    place: new!(AliasPlace::One(block_place))
                }));
            }
        }
    }
    new!(DefinitionPlaceMap { aliases, groups })
}

/// Find the first complete place ID anywhere in a kept-whole block, for
/// numbering only. Display never uses this ID.
///
/// The scan moves forward over maximal `is_var_letter` runs. It skips a run
/// without complete index syntax. If the first complete index is zero or
/// overflows, the block has no leader, and the scan stops.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|id| id.index > 0))]
fn find_first_place_id(input: &str) -> Option<PlaceId> {
    let mut remaining = input;
    while !remaining.is_empty() {
        let (letters, after_letters) = span_var_letters(remaining);
        if letters.is_empty() {
            let mut chars = remaining.chars();
            chars.next();
            remaining = chars.as_str();
            continue;
        }
        match read_index_digits(after_letters) {
            None => remaining = after_letters,
            Some((digits, _rest)) => {
                let index = parse_positive_index(digits)?;
                return Some(new!(PlaceId {
                    letter: letters.to_owned(),
                    index,
                }));
            }
        }
    }
    None
}

/// Decode a complete ASCII digit run from [`read_index_digits`] to a positive
/// `usize`. Zero and overflow both yield `None` so every path agrees.
#[requires(true)]
#[ensures(ret.is_none_or(|index| index > 0))]
fn parse_positive_index(digits: &str) -> Option<usize> {
    let index = digits.parse::<usize>().ok()?;
    (index > 0).then_some(index)
}

/// Classify a normalized `$...$` body as a whole place marker.
///
/// The grammar is `ws atom (ws "=" ws atom)* (ws "=")? ws`, where an atom is an
/// id or a braced `{ ws id ws }` and an id is `letter+ "_" (digits | "{" digits
/// "}")`. The whole body must match; any residue rejects the block. On success
/// the IDs are returned in source order together with a borrowed suffix: the
/// text after the last atom when a final equals sign follows it, otherwise
/// empty. A forward cursor is used, never a recursive retry at each letter.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(ids, suffix)| !ids.is_empty() && body.ends_with(suffix)))]
#[expensive_ensures(ret.as_ref().is_none_or(|(_, suffix)| {
    suffix.is_empty()
        || (suffix.chars().filter(|character| *character == '=').count() == 1
            && suffix
                .chars()
                .all(|character| character == '=' || character.is_whitespace()))
}))]
fn classify_marker(body: &str) -> Option<(Vec<PlaceId>, &str)> {
    let rest = skip_whitespace(body);
    let (first_id, after_first) = parse_atom(rest)?;
    let mut ids = vec![first_id];
    let mut after_last_atom = after_first;
    loop {
        let rest = skip_whitespace(after_last_atom);
        let Some(rest) = rest.strip_prefix('=') else {
            break;
        };
        let rest = skip_whitespace(rest);
        let Some((id, after_atom)) = parse_atom(rest) else {
            break;
        };
        ids.push(id);
        after_last_atom = after_atom;
    }
    let rest = skip_whitespace(after_last_atom);
    if let Some(after_equals) = rest.strip_prefix('=') {
        // An open final equals sign keeps everything after the last atom.
        if !skip_whitespace(after_equals).is_empty() {
            return None;
        }
        Some((ids, after_last_atom))
    } else {
        if !rest.is_empty() {
            return None;
        }
        Some((ids, ""))
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(_, rest)| rest.len() < input.len()))]
fn parse_atom(input: &str) -> Option<(PlaceId, &str)> {
    if let Some(after_open) = input.strip_prefix('{') {
        let rest = skip_whitespace(after_open);
        let (id, after_id) = parse_id(rest)?;
        let rest = skip_whitespace(after_id);
        let after_close = rest.strip_prefix('}')?;
        Some((id, after_close))
    } else {
        parse_id(input)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(id, rest)| id.index > 0 && rest.len() < input.len()))]
fn parse_id(input: &str) -> Option<(PlaceId, &str)> {
    let (letters, rest) = span_var_letters(input);
    if letters.is_empty() {
        return None;
    }
    let (digits, after_index) = read_index_digits(rest)?;
    let index = parse_positive_index(digits)?;
    Some((
        new!(PlaceId {
            letter: letters.to_owned(),
            index,
        }),
        after_index,
    ))
}

/// The shared subscript syntax reader: read `"_" (digits | "{" digits "}")` and
/// return the digit run with the unconsumed remainder.
///
/// `None` means that the index syntax is not complete: the underscore, the
/// digits or a brace is missing. The digits are not converted here, because the
/// first-ID search must tell a malformed start, which it skips, from a zero or
/// an overflow, which stops it. [`parse_positive_index`] converts the digits.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(digits, rest)| {
    !digits.is_empty()
        && digits.chars().all(|character| character.is_ascii_digit())
        && rest.len() < input.len()
}))]
fn read_index_digits(input: &str) -> Option<(&str, &str)> {
    let rest = input.strip_prefix('_')?;
    if let Some(after_open) = rest.strip_prefix('{') {
        let (digits, after_digits) = span_ascii_digits(after_open);
        if digits.is_empty() {
            return None;
        }
        let after_close = after_digits.strip_prefix('}')?;
        Some((digits, after_close))
    } else {
        let (digits, after_digits) = span_ascii_digits(rest);
        if digits.is_empty() {
            return None;
        }
        Some((digits, after_digits))
    }
}

#[requires(true)]
#[ensures(input.ends_with(ret) && ret.len() <= input.len())]
#[ensures(ret.is_empty() || !ret.starts_with(char::is_whitespace))]
fn skip_whitespace(input: &str) -> &str {
    let end = input
        .char_indices()
        .find_map(|(index, character)| (!character.is_whitespace()).then_some(index))
        .unwrap_or(input.len());
    &input[end..]
}

#[requires(true)]
#[ensures(ret.0.chars().all(is_var_letter))]
fn span_var_letters(input: &str) -> (&str, &str) {
    let end = input
        .char_indices()
        .find_map(|(index, character)| (!is_var_letter(character)).then_some(index))
        .unwrap_or(input.len());
    input.split_at(end)
}

#[requires(true)]
#[ensures(ret.0.chars().all(|character| character.is_ascii_alphabetic()))]
fn span_ascii_letters(input: &str) -> (&str, &str) {
    let end = input
        .char_indices()
        .find_map(|(index, character)| (!character.is_ascii_alphabetic()).then_some(index))
        .unwrap_or(input.len());
    input.split_at(end)
}

#[requires(true)]
#[ensures(true)]
fn span_ascii_digits(input: &str) -> (&str, &str) {
    let end = input
        .char_indices()
        .find_map(|(index, character)| (!character.is_ascii_digit()).then_some(index))
        .unwrap_or(input.len());
    input.split_at(end)
}

#[requires(true)]
#[ensures(true)]
fn is_var_letter(character: char) -> bool {
    matches!(
        character,
        'a' | 'b'
            | 'c'
            | 'd'
            | 'e'
            | 'f'
            | 'g'
            | 'i'
            | 'j'
            | 'k'
            | 'l'
            | 'm'
            | 'n'
            | 'o'
            | 'p'
            | 'r'
            | 's'
            | 't'
            | 'u'
            | 'v'
            | 'x'
            | 'z'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn restatement_keeps_complete_notes_unchanged() {
        let cases = [
            (
                "$x_1=p_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $p_1=x_1$ $x_3=p_3=k_2$ $x_2=p_2=k_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $x_1=p_1$",
                "$p_1=x_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $p_1=x_1$ $x_3=p_3=k_2$ $x_2=p_2=k_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $x_1=p_1$",
                "$p_3=k_2$ may not necessarily be caused by $p_1=x_1$. $p_1=x_1$ is simply employing a justification for $p_3=k_2$. This word refers to the employment of a justification, rather than necessarily proving or refuting causality. The justification $p_2=k_1$ used by $p_1=x_1$ may not necessarily reflect $p_1$'s true belief; $p_1$ employs it regardless of sincerity.",
            ),
            (
                "$d_1=c_1=x_1$ $c_2=x_2$ $n_3=x_3$",
                "$d_1=c_1=x_1$ $c_2=x_2$ $n_3=x_3$ $x_2=c_2$",
                "Usage rules are exactly analogous to those of \"{cabycte}\". This is the diurnal period which ranges from morning/sunrise until dusk/sunset for the calendrical or circadian rhythm (or similar) full day which the speaker, via $x_2$ and $x_3$, considers to be 'today'.",
            ),
            (
                "$g_1=x_2$ $j_1=j_2=x_1$",
                "$g_1=x_2$ $j_1=j_2=x_1$ $x_2=g_1$",
                "See also {gasnu}, {janli}, {xance}.",
            ),
            (
                "$b_1=c_2$ $b_2$ $b_3$ $c_2$ $c_3$",
                "$b_1=c_2$ $b_2$ $b_3$ $c_2=b_1$ $c_2$ $c_3$",
                "The object is $c_2$.",
            ),
        ];
        for (original, edited, notes) in cases {
            let before = DefinitionPlaceMap::from_definition(original);
            let after = DefinitionPlaceMap::from_definition(edited);
            assert_eq!(
                definition_place_segments_for_notes_line(notes, &before),
                definition_place_segments_for_notes_line(notes, &after),
                "{edited}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn restated_groups_do_not_assign_twice() {
        let cases = [
            (
                "$p_1=x_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $p_1=x_1$ $x_3=p_3=k_2$ $x_2=p_2=k_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $x_1=p_1$",
                "$x_1$ $p_1$",
                vec![1, 2, 3, 1, 3, 2, 2, 3, 1],
                vec![
                    new!(DefinitionPlaceSegment::Place(1)),
                    new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                    new!(DefinitionPlaceSegment::Place(1)),
                ],
            ),
            (
                "$d_1=c_1=x_1$ $c_2=x_2$ $n_3=x_3$ $x_2=c_2$",
                "$x_2$ $x_3$",
                vec![1, 2, 3, 2],
                vec![
                    new!(DefinitionPlaceSegment::Place(2)),
                    new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                    new!(DefinitionPlaceSegment::Place(3)),
                ],
            ),
            (
                "$g_1=x_2$ $j_1=j_2=x_1$ $x_2=g_1$",
                "See also {gasnu}, {janli}, {xance}.",
                vec![1, 2, 1],
                vec![new!(DefinitionPlaceSegment::Text(
                    "See also {gasnu}, {janli}, {xance}.".to_owned()
                ))],
            ),
            (
                "$b_1=c_2$ $b_2$ $b_3$ $c_2=b_1$ $c_2$ $c_3$",
                "The object is $c_2$.",
                vec![1, 2, 3, 1, 4, 5],
                vec![
                    new!(DefinitionPlaceSegment::Text("The object is ".to_owned())),
                    new!(DefinitionPlaceSegment::UnmappedVariable {
                        letter: "c".to_owned(),
                        index: 2
                    }),
                    new!(DefinitionPlaceSegment::Text(".".to_owned())),
                ],
            ),
        ];
        for (definition, notes, expected_places, expected_notes) in cases {
            let map = DefinitionPlaceMap::from_definition(definition);
            let places = definition_place_segments_for_definition_line(definition, &map)
                .into_iter()
                .filter_map(|segment| match segment.into_data() {
                    data!(DefinitionPlaceSegment::Place(place)) => Some(place),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(places, expected_places, "{definition}");
            assert_eq!(
                definition_place_segments_for_notes_line(notes, &map),
                expected_notes,
                "{definition}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notes_match_complete_groups_before_individual_names() {
        for (definition, notes, expected) in [
            (
                "$g_1=x_2$ $j_1=j_2=x_1$",
                "$x_2=g_1$ $j_1=j_2=x_1$ $g_1=x_2$ $x_1=j_2=j_1$ $x_2$",
                vec![1, 2, 1, 2, 2],
            ),
            (
                "$t_1=p_1=x_1$ $p_2=t_1=x_2$ $p_3=t_1=x_3$",
                "$t_1=p_2=x_2$ $t_1=p_3=x_3$",
                vec![2, 3],
            ),
        ] {
            let map = DefinitionPlaceMap::from_definition(definition);
            let places: Vec<_> = definition_place_segments_for_notes_line(notes, &map)
                .into_iter()
                .filter_map(|segment| match segment.into_data() {
                    data!(DefinitionPlaceSegment::Place(place)) => Some(place),
                    _ => None,
                })
                .collect();
            assert_eq!(places, expected);
        }
        let map = DefinitionPlaceMap::from_definition("$t_1=p_1=x_1$ $p_2=t_1=x_2$ $p_3=t_1=x_3$");
        assert!(matches!(
            definition_place_segments_for_notes_line("$t_1$", &map)[0].as_data(),
            data!(DefinitionPlaceSegment::UnmappedVariable { .. })
        ));
        for (definition, notes) in [
            ("$b_1=c_2$ $c_2$", "$c_2$"),
            ("$b_1=xa_1$ $xa_1$", "$xa_1$"),
        ] {
            let map = DefinitionPlaceMap::from_definition(definition);
            assert!(matches!(
                definition_place_segments_for_notes_line(notes, &map)[0].as_data(),
                data!(DefinitionPlaceSegment::UnmappedVariable { .. })
            ));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn equal_groups_keep_their_place() {
        let map = DefinitionPlaceMap::from_definition("$x_1=p_1$ $p_1=x_1$ $x_2=t_1$ $x_3=t_1$");
        assert_eq!(
            definition_place_segments_for_definition_line("$p_1=x_1$", &map),
            vec![new!(DefinitionPlaceSegment::Place(1))]
        );
        let map = DefinitionPlaceMap::from_definition("$g_1=x_2$ $x_2=g_1$");
        assert_eq!(
            definition_place_segments_for_definition_line("$g_1=x_2$ $x_2=g_1$", &map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1))
            ]
        );
        let map = DefinitionPlaceMap::from_definition("$a_1$ $b_1=c_1$ $a_1$ $c_1=b_1$");
        assert_eq!(
            definition_place_segments_for_definition_line("$c_1=b_1$", &map),
            vec![new!(DefinitionPlaceSegment::Place(2))]
        );
        let map = DefinitionPlaceMap::from_definition("$a_1$ $b_1=a_1$ $a_1=b_1$");
        assert_eq!(
            definition_place_segments_for_definition_line("$a_1=b_1$", &map),
            vec![new!(DefinitionPlaceSegment::Place(2))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_examples_keep_their_places() {
        let pliki =
            DefinitionPlaceMap::from_definition("$x_1=p_1$ $x_2=p_2=k_1$ $x_3=p_3=k_2$ $p_1=x_1$");
        assert_eq!(
            definition_place_segments_for_definition_line("$p_1=x_1$", &pliki),
            vec![new!(DefinitionPlaceSegment::Place(1))]
        );
        let tcana = DefinitionPlaceMap::from_definition(
            "$x_1=p_1$ $x_2=p_2=t_1$ $x_3=p_3=t_1$ $x_4=p_4$ $x_5=t_2$",
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$t_1$", &tcana),
            vec![new!(DefinitionPlaceSegment::UnmappedVariable {
                letter: "t".to_owned(),
                index: 1
            })]
        );
        let xan = DefinitionPlaceMap::from_definition("$g_1=x_2$ $j_1=j_2=x_1$");
        assert_eq!(
            definition_place_segments_for_definition_line("$g_1=x_2$ $j_1=j_2=x_1$", &xan),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2))
            ]
        );
        let mies =
            DefinitionPlaceMap::from_definition("$x_1=m_1=c_1$ $x_2=c_2$ $x_3=m_2=c_3$ $x_4=c_4$");
        assert_eq!(
            definition_place_segments_for_notes_line("$m_3$", &mies),
            vec![new!(DefinitionPlaceSegment::UnmappedVariable {
                letter: "m".to_owned(),
                index: 3
            })]
        );
        let ter = DefinitionPlaceMap::from_definition("$p_3$ $p_2$ $p_1$ $p_4$");
        assert_eq!(
            definition_place_segments_for_definition_line("$p_3$", &ter),
            vec![new!(DefinitionPlaceSegment::Place(1))]
        );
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
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(
                    " makes an image of ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(
                    " (object/concept) with result ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(3)),
                new!(DefinitionPlaceSegment::Text(
                    " (picture) in medium ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(4)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fills_baldakyxahi_blocks_around_reserved_pin() {
        let definition = "$xa_1$ is a great sword for use against $xa_2$ by $x_3$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(
                    " is a great sword for use against ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" by ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn maps_bircidni_blocks_and_all_aliases() {
        let definition = "$c_1=b_1$ is an elbow of body $x_2=c_3=b_2$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(
                    " is an elbow of body ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$b_2$", &place_map),
            vec![new!(DefinitionPlaceSegment::Place(2))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn resolves_bavlamdei_style_chained_aliases_to_the_leading_place() {
        let definition = "$d_1=b_1=l_1$ is today of $b_2$ at location $l_3$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" is today of ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" at location ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$l_1$", &place_map),
            vec![new!(DefinitionPlaceSegment::Place(1))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn resolves_plain_braced_x_marker_and_preserves_surrounding_prose() {
        let definition = "$x_1$ sees $x_{2}$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" sees ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notes_leave_unmapped_variables_unindexed() {
        let definition = "$x_1$ is a porch attached to building $x_2$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_notes_line("$x_2$ = $bartu_2$.", &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" = ".to_owned())),
                new!(DefinitionPlaceSegment::UnmappedVariable {
                    letter: "bartu".to_owned(),
                    index: 2,
                }),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line(
                "deleting $b_3$ must retain its source place",
                &place_map,
            ),
            vec![
                new!(DefinitionPlaceSegment::Text("deleting ".to_owned())),
                new!(DefinitionPlaceSegment::UnmappedVariable {
                    letter: "b".to_owned(),
                    index: 3,
                }),
                new!(DefinitionPlaceSegment::Text(
                    " must retain its source place".to_owned()
                )),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shares_one_place_map_across_definition_lines() {
        let definition = "$a_1$ first.\n$c_1$ third.\n$x_2=b_1$ pinned second.";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        let places = definition
            .lines()
            .map(|line| {
                definition_place_segments_for_definition_line(line, &place_map)
                    .into_iter()
                    .filter_map(|segment| match segment.into_data() {
                        data!(DefinitionPlaceSegment::Place(place)) => Some(place),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        assert_eq!(places, vec![vec![1], vec![3], vec![2]]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_first_id_does_not_consume_another_place() {
        let definition = "$d_1=c_1$ is today; $d_1=c_1$ is the day of $c_2$, standard $d_3$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" is today; ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" is the day of ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(", standard ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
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

        let definition_places =
            definition_place_segments_for_definition_line(definition, &place_map)
                .into_iter()
                .filter_map(|segment| match segment.into_data() {
                    data!(DefinitionPlaceSegment::Place(place)) => Some(place),
                    _ => None,
                })
                .collect::<Vec<_>>();
        assert_eq!(definition_places, vec![1, 2, 3, 4, 5]);
        assert_eq!(
            definition_place_segments_for_notes_line("$c_2$", &place_map),
            vec![new!(DefinitionPlaceSegment::UnmappedVariable {
                letter: "c".to_owned(),
                index: 2
            })]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn preserves_malformed_blocks_and_normalizes_dollar_equals_typos() {
        let definition = "$bad$ $x_0$ $x_1$=$p_2$";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("$bad$ $x_0$ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1)),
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
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" sees ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" and ".to_owned())),
                new!(DefinitionPlaceSegment::Place(12)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn keeps_adjacent_identical_place_markers_unmerged() {
        let definition = "$x_1$$x_1$ again.";
        let place_map = DefinitionPlaceMap::from_definition(definition);

        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" again.".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn keeps_a_whole_formula_block_as_text() {
        let definition = r"$\frac{(x_1 - x_2)}{x_3}$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![new!(DefinitionPlaceSegment::Text(
                r"$\frac{(x_1 - x_2)}{x_3}$".to_owned()
            ))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn keeps_multiplication_formulas_byte_for_byte() {
        for definition in [
            r"$x_1 = x_2 \times {x_3}^{x_4}$",
            r"$x_1 = x_2 \times 10^{x_3}$",
        ] {
            let place_map = DefinitionPlaceMap::from_definition(definition);
            assert_eq!(
                definition_place_segments_for_definition_line(definition, &place_map),
                vec![new!(DefinitionPlaceSegment::Text(definition.to_owned()))],
                "{definition}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reciprocal_formula_reserves_its_explicit_index() {
        let definition = "$a_1$ $(1/x_{2})$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" $(1/x_{2})$ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_block_supplies_no_secondary_alias() {
        let definition = "$a_1$ $x_3 = b_2 + x_{1}$ $c_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(
                    " $x_3 = b_2 + x_{1}$ ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(4)),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$b_2$", &place_map),
            vec![new!(DefinitionPlaceSegment::UnmappedVariable {
                letter: "b".to_owned(),
                index: 2,
            })]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn hidden_leader_and_explicit_index_both_count() {
        let definition = "$a_1$ $ax_1 + x_0 + x_2$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(
                    " $ax_1 + x_0 + x_2$ ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(4)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_index_ends_the_first_id_search() {
        let definition = "$x_0 + a_1$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("$x_0 + a_1$ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn malformed_block_keeps_its_number_in_the_map() {
        let definition = "$c_1=d=1$ $d_2$ $d_3$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("$c_1=d=1$ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$c_1$", &place_map),
            vec![new!(DefinitionPlaceSegment::Place(1))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn skipped_typo_block_does_not_shift_later_markers() {
        let definition = "Computer $j=1=s_1$ is connected to computer $j_2=s_1$ via medium $j_3$.";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text(
                    "Computer $j=1=s_1$ is connected to computer ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" via medium ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
                new!(DefinitionPlaceSegment::Text(".".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_rejected_leader_consumes_one_number() {
        let definition = "$a_1 + a_2$ $(a_1)$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text(
                    "$a_1 + a_2$ $(a_1)$ ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(2)),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$a_2$", &place_map),
            vec![new!(DefinitionPlaceSegment::UnmappedVariable {
                letter: "a".to_owned(),
                index: 2,
            })]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn open_final_equals_suffix_is_preserved() {
        let definition = "$x_1 = $ka$_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" = ka$_1$".to_owned())),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$x_1 =$ A", &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" = A".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notes_keep_comparison_and_unmapped_final_equals() {
        let definition = "$b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![new!(DefinitionPlaceSegment::Place(1))]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$ x_1 > 0 $ $b_1$ $z_3=$", &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("$ x_1 > 0 $ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::UnmappedVariable {
                    letter: "z".to_owned(),
                    index: 3,
                }),
                new!(DefinitionPlaceSegment::Text("=".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notes_formula_with_empty_map_stays_whole() {
        let place_map = DefinitionPlaceMap::from_definition("");
        assert_eq!(
            definition_place_segments_for_notes_line("$1/|x_2|$", &place_map),
            vec![new!(DefinitionPlaceSegment::Text("$1/|x_2|$".to_owned()))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prose_subscripts_zero_and_unmatched_tail() {
        let definition = "x1 x_1 x₀ x₁ x₁₂ $x_0$ $x_{2$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("x1 x_1 x₀ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(12)),
                new!(DefinitionPlaceSegment::Text(" $x_0$ $x_{2$".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn subtraction_formula_and_unmatched_dollar_tail() {
        let definition = "$x_1 = x_2 - x_3$ $x_1=x_2$ $x_3";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text(
                    "$x_1 = x_2 - x_3$ ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" $x_3".to_owned())),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn secondary_x_resolves_without_reserving() {
        let definition = "$b_1=x_2$ $c_1$ $d_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$b_1$ $x_2$", &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn first_alias_and_later_leader_keep_distinct_places() {
        let definition = "$ b_1 = xa_{1}=g_1 $ ${x_3}$ $xa_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Place(1)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(3)),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
            ]
        );
        assert_eq!(
            definition_place_segments_for_notes_line("$xa_1$ $g_1$", &place_map),
            vec![
                new!(DefinitionPlaceSegment::UnmappedVariable {
                    letter: "xa".to_owned(),
                    index: 1
                }),
                new!(DefinitionPlaceSegment::Text(" ".to_owned())),
                new!(DefinitionPlaceSegment::Place(1)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unmapped_definition_marker_stays_verbatim_with_suffix() {
        let definition = "Costs $5.\n$b_1 =$ buyer.";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        let line_two = "$b_1 =$ buyer.";
        assert_eq!(
            definition_place_segments_for_definition_line(line_two, &place_map),
            vec![new!(DefinitionPlaceSegment::Text(
                "$b_1 =$ buyer.".to_owned()
            ))]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn malformed_braced_start_skips_to_next_leader() {
        let definition = "$a_{bad} + c_2$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("$a_{bad} + c_2$ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn overflow_index_stops_the_leader_search() {
        let definition = "$a_{18446744073709551616} + c_2$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text(
                    "$a_{18446744073709551616} + c_2$ ".to_owned()
                )),
                new!(DefinitionPlaceSegment::Place(1)),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_index_stops_leader_but_reservation_counts() {
        let definition = "$a_0 + x_1$ $b_1$";
        let place_map = DefinitionPlaceMap::from_definition(definition);
        assert_eq!(
            definition_place_segments_for_definition_line(definition, &place_map),
            vec![
                new!(DefinitionPlaceSegment::Text("$a_0 + x_1$ ".to_owned())),
                new!(DefinitionPlaceSegment::Place(2)),
            ]
        );
    }
}
