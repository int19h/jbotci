//! Source ranges and word keys shared by the book build and the importer.
use bityzba::{data, invariant, new, requires};
use jbotci_morphology::tree::{TreeWalkable, TreeWalker, Verbatim};
use jbotci_morphology::{
    Cmavo, MorphologyOptions, ValsiUnit, ValsiUnitData, Word, WordLike, WordLikeData,
    analyze_valsi, canonicalize_text, segment_words_for_display_with_options_and_source_id,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// roxmltree does not load a DTD for the named entities in these chapters.
pub(crate) const CLL_XML_ENTITIES: [(&str, &str); 3] = [
    ("&ndash;", "\u{2013}"),
    ("&hellip;", "\u{2026}"),
    ("&InvisibleTimes;", "\u{2062}"),
];

#[requires(true)]
#[ensures(true)]
pub(crate) fn sanitize_xml_entities(xml: &str) -> String {
    let [(entity, replacement), remaining @ ..] = CLL_XML_ENTITIES;
    remaining.into_iter().fold(
        xml.replace(entity, replacement),
        |text, (entity, replacement)| text.replace(entity, replacement),
    )
}

#[invariant(::Fragment => true)]
#[invariant(::Line => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Mode {
    Fragment,
    Line,
}

#[invariant(!text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct WordKey {
    pub text: String,
}

#[invariant(::Source => true)]
#[invariant(::Other(_) => true)]
#[invariant(::Opaque => true)]
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Key {
    #[default]
    Source,
    Other(WordKey),
    Opaque,
}

#[invariant(start <= end && (start != end || matches!(key, Key::Opaque)))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Piece {
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Key::uses_source")]
    pub key: Key,
}

impl Key {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Source))]
    fn uses_source(&self) -> bool {
        matches!(self, Self::Source)
    }
}

impl Piece {
    #[requires(text.get(start..end).is_some() && start < end && !key.is_empty())]
    #[ensures(ret.start == start && ret.end == end)]
    fn word(text: &str, start: usize, end: usize, key: String) -> Self {
        let key = if text[start..end] == key {
            Key::Source
        } else {
            Key::Other(new!(WordKey { text: key }))
        };
        new!(Piece { start, end, key })
    }

    #[requires(start<=end)]
    #[ensures(ret.start==start && ret.end==end)]
    fn opaque(start: usize, end: usize) -> Self {
        new!(Piece {
            start,
            end,
            key: Key::Opaque
        })
    }

    #[requires(text.get(self.start..self.end).is_some())]
    #[ensures(ret.is_none_or(|key| !key.is_empty()))]
    #[allow(dead_code)]
    pub fn spelling<'a>(&'a self, text: &'a str) -> Option<&'a str> {
        match &self.key {
            Key::Source => Some(&text[self.start..self.end]),
            Key::Other(key) => Some(&key.text),
            Key::Opaque => None,
        }
    }
}

#[invariant(pieces.windows(2).all(|pair| pair[0].end<=pair[1].start))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Reading {
    pub pieces: Vec<Piece>,
}

pub(crate) type Table = BTreeMap<Mode, BTreeMap<String, Option<Reading>>>;

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|reading| reading.pieces.iter().all(|piece| text.get(piece.start..piece.end).is_some())))]
#[expensive_ensures(ret.as_ref().is_none_or(|reading| {
    let mut reconstructed=String::new();
    let mut cursor=0;
    for piece in &reading.pieces {
        reconstructed.push_str(&text[cursor..piece.start]);
        reconstructed.push_str(&text[piece.start..piece.end]);
        cursor=piece.end;
    }
    reconstructed.push_str(&text[cursor..]);
    reconstructed==text
}))]
pub(crate) fn read(text: &str, mode: Mode) -> Option<Reading> {
    let mut pieces = Vec::new();
    // A citation may stop at an opener. A single lexical unit needs no
    // quote context. Longer fragments can contain complete quotations.
    let lexical = (mode == Mode::Fragment).then(|| analyze_valsi(text));
    if let Some(unit) = lexical
        .as_ref()
        .and_then(|analysis| analysis.result.word.as_ref())
    {
        push_unit(text, 0, unit, &mut pieces);
        return Some(new!(Reading { pieces }));
    }
    let options = MorphologyOptions::default();
    let display = segment_words_for_display_with_options_and_source_id(text, &options, None);
    match display {
        Ok(display) => {
            display_words(text, &display.words, &mut pieces);
            for noise in &display.noise_words {
                push_word(text, noise, &mut pieces);
            }
            if !display.noise_words.is_empty() {
                pieces.sort_by_key(|piece| piece.start);
            }
            if let Some(end) = &display.faho_terminator
                && end.byte_end < text.len()
            {
                pieces.push(Piece::opaque(end.byte_end, text.len()));
            }
        }
        Err(_) => {
            let analysis = lexical?;
            if analysis.result.error.is_some() {
                return None;
            }
            for unit in &analysis.result.words {
                push_unit(text, 0, unit, &mut pieces);
            }
        }
    }
    Some(new!(Reading { pieces }))
}

#[requires(true)]
#[ensures(pieces.len()==old(pieces.len())+1)]
fn push_unit(text: &str, offset: usize, unit: &ValsiUnit, pieces: &mut Vec<Piece>) {
    let key = match unit.as_data() {
        data!(ValsiUnit::PlainWord(word)) => word.canonical_phonemes(),
        data!(ValsiUnit::Hesitation { phonemes, .. }) => canonicalize_text(phonemes.as_str()),
        data!(ValsiUnit::YLetterWord { word, .. }) => {
            let data!(WordLike::LerfuWord { base, bu }) = word.as_data() else {
                unreachable!()
            };
            let mut key = base.bare_word().expect("Y base").canonical_phonemes();
            key.push_str(&bu.canonical_phonemes());
            key
        }
    };
    pieces.push(Piece::word(
        text,
        offset + unit.span().byte_start,
        offset + unit.span().byte_end,
        key,
    ));
}

#[requires(text.get(word.span().byte_start..word.span().byte_end).is_some())]
#[ensures(pieces.len()==old(pieces.len())+1)]
fn push_word(text: &str, word: &Word, pieces: &mut Vec<Piece>) {
    pieces.push(Piece::word(
        text,
        word.span().byte_start,
        word.span().byte_end,
        word.canonical_phonemes(),
    ));
}

#[requires(true)]
#[ensures(pieces.len()>=old(pieces.len()))]
fn display_words(text: &str, words: &[WordLike], pieces: &mut Vec<Piece>) {
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        // Display retains the two halves of a Y letter. Ask the lexical
        // reader only within this sequence, never across a quotation.
        if let Some(y) = word.bare_word()
            && let Some(bu) = words.peek().and_then(|next| next.bare_word())
            && bu.is_cmavo(Cmavo::Bu)
        {
            let start = y.span().byte_start;
            let analysis = analyze_valsi(&text[start..bu.span().byte_end]);
            if let Some(unit) = &analysis.result.word
                && matches!(unit.as_data(), data!(ValsiUnit::YLetterWord { .. }))
            {
                push_unit(text, start, unit, pieces);
                words.next();
                continue;
            }
        }
        word.walk_with(&mut Projection { text, pieces });
    }
}

#[invariant(true)]
struct Projection<'a> {
    text: &'a str,
    pieces: &'a mut Vec<Piece>,
}

impl<'tree> TreeWalker<'tree> for Projection<'_> {
    #[requires(self.text.get(word.span().byte_start..word.span().byte_end).is_some())]
    #[ensures(self.pieces.len() == old(self.pieces.len())+1)]
    fn walk_word(&mut self, word: &'tree Word) {
        push_word(self.text, word, self.pieces);
    }

    #[requires(self.text.get(body.span.byte_start..body.span.byte_end).is_some())]
    #[ensures(self.pieces.len() == old(self.pieces.len())+1)]
    fn walk_verbatim(&mut self, body: &'tree Verbatim) {
        self.pieces
            .push(Piece::opaque(body.span.byte_start, body.span.byte_end));
    }
}

/// Keep the source spelling until the reader assigns spans. Only layout
/// joins and separators change here.
#[requires(true)]
#[ensures(!ret.contains("--") && !ret.contains('\u{a0}'))]
pub(crate) fn reader_text(source: &str) -> String {
    let mut text = String::new();
    for part in source.split("--") {
        for cell in crate::xml_space::split_plain_space(part) {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(cell);
        }
    }
    text
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn candidates(document: &roxmltree::Document<'_>, mut add: impl FnMut(Mode, String)) {
    let mut line = String::new();
    for node in document.descendants().filter(roxmltree::Node::is_element) {
        let tag = node.tag_name().name();
        let continuous = matches!(tag, "jbo" | "jbophrase");
        if !continuous
            && !matches!(tag, "valsi" | "cmavo" | "gismu" | "cmevla")
            && node.attribute("role") != Some("cited-form")
            && !node
                .parent_element()
                .is_some_and(|p| p.attribute("type") == Some("lojban-word"))
            && node.attribute(("http://www.w3.org/XML/1998/namespace", "lang")) != Some("jbo")
        {
            continue;
        }
        let mut source = String::new();
        for child in node.descendants().filter(roxmltree::Node::is_text) {
            if child
                .ancestors()
                .take_while(|ancestor| *ancestor != node)
                .any(|ancestor| {
                    matches!(
                        ancestor.tag_name().name(),
                        "comment" | "indexterm" | "anchor" | "place"
                    ) || matches!(
                        ancestor.attribute("role"),
                        Some("display-none" | "example-label")
                    )
                })
            {
                source.push(' ');
                continue;
            }
            source.push_str(child.text().unwrap_or_default());
        }
        let text = reader_text(&source);
        if text.is_empty() {
            continue;
        }
        if continuous {
            if !text.contains(' ') {
                add(Mode::Fragment, text.clone());
            }
            if source.contains("--") {
                add(
                    Mode::Line,
                    crate::xml_space::trim_xml_space(&source).to_owned(),
                );
            }
            let continuation = tag == "jbo"
                && node
                    .parent_element()
                    .is_some_and(|p| p.has_tag_name("interlinear-gloss"))
                && text.starts_with('…');
            if !continuation {
                line.clear();
            }
            let remaining = if continuation {
                text.strip_prefix('…').unwrap_or(&text)
            } else {
                &text
            };
            for cell in remaining.split(' ').filter(|cell| !cell.is_empty()) {
                if matches!(cell, "-" | "[-]") {
                    continue;
                }
                if cell == "…" {
                    if !line.is_empty() {
                        add(Mode::Line, std::mem::take(&mut line));
                    }
                    continue;
                }
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(cell);
            }
            if !line.is_empty() {
                add(Mode::Line, line.clone());
            }
        } else {
            if let Some(inner) = text.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                add(Mode::Fragment, inner.to_owned());
            }
            add(Mode::Fragment, text);
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|reading| reading.pieces.iter().all(|piece|text.get(piece.start..piece.end).is_some())))]
#[allow(dead_code)]
pub(crate) fn lookup<'a>(
    table: &'a Table,
    text: &str,
    mode: Mode,
) -> Option<std::borrow::Cow<'a, Reading>> {
    let cached = table.get(&mode).and_then(|entries| entries.get(text));
    #[cfg(test)]
    crate::reading_tests::check_lookup(mode, text, cached);
    match cached {
        Some(reading) => reading.as_ref().map(std::borrow::Cow::Borrowed),
        None => read(text, mode).map(std::borrow::Cow::Owned),
    }
}
