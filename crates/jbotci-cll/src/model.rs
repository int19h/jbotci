use std::collections::BTreeMap;
use std::fmt;
use std::num::{NonZeroU8, NonZeroU16, NonZeroUsize};
use std::str::FromStr;

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::xml_space::{is_all_xml_space, is_xml_space, trim_xml_space};

/// An earlier edition in the vendored book's lineage, named as that edition
/// named itself.
#[invariant(!title.is_empty(), "an ancestor edition is identified by its own title")]
#[invariant(!version.is_empty(), "an ancestor edition is identified by its own version")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CllEditionAncestor {
    pub title: String,
    pub version: String,
}

/// The identity of the reference book jbotci answers from.
///
/// Every field is derived at build time from the vendored sources — the book's
/// own `.env` for `title`, `version`, and `publisher`, `vendor/cll.VENDORED_FROM`
/// for the pin, and `vendor/cll-import-metadata.toml` for `ancestry` — so the
/// reported edition cannot drift from the vendored text. The book is an
/// unofficial community publication; `publisher` is its own statement of that
/// and is reproduced rather than paraphrased.
#[invariant(!title.is_empty(), "the vendored edition states its title")]
#[invariant(!version.is_empty(), "the vendored edition states its version")]
#[invariant(!publisher.is_empty(), "the vendored edition states its publisher line")]
#[invariant(!ancestry.is_empty(), "the vendored edition descends from at least one earlier edition")]
#[invariant(!upstream_url.is_empty(), "the vendored edition records where it was vendored from")]
#[invariant(!release_tag.is_empty(), "the vendored edition records the release it was pinned to")]
#[invariant(!commit.is_empty(), "the vendored edition records the commit it was pinned to")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CllEdition {
    pub title: String,
    pub version: String,
    pub publisher: String,
    /// Oldest first; the vendored edition itself is not repeated here.
    pub ancestry: Vec<CllEditionAncestor>,
    pub upstream_url: String,
    pub release_tag: String,
    pub commit: String,
}

impl CllEdition {
    /// The book's title followed by its edition version in parentheses, naming
    /// the exact edition an answer came from.
    #[requires(true)]
    #[ensures(ret.starts_with(&self.title) && ret.contains(&self.version))]
    pub fn display_title(&self) -> String {
        format!("{} ({})", self.title, self.version)
    }

    /// Each ancestor edition as `<title> <version>`, oldest first, joined by a
    /// rightwards arrow and ending at this edition's own version.
    #[requires(true)]
    #[ensures(ret.ends_with(&self.version))]
    pub fn lineage(&self) -> String {
        let mut lineage = String::new();
        for ancestor in &self.ancestry {
            lineage.push_str(&ancestor.title);
            lineage.push(' ');
            lineage.push_str(&ancestor.version);
            lineage.push_str(" \u{2192} ");
        }
        lineage.push_str(&self.version);
        lineage
    }
}

/// The site's own description of itself. `chapter_count` is unconstrained here
/// because `CllSite` already ties it to the loaded chapters, and an empty site
/// is a legitimate value; the edition's own validity is `CllEdition`'s.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllMetadata {
    pub edition: CllEdition,
    pub chapter_count: usize,
}

/// How the book designates one of its top-level divisions.
///
/// Numbered chapters are designated by a chapter number. Appendices are
/// designated by their title alone: the book neither numbers nor letters them,
/// and its own table of contents runs 1-N and then lists the appendices by
/// title. The appendix variant therefore has no number to carry, which makes an
/// appendix with a chapter number unrepresentable rather than merely
/// discouraged, and `NonZeroU16` keeps a numbered chapter from claiming
/// chapter 0.
#[invariant(::Chapter => true)]
#[invariant(::Appendix => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllDivision {
    Chapter { number: NonZeroU16 },
    Appendix,
}

impl CllDivision {
    /// The chapter number of a numbered chapter; `None` for an appendix.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Chapter { .. }))]
    pub const fn chapter_number(self) -> Option<NonZeroU16> {
        match self {
            Self::Chapter { number } => Some(number),
            Self::Appendix => None,
        }
    }

    /// The number the book gives to this division's `section_index`-th section
    /// (`6.3`), or `None` when the division is an appendix and its sections are
    /// cited by title and stable id instead.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Chapter { .. }))]
    #[ensures(ret.map(CllSectionNumber::chapter) == self.chapter_number())]
    pub fn section_number(self, section_index: NonZeroUsize) -> Option<CllSectionNumber> {
        self.chapter_number()
            .map(|chapter| CllSectionNumber::Section {
                chapter,
                index: section_index,
            })
    }

    /// The number the book prints for a division that has no `<section>`
    /// children of its own - the bare chapter number - or `None` for an
    /// appendix.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Chapter { .. }))]
    #[ensures(ret.map(CllSectionNumber::chapter) == self.chapter_number())]
    pub fn whole_chapter_number(self) -> Option<CllSectionNumber> {
        self.chapter_number()
            .map(|chapter| CllSectionNumber::WholeChapter { chapter })
    }

    /// How a cross-reference to the division as a whole reads. Numbered
    /// chapters cite as `Chapter N`; appendices cite by their own title, which
    /// is the only designation the book gives them.
    #[requires(!title.is_empty())]
    #[ensures(!ret.is_empty())]
    pub fn xref_label(self, title: &str) -> String {
        match self.chapter_number() {
            Some(number) => format!("Chapter {number}"),
            None => title.to_owned(),
        }
    }
}

/// The number the book prints for a section of a numbered chapter.
///
/// The chapter is part of the number rather than a field beside it, so a
/// section number that disagrees with the chapter it belongs to cannot be
/// written down - not through a constructor, and not through serde, which
/// reads and writes these as the strings the book prints (`6.3`, `20`).
#[invariant(::WholeChapter => true)]
#[invariant(::Section => true)]
#[invariant(::Subsection => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CllSectionNumber {
    /// A numbered chapter with no `<section>` children of its own, printed as
    /// the bare chapter number.
    WholeChapter { chapter: NonZeroU16 },
    /// The `index`-th section of a numbered chapter, printed `chapter.index`.
    Section {
        chapter: NonZeroU16,
        index: NonZeroUsize,
    },
    /// The `index`-th subsection of a section, printed
    /// `chapter.section.index`. The book's stylesheet numbers nested sections
    /// with the full path (colojban 1.3.5 nests the PEG word-form grammar's
    /// thirteen parts under section 21.2). Only one level of nesting exists, so
    /// a deeper one is rejected at import rather than numbered by guesswork.
    Subsection {
        chapter: NonZeroU16,
        section: NonZeroUsize,
        index: NonZeroUsize,
    },
}

impl CllSectionNumber {
    /// The chapter this number names. Reading it off the number is what makes
    /// division/number agreement checkable rather than assumed.
    #[requires(true)]
    #[ensures(true)]
    pub const fn chapter(self) -> NonZeroU16 {
        match self {
            Self::WholeChapter { chapter }
            | Self::Section { chapter, .. }
            | Self::Subsection { chapter, .. } => chapter,
        }
    }

    /// The number of this section's `index`-th subsection, or `None` when this
    /// number cannot have subsections: a whole chapter has no sections to nest
    /// under, and the book nests only one level deep.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Section { .. }))]
    #[ensures(ret.is_none_or(|number| number.chapter() == self.chapter()))]
    pub fn subsection(self, index: NonZeroUsize) -> Option<Self> {
        match self {
            Self::Section {
                chapter,
                index: section,
            } => Some(Self::Subsection {
                chapter,
                section,
                index,
            }),
            Self::WholeChapter { .. } | Self::Subsection { .. } => None,
        }
    }
}

impl fmt::Display for CllSectionNumber {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WholeChapter { chapter } => write!(formatter, "{chapter}"),
            Self::Section { chapter, index } => write!(formatter, "{chapter}.{index}"),
            Self::Subsection {
                chapter,
                section,
                index,
            } => write!(formatter, "{chapter}.{section}.{index}"),
        }
    }
}

impl FromStr for CllSectionNumber {
    type Err = CllSectionNumberError;

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|number| number.to_string() == text) || ret.is_err())]
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || CllSectionNumberError::Invalid {
            text: text.to_owned(),
        };
        let parts = text.split('.').collect::<Vec<_>>();
        let number = match parts.as_slice() {
            [chapter] => Self::WholeChapter {
                chapter: chapter.parse().map_err(|_| invalid())?,
            },
            [chapter, index] => Self::Section {
                chapter: chapter.parse().map_err(|_| invalid())?,
                index: index.parse().map_err(|_| invalid())?,
            },
            [chapter, section, index] => Self::Subsection {
                chapter: chapter.parse().map_err(|_| invalid())?,
                section: section.parse().map_err(|_| invalid())?,
                index: index.parse().map_err(|_| invalid())?,
            },
            _ => return Err(invalid()),
        };
        // Rust's integer parsers accept a leading `+` and leading zeroes, so
        // `+6.3`, `06.3` and `6.03` would all parse to the number that prints
        // as `6.3`. A section number is the exact string the book prints, and
        // callers rely on it printing back byte for byte, so a spelling that
        // does not round-trip is not that number.
        if number.to_string() != text {
            return Err(invalid());
        }
        Ok(number)
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[invariant(::Invalid => true)]
pub enum CllSectionNumberError {
    #[error(
        "`{text}` is not a CLL section number; expected a chapter number such as `20`, a chapter and section such as `6.3`, or a subsection such as `21.2.4`, all counted from one"
    )]
    Invalid { text: String },
}

impl Serialize for CllSectionNumber {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CllSectionNumber {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// The heading a division or section shows: `"6.3. Some title"` where the book
/// gives a number, and the bare title where it designates by title alone.
#[requires(!title.is_empty())]
#[ensures(ret.ends_with(title))]
pub fn cll_numbered_title(number: Option<impl fmt::Display>, title: &str) -> String {
    match number {
        Some(number) => format!("{number}. {title}"),
        None => title.to_owned(),
    }
}

#[invariant(metadata.chapter_count == chapters.len(), "metadata chapter count mirrors loaded chapters")]
#[expensive_invariant(
    cll_site_section_references_are_consistent(
        chapters,
        sections_by_id,
        section_order,
        section_ids_by_normalized_reference,
        anchors_by_id,
        index_entries,
    ),
    "section navigation, anchors, and indexes must reference existing section ids"
)]
#[expensive_invariant(
    cll_site_example_references_are_consistent(
        sections_by_id,
        examples_by_id,
        example_ids_by_normalized_reference,
    ),
    "example indexes must be keyed by anchor id and agree with the section they reference"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllSite {
    pub metadata: CllMetadata,
    pub chapters: Vec<CllChapter>,
    pub sections_by_id: BTreeMap<String, CllSection>,
    pub section_order: Vec<String>,
    pub section_ids_by_normalized_reference: BTreeMap<String, String>,
    pub examples_by_id: BTreeMap<String, CllExample>,
    pub example_ids_by_normalized_reference: BTreeMap<String, String>,
    pub anchors_by_id: BTreeMap<String, CllAnchor>,
    pub index_entries: Vec<CllIndexEntry>,
    pub search_chunks: Vec<CllSearchChunk>,
}

#[invariant(!chapter_id.is_empty())]
#[invariant(!chapter_title.is_empty())]
#[expensive_invariant(root_section_ids.iter().all(|section_id| !section_id.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllChapter {
    pub chapter_id: String,
    pub division: CllDivision,
    pub chapter_title: String,
    pub root_section_ids: Vec<String>,
    pub prelude_blocks: Vec<CllBlock>,
}

#[invariant(!section_id.is_empty())]
#[invariant(!chapter_id.is_empty())]
#[invariant(
    number.map(CllSectionNumber::chapter) == division.chapter_number(),
    "a section carries the number the book prints for it, which names the section's own chapter; an appendix section carries no number at all"
)]
#[invariant(!title.is_empty())]
#[invariant(
    !title_inlines.is_empty(),
    "a section heading shows the title as the book marks it up"
)]
#[invariant(parent_section_id.as_ref().is_none_or(|section_id| !section_id.is_empty()))]
#[invariant(
    number.is_none_or(|number| {
        matches!(number, CllSectionNumber::Subsection { .. }) == parent_section_id.is_some()
    }),
    "a numbered section carries a subsection number exactly when it is nested under a parent"
)]
#[invariant(
    parent_section_id.is_none() || child_section_ids.is_empty(),
    "the book nests one level deep, so a subsection has no subsections"
)]
#[invariant(!source_path.is_empty())]
#[expensive_invariant(child_section_ids.iter().all(|section_id| !section_id.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllSection {
    pub section_id: String,
    pub chapter_id: String,
    pub division: CllDivision,
    pub number: Option<CllSectionNumber>,
    /// The plain label of the title, for navigation that is already a link
    /// and for text that cannot carry markup, such as a page title.
    pub title: String,
    /// The title as the book marks it up, without its anchors. The section
    /// heading shows it, so a cited form keeps its role, its language and
    /// its dictionary link.
    pub title_inlines: Vec<CllInline>,
    pub parent_section_id: Option<String>,
    pub child_section_ids: Vec<String>,
    pub blocks: Vec<CllBlock>,
    pub source_path: String,
    pub plain_text: String,
}

#[invariant(!section_id.is_empty())]
#[invariant(!label.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllAnchor {
    pub section_id: String,
    pub label: String,
}

/// One term of an index entry: a primary, secondary or tertiary.
///
/// `inlines` are the term as the book marks it up, so places and Lojban
/// words render properly. `sort_text` is its plain text, which orders the
/// index and which people search for. `language` is the term's own
/// `xml:lang`, when the book gives one.
#[invariant(!is_all_xml_space(sort_text), "a term has visible text")]
#[invariant(!inlines.is_empty(), "a term has content")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllIndexTerm {
    pub inlines: Vec<CllInline>,
    pub language: Option<CllLanguage>,
    pub sort_text: String,
}

/// The terms of one index entry, from its primary down to at most its
/// tertiary.
#[invariant((1..=3).contains(&terms.len()), "an index path has a primary and at most a secondary and a tertiary")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllIndexPath {
    pub terms: Vec<CllIndexTerm>,
}

impl CllIndexPath {
    /// The plain key of the path, `primary; secondary; tertiary`, which
    /// orders the index.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn key(&self) -> String {
        self.terms
            .iter()
            .map(|term| term.sort_text.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// One entry of the book's index.
///
/// A located entry lists the sections that index its path. A `see` entry
/// has no location: it sends the reader to another entry.
#[invariant(
    ::Located { section_ids, .. } => !section_ids.is_empty() && section_ids.iter().all(|section_id| !section_id.is_empty()),
    "a located entry names at least one section, by a non-empty id"
)]
#[invariant(
    ::See { path, target } => path != target,
    "a see entry sends the reader to another entry"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllIndexEntry {
    Located {
        path: CllIndexPath,
        section_ids: Vec<String>,
    },
    See {
        path: CllIndexPath,
        target: CllIndexPath,
    },
}

impl CllIndexEntry {
    /// The path this entry indexes.
    #[requires(true)]
    #[ensures(true)]
    pub fn path(&self) -> &CllIndexPath {
        match self.as_data() {
            data!(CllIndexEntry::Located { path, .. }) | data!(CllIndexEntry::See { path, .. }) => {
                path
            }
        }
    }

    /// The plain key of the entry's path.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn key(&self) -> String {
        self.path().key()
    }

    /// The sections a located entry names; none for a `see` entry.
    #[requires(true)]
    #[ensures(true)]
    pub fn section_ids(&self) -> &[String] {
        match self.as_data() {
            data!(CllIndexEntry::Located { section_ids, .. }) => section_ids,
            data!(CllIndexEntry::See { .. }) => &[],
        }
    }
}

#[invariant(
    section_number.map(CllSectionNumber::chapter) == division.chapter_number(),
    "a reference into a numbered chapter carries that chapter's own section number; appendix references are keyed by section id alone"
)]
#[invariant(!section_id.is_empty())]
#[invariant(example_number.is_some() == example_id.is_some())]
#[invariant(example_number.as_ref().is_none_or(|number| !number.is_empty()))]
#[invariant(example_id.as_ref().is_none_or(|id| !id.is_empty()))]
#[invariant(!source_path.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllReference {
    pub division: CllDivision,
    pub section_number: Option<CllSectionNumber>,
    pub section_id: String,
    pub example_number: Option<String>,
    pub example_id: Option<String>,
    pub source_path: String,
}

#[invariant(reference.example_id.as_ref().is_some_and(|example_id| example_id == anchor_id))]
#[invariant(!label.is_empty())]
#[invariant(!anchor_id.is_empty())]
#[invariant(title.as_ref().is_none_or(|title| !title.is_empty()))]
#[invariant(parse_href.as_ref().is_none_or(|href| !href.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllExample {
    pub reference: CllReference,
    pub label: String,
    pub anchor_id: String,
    pub title: Option<String>,
    pub parse_href: Option<String>,
    pub blocks: Vec<CllBlock>,
    pub lojban: String,
    pub gloss_en: Option<String>,
    pub translation_en: Option<String>,
    pub lines: Vec<CllExampleLine>,
    pub plain_text: String,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CllExampleLineKind {
    #[serde(rename = "jbo")]
    Jbo,
    #[serde(rename = "jbophrase")]
    Jbophrase,
    #[serde(rename = "gloss")]
    Gloss,
    #[serde(rename = "natlang")]
    Natlang,
    #[serde(rename = "text")]
    Text,
}

impl CllExampleLineKind {
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(|kind| !kind.as_str().is_empty()) || ret.is_none())]
    pub fn parse_tag(tag_name: &str) -> Option<Self> {
        match tag_name.as_bytes() {
            b"jbo" => Some(Self::Jbo),
            b"jbophrase" => Some(Self::Jbophrase),
            b"gloss" => Some(Self::Gloss),
            b"natlang" => Some(Self::Natlang),
            b"text" => Some(Self::Text),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jbo => "jbo",
            Self::Jbophrase => "jbophrase",
            Self::Gloss => "gloss",
            Self::Natlang => "natlang",
            Self::Text => "text",
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_lojban(self) -> bool {
        matches!(self, Self::Jbo | Self::Jbophrase)
    }
}

/// One line of an example, as plain text.
///
/// `text` is the line without its `<comment>`, so the text of a Lojban line
/// holds only Lojban. `comment` is the comment's plain text. The line as the
/// book prints it is [`CllExampleLine::display_text`].
#[invariant(!text.is_empty() || comment.is_some())]
#[invariant(comment.as_ref().is_none_or(|comment| !comment.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllExampleLine {
    pub kind: CllExampleLineKind,
    pub text: String,
    pub comment: Option<String>,
}

impl CllExampleLine {
    /// The line as the book prints it: the text, then the comment after one
    /// space.
    #[requires(true)]
    #[ensures(self.comment.is_none() -> ret == self.text.as_str())]
    #[ensures(ret.starts_with(self.text.as_str()))]
    #[ensures(self.comment.as_ref().is_none_or(|comment| ret.ends_with(comment.as_str())))]
    pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
        match &self.comment {
            None => std::borrow::Cow::Borrowed(&self.text),
            Some(comment) if self.text.is_empty() => std::borrow::Cow::Borrowed(comment),
            Some(comment) => std::borrow::Cow::Owned(format!("{} {comment}", self.text)),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn cll_site_section_references_are_consistent(
    chapters: &[CllChapter],
    sections_by_id: &BTreeMap<String, CllSection>,
    section_order: &[String],
    section_ids_by_normalized_reference: &BTreeMap<String, String>,
    anchors_by_id: &BTreeMap<String, CllAnchor>,
    index_entries: &[CllIndexEntry],
) -> bool {
    section_order.len() == sections_by_id.len()
        && section_order.iter().enumerate().all(|(index, section_id)| {
            !section_id.is_empty()
                && sections_by_id.contains_key(section_id)
                && !section_order[..index].contains(section_id)
        })
        && sections_by_id.iter().all(|(section_id, section)| {
            section_id == &section.section_id
                && chapters.iter().any(|chapter| {
                    chapter.chapter_id == section.chapter_id && chapter.division == section.division
                })
                // Parent and child links agree both ways, within one chapter.
                && section.parent_section_id.as_ref().is_none_or(|parent_id| {
                    sections_by_id.get(parent_id).is_some_and(|parent| {
                        parent.chapter_id == section.chapter_id
                            && parent.child_section_ids.contains(section_id)
                    })
                })
                && section.child_section_ids.iter().all(|child_id| {
                    sections_by_id.get(child_id).is_some_and(|child| {
                        child.parent_section_id.as_ref() == Some(section_id)
                    })
                })
        })
        && chapters.iter().all(|chapter| {
            // A chapter's roots are its top-level sections, never subsections.
            chapter.root_section_ids.iter().all(|section_id| {
                sections_by_id
                    .get(section_id)
                    .is_some_and(|section| section.parent_section_id.is_none())
            })
        })
        && section_ids_by_normalized_reference
            .iter()
            .all(|(reference, section_id)| {
                !reference.is_empty() && sections_by_id.contains_key(section_id)
            })
        && anchors_by_id.iter().all(|(anchor_id, anchor)| {
            !anchor_id.is_empty()
                && cll_anchor_resolves_to_section(chapters, sections_by_id, anchor)
        })
        && index_entries.iter().all(|entry| {
            entry
                .section_ids()
                .iter()
                .all(|section_id| sections_by_id.contains_key(section_id))
        })
        // A `see` entry sends the reader to a located entry with its
        // target's primary.
        && index_entries.iter().all(|entry| match entry.as_data() {
            data!(CllIndexEntry::See { target, .. }) => index_entries.iter().any(|other| {
                !other.section_ids().is_empty()
                    && other.path().terms[0].sort_text == target.terms[0].sort_text
            }),
            data!(CllIndexEntry::Located { .. }) => true,
        })
}

#[requires(true)]
#[ensures(true)]
fn cll_anchor_resolves_to_section(
    chapters: &[CllChapter],
    sections_by_id: &BTreeMap<String, CllSection>,
    anchor: &CllAnchor,
) -> bool {
    sections_by_id.contains_key(&anchor.section_id)
        || chapters.iter().any(|chapter| {
            chapter.chapter_id == anchor.section_id
                && chapter
                    .root_section_ids
                    .first()
                    .is_some_and(|section_id| sections_by_id.contains_key(section_id))
        })
}

#[requires(true)]
#[ensures(true)]
fn cll_site_example_references_are_consistent(
    sections_by_id: &BTreeMap<String, CllSection>,
    examples_by_id: &BTreeMap<String, CllExample>,
    example_ids_by_normalized_reference: &BTreeMap<String, String>,
) -> bool {
    examples_by_id.iter().all(|(example_id, example)| {
        example_id == &example.anchor_id
            && example
                .reference
                .example_id
                .as_ref()
                .is_some_and(|reference_id| reference_id == example_id)
            && sections_by_id
                .get(&example.reference.section_id)
                .is_some_and(|section| {
                    section.division == example.reference.division
                        && section.number == example.reference.section_number
                })
    }) && example_ids_by_normalized_reference
        .iter()
        .all(|(reference, example_id)| {
            !reference.is_empty() && examples_by_id.contains_key(example_id)
        })
}

/// The DocBook `role` a paragraph carries in the vendored sources.
///
/// The vendored edition labels every rule it teaches differently from the first
/// edition with a `status-note` paragraph — the edition's headline feature — so
/// that designation is modelled explicitly and renderers set those notes off
/// from ordinary prose instead of string-matching a raw attribute. Every other
/// role is presentational styling that the renderers pass through to CSS
/// unchanged, which is also what keeps a newer vendored edition from needing
/// code changes when it introduces a presentational role we have never seen.
///
/// Every status note states its authority in a `condition` attribute, so a
/// status note always carries the parsed condition.
#[invariant(::StatusNote => true, "the condition type enforces its own constraints")]
#[invariant(
    ::Presentation { name } => trim_xml_space(name) == name.as_str()
        && !name.is_empty()
        && !name.eq_ignore_ascii_case("status-note"),
    "a presentational role is canonical (already trimmed), non-empty, and never shadows the typed status-note designation, including through serde"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllParagraphRole {
    StatusNote {
        condition: super::CllStatusCondition,
    },
    Presentation {
        name: String,
    },
}

impl CllParagraphRole {
    /// Interprets a DocBook `role` attribute value and the element's
    /// `condition` attribute. An attribute that is absent or blank designates
    /// nothing and yields `Ok(None)`. A status note must carry a condition
    /// that parses; anything else is an error that names the problem.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|role| role.is_none() == trim_xml_space(value).is_empty()) || ret.is_err())]
    #[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
    pub fn parse(value: &str, condition: Option<&str>) -> Result<Option<Self>, String> {
        let value = trim_xml_space(value);
        if value.is_empty() {
            return Ok(None);
        }
        if value.eq_ignore_ascii_case("status-note") {
            let condition = condition.ok_or_else(|| "a status note has no condition".to_owned())?;
            return Ok(Some(new!(CllParagraphRole::StatusNote {
                condition: super::CllStatusCondition::parse(condition)?,
            })));
        }
        Ok(Some(new!(CllParagraphRole::Presentation {
            name: value.to_owned()
        })))
    }

    /// Whether this paragraph is one of the edition's rule-status notes.
    #[requires(true)]
    #[ensures(ret == self.status_condition().is_some())]
    pub fn is_status_note(&self) -> bool {
        matches!(self.as_data(), data!(CllParagraphRole::StatusNote { .. }))
    }

    /// The condition of a rule-status note.
    #[requires(true)]
    #[ensures(true)]
    pub fn status_condition(&self) -> Option<&super::CllStatusCondition> {
        match self.as_data() {
            data!(CllParagraphRole::StatusNote { condition }) => Some(condition),
            data!(CllParagraphRole::Presentation { .. }) => None,
        }
    }

    /// The presentational CSS suffix for a role that only carries styling.
    #[requires(true)]
    #[ensures(ret.is_none_or(|name| !name.is_empty()))]
    pub fn presentation_name(&self) -> Option<&str> {
        match self.as_data() {
            data!(CllParagraphRole::Presentation { name }) => Some(name),
            data!(CllParagraphRole::StatusNote { .. }) => None,
        }
    }
}

/// The label renderers put on a rule-status note so a reader can tell one from
/// ordinary prose in transports that carry no styling.
pub const CLL_STATUS_NOTE_LABEL: &str = "Rule status";

/// What separates that label from the note's body in element-tree transports.
/// It is a real text node rather than only a CSS margin, so the DOM text a
/// reader copies out of the web app reads the same as the HTML the CLI and the
/// MCP tool emit.
pub const CLL_STATUS_NOTE_LABEL_SEPARATOR: &str = " ";

/// The classes a rule-status note carries when a section is read. Shared by the
/// HTML renderer and the web reader so the two presentations cannot drift.
pub const CLL_STATUS_NOTE_BLOCK_CLASSES: &str = "cll-para cll-status-note";

/// The classes a rule-status note carries when it is a search hit's preview.
pub const CLL_STATUS_NOTE_PREVIEW_CLASSES: &str = "cll-search-preview cll-status-note";

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllSimpleListOrientation {
    Horizontal,
    Vertical,
}

#[invariant(col_span.is_none_or(|span| span > 0))]
#[invariant(row_span.is_none_or(|span| span > 0))]
#[invariant(parse_href.as_ref().is_none_or(|href| !href.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllTableCell {
    /// The cell's own `xml:lang`, when the book gives one.
    pub language: Option<CllLanguage>,
    pub blocks: Vec<CllBlock>,
    pub col_span: Option<usize>,
    pub row_span: Option<usize>,
    pub parse_href: Option<String>,
    pub parse_group: Option<CllTableParseGroup>,
}

#[invariant(!group_id.is_empty())]
#[invariant(*row_count > 0)]
#[invariant(*row_index < *row_count)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllTableParseGroup {
    pub group_id: String,
    pub row_count: usize,
    pub row_index: usize,
}

#[invariant(!section.is_empty())]
#[invariant(!area.is_empty())]
#[invariant(!group_id.is_empty())]
#[invariant(!is_all_xml_space(text))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CllChrestomathyGroupText {
    pub(crate) section: String,
    pub(crate) area: String,
    pub(crate) group_id: String,
    pub(crate) text: String,
}

#[invariant(!section_id.is_empty())]
#[invariant(!section_title.is_empty())]
#[invariant(!source_path.is_empty())]
#[invariant(!is_all_xml_space(text))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CllChrestomathySectionText {
    pub section_id: String,
    pub section_title: String,
    pub source_path: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub(crate) enum CllTableRowArea {
    Header,
    Body,
}

#[invariant(parse_href.as_ref().is_none_or(|href| !href.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CllChrestomathyParseInfo {
    pub(crate) parse_href: Option<String>,
    pub(crate) parse_group: Option<CllTableParseGroup>,
}

#[invariant(!section.is_empty())]
#[invariant(section.iter().all(|item| !item.id.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct CllChrestomathyMetadata {
    pub(crate) section: Vec<CllChrestomathySectionMetadata>,
}

#[invariant(!chrestomathy_chapter_id.is_empty())]
#[invariant(!ebnf_section_id.is_empty())]
#[invariant(!ebnf_symbols.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct CllImportMetadata {
    pub(crate) chrestomathy_chapter_id: String,
    pub(crate) ebnf_section_id: String,
    pub(crate) ebnf_symbols: BTreeMap<String, String>,
}

#[invariant(!id.is_empty())]
#[invariant(header_groups.iter().all(|group| !group.is_empty() && group.iter().all(|row| *row > 0)))]
#[invariant(body_groups.iter().all(|group| !group.is_empty() && group.iter().all(|row| *row > 0)))]
#[invariant(header_no_parse.iter().all(|row| *row > 0))]
#[invariant(body_no_parse.iter().all(|row| *row > 0))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct CllChrestomathySectionMetadata {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) header_groups: Vec<Vec<usize>>,
    #[serde(default)]
    pub(crate) body_groups: Vec<Vec<usize>>,
    #[serde(default)]
    pub(crate) header_no_parse: Vec<usize>,
    #[serde(default)]
    pub(crate) body_no_parse: Vec<usize>,
}

#[invariant(!term.is_empty() || !blocks.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllVariableEntry {
    pub term: Vec<CllInline>,
    pub blocks: Vec<CllBlock>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CllInterlinearRowKind {
    #[serde(rename = "jbo")]
    Jbo,
    #[serde(rename = "jbophrase")]
    Jbophrase,
    #[serde(rename = "gloss")]
    Gloss,
    #[serde(rename = "mmlmath")]
    Mmlmath,
}

impl CllInterlinearRowKind {
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(|kind| !kind.as_str().is_empty()) || ret.is_none())]
    pub fn parse_tag(tag_name: &str) -> Option<Self> {
        match tag_name.as_bytes() {
            b"jbo" => Some(Self::Jbo),
            b"jbophrase" => Some(Self::Jbophrase),
            b"gloss" => Some(Self::Gloss),
            b"mmlmath" => Some(Self::Mmlmath),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jbo => "jbo",
            Self::Jbophrase => "jbophrase",
            Self::Gloss => "gloss",
            Self::Mmlmath => "mmlmath",
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_lojban(self) -> bool {
        matches!(self, Self::Jbo | Self::Jbophrase)
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_math(self) -> bool {
        matches!(self, Self::Mmlmath)
    }

    /// Whether the row is aligned word by word: `jbo` and `gloss` rows are,
    /// and `jbophrase` and `mmlmath` rows span the whole table.
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Jbo | Self::Gloss))]
    pub const fn is_word_aligned(self) -> bool {
        matches!(self, Self::Jbo | Self::Gloss)
    }
}

/// One row of an interlinear gloss.
///
/// A source line that starts with `…` continues the line before it. The
/// import joins such a line to the row that it continues, the way the
/// book's screen editions do (`scripts/interlinear_reflow.rb`), so a row
/// is always a whole line as the reader sees it.
#[invariant(!cells.is_empty())]
#[invariant(cells.iter().all(|cell| !cell.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllInterlinearRow {
    pub kind: CllInterlinearRowKind,
    pub cells: Vec<Vec<CllInline>>,
}

/// What kind of line an interlinear note is.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CllInterlinearNoteKind {
    /// A translation into a natural language.
    #[serde(rename = "natlang")]
    Natlang,
    /// A comment on the example.
    #[serde(rename = "comment")]
    Comment,
    /// A note paragraph, such as a cross-reference to an equal example.
    #[serde(rename = "para")]
    Para,
}

impl CllInterlinearNoteKind {
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|kind| kind.as_str() == tag_name))]
    pub fn parse_tag(tag_name: &str) -> Option<Self> {
        match tag_name {
            "natlang" => Some(Self::Natlang),
            "comment" => Some(Self::Comment),
            "para" => Some(Self::Para),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Natlang => "natlang",
            Self::Comment => "comment",
            Self::Para => "para",
        }
    }
}

/// One line of an interlinear gloss: a row of the word table, or a note.
#[invariant(::Row { .. } => true)]
#[invariant(::Note { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllInterlinearLine {
    Row { row: CllInterlinearRow },
    Note { note: CllInterlinearNote },
}

impl CllInterlinearLine {
    /// The row, when this line is a row.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Row { .. }))]
    pub fn as_row(&self) -> Option<&CllInterlinearRow> {
        match self {
            Self::Row { row } => Some(row),
            Self::Note { .. } => None,
        }
    }

    /// The note, when this line is a note.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Note { .. }))]
    pub fn as_note(&self) -> Option<&CllInterlinearNote> {
        match self {
            Self::Row { .. } => None,
            Self::Note { note } => Some(note),
        }
    }
}

/// A full-width line of an interlinear gloss that is not part of the
/// word-by-word table.
#[invariant(!inlines.is_empty(), "a note has visible content")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllInterlinearNote {
    pub kind: CllInterlinearNoteKind,
    pub inlines: Vec<CllInline>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CllLojbanizationLineKind {
    #[serde(rename = "jbo")]
    Jbo,
    #[serde(rename = "natlang")]
    Natlang,
}

impl CllLojbanizationLineKind {
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(|kind| !kind.as_str().is_empty()) || ret.is_none())]
    pub fn parse_tag(tag_name: &str) -> Option<Self> {
        match tag_name.as_bytes() {
            b"jbo" => Some(Self::Jbo),
            b"natlang" => Some(Self::Natlang),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jbo => "jbo",
            Self::Natlang => "natlang",
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_lojban(self) -> bool {
        matches!(self, Self::Jbo)
    }
}

/// The `<comment>` of one lojbanization or lujvo-making line.
///
/// A comment annotates its line. It is not part of the line's body, so a
/// comment on a Lojban line is never read or linked as Lojban. `language` is
/// the comment's own `xml:lang`, when the book gives one.
#[invariant(!inlines.is_empty(), "a comment has visible content")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllLineComment {
    pub language: Option<CllLanguage>,
    pub inlines: Vec<CllInline>,
}

#[invariant(!body.is_empty() || comment.is_some())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllLojbanizationLine {
    pub kind: CllLojbanizationLineKind,
    pub body: Vec<CllInline>,
    pub comment: Option<CllLineComment>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CllLujvoPartKind {
    #[serde(rename = "jbo")]
    Jbo,
    #[serde(rename = "veljvo")]
    Veljvo,
    #[serde(rename = "rafsi")]
    Rafsi,
    #[serde(rename = "gloss")]
    Gloss,
    #[serde(rename = "natlang")]
    Natlang,
    #[serde(rename = "score")]
    Score,
}

impl CllLujvoPartKind {
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(|kind| !kind.as_str().is_empty()) || ret.is_none())]
    pub fn parse_tag(tag_name: &str) -> Option<Self> {
        match tag_name.as_bytes() {
            b"jbo" => Some(Self::Jbo),
            b"veljvo" => Some(Self::Veljvo),
            b"rafsi" => Some(Self::Rafsi),
            b"gloss" => Some(Self::Gloss),
            b"natlang" => Some(Self::Natlang),
            b"score" => Some(Self::Score),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jbo => "jbo",
            Self::Veljvo => "veljvo",
            Self::Rafsi => "rafsi",
            Self::Gloss => "gloss",
            Self::Natlang => "natlang",
            Self::Score => "score",
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_lojban(self) -> bool {
        matches!(self, Self::Jbo | Self::Veljvo | Self::Rafsi)
    }
}

#[invariant(!body.is_empty() || comment.is_some())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllLujvoPart {
    pub kind: CllLujvoPartKind,
    pub body: Vec<CllInline>,
    pub comment: Option<CllLineComment>,
}

use crate::ebnf::CllEbnfEntry;

#[invariant(::Paragraph { .. } => true)]
#[invariant(::List { .. } => true)]
#[invariant(::Example { .. } => true)]
#[invariant(::Table { .. } => true)]
#[invariant(::SimpleListTable { .. } => true)]
#[invariant(::VariableList { .. } => true)]
#[invariant(::Media { .. } => true)]
#[invariant(::Rule { .. } => true)]
#[invariant(::Code { .. } => true)]
#[invariant(::Heading { .. } => true)]
#[invariant(::BlockQuote { .. } => true)]
#[invariant(::Definition { .. } => true)]
#[invariant(::InterlinearGloss { .. } => true)]
#[invariant(::CmavoList { .. } => true)]
#[invariant(::Lojbanization { .. } => true)]
#[invariant(::LujvoMaking { .. } => true)]
#[invariant(::GrammarTemplate { .. } => true)]
#[invariant(::Ebnf { .. } => true)]
#[invariant(::DisplayMath { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllBlock {
    Paragraph {
        anchor_id: Option<String>,
        role: Option<CllParagraphRole>,
        /// The paragraph's own `xml:lang`, when the book gives one.
        language: Option<CllLanguage>,
        inlines: Vec<CllInline>,
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<Vec<CllBlock>>,
    },
    Example {
        example_id: String,
    },
    Table {
        id: Option<String>,
        caption: Option<Vec<CllInline>>,
        header_rows: Vec<Vec<CllTableCell>>,
        body_rows: Vec<Vec<CllTableCell>>,
        classes: Vec<String>,
    },
    SimpleListTable {
        id: Option<String>,
        orientation: CllSimpleListOrientation,
        rows: Vec<Vec<Option<Vec<CllInline>>>>,
    },
    VariableList {
        id: Option<String>,
        entries: Vec<CllVariableEntry>,
    },
    Media {
        id: Option<String>,
        title: Option<Vec<CllInline>>,
        src: String,
        alt: String,
        /// The picture drawn as preformatted text, for surfaces that show
        /// no image.
        text_diagram: Option<String>,
    },
    Rule {
        id: Option<String>,
        term: String,
        body: Vec<CllBlock>,
    },
    Code {
        language: Option<String>,
        text: String,
    },
    Heading {
        id: Option<String>,
        level: u8,
        title: String,
        inlines: Vec<CllInline>,
    },
    BlockQuote {
        id: Option<String>,
        blocks: Vec<CllBlock>,
    },
    Definition {
        id: Option<String>,
        body: Vec<CllInline>,
    },
    /// An interlinear gloss.
    ///
    /// One block holds a source gloss and the glosses after it that
    /// continue it, joined the way the book's screen editions join them
    /// (`scripts/interlinear_reflow.rb`). `lines` are the rows and notes in
    /// source order, with each continuation line joined to the row that it
    /// continues. When `aligned` is
    /// true, the `jbo` and `gloss` rows hold one cell per word position,
    /// and `mmlmath` and `jbophrase` rows hold one full-width cell.
    /// Otherwise every row is one line of one cell. The web layout follows
    /// the book's HTML build: the rows form one table, and the notes follow
    /// it. The Markdown layout follows the book's Markdown build, which keeps
    /// source order.
    InterlinearGloss {
        id: Option<String>,
        aligned: bool,
        itemized: bool,
        parse_href: Option<String>,
        lines: Vec<CllInterlinearLine>,
    },
    CmavoList {
        id: Option<String>,
        titles: Vec<Vec<CllInline>>,
        headers: Vec<Vec<CllInline>>,
        rows: Vec<Vec<CllCmavoListCell>>,
    },
    Lojbanization {
        id: Option<String>,
        lines: Vec<CllLojbanizationLine>,
    },
    LujvoMaking {
        id: Option<String>,
        parts: Vec<CllLujvoPart>,
    },
    GrammarTemplate {
        id: Option<String>,
        body: Vec<CllInline>,
    },
    Ebnf {
        id: Option<String>,
        entries: Vec<CllEbnfEntry>,
    },
    DisplayMath {
        id: Option<String>,
        text: String,
        latex: String,
        markup: String,
    },
}

/// One body cell of a cmavo list.
///
/// A `Word` cell is one `cmavo` cell or one `gismu` cell. An `Adjacent` cell
/// is that same column when rule 12 applies: the cell held only adjacent
/// `valsi` elements. Empty elements are discarded after that decision, so the
/// cell can keep zero or one part. The importer is the only builder of those
/// two variants. Every other column is `Other`, and it keeps the inlines the
/// rest of the book uses. `valsi_words` lists each `valsi` element in a word
/// cell or a rule-12 cell. Word search tags that list. A link or a marked
/// span of the same word also tags it.
#[invariant(::Word { inlines, .. } => crate::cmavo_table::word_cell_shape(inlines))]
#[expensive_invariant(
    ::Adjacent { inlines, .. } => crate::cmavo_table::cmavo_word_parts(inlines).is_some()
)]
#[invariant(::Other { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllCmavoListCell {
    /// A `cmavo` cell or a `gismu` cell that is not a rule-12 group.
    ///
    /// `inlines` hold the visible cell. The list is empty, one text node,
    /// one dictionary link, one Lojban span, or brackets around one link or
    /// one marked span. `valsi_words` holds each `valsi` element in the cell.
    Word {
        inlines: Vec<CllInline>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        valsi_words: Vec<String>,
    },
    /// A rule-12 `cmavo` cell or `gismu` cell.
    ///
    /// `inlines` are the parts that still have text. Each part keeps its own
    /// link or its own Lojban span. `valsi_words` holds each `valsi` element
    /// in the cell.
    Adjacent {
        inlines: Vec<CllInline>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        valsi_words: Vec<String>,
    },
    /// A selmaho cell, a description cell, or any other column, and a word
    /// column whose text is not one Lojban word.
    ///
    /// `language` is the cell's own `xml:lang`, when the book gives one, such
    /// as `en` on a `pseudo-cmavo` cell. Text that has no language of its own
    /// inherits it.
    Other {
        inlines: Vec<CllInline>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<CllLanguage>,
    },
}

impl CllCmavoListCell {
    /// The inlines stored in this cell.
    #[requires(true)]
    #[ensures(true)]
    pub fn inlines(&self) -> &[CllInline] {
        match self.as_data() {
            data!(CllCmavoListCell::Word { inlines, .. })
            | data!(CllCmavoListCell::Adjacent { inlines, .. })
            | data!(CllCmavoListCell::Other { inlines, .. }) => inlines,
        }
    }

    /// The cell's own language. Only an ordinary cell records one: a word
    /// cell holds Lojban words.
    #[requires(true)]
    #[ensures(!matches!(self.as_data(), data!(CllCmavoListCell::Other { .. })) -> ret.is_none())]
    pub fn language(&self) -> Option<&CllLanguage> {
        match self.as_data() {
            data!(CllCmavoListCell::Other { language, .. }) => language.as_ref(),
            data!(CllCmavoListCell::Word { .. }) | data!(CllCmavoListCell::Adjacent { .. }) => None,
        }
    }

    /// The text of each `valsi` element stored for word search.
    ///
    /// An ordinary column has none. Its `valsi` elements stay in the inlines.
    #[requires(true)]
    #[ensures(matches!(self.as_data(), data!(CllCmavoListCell::Other { .. })) -> ret.is_empty())]
    pub fn valsi_words(&self) -> &[String] {
        match self.as_data() {
            data!(CllCmavoListCell::Word { valsi_words, .. })
            | data!(CllCmavoListCell::Adjacent { valsi_words, .. }) => valsi_words,
            data!(CllCmavoListCell::Other { .. }) => &[],
        }
    }

    /// The inlines when this cell is a `cmavo` cell or a `gismu` cell.
    #[requires(true)]
    #[ensures(true)]
    pub fn word_inlines(&self) -> Option<&[CllInline]> {
        match self.as_data() {
            data!(CllCmavoListCell::Word { inlines, .. })
            | data!(CllCmavoListCell::Adjacent { inlines, .. }) => Some(inlines),
            data!(CllCmavoListCell::Other { .. }) => None,
        }
    }

    /// The single-word view of this cell.
    ///
    /// An ordinary cell returns none, even when its text has a bracket shape.
    /// A rule-12 cell returns none, including when one part remains.
    #[requires(true)]
    #[ensures(match self.as_data() {
        data!(CllCmavoListCell::Other { .. }) | data!(CllCmavoListCell::Adjacent { .. }) => {
            ret.is_none()
        }
        data!(CllCmavoListCell::Word { .. }) => true,
    })]
    pub fn word_cell(&self) -> Option<crate::cmavo_table::CllCmavoWordCell<'_>> {
        match self.as_data() {
            data!(CllCmavoListCell::Word { inlines, .. }) => {
                crate::cmavo_table::cmavo_word_cell(inlines)
            }
            data!(CllCmavoListCell::Adjacent { .. }) | data!(CllCmavoListCell::Other { .. }) => {
                None
            }
        }
    }

    /// The adjacent valsi or split word parts of this cell.
    ///
    /// The cell records that rule 12 applies. Empty valsi elements are
    /// discarded after that decision, so zero or one part can remain. Each
    /// part is the shown text and the dictionary target when that part links.
    /// An ordinary cell returns none.
    #[requires(true)]
    #[ensures(match self.as_data() {
        data!(CllCmavoListCell::Word {inlines,..}) => ret.is_none() || inlines.len()>1,
        data!(CllCmavoListCell::Other { .. }) => {
            ret.is_none()
        }
        data!(CllCmavoListCell::Adjacent { inlines, .. }) => {
            ret.as_ref().is_some_and(|parts| parts.len() == inlines.len())
        }
    })]
    pub fn word_parts(&self) -> Option<Vec<crate::cmavo_table::CllCmavoWordPart<'_>>> {
        match self.as_data() {
            data!(CllCmavoListCell::Adjacent { inlines, .. }) => {
                crate::cmavo_table::cmavo_word_parts(inlines)
            }
            data!(CllCmavoListCell::Word { inlines, .. }) if inlines.len() > 1 => {
                crate::cmavo_table::cmavo_word_parts(inlines)
            }
            data!(CllCmavoListCell::Word { .. }) | data!(CllCmavoListCell::Other { .. }) => None,
        }
    }
}

/// A language tag as the book writes it in `xml:lang`, such as `jbo`, `en`
/// or `cmn-Latn`.
///
/// The tag is BCP 47 in shape: subtags of one to eight ASCII letters or
/// digits, joined by hyphens. The importer keeps every tag the book writes;
/// no renderer guesses a language from the text.
#[invariant(
    !tag.is_empty()
        && tag.split('-').all(|part| {
            !part.is_empty() && part.len() <= 8 && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        }),
    "a language tag is hyphen-joined subtags of one to eight ASCII letters or digits"
)]
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CllLanguage {
    tag: String,
}

impl CllLanguage {
    /// The tag for `text`, or `None` when `text` is not a well-formed tag.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|language| language.as_str() == text))]
    pub fn parse(text: &str) -> Option<Self> {
        bityzba::try_new!(CllLanguage {
            tag: text.to_owned()
        })
        .ok()
    }

    /// The tag `jbo`, for Lojban text that the importer marks itself.
    #[requires(true)]
    #[ensures(ret.as_str() == "jbo")]
    pub fn lojban() -> Self {
        new!(CllLanguage {
            tag: "jbo".to_owned()
        })
    }

    /// The tag as the book writes it.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(&self) -> &str {
        &self.tag
    }

    /// Whether the primary subtag names Lojban.
    #[requires(true)]
    #[ensures(ret == self.as_str().split('-').next().is_some_and(|primary| primary.eq_ignore_ascii_case("jbo")))]
    pub fn is_lojban(&self) -> bool {
        self.tag
            .split('-')
            .next()
            .is_some_and(|primary| primary.eq_ignore_ascii_case("jbo"))
    }
}

impl fmt::Display for CllLanguage {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.tag)
    }
}

impl Serialize for CllLanguage {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.tag)
    }
}

impl<'de> Deserialize<'de> for CllLanguage {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid language tag {text:?}")))
    }
}

/// A place of a predicate as the book writes it in `<place>`: one lowercase
/// ASCII letter for the variable and a decimal index from 1, such as `x1`.
#[invariant(variable.is_ascii_lowercase(), "a place variable is one lowercase ASCII letter")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllPlace {
    pub variable: char,
    pub index: NonZeroU8,
}

impl CllPlace {
    /// The place for `text`: one lowercase ASCII letter, then decimal digits
    /// with no leading zero. Any other text is `None`.
    #[requires(true)]
    #[expensive_ensures(ret.is_none_or(|place| place.plain_text() == text))]
    pub fn parse(text: &str) -> Option<Self> {
        let mut characters = text.chars();
        let variable = characters.next().filter(char::is_ascii_lowercase)?;
        let digits = characters.as_str();
        if digits.is_empty()
            || digits.starts_with('0')
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let index = digits.parse::<NonZeroU8>().ok()?;
        bityzba::try_new!(CllPlace { variable, index }).ok()
    }

    /// The place as plain text, `x1`: the form people type in a search.
    #[requires(true)]
    #[ensures(ret.starts_with(self.variable))]
    #[expensive_ensures(ret.ends_with(&self.index.to_string()))]
    pub fn plain_text(&self) -> String {
        format!("{}{}", self.variable, self.index)
    }

    /// The place with its index in Unicode subscript digits, `x₁`, for
    /// surfaces that have no subscript markup.
    #[requires(true)]
    #[ensures(ret.starts_with(self.variable))]
    pub fn subscript_text(&self) -> String {
        let mut text = String::new();
        text.push(self.variable);
        for digit in self.index.to_string().bytes() {
            text.push(
                char::from_u32(0x2080 + u32::from(digit - b'0'))
                    .expect("U+2080 to U+2089 are the subscript digits"),
            );
        }
        text
    }
}

#[invariant(::Text(_) => true)]
#[invariant(::Emphasis { .. } => true)]
#[invariant(::Quote { .. } => true)]
// A role-less `Phrase` span always names its language. That is not a type
// invariant here, because a real invariant would turn every `CllInline`
// into a validated wrapper; the importer, the only builder of phrase spans,
// states it as a postcondition of `phrase_span`.
#[invariant(::LanguageSpan { .. } => true)]
#[invariant(::CiteTitle { .. } => true)]
#[invariant(::Subscript { .. } => true)]
#[invariant(::Superscript { .. } => true)]
#[invariant(::Link { .. } => true)]
#[invariant(::Code(_) => true)]
#[invariant(::Elidable { .. } => true)]
#[invariant(::InlineMath { .. } => true)]
#[invariant(::Anchor { .. } => true)]
#[invariant(::Place { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllInline {
    Text(String),
    Emphasis {
        inlines: Vec<CllInline>,
    },
    Quote {
        inlines: Vec<CllInline>,
    },
    LanguageSpan {
        #[serde(flatten)]
        kind: CllLanguageSpanKind,
        language: Option<CllLanguage>,
        inlines: Vec<CllInline>,
    },
    CiteTitle {
        inlines: Vec<CllInline>,
    },
    Subscript {
        inlines: Vec<CllInline>,
    },
    Superscript {
        inlines: Vec<CllInline>,
    },
    Link {
        target: String,
        inlines: Vec<CllInline>,
        kind: CllLinkKind,
    },
    Code(String),
    Elidable {
        shown: String,
        forced: bool,
        inlines: Vec<CllInline>,
    },
    InlineMath {
        text: String,
        latex: String,
        markup: String,
    },
    Anchor {
        id: String,
    },
    /// A place of a predicate, such as `x1`.
    Place {
        place: CllPlace,
    },
}

#[invariant(::ForeignPhrase { .. } => true)]
#[invariant(::Phrase { .. } => true)]
#[invariant(::StatusMark { .. } => true, "the condition type enforces its own constraints")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CllLanguageSpanKind {
    ForeignPhrase {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<CllPhraseRole>,
    },
    /// A `<phrase>` that carries a role, a language, or both. A phrase with
    /// neither is a pure grouping element, and the importer splices it into
    /// the surrounding text. So a phrase without a role always names its
    /// language.
    Phrase {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<CllPhraseRole>,
    },
    /// A statement with a rule status, as the book's `condition` attribute
    /// states it.
    StatusMark {
        condition: super::CllStatusCondition,
    },
    JboPhrase,
    /// A marked word that stays unlinked.
    ///
    /// The reader sees the same Lojban span as `JboPhrase`. Word search
    /// finds the word. The tags use the same normalization as a dictionary
    /// link. A `jbophrase` span does not use this kind.
    MarkedValsi,
    /// The words and gaps of one original dictionary label. Its language
    /// applies to the gaps too. It adds no visible markup.
    WordGroup,
}

impl CllLanguageSpanKind {
    #[requires(true)]
    #[ensures(true)]
    pub fn role(&self) -> Option<CllPhraseRole> {
        match self {
            Self::ForeignPhrase { role } | Self::Phrase { role } => *role,
            Self::StatusMark { .. } | Self::JboPhrase | Self::MarkedValsi | Self::WordGroup => None,
        }
    }

    /// Whether the span is an ordinary role span: a `<phrase>` or a status
    /// mark, which adds no delimiters of its own. Separator placement looks
    /// through such a span, and so do the Markdown renderers, which give it
    /// no mark unless it is Lojban text in Discord.
    #[requires(true)]
    #[ensures(true)]
    pub fn is_ordinary_role_span(&self) -> bool {
        matches!(self, Self::Phrase { .. } | Self::StatusMark { .. })
    }
}

/// Whether text inside a span is Lojban, given the context of its parent.
///
/// A language that the span states decides. Otherwise a `jbophrase` and a
/// marked valsi are Lojban, and every other span inherits its parent's
/// context. Renderers and the web reader use this one rule, so a non-Lojban
/// phrase inside a Lojban line is never treated as Lojban.
#[requires(true)]
#[ensures(language.is_some() -> ret == language.is_some_and(CllLanguage::is_lojban))]
pub fn cll_lojban_context(
    parent: bool,
    kind: &CllLanguageSpanKind,
    language: Option<&CllLanguage>,
) -> bool {
    match language {
        Some(language) => language.is_lojban(),
        None => {
            matches!(
                kind,
                CllLanguageSpanKind::JboPhrase
                    | CllLanguageSpanKind::MarkedValsi
                    | CllLanguageSpanKind::WordGroup
            ) || parent
        }
    }
}

/// A DocBook role on a phrase or foreign phrase in the CLL.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CllPhraseRole {
    /// Pronunciation in the International Phonetic Alphabet.
    Ipa,
    /// Pronunciation written with the ASCII symbols of X-SAMPA.
    Xsampa,
    /// A component vowel in Lojban logical connectives.
    LogicalVowel,
    /// Text written in the Zbalermorna script.
    Zbalermorna,
    /// Text written in the Korean Hangul script.
    Hangul,
    /// A Lojban form that the text cites, such as a word or a fragment. The
    /// book always marks it `xml:lang="jbo"`.
    CitedForm,
    /// An English label inside an example, such as a speaker's name. The
    /// book always marks it `xml:lang="en"`.
    ExampleLabel,
}

impl CllPhraseRole {
    /// Every role, for parsing by name. The names themselves live only in
    /// `as_str`, so the two cannot drift apart. `status-mark` is not here:
    /// it carries a condition, so it is a span kind of its own.
    const ALL: [Self; 7] = [
        Self::Ipa,
        Self::Xsampa,
        Self::LogicalVowel,
        Self::Zbalermorna,
        Self::Hangul,
        Self::CitedForm,
        Self::ExampleLabel,
    ];

    /// The language a role requires, when the book always writes the role
    /// with one language.
    #[requires(true)]
    #[ensures(ret.is_none_or(|language| !language.is_empty()))]
    pub(crate) fn required_language(self) -> Option<&'static str> {
        match self {
            Self::CitedForm => Some("jbo"),
            Self::ExampleLabel => Some("en"),
            Self::Ipa | Self::Xsampa | Self::LogicalVowel | Self::Zbalermorna | Self::Hangul => {
                None
            }
        }
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|role| role.as_str() == value))]
    pub(crate) fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|role| role.as_str() == value)
            .copied()
    }

    /// The DocBook role value and its class name in HTML.
    #[requires(true)]
    #[ensures(!ret.is_empty() && !ret.contains(is_xml_space))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ipa => "IPA",
            Self::Xsampa => "X-SAMPA",
            Self::LogicalVowel => "logical-vowel",
            Self::Zbalermorna => "zbalermorna",
            Self::Hangul => "hangul",
            Self::CitedForm => "cited-form",
            Self::ExampleLabel => "example-label",
        }
    }
}

impl Serialize for CllPhraseRole {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CllPhraseRole {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown CLL phrase role {text:?}")))
    }
}

#[cfg(test)]
mod phrase_role_tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phrase_role_serialization_uses_the_docbook_names() {
        for role in [
            CllPhraseRole::Ipa,
            CllPhraseRole::Xsampa,
            CllPhraseRole::LogicalVowel,
            CllPhraseRole::Zbalermorna,
            CllPhraseRole::Hangul,
            CllPhraseRole::CitedForm,
            CllPhraseRole::ExampleLabel,
        ] {
            let name = serde_json::Value::String(role.as_str().to_owned());
            assert_eq!(serde_json::to_value(role).unwrap(), name);
            assert_eq!(serde_json::from_value::<CllPhraseRole>(name).unwrap(), role);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn language_spans_use_the_existing_flat_wire_format() {
        for (name, kind) in [
            (
                "foreign-phrase",
                CllLanguageSpanKind::ForeignPhrase { role: None },
            ),
            ("jbo-phrase", CllLanguageSpanKind::JboPhrase),
            ("marked-valsi", CllLanguageSpanKind::MarkedValsi),
        ] {
            let json = format!(
                r#"{{"language-span":{{"kind":"{name}","language":"jbo","inlines":[{{"text":"mi"}}]}}}}"#
            );
            let span = serde_json::from_str::<CllInline>(&json).unwrap();
            assert_eq!(
                span,
                CllInline::LanguageSpan {
                    kind,
                    language: CllLanguage::parse("jbo"),
                    inlines: vec![CllInline::Text("mi".to_owned())],
                }
            );
            assert_eq!(serde_json::to_string(&span).unwrap(), json);
        }
        // A phrase without a role names its language and writes no role.
        let absent_role = r#"{"language-span":{"kind":"phrase","language":"en","inlines":[]}}"#;
        let span = serde_json::from_str::<CllInline>(absent_role).unwrap();
        assert_eq!(serde_json::to_string(&span).unwrap(), absent_role);
        assert!(
            serde_json::from_str::<CllInline>(
                r#"{"language-span":{"kind":"phrase","language":"e n","inlines":[]}}"#
            )
            .is_err(),
            "a malformed language tag does not deserialize"
        );

        for kind in ["phrase", "foreign-phrase"] {
            let json = format!(
                r#"{{"language-span":{{"kind":"{kind}","language":null,"role":"IPA","inlines":[]}}}}"#
            );
            let expected = serde_json::from_str::<serde_json::Value>(&json).unwrap();
            let span = serde_json::from_str::<CllInline>(&json).unwrap();
            assert_eq!(serde_json::to_value(span).unwrap(), expected);
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllLinkKind {
    /// A CLL section reference. Plain rendering keeps its human-readable
    /// section label and omits the route.
    Section,
    /// A worked-example reference. Plain rendering keeps its example label and
    /// omits the route.
    Example,
    /// A dictionary word reference. Plain rendering keeps the linked word and
    /// omits the dictionary route.
    Dictionary,
    /// A rafsi-search reference. Plain rendering keeps the displayed rafsi and
    /// omits the search route.
    Rafsi,
    /// A navigation-only parser action. Plain rendering drops the action
    /// because "Parse" has no useful content without its route.
    Parse,
    /// A bundled-asset reference. Plain rendering keeps the descriptive label
    /// and omits the asset path.
    Asset,
    /// An external reference. Plain rendering keeps the descriptive label and
    /// omits the external URI.
    External,
}

/// Whether rendered CLL links target the interactive web application or a
/// route-free transport such as the CLI and MCP tool.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllLinkRenderMode {
    /// Preserve content-bearing labels but omit destinations and
    /// navigation-only controls.
    Plain,
    /// Preserve the interactive SPA links exactly.
    Web,
}

use crate::search::CllSearchChunk;

/// One render target.
///
/// HTML carries a link mode. Markdown carries a dialect and does not carry a
/// link mode. GitHub Markdown is what the CLI and the MCP tool emit. Discord
/// Markdown is what a Discord message shows. Both Markdown dialects omit link
/// destinations.
#[invariant(::Html(_) => true)]
#[invariant(::Markdown(_) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CllRenderTarget {
    /// HTML. `Web` keeps the interactive links. `Plain` omits destinations.
    Html(CllLinkRenderMode),
    /// Markdown in one dialect. The dialect carries no link mode.
    Markdown(CllMarkdownDialect),
}

/// The Markdown dialect a text target renders in.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CllMarkdownDialect {
    GitHub,
    Discord,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[invariant(::Load(_) => true)]
#[invariant(::Parse(_) => true)]
#[invariant(::NotFound(_) => true)]
#[invariant(::OutputLimit { .. } => true)]
pub enum CllError {
    #[error("The generated output exceeds the {}-byte limit.", limit.get())]
    OutputLimit { limit: jbotci_budget::ByteLimit },
    #[error("failed to load CLL: {0}")]
    Load(String),
    #[error("failed to parse CLL: {0}")]
    Parse(String),
    #[error("{0}")]
    NotFound(String),
    #[error("cukta meaning search is not available yet; use --valsi for exact word search")]
    SemanticSearchDisabled,
}
