use jbotci_process_table::ProcessTable;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::num::NonZeroUsize;
use std::ops::Range;

use bzip2::read::BzDecoder;
use jbotci_morphology::{normalize_latin_apostrophe, normalize_lojban_input_text};
use roxmltree::{Document, Error as XmlError, Node, TextPos};
use sha2::{Digest, Sha256};

use super::*;
use crate::cmavo_table::{
    bracketed_dictionary_word, cmavo_or_gismu_cell_inlines, cmavo_valsi_part_inline,
    lujvo_cell_inlines, lujvo_word_inline, marked_unlinked_cell_inlines, marked_valsi_span,
};
pub(crate) use crate::ebnf_index::{
    attr_value, child_element, collect_section_ids, is_display_none_element, is_skipped_text_child,
    xml_id,
};
use crate::quote::QuoteDepth;
use crate::visitor::{CllBlockVisitor, walk_inline_mut, walk_through_phrase_spans};
use crate::xml_space::{
    NO_BREAK_SPACE, collapse_xml_space, is_all_xml_space, is_xml_space, plain_text_projection,
    split_xml_space, trim_xml_space, trim_xml_space_end, trim_xml_space_start,
};

include!(concat!(env!("OUT_DIR"), "/embedded_cll.rs"));

/// The build-time shape of the vendored edition's identity. It exists so the
/// generated constant is plain data with no allocation; `cll_edition()` turns it
/// into the validated model type.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EmbeddedCllEdition {
    pub(crate) title: &'static str,
    pub(crate) version: &'static str,
    pub(crate) publisher: &'static str,
    pub(crate) ancestry: &'static [EmbeddedCllEditionAncestor],
    pub(crate) upstream_url: &'static str,
    pub(crate) release_tag: &'static str,
    pub(crate) commit: &'static str,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EmbeddedCllEditionAncestor {
    pub(crate) title: &'static str,
    pub(crate) version: &'static str,
}

static EMBEDDED_SITE: ProcessTable<Result<CllSite, CllError>> =
    ProcessTable::new(load_embedded_cll_site);

#[cfg(feature = "site_access_probe")]
thread_local! {
    static SITE_ACCESSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times this thread read or imported the embedded book.
///
/// A count of zero shows that the code on this thread needs no book. That holds
/// also when another thread imported the book first.
#[cfg(feature = "site_access_probe")]
#[requires(true)]
#[ensures(true)]
pub fn embedded_site_access_count() -> usize {
    SITE_ACCESSES.with(std::cell::Cell::get)
}

/// Counts one read or one import of the embedded book, in a test build.
#[requires(true)]
#[ensures(true)]
fn record_site_access() {
    #[cfg(feature = "site_access_probe")]
    SITE_ACCESSES.with(|count| count.set(count.get() + 1));
}

static EDITION: ProcessTable<CllEdition> = ProcessTable::new(|| {
    new!(CllEdition {
        title: EMBEDDED_CLL_EDITION.title.to_owned(),
        version: EMBEDDED_CLL_EDITION.version.to_owned(),
        publisher: EMBEDDED_CLL_EDITION.publisher.to_owned(),
        ancestry: EMBEDDED_CLL_EDITION
            .ancestry
            .iter()
            .map(|ancestor| {
                new!(CllEditionAncestor {
                    title: ancestor.title.to_owned(),
                    version: ancestor.version.to_owned(),
                })
            })
            .collect(),
        upstream_url: EMBEDDED_CLL_EDITION.upstream_url.to_owned(),
        release_tag: EMBEDDED_CLL_EDITION.release_tag.to_owned(),
        commit: EMBEDDED_CLL_EDITION.commit.to_owned(),
    })
});
static CLL_IMPORT_METADATA: ProcessTable<Result<CllImportMetadata, String>> =
    ProcessTable::new(|| {
        toml::from_str::<CllImportMetadata>(CLL_IMPORT_METADATA_TOML)
            .map_err(|error| error.to_string())
    });
static CHRESTOMATHY_METADATA: ProcessTable<Result<CllChrestomathyMetadata, String>> =
    ProcessTable::new(|| {
        toml::from_str::<CllChrestomathyMetadata>(CHRESTOMATHY_METADATA_TOML)
            .map_err(|error| error.to_string())
    });

const CLL_IMPORT_METADATA_TOML: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/cll-import-metadata.toml"
));

const CHRESTOMATHY_METADATA_TOML: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../vendor/cll-chrestomathy.toml"
));

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub(crate) struct SectionParseContext {
    pub(crate) chapter_id: String,
    pub(crate) division: CllDivision,
    pub(crate) section_id: String,
    pub(crate) section_number: Option<CllSectionNumber>,
    pub(crate) section_title: String,
    pub(crate) source_path: String,
}

/// One `indexterm` as the chapter writes it, before the site groups equal
/// paths. A term with a `see` target names no location of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub(crate) struct PendingIndexEntry {
    pub(crate) path: CllIndexPath,
    pub(crate) see: Option<CllIndexPath>,
    pub(crate) section_id: String,
}

#[derive(Debug)]
#[invariant(true)]
pub(crate) struct BlockParseState<'a> {
    pub readings: &'a mut search::ImportReadings,
    pub(crate) chapter_example_counter: usize,
    pub(crate) section_ids: HashMap<roxmltree::NodeId, String>,
}

/// The edition of the reference book this build answers from.
///
/// The values are fixed at build time from the vendored sources, so this is the
/// single place any surface — the tool description, the rendered book, the web
/// reader — should take the edition from.
#[requires(true)]
#[ensures(ret.version == EMBEDDED_CLL_EDITION.version)]
pub fn cll_edition() -> &'static CllEdition {
    &*EDITION
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|site| !site.chapters.is_empty()) || ret.is_err())]
pub fn embedded_cll_site() -> Result<&'static CllSite, CllError> {
    record_site_access();
    EMBEDDED_SITE.as_ref().map_err(Clone::clone)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|site| !site.chapters.is_empty()) || ret.is_err())]
pub fn load_embedded_cll_site() -> Result<CllSite, CllError> {
    record_site_access();
    let mut bytes = Vec::new();
    BzDecoder::new(&include_bytes!(concat!(env!("OUT_DIR"), "/readings.json.bz2"))[..])
        .read_to_end(&mut bytes)
        .map_err(|e| CllError::Load(e.to_string()))?;
    let mut readings = search::ImportReadings {
        table: serde_json::from_slice(&bytes).map_err(|e| CllError::Load(e.to_string()))?,
        ..Default::default()
    };
    drop(bytes);
    let mut chapters = Vec::new();
    let mut sections_by_id = BTreeMap::new();
    let mut section_order = Vec::new();
    let mut examples_by_id = BTreeMap::new();
    let mut anchors_by_id = BTreeMap::new();
    let mut pending_index_entries = Vec::new();

    for (source_path, division, compressed) in EMBEDDED_CLL_CHAPTERS {
        let xml = decode_chapter_xml(compressed)?;
        let sanitized = sanitize_xml_entities(&xml);
        let document = parse_chapter_document(&xml, &sanitized, source_path, *division)?;
        let root = document.root_element();
        let (chapter, sections, examples, anchors, index_entries) =
            parse_chapter(root, *division, source_path, &mut readings)?;
        for section in sections {
            section_order.push(section.section_id.clone());
            sections_by_id.insert(section.section_id.clone(), section);
        }
        for example in examples {
            examples_by_id.insert(example.anchor_id.clone(), example);
        }
        for anchor in anchors {
            anchors_by_id.insert(anchor.0, anchor.1);
        }
        pending_index_entries.extend(index_entries);
        chapters.push(chapter);
    }

    let index_entries = build_index_entries(pending_index_entries)?;
    let mut site = new!(CllSite {
        metadata: CllMetadata {
            edition: cll_edition().clone(),
            chapter_count: chapters.len(),
        },
        chapters,
        sections_by_id,
        section_order,
        section_ids_by_normalized_reference: BTreeMap::new(),
        examples_by_id,
        example_ids_by_normalized_reference: BTreeMap::new(),
        anchors_by_id,
        index_entries,
        search_chunks: Vec::new(),
    });
    let section_ids_by_normalized_reference = build_section_reference_index(&site);
    site = site.with_data(data! {
        section_ids_by_normalized_reference: section_ids_by_normalized_reference,
    });
    let example_ids_by_normalized_reference = build_example_reference_index(&site);
    site = site.with_data(data! {
        example_ids_by_normalized_reference: example_ids_by_normalized_reference,
    });
    site = resolve_site_links(site);
    Ok(build_search_chunks(site, &readings))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub(crate) fn decode_chapter_xml(compressed: &[u8]) -> Result<String, CllError> {
    let mut decoder = BzDecoder::new(compressed);
    let mut bytes = Vec::new();
    decoder
        .read_to_end(&mut bytes)
        .map_err(|error| CllError::Load(error.to_string()))?;
    String::from_utf8(bytes).map_err(|error| CllError::Load(error.to_string()))
}

pub(crate) use crate::reading::sanitize_xml_entities;

#[requires(true)]
#[ensures(ret.row == position.row && ret.col >= position.col)]
fn original_xml_position(xml: &str, position: TextPos) -> TextPos {
    let Some(mut line) = xml.split('\n').nth(position.row.saturating_sub(1) as usize) else {
        return position;
    };
    // Each entity replacement occupies one column in the parsed text.
    let mut column = position.col;
    for _ in 1..position.col {
        if let Some((entity, rest)) = crate::reading::CLL_XML_ENTITIES
            .iter()
            .find_map(|(entity, _)| line.strip_prefix(entity).map(|rest| (entity, rest)))
        {
            column += entity.len() as u32 - 1;
            line = rest;
        } else if let Some(character) = line.chars().next() {
            line = &line[character.len_utf8()..];
        } else {
            break;
        }
    }
    TextPos::new(position.row, column)
}

#[requires(true)]
#[ensures(true)]
fn original_xml_error(mut error: XmlError, xml: &str) -> XmlError {
    match &mut error {
        XmlError::InvalidXmlPrefixUri(pos)
        | XmlError::UnexpectedXmlUri(pos)
        | XmlError::UnexpectedXmlnsUri(pos)
        | XmlError::InvalidElementNamePrefix(pos)
        | XmlError::DuplicatedNamespace(_, pos)
        | XmlError::UnknownNamespace(_, pos)
        | XmlError::UnexpectedCloseTag(_, _, pos)
        | XmlError::UnexpectedEntityCloseTag(pos)
        | XmlError::UnknownEntityReference(_, pos)
        | XmlError::MalformedEntityReference(pos)
        | XmlError::EntityReferenceLoop(pos)
        | XmlError::InvalidAttributeValue(pos)
        | XmlError::DuplicatedAttribute(_, pos)
        | XmlError::UnexpectedDeclaration(pos)
        | XmlError::InvalidName(pos)
        | XmlError::NonXmlChar(_, pos)
        | XmlError::InvalidChar(_, _, pos)
        | XmlError::InvalidChar2(_, _, pos)
        | XmlError::InvalidString(_, pos)
        | XmlError::InvalidExternalID(pos)
        | XmlError::EntityResolver(pos, _)
        | XmlError::InvalidComment(pos)
        | XmlError::InvalidCharacterData(pos)
        | XmlError::UnknownToken(pos) => *pos = original_xml_position(xml, *pos),
        XmlError::NoRootNode
        | XmlError::UnclosedRootNode
        | XmlError::DtdDetected
        | XmlError::NodesLimitReached
        | XmlError::AttributesLimitReached
        | XmlError::NamespacesLimitReached
        | XmlError::UnexpectedEndOfStream => {}
    }
    error
}

/// Parses one chapter and checks the markup that the importer relies on.
///
/// The importer has no error channel below the chapter, so every rule that
/// later code takes for granted is checked here, with the file and line of
/// the element that breaks it. See `check_chapter_markup`.
#[requires(!source_path.is_empty())]
#[bityzba::expensive_requires(sanitized == sanitize_xml_entities(xml))]
#[ensures(true)]
fn parse_chapter_document<'a>(
    xml: &str,
    sanitized: &'a str,
    source_path: &str,
    division: CllDivision,
) -> Result<Document<'a>, CllError> {
    let document = Document::parse(sanitized).map_err(|error| {
        CllError::Parse(format!("{source_path}: {}", original_xml_error(error, xml)))
    })?;
    check_chapter_markup(&document, division).map_err(|(node, message)| {
        let pos = original_xml_position(xml, document.text_pos_at(node.range().start));
        CllError::Parse(format!("{source_path}:{pos}: {message}"))
    })?;
    Ok(document)
}

/// The elements whose `xml:lang` the importer keeps, each with the parents
/// it may have there. A language on any other element would be dropped, so
/// it is an error. An empty parent list allows any parent.
const LANGUAGE_CARRIERS: &[(&str, &[&str])] = &[
    ("phrase", &[]),
    ("foreignphrase", &[]),
    ("td", &[]),
    ("th", &[]),
    ("primary", &["indexterm"]),
    // A `para` in an interlinear gloss is a note line, which keeps no
    // language.
    (
        "para",
        &[
            "appendix",
            "blockquote",
            "chapter",
            "example",
            "listitem",
            "section",
            "td",
        ],
    ),
    // A comment keeps its language only as the comment of a lojbanization
    // or lujvo-making line.
    ("comment", &["jbo", "natlang"]),
    // A word cell with a non-Lojban language is not a Lojban word.
    ("gismu", &["cmavo-entry"]),
    ("pseudo-cmavo", &["cmavo-entry"]),
];

/// Checks the markup rules that the importer relies on, and returns the
/// first element that breaks one, with the reason.
///
/// - A `phrase` or `foreignphrase` role is a known role, and `status-mark`
///   is a `phrase` role with a `condition` that parses.
/// - A role that the book always writes with one language has that
///   language.
/// - An `xml:lang` is a well-formed tag on an element that keeps it.
/// - A `place` holds only a place name, such as `x1`.
/// - A status note has a `condition` that parses.
/// - A media object has one text object without a role, for its alternative
///   text, and at most one with `role="text-diagram"`.
/// - Block math sits only where a block can.
/// - An interlinear gloss holds only the lines its layout knows, and its
///   aligned groups have equal widths.
/// - The root element agrees with the file's division.
#[requires(true)]
#[ensures(true)]
fn check_chapter_markup<'a, 'input>(
    document: &'a Document<'input>,
    division: CllDivision,
) -> Result<(), (Node<'a, 'input>, String)> {
    let root = document.root_element();
    let (expected_root, described) = match division {
        CllDivision::Chapter { .. } => ("chapter", "a chapter"),
        CllDivision::Appendix => ("appendix", "an appendix"),
    };
    if root.tag_name().name() != expected_root {
        return Err((
            root,
            format!(
                "the file is {described} but its root element is <{}>",
                root.tag_name().name()
            ),
        ));
    }
    check_markup(root)
}

/// Checks the element rules of `check_chapter_markup` on `root` and every
/// element under it.
#[requires(root.is_element())]
#[ensures(true)]
fn check_markup<'a, 'input>(root: Node<'a, 'input>) -> Result<(), (Node<'a, 'input>, String)> {
    crate::explains::validate(root)?;
    for node in root.descendants().filter(Node::is_element) {
        let name = node.tag_name().name();
        if let Some(value) = node.attribute("role")
            && (name == "phrase" || name == "foreignphrase")
        {
            let language = xml_lang(node);
            if name == "phrase" && value == STATUS_MARK_ROLE {
                let condition = node
                    .attribute("condition")
                    .ok_or_else(|| (node, "a status mark has no condition".to_owned()))?;
                CllStatusCondition::parse(condition).map_err(|error| (node, error))?;
            } else {
                let role = CllPhraseRole::parse(value)
                    .ok_or_else(|| (node, format!("unknown role {value:?} on <{name}>")))?;
                if let Some(required) = role.required_language()
                    && language != Some(required)
                {
                    return Err((
                        node,
                        format!(
                            "role {value:?} requires xml:lang=\"{required}\", found {language:?}"
                        ),
                    ));
                }
            }
        }
        if let Some(language) = xml_lang(node) {
            if CllLanguage::parse(language).is_none() {
                return Err((node, format!("malformed language tag {language:?}")));
            }
            let parent = node
                .parent_element()
                .map_or("", |parent| parent.tag_name().name());
            let allowed = LANGUAGE_CARRIERS
                .iter()
                .find(|(carrier, _)| *carrier == name)
                .is_some_and(|(_, parents)| parents.is_empty() || parents.contains(&parent));
            if !allowed {
                return Err((
                    node,
                    format!(
                        "<{name}> under <{parent}> carries xml:lang, which the importer would drop"
                    ),
                ));
            }
            if name == "comment"
                && !node.ancestors().nth(2).is_some_and(|line_owner| {
                    line_owner.has_tag_name("lojbanization")
                        || line_owner.has_tag_name("lujvo-making")
                })
            {
                return Err((
                    node,
                    "only the comment of a lojbanization or lujvo-making line keeps its xml:lang"
                        .to_owned(),
                ));
            }
        }
        match name {
            "place" => {
                if node.children().any(|child| child.is_element())
                    || CllPlace::parse(node.text().unwrap_or_default()).is_none()
                {
                    return Err((
                        node,
                        format!(
                            "a place is one lowercase letter and a decimal index, found {:?}",
                            raw_text(node)
                        ),
                    ));
                }
            }
            "para"
                if attr_value(node, "role").is_some_and(|role| {
                    trim_xml_space(role).eq_ignore_ascii_case("status-note")
                }) =>
            {
                CllParagraphRole::parse("status-note", attr_value(node, "condition"))
                    .map_err(|error| (node, error))?;
            }
            "mediaobject" => {
                let mut alternatives = 0usize;
                let mut diagrams = 0usize;
                for text_object in node
                    .children()
                    .filter(|child| child.has_tag_name("textobject"))
                {
                    match text_object.attribute("role") {
                        None => alternatives += 1,
                        Some(TEXT_DIAGRAM_ROLE) => diagrams += 1,
                        Some(role) => {
                            return Err((
                                text_object,
                                format!("unknown text object role {role:?}"),
                            ));
                        }
                    }
                }
                if alternatives != 1 || diagrams > 1 {
                    return Err((
                        node,
                        format!(
                            "a media object has one text object without a role and at most one text diagram, found {alternatives} and {diagrams}"
                        ),
                    ));
                }
            }
            // The TeX form reads these attributes. An unknown one would be
            // dropped without notice.
            "mo" => {
                MoAttributes::parse(node).map_err(|error| (node, error))?;
            }
            // The TeX form writes an `mtext` in text mode, which strict KaTeX
            // accepts only for some characters. See `is_text_mode_character`.
            "mtext" => {
                if let Some(character) = raw_text(node).chars().find(|character| {
                    !is_xml_space(*character) && !is_text_mode_character(*character)
                }) {
                    return Err((
                        node,
                        format!(
                            "<mtext> holds {character:?} (U+{:04X}), which TeX text mode does not carry in every engine",
                            u32::from(character)
                        ),
                    ));
                }
            }
            "mmlmath"
                if !node.parent_element().is_some_and(|parent| {
                    matches!(
                        parent.tag_name().name(),
                        "para" | "example" | "interlinear-gloss"
                    )
                }) =>
            {
                return Err((node, "block math in an inline context".to_owned()));
            }
            "interlinear-gloss" | "interlinear-gloss-itemized" => {
                let allowed: &[&str] = if name == "interlinear-gloss" {
                    &["jbo", "jbophrase", "gloss", "mmlmath", "natlang", "para"]
                } else {
                    &["jbo", "gloss", "natlang", "comment"]
                };
                if let Some(line) = interlinear_line_elements(node)
                    .into_iter()
                    .find(|line| !allowed.contains(&line.tag_name().name()))
                {
                    return Err((
                        line,
                        format!("<{}> is not a line of <{name}>", line.tag_name().name()),
                    ));
                }
                if name == "interlinear-gloss" {
                    check_interlinear_widths(node)?;
                    if !continues_previous_gloss(node) {
                        reflow_gloss_run(&gloss_run(node))?;
                    } else if node
                        .prev_sibling_element()
                        .is_some_and(|previous| previous.has_tag_name("interlinear-gloss-itemized"))
                    {
                        return Err((
                            node,
                            "a gloss continues an itemized gloss, which the import cannot join"
                                .to_owned(),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    // GitHub Markdown writes inline math as $`…`$, and a backtick in the TeX
    // would end that form early. No other inline form is safe on GitHub, so
    // the import refuses such a formula. TeX text mode also reads a backtick
    // as an opening quote mark. This runs after the loop above, because the
    // TeX writer requires the markup that the loop checks.
    for node in root.descendants().filter(Node::is_element) {
        let display = match node.tag_name().name() {
            "mmlmath" => CllMathDisplay::Block,
            "mmlinlinemath" => CllMathDisplay::Inline,
            _ => continue,
        };
        if render_math_node(node, display).latex.contains('`') {
            return Err((
                node,
                "the TeX form of the formula holds a backtick, which GitHub inline math cannot carry"
                    .to_owned(),
            ));
        }
    }
    Ok(())
}

/// The role of a `phrase` that states a rule status in its `condition`.
const STATUS_MARK_ROLE: &str = "status-mark";

/// The role of a `textobject` that draws its media object as text.
const TEXT_DIAGRAM_ROLE: &str = "text-diagram";

/// The element's own `xml:lang`.
#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn xml_lang<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
}

/// The element's own `xml:lang` as a typed language. The chapter check has
/// already rejected a malformed tag.
#[requires(node.is_element())]
#[ensures(ret.as_ref().map(CllLanguage::as_str) == xml_lang(node))]
pub(crate) fn element_language(node: Node<'_, '_>) -> Option<CllLanguage> {
    xml_lang(node).map(|tag| {
        CllLanguage::parse(tag).expect("language tags are checked before chapter import")
    })
}

#[requires(root.is_element())]
#[requires(!source_path.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|(chapter, ..)| chapter.division == division) || ret.is_err())]
fn parse_chapter(
    root: Node<'_, '_>,
    division: CllDivision,
    source_path: &str,
    readings: &mut search::ImportReadings,
) -> Result<
    (
        CllChapter,
        Vec<CllSection>,
        Vec<CllExample>,
        Vec<(String, CllAnchor)>,
        Vec<PendingIndexEntry>,
    ),
    CllError,
> {
    // Every vendored division carries an `xml:id` and a title; the fallbacks
    // below only keep a malformed division addressable, and never invent a
    // designation the book does not use.
    let chapter_id = xml_id(root).unwrap_or_else(|| match division.chapter_number() {
        Some(number) => format!("chapter-{number}"),
        None => format!("appendix-{}", source_path.trim_end_matches(".xml")),
    });
    let title_node = child_element(root, "title");
    let chapter_title = title_node
        .map(visible_text)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| match division.chapter_number() {
            Some(number) => format!("Chapter {number}"),
            None => chapter_id.clone(),
        });
    let mut prelude_blocks = Vec::new();
    let mut sections = Vec::new();
    let mut examples = Vec::new();
    let mut anchors = Vec::new();
    let mut index_entries = Vec::new();
    let mut root_section_ids = Vec::new();
    let mut section_index = 0usize;
    let mut section_ids = HashMap::new();
    collect_section_ids(root, &chapter_id, &mut section_ids);
    let mut parse_state = BlockParseState {
        readings,
        chapter_example_counter: 0,
        section_ids,
    };
    let has_sections = root
        .children()
        .any(|child| child.is_element() && child.has_tag_name("section"));

    if let Some(title_node) = title_node {
        collect_child_anchors(
            title_node,
            &chapter_id,
            &cll_numbered_title(division.chapter_number(), &chapter_title),
            &mut anchors,
        );
    }

    if has_sections {
        // Content outside every section - the chapter illustration, and the
        // front matter the appendices open with - belongs to the chapter, but
        // the reader only ever meets it at the top of the chapter's first
        // section. Parsing it with that section's context is therefore not a
        // convenience: every anchor, example, and index entry it contributes
        // has to name the page it is actually displayed on, and it has to go
        // through the same block pipeline as section content so that
        // cross-references, lists, and inline markup survive.
        let prelude_context = SectionParseContext {
            chapter_id: chapter_id.clone(),
            division,
            section_id: root
                .children()
                .find(|child| child.has_tag_name("section"))
                .map(|section| parse_state.section_ids[&section.id()].clone())
                .expect("the chapter has sections"),
            section_number: division.section_number(
                NonZeroUsize::new(1).expect("the first section is counted from one"),
            ),
            section_title: chapter_title.clone(),
            source_path: source_path.to_owned(),
        };
        // Index terms come from every non-section child, not from the nodes
        // that survive block parsing: an `<indexterm>` carries no visible text,
        // so it is filtered out of `prelude_nodes` below, and a term written as
        // a direct child of the chapter would be lost if the two lists were the
        // same one. This mirrors `parse_section`, which scans every child of
        // its section, including the title, except its subsections.
        index_entries.extend(index_entries_in(
            &root
                .children()
                .filter(|child| child.is_element() && !child.has_tag_name("section"))
                .collect::<Vec<_>>(),
            &prelude_context.section_id,
        ));
        let prelude_nodes = root
            .children()
            .filter(|child| {
                child.is_text()
                    || (child.is_element()
                        && !child.has_tag_name("title")
                        && !child.has_tag_name("section")
                        && !child.has_tag_name("indexterm"))
            })
            .collect::<Vec<_>>();
        prelude_blocks = parse_blocks_from_nodes(
            &prelude_nodes,
            &prelude_context,
            AnchorMode::TopLevel,
            &mut parse_state,
            &mut examples,
            &mut anchors,
        );

        for child in root
            .children()
            .filter(|child| child.is_element() && child.has_tag_name("section"))
        {
            section_index += 1;
            let index =
                NonZeroUsize::new(section_index).expect("section indexes are counted from one");
            let parsed = parse_section(
                child,
                new!(SectionPlacement {
                    chapter_id: &chapter_id,
                    division: division,
                    number: division.section_number(index),
                    parent_section_id: None,
                }),
                source_path,
                &mut parse_state,
            )?;
            let parsed = parsed.into_data();
            root_section_ids.push(parsed.section_id);
            examples.extend(parsed.examples);
            anchors.extend(parsed.anchors);
            index_entries.extend(parsed.index_entries);
            sections.extend(parsed.sections);
        }
    } else {
        let parsed = parse_sectionless_chapter(
            root,
            &chapter_id,
            division,
            &chapter_title,
            title_inlines(title_node, &chapter_title),
            source_path,
            &mut parse_state,
        );
        root_section_ids.push(parsed.0.section_id.clone());
        examples.extend(parsed.1);
        anchors.extend(parsed.2);
        index_entries.extend(parsed.3);
        sections.push(parsed.0);
    }

    anchors.push((
        chapter_id.clone(),
        new!(CllAnchor {
            section_id: root_section_ids
                .first()
                .cloned()
                .unwrap_or_else(|| chapter_id.clone()),
            label: division.xref_label(&chapter_title),
        }),
    ));

    Ok((
        new!(CllChapter {
            chapter_id,
            division,
            chapter_title,
            root_section_ids,
            prelude_blocks,
        }),
        sections,
        examples,
        anchors,
        index_entries,
    ))
}

#[requires(root.is_element())]
#[requires(!chapter_id.is_empty())]
#[requires(!chapter_title.is_empty())]
#[requires(!source_path.is_empty())]
#[ensures(ret.0.division == division)]
#[ensures(ret.0.section_id == chapter_id)]
fn parse_sectionless_chapter(
    root: Node<'_, '_>,
    chapter_id: &str,
    division: CllDivision,
    chapter_title: &str,
    chapter_title_inlines: Vec<CllInline>,
    source_path: &str,
    parse_state: &mut BlockParseState<'_>,
) -> (
    CllSection,
    Vec<CllExample>,
    Vec<(String, CllAnchor)>,
    Vec<PendingIndexEntry>,
) {
    let section_number = division.whole_chapter_number();
    let context = SectionParseContext {
        chapter_id: chapter_id.to_owned(),
        division,
        section_id: chapter_id.to_owned(),
        section_number,
        section_title: chapter_title.to_owned(),
        source_path: source_path.to_owned(),
    };
    let mut examples = Vec::new();
    let mut anchors = Vec::new();
    let index_entries = index_entries_in(&[root], chapter_id);
    let content_nodes = root
        .children()
        .filter(|child| {
            child.is_text()
                || (child.is_element()
                    && !child.has_tag_name("title")
                    && !child.has_tag_name("indexterm"))
        })
        .collect::<Vec<_>>();
    let blocks = parse_blocks_from_nodes(
        &content_nodes,
        &context,
        AnchorMode::TopLevel,
        parse_state,
        &mut examples,
        &mut anchors,
    );
    anchors.push((
        chapter_id.to_owned(),
        new!(CllAnchor {
            section_id: chapter_id.to_owned(),
            label: cll_numbered_title(section_number, chapter_title),
        }),
    ));

    (
        new!(CllSection {
            section_id: chapter_id.to_owned(),
            chapter_id: chapter_id.to_owned(),
            division,
            number: section_number,
            title: chapter_title.to_owned(),
            title_inlines: chapter_title_inlines,
            parent_section_id: None,
            child_section_ids: Vec::new(),
            blocks,
            source_path: source_path.to_owned(),
            plain_text: String::new(),
        }),
        examples,
        anchors,
        index_entries,
    )
}

/// Where a `<section>` sits in the book: its chapter, the number the book
/// prints for it, and its parent when it is a subsection.
#[invariant(!chapter_id.is_empty())]
#[invariant(parent_section_id.is_none_or(|parent| !parent.is_empty()))]
#[invariant(
    number.is_none_or(|number| Some(number.chapter()) == division.chapter_number()),
    "a section number names the section's own chapter"
)]
#[derive(Debug, Clone)]
struct SectionPlacement<'a> {
    chapter_id: &'a str,
    division: CllDivision,
    number: Option<CllSectionNumber>,
    parent_section_id: Option<&'a str>,
}

/// A parsed `<section>` with its subsections: `sections` lists the section
/// itself first and then its subsections in document order, which is the
/// order the book reads them in.
#[invariant(sections.first().is_some_and(|section| section.section_id == *section_id))]
#[derive(Debug)]
struct ParsedSection {
    section_id: String,
    sections: Vec<CllSection>,
    examples: Vec<CllExample>,
    anchors: Vec<(String, CllAnchor)>,
    index_entries: Vec<PendingIndexEntry>,
}

/// Parse a `<section>` and, recursively, the `<section>`s nested in it.
///
/// A subsection is a section of its own, linked to its parent through
/// `parent_section_id` and `child_section_ids`, rather than content flattened
/// into the parent: it has its own title, anchors and number (`21.2.4`), and
/// cross-references target it by id. The book nests one level deep, so a
/// subsection that itself contains sections is rejected instead of numbered
/// by guesswork.
#[requires(section_node.is_element())]
#[requires(parse_state.section_ids.get(&section_node.id()).is_some_and(|id| !id.is_empty()))]
#[ensures(ret.as_ref().is_ok_and(|parsed| parsed.sections.iter().all(|section| {
    section.division == old(placement.division)
})) || ret.is_err())]
#[ensures(ret.as_ref().is_ok_and(|parsed| {
    parsed.sections[0].number == old(placement.number)
        && parsed.sections[0].parent_section_id.as_deref() == old(placement.parent_section_id)
        && parsed.sections[1..].iter().all(|child| {
            child.parent_section_id.as_ref() == Some(&parsed.section_id)
        })
}) || ret.is_err())]
fn parse_section(
    section_node: Node<'_, '_>,
    placement: SectionPlacement<'_>,
    source_path: &str,
    parse_state: &mut BlockParseState<'_>,
) -> Result<ParsedSection, CllError> {
    let data!(SectionPlacement {
        chapter_id,
        division,
        number: section_number,
        parent_section_id,
    }) = placement.into_data();
    let section_id = parse_state.section_ids[&section_node.id()].clone();
    let title_node = child_element(section_node, "title");
    let section_title = title_node
        .map(visible_text)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| match section_number {
            Some(section_number) => format!("Section {section_number}"),
            None => section_id.clone(),
        });
    let section_title_fallback = section_title.clone();
    let context = SectionParseContext {
        chapter_id: chapter_id.to_owned(),
        division,
        section_id: section_id.clone(),
        section_number,
        section_title: section_title.clone(),
        source_path: source_path.to_owned(),
    };
    let mut examples = Vec::new();
    let mut anchors = Vec::new();

    if let Some(title_node) = title_node {
        collect_child_anchors(
            title_node,
            &section_id,
            &cll_numbered_title(section_number, &section_title),
            &mut anchors,
        );
    }
    let child_section_nodes = section_node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("section"))
        .collect::<Vec<_>>();
    if parent_section_id.is_some() && !child_section_nodes.is_empty() {
        return Err(CllError::Parse(format!(
            "section `{section_id}` in {source_path} nests sections two levels deep, \
             which the book's numbering does not cover"
        )));
    }
    // Index terms belong to the section whose page shows them, so a
    // subsection's terms are collected by the subsection, not by its parent.
    let mut index_entries = index_entries_in(
        &section_node
            .children()
            .filter(|child| !(child.is_element() && child.has_tag_name("section")))
            .collect::<Vec<_>>(),
        &section_id,
    );

    let content_nodes = section_node
        .children()
        .filter(|child| {
            child.is_text()
                || (child.is_element()
                    && !child.has_tag_name("title")
                    && !child.has_tag_name("indexterm")
                    && !child.has_tag_name("explains")
                    && !child.has_tag_name("section"))
        })
        .collect::<Vec<_>>();
    let blocks = parse_blocks_from_nodes(
        &content_nodes,
        &context,
        AnchorMode::TopLevel,
        parse_state,
        &mut examples,
        &mut anchors,
    );
    anchors.push((
        section_id.clone(),
        new!(CllAnchor {
            section_id: section_id.clone(),
            label: cll_numbered_title(section_number, &section_title),
        }),
    ));

    let mut child_section_ids = Vec::new();
    let mut subsections = Vec::new();
    for (position, child) in child_section_nodes.into_iter().enumerate() {
        let index = NonZeroUsize::new(position + 1).expect("subsections are counted from one");
        let parsed = parse_section(
            child,
            new!(SectionPlacement {
                chapter_id: chapter_id,
                division: division,
                number: section_number.and_then(|number| number.subsection(index)),
                parent_section_id: Some(section_id.as_str()),
            }),
            source_path,
            parse_state,
        )?;
        let parsed = parsed.into_data();
        child_section_ids.push(parsed.section_id);
        subsections.extend(parsed.sections);
        examples.extend(parsed.examples);
        anchors.extend(parsed.anchors);
        index_entries.extend(parsed.index_entries);
    }

    let mut sections = vec![new!(CllSection {
        section_id: section_id.clone(),
        chapter_id: chapter_id.to_owned(),
        division: division,
        number: section_number,
        title: section_title,
        title_inlines: title_inlines(title_node, &section_title_fallback),
        parent_section_id: parent_section_id.map(str::to_owned),
        child_section_ids: child_section_ids,
        blocks: blocks,
        source_path: source_path.to_owned(),
        plain_text: String::new(),
    })];
    sections.extend(subsections);
    Ok(new!(ParsedSection {
        section_id: section_id,
        sections: sections,
        examples: examples,
        anchors: anchors,
        index_entries: index_entries,
    }))
}

/// Every index term under `containers`, each container included in its own
/// scan. Terms are collected from the source containers rather than from the
/// blocks those containers render into: an `<indexterm>` carries no visible
/// text of its own, so it never survives block parsing, and scanning only the
/// nodes that do survive would silently drop a term written as a direct child.
#[requires(!section_id.is_empty())]
#[ensures(ret.iter().all(|entry| entry.section_id == section_id))]
fn index_entries_in(containers: &[Node<'_, '_>], section_id: &str) -> Vec<PendingIndexEntry> {
    containers
        .iter()
        .flat_map(|container| container.descendants())
        .filter(|node| node.is_element() && node.has_tag_name("indexterm"))
        .filter_map(|indexterm| {
            let terms = ["primary", "secondary", "tertiary"]
                .iter()
                .filter_map(|name| child_element(indexterm, name))
                .filter_map(index_term)
                .collect::<Vec<_>>();
            let path = (!terms.is_empty()).then(|| new!(CllIndexPath { terms }))?;
            let see = child_element(indexterm, "see")
                .and_then(index_term)
                .map(|term| new!(CllIndexPath { terms: vec![term] }));
            Some(PendingIndexEntry {
                path,
                see,
                section_id: section_id.to_owned(),
            })
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn parse_blocks_from_nodes(
    nodes: &[Node<'_, '_>],
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Vec<CllBlock> {
    let mut blocks = Vec::new();
    let mut inline_nodes = Vec::new();
    for node in nodes {
        if node.is_element() && is_display_none_element(*node) {
            flush_inline_nodes_as_paragraph(&mut blocks, &mut inline_nodes, None, None, None);
            continue;
        }
        if node.is_element() && is_block_element(*node) {
            flush_inline_nodes_as_paragraph(&mut blocks, &mut inline_nodes, None, None, None);
            blocks.extend(parse_block(
                *node,
                context,
                anchor_mode,
                parse_state,
                examples,
                anchors,
            ));
        } else if node.is_text() || node.is_element() {
            inline_nodes.push(*node);
        }
    }
    flush_inline_nodes_as_paragraph(&mut blocks, &mut inline_nodes, None, None, None);
    blocks
}

#[requires(node.is_element() && is_block_element(node))]
#[ensures(true)]
pub(crate) fn parse_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Vec<CllBlock> {
    if node.has_tag_name("para") {
        return parse_paragraph_blocks(node, context, anchor_mode, parse_state, examples, anchors);
    }
    if node.has_tag_name("itemizedlist") || node.has_tag_name("orderedlist") {
        return parse_list_block(node, context, parse_state, examples, anchors)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("simplelist") {
        return parse_simple_list_block(node).into_iter().collect();
    }
    if node.has_tag_name("example") {
        return parse_example_block(node, context, parse_state, examples, anchors)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("informaltable") || node.has_tag_name("table") {
        return parse_table_block(node, context, parse_state, examples, anchors)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("mediaobject") {
        let block = parse_media_block(node);
        // A link in the book can point at a figure: chapter 1 links to the
        // picture of each chapter. The figure's id is then a place in the
        // section, the same as an anchor. Its label is the figure's title, or
        // the alternative text when it has no title, which is how a reader
        // without the image knows the figure.
        if let Some(CllBlock::Media {
            id: Some(id),
            title,
            alt,
            ..
        }) = &block
        {
            let label = title
                .as_ref()
                .map(|title| inline_plain_text(title))
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| normalized_plain_text(alt));
            if !label.is_empty() {
                anchors.push((
                    id.clone(),
                    new!(CllAnchor {
                        section_id: context.section_id.clone(),
                        label,
                    }),
                ));
            }
        }
        return block.into_iter().collect();
    }
    if node.has_tag_name("literallayout") {
        let text = preformatted_text(&raw_text(node));
        return (!text.is_empty())
            .then_some(CllBlock::Code {
                language: attr_string(node, "language"),
                text,
            })
            .into_iter()
            .collect();
    }
    if node.has_tag_name("variablelist") {
        return parse_variable_list_block(node, context, parse_state, examples, anchors)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("bridgehead") {
        let mut inlines = parse_inlines(node);
        let title = inline_plain_text(&inlines);
        let anchor = first_anchor(node);
        // The anchor of a bridgehead names the heading, and links in the
        // book point at it (the selma'o catalog in chapter 20 links each
        // selma'o to its entry). A link to it shows the anchor's `xreflabel`,
        // as in the book's DocBook build.
        if !title.is_empty()
            && let Some((anchor_id, anchor)) =
                anchor.and_then(|anchor| Some((xml_id(anchor)?, anchor)))
        {
            anchors.push((
                anchor_id,
                new!(CllAnchor {
                    section_id: context.section_id.clone(),
                    label: attr_string(anchor, "xreflabel").unwrap_or_else(|| title.clone()),
                }),
            ));
        }
        let id = anchor
            .and_then(xml_id)
            .or_else(|| block_anchor_id_for("heading", anchor_mode, context, node));
        inlines.retain(|inline| !matches!(inline, CllInline::Anchor { .. }));
        return (!title.is_empty())
            .then_some(CllBlock::Heading {
                id,
                level: 3,
                title,
                inlines,
            })
            .into_iter()
            .collect();
    }
    if node.has_tag_name("mmlmath") {
        let rendered = render_math_node(node, CllMathDisplay::Block).into_data();
        return Some(CllBlock::DisplayMath {
            id: block_anchor_id_for("math", anchor_mode, context, node),
            text: rendered.text,
            latex: rendered.latex,
            markup: rendered.markup,
        })
        .into_iter()
        .collect();
    }
    if node.has_tag_name("blockquote") {
        let blocks = parse_blocks_from_nodes(
            &node.children().collect::<Vec<_>>(),
            context,
            AnchorMode::Nested,
            parse_state,
            examples,
            anchors,
        );
        return (!blocks.is_empty())
            .then_some(CllBlock::BlockQuote {
                id: block_anchor_id_for("quote", anchor_mode, context, node),
                blocks,
            })
            .into_iter()
            .collect();
    }
    if node.has_tag_name("definition") || node.has_tag_name("grammar-template") {
        let body = parse_inlines(node);
        return (!body.is_empty())
            .then_some(if node.has_tag_name("definition") {
                CllBlock::Definition {
                    id: block_anchor_id_for("definition", anchor_mode, context, node),
                    body,
                }
            } else {
                CllBlock::GrammarTemplate {
                    id: block_anchor_id_for("grammar-template", anchor_mode, context, node),
                    body,
                }
            })
            .into_iter()
            .collect();
    }
    if node.has_tag_name("interlinear-gloss") {
        // A gloss that continues the gloss before it is part of the block of
        // that gloss.
        if continues_previous_gloss(node) {
            return Vec::new();
        }
        return parse_interlinear_gloss_block(&gloss_run(node), context, anchor_mode)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("interlinear-gloss-itemized") {
        return parse_interlinear_gloss_itemized_block(node, context, anchor_mode)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("cmavo-list") {
        return parse_cmavo_list_block(node, context, anchor_mode)
            .into_iter()
            .collect();
    }
    if node.has_tag_name("lojbanization") {
        return parse_lojbanization_block(node, context, anchor_mode)
            .into_iter()
            .collect();
    }
    assert!(
        node.has_tag_name("lujvo-making"),
        "every element that is_block_element accepts has a handler above"
    );
    parse_lujvo_making_block(node, context, anchor_mode)
        .into_iter()
        .collect()
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn parse_paragraph_blocks(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Vec<CllBlock> {
    let mut blocks = Vec::new();
    let mut inline_nodes = Vec::new();
    let mut paragraph_anchor_id = paragraph_anchor_id_for(anchor_mode, context, node);
    let paragraph_role = paragraph_role(node);
    let paragraph_language = element_language(node);
    // An `<anchor>` in a paragraph marks a place in this section that links
    // and references can name. The book keeps old section ids this way when
    // it merges sections (`section-dialects-grabbag` in chapter 22).
    collect_child_anchors(
        node,
        &context.section_id,
        &cll_numbered_title(context.section_number, &context.section_title),
        anchors,
    );
    for child in node.children() {
        if child.is_element() && is_block_element(child) {
            flush_inline_nodes_as_paragraph(
                &mut blocks,
                &mut inline_nodes,
                paragraph_anchor_id.take(),
                paragraph_role.clone(),
                paragraph_language.clone(),
            );
            blocks.extend(parse_block(
                child,
                context,
                AnchorMode::Nested,
                parse_state,
                examples,
                anchors,
            ));
        } else if child.is_text()
            || (child.is_element()
                && !child.has_tag_name("title")
                && !child.has_tag_name("indexterm"))
        {
            inline_nodes.push(child);
        }
    }
    flush_inline_nodes_as_paragraph(
        &mut blocks,
        &mut inline_nodes,
        paragraph_anchor_id.take(),
        paragraph_role,
        paragraph_language,
    );
    blocks
}

#[requires(true)]
#[ensures(inline_nodes.is_empty())]
fn flush_inline_nodes_as_paragraph(
    blocks: &mut Vec<CllBlock>,
    inline_nodes: &mut Vec<Node<'_, '_>>,
    anchor_id: Option<String>,
    role: Option<CllParagraphRole>,
    language: Option<CllLanguage>,
) {
    if inline_nodes.is_empty() {
        return;
    }
    let inlines = trim_inline_runs(parse_inline_nodes(inline_nodes));
    inline_nodes.clear();
    let text = inline_plain_text(&inlines);
    if !text.is_empty() {
        blocks.push(CllBlock::Paragraph {
            anchor_id,
            role,
            language,
            inlines,
            text,
        });
    }
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_list_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Option<CllBlock> {
    let items = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("listitem"))
        .map(|item| {
            parse_blocks_from_nodes(
                &non_title_child_nodes(item),
                context,
                AnchorMode::Nested,
                parse_state,
                examples,
                anchors,
            )
        })
        .filter(|blocks| !blocks.is_empty())
        .collect::<Vec<_>>();
    (!items.is_empty()).then_some(CllBlock::List {
        ordered: node.has_tag_name("orderedlist"),
        items,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_simple_list_block(node: Node<'_, '_>) -> Option<CllBlock> {
    let member_bodies = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("member"))
        .map(parse_inlines)
        .map(trim_inline_runs)
        .filter(|body| !body.is_empty())
        .collect::<Vec<_>>();
    if member_bodies.is_empty() {
        return None;
    }
    let columns = attr_usize(node, "columns").unwrap_or(1).max(1);
    let orientation = match attr_string(node, "type").as_deref() {
        Some("horiz") => CllSimpleListOrientation::Horizontal,
        _ => CllSimpleListOrientation::Vertical,
    };
    let rows = match orientation {
        CllSimpleListOrientation::Horizontal => simple_list_rows_horizontal(columns, member_bodies),
        CllSimpleListOrientation::Vertical => simple_list_rows_vertical(columns, member_bodies),
    };
    Some(CllBlock::SimpleListTable {
        id: xml_id(node),
        orientation,
        rows,
    })
}

#[requires(columns > 0)]
#[ensures(true)]
fn simple_list_rows_horizontal(
    columns: usize,
    members: Vec<Vec<CllInline>>,
) -> Vec<Vec<Option<Vec<CllInline>>>> {
    members
        .chunks(columns)
        .map(|chunk| chunk.iter().cloned().map(Some).collect())
        .collect()
}

#[requires(columns > 0)]
#[ensures(true)]
fn simple_list_rows_vertical(
    columns: usize,
    members: Vec<Vec<CllInline>>,
) -> Vec<Vec<Option<Vec<CllInline>>>> {
    let row_count = members.len().div_ceil(columns).max(1);
    (0..row_count)
        .map(|row_index| {
            (0..columns)
                .map(|column_index| members.get(row_index + column_index * row_count).cloned())
                .collect()
        })
        .collect()
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_example_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Option<CllBlock> {
    parse_state.chapter_example_counter += 1;
    // Numbered chapters number their examples `chapter.position`; an appendix
    // has no number to qualify with, so its examples are numbered by position
    // within the appendix, exactly as the book's own formatter would.
    let example_number = match context.division.chapter_number() {
        Some(chapter_number) => {
            format!("{chapter_number}.{}", parse_state.chapter_example_counter)
        }
        None => parse_state.chapter_example_counter.to_string(),
    };
    let display_label = format!("Example {example_number}");
    let xml_id = xml_id(node);
    let title_node = child_element(node, "title");
    let explicit_title = title_node
        .map(visible_text)
        .filter(|value| !value.is_empty());
    let title_anchor = title_node.and_then(first_anchor).and_then(self::xml_id);
    let anchor_id = title_anchor.or(xml_id.clone()).unwrap_or_else(|| {
        format!(
            "{}-example-{}",
            context.section_id, parse_state.chapter_example_counter
        )
    });
    let mut nested_examples = Vec::new();
    let mut blocks = parse_blocks_from_nodes(
        &non_title_child_nodes(node),
        context,
        AnchorMode::Nested,
        parse_state,
        &mut nested_examples,
        anchors,
    );
    examples.extend(nested_examples);
    let mut lines = parse_example_lines(node);
    if lines.is_empty() {
        lines = parse_plain_example_lines(node);
    }
    // The Lojban text of the example leaves out comments. Every other text
    // shows each line as the book prints it, comment included.
    let lojban = example_lojban_text(&lines);
    let gloss_en = lines
        .iter()
        .find(|line| line.kind == CllExampleLineKind::Gloss)
        .map(|line| line.display_text().into_owned());
    let translation_en = lines
        .iter()
        .find(|line| line.kind == CllExampleLineKind::Natlang)
        .map(|line| line.display_text().into_owned());
    let shown_text = if lines.is_empty() {
        visible_text(node)
    } else {
        lines
            .iter()
            .map(CllExampleLine::display_text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    // The plain text is search text and embedding input. It writes U+00A0
    // as an ordinary space, line by line, so that lines stay apart.
    let plain_text = shown_text
        .split('\n')
        .map(plain_text_projection)
        .collect::<Vec<_>>()
        .join("\n");
    if blocks.is_empty() && !is_all_xml_space(&shown_text) {
        blocks.push(CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: None,
            inlines: vec![CllInline::Text(shown_text)],
            text: plain_text_projection(&plain_text),
        });
    }
    let mut tags = example_words(node, parse_state.readings);
    crate::word_links::WordLinks::example(&parse_state.readings.table, &mut blocks, &mut tags);
    parse_state
        .readings
        .examples
        .insert(anchor_id.clone(), tags);
    let example = new!(CllExample {
        reference: new!(CllReference {
            division: context.division,
            section_number: context.section_number,
            section_id: context.section_id.clone(),
            example_number: Some(example_number),
            example_id: Some(anchor_id.clone()),
            source_path: context.source_path.clone(),
        }),
        label: display_label.clone(),
        anchor_id: anchor_id.clone(),
        title: explicit_title,
        parse_href: collect_jbo_snippet(&[node]).and_then(|snippet| jbo_parse_href(&snippet)),
        blocks,
        lojban,
        gloss_en,
        translation_en,
        lines,
        plain_text,
    });
    anchors.push((
        anchor_id.clone(),
        new!(CllAnchor {
            section_id: context.section_id.clone(),
            label: display_label.clone(),
        }),
    ));
    if let Some(xml_id) = xml_id {
        anchors.push((
            xml_id,
            new!(CllAnchor {
                section_id: context.section_id.clone(),
                label: display_label,
            }),
        ));
    }
    examples.push(example);
    Some(CllBlock::Example {
        example_id: anchor_id,
    })
}

#[requires(node.is_element())]
#[ensures(
    ret.as_ref().is_none_or(|block| matches!(
        block,
        CllBlock::Table { header_rows, body_rows, .. } if !header_rows.is_empty() || !body_rows.is_empty()
    )),
    "a table imports as a table with rows, or not at all"
)]
#[ensures(
    !declares_populated_header_row(node)
        || ret.as_ref().is_some_and(|block| matches!(
            block,
            CllBlock::Table { header_rows, .. } if !header_rows.is_empty()
        )),
    "a `thead` holding at least one cell always imports as header rows: resolving the two row areas under different nodes used to drop them silently"
)]
fn parse_table_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Option<CllBlock> {
    let source = table_row_area_root(node);
    let header_rows = child_element(source, "thead")
        .map(|thead| {
            parse_table_rows(
                thead,
                CllTableRowArea::Header,
                context,
                parse_state,
                examples,
                anchors,
            )
        })
        .unwrap_or_default();
    let tbody_rows = child_element(source, "tbody")
        .map(|tbody| {
            parse_table_rows(
                tbody,
                CllTableRowArea::Body,
                context,
                parse_state,
                examples,
                anchors,
            )
        })
        .unwrap_or_default();
    let body_rows = if tbody_rows.is_empty() {
        parse_table_rows(
            source,
            CllTableRowArea::Body,
            context,
            parse_state,
            examples,
            anchors,
        )
    } else {
        tbody_rows
    };
    let caption = child_element(node, "caption")
        .or_else(|| child_element(node, "title"))
        .map(parse_inlines)
        .map(trim_inline_runs)
        .filter(|inlines| !inlines.is_empty());
    if header_rows.is_empty() && body_rows.is_empty() {
        return None;
    }
    let mut classes: Vec<String> = attr_string(node, "class")
        .map(|value| split_xml_space(&value).map(str::to_owned).collect())
        .unwrap_or_default();
    if table_is_simple_list_chart(&header_rows, &body_rows)
        && !classes.iter().any(|class| class == "simplelist-chart")
    {
        classes.push("simplelist-chart".to_owned());
    }
    Some(CllBlock::Table {
        id: block_anchor_id_for("table", AnchorMode::TopLevel, context, node),
        caption,
        header_rows,
        body_rows,
        classes,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_table_rows(
    node: Node<'_, '_>,
    area: CllTableRowArea,
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Vec<Vec<CllTableCell>> {
    let rows = node
        .children()
        .filter(|row| row.is_element() && (row.has_tag_name("row") || row.has_tag_name("tr")))
        .collect::<Vec<_>>();
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            parse_table_row(
                *row,
                area,
                index + 1,
                &rows,
                context,
                parse_state,
                examples,
                anchors,
            )
        })
        .filter(|row| !row.is_empty())
        .collect()
}

/// The node whose children hold a table's `thead` and `tbody`. DocBook wraps
/// the row areas in `tgroup`; the vendored sources also use the HTML shape,
/// where both are direct children of the table. Both areas must be resolved
/// under this one node - descending into `tbody` to look for `thead` would hide
/// a sibling header and silently drop the table's header row.
#[requires(node.is_element())]
#[ensures(ret == node || ret.parent() == Some(node))]
fn table_row_area_root<'a, 'input>(node: Node<'a, 'input>) -> Node<'a, 'input> {
    child_element(node, "tgroup").unwrap_or(node)
}

/// Whether the source table declares a header row carrying at least one cell.
///
/// This deliberately does **not** go through `table_row_area_root`: it is the
/// antecedent of `parse_table_block`'s postcondition, and a postcondition that
/// resolved the header the same way the implementation does would restate the
/// implementation instead of constraining it - reintroducing the resolver bug
/// would then leave the contract silently vacuous. So it looks for a `thead`
/// in both places the vendored sources put one, directly under the table and
/// inside a DocBook `tgroup`, and asks the question the importer must answer.
#[requires(node.is_element())]
#[ensures(true)]
fn declares_populated_header_row(node: Node<'_, '_>) -> bool {
    node.children()
        .chain(
            child_element(node, "tgroup")
                .into_iter()
                .flat_map(|tgroup| tgroup.children()),
        )
        .filter(|child| child.is_element() && child.has_tag_name("thead"))
        .flat_map(|thead| thead.children())
        .filter(|row| row.is_element() && (row.has_tag_name("row") || row.has_tag_name("tr")))
        .any(|row| row.children().any(is_table_cell))
}

/// The cell elements of a table row, in the DocBook (`entry`) and HTML
/// (`td`/`th`) spellings the vendored sources mix.
#[requires(true)]
#[ensures(ret == (cell.is_element() && (cell.has_tag_name("entry") || cell.has_tag_name("td") || cell.has_tag_name("th"))))]
fn is_table_cell(cell: Node<'_, '_>) -> bool {
    cell.is_element()
        && (cell.has_tag_name("entry") || cell.has_tag_name("td") || cell.has_tag_name("th"))
}

#[requires(row.is_element())]
#[ensures(true)]
fn parse_table_row(
    row: Node<'_, '_>,
    area: CllTableRowArea,
    row_index: usize,
    area_rows: &[Node<'_, '_>],
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Vec<CllTableCell> {
    row.children()
        .filter(|cell| is_table_cell(*cell))
        .enumerate()
        .map(|(cell_index, cell)| {
            let mut blocks = parse_blocks_from_nodes(
                &cell.children().collect::<Vec<_>>(),
                context,
                AnchorMode::Nested,
                parse_state,
                examples,
                anchors,
            );
            if blocks.is_empty() {
                let text = visible_text(cell);
                if !text.is_empty() {
                    blocks.push(CllBlock::Paragraph {
                        anchor_id: None,
                        role: None,
                        language: None,
                        inlines: vec![CllInline::Text(text.clone())],
                        text,
                    });
                }
            }
            let parse_info =
                chrestomathy_parse_info(context, area, row_index, area_rows, cell_index, cell);
            let data!(CllChrestomathyParseInfo {
                parse_href,
                parse_group,
            }) = parse_info.into_data();
            new!(CllTableCell {
                language: element_language(cell),
                blocks,
                col_span: attr_usize(cell, "colspan"),
                row_span: attr_usize(cell, "rowspan"),
                parse_href,
                parse_group,
            })
        })
        .collect()
}

#[requires(cell.is_element())]
#[requires(row_index > 0)]
#[ensures(ret.parse_href.as_ref().is_none_or(|href| href.starts_with("../gentufa?text=")))]
fn chrestomathy_parse_info(
    context: &SectionParseContext,
    area: CllTableRowArea,
    row_index: usize,
    area_rows: &[Node<'_, '_>],
    cell_index: usize,
    cell: Node<'_, '_>,
) -> CllChrestomathyParseInfo {
    if context.chapter_id != cll_import_metadata().chrestomathy_chapter_id
        || cell_index != 0
        || !is_table_cell(cell)
    {
        return new!(CllChrestomathyParseInfo {
            parse_href: None,
            parse_group: None,
        });
    }
    let Some(metadata) = chrestomathy_section_metadata(&context.section_id) else {
        return new!(CllChrestomathyParseInfo {
            parse_href: None,
            parse_group: None,
        });
    };
    let Some((group_index, group_rows)) =
        chrestomathy_group_containing_row(metadata, area, row_index)
    else {
        return new!(CllChrestomathyParseInfo {
            parse_href: None,
            parse_group: None,
        });
    };
    let row_position = group_rows
        .iter()
        .position(|row| *row == row_index)
        .expect("group lookup returns groups containing the requested row");
    let group_id = chrestomathy_group_id(&context.section_id, area, group_index, group_rows);
    let parse_href = (row_position == 0)
        .then(|| chrestomathy_group_text_from_rows(area_rows, group_rows))
        .flatten()
        .and_then(|text| jbo_parse_href(&text));
    new!(CllChrestomathyParseInfo {
        parse_href,
        parse_group: Some(new!(CllTableParseGroup {
            group_id,
            row_count: group_rows.len(),
            row_index: row_position,
        })),
    })
}

#[requires(true)]
#[ensures(!ret.chrestomathy_chapter_id.is_empty())]
pub(crate) fn cll_import_metadata() -> &'static CllImportMetadata {
    CLL_IMPORT_METADATA
        .as_ref()
        .expect("vendor/cll-import-metadata.toml must be valid")
}

#[requires(true)]
#[ensures(!ret.section.is_empty())]
pub(crate) fn chrestomathy_metadata() -> &'static CllChrestomathyMetadata {
    CHRESTOMATHY_METADATA
        .as_ref()
        .expect("vendor/cll-chrestomathy.toml must be valid")
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|metadata| metadata.id == section_id))]
pub(crate) fn chrestomathy_section_metadata(
    section_id: &str,
) -> Option<&'static CllChrestomathySectionMetadata> {
    chrestomathy_metadata()
        .section
        .iter()
        .find(|metadata| metadata.id == section_id)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn chrestomathy_area_groups(
    metadata: &CllChrestomathySectionMetadata,
    area: CllTableRowArea,
) -> &[Vec<usize>] {
    match area {
        CllTableRowArea::Header => &metadata.header_groups,
        CllTableRowArea::Body => &metadata.body_groups,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn chrestomathy_area_no_parse_rows(
    metadata: &CllChrestomathySectionMetadata,
    area: CllTableRowArea,
) -> &[usize] {
    match area {
        CllTableRowArea::Header => &metadata.header_no_parse,
        CllTableRowArea::Body => &metadata.body_no_parse,
    }
}

#[requires(row_index > 0)]
#[ensures(ret.as_ref().is_none_or(|(_, rows)| rows.contains(&row_index)))]
fn chrestomathy_group_containing_row(
    metadata: &CllChrestomathySectionMetadata,
    area: CllTableRowArea,
    row_index: usize,
) -> Option<(usize, &[usize])> {
    chrestomathy_area_groups(metadata, area)
        .iter()
        .enumerate()
        .find(|(_, group)| group.contains(&row_index))
        .map(|(index, group)| (index, group.as_slice()))
}

#[requires(!section_id.is_empty())]
#[requires(!group_rows.is_empty())]
#[ensures(!ret.is_empty())]
pub(crate) fn chrestomathy_group_id(
    section_id: &str,
    area: CllTableRowArea,
    group_index: usize,
    group_rows: &[usize],
) -> String {
    let first = group_rows
        .first()
        .expect("precondition requires non-empty group");
    let last = group_rows
        .last()
        .expect("precondition requires non-empty group");
    format!(
        "{}-{}-{}-{}-{}",
        section_id,
        chrestomathy_area_label(area),
        group_index + 1,
        first,
        last
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn chrestomathy_area_label(area: CllTableRowArea) -> &'static str {
    match area {
        CllTableRowArea::Header => "header",
        CllTableRowArea::Body => "body",
    }
}

#[requires(group_rows.iter().all(|row| *row > 0))]
#[ensures(ret.as_ref().is_none_or(|text| !is_all_xml_space(text)))]
fn chrestomathy_group_text_from_rows(
    area_rows: &[Node<'_, '_>],
    group_rows: &[usize],
) -> Option<String> {
    let mut lines = Vec::new();
    for row_index in group_rows {
        let row = area_rows.get(row_index.checked_sub(1)?)?;
        let text = chrestomathy_source_row_text(*row)?;
        if !is_all_xml_space(&text) {
            lines.push(text);
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[requires(row.is_element())]
#[ensures(ret.as_ref().is_none_or(|text| !is_all_xml_space(text)))]
fn chrestomathy_source_row_text(row: Node<'_, '_>) -> Option<String> {
    row.children()
        .filter(|cell| is_table_cell(*cell))
        .next()
        .map(visible_text)
        .filter(|text| !is_all_xml_space(text))
}

#[requires(true)]
#[ensures(true)]
fn table_is_simple_list_chart(
    header_rows: &[Vec<CllTableCell>],
    body_rows: &[Vec<CllTableCell>],
) -> bool {
    header_rows.is_empty()
        && !body_rows.is_empty()
        && body_rows.iter().all(|row| {
            row.iter()
                .all(|cell| matches!(cell.blocks.as_slice(), [CllBlock::SimpleListTable { .. }]))
        })
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_media_block(node: Node<'_, '_>) -> Option<CllBlock> {
    let src = node
        .descendants()
        .find(|descendant| descendant.is_element() && descendant.has_tag_name("imagedata"))
        .and_then(|image| attr_string(image, "fileref"))?;
    // The chapter check guarantees one text object without a role, the
    // alternative text, and at most one with the text-diagram role. Text
    // objects are chosen by role, never by position.
    let text_object = |role: Option<&str>| {
        node.children()
            .find(|child| child.has_tag_name("textobject") && child.attribute("role") == role)
    };
    let alt = text_object(None)
        .map(visible_text)
        .expect("media objects are checked to carry one alternative text");
    let text_diagram = text_object(Some(TEXT_DIAGRAM_ROLE))
        .map(|diagram| preformatted_text(&raw_text(diagram)))
        .filter(|diagram| !diagram.is_empty());
    Some(CllBlock::Media {
        id: xml_id(node),
        title: child_element(node, "title")
            .map(parse_inlines)
            .map(trim_inline_runs)
            .filter(|inlines| !inlines.is_empty()),
        src,
        alt,
        text_diagram,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_variable_list_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Option<CllBlock> {
    if super::ebnf::ebnf_section_ancestor(node).is_some() {
        return parse_ebnf_block(node, context, &parse_state.section_ids, anchors);
    }
    let entries = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("varlistentry"))
        .filter_map(|entry| {
            parse_variable_list_entry(entry, context, parse_state, examples, anchors)
        })
        .collect::<Vec<_>>();
    (!entries.is_empty()).then_some(CllBlock::VariableList {
        id: block_anchor_id_for("variable-list", AnchorMode::TopLevel, context, node),
        entries,
    })
}

#[requires(entry.is_element())]
#[ensures(true)]
fn parse_variable_list_entry(
    entry: Node<'_, '_>,
    context: &SectionParseContext,
    parse_state: &mut BlockParseState<'_>,
    examples: &mut Vec<CllExample>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Option<CllVariableEntry> {
    let term = entry
        .children()
        .find(|child| child.is_element() && child.has_tag_name("term"))
        .map(parse_inlines)
        .map(trim_inline_runs)
        .unwrap_or_default();
    let mut blocks = Vec::new();
    for listitem in entry
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("listitem"))
    {
        blocks.extend(parse_blocks_from_nodes(
            &non_title_child_nodes(listitem),
            context,
            AnchorMode::Nested,
            parse_state,
            examples,
            anchors,
        ));
    }
    (!term.is_empty() || !blocks.is_empty()).then_some(new!(CllVariableEntry { term, blocks }))
}

/// Only the Lojban lines contribute. A translation may cite a word that
/// occurs only in a foreign quotation in the original.
#[requires(node.is_element())]
#[ensures(true)]
fn example_words(node: Node<'_, '_>, readings: &search::ImportReadings) -> CllWordTags {
    let mut tags = CllWordTags::default();
    let mut text = String::new();
    let mut flush = |source: &mut String| {
        if !source.is_empty() {
            readings.line(&mut tags, source);
            source.clear();
        }
    };
    for line in node.descendants().filter(|n| {
        n.is_element()
            && CllExampleLineKind::parse_tag(n.tag_name().name()).is_some_and(|k| k.is_lojban())
    }) {
        if line
            .ancestors()
            .skip(1)
            .take_while(|n| *n != node)
            .any(|n| {
                matches!(
                    n.tag_name().name(),
                    "gloss"
                        | "natlang"
                        | "comment"
                        | "jbo"
                        | "jbophrase"
                        | "example"
                        | "interlinear-gloss"
                        | "interlinear-gloss-itemized"
                        | "lojbanization"
                        | "lujvo-making"
                ) || n.attribute("role") == Some("example-label")
            })
        {
            continue;
        }
        let continuation = is_interlinear_word_line(line) && starts_with_ellipsis(line);
        if !continuation {
            flush(&mut text);
        }
        let mut first = true;
        for child in line.descendants().skip(1) {
            if child
                .ancestors()
                .skip(1)
                .take_while(|n| *n != line)
                .any(excluded_from_reading)
            {
                continue;
            }
            if child.is_element() && excluded_from_reading(child) {
                if !is_skipped_text_child(child)
                    && !(child.attribute("role") == Some("example-label")
                        && bracket_label(child.text().unwrap_or_default()))
                {
                    flush(&mut text);
                }
                continue;
            }
            if !child.is_text() {
                continue;
            }
            let source = child.text().unwrap_or_default();
            for cell in split_xml_space(source) {
                let cell = if first && continuation {
                    cell.strip_prefix('…').unwrap_or(cell)
                } else {
                    cell
                };
                first = false;
                if matches!(cell, "" | "-" | "[-]") {
                    continue;
                }
                if cell == "…" || CllPlace::parse(cell).is_some() {
                    flush(&mut text);
                    continue;
                }
                let part = reading::reader_text(cell);
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&part);
            }
        }
    }
    flush(&mut text);
    tags
}

#[requires(true)]
#[ensures(true)]
pub(super) fn bracket_label(text: &str) -> bool {
    matches!(text, "[" | "]")
}

#[requires(node.is_element())]
#[ensures(true)]
fn excluded_from_reading(node: Node<'_, '_>) -> bool {
    is_skipped_text_child(node)
        || matches!(
            node.tag_name().name(),
            "comment" | "place" | "subscript" | "superscript" | "mmlmath"
        )
        || node.attribute("role") == Some("example-label")
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_example_lines(node: Node<'_, '_>) -> Vec<CllExampleLine> {
    node.descendants()
        .filter_map(|descendant| {
            if !descendant.is_element() {
                return None;
            }
            if is_example_math_row(descendant) {
                // A formula on a row of its own is a printed line of the
                // example, such as the `2/7` under `re fi'u ze`, or the
                // score of a lujvo. It is neither Lojban nor a gloss nor a
                // translation, so it is a neutral text line, and the text of
                // the example reads it in its place.
                let text = visible_text(descendant);
                return (!text.is_empty()).then_some(new!(CllExampleLine {
                    kind: CllExampleLineKind::Text,
                    text,
                    comment: None,
                }));
            }
            let kind = CllExampleLineKind::parse_tag(descendant.tag_name().name())?;
            if kind == CllExampleLineKind::Text {
                return None;
            }
            let line = descendant;
            let text = line_text_without_continuation_mark(line, &line_text_without_comment(line))
                .to_owned();
            let comment = line
                .children()
                .filter(|child| child.is_element() && child.has_tag_name("comment"))
                .map(visible_text)
                .filter(|comment| !comment.is_empty())
                .reduce(|mut joined, comment| {
                    joined.push(' ');
                    joined.push_str(&comment);
                    joined
                });
            (!text.is_empty() || comment.is_some()).then_some(new!(CllExampleLine {
                kind,
                text,
                comment,
            }))
        })
        .collect()
}

/// Whether `node` is a row of an example that holds only a formula: an
/// `mmlmath` directly in an `<interlinear-gloss>`, or the `<score>` of a
/// `<lujvo-making>`, which the book writes as a formula. The line elements
/// (`jbo`, `gloss`, `natlang` and the others) do not cover these rows.
#[requires(node.is_element())]
#[ensures(ret -> node.has_tag_name("mmlmath") || node.has_tag_name("score"))]
fn is_example_math_row(node: Node<'_, '_>) -> bool {
    let parent_is = |tag: &str| {
        node.parent_element()
            .is_some_and(|parent| parent.has_tag_name(tag))
    };
    (node.has_tag_name("mmlmath") && parent_is("interlinear-gloss"))
        || (node.has_tag_name("score") && parent_is("lujvo-making"))
}

/// The Lojban text of an example: its Lojban lines without comments, one
/// line of text per printed line. The lines hold no continuation mark
/// (`line_text_without_continuation_mark`), so neither does this text.
#[requires(true)]
#[expensive_ensures(ret.split('\n').count() <= lines.len().max(1))]
fn example_lojban_text(lines: &[CllExampleLine]) -> String {
    lines
        .iter()
        .filter(|line| line.kind.is_lojban())
        .map(|line| line.text.as_str())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text`, the text of the example line `line`, without the continuation
/// mark.
///
/// In an `<interlinear-gloss>`, a `jbo` or `gloss` line that starts with `…`
/// continues the line before it, and the book's preprocessing
/// (`xml_preprocess.rb`) deletes the mark. The mark only tells a reader
/// where the line goes; it is notation, not text of the line. So every text
/// that the import builds from example lines (the lines of an example, its
/// Lojban, gloss and plain text, the section text and the text to parse)
/// leaves out the mark and the space after it. A `…` anywhere else is a real
/// ellipsis and stays.
#[requires(line.is_element())]
#[ensures(ret.len() <= text.len())]
#[expensive_ensures(text.ends_with(ret), "only a prefix goes")]
#[expensive_ensures(!is_interlinear_word_line(line) -> ret == text, "only an interlinear word line loses a mark")]
pub(crate) fn line_text_without_continuation_mark<'text>(
    line: Node<'_, '_>,
    text: &'text str,
) -> &'text str {
    if !is_interlinear_word_line(line) {
        return text;
    }
    match trim_xml_space_start(text).strip_prefix('…') {
        Some(rest) => trim_xml_space_start(rest),
        None => text,
    }
}

/// Whether `line` is a `jbo` or `gloss` line of an `<interlinear-gloss>`:
/// the only lines that the book's preprocessing reads a continuation mark
/// on.
#[requires(line.is_element())]
#[ensures(ret -> line.has_tag_name("jbo") || line.has_tag_name("gloss"))]
fn is_interlinear_word_line(line: Node<'_, '_>) -> bool {
    (line.has_tag_name("jbo") || line.has_tag_name("gloss"))
        && line
            .parent_element()
            .is_some_and(|parent| parent.has_tag_name("interlinear-gloss"))
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_plain_example_lines(node: Node<'_, '_>) -> Vec<CllExampleLine> {
    let lines = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("para"))
        .filter_map(|line| {
            let text = visible_text(line);
            (!text.is_empty()).then_some(new!(CllExampleLine {
                kind: CllExampleLineKind::Text,
                text,
                comment: None,
            }))
        })
        .collect::<Vec<_>>();
    if lines.is_empty() {
        let text = visible_text(node);
        (!text.is_empty())
            .then_some(new!(CllExampleLine {
                kind: CllExampleLineKind::Text,
                text,
                comment: None,
            }))
            .into_iter()
            .collect()
    } else {
        lines
    }
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_inlines(node: Node<'_, '_>) -> Vec<CllInline> {
    parse_inline_nodes(&node.children().collect::<Vec<_>>())
}

/// The inlines of a chapter or section `<title>`, without its anchors.
///
/// The book registers a title's anchors as places in the section, so the
/// heading does not draw them again. A missing or blank title shows
/// `fallback`, the same label that the plain title holds.
#[requires(!fallback.is_empty())]
#[ensures(!ret.is_empty())]
#[expensive_ensures(!ret.iter().any(|inline| matches!(inline, CllInline::Anchor { .. })))]
pub(crate) fn title_inlines(title_node: Option<Node<'_, '_>>, fallback: &str) -> Vec<CllInline> {
    let mut inlines = title_node.map(parse_inlines).unwrap_or_default();
    inlines.retain(|inline| !matches!(inline, CllInline::Anchor { .. }));
    let inlines = trim_inline_runs(merge_adjacent_text_inlines(inlines));
    if inlines.iter().any(is_visible_inline) {
        inlines
    } else {
        vec![CllInline::Text(fallback.to_owned())]
    }
}

/// Inlines of a whole flow, such as a paragraph or a table cell.
///
/// A separator left at either edge of the flow has no visible content on
/// its other side, so the flow drops it, the same as edge whitespace.
#[requires(true)]
#[ensures(true)]
fn parse_inline_nodes(nodes: &[Node<'_, '_>]) -> Vec<CllInline> {
    parse_inline_run(nodes).into_data().inlines
}

/// One parsed inline list, with the separators that it could not place.
///
/// A separator is ordinary whitespace that survives import, or an element
/// that holds only whitespace, which reads as one space (#1241). Visible
/// content is anything but an anchor and XML whitespace, so U+00A0 is
/// visible content. A separator belongs to the innermost inline list that
/// has visible content on both sides of it. That list writes one U+0020
/// between the two items, outside every wrapper that encloses only one side
/// (#1401). A list without visible content before a separator reports it as
/// its leading separator, and a list without visible content after it
/// reports it as its trailing separator. The enclosing list places them, or
/// reports them again from its own edge. A flow, such as a paragraph, drops
/// them, the same as edge whitespace.
#[expensive_invariant(
    !trailing_separator || inlines.iter().any(is_visible_inline),
    "a trailing separator follows visible content"
)]
#[derive(Debug)]
struct InlineRun {
    leading_separator: bool,
    inlines: Vec<CllInline>,
    trailing_separator: bool,
}

/// The separators that one child element asks for around its own inlines.
#[invariant(true)]
#[derive(Debug, Default, Clone, Copy)]
struct SeparatorRequest {
    before: bool,
    after: bool,
}

/// Which edge of an element or list to search.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeSide {
    Start,
    End,
}

/// Builds one inline list and places the separators between its items.
///
/// Each child adds its inlines and then calls `place` with its request. The
/// builder keeps the index of the last visible item, so placing a separator
/// looks only at the gap before the new item, never at the whole list.
#[expensive_invariant(
    last_visible.is_some() == inlines.iter().any(is_visible_inline),
    "the builder knows whether the list has visible content"
)]
#[expensive_invariant(
    last_visible.is_none_or(|index| {
        index < inlines.len()
            && is_visible_inline(&inlines[index])
            && !inlines[index + 1..].iter().any(is_visible_inline)
    }),
    "last_visible is the index of the last visible item"
)]
#[expensive_invariant(!pending || last_visible.is_some(), "a pending separator follows visible content")]
struct InlineListBuilder {
    inlines: Vec<CllInline>,
    last_visible: Option<usize>,
    leading: bool,
    pending: bool,
}

impl InlineListBuilder {
    #[requires(true)]
    #[ensures(ret.inlines.is_empty() && !ret.leading && !ret.pending)]
    fn new() -> Self {
        Self::from_data(data!(InlineListBuilder {
            inlines: Vec::new(),
            last_visible: None,
            leading: false,
            pending: false,
        }))
    }

    /// Adds one child node of the source and places the separators that it
    /// asks for. Comments, hidden elements and index terms add nothing.
    #[requires(true)]
    #[ensures(old(self.leading) -> ret.leading)]
    #[ensures(old(self.last_visible.is_some()) -> ret.last_visible.is_some())]
    fn add_child(self, child: Node<'_, '_>) -> Self {
        if !(child.is_text() || child.is_element())
            || (child.is_element()
                && (is_display_none_element(child) || child.has_tag_name("indexterm")))
        {
            return self;
        }
        let mut data = self.into_data();
        let emitted_before = data.inlines.len();
        let request = if child.is_text() {
            push_text_inline(&mut data.inlines, child.text().unwrap_or_default());
            SeparatorRequest::default()
        } else {
            push_element_inlines(&mut data.inlines, child)
        };
        place_separators(&mut data, emitted_before, request);
        Self::from_data(data)
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> InlineRun {
        let data = self.into_data();
        new!(InlineRun {
            leading_separator: data.leading,
            inlines: merge_adjacent_text_inlines(data.inlines),
            trailing_separator: data.pending,
        })
    }
}

/// Places the separators that one child asked for. `builder.inlines` from
/// `emitted_before` on holds what that child emitted.
///
/// A separator with no visible content before it in the list becomes the
/// leading separator. Otherwise it waits until visible content follows.
/// Whitespace text, anchors and other invisible items do not end the wait.
/// When visible content follows, the gap gets exactly one space.
#[requires(emitted_before <= builder.inlines.len())]
#[requires(builder.last_visible.is_none_or(|index| index < emitted_before))]
#[requires(!builder.pending || builder.last_visible.is_some())]
#[ensures(old(builder.leading) -> builder.leading)]
#[ensures(!builder.pending || builder.last_visible.is_some())]
fn place_separators(
    builder: &mut InlineListBuilderData,
    emitted_before: usize,
    request: SeparatorRequest,
) {
    if request.before {
        if builder.last_visible.is_some() {
            builder.pending = true;
        } else {
            builder.leading = true;
        }
    }
    if let Some(offset) = builder.inlines[emitted_before..]
        .iter()
        .position(is_visible_inline)
    {
        let mut right = emitted_before + offset;
        if builder.pending {
            let left = builder
                .last_visible
                .expect("a pending separator follows visible content");
            right = place_one_space_in_gap(&mut builder.inlines, left, right);
            builder.pending = false;
        }
        builder.last_visible = Some(
            right
                + builder.inlines[right..]
                    .iter()
                    .rposition(is_visible_inline)
                    .expect("the right item is visible"),
        );
    }
    if request.after {
        if builder.last_visible.is_some() {
            builder.pending = true;
        } else {
            builder.leading = true;
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_inline_run(nodes: &[Node<'_, '_>]) -> InlineRun {
    nodes
        .iter()
        .fold(InlineListBuilder::new(), |builder, child| {
            builder.add_child(*child)
        })
        .finish()
}

/// Adds the inlines of one visible element to `inlines` and returns the
/// separators that it asks for around them.
#[requires(node.is_element())]
#[requires(!is_display_none_element(node) && !node.has_tag_name("indexterm"))]
#[requires(!node.has_tag_name("mmlmath"), "block math is checked to sit only where a block can")]
#[ensures(inlines.len() >= old(inlines.len()))]
fn push_element_inlines(inlines: &mut Vec<CllInline>, node: Node<'_, '_>) -> SeparatorRequest {
    let emitted_before = inlines.len();
    let mut request = SeparatorRequest::default();
    match node.tag_name().name() {
        // An anchor and a cross-reference never read their children, so a
        // blank body asks for nothing.
        "anchor" => {
            if let Some(id) = xml_id(node) {
                inlines.push(CllInline::Anchor { id });
            }
        }
        "xref" => {
            if let Some(target) = attr_string(node, "linkend") {
                let label = attr_string(node, "xreflabel").unwrap_or_else(|| target.clone());
                inlines.push(CllInline::Link {
                    target,
                    inlines: vec![CllInline::Text(label)],
                    kind: CllLinkKind::Section,
                });
            }
        }
        "link" => {
            // A `linkend` names a place in the book, so the link resolves
            // the same way as a cross-reference. Any other target is a URI.
            let target = attr_string(node, "href")
                .or_else(|| attr_string(node, "url"))
                .or_else(|| attr_string(node, "xlink:href"))
                .map(|target| (target, CllLinkKind::External))
                .or_else(|| {
                    attr_string(node, "linkend").map(|target| (target, CllLinkKind::Section))
                });
            if let Some((target, kind)) = target {
                let body = wrapper_body(node, &mut request);
                if body.is_empty() {
                    // The link shows its target. That label is generated, so
                    // it has no authored edge, and a blank body asks for
                    // nothing.
                    request = SeparatorRequest::default();
                    inlines.push(CllInline::Link {
                        inlines: vec![CllInline::Text(target.clone())],
                        target,
                        kind,
                    });
                } else {
                    push_link_around(inlines, &target, kind, body);
                }
            }
        }
        "quote" => {
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::Quote { inlines: nested });
            }
        }
        "emphasis" => {
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::Emphasis { inlines: nested });
            }
        }
        "citetitle" => {
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::CiteTitle { inlines: nested });
            }
        }
        "foreignphrase" => {
            let role = node.attribute("role").map(|value| {
                CllPhraseRole::parse(value)
                    .expect("phrase roles are validated before chapter import")
            });
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::ForeignPhrase { role },
                    language: element_language(node),
                    inlines: nested,
                });
            }
        }
        "phrase" if is_phrase_span(node) => {
            // An ordinary role span keeps its text in the surrounding run:
            // the enclosing lists look through it, so its edge spaces stay
            // until a separator is placed at that edge.
            let nested = take_nested_inlines(node, &mut request);
            if !nested.is_empty() {
                inlines.push(phrase_span(node, nested));
            }
        }
        "jbophrase" => {
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    language: None,
                    inlines: nested,
                });
            }
        }
        "place" => {
            let place = CllPlace::parse(node.text().unwrap_or_default())
                .expect("places are checked before chapter import");
            inlines.push(CllInline::Place { place });
        }
        "subscript" => {
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::Subscript { inlines: nested });
            }
        }
        "superscript" => {
            let nested = wrapper_body(node, &mut request);
            if !nested.is_empty() {
                inlines.push(CllInline::Superscript { inlines: nested });
            }
        }
        "valsi" => {
            request = leaf_edge_separators(node);
            let text = visible_text(node);
            if !text.is_empty() {
                // A paragraph valsi uses the raw spelling. Brackets stay in
                // that spelling. valid="false" and valid="maybe" stay
                // unlinked unless the text is one bare lujvo. A lujvo keeps
                // the vlacku link. glossary="false" stays unlinked. An
                // unlinked marked word stays searchable.
                if matches!(
                    tree_link_choice(node, &text, TreeSpelling::Raw),
                    MarkedWordLink::Unlinked
                ) {
                    inlines.push(marked_valsi_span(&text));
                } else {
                    inlines.push(CllInline::Link {
                        target: normalize_valsis_query(&text),
                        inlines: vec![CllInline::Text(text)],
                        kind: CllLinkKind::Dictionary,
                    });
                }
            }
        }
        "cmavo" | "gismu" | "cmevla" | "rafsi" => {
            request = leaf_edge_separators(node);
            let text = visible_text(node);
            if !text.is_empty() {
                let is_rafsi = node.has_tag_name("rafsi");
                inlines.push(CllInline::Link {
                    target: normalize_valsis_query(&text),
                    inlines: vec![CllInline::Text(text)],
                    kind: if is_rafsi {
                        CllLinkKind::Rafsi
                    } else {
                        CllLinkKind::Dictionary
                    },
                });
            }
        }
        // DocBook's `filename` is set in monospace like `code`; colojban
        // 1.3.5 uses it for the camxes grammar file's name.
        "filename" => {
            request = leaf_edge_separators(node);
            let text = visible_text(node);
            if !text.is_empty() {
                inlines.push(CllInline::Code(text));
            }
        }
        "elidable" => {
            let nested = wrapper_body(node, &mut request);
            if nested.is_empty() {
                // The marker of an empty elidable is generated, so it has no
                // authored edge, and a blank body asks for nothing.
                request = SeparatorRequest::default();
            }
            inlines.push(CllInline::Elidable {
                shown: visible_text(node),
                forced: attr_string(node, "elidable")
                    .is_some_and(|value| value.eq_ignore_ascii_case("false")),
                inlines: nested,
            });
        }
        "mmlinlinemath" => {
            let rendered = render_math_node(node, CllMathDisplay::Inline).into_data();
            // The markup is never empty: an empty source still gives
            // `<math><mtext></mtext></math>`. Math with no text and no TeX
            // shows nothing, so it emits no inline.
            if !rendered.text.is_empty() || !rendered.latex.is_empty() {
                inlines.push(CllInline::InlineMath {
                    text: rendered.text,
                    latex: rendered.latex,
                    markup: rendered.markup,
                });
            }
        }
        // A plain phrase, which carries neither a role nor a language, and an
        // unknown inline element splice their children into this list, so
        // their interior stays in the same flow and their edge separators
        // pass straight through.
        _ => {
            let nested = take_nested_inlines(node, &mut request);
            if nested.is_empty() {
                push_text_inline(inlines, &visible_text(node));
            } else {
                inlines.extend(nested);
            }
        }
    }
    // A handler drops an element whose content is only whitespace, because
    // it trims that content to nothing. The source still reads as a space at
    // that point, so ask for one. An element that emitted an inline of its
    // own (an anchor, a cross-reference, a link that shows its target, an
    // elidable marker) keeps that inline and gets no extra space.
    if inlines.len() == emitted_before && has_only_whitespace_text(node) {
        request.before = true;
    }
    request
}

/// Pushes a link to `target` around `body`, so that no link holds another.
///
/// A link in HTML cannot hold another link, and a reader must reach both
/// destinations. A word in the body can already link to the dictionary, for
/// example a cited form inside a link to a section. That word keeps its own
/// link. The outer link goes on each run of the other items, as a sibling of
/// the word. A wrapper that holds a link, such as the span of a cited form,
/// stays a wrapper, and the outer link goes on the runs inside it. Spaces at
/// the edge of a run go outside the link, and a run with no visible text gets
/// no link.
#[requires(!body.is_empty())]
#[ensures(inlines.len() > old(inlines.len()))]
#[expensive_ensures(!inlines[old(inlines.len())..].iter().any(inline_nests_link))]
fn push_link_around(
    inlines: &mut Vec<CllInline>,
    target: &str,
    kind: CllLinkKind,
    body: Vec<CllInline>,
) {
    if !body.iter().any(inline_holds_link) {
        inlines.push(CllInline::Link {
            target: target.to_owned(),
            inlines: body,
            kind,
        });
        return;
    }
    let mut run = Vec::new();
    for item in body {
        if !inline_holds_link(&item) {
            run.push(item);
            continue;
        }
        push_link_run(inlines, target, kind, std::mem::take(&mut run));
        inlines.push(match item {
            link @ CllInline::Link { .. } => link,
            mut wrapper => {
                let children = inline_children_mut(&mut wrapper)
                    .expect("only a link or a wrapper holds a link");
                let nested = std::mem::take(children);
                push_link_around(children, target, kind, nested);
                wrapper
            }
        });
    }
    push_link_run(inlines, target, kind, run);
}

/// Pushes one run of `push_link_around`: the link around the visible part of
/// `run`, with the spaces at its edges outside the link.
#[bityzba::expensive_requires(!run.iter().any(inline_holds_link))]
#[ensures(inlines.len() >= old(inlines.len()))]
fn push_link_run(
    inlines: &mut Vec<CllInline>,
    target: &str,
    kind: CllLinkKind,
    mut run: Vec<CllInline>,
) {
    if !run.iter().any(is_visible_inline) {
        inlines.extend(run);
        return;
    }
    let space_before = peel_edge(&mut run, EdgeSide::Start);
    let space_after = peel_edge(&mut run, EdgeSide::End);
    if space_before {
        inlines.push(CllInline::Text(" ".to_owned()));
    }
    inlines.push(CllInline::Link {
        target: target.to_owned(),
        inlines: run,
        kind,
    });
    if space_after {
        inlines.push(CllInline::Text(" ".to_owned()));
    }
}

/// Whether `inline` is a link or holds one at any depth.
#[requires(true)]
#[ensures(matches!(inline, CllInline::Link { .. }) -> ret)]
pub(crate) fn inline_holds_link(inline: &CllInline) -> bool {
    match inline {
        CllInline::Link { .. } => true,
        CllInline::Emphasis { inlines }
        | CllInline::Quote { inlines }
        | CllInline::LanguageSpan { inlines, .. }
        | CllInline::CiteTitle { inlines }
        | CllInline::Subscript { inlines }
        | CllInline::Superscript { inlines }
        | CllInline::Elidable { inlines, .. } => inlines.iter().any(inline_holds_link),
        CllInline::Text(_)
        | CllInline::Code(_)
        | CllInline::InlineMath { .. }
        | CllInline::Anchor { .. }
        | CllInline::Place { .. } => false,
    }
}

/// Whether `inline` holds a link inside a link at any depth.
#[requires(true)]
#[ensures(ret -> inline_holds_link(inline))]
pub(crate) fn inline_nests_link(inline: &CllInline) -> bool {
    match inline {
        CllInline::Link { inlines, .. } => inlines.iter().any(inline_holds_link),
        CllInline::Emphasis { inlines }
        | CllInline::Quote { inlines }
        | CllInline::LanguageSpan { inlines, .. }
        | CllInline::CiteTitle { inlines }
        | CllInline::Subscript { inlines }
        | CllInline::Superscript { inlines }
        | CllInline::Elidable { inlines, .. } => inlines.iter().any(inline_nests_link),
        CllInline::Text(_)
        | CllInline::Code(_)
        | CllInline::InlineMath { .. }
        | CllInline::Anchor { .. }
        | CllInline::Place { .. } => false,
    }
}

/// The children of a wrapper inline. A leaf has none.
#[requires(true)]
#[ensures(true)]
fn inline_children_mut(inline: &mut CllInline) -> Option<&mut Vec<CllInline>> {
    match inline {
        CllInline::Emphasis { inlines }
        | CllInline::Quote { inlines }
        | CllInline::LanguageSpan { inlines, .. }
        | CllInline::CiteTitle { inlines }
        | CllInline::Subscript { inlines }
        | CllInline::Superscript { inlines }
        | CllInline::Link { inlines, .. }
        | CllInline::Elidable { inlines, .. } => Some(inlines),
        CllInline::Text(_)
        | CllInline::Code(_)
        | CllInline::InlineMath { .. }
        | CllInline::Anchor { .. }
        | CllInline::Place { .. } => None,
    }
}

/// Whether a `<phrase>` is a span of its own: it carries a role or a
/// language. A phrase with neither only groups its content, so its children
/// join the surrounding text.
#[requires(node.has_tag_name("phrase"))]
#[ensures(ret == (node.attribute("role").is_some() || xml_lang(node).is_some()))]
fn is_phrase_span(node: Node<'_, '_>) -> bool {
    node.attribute("role").is_some() || xml_lang(node).is_some()
}

/// The span of a `<phrase>` with a role or a language, around `nested`.
///
/// A status mark keeps its condition. A cited form, and a phrase whose only
/// mark is `xml:lang="jbo"`, link their own text words to the dictionary,
/// the same as the text of a Lojban line. Other roles name what their text
/// is, such as one component vowel, so they link nothing.
#[requires(node.has_tag_name("phrase") && is_phrase_span(node))]
#[requires(!nested.is_empty())]
#[ensures(matches!(&ret, CllInline::LanguageSpan { kind, .. } if kind.is_ordinary_role_span()))]
#[ensures(
    matches!(&ret, CllInline::LanguageSpan { kind: CllLanguageSpanKind::Phrase { role: None }, language, .. } if language.is_some())
        || !matches!(&ret, CllInline::LanguageSpan { kind: CllLanguageSpanKind::Phrase { role: None }, .. }),
    "a phrase without a role is a span only because it names a language"
)]
fn phrase_span(node: Node<'_, '_>, nested: Vec<CllInline>) -> CllInline {
    let language = element_language(node);
    let kind = match node.attribute("role") {
        Some(STATUS_MARK_ROLE) => CllLanguageSpanKind::StatusMark {
            condition: CllStatusCondition::parse(
                node.attribute("condition")
                    .expect("status marks are checked to carry a condition"),
            )
            .expect("status mark conditions are checked before chapter import"),
        },
        Some(value) => CllLanguageSpanKind::Phrase {
            role: Some(
                CllPhraseRole::parse(value)
                    .expect("phrase roles are checked before chapter import"),
            ),
        },
        None => CllLanguageSpanKind::Phrase { role: None },
    };
    let links_words = match &kind {
        CllLanguageSpanKind::Phrase {
            role: Some(CllPhraseRole::CitedForm),
        } => true,
        CllLanguageSpanKind::Phrase { role: None } => {
            language.as_ref().is_some_and(CllLanguage::is_lojban)
        }
        _ => false,
    };
    let inlines = if links_words {
        link_jbo_text_inlines(nested)
    } else {
        nested
    };
    CllInline::LanguageSpan {
        kind,
        language,
        inlines,
    }
}

/// Places exactly one space in the gap between the visible items at `left`
/// and `right`, and returns the new index of the right item.
///
/// The gap is the end of the left item, the invisible items between the two
/// and the start of the right item. The first space already in the gap stays
/// and the others go. A space at the edge of an ordinary role span leaves
/// the span first, because in HTML a space inside the span stays inside it.
/// When the gap holds no space, one goes immediately before the right item,
/// after any anchors in between.
#[requires(left < right && right < inlines.len())]
#[requires(is_visible_inline(&inlines[left]) && is_visible_inline(&inlines[right]))]
#[requires(!inlines[left + 1..right].iter().any(is_visible_inline))]
#[ensures(ret < inlines.len() && is_visible_inline(&inlines[ret]))]
#[expensive_ensures(gap_has_exactly_one_space(&inlines[..=ret]))]
fn place_one_space_in_gap(inlines: &mut Vec<CllInline>, left: usize, right: usize) -> usize {
    let space_after_left = peel_item_edge(&mut inlines[left], EdgeSide::End);
    let mut between = Vec::with_capacity(right - left);
    let mut kept = space_after_left;
    for mut item in inlines.drain(left + 1..right) {
        if peel_invisible_item(&mut item) && !kept {
            kept = true;
            between.push(CllInline::Text(" ".to_owned()));
        }
        if !is_emptied_inline(&item) {
            between.push(item);
        }
    }
    let right = left + 1;
    peel_item_edge(&mut inlines[right], EdgeSide::Start);
    if space_after_left {
        between.insert(0, CllInline::Text(" ".to_owned()));
    } else if !kept {
        between.push(CllInline::Text(" ".to_owned()));
    }
    let count = between.len();
    inlines.splice(right..right, between);
    right + count
}

/// Whether the last gap of `inlines`, before its last item, holds exactly
/// one space, outside every item. Only contracts use this.
#[requires(!inlines.is_empty())]
#[ensures(true)]
fn gap_has_exactly_one_space(inlines: &[CllInline]) -> bool {
    let right = inlines.len() - 1;
    let Some(left) = inlines[..right].iter().rposition(is_visible_inline) else {
        return true;
    };
    let gap = &inlines[left + 1..right];
    !edge_has_separator(std::slice::from_ref(&inlines[left]), EdgeSide::End)
        && !edge_has_separator(std::slice::from_ref(&inlines[right]), EdgeSide::Start)
        && gap
            .iter()
            .filter(|inline| matches!(inline, CllInline::Text(text) if text == " "))
            .count()
            == 1
        && gap.iter().all(|inline| {
            matches!(inline, CllInline::Anchor { .. })
                || matches!(inline, CllInline::Text(text) if text == " ")
                || !inline_has_space_leaf(inline)
        })
}

/// Whether an invisible item holds XML whitespace anywhere. Only contracts
/// use this.
#[requires(true)]
#[ensures(true)]
fn inline_has_space_leaf(inline: &CllInline) -> bool {
    match inline {
        CllInline::Text(text) => text.contains(is_xml_space),
        CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
            inlines,
            ..
        } => inlines.iter().any(inline_has_space_leaf),
        _ => false,
    }
}

/// Removes the XML whitespace of an item that has no visible content: a
/// whitespace text becomes empty, and an ordinary role span loses its
/// whitespace and keeps its anchors. Returns whether it removed anything.
#[requires(!is_visible_inline(inline))]
#[ensures(!is_visible_inline(inline))]
#[expensive_ensures(!inline_has_space_leaf(inline))]
fn peel_invisible_item(inline: &mut CllInline) -> bool {
    match inline {
        CllInline::Text(text) => {
            let had_space = !text.is_empty();
            text.clear();
            had_space
        }
        CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
            inlines,
            ..
        } => {
            let mut removed = false;
            inlines.retain_mut(|inline| {
                removed |= peel_invisible_item(inline);
                !is_emptied_inline(inline)
            });
            removed
        }
        _ => false,
    }
}

/// Removes the separator at one edge of a visible item: the XML whitespace
/// at that end of a text, or the whole separator run at that edge of an
/// ordinary role span. Other items have no separator at their edges.
/// Returns whether it removed anything.
#[requires(is_visible_inline(inline))]
#[ensures(is_visible_inline(inline))]
#[expensive_ensures(!edge_has_separator(std::slice::from_ref(inline), side))]
fn peel_item_edge(inline: &mut CllInline, side: EdgeSide) -> bool {
    match inline {
        CllInline::Text(text) => {
            let kept = match side {
                EdgeSide::Start => trim_xml_space_start(text),
                EdgeSide::End => trim_xml_space_end(text),
            };
            if kept.len() == text.len() {
                return false;
            }
            *text = kept.to_owned();
            true
        }
        CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
            inlines,
            ..
        } => peel_edge(inlines, side),
        _ => false,
    }
}

/// Removes the whole separator run at one edge of `inlines` and returns
/// whether there was one.
///
/// The run is the XML whitespace before the first visible leaf (for
/// `Start`) or after the last one (for `End`). The search looks through
/// anchors and ordinary role spans, which stay in place; a role span that
/// the removal empties goes. A semantic wrapper, such as an emphasis, is one
/// visible item: its own edges were peeled when it was built.
#[requires(true)]
#[ensures(inlines.iter().filter(|inline| is_visible_inline(inline)).count() == old(inlines.iter().filter(|inline| is_visible_inline(inline)).count()))]
#[expensive_ensures(!edge_has_separator(inlines, side))]
fn peel_edge(inlines: &mut Vec<CllInline>, side: EdgeSide) -> bool {
    let mut removed = false;
    let mut index = match side {
        EdgeSide::Start => 0,
        EdgeSide::End => inlines.len(),
    };
    loop {
        let current = match side {
            EdgeSide::Start if index < inlines.len() => index,
            EdgeSide::End if index > 0 => index - 1,
            _ => break,
        };
        let visible = is_visible_inline(&inlines[current]);
        if visible {
            removed |= peel_item_edge(&mut inlines[current], side);
        } else {
            removed |= peel_invisible_item(&mut inlines[current]);
        }
        let emptied = is_emptied_inline(&inlines[current]);
        if emptied {
            inlines.remove(current);
        }
        match side {
            EdgeSide::Start if !emptied => index += 1,
            EdgeSide::Start => {}
            EdgeSide::End => index -= 1,
        }
        if visible {
            break;
        }
    }
    removed
}

/// Whether `inlines` have a separator at one edge: XML whitespace before
/// the first visible leaf or after the last one, looking through anchors and
/// ordinary role spans. Contracts and tests use this.
#[requires(true)]
#[ensures(true)]
fn edge_has_separator(inlines: &[CllInline], side: EdgeSide) -> bool {
    let at_edge = |index: usize| match side {
        EdgeSide::Start => &inlines[index],
        EdgeSide::End => &inlines[inlines.len() - 1 - index],
    };
    for index in 0..inlines.len() {
        match at_edge(index) {
            CllInline::Anchor { .. } => {}
            CllInline::Text(text) => {
                let spaced = match side {
                    EdgeSide::Start => text.starts_with(is_xml_space),
                    EdgeSide::End => text.ends_with(is_xml_space),
                };
                if spaced || !text.is_empty() {
                    return spaced;
                }
            }
            inline @ CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
                inlines,
                ..
            } => {
                if edge_has_separator(inlines, side) {
                    return true;
                }
                if is_visible_inline(inline) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

/// Whether `inline` is visible content for separator placement: anything
/// but an anchor, XML whitespace, and an ordinary role span that holds only
/// those. U+00A0 is visible content.
#[requires(true)]
#[ensures(matches!(inline, CllInline::Anchor { .. }) -> !ret)]
#[ensures(matches!(inline, CllInline::Text(text) if is_all_xml_space(text)) -> !ret)]
fn is_visible_inline(inline: &CllInline) -> bool {
    match inline {
        CllInline::Anchor { .. } => false,
        CllInline::Text(text) => !is_all_xml_space(text),
        CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
            inlines,
            ..
        } => inlines.iter().any(is_visible_inline),
        _ => true,
    }
}

/// Whether `inline` is an empty text or an ordinary role span with no
/// children, which a removal of whitespace can leave behind.
#[requires(true)]
#[ensures(ret -> !is_visible_inline(inline))]
fn is_emptied_inline(inline: &CllInline) -> bool {
    match inline {
        CllInline::Text(text) => text.is_empty(),
        CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
            inlines,
            ..
        } => inlines.is_empty(),
        _ => false,
    }
}

/// The body of a wrapper that writes delimiters or a tag, such as an
/// emphasis, a quotation or a link: its children as a nested list, trimmed
/// with `trim_inline_runs`, without the separators at either edge.
///
/// The separators at the edges go into `request`, so that the enclosing list
/// places them outside the wrapper: the separators that the nested list
/// could not place, and the whitespace that survived the trim at either
/// edge. A request that the trim emptied stays set.
#[requires(node.is_element())]
#[ensures(old(request.before) -> request.before)]
#[ensures(old(request.after) -> request.after)]
#[expensive_ensures(!edge_has_separator(&ret, EdgeSide::Start) && !edge_has_separator(&ret, EdgeSide::End))]
fn wrapper_body(node: Node<'_, '_>, request: &mut SeparatorRequest) -> Vec<CllInline> {
    let mut body = trim_inline_runs(take_nested_inlines(node, request));
    request.before |= peel_edge(&mut body, EdgeSide::Start);
    request.after |= peel_edge(&mut body, EdgeSide::End);
    body
}

/// Parses the children of an element as a nested list. The separators that
/// list could not place go into `request`.
#[requires(node.is_element())]
#[ensures(old(request.before) -> request.before)]
#[ensures(old(request.after) -> request.after)]
fn take_nested_inlines(node: Node<'_, '_>, request: &mut SeparatorRequest) -> Vec<CllInline> {
    let data!(InlineRun {
        leading_separator,
        inlines,
        trailing_separator,
    }) = parse_inline_run(&node.children().collect::<Vec<_>>()).into_data();
    request.before |= leading_separator;
    request.after |= trailing_separator;
    inlines
}

/// The separators at the edges of an element whose handler takes only its
/// text, such as a `valsi`. That text drops its edge whitespace, so a
/// whitespace-only element at either edge would be lost inside it.
#[requires(node.is_element())]
#[ensures(true)]
fn leaf_edge_separators(node: Node<'_, '_>) -> SeparatorRequest {
    SeparatorRequest {
        before: edge_is_whitespace_only_element(node, EdgeSide::Start),
        after: edge_is_whitespace_only_element(node, EdgeSide::End),
    }
}

/// Whether the first visible piece at `side` of `node` is a whitespace-only
/// element. Whitespace text, skipped elements (hidden ones, anchors, index
/// terms) and elements without text are not visible pieces. An element with
/// visible text is searched from the same side.
#[requires(node.is_element())]
#[expensive_ensures(ret -> has_only_whitespace_text(node) || has_visible_text(node))]
fn edge_is_whitespace_only_element(node: Node<'_, '_>, side: EdgeSide) -> bool {
    let mut cursor = match side {
        EdgeSide::Start => node.first_child(),
        EdgeSide::End => node.last_child(),
    };
    while let Some(child) = cursor {
        cursor = match side {
            EdgeSide::Start => child.next_sibling(),
            EdgeSide::End => child.prev_sibling(),
        };
        if child.is_text() {
            if is_all_xml_space(child.text().unwrap_or_default()) {
                continue;
            }
            return false;
        }
        if !child.is_element() || is_skipped_text_child(child) {
            continue;
        }
        if has_only_whitespace_text(child) {
            return true;
        }
        if has_visible_text(child) {
            return edge_is_whitespace_only_element(child, side);
        }
    }
    false
}

/// Whether `node` holds text that is not XML whitespace outside hidden
/// elements.
#[requires(node.is_element())]
#[expensive_ensures(ret == !is_all_xml_space(&raw_text(node)))]
fn has_visible_text(node: Node<'_, '_>) -> bool {
    node.descendants().any(|descendant| {
        descendant.is_text()
            && !is_all_xml_space(descendant.text().unwrap_or_default())
            && !descendant
                .ancestors()
                .any(|ancestor| ancestor.is_element() && is_display_none_element(ancestor))
    })
}

/// Whether `node` holds some text outside hidden elements, and all of it is
/// XML whitespace.
#[requires(node.is_element())]
#[expensive_ensures(ret == {
    let text = raw_text(node);
    !text.is_empty() && is_all_xml_space(&text)
})]
fn has_only_whitespace_text(node: Node<'_, '_>) -> bool {
    let mut saw_whitespace = false;
    for descendant in node.descendants() {
        if descendant
            .ancestors()
            .any(|ancestor| ancestor.is_element() && is_display_none_element(ancestor))
        {
            continue;
        }
        if descendant.is_text() {
            let text = descendant.text().unwrap_or_default();
            if !is_all_xml_space(text) {
                return false;
            }
            saw_whitespace |= !text.is_empty();
        }
    }
    saw_whitespace
}

/// Adds one text node of the source. XML whitespace becomes one space. The
/// first piece of a list drops its leading whitespace, and a text of only
/// whitespace is kept only after another piece.
#[requires(true)]
#[ensures(inlines.len() <= old(inlines.len()) + 1)]
fn push_text_inline(inlines: &mut Vec<CllInline>, text: &str) {
    let normalized = normalize_text_fragment(text);
    if is_all_xml_space(&normalized) {
        if !inlines.is_empty() && !normalized.is_empty() {
            inlines.push(CllInline::Text(normalized));
        }
        return;
    }
    let piece = if inlines.is_empty() {
        trim_xml_space_start(&normalized).to_owned()
    } else {
        normalized
    };
    inlines.push(CllInline::Text(piece));
}

#[requires(true)]
#[ensures(ret.len() <= old(inlines.len()))]
#[ensures(!ret.windows(2).any(|pair| matches!(pair, [CllInline::Text(_), CllInline::Text(_)])))]
fn merge_adjacent_text_inlines(inlines: Vec<CllInline>) -> Vec<CllInline> {
    let mut merged = Vec::with_capacity(inlines.len());
    for inline in inlines {
        match (merged.last_mut(), inline) {
            (Some(CllInline::Text(existing)), CllInline::Text(next)) => {
                existing.push_str(&next);
            }
            (_, next) => merged.push(next),
        }
    }
    merged
}

/// The block elements of the vendored edition. The strict element inventory
/// test (`VENDORED_ELEMENTS`) fails when the book starts to use an element
/// that it does not list, so a new block element cannot reach this list
/// unnoticed.
#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn is_block_element(node: Node<'_, '_>) -> bool {
    matches!(
        node.tag_name().name(),
        "para"
            | "example"
            | "itemizedlist"
            | "orderedlist"
            | "simplelist"
            | "variablelist"
            | "informaltable"
            | "table"
            | "literallayout"
            | "blockquote"
            | "mediaobject"
            | "bridgehead"
            | "definition"
            | "mmlmath"
            | "interlinear-gloss"
            | "interlinear-gloss-itemized"
            | "cmavo-list"
            | "lojbanization"
            | "lujvo-making"
            | "grammar-template"
    )
}

#[requires(node.is_element())]
#[ensures(true)]
fn non_title_child_nodes<'a, 'input>(node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children()
        .filter(|child| {
            child.is_text()
                || (child.is_element()
                    && !is_display_none_element(*child)
                    && !child.has_tag_name("title")
                    && !child.has_tag_name("indexterm"))
        })
        .collect()
}

#[requires(node.is_element())]
#[ensures(true)]
fn paragraph_anchor_id_for(
    anchor_mode: AnchorMode,
    context: &SectionParseContext,
    node: Node<'_, '_>,
) -> Option<String> {
    xml_id(node).or_else(|| match anchor_mode {
        AnchorMode::TopLevel => Some(synthetic_anchor_id("para", context, node)),
        AnchorMode::Nested => None,
    })
}

#[requires(node.is_element())]
#[requires(!prefix.is_empty())]
#[ensures(true)]
pub(crate) fn block_anchor_id_for(
    prefix: &str,
    anchor_mode: AnchorMode,
    context: &SectionParseContext,
    node: Node<'_, '_>,
) -> Option<String> {
    xml_id(node).or_else(|| match anchor_mode {
        AnchorMode::TopLevel => Some(synthetic_anchor_id(prefix, context, node)),
        AnchorMode::Nested => None,
    })
}

#[requires(node.is_element())]
#[requires(!prefix.is_empty())]
#[ensures(!ret.is_empty())]
fn synthetic_anchor_id(prefix: &str, context: &SectionParseContext, node: Node<'_, '_>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    hasher.update(b"|");
    hasher.update(context.section_id.as_bytes());
    hasher.update(b"|");
    // The id names the block, so it must not change when the text readers
    // change how they write the block. Links to the published ids must keep
    // working, so the hash reads the text as it was when the ids were
    // published (`XmlTextReading::BlockId`).
    hasher.update(
        normalized_plain_text(&visible_text_raw_with(node, XmlTextReading::BlockId)).as_bytes(),
    );
    let digest = hasher.finalize();
    let hex = base16ct::lower::encode_string(&digest[..10]);
    format!("cll-{prefix}-{hex}")
}

#[requires(node.is_element())]
#[ensures(true)]
fn attr_usize(node: Node<'_, '_>, name: &str) -> Option<usize> {
    attr_string(node, name)
        .and_then(|value| trim_xml_space(&value).parse::<usize>().ok())
        .filter(|value| *value > 1)
}

#[requires(true)]
#[ensures(true)]
fn trim_inline_runs(mut inlines: Vec<CllInline>) -> Vec<CllInline> {
    let mut count = 0;
    let mut first = None;
    let mut last = None;
    walk_through_phrase_spans(&inlines, &mut |inline| {
        if !inline_is_whitespace(inline) {
            let boundary = (count, matches!(inline, CllInline::Text(_)));
            first.get_or_insert(boundary);
            last = Some(boundary);
        }
        count += 1;
    });
    let (Some((first, first_is_text)), Some((last, last_is_text))) = (first, last) else {
        return Vec::new();
    };

    // An ordinary phrase used to merge with adjoining text. Trim around that
    // same text run so a role span does not consume its neighbor's spaces.
    let start = if first_is_text { 0 } else { first };
    let end = if last_is_text { count } else { last + 1 };
    if start != 0 || end != count {
        let mut cursor = 0;
        retain_inline_leaf_range(&mut inlines, &mut cursor, &(start..end));
    }
    inlines
}

#[requires(true)]
#[ensures(true)]
fn retain_inline_leaf_range(
    inlines: &mut Vec<CllInline>,
    cursor: &mut usize,
    range: &Range<usize>,
) {
    inlines.retain_mut(|inline| {
        if let CllInline::LanguageSpan {
            kind: CllLanguageSpanKind::Phrase { .. } | CllLanguageSpanKind::StatusMark { .. },
            inlines,
            ..
        } = inline
        {
            retain_inline_leaf_range(inlines, cursor, range);
            !inlines.is_empty()
        } else {
            let index = *cursor;
            *cursor += 1;
            range.contains(&index)
        }
    });
}

#[requires(true)]
#[ensures(ret -> matches!(inline, CllInline::Text(_)))]
fn inline_is_whitespace(inline: &CllInline) -> bool {
    matches!(inline, CllInline::Text(text) if is_all_xml_space(text))
}

#[requires(true)]
#[ensures(ret.chars().all(|character| character.is_ascii_lowercase() || character.is_ascii_digit() || character == '\''))]
pub(crate) fn normalize_valsis_query(text: &str) -> String {
    let normalized = normalize_lojban_input_text(text).unwrap_or_else(|| text.to_owned());
    normalized
        .trim_matches(|character| is_xml_space(character) || character == '.')
        .chars()
        .map(|character| normalize_latin_apostrophe(character).to_ascii_lowercase())
        .filter(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || *character == '\''
        })
        .collect()
}

/// Lojban text with a dictionary link for each word.
///
/// XML whitespace separates words. U+00A0 is content, but it is not part of
/// a Lojban word: the edition writes it where `--` binds two words into one
/// layout cell. So it stays as text between the two links, and no link
/// crosses it.
#[requires(true)]
#[ensures(true)]
fn linked_jbo_text_inlines(text: &str) -> Vec<CllInline> {
    let mut inlines = Vec::new();
    let mut current = String::new();
    let mut in_space = None::<bool>;
    for character in text.chars() {
        let character_is_space = is_xml_space(character) || character == NO_BREAK_SPACE;
        if in_space.is_some_and(|value| value != character_is_space) && !current.is_empty() {
            push_jbo_run(&mut inlines, &current, in_space.unwrap_or(false));
            current.clear();
        }
        in_space = Some(character_is_space);
        current.push(character);
    }
    if !current.is_empty() {
        push_jbo_run(&mut inlines, &current, in_space.unwrap_or(false));
    }
    inlines
}

#[requires(true)]
#[ensures(true)]
fn push_jbo_run(inlines: &mut Vec<CllInline>, run: &str, is_space: bool) {
    if is_space {
        inlines.push(CllInline::Text(run.to_owned()));
        return;
    }
    for (index, segment) in run.split("--").enumerate() {
        if index > 0 {
            inlines.push(CllInline::Text("--".to_owned()));
        }
        if segment.is_empty() {
            continue;
        }
        let query = normalize_valsis_query(segment);
        if query
            .chars()
            .any(|character| character.is_ascii_alphabetic() || character == '\'')
        {
            inlines.push(CllInline::Link {
                target: query,
                inlines: vec![CllInline::Text(segment.to_owned())],
                kind: CllLinkKind::Dictionary,
            });
        } else {
            inlines.push(CllInline::Text(segment.to_owned()));
        }
    }
}

/// An interlinear gloss, laid out the way the book's own HTML build lays it
/// out (`scripts/xml_preprocess.rb`, the `interlinear-gloss` handler, at tag
/// v1.5.0), after the screen reflow (`scripts/interlinear_reflow.rb`).
///
/// `run` is a gloss and the glosses right after it that continue it
/// ([`gloss_run`]). When the run has a `gloss` line, it is aligned: every
/// `jbo` and `gloss` line becomes one row of word cells
/// (`scripts/gloss-cells.rb`, `table_row_by_words`), and every `jbophrase`
/// and `mmlmath` line becomes a full-width row. A line that continues
/// another ([`reflow_gloss_run`]) adds its cells to the row that it
/// continues. `natlang` and `para` lines are notes. All lines keep their
/// source order; each renderer lays them out from that order.
#[requires(run.first().is_some_and(|head| head.has_tag_name("interlinear-gloss")))]
#[bityzba::expensive_requires(run.iter().skip(1).all(|node| continues_previous_gloss(*node)))]
#[ensures(ret.as_ref().is_none_or(|block| matches!(block, CllBlock::InterlinearGloss { itemized: false, .. })))]
fn parse_interlinear_gloss_block(
    run: &[Node<'_, '_>],
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
) -> Option<CllBlock> {
    let head = run[0];
    let reflowed =
        reflow_gloss_run(run).expect("interlinear continuations are checked before chapter import");
    let aligned = run
        .iter()
        .flat_map(|node| interlinear_line_elements(*node))
        .any(|line| line.has_tag_name("gloss"));
    // The lines that join each line that keeps its place, by its position
    // among those lines.
    let mut joined: Vec<Vec<Node<'_, '_>>> = Vec::new();
    for line in &reflowed {
        match line.joins {
            None => joined.push(Vec::new()),
            Some(target) => joined[target].push(line.line),
        }
    }
    let lines = reflowed
        .iter()
        .filter(|line| line.joins.is_none())
        .zip(joined)
        .filter_map(|(kept, joined)| {
            let line = kept.line;
            if let Some(kind) = CllInterlinearNoteKind::parse_tag(line.tag_name().name()) {
                return interlinear_note(line, kind);
            }
            let kind = CllInterlinearRowKind::parse_tag(line.tag_name().name())
                .expect("interlinear lines are checked before chapter import");
            let cells = if aligned && kind.is_word_aligned() {
                let mut cells = interlinear_source_cells(line);
                for continuation in joined {
                    cells.extend(interlinear_source_cells(continuation));
                }
                cells
            } else {
                plain_interlinear_row_cells(line, kind)
            };
            (!cells.is_empty()).then(|| CllInterlinearLine::Row {
                row: new!(CllInterlinearRow { kind, cells }),
            })
        })
        .collect::<Vec<_>>();
    (!lines.is_empty()).then_some(CllBlock::InterlinearGloss {
        id: block_anchor_id_for("interlinear", anchor_mode, context, head),
        aligned,
        itemized: false,
        parse_href: top_level_jbo_parse_href(anchor_mode, run),
        lines,
    })
}

/// Whether the line is a `jbo` or `gloss` line: a row of word cells, which
/// a continuation can join.
#[requires(line.is_element())]
#[ensures(ret == (line.has_tag_name("jbo") || line.has_tag_name("gloss")))]
fn is_word_line(line: Node<'_, '_>) -> bool {
    line.has_tag_name("jbo") || line.has_tag_name("gloss")
}

/// Whether a gloss continues the gloss before it, as the book's screen
/// editions join it (`scripts/interlinear_reflow.rb`, rule 2): its first
/// `jbo` line starts with `…`, and the element right before it is an
/// interlinear gloss. Such a gloss is part of the block of the gloss that
/// it continues.
#[requires(node.is_element())]
#[ensures(true)]
fn continues_previous_gloss(node: Node<'_, '_>) -> bool {
    node.has_tag_name("interlinear-gloss")
        && interlinear_line_elements(node)
            .into_iter()
            .find(|line| line.has_tag_name("jbo"))
            .is_some_and(starts_with_ellipsis)
        && node.prev_sibling_element().is_some_and(|previous| {
            previous.has_tag_name("interlinear-gloss")
                || previous.has_tag_name("interlinear-gloss-itemized")
        })
}

/// A gloss and the glosses right after it that continue it.
#[requires(head.has_tag_name("interlinear-gloss"))]
#[bityzba::expensive_requires(!continues_previous_gloss(head), "the callers start a run only at a gloss that continues no other gloss")]
#[ensures(ret.first() == Some(&head))]
#[expensive_ensures(ret.iter().skip(1).all(|node| continues_previous_gloss(*node)))]
fn gloss_run<'a, 'input>(head: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    let mut run = vec![head];
    while let Some(next) = run
        .last()
        .and_then(|last| last.next_sibling_element())
        .filter(|next| continues_previous_gloss(*next))
    {
        run.push(next);
    }
    run
}

/// One line of a gloss run in the screen layout of the book.
#[invariant(joins.is_none() || line.has_tag_name("jbo") || line.has_tag_name("gloss"), "only a jbo or gloss line joins another row")]
#[derive(Debug, Clone, Copy)]
struct ReflowedLine<'a, 'input> {
    line: Node<'a, 'input>,
    /// `None` when the line keeps its own place. Otherwise the line adds
    /// its cells to a row: the value is the position of that row among the
    /// lines that keep their place.
    joins: Option<usize>,
}

/// The screen layout of a gloss run, as `scripts/interlinear_reflow.rb`
/// (`join!`, at tag v1.5.0) makes it for the online HTML. Returns each line
/// of the run in source order, with the row that it joins.
///
/// The rows of the word table form printed lines: a run of `jbo` rows and
/// the `gloss` rows after it. Notes are not part of a printed line, because
/// the book moves them to a second table (`table_split`). Rule 1: a printed
/// line whose first `jbo` line starts with `…` joins the printed line before
/// it. Rule 2: a gloss that continues the gloss before it
/// ([`continues_previous_gloss`]) joins the last printed line of that gloss.
/// A join adds the n-th row of each kind to the n-th row of that kind. The
/// other lines of a joined gloss keep their place. Rule 3: a `…` with
/// nothing to join only loses its mark.
///
/// The book's build stops with an error on a marked `gloss` line without a
/// marked `jbo` line before it, on a joined gloss after a gloss with other
/// lines than word lines, and on a row with no row to join. This import
/// stops on the same cases. It also stops on cases that the book does not
/// have and that the joined row model cannot show as the book does: a join
/// in a run without a `gloss` line, a gloss that continues another and
/// has a line that does not continue, a join into rows of different widths
/// (the book pads them with empty cells), and a gloss that continues an
/// itemized gloss (checked in [`check_markup`]).
#[requires(!run.is_empty())]
#[bityzba::expensive_requires(run.iter().skip(1).all(|node| continues_previous_gloss(*node)))]
#[expensive_ensures(ret.as_ref().is_ok_and(|lines| lines.len() == run.iter().map(|node| interlinear_line_elements(*node).len()).sum::<usize>()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|lines| lines.iter().enumerate().all(|(index, line)| line.joins.is_none_or(|target| target < lines[..index].iter().filter(|line| line.joins.is_none()).count()))) || ret.is_err())]
fn reflow_gloss_run<'a, 'input>(
    run: &[Node<'a, 'input>],
) -> Result<Vec<ReflowedLine<'a, 'input>>, (Node<'a, 'input>, String)> {
    let aligned = run
        .iter()
        .flat_map(|node| interlinear_line_elements(*node))
        .any(|line| line.has_tag_name("gloss"));
    let mut reflowed: Vec<ReflowedLine<'a, 'input>> = Vec::new();
    // The lines that keep their place, in order.
    let mut kept: Vec<Node<'a, 'input>> = Vec::new();
    // The rows of the printed line that a continuation joins, as positions
    // in `kept`.
    let mut target: Vec<usize> = Vec::new();
    for (position, node) in run.iter().enumerate() {
        if position > 0
            && let Some(line) = interlinear_line_elements(run[position - 1])
                .into_iter()
                .find(|line| !is_word_line(*line))
        {
            return Err((
                line,
                "a gloss that the next gloss continues has only jbo and gloss lines".to_owned(),
            ));
        }
        let mut marked_jbo = false;
        let mut started = false;
        let mut after_gloss = false;
        let mut joining = false;
        let mut joined_jbo = 0;
        let mut joined_gloss = 0;
        for line in interlinear_line_elements(*node) {
            if !is_word_line(line) {
                reflowed.push(new!(ReflowedLine { line, joins: None }));
                kept.push(line);
                continue;
            }
            let gloss = line.has_tag_name("gloss");
            let marked = starts_with_ellipsis(line);
            if gloss && marked && !marked_jbo {
                return Err((
                    line,
                    "a continuation gloss line has no continuation jbo line before it".to_owned(),
                ));
            }
            marked_jbo |= marked && !gloss;
            if !started || (after_gloss && !gloss) {
                joining = if started {
                    marked && !gloss
                } else {
                    position > 0
                };
                if joining && gloss {
                    return Err((
                        line,
                        "a gloss that continues another starts with its jbo line".to_owned(),
                    ));
                }
                if position > 0 && !joining {
                    return Err((
                        line,
                        "every line of a gloss that continues another continues it".to_owned(),
                    ));
                }
                if joining {
                    if !aligned {
                        return Err((
                            line,
                            "a continuation line needs a gloss line in its gloss".to_owned(),
                        ));
                    }
                    let width = |row: usize| {
                        interlinear_source_cells(kept[row]).len()
                            + reflowed
                                .iter()
                                .filter(|line| line.joins == Some(row))
                                .map(|line| interlinear_source_cells(line.line).len())
                                .sum::<usize>()
                    };
                    let widths = target.iter().map(|row| width(*row)).collect::<Vec<_>>();
                    if widths.is_empty()
                        || widths.contains(&0)
                        || widths.iter().any(|width| *width != widths[0])
                    {
                        return Err((
                            line,
                            format!(
                                "the rows that a continuation joins have one width and cells, found widths {widths:?}"
                            ),
                        ));
                    }
                    joined_jbo = 0;
                    joined_gloss = 0;
                } else {
                    target.clear();
                }
                started = true;
            }
            after_gloss = gloss;
            if joining {
                let count = if gloss {
                    &mut joined_gloss
                } else {
                    &mut joined_jbo
                };
                let kind = line.tag_name().name();
                let Some(row) = target
                    .iter()
                    .copied()
                    .filter(|row| kept[*row].has_tag_name(kind))
                    .nth(*count)
                else {
                    return Err((
                        line,
                        format!("a continuation <{kind}> line has no <{kind}> row to join"),
                    ));
                };
                *count += 1;
                reflowed.push(new!(ReflowedLine {
                    line,
                    joins: Some(row),
                }));
            } else {
                target.push(kept.len());
                reflowed.push(new!(ReflowedLine { line, joins: None }));
                kept.push(line);
            }
        }
    }
    Ok(reflowed)
}

/// The line elements of an interlinear gloss, in source order.
#[requires(node.is_element())]
#[ensures(ret.iter().all(|line| line.is_element() && !line.has_tag_name("indexterm")))]
fn interlinear_line_elements<'a, 'input>(node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && !child.has_tag_name("indexterm"))
        .collect()
}

/// A note line of an interlinear gloss, or `None` when it shows nothing.
#[requires(line.is_element())]
#[ensures(true)]
fn interlinear_note(
    line: Node<'_, '_>,
    kind: CllInterlinearNoteKind,
) -> Option<CllInterlinearLine> {
    let inlines = trim_inline_runs(parse_inlines(line));
    (!inlines.is_empty()).then(|| CllInterlinearLine::Note {
        note: new!(CllInterlinearNote { kind, inlines }),
    })
}

/// Whether the visible text of a line starts with `…`, which marks a line
/// that continues the line before it (`xml_preprocess.rb`: "A line that
/// starts with "…" continues the line before it").
#[requires(line.is_element())]
#[ensures(true)]
fn starts_with_ellipsis(line: Node<'_, '_>) -> bool {
    trim_xml_space_start(&raw_text(line)).starts_with('…')
}

/// Checks that each run of `jbo` lines and the run of `gloss` lines after it
/// have the same number of word cells, as the edition's own lint
/// (`scripts/lint-gloss-columns.rb`) requires. Returns the first line that
/// breaks the rule, with its count and the count it must match.
#[requires(node.has_tag_name("interlinear-gloss"))]
#[ensures(true)]
fn check_interlinear_widths<'a, 'input>(
    node: Node<'a, 'input>,
) -> Result<(), (Node<'a, 'input>, String)> {
    let word_lines = interlinear_line_elements(node)
        .into_iter()
        .filter(|line| line.has_tag_name("jbo") || line.has_tag_name("gloss"))
        .collect::<Vec<_>>();
    let mut index = 0;
    while index < word_lines.len() {
        let jbo_end = index
            + word_lines[index..]
                .iter()
                .take_while(|line| line.has_tag_name("jbo"))
                .count();
        let gloss_end = jbo_end
            + word_lines[jbo_end..]
                .iter()
                .take_while(|line| line.has_tag_name("gloss"))
                .count();
        if jbo_end > index && gloss_end > jbo_end {
            let width = interlinear_source_cells(word_lines[index]).len();
            for line in &word_lines[index + 1..gloss_end] {
                let line_width = interlinear_source_cells(*line).len();
                if line_width != width {
                    return Err((
                        *line,
                        format!(
                            "an aligned <{}> line has {line_width} cells, but its group has {width}",
                            line.tag_name().name()
                        ),
                    ));
                }
            }
        }
        index = gloss_end.max(index + 1);
    }
    Ok(())
}

/// Read the edition's explicit alignment notation, as defined by its
/// `scripts/gloss-cells.rb` (`table_row_by_words`, tag v1.5.0). These are
/// layout cells, not Lojban word boundaries. Inline elements each form one
/// cell. This keeps a phrase together and preserves links, places and
/// subscripts instead of flattening them into extra cells.
#[requires(line.has_tag_name("jbo") || line.has_tag_name("gloss"))]
#[ensures(line.first_child().is_some() || ret.is_empty())]
#[ensures(ret.iter().all(|cell| !cell.is_empty()))]
fn interlinear_source_cells(line: Node<'_, '_>) -> Vec<Vec<CllInline>> {
    let lojban = line.has_tag_name("jbo");
    let mut cells = Vec::new();
    let mut merge_with_previous = false;
    // A separator that the previous element fragment could not place at its
    // end. It stays until the cell is complete: a following fragment can
    // join the same cell, and the separator then lies inside the cell.
    let mut trailing_separator = false;
    for child in line.children() {
        if let Some(text) = child.text().filter(|_| child.is_text()) {
            // The source uses -- to bind fragments within a cell. Its XML
            // whitespace separators leave the resulting nonbreaking space
            // intact.
            let joined = text.replace("--", "\u{a0}");
            let mut words = split_xml_space(&joined)
                .filter(|word| *word != "…")
                .peekable();
            while let Some(word) = words.next() {
                let display = match word {
                    "-" => "",
                    "[-]" => "-",
                    _ => word,
                };
                let body = if display.is_empty() {
                    // A blank layout cell still has an inline body, as the
                    // CllInterlinearRow invariant requires. Empty text displays
                    // no dash and preserves that cell's position.
                    vec![CllInline::Text(String::new())]
                } else if lojban {
                    linked_jbo_text_inlines(display)
                } else {
                    vec![CllInline::Text(display.to_owned())]
                };
                append_interlinear_cell(
                    &mut cells,
                    body,
                    merge_with_previous,
                    merge_with_previous && trailing_separator,
                );
                trailing_separator = false;
                let last_word = words.peek().is_none();
                let next = child.next_sibling();
                merge_with_previous = last_word
                    && next.is_some_and(|next| {
                        // "Handle word-subscript": a<subscript>1</subscript>.
                        next.has_tag_name("subscript")
                            // "Handle word-hyphen-quote": lerfu-<quote>c</quote>.
                            || (word.ends_with('-') && next.has_tag_name("quote"))
                            // "Keep attached text with its ... place name. For
                            // a place, whitespace before the element starts a
                            // new cell."
                            || (next.has_tag_name("place")
                                && !text.ends_with(is_xml_space))
                    });
            }
        } else if child.is_element()
            && !child.has_tag_name("indexterm")
            && !is_display_none_element(child)
        {
            let data!(InlineRun {
                leading_separator,
                inlines,
                trailing_separator: child_trailing_separator,
            }) = parse_inline_run(&[child]).into_data();
            let mut inlines = trim_inline_runs(inlines);
            // "A quotation can use the row's no-split marker inside a
            // language span": in a child that names its language, `--` is
            // a no-break space too.
            if xml_lang(child).is_some() {
                decode_join_markers(&mut inlines);
            }
            // A comment cell is not Lojban, even in the Lojban line, and a
            // span in another language links nothing.
            let mut body = if lojban && !child.has_tag_name("comment") {
                link_jbo_text_inlines(inlines)
            } else {
                inlines
            };
            if body.is_empty() {
                body.push(CllInline::Text(String::new()));
            }
            let separator = merge_with_previous && (trailing_separator || leading_separator);
            append_interlinear_cell(&mut cells, body, merge_with_previous, separator);
            trailing_separator = child_trailing_separator;
            // "Handle the text coming right after an element, for example
            // <place>x1</place>--and--… or a trailing punctuation token after
            // <quote>John</quote>." The punctuation token is one or more of
            // `.,;:?!` followed by whitespace or the end of the text.
            merge_with_previous = child.next_sibling().is_some_and(|next| {
                next.is_text()
                    && next.text().is_some_and(|text| {
                        text.starts_with(['=', '-', '/', ']']) || {
                            let rest = text.trim_start_matches(['.', ',', ';', ':', '?', '!']);
                            rest.len() < text.len() && rest.chars().next().is_none_or(is_xml_space)
                        }
                    })
            });
        }
    }
    cells
}

/// Writes each `--` in the text of `inlines` as U+00A0, the way the book's
/// build decodes the no-split marker inside a language span.
#[requires(true)]
#[ensures(true)]
fn decode_join_markers(inlines: &mut Vec<CllInline>) {
    JoinMarkerDecoder.visit_inline_run_mut(inlines);
}

/// The walker behind [`decode_join_markers`].
#[invariant(true)]
struct JoinMarkerDecoder;

#[contract_trait]
impl CllBlockVisitor for JoinMarkerDecoder {
    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_mut(&mut self, inline: &mut CllInline) {
        if let CllInline::Text(text) = inline {
            if text.contains("--") {
                *text = text.replace("--", "\u{a0}");
            }
        } else {
            walk_inline_mut(self, inline);
        }
    }
}

/// Appends one fragment of an interlinear line: as a new cell, or joined to
/// the last cell. A joined fragment gets one space before it when the source
/// has a separator there and both sides hold visible content.
#[requires(!merge_with_previous || !cells.is_empty())]
#[requires(!body.is_empty())]
#[requires(!separator || merge_with_previous)]
#[ensures(cells.last().is_some_and(|cell| !cell.is_empty()))]
#[ensures(cells.len() == old(cells.len()) + usize::from(!merge_with_previous))]
fn append_interlinear_cell(
    cells: &mut Vec<Vec<CllInline>>,
    body: Vec<CllInline>,
    merge_with_previous: bool,
    separator: bool,
) {
    if merge_with_previous {
        let cell = cells
            .last_mut()
            .expect("a continuation has a preceding alignment cell");
        if separator && cell.iter().any(is_visible_inline) && body.iter().any(is_visible_inline) {
            cell.push(CllInline::Text(" ".to_owned()));
        }
        cell.extend(body);
    } else {
        cells.push(body);
    }
}

/// The one cell of a row that is not split into word cells.
#[requires(line.is_element())]
#[ensures(ret.len() <= 1)]
fn plain_interlinear_row_cells(
    line: Node<'_, '_>,
    kind: CllInterlinearRowKind,
) -> Vec<Vec<CllInline>> {
    let body = if kind.is_lojban() {
        lojban_row_inlines(line)
    } else if kind.is_math() {
        let rendered = render_math_node(line, CllMathDisplay::Inline).into_data();
        vec![CllInline::InlineMath {
            text: rendered.text,
            latex: rendered.latex,
            markup: rendered.markup,
        }]
    } else {
        trim_inline_runs(parse_inlines(line))
    };
    if body.is_empty() {
        Vec::new()
    } else {
        vec![body]
    }
}

/// The inlines of a Lojban row that is one cell.
///
/// The row is read in source order. Each run of children between comments
/// is Lojban: its text is linked and its elements keep their typed inlines.
/// A `<comment>` is not Lojban, so it keeps its own inlines and is not
/// linked. The row has no other place for it, so it stays where the book
/// prints it.
#[requires(line.is_element())]
#[ensures(true)]
fn lojban_row_inlines(line: Node<'_, '_>) -> Vec<CllInline> {
    let children = line.children().collect::<Vec<_>>();
    let mut inlines = Vec::new();
    for group in children.split_inclusive(|child| child.has_tag_name("comment")) {
        let (run, comment) = match group.split_last() {
            Some((last, run)) if last.has_tag_name("comment") => (run, Some(*last)),
            _ => (group, None),
        };
        for part in [
            linked_jbo_line_inlines(run),
            comment.map_or_else(Vec::new, |comment| trim_inline_runs(parse_inlines(comment))),
        ] {
            if part.is_empty() {
                continue;
            }
            if !inlines.is_empty() {
                inlines.push(CllInline::Text(" ".to_owned()));
            }
            inlines.extend(part);
        }
    }
    inlines
}

/// An itemized interlinear gloss: each child element of a `jbo` or `gloss`
/// line is one cell (`xml_preprocess.rb`, the `interlinear-gloss-itemized`
/// handler). `natlang` and `comment` lines are notes. All lines keep their
/// source order.
#[requires(node.has_tag_name("interlinear-gloss-itemized"))]
#[ensures(ret.as_ref().is_none_or(|block| matches!(block, CllBlock::InterlinearGloss { aligned: true, itemized: true, .. })))]
fn parse_interlinear_gloss_itemized_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
) -> Option<CllBlock> {
    let lines = interlinear_line_elements(node)
        .into_iter()
        .filter_map(|line| {
            if let Some(kind) = CllInterlinearNoteKind::parse_tag(line.tag_name().name()) {
                return interlinear_note(line, kind);
            }
            itemized_interlinear_row(line).map(|row| CllInterlinearLine::Row { row })
        })
        .collect::<Vec<_>>();
    (!lines.is_empty()).then_some(CllBlock::InterlinearGloss {
        id: block_anchor_id_for("interlinear", anchor_mode, context, node),
        aligned: true,
        itemized: true,
        parse_href: top_level_jbo_parse_href(anchor_mode, &[node]),
        lines,
    })
}

#[requires(line.has_tag_name("jbo") || line.has_tag_name("gloss"))]
#[ensures(true)]
fn itemized_interlinear_row(line: Node<'_, '_>) -> Option<CllInterlinearRow> {
    let kind = CllInterlinearRowKind::parse_tag(line.tag_name().name())
        .expect("itemized lines are checked before chapter import");
    let cells = line
        .children()
        .filter_map(|child| collect_interlinear_cell(child, kind))
        .map(trim_inline_runs)
        .filter(|cell| !cell.is_empty())
        .collect::<Vec<_>>();
    (!cells.is_empty()).then_some(new!(CllInterlinearRow { kind, cells }))
}

/// One cell of an itemized row. A Lojban cell keeps its typed inlines, such
/// as places, and links its own text; a comment is a cell of its own and is
/// not Lojban, even in a Lojban row.
#[requires(true)]
#[ensures(true)]
fn collect_interlinear_cell(
    node: Node<'_, '_>,
    kind: CllInterlinearRowKind,
) -> Option<Vec<CllInline>> {
    if node.is_text() {
        let text = normalized_plain_text(node.text().unwrap_or_default());
        if text.is_empty() {
            return None;
        }
        return Some(if kind.is_lojban() {
            linked_jbo_text_inlines(&text)
        } else {
            vec![CllInline::Text(text)]
        });
    }
    if !node.is_element() || node.has_tag_name("indexterm") {
        return None;
    }
    let inlines = trim_inline_runs(parse_inlines(node));
    if !kind.is_lojban() || node.has_tag_name("comment") {
        return Some(inlines);
    }
    let inlines = link_jbo_text_inlines(inlines);
    Some(if node.has_tag_name("elidable") {
        vec![CllInline::Elidable {
            shown: visible_text(node),
            forced: attr_string(node, "elidable")
                .is_some_and(|value| value.eq_ignore_ascii_case("false")),
            inlines,
        }]
    } else {
        inlines
    })
}

/// The text of one cmavo or gismu cell.
///
/// Child elements contribute their text with no added spaces. `visible_text`
/// pads each child, so `<gismu>[<valsi>jundi</valsi>]</gismu>` would become
/// `[ jundi ]`. This helper keeps `[jundi]`.
#[requires(cell.is_element())]
#[ensures(trim_xml_space(&ret) == ret)]
#[ensures(!ret.contains(['\t', '\n', '\r']) && !ret.contains("  "))]
pub(crate) fn cmavo_or_gismu_cell_text(cell: Node<'_, '_>) -> String {
    let mut text = String::new();
    append_cmavo_or_gismu_cell_text(cell, &mut text);
    normalized_plain_text(&text)
}

/// Append the cell text into `text`.
///
/// Child elements add their text with no extra string of their own. Index
/// terms, anchors, and hidden subtrees add nothing.
#[requires(node.is_element())]
#[ensures(text.len() >= old(text.len()))]
fn append_cmavo_or_gismu_cell_text(node: Node<'_, '_>, text: &mut String) {
    for child in node.children() {
        if child.is_text() {
            text.push_str(child.text().unwrap_or_default());
        } else if child.is_element() && !is_skipped_text_child(child) {
            append_cmavo_or_gismu_cell_text(child, text);
        }
    }
}

/// One cell of a cmavo entry.
///
/// A `cmavo` or `gismu` cell gets one cell-level dictionary decision. When
/// the cell is only adjacent `valsi` elements, rule 12 applies before empty
/// text is discarded. Rule 12 starts on a `cmavo` or `gismu` tag. A `valsi`
/// part is not a rule-12 cell. Each remaining element keeps its own tree
/// choice. Zero or one remaining part stays a rule-12 cell.
/// `glossary="false"` leaves the cell unlinked. The mark can sit on the cell
/// or on a skipped hidden child. `valid="false"` and `valid="maybe"` leave
/// the cell unlinked when the text is not one bare lujvo. A rule-12 cell
/// folds those hidden marks with the cell mark. The cell spelling is the
/// text that fold judges. A lujvo mark stays a lujvo only when that spelling
/// is one bare lujvo. Any other hidden mark leaves the cell unlinked. The
/// rule-12 fold does not unwrap a bracket pair. A lujvo mark does not opt
/// the cell out when the spelling is one bare lujvo. The ordinary dictionary
/// lookup then decides the link. A mark does not add a link that the
/// unmarked cell lacks. A lujvo mark that misses the dictionary stores a
/// marked span. A single-word cell and a rule-12 cell use the same lookup.
/// A single-word cell unwraps one bracket pair on the cell text and on every
/// descendant. The brackets stay outside a dictionary link and outside an
/// opted-out span. A rule-12 cell judges the joined spelling and does not
/// unwrap that pair. The same mark on one part leaves that part unlinked
/// when the part is not one bare lujvo. A lujvo part uses the same lookup.
/// A lujvo part that misses stores a marked span. A cell lujvo mark uses
/// that same miss for each part.
/// An unlinked marked part stays searchable. Every `valsi` element adds its
/// own text to the cell. Word search tags that text with the same
/// normalization as a link. The tag stays when the word renders as a link,
/// as a Lojban span, or inside cell text. A cell that is not a run of
/// adjacent valsi elements uses the same choice. A lujvo mark whose own word
/// is not one bare lujvo leaves that cell unlinked. Every other cell keeps
/// the inline links that the rest of the book uses.
#[requires(cell.is_element())]
#[ensures(match ret.as_data() {
    data!(CllCmavoListCell::Word { .. }) => {
        cell.has_tag_name("cmavo") || cell.has_tag_name("gismu")
    }
    data!(CllCmavoListCell::Adjacent { inlines, .. }) => {
        (cell.has_tag_name("cmavo") || cell.has_tag_name("gismu"))
            && inlines.iter().all(|inline| match inline {
                CllInline::Link {
                    kind: CllLinkKind::Dictionary,
                    inlines,
                    ..
                } => matches!(inlines.as_slice(), [CllInline::Text(_)]),
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase | CllLanguageSpanKind::MarkedValsi,
                    inlines,
                    ..
                } => matches!(inlines.as_slice(), [CllInline::Text(_)]),
                _ => false,
            })
    }
    data!(CllCmavoListCell::Other { .. }) => {
        !(cell.has_tag_name("cmavo") || cell.has_tag_name("gismu"))
            || cell.descendants().any(|node| {
                node.is_element()
                    && element_language(node).is_some_and(|language| !language.is_lojban())
            })
    }
})]
fn parse_cmavo_entry_cell(cell: Node<'_, '_>) -> CllCmavoListCell {
    let is_word_column = cell.has_tag_name("cmavo") || cell.has_tag_name("gismu");
    // A word column whose own language is not Lojban is not a Lojban word,
    // so it is an ordinary cell, with no links of its own. A word column
    // that holds a span in another language mixes Lojban and that language,
    // which no word cell shape can hold, so it is an ordinary cell too: its
    // own text stays Lojban and gets links, and the span keeps its language.
    if is_word_column {
        if element_language(cell).is_some_and(|language| !language.is_lojban()) {
            return new!(CllCmavoListCell::Other {
                inlines: trim_inline_runs(parse_inlines(cell)),
                language: element_language(cell),
            });
        }
        if cell.descendants().skip(1).any(|descendant| {
            descendant.is_element()
                && element_language(descendant).is_some_and(|language| !language.is_lojban())
        }) {
            return new!(CllCmavoListCell::Other {
                inlines: link_jbo_text_inlines(trim_inline_runs(parse_inlines(cell))),
                language: element_language(cell),
            });
        }
    }
    if is_word_column {
        let valsi_words = valsi_element_words(cell);
        if let Some(parts) = adjacent_valsi_parts(cell) {
            let cell_text = cmavo_or_gismu_cell_text(cell);
            // Rule 12 renders each part as its own span. A bracket pair in
            // that spelling is not the single-word bracket form, so the cell
            // mark judges the joined text.
            let cell_choice = cmavo_cell_link_choice(cell, &cell_text, true);
            let inlines = parts
                .iter()
                .map(|part| rule12_part_inline(part, cell_choice))
                .collect();
            return new!(CllCmavoListCell::Adjacent {
                inlines,
                valsi_words,
            });
        }
        let text = cmavo_or_gismu_cell_text(cell);
        let inlines = match cmavo_cell_link_choice(cell, &text, false) {
            MarkedWordLink::Unlinked => marked_unlinked_cell_inlines(&text),
            MarkedWordLink::Lujvo => lujvo_cell_inlines(&text),
            MarkedWordLink::Ordinary => cmavo_or_gismu_cell_inlines(&text),
        };
        return new!(CllCmavoListCell::Word {
            inlines,
            valsi_words,
        });
    }
    new!(CllCmavoListCell::Other {
        inlines: trim_inline_runs(parse_inlines(cell)),
        language: element_language(cell),
    })
}

/// One rule-12 part.
///
/// An opt-out stores a marked span. A lujvo mark that misses the dictionary
/// stores a marked span. The cell mark and the part mark share that lookup.
/// Every other part uses the dictionary lookup.
#[requires(!part.text.is_empty())]
#[ensures(matches!(
    ret,
    CllInline::Link { .. } | CllInline::LanguageSpan { .. }
))]
fn rule12_part_inline(part: &AdjacentValsiPart, cell_choice: MarkedWordLink) -> CllInline {
    let opted_out = matches!(cell_choice, MarkedWordLink::Unlinked)
        || matches!(part.choice, MarkedWordLink::Unlinked);
    let lujvo = matches!(cell_choice, MarkedWordLink::Lujvo)
        || matches!(part.choice, MarkedWordLink::Lujvo);
    if opted_out {
        return marked_valsi_span(&part.text);
    }
    if lujvo {
        return lujvo_word_inline(&part.text);
    }
    cmavo_valsi_part_inline(&part.text)
}

/// The text of each visible `valsi` element under `cell`.
///
/// The walk uses the same child skip as the cell text. A hidden subtree adds
/// nothing. Nested elements are included. The result is the search list for
/// the cell. It does not come from the shape of the joined cell text.
#[requires(cell.is_element())]
#[ensures(ret.iter().all(|word| !word.is_empty()))]
fn valsi_element_words(cell: Node<'_, '_>) -> Vec<String> {
    let mut words = Vec::new();
    collect_valsi_element_words(cell, &mut words);
    words
}

/// Append each visible `valsi` element under `node`.
#[requires(node.is_element())]
#[ensures(words.len() >= old(words.len()))]
#[ensures(words.iter().skip(old(words.len())).all(|word| !word.is_empty()))]
fn collect_valsi_element_words(node: Node<'_, '_>, words: &mut Vec<String>) {
    for child in node.children() {
        if !child.is_element() || is_skipped_text_child(child) {
            continue;
        }
        if child.has_tag_name("valsi") {
            let mut raw = String::new();
            append_cmavo_or_gismu_cell_text(child, &mut raw);
            let text = normalized_plain_text(&raw);
            if !text.is_empty() {
                words.push(text);
            }
        }
        collect_valsi_element_words(child, words);
    }
}

/// One valsi element inside a cell of adjacent parts.
///
/// `text` is the spelling after whitespace is collapsed and trimmed.
/// `choice` is the raw tree choice for this part. `Unlinked` leaves the
/// part out of a dictionary link. `Lujvo` and `Ordinary` use the dictionary
/// lookup.
#[invariant(!text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct AdjacentValsiPart {
    text: String,
    choice: MarkedWordLink,
}

/// The valsi parts of a cmavo or gismu cell whose whole content is those elements.
///
/// Rule 12 starts on a `cmavo` or `gismu` tag. A `valsi` that itself holds
/// `valsi` children is not a rule-12 cell. Two or more `valsi` elements
/// qualify when no text sits between them or around them. That count includes
/// an empty element, so rule 12 is decided before empty text is discarded.
/// `Some` with fewer than two parts still means rule 12. Whitespace between
/// elements is text. An empty element is not a part, so it is left out of the
/// list. An index term, an anchor, and a hidden subtree are not text. Each
/// part uses the raw tree choice on its own spelling. Brackets stay in that
/// spelling.
#[requires(cell.is_element())]
#[ensures(ret.is_some() -> (cell.has_tag_name("cmavo") || cell.has_tag_name("gismu")))]
#[ensures(ret.as_ref().is_none_or(|parts| parts.iter().all(|part| !part.text.is_empty())))]
fn adjacent_valsi_parts(cell: Node<'_, '_>) -> Option<Vec<AdjacentValsiPart>> {
    if !(cell.has_tag_name("cmavo") || cell.has_tag_name("gismu")) {
        return None;
    }
    let mut parts = Vec::new();
    let mut valsi_count = 0usize;
    for child in cell.children() {
        if child.is_text() {
            if !child.text().unwrap_or_default().is_empty() {
                return None;
            }
            continue;
        }
        if !child.is_element() || is_skipped_text_child(child) {
            continue;
        }
        if !child.has_tag_name("valsi") {
            return None;
        }
        valsi_count += 1;
        let mut raw = String::new();
        append_cmavo_or_gismu_cell_text(child, &mut raw);
        let text = normalized_plain_text(&raw);
        // An empty element is still the rule-12 shape. Leave it out of the
        // part list so each remaining part keeps its own link.
        if text.is_empty() {
            continue;
        }
        let choice = tree_link_choice(child, &text, TreeSpelling::Raw);
        parts.push(new!(AdjacentValsiPart { text, choice }));
    }
    (valsi_count >= 2).then_some(parts)
}

/// True when `element` sits in a skipped child of `cell`.
///
/// A skipped child is an index term, an anchor, or display-none text. The
/// child itself counts. An element inside that child counts. A visible part
/// does not count.
#[requires(cell.is_element())]
#[requires(element.is_element())]
// The walk is the function body. A second copy can agree with the same defect.
#[ensures(true)]
fn hidden_mark_element(cell: Node<'_, '_>, element: Node<'_, '_>) -> bool {
    let mut cursor = element;
    loop {
        let Some(parent) = cursor.parent() else {
            return false;
        };
        if parent == cell {
            return is_skipped_text_child(cursor);
        }
        if !parent.is_element() {
            return false;
        }
        cursor = parent;
    }
}

/// The link choice for one cmavo or gismu cell.
///
/// A rule-12 cell folds the cell mark and every mark under a skipped child.
/// The spelling is the joined cell text.
/// That fold uses `TreeSpelling::Raw`. A single-word cell uses the tree
/// choice and unwraps one bracket pair. Both paths call `fold_marked_links`.
/// The builder and the audit both call this function.
#[requires(cell.is_element())]
#[requires(is_rule12 -> (cell.has_tag_name("cmavo") || cell.has_tag_name("gismu")))]
#[ensures(attr_value(cell, "glossary") == Some("false") -> matches!(ret, MarkedWordLink::Unlinked))]
#[bityzba::expensive_ensures(matches!(ret, MarkedWordLink::Lujvo) -> cell.descendants().any(
    |element| {
        element.is_element()
            && attr_value(element, "glossary") != Some("false")
            && matches!(attr_value(element, "valid"), Some("false" | "maybe"))
    }
))]
fn cmavo_cell_link_choice(cell: Node<'_, '_>, text: &str, is_rule12: bool) -> MarkedWordLink {
    if is_rule12 {
        return fold_marked_links(cell, text, TreeSpelling::Raw, |element| {
            hidden_mark_element(cell, element)
        });
    }
    tree_link_choice(cell, text, TreeSpelling::UnwrapBracket)
}

/// True when this cell stays out of a dictionary link.
///
/// `glossary="false"` on the cell stays out. `glossary="false"` on a skipped
/// hidden child also stays out for a rule-12 cell. `valid="false"` and
/// `valid="maybe"` stay out when the judged cell text is not one bare lujvo.
/// A lujvo choice is not an opt-out. The dictionary lookup then decides the
/// link. The choice is `cmavo_cell_link_choice`.
#[cfg(test)]
#[requires(cell.is_element())]
#[ensures(attr_value(cell, "glossary") == Some("false") -> ret)]
#[bityzba::expensive_ensures(ret -> cell.descendants().any(|element| {
    element.is_element()
        && (attr_value(element, "glossary") == Some("false")
            || matches!(attr_value(element, "valid"), Some("false" | "maybe")))
}))]
pub(crate) fn cmavo_cell_opted_out(cell: Node<'_, '_>) -> bool {
    let text = cmavo_or_gismu_cell_text(cell);
    let is_rule12 = adjacent_valsi_parts(cell).is_some();
    matches!(
        cmavo_cell_link_choice(cell, &text, is_rule12),
        MarkedWordLink::Unlinked
    )
}

/// The link choice for one element.
///
/// `glossary="false"` stays unlinked. `valid="false"` and `valid="maybe"`
/// stay unlinked unless `text` is one bare lujvo. The morphology parser
/// decides that. It uses the same options vlacku uses for a word. A
/// morphology error stays unlinked. More than one word stays unlinked. A
/// word that is not bare stays unlinked. A quote, a zei compound, and a
/// letteral are not bare.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkedWordLink {
    Ordinary,
    Unlinked,
    Lujvo,
}

#[requires(node.is_element())]
#[ensures(attr_value(node, "glossary") == Some("false") -> matches!(ret, MarkedWordLink::Unlinked))]
#[ensures(matches!(ret, MarkedWordLink::Lujvo) -> matches!(attr_value(node, "valid"), Some("false" | "maybe")))]
#[ensures(matches!(ret, MarkedWordLink::Ordinary) -> {
    attr_value(node, "glossary") != Some("false")
        && !matches!(attr_value(node, "valid"), Some("false" | "maybe"))
})]
#[ensures(matches!(ret, MarkedWordLink::Unlinked) -> {
    attr_value(node, "glossary") == Some("false")
        || matches!(attr_value(node, "valid"), Some("false" | "maybe"))
})]
fn marked_word_link(node: Node<'_, '_>, text: &str) -> MarkedWordLink {
    if attr_value(node, "glossary") == Some("false") {
        return MarkedWordLink::Unlinked;
    }
    if matches!(attr_value(node, "valid"), Some("false" | "maybe")) {
        if single_bare_lujvo(text) {
            return MarkedWordLink::Lujvo;
        }
        return MarkedWordLink::Unlinked;
    }
    MarkedWordLink::Ordinary
}

/// True when trimmed `text` is one bare lujvo.
///
/// The check uses the single-word lexer. That lexer reads one written word.
/// It does not erase `si` or `su`. It does not attach a second word. The
/// word span must cover the trimmed text. A pause period can sit outside
/// that span. Morphology treats that period as part of the written word.
/// Any other extra character is not one bare lujvo. The options are
/// `MorphologyOptions::default`. Vlacku starts from those options and adds
/// only a cancellation flag. This importer has no flag, so the dialect is
/// the same.
#[requires(true)]
#[ensures(trim_xml_space(text).is_empty() -> !ret)]
#[ensures(trim_xml_space(text).contains(is_xml_space) -> !ret)]
fn single_bare_lujvo(text: &str) -> bool {
    let text = trim_xml_space(text);
    if text.is_empty() {
        return false;
    }
    let Ok(Some(word)) = jbotci_morphology::lex_single_word_shape(
        text,
        &jbotci_morphology::MorphologyOptions::default(),
    ) else {
        return false;
    };
    if word.kind() != jbotci_morphology::WordKind::Lujvo {
        return false;
    }
    let span = word.span();
    text.chars()
        .enumerate()
        .filter(|(index, _)| *index < span.char_start || *index >= span.char_end)
        .all(|(_, character)| jbotci_morphology::is_period_character(character))
}

/// The spelling a mark judges.
///
/// A bracketed dictionary word uses the inner word. Every other spelling
/// stays as written.
#[requires(true)]
#[ensures(
    ret == text
        || (text.starts_with('[')
            && text.ends_with(']')
            && text.len() == ret.len() + 2
            && &text[1..text.len() - 1] == ret)
)]
fn cell_decision_word(text: &str) -> &str {
    bracketed_dictionary_word(text).unwrap_or(text)
}

/// How a tree choice reads a spelling.
///
/// `Raw` keeps the caller spelling and every descendant spelling as written.
/// A paragraph valsi and a rule-12 part use `Raw`. `UnwrapBracket` reads the
/// inner word of one bracket pair. A single-word cell uses `UnwrapBracket`
/// for the cell and for every descendant.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TreeSpelling {
    Raw,
    UnwrapBracket,
}

/// The spelling a mark judges under `mode`.
///
/// `Raw` returns `text`. `UnwrapBracket` returns the inner word of one
/// bracket pair when that word is a dictionary token. Every other spelling
/// stays as written.
#[requires(true)]
#[ensures(match mode {
    TreeSpelling::Raw => ret == text,
    TreeSpelling::UnwrapBracket => {
        ret == text
            || (text.starts_with('[')
                && text.ends_with(']')
                && text.len() == ret.len() + 2
                && &text[1..text.len() - 1] == ret)
    }
})]
fn spelling_for_mark<'a>(text: &'a str, mode: TreeSpelling) -> &'a str {
    match mode {
        TreeSpelling::Raw => text,
        TreeSpelling::UnwrapBracket => cell_decision_word(text),
    }
}

/// The strictest mark in this element and its descendants.
///
/// `spelling` is the text this caller shows for the element. `mode` selects
/// how that text and each descendant text are judged. An opt-out wins. A
/// lujvo mark links only when the judged caller spelling is one bare lujvo.
/// No mark stays ordinary. The fold is `fold_marked_links`.
#[requires(node.is_element())]
#[ensures(attr_value(node, "glossary") == Some("false") -> matches!(ret, MarkedWordLink::Unlinked))]
#[ensures(
    attr_value(node, "glossary") != Some("false")
        && matches!(attr_value(node, "valid"), Some("false" | "maybe"))
        && (trim_xml_space(spelling).is_empty() || trim_xml_space(spelling).contains(is_xml_space))
        -> matches!(ret, MarkedWordLink::Unlinked)
)]
#[bityzba::expensive_ensures(matches!(ret, MarkedWordLink::Lujvo) -> node.descendants().any(
    |element| {
        element.is_element()
            && attr_value(element, "glossary") != Some("false")
            && matches!(attr_value(element, "valid"), Some("false" | "maybe"))
    }
))]
fn tree_link_choice(node: Node<'_, '_>, spelling: &str, mode: TreeSpelling) -> MarkedWordLink {
    fold_marked_links(node, spelling, mode, |_| true)
}

/// The strictest mark among the root and the elements `include` keeps.
///
/// The root always counts. `spelling` is the text the caller shows for the
/// root. `mode` selects how each spelling is judged. An opt-out wins. A
/// lujvo mark stays a lujvo only when that caller spelling is one bare lujvo.
/// A single-word cell and a rule-12 cell both call this function.
#[requires(root.is_element())]
#[ensures(attr_value(root, "glossary") == Some("false") -> matches!(ret, MarkedWordLink::Unlinked))]
#[ensures(
    attr_value(root, "glossary") != Some("false")
        && matches!(attr_value(root, "valid"), Some("false" | "maybe"))
        && (trim_xml_space(spelling).is_empty() || trim_xml_space(spelling).contains(is_xml_space))
        -> matches!(ret, MarkedWordLink::Unlinked)
)]
#[bityzba::expensive_ensures(matches!(ret, MarkedWordLink::Lujvo) -> root.descendants().any(
    |element| {
        element.is_element()
            && attr_value(element, "glossary") != Some("false")
            && matches!(attr_value(element, "valid"), Some("false" | "maybe"))
    }
))]
fn fold_marked_links<'a, 'input>(
    root: Node<'a, 'input>,
    spelling: &str,
    mode: TreeSpelling,
    include: impl Fn(Node<'a, 'input>) -> bool,
) -> MarkedWordLink {
    let decision = spelling_for_mark(spelling, mode);
    let mut saw_lujvo = false;
    for element in root.descendants() {
        if !element.is_element() || (element != root && !include(element)) {
            continue;
        }
        let owned;
        let raw = if element == root {
            spelling
        } else {
            owned = cmavo_or_gismu_cell_text(element);
            owned.as_str()
        };
        match marked_word_link(element, spelling_for_mark(raw, mode)) {
            MarkedWordLink::Unlinked => return MarkedWordLink::Unlinked,
            MarkedWordLink::Lujvo => saw_lujvo = true,
            MarkedWordLink::Ordinary => {}
        }
    }
    if saw_lujvo && single_bare_lujvo(decision) {
        MarkedWordLink::Lujvo
    } else if saw_lujvo {
        MarkedWordLink::Unlinked
    } else {
        MarkedWordLink::Ordinary
    }
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_cmavo_list_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
) -> Option<CllBlock> {
    let entry_rows = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("cmavo-entry"))
        .map(|entry| {
            entry
                .children()
                .filter(Node::is_element)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let column_count = entry_rows.iter().map(Vec::len).max().unwrap_or(0);
    if column_count == 0 {
        return None;
    }
    let header_cells = child_element(node, "cmavo-list-head")
        .map(|head| head.children().filter(Node::is_element).collect::<Vec<_>>())
        .unwrap_or_default();
    let headers = header_cells
        .iter()
        .map(|cell| trim_inline_runs(parse_inlines(*cell)))
        .filter(|body| !body.is_empty())
        .collect::<Vec<_>>();
    let rows = entry_rows
        .iter()
        .map(|entry_cells| {
            (0..column_count)
                .map(|index| {
                    entry_cells
                        .get(index)
                        .map(|cell| parse_cmavo_entry_cell(*cell))
                        .unwrap_or_else(|| {
                            new!(CllCmavoListCell::Other {
                                inlines: Vec::new(),
                                language: None,
                            })
                        })
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let titles = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("title"))
        .map(parse_inlines)
        .map(trim_inline_runs)
        .filter(|body| !body.is_empty())
        .collect::<Vec<_>>();
    Some(CllBlock::CmavoList {
        id: block_anchor_id_for("cmavo-list", anchor_mode, context, node),
        titles,
        headers,
        rows,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_lojbanization_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
) -> Option<CllBlock> {
    let lines = node
        .children()
        .filter(|child| child.is_element() && !child.has_tag_name("indexterm"))
        .filter_map(|line| {
            let kind = CllLojbanizationLineKind::parse_tag(line.tag_name().name())?;
            let data!(LineParts { body, comment }) =
                parse_line_parts(line, kind.is_lojban())?.into_data();
            Some(new!(CllLojbanizationLine {
                kind,
                body,
                comment,
            }))
        })
        .collect::<Vec<_>>();
    (!lines.is_empty()).then_some(CllBlock::Lojbanization {
        id: block_anchor_id_for("lojbanization", anchor_mode, context, node),
        lines,
    })
}

#[requires(node.is_element())]
#[ensures(true)]
fn parse_lujvo_making_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    anchor_mode: AnchorMode,
) -> Option<CllBlock> {
    let parts = node
        .children()
        .filter(|child| child.is_element() && !child.has_tag_name("indexterm"))
        .filter_map(|part| {
            let kind = CllLujvoPartKind::parse_tag(part.tag_name().name())?;
            let data!(LineParts { body, comment }) =
                parse_line_parts(part, kind.is_lojban())?.into_data();
            Some(new!(CllLujvoPart {
                kind,
                body,
                comment,
            }))
        })
        .collect::<Vec<_>>();
    (!parts.is_empty()).then_some(CllBlock::LujvoMaking {
        id: block_anchor_id_for("lujvo-making", anchor_mode, context, node),
        parts,
    })
}

/// The body and the comment of one lojbanization or lujvo-making line.
#[invariant(!body.is_empty() || comment.is_some(), "a line shows something")]
#[derive(Debug)]
struct LineParts {
    body: Vec<CllInline>,
    comment: Option<CllLineComment>,
}

/// Split a lojbanization or lujvo-making line into its body and its comment,
/// or `None` when the line shows nothing.
///
/// The body comes from every child except the `<comment>`. A Lojban body
/// links its text to the dictionary and keeps a typed inline for each child
/// element. The comment keeps its own inlines and its `xml:lang`, and is
/// never linked as Lojban.
#[requires(line.is_element())]
#[requires(
    line.children().filter(|child| child.has_tag_name("comment")).count() <= 1,
    "a line has at most one comment"
)]
#[ensures(true)]
fn parse_line_parts(line: Node<'_, '_>, lojban: bool) -> Option<LineParts> {
    let body_nodes = line
        .children()
        .filter(|child| {
            child.is_text()
                || (child.is_element()
                    && !child.has_tag_name("comment")
                    && !child.has_tag_name("indexterm"))
        })
        .collect::<Vec<_>>();
    let body = if lojban {
        linked_jbo_line_inlines(&body_nodes)
    } else {
        trim_inline_runs(parse_inline_nodes(&body_nodes))
    };
    let comment = child_element(line, "comment").and_then(|comment| {
        let inlines = trim_inline_runs(parse_inlines(comment));
        (!inlines.is_empty()).then(|| {
            new!(CllLineComment {
                language: element_language(comment),
                inlines,
            })
        })
    });
    (!body.is_empty() || comment.is_some()).then(|| new!(LineParts { body, comment }))
}

/// The inlines of a Lojban line from its child nodes.
///
/// Text is linked word by word to the dictionary. Each child element keeps
/// its typed inline: only plain text that an element reduces to is linked.
/// A `<comment>` is not Lojban, so the caller must take it out first.
///
/// Linking puts each run of whitespace in a text inline of its own, so the
/// whitespace at the edges of the line can be dropped as whole inlines.
#[requires(
    nodes.iter().all(|node| !node.has_tag_name("comment")),
    "a comment is never read as Lojban"
)]
#[ensures(ret.first().is_none_or(|inline| !inline_is_whitespace(inline)))]
#[ensures(ret.last().is_none_or(|inline| !inline_is_whitespace(inline)))]
fn linked_jbo_line_inlines(nodes: &[Node<'_, '_>]) -> Vec<CllInline> {
    let mut inlines = link_jbo_text_inlines(trim_inline_runs(parse_inline_nodes(nodes)));
    while inlines.last().is_some_and(inline_is_whitespace) {
        inlines.pop();
    }
    let leading = inlines
        .iter()
        .take_while(|inline| inline_is_whitespace(inline))
        .count();
    inlines.drain(..leading);
    inlines
}

/// Link each top-level text inline as Lojban, and keep every other inline as
/// it is.
#[requires(true)]
#[ensures(true)]
fn link_jbo_text_inlines(inlines: Vec<CllInline>) -> Vec<CllInline> {
    let mut linked = Vec::with_capacity(inlines.len());
    for inline in inlines {
        match inline {
            CllInline::Text(text) => linked.extend(linked_jbo_text_inlines(&text)),
            inline => linked.push(inline),
        }
    }
    linked
}

/// One term of an index entry, from a `primary`, `secondary`, `tertiary` or
/// `see` element. A term with no visible text is no term.
#[requires(node.is_element())]
#[expensive_ensures(ret.as_ref().is_none_or(|term| term.sort_text == visible_text(node)))]
fn index_term(node: Node<'_, '_>) -> Option<CllIndexTerm> {
    let sort_text = visible_text(node);
    let inlines = trim_inline_runs(parse_inlines(node));
    (!sort_text.is_empty() && !inlines.is_empty()).then(|| {
        new!(CllIndexTerm {
            inlines,
            language: element_language(node),
            sort_text,
        })
    })
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn attr_string(node: Node<'_, '_>, name: &str) -> Option<String> {
    attr_value(node, name).map(str::to_owned)
}

/// The typed designation of a paragraph-bearing element, from its DocBook
/// `role` and `condition`.
#[requires(node.is_element())]
#[ensures(true)]
fn paragraph_role(node: Node<'_, '_>) -> Option<CllParagraphRole> {
    CllParagraphRole::parse(attr_value(node, "role")?, attr_value(node, "condition"))
        .expect("status notes are checked before chapter import")
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn visible_text(node: Node<'_, '_>) -> String {
    normalized_plain_text(&visible_text_raw(node))
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn visible_text_raw(node: Node<'_, '_>) -> String {
    visible_text_raw_with(node, XmlTextReading::Book)
}

/// How a reader of the book's XML writes the visible text.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XmlTextReading {
    /// Every text that people read, search or embed. A quotation has its
    /// marks, and a space stands only where the source has XML whitespace,
    /// the same rule as the inline model (#1401). An element boundary adds
    /// no space, so a word before a period reads `John.`.
    Book,
    /// Only the hash behind a synthetic block id. The published ids were
    /// hashed from text without quotation marks and with a space on each
    /// side of every child element other than a formula. Links to the ids
    /// must keep working, so this reading keeps that text.
    BlockId,
}

/// The visible text of `node` in the given reading.
#[requires(node.is_element())]
#[ensures(true)]
fn visible_text_raw_with(node: Node<'_, '_>, reading: XmlTextReading) -> String {
    if is_math_root(node) {
        return render_math_text(node);
    }
    let mut output = String::new();
    if reading == XmlTextReading::Book && node.has_tag_name("quote") {
        // A quotation reads with its marks, the way the book shows it
        // (`crate::quote`). The marks hold the quoted text tight, so the
        // XML whitespace at the two ends of the body goes outside them, as
        // the inline model places it (#1401). A quotation with no visible
        // text gives no marks, so only its whitespace stays.
        let mut body = String::new();
        append_visible_children(node, reading, |_| true, &mut body);
        let quoted = trim_xml_space(&body);
        if quoted.is_empty() {
            output = body;
        } else {
            let marks = QuoteDepth::of_node(node).marks();
            output.push_str(&body[..body.len() - trim_xml_space_start(&body).len()]);
            output.push(marks.open);
            output.push_str(quoted);
            output.push(marks.close);
            output.push_str(&body[trim_xml_space_end(&body).len()..]);
        }
    } else {
        append_visible_children(node, reading, |_| true, &mut output);
    }
    output
}

/// Whether `node` is the root of a formula. The import reads MathML only
/// under these two elements.
#[requires(true)]
#[ensures(ret -> node.is_element())]
fn is_math_root(node: Node<'_, '_>) -> bool {
    node.has_tag_name("mmlmath") || node.has_tag_name("mmlinlinemath")
}

/// The visible text of a line element, such as `jbo` or `natlang`, without
/// its `<comment>`.
///
/// A comment annotates its line and is not part of the line's text, so the
/// text of a Lojban line holds only Lojban.
#[requires(line.is_element())]
#[ensures(trim_xml_space(&ret) == ret.as_str())]
pub(crate) fn line_text_without_comment(line: Node<'_, '_>) -> String {
    let mut text = String::new();
    append_visible_children(
        line,
        XmlTextReading::Book,
        |child| !child.has_tag_name("comment"),
        &mut text,
    );
    normalized_plain_text(&text)
}

/// The text that a parser reads from a Lojban line: its visible text
/// without its `<comment>` and without its labels.
///
/// A label is a `<phrase role="example-label">`, such as the speaker label
/// `A:` or the brackets around an elidable word. A `<phrase>` in another
/// language with no role is foreign text that the Lojban quotes, such as the
/// text after `zoi` or `la'o`, so it stays: the quotation needs it. Any other
/// child element in another language is not Lojban, so it is left out.
#[requires(line.is_element())]
#[ensures(trim_xml_space(&ret) == ret.as_str())]
pub(crate) fn lojban_line_text(line: Node<'_, '_>) -> String {
    let mut text = String::new();
    append_visible_children(
        line,
        XmlTextReading::Book,
        |child| {
            if child.has_tag_name("comment") {
                return false;
            }
            if child.has_tag_name("phrase") {
                match attr_value(child, "role").map(trim_xml_space) {
                    None => return true,
                    Some(role) if role == CllPhraseRole::ExampleLabel.as_str() => return false,
                    Some(_) => {}
                }
            }
            element_language(child).is_none_or(|language| language.is_lojban())
        },
        &mut text,
    );
    normalized_plain_text(&text)
}

/// Append the visible text of `node`'s children to `output`, the same as
/// [`visible_text_raw_with`], but leave out each child element that
/// `include` rejects.
///
/// In the book reading, the text around a child element holds its own
/// spaces, so a child adds none: `<valsi>John</valsi>.` reads `John.`, and
/// a formula before a period reads `2+2=4.`.
#[requires(node.is_element())]
#[ensures(output.len() >= old(output.len()))]
fn append_visible_children(
    node: Node<'_, '_>,
    reading: XmlTextReading,
    include: impl Fn(Node<'_, '_>) -> bool,
    output: &mut String,
) {
    for child in node.children() {
        if child.is_text() {
            output.push_str(child.text().unwrap_or_default());
        } else if child.is_element() && !is_skipped_text_child(child) && include(child) {
            let text = visible_text_raw_with(child, reading);
            if reading == XmlTextReading::BlockId && !is_math_root(child) {
                output.push(' ');
                output.push_str(&text);
                output.push(' ');
            } else {
                output.push_str(&text);
            }
        }
    }
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn raw_text(node: Node<'_, '_>) -> String {
    let mut output = String::new();
    for child in node.descendants() {
        if child
            .ancestors()
            .any(|ancestor| ancestor.is_element() && is_display_none_element(ancestor))
        {
            continue;
        }
        if child.is_text() {
            output.push_str(child.text().unwrap_or_default());
        }
    }
    output
}

/// `text` with each run of XML whitespace written as one space. U+00A0 is
/// content and stays.
#[requires(true)]
#[ensures(!ret.contains(['\t', '\n', '\r']) && !ret.contains("  "))]
fn normalize_text_fragment(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    collapse_xml_space(text, &mut output);
    output
}

/// `text` with each run of XML whitespace written as one space and no XML
/// whitespace at either end. U+00A0 is content and stays.
#[requires(true)]
#[ensures(!ret.contains(['\t', '\n', '\r']) && !ret.contains("  "))]
#[ensures(trim_xml_space(&ret) == ret)]
pub(crate) fn normalized_plain_text(text: &str) -> String {
    trim_xml_space(&normalize_text_fragment(text)).to_owned()
}

#[requires(true)]
#[ensures(!ret.starts_with('\n'))]
#[ensures(!ret.ends_with('\n'))]
fn preformatted_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines = text.split('\n').collect::<Vec<_>>();
    let Some(start) = lines.iter().position(|line| !is_all_xml_space(line)) else {
        return String::new();
    };
    let end = lines
        .iter()
        .rposition(|line| !is_all_xml_space(line))
        .map(|index| index + 1)
        .expect("start proves at least one non-empty line is present");
    let body = &lines[start..end];
    let common_indent = body
        .iter()
        .filter(|line| !is_all_xml_space(line))
        .map(|line| line.bytes().take_while(|byte| *byte == b' ').count())
        .min()
        .unwrap_or(0);

    // Literal blocks are nested in pretty-printed XML; remove that common source
    // margin while preserving the layout inside the block.
    body.iter()
        .map(|line| {
            if is_all_xml_space(line) {
                String::new()
            } else {
                line[common_indent..].to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    /// A probe chapter used to exercise the division skeleton.
    const DIVISION_PROBE: &str = concat!(
        r#"<appendix xml:id="probe-chapter"><title>PROBE</title>"#,
        r#"<section xml:id="probe-section"><title>PROBE</title><para>PROBE</para></section>"#,
        "</appendix>",
    );
    const CHAPTER_ROOT_PROBE: &str = concat!(
        r#"<chapter xml:id="probe-chapter"><title>PROBE</title>"#,
        r#"<section xml:id="probe-section"><title>PROBE</title><para>PROBE</para></section>"#,
        "</chapter>",
    );
    const TABLE_PROBE: &str = concat!(
        "<informaltable><thead><tr><th>PROBE</th></tr></thead>",
        "<tbody><tr><td>PROBE</td></tr></tbody></informaltable>",
    );
    const TGROUP_TABLE_PROBE: &str = concat!(
        "<informaltable><tgroup><thead><row><entry>PROBE</entry></row></thead>",
        "<tbody><row><entry>PROBE</entry></row></tbody></tgroup></informaltable>",
    );
    /// A table written the way the vendored sources write one, `colgroup` and
    /// all. The `colgroup` carries a payload it never carries in the book, so
    /// the probe can tell "the importer discards this" from "the importer has
    /// nothing to discard".
    const COLGROUP_TABLE_PROBE: &str = concat!(
        "<informaltable><colgroup>PROBEDISCARDED</colgroup>",
        "<thead><tr><th>PROBE</th></tr></thead>",
        "<tbody><tr><td>PROBE</td></tr></tbody></informaltable>",
    );
    /// An itemized gloss with a comment written where the book writes one: a
    /// direct child, which `parse_interlinear_gloss_itemized_block` keeps out
    /// of the rows and collects into the typed `comments` field instead.
    const GLOSS_COMMENT_PROBE: &str = concat!(
        "<interlinear-gloss-itemized><jbo><sumti>PROBE</sumti></jbo>",
        "<comment>PROBE</comment></interlinear-gloss-itemized>",
    );

    const CAPTION_TABLE_PROBE: &str =
        "<table><caption>PROBE</caption><tbody><tr><td>x</td></tr></tbody></table>";
    const CMAVO_LIST_PROBE: &str = concat!(
        "<cmavo-list><cmavo-list-head><cmavo>PROBE</cmavo></cmavo-list-head>",
        "<cmavo-entry><cmavo>PROBE</cmavo><description>PROBE</description>",
        "<selmaho>PROBE</selmaho><attitudinal-scale>PROBE</attitudinal-scale>",
        "<modal-place>PROBE</modal-place><rafsi-group>PROBE</rafsi-group>",
        "<pseudo-cmavo>PROBE</pseudo-cmavo><series>PROBE</series></cmavo-entry></cmavo-list>",
    );
    const MEDIA_PROBE: &str = concat!(
        r#"<mediaobject><imageobject><imagedata fileref="PROBE.png"/></imageobject>"#,
        "<textobject><phrase>PROBE</phrase></textobject></mediaobject>",
    );
    const GLOSS_PROBE: &str = "<interlinear-gloss><jbo>PROBE</jbo><gloss>PROBE</gloss><natlang>PROBE</natlang></interlinear-gloss>";
    const GLOSS_ITEMIZED_PROBE: &str = concat!(
        "<interlinear-gloss-itemized><jbo><sumti>PROBE</sumti><selbri>PROBE</selbri></jbo>",
        "</interlinear-gloss-itemized>",
    );
    const LUJVO_PROBE: &str = concat!(
        "<lujvo-making><jbo>PROBE</jbo><veljvo>PROBE</veljvo><gloss>g</gloss>",
        "<natlang>n</natlang><score>PROBE</score></lujvo-making>",
    );
    const EXAMPLE_PROBE: &str = concat!(
        "<example><title/><pronunciation><ipa>PROBE</ipa></pronunciation>",
        "<compound-cmavo>PROBE</compound-cmavo>",
        "<interlinear-gloss><jbo>PROBE</jbo></interlinear-gloss></example>",
    );
    /// MathML as the book writes it, under `mmlmath`.
    const MATH_PROBE: &str = concat!(
        "<interlinear-gloss><mmlmath><mrow><mfrac><mn>1</mn><mn>2</mn></mfrac>",
        "<mo>+</mo><mn>3</mn><msqrt><mrow><mi>PROBE</mi></mrow></msqrt>",
        "<msup><mi>y</mi><mn>2</mn></msup><msub><mi>x</mi><mn>1</mn></msub>",
        "<mtext>PROBE</mtext></mrow></mmlmath></interlinear-gloss>",
    );

    /// What the importer does with an element, as something the test can check
    /// rather than something the inventory merely asserts.
    ///
    /// The importer has no error channel for markup it does not recognize: an
    /// unhandled block element falls through `parse_block` to a flowed
    /// paragraph of its visible text, and an unhandled inline element falls
    /// through `parse_inlines` to its children's text. Both losses are silent.
    /// Declaring a disposition therefore has to *cost* something: every variant
    /// below carries a probe, and the test runs it through the real importer
    /// entry point and compares what came back. Adding a newly vendored tag to
    /// the inventory without also handling it leaves only `Flattened`, whose
    /// written reason is the loud part a reviewer reads.
    // Audited no-op markers. Every field of every variant is a probe or an
    // expected name, and `every_inventoried_element_is_treated_as_the_inventory
    // _declares` runs each one through the real importer: a malformed probe
    // fails to parse, an empty expectation fails to match, and a blank
    // `Flattened` reason fails its own assertion. A structural invariant here
    // would restate, more weakly, what that test already enforces per entry.
    #[invariant(::Division { .. } => true)]
    #[invariant(::Block { .. } => true)]
    #[invariant(::Inline { .. } => true)]
    #[invariant(::Consumed { .. } => true)]
    #[invariant(::IndexKey { .. } => true)]
    #[invariant(::Structural { .. } => true)]
    #[invariant(::Transparent { .. } => true)]
    #[invariant(::Ignored { .. } => true)]
    #[invariant(::Flattened { .. } => true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum ElementDisposition {
        /// Part of a division's skeleton, read by `parse_chapter`/`parse_section`.
        Division {
            contexts: &'static [&'static str],
            probe: &'static str,
        },
        /// `is_block_element` is true, and `parse_block` yields `block`.
        Block {
            contexts: &'static [&'static str],
            probe: &'static str,
            block: &'static str,
        },
        /// `parse_inlines` yields at least one inline of kind `inline`.
        Inline {
            contexts: &'static [&'static str],
            probe: &'static str,
            inline: &'static str,
        },
        /// Read only for a side effect - registering an anchor, feeding the
        /// index - and contributing no inline of its own.
        Consumed {
            contexts: &'static [&'static str],
            probe: &'static str,
        },
        /// Read by `index_entries_in` when building an `<indexterm>`'s entry.
        IndexKey {
            contexts: &'static [&'static str],
            probe: &'static str,
            key: &'static str,
        },
        /// Meaningful only inside a container whose parser reads it *by name*:
        /// renaming the element changes what the container imports.
        Structural {
            contexts: &'static [&'static str],
            probe: &'static str,
            block: &'static str,
        },
        /// Inside a container that reaches its content without consulting the
        /// tag name - by descendant search, or by taking element children in
        /// order. The content survives import; the name itself is invisible to
        /// the importer, so renaming the element changes nothing. A new sibling
        /// added to such a container would silently become another cell.
        Transparent {
            contexts: &'static [&'static str],
            probe: &'static str,
            block: &'static str,
        },
        /// Present in a container that reads past it: its content reaches
        /// nothing, and renaming it changes nothing either. The probe puts a
        /// marker inside the element and requires that marker to be absent
        /// from the import, which is what tells this apart from `Transparent`.
        Ignored {
            contexts: &'static [&'static str],
            probe: &'static str,
            block: &'static str,
        },
        /// No handler at all: reduced to its own text, deliberately.
        Flattened {
            contexts: &'static [&'static str],
            probe: &'static str,
            reason: &'static str,
        },
    }

    impl ElementDisposition {
        /// The containers this disposition speaks for.
        #[requires(true)]
        #[ensures(true)]
        fn contexts(&self) -> &'static [&'static str] {
            match self {
                Self::Division { contexts, .. }
                | Self::Block { contexts, .. }
                | Self::Inline { contexts, .. }
                | Self::Consumed { contexts, .. }
                | Self::IndexKey { contexts, .. }
                | Self::Structural { contexts, .. }
                | Self::Transparent { contexts, .. }
                | Self::Ignored { contexts, .. }
                | Self::Flattened { contexts, .. } => contexts,
            }
        }

        /// Whether the claim is about how a container treats the element, and
        /// so has to be probed inside one of the containers the book uses.
        #[requires(true)]
        #[ensures(true)]
        fn is_container_relative(&self) -> bool {
            matches!(
                self,
                Self::Structural { .. }
                    | Self::Transparent { .. }
                    | Self::Ignored { .. }
                    | Self::Flattened { .. }
            )
        }

        /// The XML this disposition is checked against.
        #[requires(true)]
        #[ensures(!ret.is_empty())]
        fn probe(&self) -> &'static str {
            match self {
                Self::Division { probe, .. }
                | Self::Block { probe, .. }
                | Self::Inline { probe, .. }
                | Self::Consumed { probe, .. }
                | Self::IndexKey { probe, .. }
                | Self::Structural { probe, .. }
                | Self::Transparent { probe, .. }
                | Self::Ignored { probe, .. }
                | Self::Flattened { probe, .. } => probe,
            }
        }
    }

    /// Every element name that appears anywhere in the vendored sources, with
    /// the importer's treatment of it.
    ///
    /// This is the place where a newly vendored edition's markup becomes loud.
    /// The test below checks the list against the sources in both directions,
    /// so a new tag cannot appear without an entry; and it checks every entry's
    /// disposition against the importer, so an entry cannot be added without
    /// either a handler or an explicit statement that the tag is flattened.
    const VENDORED_ELEMENTS: &[(&str, &[ElementDisposition])] = &[
        (
            "anchor",
            &[ElementDisposition::Inline {
                contexts: &["bridgehead", "para", "term", "title"],
                probe: r#"<para><anchor xml:id="probe"/>PROBE</para>"#,
                inline: "Anchor",
            }],
        ),
        (
            "appendix",
            &[ElementDisposition::Division {
                contexts: &[],
                probe: DIVISION_PROBE,
            }],
        ),
        (
            "attitudinal-scale",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "blockquote",
            &[ElementDisposition::Block {
                contexts: &["section"],
                probe: "<blockquote><para>PROBE</para></blockquote>",
                block: "BlockQuote",
            }],
        ),
        (
            "bridgehead",
            &[ElementDisposition::Block {
                contexts: &["section"],
                probe: "<bridgehead>PROBE</bridgehead>",
                block: "Heading",
            }],
        ),
        (
            "caption",
            &[ElementDisposition::Structural {
                contexts: &["table"],
                probe: CAPTION_TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "chapter",
            &[ElementDisposition::Division {
                contexts: &[],
                probe: CHAPTER_ROOT_PROBE,
            }],
        ),
        (
            "citetitle",
            &[ElementDisposition::Inline {
                contexts: &["para"],
                probe: "<para><citetitle>PROBE</citetitle></para>",
                inline: "CiteTitle",
            }],
        ),
        (
            "cmavo",
            &[ElementDisposition::Inline {
                contexts: &["cmavo-entry", "gloss", "jbo"],
                probe: "<jbo><cmavo>PROBE</cmavo></jbo>",
                inline: "Link",
            }],
        ),
        (
            "cmavo-entry",
            &[ElementDisposition::Structural {
                contexts: &["cmavo-list"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "cmavo-list",
            &[ElementDisposition::Block {
                contexts: &["listitem", "section", "td"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "cmavo-list-head",
            &[ElementDisposition::Structural {
                contexts: &["cmavo-list"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "cmevla",
            &[ElementDisposition::Inline {
                contexts: &["para", "td"],
                probe: "<para><cmevla>PROBE</cmevla></para>",
                inline: "Link",
            }],
        ),
        (
            "colgroup",
            &[ElementDisposition::Ignored {
                contexts: &["informaltable", "table"],
                probe: COLGROUP_TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "comment",
            &[
                ElementDisposition::Structural {
                    contexts: &["interlinear-gloss-itemized"],
                    probe: GLOSS_COMMENT_PROBE,
                    block: "InterlinearGloss",
                },
                ElementDisposition::Structural {
                    contexts: &["jbo", "natlang"],
                    probe: "<lojbanization><jbo>PROBE <comment>PROBE</comment></jbo></lojbanization>",
                    block: "Lojbanization",
                },
                ElementDisposition::Flattened {
                    probe: "<jbo>PROBE <comment>PROBE</comment></jbo>",
                    contexts: &["gloss", "jbo", "natlang", "pronunciation"],
                    reason: "an inline parenthetical printed as part of the line it annotates, so its own text is the content",
                },
            ],
        ),
        (
            "compound-cmavo",
            &[ElementDisposition::Transparent {
                contexts: &["example"],
                probe: EXAMPLE_PROBE,
                block: "Example",
            }],
        ),
        (
            "content",
            &[ElementDisposition::Transparent {
                contexts: &["definition"],
                probe: "<definition><content>PROBE</content></definition>",
                block: "Definition",
            }],
        ),
        (
            "definition",
            &[ElementDisposition::Block {
                contexts: &["example", "para", "section", "td"],
                probe: "<definition><content>PROBE</content></definition>",
                block: "Definition",
            }],
        ),
        (
            "description",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "diphthong",
            &[ElementDisposition::Flattened {
                probe: "<para><diphthong>PROBE</diphthong></para>",
                contexts: &["member", "para", "td"],
                reason: "names a diphthong inline; the book prints the letters themselves, which is what the text carries",
            }],
        ),
        (
            "elidable",
            &[ElementDisposition::Inline {
                contexts: &["gloss", "jbo"],
                probe: "<jbo><elidable>PROBE</elidable></jbo>",
                inline: "Elidable",
            }],
        ),
        (
            "emphasis",
            &[ElementDisposition::Inline {
                contexts: &["description", "gloss", "natlang", "para", "quote", "td"],
                probe: "<para><emphasis>PROBE</emphasis></para>",
                inline: "Emphasis",
            }],
        ),
        (
            "example",
            &[ElementDisposition::Block {
                contexts: &["para", "section"],
                probe: EXAMPLE_PROBE,
                block: "Example",
            }],
        ),
        (
            "filename",
            &[ElementDisposition::Inline {
                contexts: &["para"],
                probe: "<para><filename>PROBE</filename></para>",
                inline: "Code",
            }],
        ),
        (
            "foreignphrase",
            &[ElementDisposition::Inline {
                contexts: &["member", "para", "quote"],
                probe: "<para><foreignphrase>PROBE</foreignphrase></para>",
                inline: "LanguageSpan",
            }],
        ),
        (
            "gismu",
            &[ElementDisposition::Inline {
                contexts: &["cmavo-entry"],
                probe: "<cmavo-entry><gismu>PROBE</gismu></cmavo-entry>",
                inline: "Link",
            }],
        ),
        (
            "gloss",
            &[ElementDisposition::Structural {
                contexts: &[
                    "interlinear-gloss",
                    "interlinear-gloss-itemized",
                    "lujvo-making",
                ],
                probe: GLOSS_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "grammar-template",
            &[ElementDisposition::Block {
                contexts: &["member", "para", "section", "td"],
                probe: "<grammar-template>PROBE</grammar-template>",
                block: "GrammarTemplate",
            }],
        ),
        (
            "imagedata",
            &[ElementDisposition::Structural {
                contexts: &["imageobject"],
                probe: MEDIA_PROBE,
                block: "Media",
            }],
        ),
        (
            "imageobject",
            &[ElementDisposition::Transparent {
                contexts: &["mediaobject"],
                probe: MEDIA_PROBE,
                block: "Media",
            }],
        ),
        (
            "indexterm",
            &[ElementDisposition::Consumed {
                contexts: &[
                    "content",
                    "definition",
                    "description",
                    "para",
                    "td",
                    "title",
                ],
                probe: "<para><indexterm><primary>PROBE</primary></indexterm>PROBE</para>",
            }],
        ),
        (
            "informaltable",
            &[ElementDisposition::Block {
                contexts: &["listitem", "para", "section"],
                probe: TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "interlinear-gloss",
            &[ElementDisposition::Block {
                contexts: &["example", "section", "td"],
                probe: GLOSS_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "interlinear-gloss-itemized",
            &[ElementDisposition::Block {
                contexts: &["example"],
                probe: GLOSS_ITEMIZED_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "ipa",
            &[ElementDisposition::Transparent {
                contexts: &["pronunciation"],
                probe: EXAMPLE_PROBE,
                block: "Example",
            }],
        ),
        (
            "itemizedlist",
            &[ElementDisposition::Block {
                contexts: &["example", "grammar-template", "section"],
                probe: "<itemizedlist><listitem><para>PROBE</para></listitem></itemizedlist>",
                block: "List",
            }],
        ),
        (
            "jbo",
            &[ElementDisposition::Structural {
                contexts: &[
                    "compound-cmavo",
                    "interlinear-gloss",
                    "interlinear-gloss-itemized",
                    "lojbanization",
                    "lujvo-making",
                    "pronunciation",
                ],
                probe: GLOSS_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "jbophrase",
            &[ElementDisposition::Inline {
                contexts: &[
                    "example",
                    "gloss",
                    "interlinear-gloss",
                    "natlang",
                    "para",
                    "quote",
                    "secondary",
                    "td",
                    "title",
                ],
                probe: "<para><jbophrase>PROBE</jbophrase></para>",
                inline: "LanguageSpan",
            }],
        ),
        (
            "letteral",
            &[ElementDisposition::Flattened {
                probe: "<para><letteral>PROBE</letteral></para>",
                contexts: &["description", "member", "para", "quote", "td"],
                reason: "names a letter inline; the book prints the letter itself, which is what the text carries",
            }],
        ),
        (
            "link",
            &[ElementDisposition::Inline {
                contexts: &["para", "td"],
                probe: r#"<para><link xlink:href="https://example.invalid/" xmlns:xlink="http://www.w3.org/1999/xlink">PROBE</link></para>"#,
                inline: "Link",
            }],
        ),
        (
            "listitem",
            &[ElementDisposition::Structural {
                contexts: &["itemizedlist", "orderedlist", "varlistentry"],
                probe: "<itemizedlist><listitem><para>PROBE</para></listitem></itemizedlist>",
                block: "List",
            }],
        ),
        (
            "literallayout",
            &[ElementDisposition::Block {
                contexts: &["section"],
                probe: "<literallayout>PROBE</literallayout>",
                block: "Code",
            }],
        ),
        (
            "lojbanization",
            &[ElementDisposition::Block {
                contexts: &["example"],
                probe: "<lojbanization><jbo>PROBE</jbo><natlang>n</natlang></lojbanization>",
                block: "Lojbanization",
            }],
        ),
        (
            "lujvo-making",
            &[ElementDisposition::Block {
                contexts: &["example"],
                probe: LUJVO_PROBE,
                block: "LujvoMaking",
            }],
        ),
        (
            "mediaobject",
            &[ElementDisposition::Block {
                contexts: &["chapter", "section"],
                probe: MEDIA_PROBE,
                block: "Media",
            }],
        ),
        (
            "member",
            &[ElementDisposition::Structural {
                contexts: &["simplelist"],
                probe: "<simplelist><member>PROBE</member></simplelist>",
                block: "SimpleListTable",
            }],
        ),
        (
            "mfrac",
            &[ElementDisposition::Structural {
                contexts: &["mmlmath", "mrow"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "mi",
            &[ElementDisposition::Structural {
                contexts: &["mmlinlinemath", "mrow", "msub", "msup"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "mmlinlinemath",
            &[ElementDisposition::Inline {
                contexts: &["description", "natlang", "para", "quote", "score", "td"],
                probe: "<para><mmlinlinemath><mi>PROBE</mi></mmlinlinemath></para>",
                inline: "InlineMath",
            }],
        ),
        (
            "mmlmath",
            &[
                ElementDisposition::Block {
                    contexts: &["example", "para"],
                    probe: "<mmlmath><mrow><mi>PROBE</mi></mrow></mmlmath>",
                    block: "DisplayMath",
                },
                // An interlinear gloss reads its math line by name, as one
                // full-width row.
                ElementDisposition::Structural {
                    contexts: &["interlinear-gloss"],
                    probe: MATH_PROBE,
                    block: "InterlinearGloss",
                },
            ],
        ),
        (
            "mn",
            &[ElementDisposition::Structural {
                contexts: &["mfrac", "mmlinlinemath", "mrow", "msqrt", "msub", "msup"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "mo",
            &[ElementDisposition::Structural {
                contexts: &["mrow"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "modal-place",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "morphology",
            &[ElementDisposition::Flattened {
                probe: "<para><morphology>PROBE</morphology></para>",
                contexts: &["member", "para", "td"],
                reason: "names a morphological fragment inline; the book prints the fragment itself, which is what the text carries",
            }],
        ),
        (
            "mrow",
            &[ElementDisposition::Structural {
                contexts: &[
                    "mfrac",
                    "mmlinlinemath",
                    "mmlmath",
                    "mrow",
                    "msqrt",
                    "msub",
                    "msup",
                ],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "msqrt",
            &[ElementDisposition::Structural {
                contexts: &["mmlinlinemath", "mrow"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "msub",
            &[ElementDisposition::Structural {
                contexts: &["mmlinlinemath", "mrow", "msub", "msup"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "msup",
            &[ElementDisposition::Structural {
                contexts: &["mmlinlinemath", "mrow"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "mtext",
            &[ElementDisposition::Structural {
                contexts: &["mrow"],
                probe: MATH_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "natlang",
            &[ElementDisposition::Structural {
                contexts: &[
                    "interlinear-gloss",
                    "interlinear-gloss-itemized",
                    "lojbanization",
                    "lujvo-making",
                    "pronunciation",
                ],
                probe: GLOSS_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "orderedlist",
            &[ElementDisposition::Block {
                contexts: &["listitem", "para", "section"],
                probe: "<orderedlist><listitem><para>PROBE</para></listitem></orderedlist>",
                block: "List",
            }],
        ),
        (
            "para",
            &[ElementDisposition::Block {
                contexts: &[
                    "appendix",
                    "blockquote",
                    "example",
                    "interlinear-gloss",
                    "listitem",
                    "section",
                    "td",
                ],
                probe: "<para>PROBE</para>",
                block: "Paragraph",
            }],
        ),
        (
            "phrase",
            &[
                // A media object takes its alternative text from the whole
                // text object, so the phrase inside it is not read by name.
                ElementDisposition::Transparent {
                    contexts: &["textobject"],
                    probe: MEDIA_PROBE,
                    block: "Media",
                },
                // A phrase with neither a role nor a language only groups
                // words into one gloss cell. The wrapper adds no display
                // style, and its inline children keep their own links and
                // places.
                ElementDisposition::Transparent {
                    contexts: &["gloss", "jbo"],
                    probe: concat!(
                        "<interlinear-gloss><jbo><phrase>PROBE</phrase></jbo>",
                        "<gloss><phrase><valsi>PROBE</valsi><place>x1</place>",
                        "</phrase></gloss></interlinear-gloss>",
                    ),
                    block: "InterlinearGloss",
                },
                // A phrase with a role or a language is a typed span.
                ElementDisposition::Inline {
                    contexts: &[
                        "cmavo",
                        "description",
                        "emphasis",
                        "gismu",
                        "grammar-template",
                        "jbophrase",
                        "letteral",
                        "link",
                        "member",
                        "natlang",
                        "para",
                        "phrase",
                        "primary",
                        "pseudo-cmavo",
                        "quote",
                        "rafsi",
                        "secondary",
                        "series",
                        "td",
                        "tertiary",
                        "title",
                    ],
                    probe: r#"<para><phrase xml:lang="en">PROBE</phrase></para>"#,
                    inline: "LanguageSpan",
                },
            ],
        ),
        (
            "place",
            &[ElementDisposition::Inline {
                contexts: &[
                    "content",
                    "description",
                    "gloss",
                    "para",
                    "primary",
                    "quote",
                    "sumti",
                    "td",
                ],
                probe: "<para><place>x1</place></para>",
                inline: "Place",
            }],
        ),
        (
            "primary",
            &[ElementDisposition::IndexKey {
                contexts: &["indexterm"],
                probe: "<indexterm><primary>PROBE</primary></indexterm>",
                key: "PROBE",
            }],
        ),
        (
            "pronunciation",
            &[ElementDisposition::Transparent {
                contexts: &["example"],
                probe: EXAMPLE_PROBE,
                block: "Example",
            }],
        ),
        (
            "pseudo-cmavo",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "quote",
            &[ElementDisposition::Inline {
                contexts: &[
                    "content",
                    "description",
                    "gloss",
                    "member",
                    "natlang",
                    "para",
                    "primary",
                    "quote",
                    "secondary",
                    "td",
                    "title",
                ],
                probe: "<para><quote>PROBE</quote></para>",
                inline: "Quote",
            }],
        ),
        (
            "rafsi",
            &[ElementDisposition::Inline {
                contexts: &[
                    "cmavo-entry",
                    "description",
                    "lujvo-making",
                    "member",
                    "para",
                    "quote",
                    "rafsi-group",
                    "td",
                ],
                probe: "<para><rafsi>PROBE</rafsi></para>",
                inline: "Link",
            }],
        ),
        (
            "rafsi-group",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "score",
            &[ElementDisposition::Structural {
                contexts: &["lujvo-making"],
                probe: LUJVO_PROBE,
                block: "LujvoMaking",
            }],
        ),
        (
            "secondary",
            &[ElementDisposition::IndexKey {
                contexts: &["indexterm"],
                probe: "<indexterm><primary>a</primary><secondary>PROBE</secondary></indexterm>",
                key: "a; PROBE",
            }],
        ),
        (
            "section",
            &[ElementDisposition::Division {
                contexts: &["appendix", "chapter", "section"],
                probe: DIVISION_PROBE,
            }],
        ),
        (
            "see",
            &[ElementDisposition::IndexKey {
                contexts: &["indexterm"],
                probe: "<indexterm><primary>a</primary><see>PROBE</see></indexterm>",
                key: "a see PROBE",
            }],
        ),
        (
            "selbri",
            &[ElementDisposition::Transparent {
                contexts: &["gloss", "jbo"],
                probe: GLOSS_ITEMIZED_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "selmaho",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "series",
            &[ElementDisposition::Transparent {
                contexts: &["cmavo-entry"],
                probe: CMAVO_LIST_PROBE,
                block: "CmavoList",
            }],
        ),
        (
            "simplelist",
            &[ElementDisposition::Block {
                contexts: &["example", "para", "section", "td"],
                probe: "<simplelist><member>PROBE</member></simplelist>",
                block: "SimpleListTable",
            }],
        ),
        (
            "subscript",
            &[ElementDisposition::Inline {
                contexts: &["para", "phrase", "term"],
                probe: "<para><phrase><subscript>PROBE</subscript></phrase></para>",
                inline: "Subscript",
            }],
        ),
        (
            "sumti",
            &[ElementDisposition::Transparent {
                contexts: &["gloss", "jbo"],
                probe: GLOSS_ITEMIZED_PROBE,
                block: "InterlinearGloss",
            }],
        ),
        (
            "superscript",
            &[ElementDisposition::Inline {
                contexts: &["description", "phrase"],
                probe: "<para><superscript>PROBE</superscript></para>",
                inline: "Superscript",
            }],
        ),
        (
            "table",
            &[ElementDisposition::Block {
                contexts: &["section"],
                probe: CAPTION_TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "tbody",
            &[ElementDisposition::Structural {
                contexts: &["informaltable"],
                probe: TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "td",
            &[ElementDisposition::Structural {
                contexts: &["cmavo-list-head", "tr"],
                probe: TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "term",
            &[ElementDisposition::Structural {
                contexts: &["varlistentry"],
                probe: "<variablelist><varlistentry><term>PROBE</term><listitem><para>x</para></listitem></varlistentry></variablelist>",
                block: "VariableList",
            }],
        ),
        (
            "tertiary",
            &[ElementDisposition::IndexKey {
                contexts: &["indexterm"],
                probe: "<indexterm><primary>a</primary><secondary>b</secondary><tertiary>PROBE</tertiary></indexterm>",
                key: "a; b; PROBE",
            }],
        ),
        (
            "textobject",
            // A media object chooses its text objects by name and role.
            &[ElementDisposition::Structural {
                contexts: &["mediaobject"],
                probe: MEDIA_PROBE,
                block: "Media",
            }],
        ),
        (
            "th",
            &[ElementDisposition::Structural {
                contexts: &["tr"],
                probe: TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "thead",
            &[ElementDisposition::Structural {
                contexts: &["informaltable"],
                probe: TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "title",
            &[ElementDisposition::Division {
                contexts: &["appendix", "chapter", "cmavo-list", "example", "section"],
                probe: DIVISION_PROBE,
            }],
        ),
        (
            "tr",
            &[ElementDisposition::Structural {
                contexts: &["informaltable", "table", "tbody", "thead"],
                probe: TABLE_PROBE,
                block: "Table",
            }],
        ),
        (
            "valsi",
            &[ElementDisposition::Inline {
                contexts: &[
                    "attitudinal-scale",
                    "cmavo",
                    "content",
                    "definition",
                    "description",
                    "gloss",
                    "grammar-template",
                    "member",
                    "natlang",
                    "para",
                    "phrase",
                    "quote",
                    "secondary",
                    "td",
                    "title",
                ],
                probe: "<para><phrase><valsi>PROBE</valsi></phrase></para>",
                inline: "Link",
            }],
        ),
        (
            "variablelist",
            &[ElementDisposition::Block {
                contexts: &["section"],
                probe: "<variablelist><varlistentry><term>PROBE</term><listitem><para>x</para></listitem></varlistentry></variablelist>",
                block: "VariableList",
            }],
        ),
        (
            "varlistentry",
            &[ElementDisposition::Structural {
                contexts: &["variablelist"],
                probe: "<variablelist><varlistentry><term>PROBE</term><listitem><para>x</para></listitem></varlistentry></variablelist>",
                block: "VariableList",
            }],
        ),
        (
            "veljvo",
            &[ElementDisposition::Structural {
                contexts: &["lujvo-making"],
                probe: LUJVO_PROBE,
                block: "LujvoMaking",
            }],
        ),
        (
            "xref",
            &[ElementDisposition::Inline {
                contexts: &["bridgehead", "description", "para", "phrase", "td"],
                probe: r#"<para><xref linkend="probe-section"/>PROBE</para>"#,
                inline: "Link",
            }],
        ),
    ];

    /// A payload distinct from the shared `PROBE` text the container probes
    /// use, so an element's own content can be told from its siblings'.
    const UNIQUE_MARKER: &str = "PROBEUNIQUE";

    /// Payload for an element whose content the importer must discard.
    const DISCARDED_MARKER: &str = "PROBEDISCARDED";

    #[requires(true)]
    #[ensures(true)]
    fn probe_context() -> SectionParseContext {
        SectionParseContext {
            chapter_id: "probe-chapter".to_owned(),
            division: CllDivision::Appendix,
            section_id: "probe-section".to_owned(),
            section_number: None,
            section_title: "Probe".to_owned(),
            source_path: "probe.xml".to_owned(),
        }
    }

    /// Runs `parse_block` over a probe document's root element and returns the
    /// blocks together with any examples it registered, so a probe whose
    /// content lands in an example body can still be inspected.
    #[requires(!xml.is_empty())]
    #[ensures(true)]
    fn probe_blocks(xml: &str) -> (Vec<CllBlock>, Vec<CllExample>) {
        let document = Document::parse(xml).unwrap_or_else(|error| panic!("{xml}: {error}"));
        let mut examples = Vec::new();
        let blocks = parse_block(
            document.root_element(),
            &probe_context(),
            AnchorMode::TopLevel,
            &mut BlockParseState {
                readings: &mut Default::default(),
                chapter_example_counter: 0,
                section_ids: HashMap::new(),
            },
            &mut examples,
            &mut Vec::new(),
        );
        (blocks, examples)
    }

    /// Imports a block probe after the markup checks that a chapter import
    /// runs, or returns the check's message.
    #[requires(!xml.is_empty())]
    #[ensures(true)]
    fn checked_probe_blocks(xml: &str) -> Result<(Vec<CllBlock>, Vec<CllExample>), String> {
        let document = Document::parse(xml).unwrap_or_else(|error| panic!("{xml}: {error}"));
        check_markup(document.root_element()).map_err(|(_, message)| message)?;
        Ok(probe_blocks(xml))
    }

    #[requires(!xml.is_empty())]
    #[ensures(true)]
    fn probe_inlines(xml: &str) -> Vec<CllInline> {
        let document = Document::parse(xml).unwrap_or_else(|error| panic!("{xml}: {error}"));
        parse_inlines(document.root_element())
    }

    /// Imports one `para` probe and returns its paragraph's inlines and the
    /// paragraph rendered as web HTML, GitHub Markdown and Discord Markdown.
    #[requires(xml.starts_with("<para>"))]
    #[ensures(ret.1.len() == 3)]
    fn imported_paragraph(xml: &str) -> (Vec<CllInline>, Vec<String>) {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (blocks, _) = probe_blocks(xml);
        let [block] = blocks.as_slice() else {
            panic!("{xml} should give one block: {blocks:?}");
        };
        let CllBlock::Paragraph { inlines, .. } = block else {
            panic!("{xml} should give a paragraph: {block:?}");
        };
        let renders = vec![
            render::render_block_html(site, block, CllLinkRenderMode::Web),
            markdown_of(site, block, CllMarkdownDialect::GitHub),
            markdown_of(site, block, CllMarkdownDialect::Discord),
        ];
        (inlines.clone(), renders)
    }

    /// The rows of an interlinear gloss, in source order.
    #[requires(true)]
    #[ensures(ret.len() <= lines.len())]
    fn interlinear_rows(lines: &[CllInterlinearLine]) -> Vec<&CllInterlinearRow> {
        lines
            .iter()
            .filter_map(CllInterlinearLine::as_row)
            .collect()
    }

    /// The text of `inlines` joined exactly as written. Unlike
    /// `inline_plain_text`, it does not join runs of whitespace and writes no
    /// quotation marks, so it shows whether the importer kept, lost or
    /// doubled a space.
    #[requires(true)]
    #[ensures(true)]
    fn flat_text(inlines: &[CllInline]) -> String {
        let mut output = String::new();
        for inline in inlines {
            match inline {
                CllInline::Text(text) | CllInline::Code(text) => output.push_str(text),
                CllInline::Emphasis { inlines, .. }
                | CllInline::Quote { inlines, .. }
                | CllInline::LanguageSpan { inlines, .. }
                | CllInline::CiteTitle { inlines }
                | CllInline::Subscript { inlines }
                | CllInline::Superscript { inlines }
                | CllInline::Link { inlines, .. }
                | CllInline::Elidable { inlines, .. } => output.push_str(&flat_text(inlines)),
                CllInline::InlineMath { text, .. } => output.push_str(text),
                CllInline::Anchor { .. } => {}
                CllInline::Place { place } => output.push_str(&place.plain_text()),
            }
        }
        output
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_whitespace_only_element_at_a_nested_edge_keeps_one_space() {
        // Each case: the probe, its plain text, and, for a case without a
        // link before the second word, two words that every rendering keeps
        // apart. Outside HTML tags, exactly one space lies between them.
        for (xml, plain, words) in [
            // The whitespace-only element starts a nested list.
            (
                "<para>Say<phrase><emphasis> </emphasis>broda</phrase>.</para>",
                "Say broda.",
                Some(("Say", "broda.")),
            ),
            (
                "<para>Say<phrase><valsi> </valsi>broda</phrase>.</para>",
                "Say broda.",
                Some(("Say", "broda.")),
            ),
            (
                "<para>Say<phrase><subscript> </subscript>broda</phrase>.</para>",
                "Say broda.",
                Some(("Say", "broda.")),
            ),
            (
                "<para>Say<emphasis><emphasis><phrase> </phrase></emphasis>broda</emphasis>.</para>",
                "Say broda.",
                Some(("Say", "broda")),
            ),
            // The whitespace-only element starts a word element.
            (
                "<para>Say<valsi><emphasis> </emphasis>broda</valsi>.</para>",
                "Say broda.",
                None,
            ),
            // The whitespace-only element ends a nested list. The wrapper
            // trims whitespace after the link inside it.
            (
                "<para>Say <emphasis><valsi>broda</valsi><phrase> </phrase></emphasis>now.</para>",
                "Say broda now.",
                Some(("broda", "now.")),
            ),
            (
                "<para>Say <emphasis><emphasis>broda<phrase> </phrase></emphasis></emphasis>now.</para>",
                "Say broda now.",
                Some(("broda", "now.")),
            ),
            // The whitespace-only element ends a word element.
            (
                "<para>Say <valsi>broda<emphasis> </emphasis></valsi>now.</para>",
                "Say broda now.",
                None,
            ),
            // A space is already there: no second space.
            (
                "<para>Say <phrase><emphasis> </emphasis>broda</phrase>.</para>",
                "Say broda.",
                Some(("Say", "broda.")),
            ),
            // Control: the whole wrapper holds only whitespace.
            (
                "<para>Say<phrase><emphasis> </emphasis></phrase>broda.</para>",
                "Say broda.",
                Some(("Say", "broda.")),
            ),
            // Indentation before the closing tag does not use up the space
            // that the whitespace-only element asked for.
            (
                "<para>Say <emphasis><valsi>broda</valsi><phrase> </phrase>\n  </emphasis>now.</para>",
                "Say broda now.",
                Some(("broda", "now.")),
            ),
            (
                "<para>Say <emphasis><emphasis><valsi>broda</valsi><phrase> </phrase></emphasis>\n  </emphasis>now.</para>",
                "Say broda now.",
                Some(("broda", "now.")),
            ),
            (
                "<para>Say <quote><valsi>broda</valsi><phrase> </phrase>\n  </quote>now.</para>",
                "Say broda now.",
                None,
            ),
            (
                "<para>Say <valsi>broda<phrase> </phrase>\n  </valsi>now.</para>",
                "Say broda now.",
                None,
            ),
            (
                "<para>Say <emphasis><valsi>broda</valsi><unknowninline><phrase> </phrase>\n</unknowninline>\n  </emphasis>now.</para>",
                "Say broda now.",
                Some(("broda", "now.")),
            ),
            // The space survives inside the wrapper, so it counts once.
            (
                "<para>Say <emphasis>broda<phrase> </phrase>\n</emphasis>now.</para>",
                "Say broda now.",
                Some(("broda", "now.")),
            ),
            // Control: the pinned layout of a quoted word before punctuation.
            // Indentation alone asks for no space.
            (
                "<para>of\n  <quote>\n    <valsi>cusku</valsi>\n  </quote>.</para>",
                "of cusku.",
                None,
            ),
        ] {
            let (inlines, renders) = imported_paragraph(xml);
            assert_eq!(flat_text(&inlines), plain, "{xml}: {inlines:?}");
            let Some((first, second)) = words else {
                continue;
            };
            for render in renders {
                let at = render
                    .find(second)
                    .unwrap_or_else(|| panic!("{xml}: no {second:?} in {render:?}"));
                let before = &render[..at];
                let first_end = before
                    .rfind(first)
                    .unwrap_or_else(|| panic!("{xml}: no {first:?} in {render:?}"))
                    + first.len();
                let mut in_tag = false;
                let mut spaces = 0;
                for ch in before[first_end..].chars() {
                    match ch {
                        '<' => in_tag = true,
                        '>' => in_tag = false,
                        ' ' if !in_tag => spaces += 1,
                        _ => {}
                    }
                }
                assert_eq!(spaces, 1, "{xml}: {render:?}");
            }
        }

        // Control: at the true start and end of the paragraph the separator
        // goes, the same as edge whitespace.
        let (inlines, _) =
            imported_paragraph("<para><phrase><emphasis> </emphasis>broda</phrase> now.</para>");
        assert_eq!(inlines, vec![CllInline::Text("broda now.".to_owned())]);
        let (inlines, _) =
            imported_paragraph("<para>Say <emphasis>broda<phrase> </phrase></emphasis></para>");
        assert_eq!(
            inlines,
            vec![
                CllInline::Text("Say ".to_owned()),
                CllInline::Emphasis {
                    inlines: vec![CllInline::Text("broda".to_owned())],
                },
            ]
        );

        // Control: a space between words inside one wrapper stays inside it
        // and adds nothing outside.
        let (inlines, _) =
            imported_paragraph("<para>Say<emphasis>bro<phrase> </phrase>da</emphasis>.</para>");
        assert_eq!(
            inlines,
            vec![
                CllInline::Text("Say".to_owned()),
                CllInline::Emphasis {
                    inlines: vec![CllInline::Text("bro da".to_owned())],
                },
                CllInline::Text(".".to_owned()),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn whitespace_only_inline_elements_keep_one_space() {
        // Each of these handlers trims a whitespace-only body to nothing and
        // emits no inline, so the element leaves one space behind.
        for (tag, attributes) in [
            ("quote", ""),
            ("emphasis", ""),
            ("citetitle", ""),
            ("foreignphrase", ""),
            ("phrase", " role=\"IPA\""),
            ("phrase", ""),
            ("jbophrase", ""),
            ("subscript", ""),
            ("superscript", ""),
            ("valsi", ""),
            ("cmavo", ""),
            ("gismu", ""),
            ("cmevla", ""),
            ("rafsi", ""),
            ("filename", ""),
            ("mmlinlinemath", ""),
            ("unknowninline", ""),
            ("anchor", ""),
            ("xref", ""),
            ("link", ""),
        ] {
            let xml = format!("<para>a<{tag}{attributes}> \t\n</{tag}>b</para>");
            assert_eq!(
                probe_inlines(&xml),
                vec![CllInline::Text("a b".to_owned())],
                "{xml}"
            );
        }
        // Nested whitespace-only content and hidden content count the same.
        assert_eq!(
            probe_inlines("<para>a<emphasis> <phrase> </phrase> </emphasis>b</para>"),
            vec![CllInline::Text("a b".to_owned())]
        );
        assert_eq!(
            probe_inlines(
                "<para>a<emphasis> <phrase role=\"display-none\">x</phrase> </emphasis>b</para>"
            ),
            vec![CllInline::Text("a b".to_owned())]
        );
        // An empty element holds no whitespace, so it leaves nothing.
        assert_eq!(
            probe_inlines("<para>a<emphasis></emphasis>b</para>"),
            vec![CllInline::Text("ab".to_owned())]
        );
        // At the start of a paragraph the space is leading whitespace and
        // goes, the same as for a plain text node.
        assert_eq!(
            probe_inlines("<para><emphasis> </emphasis>b</para>"),
            vec![CllInline::Text("b".to_owned())]
        );
        // An element that emits an inline of its own keeps that inline and
        // adds no space: an anchor, a cross-reference, a link that shows its
        // target, and an elidable marker.
        let text = |value: &str| CllInline::Text(value.to_owned());
        for (xml, middle) in [
            (
                "<para>a<anchor xml:id=\"probe\"> </anchor>b</para>",
                CllInline::Anchor {
                    id: "probe".to_owned(),
                },
            ),
            (
                "<para>a<xref linkend=\"probe\"> </xref>b</para>",
                CllInline::Link {
                    target: "probe".to_owned(),
                    inlines: vec![text("probe")],
                    kind: CllLinkKind::Section,
                },
            ),
            (
                "<para>a<link linkend=\"probe\"> </link>b</para>",
                CllInline::Link {
                    target: "probe".to_owned(),
                    inlines: vec![text("probe")],
                    kind: CllLinkKind::Section,
                },
            ),
            (
                "<para>a<link url=\"https://example.org/\"> </link>b</para>",
                CllInline::Link {
                    target: "https://example.org/".to_owned(),
                    inlines: vec![text("https://example.org/")],
                    kind: CllLinkKind::External,
                },
            ),
            (
                "<para>a<elidable> </elidable>b</para>",
                CllInline::Elidable {
                    shown: String::new(),
                    forced: false,
                    inlines: Vec::new(),
                },
            ),
        ] {
            assert_eq!(
                probe_inlines(xml),
                vec![text("a"), middle, text("b")],
                "{xml}"
            );
        }
    }

    /// Every output of one inline list: web HTML, plain-link HTML, GitHub
    /// Markdown, Discord Markdown and `inline_plain_text`. The list renders
    /// as the body of a paragraph. Only the paragraph tag and the two block
    /// newlines of Markdown come off, so an edge space stays visible.
    #[requires(true)]
    #[ensures(true)]
    fn inline_outputs(inlines: &[CllInline]) -> [String; 5] {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let block = CllBlock::Paragraph {
            anchor_id: None,
            role: None,
            language: None,
            inlines: inlines.to_vec(),
            text: inline_plain_text(inlines),
        };
        let html = |mode| {
            let rendered = render::render_block_html(site, &block, mode);
            rendered
                .strip_prefix("<p class=\"cll-para\">")
                .and_then(|body| body.strip_suffix("</p>"))
                .unwrap_or_else(|| panic!("a paragraph renders as one p: {rendered:?}"))
                .to_owned()
        };
        let markdown = |dialect| {
            let rendered = markdown_of(site, &block, dialect);
            rendered
                .strip_suffix("\n\n")
                .unwrap_or_else(|| panic!("a paragraph ends a Markdown block: {rendered:?}"))
                .to_owned()
        };
        [
            html(CllLinkRenderMode::Web),
            html(CllLinkRenderMode::Plain),
            markdown(CllMarkdownDialect::GitHub),
            markdown(CllMarkdownDialect::Discord),
            inline_plain_text(inlines),
        ]
    }

    /// The XML of a probe written with the tokens of the spacing tables:
    /// `{S}` is a blank phrase, `{I}` is a line feed with two spaces of
    /// indentation and `{V}` is a word that links to the dictionary.
    #[requires(true)]
    #[ensures(!ret.contains('{'))]
    fn spacing_probe_xml(template: &str) -> String {
        template
            .replace("{S}", "<phrase> </phrase>")
            .replace("{I}", "\n  ")
            .replace("{V}", "<valsi>broda</valsi>")
    }

    /// Expected web HTML or plain-link HTML written with the tokens of the
    /// spacing tables. A plain-link rendering keeps the body of each link.
    #[requires(true)]
    #[ensures(!ret.contains('{'))]
    fn spacing_expected_html(template: &str, mode: CllLinkRenderMode) -> String {
        let link = |href: &str, class: &str, body: &str| match mode {
            CllLinkRenderMode::Web => {
                format!("<a href=\"{href}\" class=\"spa-cll-link spa-cll-link-{class}\">{body}</a>")
            }
            CllLinkRenderMode::Plain => body.to_owned(),
        };
        template
            .replace("{D}", &link("../vlacku/broda", "dictionary", "broda"))
            .replace("{H}", "<span id=\"probe\"></span>")
            .replace("{L}", &link("#probe", "section", "probe"))
            .replace("{J}", &link("#probe", "section", "broda"))
            .replace("{X}", &link("#probe", "section", "probe"))
    }

    /// Checks one probe against one row of the spacing tables: the four
    /// rendered outputs, the plain text, and the exact text of the tree.
    #[requires(true)]
    #[ensures(true)]
    fn assert_spacing_row(
        xml: &str,
        inlines: &[CllInline],
        [web, github, discord, plain]: [&str; 4],
    ) {
        let outputs = inline_outputs(inlines);
        let expected = [
            spacing_expected_html(web, CllLinkRenderMode::Web),
            spacing_expected_html(web, CllLinkRenderMode::Plain),
            github.to_owned(),
            discord.to_owned(),
            plain.to_owned(),
        ];
        for (name, (output, expected)) in ["web", "plain-link", "github", "discord", "plain"]
            .into_iter()
            .zip(outputs.iter().zip(&expected))
        {
            assert_eq!(output, expected, "{name} of {xml:?}: {inlines:?}");
        }
        // The tree holds the same words and spaces as the plain-link HTML
        // without its tags. `flat_text` does not join whitespace, so a
        // doubled space shows here even though the plain projection joins
        // it.
        let mut untagged = String::new();
        let mut in_tag = false;
        for ch in expected[1].chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => untagged.push(ch),
                _ => {}
            }
        }
        assert_eq!(
            flat_text(inlines),
            untagged,
            "flat text of {xml:?}: {inlines:?}"
        );
    }

    /// Imports `<para>BODY</para>` with the spacing table tokens and checks
    /// the row.
    #[requires(true)]
    #[ensures(true)]
    fn assert_paragraph_spacing(body: &str, expected: [&str; 4]) {
        let xml = format!("<para>{}</para>", spacing_probe_xml(body));
        let (inlines, _) = imported_paragraph(&xml);
        assert_spacing_row(&xml, &inlines, expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_pair_of_delimiters_writes_its_separators_outside() {
        for (open, close, web, github, discord, plain) in [
            (
                "<emphasis>",
                "</emphasis>",
                "A <em>broda</em> B",
                "A *broda* B",
                "A *broda* B",
                "A broda B",
            ),
            (
                "<quote>",
                "</quote>",
                "A <q>broda</q> B",
                "A “broda” B",
                "A “broda” B",
                "A \u{201c}broda\u{201d} B",
            ),
            (
                "<elidable>",
                "</elidable>",
                "A <span class=\"cll-elidable\">broda</span> B",
                "A [broda] B",
                "A [broda] B",
                "A broda B",
            ),
            (
                "<elidable elidable=\"false\">",
                "</elidable>",
                "A <span class=\"cll-elidable cll-elidable-forced\">broda</span> B",
                "A [broda] B",
                "A [broda] B",
                "A broda B",
            ),
            (
                "<subscript>",
                "</subscript>",
                "A <sub>broda</sub> B",
                "A <sub>broda</sub> B",
                "A broda B",
                "A broda B",
            ),
            (
                "<superscript>",
                "</superscript>",
                "A <sup>broda</sup> B",
                "A <sup>broda</sup> B",
                "A broda B",
                "A broda B",
            ),
            (
                "<jbophrase>",
                "</jbophrase>",
                "A <span class=\"spa-cll-jbophrase\">broda</span> B",
                "A broda B",
                "A *broda* B",
                "A broda B",
            ),
            (
                "<foreignphrase>",
                "</foreignphrase>",
                "A <span class=\"spa-cll-foreignphrase\">broda</span> B",
                "A broda B",
                "A *broda* B",
                "A broda B",
            ),
            (
                "<foreignphrase role=\"IPA\" xml:lang=\"jbo\">",
                "</foreignphrase>",
                "A <span class=\"spa-cll-foreignphrase IPA\" lang=\"jbo\">broda</span> B",
                "A broda B",
                "A *broda* B",
                "A broda B",
            ),
            (
                "<citetitle>",
                "</citetitle>",
                "A <cite>broda</cite> B",
                "A broda B",
                "A *broda* B",
                "A broda B",
            ),
        ] {
            let expected = [web, github, discord, plain];
            for inner in ["{S}broda{S}{I}", "{S}broda ", "{S}broda{S}"] {
                // The requests alone, and with existing outer spaces on
                // either or both sides of them.
                for (before, after) in [("A", "B"), ("A ", "B"), ("A", " B"), ("A ", " B")] {
                    assert_paragraph_spacing(
                        &format!("{before}{open}{inner}{close}{after}"),
                        expected,
                    );
                }
            }
            assert_paragraph_spacing(&format!("A {open}broda{close} B"), expected);
        }
    }

    /// The placement and control rows of the spacing table: the body of a
    /// paragraph and its four outputs.
    const PLACEMENT_ROWS: &[(&str, [&str; 4])] = &[
        (
            "Say <emphasis>broda{S}{I}</emphasis>now.",
            [
                "Say <em>broda</em> now.",
                "Say *broda* now.",
                "Say *broda* now.",
                "Say broda now.",
            ],
        ),
        (
            "Say <quote>broda{S}{I}</quote>now.",
            [
                "Say <q>broda</q> now.",
                "Say “broda” now.",
                "Say “broda” now.",
                "Say \u{201c}broda\u{201d} now.",
            ],
        ),
        (
            "A <emphasis>bro<!--x-->da </emphasis>B",
            [
                "A <em>broda</em> B",
                "A *broda* B",
                "A *broda* B",
                "A broda B",
            ],
        ),
        (
            "A<emphasis><anchor xml:id=\"probe\"/> broda</emphasis> B",
            [
                "A <em>{H}broda</em> B",
                "A *broda* B",
                "A *broda* B",
                "A broda B",
            ],
        ),
        (
            "A <emphasis>{V}{S}{I}</emphasis>B",
            [
                "A <em>{D}</em> B",
                "A *broda* B",
                "A *broda* B",
                "A broda B",
            ],
        ),
        (
            "A <quote>{V}{S}{I}</quote>B",
            [
                "A <q>{D}</q> B",
                "A “broda” B",
                "A “broda” B",
                "A \u{201c}broda\u{201d} B",
            ],
        ),
        (
            "A <emphasis><emphasis>{V}{S}{I}</emphasis>{I}</emphasis>B",
            [
                "A <em><em>{D}</em></em> B",
                "A **broda** B",
                "A **broda** B",
                "A broda B",
            ],
        ),
        (
            "A <quote><emphasis>broda </emphasis>now</quote>.",
            [
                "A <q><em>broda</em> now</q>.",
                "A “*broda* now”.",
                "A “*broda* now”.",
                "A \u{201c}broda now\u{201d}.",
            ],
        ),
        (
            "A <quote><emphasis>broda </emphasis></quote>now.",
            [
                "A <q><em>broda</em></q> now.",
                "A “*broda*” now.",
                "A “*broda*” now.",
                "A \u{201c}broda\u{201d} now.",
            ],
        ),
        (
            "A<phrase><emphasis> </emphasis>broda</phrase>.",
            ["A broda.", "A broda.", "A broda.", "A broda."],
        ),
        (
            "A<emphasis><emphasis>{S}</emphasis>broda</emphasis>.",
            ["A <em>broda</em>.", "A *broda*.", "A *broda*.", "A broda."],
        ),
        (
            "A<valsi>{S}broda{S}{I}</valsi>B",
            ["A {D} B", "A broda B", "A broda B", "A broda B"],
        ),
        (
            "A<link linkend=\"probe\">{S}broda{S}{I}</link>B",
            ["A {J} B", "A broda B", "A broda B", "A broda B"],
        ),
        (
            "A<valsi glossary=\"false\">{S}broda{S}{I}</valsi>B",
            [
                "A <span class=\"spa-cll-jbophrase\" lang=\"jbo\">broda</span> B",
                "A broda B",
                "A *broda* B",
                "A broda B",
            ],
        ),
        (
            "A<filename>{S}broda{S}{I}</filename>B",
            [
                "A <code>broda</code> B",
                "A `broda` B",
                "A `broda` B",
                "A broda B",
            ],
        ),
        (
            "A <quote><phrase role=\"IPA\">broda </phrase></quote>B",
            [
                "A <q><span class=\"cll-phrase IPA\">broda</span></q> B",
                "A “broda” B",
                "A “broda” B",
                "A \u{201c}broda\u{201d} B",
            ],
        ),
        (
            "A<phrase role=\"IPA\">x </phrase>{S}B",
            [
                "A<span class=\"cll-phrase IPA\">x</span> B",
                "Ax B",
                "Ax B",
                "Ax B",
            ],
        ),
        (
            "A {S}<anchor xml:id=\"probe\"/>{S} B",
            ["A {H}B", "A B", "A B", "A B"],
        ),
        (
            "A<emphasis>bro{S}da</emphasis>.",
            ["A<em>bro da</em>.", "A*bro da*.", "A*bro da*.", "Abro da."],
        ),
        (
            "{S}<emphasis>{S}broda{S}{I}</emphasis>{S}",
            ["<em>broda</em>", "*broda*", "*broda*", "broda"],
        ),
        (
            "of{I}<quote>{I}{V}{I}</quote>.",
            [
                "of <q>{D}</q>.",
                "of “broda”.",
                "of “broda”.",
                "of \u{201c}broda\u{201d}.",
            ],
        ),
        // Padding at the start of the first text and a space after a link
        // go at input trim, as before.
        (
            "A<emphasis> broda</emphasis> B",
            ["A<em>broda</em> B", "A*broda* B", "A*broda* B", "Abroda B"],
        ),
        (
            "A <emphasis>{V} </emphasis>B",
            ["A <em>{D}</em>B", "A *broda*B", "A *broda*B", "A brodaB"],
        ),
        ("A<emphasis> </emphasis>B", ["A B", "A B", "A B", "A B"]),
        ("A<emphasis/>B", ["AB", "AB", "AB", "AB"]),
        (
            "A<anchor xml:id=\"probe\"> </anchor>B",
            ["A{H}B", "AB", "AB", "AB"],
        ),
        (
            "A<xref linkend=\"probe\"> </xref>B",
            ["A{X}B", "AprobeB", "AprobeB", "AprobeB"],
        ),
        (
            "A<link linkend=\"probe\">{S}</link>B",
            ["A{L}B", "AprobeB", "AprobeB", "AprobeB"],
        ),
        (
            "A<link linkend=\"probe\"> </link>B",
            ["A{L}B", "AprobeB", "AprobeB", "AprobeB"],
        ),
        (
            "A<elidable>{S}</elidable>B",
            [
                "A<span class=\"cll-elidable\"></span>B",
                "A[]B",
                "A[]B",
                "AB",
            ],
        ),
        (
            "A<elidable> </elidable>B",
            [
                "A<span class=\"cll-elidable\"></span>B",
                "A[]B",
                "A[]B",
                "AB",
            ],
        ),
    ];

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn separators_at_wrapper_edges_are_placed_once_outside() {
        for (body, expected) in PLACEMENT_ROWS {
            assert_paragraph_spacing(body, *expected);
            // An indented request gives the same result without the
            // indentation, with whitespace before the blank, and with the
            // blank inside an element that splices its children.
            if body.contains("{S}{I}") {
                for variant in ["{S}", " {S}{I}", "<unknowninline>{S}</unknowninline>{I}"] {
                    assert_paragraph_spacing(&body.replace("{S}{I}", variant), *expected);
                }
            }
        }

        // The first row has the space outside the emphasis in the tree. A
        // space inside the emphasis gives the same flat text, so only this
        // model check and the markup tell the two apart.
        let (inlines, _) = imported_paragraph(&spacing_probe_xml(
            "<para>Say <emphasis>broda{S}{I}</emphasis>now.</para>",
        ));
        assert_eq!(
            inlines,
            vec![
                CllInline::Text("Say ".to_owned()),
                CllInline::Emphasis {
                    inlines: vec![CllInline::Text("broda".to_owned())],
                },
                CllInline::Text(" now.".to_owned()),
            ]
        );
        assert_eq!(flat_text(&inlines), "Say broda now.");

        // Chapter 19 writes a quoted word with indentation only. That layout
        // asks for no space before the full stop.
        let xml = "<para>of\n  <quote>\n    <valsi>cusku</valsi>\n  </quote>.</para>";
        let (inlines, _) = imported_paragraph(xml);
        let outputs = inline_outputs(&inlines);
        assert_eq!(
            outputs,
            [
                "of <q><a href=\"../vlacku/cusku\" class=\"spa-cll-link spa-cll-link-dictionary\">cusku</a></q>."
                    .to_owned(),
                "of <q>cusku</q>.".to_owned(),
                "of “cusku”.".to_owned(),
                "of “cusku”.".to_owned(),
                "of \u{201c}cusku\u{201d}.".to_owned(),
            ],
            "{xml}"
        );
        assert_eq!(flat_text(&inlines), "of cusku.");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn blank_inline_elements_leave_one_space_in_every_output() {
        // Each handler at the inline-list level, alone, nested, beside a
        // hidden word, and next to other blanks.
        for (tag, attributes) in [
            ("quote", ""),
            ("emphasis", ""),
            ("citetitle", ""),
            ("foreignphrase", ""),
            ("phrase", " role=\"IPA\""),
            ("phrase", ""),
            ("jbophrase", ""),
            ("subscript", ""),
            ("superscript", ""),
            ("valsi", ""),
            ("cmavo", ""),
            ("gismu", ""),
            ("cmevla", ""),
            ("rafsi", ""),
            ("filename", ""),
            ("mmlinlinemath", ""),
            ("unknowninline", ""),
            // Without an id or a target, these emit nothing of their own.
            ("anchor", ""),
            ("xref", ""),
            ("link", ""),
        ] {
            let blank = format!("<{tag}{attributes}> \t\n</{tag}>");
            let mut bodies = vec![
                blank.clone(),
                format!("<emphasis>{blank}</emphasis>"),
                format!("{blank}{blank}<phrase> </phrase>{blank}"),
            ];
            // Math reads every character of its source, so a hidden word
            // only means something outside math.
            if !tag.contains("math") {
                bodies.push(format!(
                    "<{tag}{attributes}> <phrase role=\"display-none\">x</phrase> </{tag}>"
                ));
            }
            for body in bodies {
                let xml = format!("<para>A{body}B</para>");
                let inlines = probe_inlines(&xml);
                assert_eq!(inlines, vec![CllInline::Text("A B".to_owned())], "{xml}");
                assert_spacing_row(&xml, &inlines, ["A B", "A B", "A B", "A B"]);
            }
        }
        // An empty formula holds no whitespace: no space.
        let inlines = probe_inlines("<para>A<mmlinlinemath/>B</para>");
        assert_eq!(inlines, vec![CllInline::Text("AB".to_owned())]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn heading_and_cell_place_separators_like_a_paragraph() {
        let expected = vec![
            CllInline::Text("Say ".to_owned()),
            CllInline::Emphasis {
                inlines: vec![CllInline::Text("broda".to_owned())],
            },
            CllInline::Text(" now.".to_owned()),
        ];
        let body = spacing_probe_xml("Say <emphasis>broda{S}{I}</emphasis>now.");

        let (blocks, _) = probe_blocks(&format!("<bridgehead>{body}</bridgehead>"));
        let [CllBlock::Heading { inlines, .. }] = blocks.as_slice() else {
            panic!("a bridgehead gives one heading: {blocks:?}");
        };
        assert_eq!(inlines, &expected);

        let (blocks, _) = probe_blocks(&format!(
            "<informaltable><tbody><tr><td>{body}</td></tr></tbody></informaltable>"
        ));
        let [CllBlock::Table { body_rows, .. }] = blocks.as_slice() else {
            panic!("an informaltable gives one table: {blocks:?}");
        };
        let [CllBlock::Paragraph { inlines, .. }] = body_rows[0][0].blocks.as_slice() else {
            panic!("the cell holds one paragraph: {body_rows:?}");
        };
        assert_eq!(inlines, &expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_joined_gloss_cell_keeps_its_separator_inside_the_cell() {
        for (gloss, web, github, discord, plain) in [
            (
                "A<subscript>{S}broda</subscript>",
                "A <sub>broda</sub>",
                "A <sub>broda</sub>",
                "A broda",
                "A broda",
            ),
            (
                "A<subscript>broda</subscript>",
                "A<sub>broda</sub>",
                "A<sub>broda</sub>",
                "Abroda",
                "Abroda",
            ),
        ] {
            let xml = spacing_probe_xml(&format!(
                "<interlinear-gloss><jbo>broda</jbo><gloss>{gloss}</gloss></interlinear-gloss>"
            ));
            let (blocks, _) = probe_blocks(&xml);
            let [CllBlock::InterlinearGloss { lines, .. }] = blocks.as_slice() else {
                panic!("{xml} gives one gloss: {blocks:?}");
            };
            let rows = interlinear_rows(lines);
            let row = rows
                .iter()
                .find(|row| row.kind == CllInterlinearRowKind::Gloss)
                .unwrap_or_else(|| panic!("{xml} has a gloss row: {rows:?}"));
            let [cell] = row.cells.as_slice() else {
                panic!("{xml} joins one gloss cell: {:?}", row.cells);
            };
            assert_spacing_row(&xml, cell, [web, github, discord, plain]);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_no_break_space_is_content_and_markdown_writes_a_space() {
        // U+00A0 in the source stays in the tree and in HTML. Markdown and
        // plain text write it as an ordinary space, and a run of spaces
        // that holds it becomes one space.
        let xml = "<para>using\u{a0} means\u{a0} x</para>";
        let (inlines, _) = imported_paragraph(xml);
        assert_eq!(
            inlines,
            vec![CllInline::Text("using\u{a0} means\u{a0} x".to_owned())]
        );
        assert_eq!(
            inline_outputs(&inlines),
            [
                "using\u{a0} means\u{a0} x".to_owned(),
                "using\u{a0} means\u{a0} x".to_owned(),
                "using means x".to_owned(),
                "using means x".to_owned(),
                "using means x".to_owned(),
            ]
        );

        // U+00A0 is visible content, so it is a neighbour of a separator and
        // never discharges one.
        let (inlines, _) = imported_paragraph(&spacing_probe_xml(
            "<para>A<emphasis>broda{S}</emphasis>\u{a0}B</para>",
        ));
        assert_eq!(
            inlines,
            vec![
                CllInline::Text("A".to_owned()),
                CllInline::Emphasis {
                    inlines: vec![CllInline::Text("broda".to_owned())],
                },
                CllInline::Text(" \u{a0}B".to_owned()),
            ]
        );
        let (inlines, _) = imported_paragraph("<para>A<emphasis>\u{a0}</emphasis>B</para>");
        assert_eq!(
            inlines,
            vec![
                CllInline::Text("A".to_owned()),
                CllInline::Emphasis {
                    inlines: vec![CllInline::Text("\u{a0}".to_owned())],
                },
                CllInline::Text("B".to_owned()),
            ]
        );

        // The importer joins `a--b` in a gloss cell with U+00A0. HTML keeps
        // it, and Markdown writes an ordinary space.
        let (blocks, _) = probe_blocks(
            "<interlinear-gloss><jbo>mi do</jbo><gloss>a--b c</gloss></interlinear-gloss>",
        );
        let site = embedded_cll_site().expect("embedded CLL should load");
        let html = render::render_block_html(site, &blocks[0], CllLinkRenderMode::Web);
        assert!(html.contains("a\u{a0}b"), "{html}");
        for dialect in [CllMarkdownDialect::GitHub, CllMarkdownDialect::Discord] {
            let markdown = markdown_of(site, &blocks[0], dialect);
            assert!(
                markdown.contains("a b") && !markdown.contains('\u{a0}'),
                "{markdown:?}"
            );
        }

        // A code block keeps each space, so each U+00A0 becomes one space.
        let block = CllBlock::Code {
            language: None,
            text: "a\u{a0}\u{a0} b".to_owned(),
        };
        for dialect in [CllMarkdownDialect::GitHub, CllMarkdownDialect::Discord] {
            let markdown = markdown_of(site, &block, dialect);
            assert!(
                markdown.contains("a   b") && !markdown.contains('\u{a0}'),
                "{markdown:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn docbook_phrase_roles_survive_inline_import() {
        for tag in ["foreignphrase", "phrase"] {
            for (name, role, lang, text) in [
                ("IPA", CllPhraseRole::Ipa, "en", "[a]"),
                ("X-SAMPA", CllPhraseRole::Xsampa, "en", "[a]"),
                ("logical-vowel", CllPhraseRole::LogicalVowel, "jbo", "A"),
                ("zbalermorna", CllPhraseRole::Zbalermorna, "jbo", "\u{eda0}"),
                ("hangul", CllPhraseRole::Hangul, "ko", "자모"),
                ("example-label", CllPhraseRole::ExampleLabel, "en", "A:"),
            ] {
                let xml = format!(
                    "<para>before <{tag} role=\"{name}\" xml:lang=\"{lang}\">{text}</{tag}> after</para>"
                );
                let inlines = probe_inlines(&xml);
                assert_eq!(
                    inlines,
                    [
                        CllInline::Text("before ".to_owned()),
                        CllInline::LanguageSpan {
                            kind: if tag == "foreignphrase" {
                                CllLanguageSpanKind::ForeignPhrase { role: Some(role) }
                            } else {
                                CllLanguageSpanKind::Phrase { role: Some(role) }
                            },
                            language: CllLanguage::parse(lang),
                            inlines: vec![CllInline::Text(text.to_owned())],
                        },
                        CllInline::Text(" after".to_owned()),
                    ],
                    "{xml}"
                );
            }
        }

        let baseline = probe_inlines("<para>IPA [a].</para>");
        let annotated = probe_inlines("<para>IPA <phrase role=\"IPA\">[a]</phrase>.</para>");
        assert_eq!(inline_plain_text(&baseline), inline_plain_text(&annotated));
    }

    /// A cited form and a phrase marked only `xml:lang="jbo"` are Lojban, so
    /// their words link to the dictionary. A phrase in another language
    /// links nothing, even inside Lojban text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lojban_phrases_link_their_words() {
        for xml in [
            "<para>the <phrase role=\"cited-form\" xml:lang=\"jbo\">mi klama</phrase> form</para>",
            "<para>the <phrase xml:lang=\"jbo\">mi klama</phrase> form</para>",
        ] {
            let inlines = probe_inlines(xml);
            let [_, CllInline::LanguageSpan { inlines, .. }, _] = inlines.as_slice() else {
                panic!("{xml}: {inlines:?}");
            };
            assert_eq!(link_targets(inlines), ["mi", "klama"], "{xml}");
        }
        let inlines = probe_inlines("<para><phrase xml:lang=\"en\">John is a man</phrase></para>");
        assert!(link_targets(&inlines).is_empty(), "{inlines:?}");
        assert!(matches!(
            inlines.as_slice(),
            [CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase { role: None },
                language: Some(language),
                ..
            }] if language.as_str() == "en"
        ));
        // A phrase with neither a role nor a language only groups its text.
        assert_eq!(
            probe_inlines("<para>a <phrase>b</phrase> c</para>"),
            [CllInline::Text("a b c".to_owned())]
        );
    }

    /// The cells of every `jbo` and `gloss` line of an aligned interlinear
    /// gloss equal the cells that the book's own build makes with
    /// `table_row_by_words` (`scripts/gloss-cells.rb`). The test runs
    /// `scripts/gloss-cells-parity.rb` on the vendored book, so it needs Ruby
    /// with Nokogiri. Run it by hand when the vendored book changes:
    /// `cargo test -r -p jbotci-cll -- --ignored gloss_cells_match_the_book_script`.
    ///
    /// The script copies element children as they are written, so the test
    /// compares cell text with runs of XML whitespace written as one space.
    /// A no-break space (U+00A0) stays as it is: it never breaks a cell.
    #[test]
    #[ignore = "needs Ruby with Nokogiri; run by hand when the vendored book changes"]
    #[requires(true)]
    #[ensures(true)]
    fn gloss_cells_match_the_book_script() {
        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let output = std::process::Command::new("ruby")
            .arg(crate_dir.join("scripts/gloss-cells-parity.rb"))
            .arg(crate_dir.join("../../vendor/cll"))
            .output()
            .expect("ruby should start");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let normalize = |text: &str| split_xml_space(text).collect::<Vec<_>>().join(" ");
        let mut expected = BTreeMap::new();
        for line in String::from_utf8(output.stdout).expect("UTF-8").lines() {
            let row: serde_json::Value = serde_json::from_str(line).expect("JSON line");
            let key = (
                row["file"].as_str().expect("file").to_owned(),
                row["line"].as_u64().expect("line"),
                row["kind"].as_str().expect("kind").to_owned(),
            );
            let cells = row["cells"]
                .as_array()
                .expect("cells")
                .iter()
                .map(|cell| normalize(cell.as_str().expect("cell text")))
                .collect::<Vec<_>>();
            assert!(expected.insert(key.clone(), cells).is_none(), "{key:?}");
        }

        let mut actual = BTreeMap::new();
        for (source_path, _, compressed) in EMBEDDED_CLL_CHAPTERS {
            let file = source_path
                .rsplit('/')
                .next()
                .expect("file name")
                .to_owned();
            let xml = decode_chapter_xml(compressed).expect("embedded chapter should decompress");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} should parse: {error}"));
            for gloss in document
                .descendants()
                .filter(|node| node.has_tag_name("interlinear-gloss"))
                .filter(|node| {
                    interlinear_line_elements(*node)
                        .iter()
                        .any(|line| line.has_tag_name("gloss"))
                })
            {
                for line in interlinear_line_elements(gloss)
                    .into_iter()
                    .filter(|line| line.has_tag_name("jbo") || line.has_tag_name("gloss"))
                {
                    let key = (
                        file.clone(),
                        u64::from(document.text_pos_at(line.range().start).row),
                        line.tag_name().name().to_owned(),
                    );
                    let cells = interlinear_source_cells(line)
                        .iter()
                        .map(|cell| normalize(&flat_text(cell)))
                        .collect::<Vec<_>>();
                    assert!(actual.insert(key.clone(), cells).is_none(), "{key:?}");
                }
            }
        }

        assert_eq!(
            expected.keys().collect::<Vec<_>>(),
            actual.keys().collect::<Vec<_>>(),
            "the script and the importer see the same lines"
        );
        let mismatches = expected
            .iter()
            .filter(|(key, cells)| actual[*key] != **cells)
            .map(|(key, cells)| {
                format!(
                    "{key:?}\n  script:   {cells:?}\n  importer: {:?}",
                    actual[key]
                )
            })
            .collect::<Vec<_>>();
        assert!(
            mismatches.is_empty(),
            "{} of {} lines differ:\n{}",
            mismatches.len(),
            expected.len(),
            mismatches.join("\n")
        );
        println!("gloss cell parity: {} lines equal", expected.len());
    }

    /// The parse link of an example reads the foreign text that the Lojban
    /// quotes (a `<phrase>` in another language with no role), and leaves
    /// out the labels and comments, which are not part of the utterance.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parse_links_keep_quoted_foreign_text_and_drop_labels() {
        for (line, expected) in [
            (
                "<jbo>mi cusku zoi .ku'ot. <phrase xml:lang=\"en\">I'm--John</phrase> .ku'ot.</jbo>",
                "mi cusku zoi .ku'ot. I'm--John .ku'ot.",
            ),
            (
                "<jbo>mi nelci la'oi <phrase xml:lang=\"de\">Bach</phrase></jbo>",
                "mi nelci la'oi Bach",
            ),
            (
                "<jbo><phrase role=\"example-label\" xml:lang=\"en\">A:</phrase> mi ba klama</jbo>",
                "mi ba klama",
            ),
            (
                "<jbo>spageti <comment xml:lang=\"en\">(Lojbanize)</comment></jbo>",
                "spageti",
            ),
        ] {
            let document = Document::parse(line).expect("probe parses");
            assert_eq!(
                lojban_line_text(document.root_element()),
                expected,
                "{line}"
            );
        }
    }

    /// A `<place>` imports as a typed place. Any text that is not one
    /// lowercase letter and a decimal index without a leading zero fails
    /// the import, because a guess at its meaning could be wrong.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn places_import_typed_and_reject_other_text() {
        assert_eq!(
            probe_inlines("<para>the <place>x12</place> place</para>"),
            [
                CllInline::Text("the ".to_owned()),
                CllInline::Place {
                    place: new!(CllPlace {
                        variable: 'x',
                        index: std::num::NonZeroU8::new(12).unwrap(),
                    }),
                },
                CllInline::Text(" place".to_owned()),
            ]
        );
        let (_, renders) = imported_paragraph("<para>the <place>x1</place> place</para>");
        assert!(
            renders[0].ends_with("\">the <span class=\"cll-place\">x<sub>1</sub></span> place</p>"),
            "{}",
            renders[0]
        );
        assert_eq!(
            renders[1..],
            ["the x\u{2081} place\n\n", "the x\u{2081} place\n\n"]
        );
        for text in ["X1", "x", "x01", "x1a", "xx1"] {
            let xml = format!("<appendix><para><place>{text}</place></para></appendix>");
            let sanitized = sanitize_xml_entities(&xml);
            let error =
                parse_chapter_document(&xml, &sanitized, "probe.xml", CllDivision::Appendix)
                    .expect_err("a malformed place must fail the import");
            let CllError::Parse(message) = error else {
                panic!("{text}: expected an import error, got {error:?}");
            };
            assert_eq!(
                message,
                format!(
                    "probe.xml:1:17: a place is one lowercase letter and a decimal index, found {text:?}"
                ),
                "{text}"
            );
        }
    }

    /// A `see` term becomes a `see` entry that points at a located entry.
    /// A `see` whose target is not the primary of a located entry, and one
    /// term written two different ways, are errors.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn index_see_entries_point_at_located_entries() {
        let term = |text: &str| {
            new!(CllIndexTerm {
                inlines: vec![CllInline::Text(text.to_owned())],
                language: None,
                sort_text: text.to_owned(),
            })
        };
        let path = |text: &str| {
            new!(CllIndexPath {
                terms: vec![term(text)]
            })
        };
        let located = |text: &str| PendingIndexEntry {
            path: path(text),
            see: None,
            section_id: "s1".to_owned(),
        };
        let see = |text: &str, target: &str| PendingIndexEntry {
            path: path(text),
            see: Some(path(target)),
            section_id: "s1".to_owned(),
        };

        let entries =
            crate::links::build_index_entries(vec![see("masses", "groups"), located("groups")])
                .expect("a see entry to a located entry is valid");
        assert_eq!(entries.len(), 2);
        assert!(matches!(
            entries[1].as_data(),
            data!(CllIndexEntry::See { target, .. }) if target.key() == "groups"
        ));

        let error = crate::links::build_index_entries(vec![see("masses", "groups")])
            .expect_err("a see entry needs a located target");
        assert!(
            error
                .to_string()
                .contains("not the primary of a located entry"),
            "{error}"
        );
        let error = crate::links::build_index_entries(vec![
            see("masses", "groups"),
            located("masses"),
            located("groups"),
        ])
        .expect_err("one term cannot be both located and a see entry");
        assert!(
            error.to_string().contains("written two different ways"),
            "{error}"
        );
        let error =
            crate::links::build_index_entries(vec![see("groups", "groups"), located("groups")])
                .expect_err("a see entry cannot send the reader to itself");
        assert!(
            error.to_string().contains("sends the reader to itself"),
            "{error}"
        );

        // The book's own `see` entry.
        let site = embedded_cll_site().expect("embedded CLL should load");
        let masses = crate::cll_index_entries(site)
            .iter()
            .find(|entry| entry.key() == "masses")
            .expect("the book indexes masses");
        let data!(CllIndexEntry::See { target, .. }) = masses.as_data() else {
            panic!("masses is a see entry: {masses:?}");
        };
        assert_eq!(target.key(), "groups");
        let position = crate::cll_index_see_position(site, target).expect("groups is located");
        assert_eq!(crate::cll_index_entries(site)[position].key(), "groups");
    }

    /// A status mark keeps the condition that the book states.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn status_marks_keep_their_condition() {
        let inlines = probe_inlines(
            "<para><phrase role=\"status-mark\" condition=\"status:unsettled\">open</phrase></para>",
        );
        let [
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::StatusMark { condition },
                ..
            },
        ] = inlines.as_slice()
        else {
            panic!("{inlines:?}");
        };
        assert_eq!(condition.status, CllRuleStatus::Unsettled);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_phrase_roles_preserve_adjacent_text_spaces() {
        let annotated = trim_inline_runs(probe_inlines(
            "<td><phrase role=\"IPA\">[h]</phrase>\n</td>",
        ));
        assert!(matches!(
            annotated.as_slice(),
            [CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase { role: Some(CllPhraseRole::Ipa) }, ..
            }, CllInline::Text(space)] if space == " "
        ));

        let semantic_boundary = trim_inline_runs(probe_inlines(
            "<td><phrase role=\"IPA\"> <emphasis>[h]</emphasis> </phrase></td>",
        ));
        assert!(matches!(
            semantic_boundary.as_slice(),
            [CllInline::LanguageSpan { inlines, .. }]
                if matches!(inlines.as_slice(), [CllInline::Emphasis { .. }])
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explains_markup_does_not_change_imported_section_content() {
        let plain = "<chapter xml:id=\"c\"><title>Chapter</title><section xml:id=\"s\"><title>Title</title><para>Body text.</para></section></chapter>";
        let marked = "<chapter xml:id=\"c\"><title>Chapter</title><section xml:id=\"s\"><title>Title</title><explains><word primary=\"yes\">denpa bu</word></explains><para>Body text.</para></section></chapter>";
        let division = CllDivision::Chapter {
            number: std::num::NonZeroU16::new(1).unwrap(),
        };
        let parse = |xml: &str| {
            let sanitized = sanitize_xml_entities(xml);
            let doc = parse_chapter_document(xml, &sanitized, "probe.xml", division).unwrap();
            let mut readings = Default::default();
            let (chapter, sections, examples, anchors, index_entries) =
                parse_chapter(doc.root_element(), division, "probe.xml", &mut readings).unwrap();
            let section_order = sections
                .iter()
                .map(|section| section.section_id.clone())
                .collect();
            let sections_by_id = sections
                .into_iter()
                .map(|section| (section.section_id.clone(), section))
                .collect();
            let site = new!(CllSite {
                metadata: CllMetadata {
                    edition: cll_edition().clone(),
                    chapter_count: 1
                },
                chapters: vec![chapter],
                sections_by_id,
                section_order,
                section_ids_by_normalized_reference: BTreeMap::new(),
                examples_by_id: examples
                    .into_iter()
                    .map(|example| (example.anchor_id.clone(), example))
                    .collect(),
                example_ids_by_normalized_reference: BTreeMap::new(),
                anchors_by_id: anchors.into_iter().collect(),
                index_entries: build_index_entries(index_entries).unwrap(),
                search_chunks: Vec::new(),
            });
            build_search_chunks(site, &readings)
        };
        let plain = parse(plain);
        let marked = parse(marked);
        assert_eq!(plain.sections_by_id, marked.sections_by_id);
        assert_eq!(plain.search_chunks, marked.search_chunks);
        // The embedding crate depends on this crate, so its test copy of the
        // chunk type is separate. Pass the public serialized representation.
        let inputs = |site: &CllSite| {
            site.search_chunks
                .iter()
                .map(|chunk| {
                    let chunk =
                        serde_json::from_value(serde_json::to_value(chunk).unwrap()).unwrap();
                    jbotci_embedding_inputs::cll_embedding_input(&chunk)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(inputs(&plain), inputs(&marked));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explains_markup_requires_a_section_and_plain_headwords() {
        let valid = "<appendix><section><title>T</title><explains><word primary=\"yes\">denpa bu</word><word>jai</word></explains><para>body</para></section></appendix>";
        let sanitized = sanitize_xml_entities(valid);
        parse_chapter_document(valid, &sanitized, "probe.xml", CllDivision::Appendix)
            .expect("valid explains markup");

        for xml in [
            "<appendix><explains><word>jai</word></explains></appendix>",
            "<appendix><section><title>T</title><para>x</para><explains><word>jai</word></explains></section></appendix>",
            "<appendix><section><title>T</title><explains/><explains/></section></appendix>",
            "<appendix><section><title>T</title><explains other=\"x\"><word>jai</word></explains></section></appendix>",
            "<appendix><section><title>T</title><explains><word primary=\"no\">jai</word></explains></section></appendix>",
            "<appendix><section><title>T</title><explains><word other=\"x\">jai</word></explains></section></appendix>",
            "<appendix><section><title>T</title><explains><word><emphasis>jai</emphasis></word></explains></section></appendix>",
            "<appendix><section><title>T</title><explains><word> </word></explains></section></appendix>",
            "<appendix><section><title>T</title><explains><other>jai</other></explains></section></appendix>",
            "<appendix><section><title>T</title><word>jai</word></section></appendix>",
        ] {
            let sanitized = sanitize_xml_entities(xml);
            let error = parse_chapter_document(xml, &sanitized, "probe.xml", CllDivision::Appendix)
                .expect_err("invalid explains markup must fail");
            assert!(error.to_string().contains("probe.xml:1:"), "{error}");
        }
        let xml =
            "<appendix><section><title>T</title><explains/>\n<explains/></section></appendix>";
        let sanitized = sanitize_xml_entities(xml);
        let error = parse_chapter_document(xml, &sanitized, "probe.xml", CllDivision::Appendix)
            .expect_err("the second block must fail");
        assert!(error.to_string().contains("probe.xml:2:"), "{error}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_import_reports_unknown_phrase_roles() {
        for tag in ["foreignphrase", "phrase"] {
            let xml = format!(
                "<appendix><title>Probe &hellip;</title>\n<para>a&ndash;b <{tag} role=\"unknown\">x</{tag}></para></appendix>"
            );
            let sanitized = sanitize_xml_entities(&xml);
            let error =
                parse_chapter_document(&xml, &sanitized, "probe.xml", CllDivision::Appendix)
                    .expect_err("unknown role must fail the import");
            let CllError::Parse(message) = error else {
                panic!("expected an import error, got {error:?}");
            };
            assert_eq!(
                message,
                format!("probe.xml:2:17: unknown role \"unknown\" on <{tag}>")
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_import_reports_unknown_roles_after_several_entities_on_one_line() {
        let xml = "<appendix><para>&ndash;&hellip;x&ndash; <phrase role=\"unknown\">x</phrase></para></appendix>";
        let sanitized = sanitize_xml_entities(xml);
        let error = parse_chapter_document(xml, &sanitized, "probe.xml", CllDivision::Appendix)
            .expect_err("unknown role must fail the import");
        let CllError::Parse(message) = error else {
            panic!("expected an import error, got {error:?}");
        };
        let column = xml[..xml.find("<phrase").unwrap()].chars().count() as u32 + 1;
        assert_eq!(
            message,
            format!("probe.xml:1:{column}: unknown role \"unknown\" on <phrase>")
        );
    }

    /// The chapter check stops on an `mo` attribute or value that the TeX
    /// form does not know, and on an `mtext` character that TeX text mode
    /// does not carry, with the place of the element.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_import_rejects_unknown_math_operator_attributes_and_text() {
        for (element, message) in [
            (
                "<mo fence=\"false\">(</mo>",
                "<mo> has the attribute fence, which the import does not know",
            ),
            (
                "<mo form=\"postfix\">!</mo>",
                "<mo> has form=\"postfix\", which the import does not know",
            ),
            (
                "<mo lspace=\"0.5em\" rspace=\"0\">+</mo>",
                "<mo> has lspace=\"0.5em\", which the import does not know",
            ),
            (
                "<mtext>a×b</mtext>",
                "<mtext> holds '×' (U+00D7), which TeX text mode does not carry in every engine",
            ),
            (
                "<mtext>&#x2212;1</mtext>",
                "<mtext> holds '−' (U+2212), which TeX text mode does not carry in every engine",
            ),
        ] {
            let xml = format!(
                "<appendix><para><mmlinlinemath><mrow><mn>1</mn>{element}</mrow></mmlinlinemath></para></appendix>"
            );
            let sanitized = sanitize_xml_entities(&xml);
            let error =
                parse_chapter_document(&xml, &sanitized, "probe.xml", CllDivision::Appendix)
                    .expect_err("an unknown math attribute or character must fail the import");
            let CllError::Parse(message_found) = error else {
                panic!("expected an import error, got {error:?}");
            };
            let column = xml[..xml.find(&element[..3]).unwrap()].chars().count() + 1;
            assert_eq!(message_found, format!("probe.xml:1:{column}: {message}"));
        }
        let known = "<appendix><para><mmlinlinemath><mrow><mo form=\"prefix\" lspace=\"0\" rspace=\"0\">−</mo><mn>1</mn><mtext>&#xA0;rats and_mice</mtext><mo form=\"infix\" lspace=\"0.2222em\" rspace=\"0.2222em\">?</mo><mo stretchy=\"false\">(</mo></mrow></mmlinlinemath></para></appendix>";
        let sanitized = sanitize_xml_entities(known);
        parse_chapter_document(known, &sanitized, "probe.xml", CllDivision::Appendix)
            .expect("known math attributes and text pass the chapter check");
    }

    /// A formula whose TeX holds a backtick cannot use GitHub's inline math
    /// form, so the import refuses it, in a display formula too.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_import_rejects_a_backtick_in_the_tex_of_a_formula() {
        for (root, body) in [
            ("mmlinlinemath", "<mtext>a`b</mtext>"),
            ("mmlinlinemath", "<mi>`</mi>"),
            ("mmlmath", "<mo>`</mo>"),
        ] {
            let xml = format!(
                "<appendix><para>x <{root}><mrow><mn>1</mn>{body}</mrow></{root}></para></appendix>"
            );
            let sanitized = sanitize_xml_entities(&xml);
            let error =
                parse_chapter_document(&xml, &sanitized, "probe.xml", CllDivision::Appendix)
                    .expect_err("a backtick in the TeX of a formula must fail the import");
            let CllError::Parse(message) = error else {
                panic!("expected an import error, got {error:?}");
            };
            let column = xml[..xml.find(&format!("<{root}>")).unwrap()]
                .chars()
                .count()
                + 1;
            assert_eq!(
                message,
                format!(
                    "probe.xml:1:{column}: the TeX form of the formula holds a backtick, which GitHub inline math cannot carry"
                )
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_import_reports_xml_errors_in_the_original_source() {
        let xml = "<para>é&ndash;&hellip;&InvisibleTimes; &bogus;</para>";
        let sanitized = sanitize_xml_entities(xml);
        let error = parse_chapter_document(xml, &sanitized, "probe.xml", CllDivision::Appendix)
            .unwrap_err();
        let column = xml[..xml.find("&bogus;").unwrap()].chars().count() as u32 + 1;
        let expected =
            XmlError::UnknownEntityReference("bogus".to_owned(), TextPos::new(1, column));
        assert_eq!(error, CllError::Parse(format!("probe.xml: {expected}")));
    }

    /// The tags a probe places `name` under. A disposition has to be probed in
    /// a container the book really uses, or the answer it records is about a
    /// shape the importer never meets.
    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn probe_parents(probe: &str, name: &str) -> BTreeSet<String> {
        let document = Document::parse(probe).unwrap_or_else(|error| panic!("{probe}: {error}"));
        document
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == name)
            .filter_map(|node| node.parent_element())
            .map(|parent| parent.tag_name().name().to_owned())
            .collect()
    }

    /// Every parent tag the vendored sources put each element under.
    #[requires(true)]
    #[ensures(true)]
    fn vendored_parents() -> BTreeMap<String, BTreeSet<String>> {
        let mut parents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (source_path, _, compressed) in EMBEDDED_CLL_CHAPTERS {
            let xml = decode_chapter_xml(compressed).expect("embedded chapter should decompress");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} should parse: {error}"));
            for node in document.descendants().filter(Node::is_element) {
                if let Some(parent) = node.parent_element() {
                    parents
                        .entry(node.tag_name().name().to_owned())
                        .or_default()
                        .insert(parent.tag_name().name().to_owned());
                }
            }
        }
        parents
    }

    /// The probe with `name`'s own payload text made unique, so that a check
    /// for it proves *this* element's content survived rather than some
    /// sibling's. Returns `None` for an element that carries no text of its own
    /// in the probe - a wrapper, or an attribute-only element - where the
    /// rename differential is the only available evidence.
    #[requires(!name.is_empty())]
    #[ensures(ret.as_ref().is_none_or(|marked| marked.contains(UNIQUE_MARKER)))]
    fn with_unique_payload(probe: &str, name: &str) -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let start = probe.find(&open)? + open.len();
        let end = probe[start..].find(&close)? + start;
        (!probe[start..end].is_empty() && !probe[start..end].contains('<'))
            .then(|| format!("{}{UNIQUE_MARKER}{}", &probe[..start], &probe[end..]))
    }

    /// Whether the probe gives `name` element children - the shape of a wrapper
    /// whose content is its children rather than its own text.
    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn probe_wraps_elements(probe: &str, name: &str) -> bool {
        let document = Document::parse(probe).unwrap_or_else(|error| panic!("{probe}: {error}"));
        document
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == name)
            .any(|node| node.children().any(|child| child.is_element()))
    }

    /// The probe with `name`'s own tags renamed to an element the importer has
    /// never heard of. If the element really is read by its container, the
    /// container's parsed output must change; if it is not in the probe at all,
    /// or the importer sees straight through it, the two parses are identical
    /// and the declared disposition is wrong.
    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn without_element(probe: &str, name: &str) -> String {
        probe
            .replace(&format!("<{name}>"), "<zz-unhandled>")
            .replace(&format!("</{name}>"), "</zz-unhandled>")
            .replace(&format!("<{name} "), "<zz-unhandled ")
            .replace(&format!("<{name}/>"), "<zz-unhandled/>")
    }

    #[requires(true)]
    #[ensures(true)]
    fn variant_name(rendered: &str) -> String {
        rendered
            .split(|character: char| character == ' ' || character == '(' || character == '{')
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interlinear_phrase_groups_form_one_alignment_cell() {
        let (blocks, _) = probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi <phrase>lo ninmu cu morsi</phrase></jbo>",
            "<gloss>I <phrase>the woman is dead</phrase></gloss></interlinear-gloss>",
        ));
        let CllBlock::InterlinearGloss { aligned, lines, .. } = &blocks[0] else {
            panic!("an interlinear gloss block");
        };
        let rows = interlinear_rows(lines);
        assert!(*aligned);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.cells.len() == 2));
        assert_eq!(inline_plain_text(&rows[0].cells[1]), "lo ninmu cu morsi");
        assert_eq!(inline_plain_text(&rows[1].cells[1]), "the woman is dead");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interlinear_phrase_cells_preserve_links_and_subscripts() {
        let (blocks, _) = probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi do</jbo>",
            "<gloss role=\"gloss-lint-labeled-terminators\">I ",
            "<phrase><valsi>by</valsi><subscript>1</subscript></phrase>",
            "</gloss></interlinear-gloss>",
        ));
        let CllBlock::InterlinearGloss { aligned, lines, .. } = &blocks[0] else {
            panic!("an interlinear gloss block");
        };
        let rows = interlinear_rows(lines);
        assert!(*aligned);
        assert!(rows.iter().all(|row| row.cells.len() == 2));
        assert!(matches!(
            rows[1].cells[1].as_slice(),
            [CllInline::Link { target, .. }, CllInline::Subscript { .. }] if target == "by"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interlinear_cells_follow_the_editions_explicit_join_notation() {
        let (blocks, _) = probe_blocks(concat!(
            "<interlinear-gloss><jbo>… mi do ti ta tu</jbo>",
            "<gloss>… a--b - [-] x<subscript>1</subscript>-place ",
            "lerfu-<quote>c</quote></gloss></interlinear-gloss>",
        ));
        let CllBlock::InterlinearGloss { aligned, lines, .. } = &blocks[0] else {
            panic!("an interlinear gloss block");
        };
        let rows = interlinear_rows(lines);
        assert!(*aligned);
        assert!(rows.iter().all(|row| row.cells.len() == 5));
        let cells = &rows[1].cells;
        assert!(matches!(&cells[0][0], CllInline::Text(text) if text == "a\u{a0}b"));
        assert!(matches!(cells[1].as_slice(), [CllInline::Text(text)] if text.is_empty()));
        assert!(matches!(&cells[2][0], CllInline::Text(text) if text == "-"));
        assert!(matches!(
            cells[3].as_slice(),
            [CllInline::Text(prefix), CllInline::Subscript { .. }, CllInline::Text(suffix)]
                if prefix == "x" && suffix == "-place"
        ));
        assert!(matches!(
            cells[4].as_slice(),
            [CllInline::Text(prefix), CllInline::Quote { .. }] if prefix == "lerfu-"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vendored_error_quotation_keeps_its_grouped_gloss_cell() {
        let site = embedded_cll_site().expect("embedded CLL");
        let example = cll_lookup_example(site, "c19e9d5").expect("the error quotation example");
        let (aligned, rows) = example
            .blocks
            .iter()
            .find_map(|block| match block {
                CllBlock::InterlinearGloss { aligned, lines, .. } => {
                    Some((aligned, interlinear_rows(lines)))
                }
                _ => None,
            })
            .expect("the first interlinear block");
        assert!(*aligned);
        // The second gloss of the example continues the first, so each row
        // holds the 6 cells of the first gloss and the 3 cells of the second.
        assert!(rows.iter().all(|row| row.cells.len() == 9));
        for row in rows {
            assert_eq!(inline_plain_text(&row.cells[4]), "lo ninmu cu morsi");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vendored_markup_uses_only_the_inventoried_element_vocabulary() {
        let mut found = BTreeSet::new();
        for (source_path, _, compressed) in EMBEDDED_CLL_CHAPTERS {
            let xml = decode_chapter_xml(compressed).expect("embedded chapter should decompress");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} should parse: {error}"));
            found.extend(
                document
                    .descendants()
                    .filter(Node::is_element)
                    .map(|node| node.tag_name().name().to_owned()),
            );
        }
        // Explanation marks are validated separately as source-only data, not
        // dispatched through the block or inline element inventory below.
        assert!(found.remove("explains"));
        assert!(found.remove("word"));
        let inventoried = VENDORED_ELEMENTS
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            inventoried.len(),
            VENDORED_ELEMENTS.len(),
            "the inventory lists each element once"
        );
        assert_eq!(
            found.difference(&inventoried).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "the vendored sources use markup the importer has never been checked against"
        );
        assert_eq!(
            inventoried.difference(&found).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "the inventory lists markup the vendored sources no longer use"
        );
    }

    /// The inventory's declared dispositions are checked against the importer,
    /// not merely written down. Without this, a newly vendored tag could be
    /// added to the name list and pass while taking the silent fallthrough the
    /// inventory exists to prevent.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_inventoried_element_is_treated_as_the_inventory_declares() {
        let vendored = vendored_parents();
        let mut context_problems = Vec::new();
        for (name, dispositions) in VENDORED_ELEMENTS {
            assert!(
                !dispositions.is_empty(),
                "`{name}` must declare how the importer treats it"
            );
            let is_block = dispositions
                .iter()
                .any(|disposition| matches!(disposition, ElementDisposition::Block { .. }));

            // Every context the book uses this element in has to be accounted
            // for by some disposition, and no disposition may claim a context
            // the book never writes. Without this an element could be declared
            // by whichever single container gives the flattering answer -
            // `colgroup` as `Flattened` because it flattens inside a `<para>`
            // it never appears in, or `comment` as `Flattened` while a gloss
            // reads it by name.
            let declared = dispositions
                .iter()
                .flat_map(|disposition| {
                    disposition
                        .contexts()
                        .iter()
                        .map(|context| (*context).to_owned())
                })
                .collect::<BTreeSet<_>>();
            let actual = vendored.get(*name).cloned().unwrap_or_default();
            if declared != actual {
                context_problems.push(format!(
                    "`{name}` declares contexts {declared:?} but the sources use it in {actual:?}"
                ));
            }

            // A container-relative claim has to be probed inside a container the
            // book really uses it in. `parse_block` and `parse_inlines` dispatch
            // on the tag name alone, so those claims hold in any container and
            // their probes are free-standing; but whether an element is read by
            // its container, passed through, ignored, or flattened is a fact
            // about the container, and answering it in a shape the book never
            // writes answers a different question. Probing `colgroup` in a
            // `<para>` is how it came to be called flattened.
            for disposition in *dispositions {
                if !disposition.is_container_relative() {
                    continue;
                }
                let contexts = disposition
                    .contexts()
                    .iter()
                    .map(|context| (*context).to_owned())
                    .collect::<BTreeSet<_>>();
                let probed = probe_parents(disposition.probe(), name);
                if probed.is_empty() || !probed.is_subset(&contexts) {
                    context_problems.push(format!(
                        "`{name}` is probed under {probed:?}, not among its claimed contexts {contexts:?}"
                    ));
                }
            }
            let block_probe = format!("<{name}>PROBE</{name}>");
            let document = Document::parse(&block_probe).expect("bare probe parses");
            assert_eq!(
                is_block_element(document.root_element()),
                is_block,
                "`{name}` is declared {}a block element, and `is_block_element` disagrees",
                if is_block { "" } else { "not " }
            );

            for disposition in *dispositions {
                match disposition {
                    ElementDisposition::Division { probe, .. } => {
                        let document = Document::parse(probe).expect("division probe parses");
                        let (chapter, sections, ..) = parse_chapter(
                            document.root_element(),
                            CllDivision::Appendix,
                            "probe.xml",
                            &mut Default::default(),
                        )
                        .expect("a division probe imports");
                        assert!(
                            format!("{chapter:?}{sections:?}").contains("PROBE"),
                            "`{name}` belongs to the division skeleton, so its text must survive import"
                        );
                    }
                    ElementDisposition::Block { probe, block, .. } => {
                        let (blocks, examples) = probe_blocks(probe);
                        assert_eq!(
                            blocks
                                .iter()
                                .map(|value| variant_name(&format!("{value:?}")))
                                .collect::<Vec<_>>(),
                            vec![(*block).to_owned()],
                            "`{name}` must import as a single {block} block"
                        );
                        assert!(
                            format!("{blocks:?}{examples:?}").contains("PROBE"),
                            "`{name}`'s content must survive import"
                        );
                    }
                    ElementDisposition::Inline { probe, inline, .. } => {
                        let inlines = probe_inlines(probe);
                        assert!(
                            inlines
                                .iter()
                                .any(|value| variant_name(&format!("{value:?}")) == *inline),
                            "`{name}` must import as a {inline} inline, got {inlines:?}"
                        );
                    }
                    ElementDisposition::Consumed { probe, .. } => {
                        let inlines = probe_inlines(probe);
                        assert!(
                            inlines
                                .iter()
                                .all(|value| matches!(value, CllInline::Text(_))),
                            "`{name}` is read for its side effect and contributes no inline of its own, got {inlines:?}"
                        );
                    }
                    ElementDisposition::IndexKey { probe, key, .. } => {
                        let document = Document::parse(probe).expect("index probe parses");
                        assert_eq!(
                            index_entries_in(&[document.root_element()], "probe")
                                .first()
                                .map(|entry| match &entry.see {
                                    Some(see) => format!("{} see {}", entry.path.key(), see.key()),
                                    None => entry.path.key(),
                                })
                                .as_deref(),
                            Some(*key),
                            "`{name}` must contribute to the index key"
                        );
                    }
                    ElementDisposition::Structural { probe, block, .. } => {
                        assert!(
                            probe.contains(&format!("<{name}>"))
                                || probe.contains(&format!("<{name} ")),
                            "`{name}` must appear in its own container probe"
                        );
                        let (blocks, examples) = probe_blocks(probe);
                        assert_eq!(
                            blocks
                                .iter()
                                .map(|value| variant_name(&format!("{value:?}")))
                                .collect::<Vec<_>>(),
                            vec![(*block).to_owned()],
                            "`{name}`'s container must import as a single {block} block"
                        );
                        assert!(
                            format!("{blocks:?}{examples:?}").contains("PROBE"),
                            "`{name}` is read by its container, so its text must survive import"
                        );
                        if let Some(marked) = with_unique_payload(probe, name) {
                            let (marked_blocks, marked_examples) = probe_blocks(&marked);
                            assert!(
                                format!("{marked_blocks:?}{marked_examples:?}")
                                    .contains(UNIQUE_MARKER),
                                "`{name}`'s own text must reach the import, not just some sibling's"
                            );
                        }
                        // A container that rejects the renamed element reads it
                        // by name, too.
                        if let Ok((without, without_examples)) =
                            checked_probe_blocks(&without_element(probe, name))
                        {
                            assert_ne!(
                                format!("{blocks:?}{examples:?}"),
                                format!("{without:?}{without_examples:?}"),
                                "`{name}` is declared structural, but renaming it away leaves the container's import unchanged, so nothing reads it"
                            );
                        }
                    }
                    ElementDisposition::Transparent { probe, block, .. } => {
                        assert!(
                            probe.contains(&format!("<{name}>"))
                                || probe.contains(&format!("<{name} ")),
                            "`{name}` must appear in its own container probe"
                        );
                        let (blocks, examples) = probe_blocks(probe);
                        assert_eq!(
                            blocks
                                .iter()
                                .map(|value| variant_name(&format!("{value:?}")))
                                .collect::<Vec<_>>(),
                            vec![(*block).to_owned()],
                            "`{name}`'s container must import as a single {block} block"
                        );
                        assert!(
                            format!("{blocks:?}{examples:?}").contains("PROBE"),
                            "`{name}`'s content must survive import even though its name is not consulted"
                        );
                        // Transparency means content passes through. An element
                        // carrying its own text must have that text reach the
                        // import - which is what an ignored element like
                        // `colgroup` fails - and a wrapper must have children to
                        // pass through in the first place.
                        match with_unique_payload(probe, name) {
                            Some(marked) => {
                                let (marked_blocks, marked_examples) = probe_blocks(&marked);
                                assert!(
                                    format!("{marked_blocks:?}{marked_examples:?}")
                                        .contains(UNIQUE_MARKER),
                                    "`{name}`'s own text must reach the import, not just some sibling's"
                                );
                            }
                            None => assert!(
                                probe_wraps_elements(probe, name),
                                "`{name}` is declared transparent, but its probe gives it nothing to pass through"
                            ),
                        }
                        let (without, without_examples) =
                            probe_blocks(&without_element(probe, name));
                        assert_eq!(
                            format!("{blocks:?}{examples:?}"),
                            format!("{without:?}{without_examples:?}"),
                            "`{name}` is declared transparent, but renaming it changes what the container imports, so the name is consulted after all"
                        );
                    }
                    ElementDisposition::Ignored { probe, block, .. } => {
                        assert!(
                            probe.contains(&format!("<{name}>"))
                                || probe.contains(&format!("<{name} ")),
                            "`{name}` must appear in its own container probe"
                        );
                        let (blocks, examples) = probe_blocks(probe);
                        assert_eq!(
                            blocks
                                .iter()
                                .map(|value| variant_name(&format!("{value:?}")))
                                .collect::<Vec<_>>(),
                            vec![(*block).to_owned()],
                            "`{name}`'s container must import as a single {block} block"
                        );
                        assert!(
                            !format!("{blocks:?}{examples:?}").contains(DISCARDED_MARKER),
                            "`{name}` is declared ignored, but its container carried its content into the import"
                        );
                        let (without, without_examples) =
                            probe_blocks(&without_element(probe, name));
                        assert_eq!(
                            format!("{blocks:?}{examples:?}"),
                            format!("{without:?}{without_examples:?}"),
                            "`{name}` is declared ignored, but renaming it changes what the container imports"
                        );
                    }
                    ElementDisposition::Flattened { probe, reason, .. } => {
                        assert!(
                            !reason.is_empty(),
                            "`{name}` is flattened, which has to be a stated decision"
                        );
                        let inlines = probe_inlines(probe);
                        assert!(
                            inlines
                                .iter()
                                .all(|value| matches!(value, CllInline::Text(_))),
                            "`{name}` is declared flattened but the importer gives it a typed inline: {inlines:?}"
                        );
                        assert!(
                        inlines.iter().any(
                            |value| matches!(value, CllInline::Text(text) if text.contains("PROBE"))
                        ),
                        "`{name}` is declared flattened, so its own text is all that survives"
                    );
                    }
                }
            }
        }
        assert!(
            context_problems.is_empty(),
            "the inventory's contexts disagree with the vendored sources:\n{}",
            context_problems.join("\n")
        );
    }

    /// A chapter's index terms are collected from every non-section child, not
    /// from the nodes that survive block parsing. An `<indexterm>` carries no
    /// visible text, so it is filtered out of the renderable prelude; scanning
    /// only that list would silently lose a term written as a direct child of
    /// the chapter. colojban 1.3.4 nests all of its front-matter terms, so this
    /// shape is not currently in the book - which is exactly why it needs a
    /// test rather than a corpus count.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chapter_front_matter_index_terms_survive_wherever_they_are_written() {
        let probe = concat!(
            r#"<article xml:id="probe-chapter"><title>Probe</title>"#,
            "<indexterm><primary>direct child</primary></indexterm>",
            "<para><indexterm><primary>nested in prose</primary></indexterm>Front matter.</para>",
            r#"<section xml:id="probe-first"><title>First</title>"#,
            "<para><indexterm><primary>inside a section</primary></indexterm>Body.</para>",
            "</section></article>",
        );
        let document = Document::parse(probe).expect("probe chapter parses");
        let (chapter, _, _, _, index_entries) = parse_chapter(
            document.root_element(),
            CllDivision::Appendix,
            "probe.xml",
            &mut Default::default(),
        )
        .expect("the probe chapter imports");

        let entries = index_entries
            .iter()
            .map(|entry| (entry.path.key(), entry.section_id.as_str()))
            .collect::<BTreeSet<_>>();
        assert!(
            entries.contains(&("direct child".to_owned(), "probe-first")),
            "an index term written as a direct chapter child is indexed at the first section: {entries:?}"
        );
        assert!(
            entries.contains(&("nested in prose".to_owned(), "probe-first")),
            "an index term nested in front-matter prose is indexed at the first section: {entries:?}"
        );
        assert!(
            entries.contains(&("inside a section".to_owned(), "probe-first")),
            "a section's own index terms keep naming that section: {entries:?}"
        );
        assert_eq!(chapter.root_section_ids, ["probe-first"]);

        // The term itself is invisible, so it contributes no rendered block.
        assert!(
            !format!("{:?}", chapter.prelude_blocks).contains("direct child"),
            "an index term is not rendered as prose"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn grammar_links_share_generated_sibling_page_ids_and_keep_local_fragments() {
        let document = Document::parse(
            r#"
            <chapter xml:id="probe"><title>Probe</title>
              <section xml:id="section-EBNF"><title>Grammar</title>
                <section xml:id="page-a"><title>A</title>
                  <variablelist><varlistentry><term>alpha =</term>
                    <listitem><para>alpha beta</para></listitem>
                  </varlistentry></variablelist>
                </section>
                <section><title>B</title>
                  <variablelist><varlistentry><term>beta =</term>
                    <listitem><para>alpha beta</para></listitem>
                  </varlistentry></variablelist>
                </section>
              </section>
            </chapter>"#,
        )
        .expect("probe XML parses");
        let (_, sections, _, _, _) = parse_chapter(
            document.root_element(),
            CllDivision::Chapter {
                number: std::num::NonZeroU16::new(21).unwrap(),
            },
            "21.xml",
            &mut Default::default(),
        )
        .expect("grammar probe imports");
        assert_eq!(sections[0].child_section_ids, ["page-a", "section-EBNF-s2"]);
        for (page, rule, expected_alpha, expected_beta) in [
            (
                "page-a",
                "alpha",
                "#ebnf-rule-alpha",
                "section/section-EBNF-s2#ebnf-rule-beta",
            ),
            (
                "section-EBNF-s2",
                "beta",
                "section/page-a#ebnf-rule-alpha",
                "#ebnf-rule-beta",
            ),
        ] {
            let section = sections
                .iter()
                .find(|section| section.section_id == page)
                .unwrap();
            let [CllBlock::Ebnf { entries, .. }] = section.blocks.as_slice() else {
                panic!("expected one grammar block on {page}");
            };
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].rule_name, rule);
            let links = entries[0]
                .rhs
                .iter()
                .filter_map(|token| match token {
                    CllEbnfToken::Nonterminal { body, href } => {
                        Some((body.as_str(), href.as_deref()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(
                links,
                [
                    ("alpha", Some(expected_alpha)),
                    ("beta", Some(expected_beta))
                ]
            );
            assert_eq!(entries[0].anchor_id, format!("ebnf-rule-{rule}"));
        }
    }

    /// This probe covers subsection ownership independently of the book.
    /// Terms and examples belong to their subsection. An id-less subsection
    /// gets an id from its parent, and nesting two levels deep is rejected.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_sections_import_as_numbered_subsections_of_their_parent() {
        let probe = concat!(
            r#"<chapter xml:id="probe-chapter"><title>Probe</title>"#,
            r#"<section xml:id="probe-parent"><title>Parent</title>"#,
            "<para><indexterm><primary>parent term</primary></indexterm>Parent text.</para>",
            r#"<section xml:id="probe-child"><title>Child</title>"#,
            "<para><indexterm><primary>child term</primary></indexterm>Child text.</para>",
            r#"<example xml:id="example-probe-child"><title/>"#,
            "<interlinear-gloss><jbo>mi klama</jbo></interlinear-gloss></example>",
            "</section>",
            "<section><title>Unnamed</title><para>No id.</para></section>",
            "</section></chapter>",
        );
        let document = Document::parse(probe).expect("probe chapter parses");
        let chapter_seven = CllDivision::Chapter {
            number: std::num::NonZeroU16::new(7).expect("non-zero"),
        };
        let (chapter, sections, examples, anchors, index_entries) = parse_chapter(
            document.root_element(),
            chapter_seven,
            "07.xml",
            &mut Default::default(),
        )
        .expect("the probe chapter imports");

        assert_eq!(chapter.root_section_ids, ["probe-parent"]);
        let summary = sections
            .iter()
            .map(|section| {
                (
                    section.section_id.as_str(),
                    section.number.map(|number| number.to_string()),
                    section.parent_section_id.as_deref(),
                    section.child_section_ids.clone(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            [
                (
                    "probe-parent",
                    Some("7.1".to_owned()),
                    None,
                    vec!["probe-child".to_owned(), "probe-parent-s2".to_owned()],
                ),
                (
                    "probe-child",
                    Some("7.1.1".to_owned()),
                    Some("probe-parent"),
                    vec![]
                ),
                (
                    "probe-parent-s2",
                    Some("7.1.2".to_owned()),
                    Some("probe-parent"),
                    vec![]
                ),
            ]
        );
        // The parent's own blocks hold only its own text, not its children's.
        assert!(!format!("{:?}", sections[0].blocks).contains("Child text"));

        let entries = index_entries
            .iter()
            .map(|entry| (entry.path.key(), entry.section_id.as_str()))
            .collect::<BTreeSet<_>>();
        assert!(
            entries.contains(&("parent term".to_owned(), "probe-parent")),
            "{entries:?}"
        );
        assert!(
            entries.contains(&("child term".to_owned(), "probe-child")),
            "{entries:?}"
        );
        assert!(
            !entries.contains(&("child term".to_owned(), "probe-parent")),
            "{entries:?}"
        );

        let [example] = examples.as_slice() else {
            panic!("the probe has one example, got {examples:?}");
        };
        assert_eq!(example.reference.section_id, "probe-child");
        assert_eq!(
            example
                .reference
                .section_number
                .map(|number| number.to_string()),
            Some("7.1.1".to_owned())
        );
        assert!(
            anchors
                .iter()
                .any(|(id, anchor)| id == "probe-child" && anchor.label == "7.1.1. Child")
        );

        let too_deep = concat!(
            r#"<chapter xml:id="deep"><title>Deep</title>"#,
            r#"<section xml:id="a"><title>A</title><section xml:id="b"><title>B</title>"#,
            r#"<section xml:id="c"><title>C</title><para>Too deep.</para></section>"#,
            "</section></section></chapter>",
        );
        let document = Document::parse(too_deep).expect("deep probe parses");
        assert!(matches!(
            parse_chapter(
                document.root_element(),
                chapter_seven,
                "07.xml", &mut Default::default()),
            Err(CllError::Parse(message)) if message.contains("two levels deep")
        ));
    }

    /// A table writes its row areas either as DocBook `tgroup` children or as
    /// direct `thead`/`tbody` children of the table itself. Both areas have to
    /// be resolved under the same node: resolving `tbody` first and then
    /// searching inside it for `thead` hid every header of the HTML-shaped
    /// tables, which is how four chrestomathy texts and one appendix table lost
    /// their header rows silently.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn both_table_shapes_import_their_header_and_body_rows() {
        for (shape, probe) in [
            ("direct thead/tbody siblings", TABLE_PROBE),
            ("DocBook tgroup", TGROUP_TABLE_PROBE),
        ] {
            let (blocks, _) = probe_blocks(probe);
            let [
                CllBlock::Table {
                    header_rows,
                    body_rows,
                    ..
                },
            ] = blocks.as_slice()
            else {
                panic!("{shape}: expected one table, got {blocks:?}");
            };
            assert_eq!(header_rows.len(), 1, "{shape}: one header row");
            assert_eq!(body_rows.len(), 1, "{shape}: one body row");
            assert!(
                format!("{header_rows:?}").contains("PROBE"),
                "{shape}: the header row keeps its text"
            );
            assert!(
                format!("{body_rows:?}").contains("PROBE"),
                "{shape}: the body row keeps its text"
            );
        }

        // A table with no header area still imports, with an empty header.
        let (blocks, _) =
            probe_blocks("<informaltable><tbody><tr><td>PROBE</td></tr></tbody></informaltable>");
        let [
            CllBlock::Table {
                header_rows,
                body_rows,
                ..
            },
        ] = blocks.as_slice()
        else {
            panic!("expected one table, got {blocks:?}");
        };
        assert!(header_rows.is_empty());
        assert_eq!(body_rows.len(), 1);
    }

    /// Cmavo and gismu cells of a cmavo table follow the dictionary link rules.
    /// A word outside a table still links through the inline path.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmavo_table_cells_follow_the_dictionary_link_rules() {
        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list>",
            "<cmavo-list-head><td><valsi>coi</valsi></td></cmavo-list-head>",
            "<cmavo-entry><cmavo>coi</cmavo></cmavo-entry>",
            "<cmavo-entry><gismu>klama</gismu></cmavo-entry>",
            "<cmavo-entry><selmaho>coi</selmaho></cmavo-entry>",
            "<cmavo-entry><rafsi>coi</rafsi></cmavo-entry>",
            "<cmavo-entry><series>COI</series></cmavo-entry>",
            "<cmavo-entry><description>see <valsi>klama</valsi> now</description></cmavo-entry>",
            "<cmavo-entry><description><rafsi>coi</rafsi></description></cmavo-entry>",
            "<cmavo-entry><description>see <xref linkend=\"section-erasure\"/></description></cmavo-entry>",
            "<cmavo-entry><pseudo-cmavo>ba'e</pseudo-cmavo></cmavo-entry>",
            "<cmavo-entry><compound>roinai</compound></cmavo-entry>",
            "<cmavo-entry><gismu>[jundi]</gismu></cmavo-entry>",
            "<cmavo-entry><gismu>-----</gismu></cmavo-entry>",
            "<cmavo-entry><gismu>[cmavo: mi]</gismu></cmavo-entry>",
            "<cmavo-entry><cmavo>tense+ <valsi>ki</valsi></cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo><valsi>do'e</valsi></cmavo></cmavo-entry>",
            "<cmavo-entry><gismu><valsi>-----</valsi></gismu></cmavo-entry>",
            "<cmavo-entry><cmavo>roinai</cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo>pino'o</cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo>.ui</cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo>Klama</cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo>uih</cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo>u.i</cmavo></cmavo-entry>",
            "<cmavo-entry><cmavo> </cmavo></cmavo-entry>",
            "</cmavo-list>",
        ));
        let CllBlock::CmavoList { headers, rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert_eq!(headers.len(), 1);
        assert!(
            is_dictionary_word_link(&headers[0], "coi", "coi"),
            "an explicit valsi in a header keeps its link, got {headers:?}"
        );

        let cell = |index: usize| rows[index][0].inlines();
        assert!(matches!(
            rows[0][0].as_data(),
            data!(CllCmavoListCell::Word { .. })
        ));
        assert!(matches!(
            rows[2][0].as_data(),
            data!(CllCmavoListCell::Other { .. })
        ));
        assert!(is_dictionary_word_link(cell(0), "coi", "coi"));
        assert!(is_dictionary_word_link(cell(1), "klama", "klama"));
        assert_eq!(cell(2), [CllInline::Text("coi".to_owned())]);
        assert_eq!(cell(3), [CllInline::Text("coi".to_owned())]);
        assert_eq!(cell(4), [CllInline::Text("COI".to_owned())]);
        assert!(matches!(
            cell(5),
            [
                CllInline::Text(lead),
                CllInline::Link {
                    kind: CllLinkKind::Dictionary,
                    target,
                    inlines,
                },
                CllInline::Text(tail),
            ] if lead == "see "
                && tail == " now"
                && target == "klama"
                && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "klama")
        ));
        assert!(is_rafsi_word_link(cell(6), "coi", "coi"));
        assert!(matches!(
            cell(7),
            [
                CllInline::Text(lead),
                CllInline::Link {
                    kind: CllLinkKind::Section,
                    target,
                    inlines,
                },
            ] if lead == "see "
                && target == "section-erasure"
                && matches!(inlines.as_slice(), [CllInline::Text(label)] if label == "section-erasure")
        ));
        assert_eq!(cell(8), [CllInline::Text("ba'e".to_owned())]);
        assert_eq!(cell(9), [CllInline::Text("roinai".to_owned())]);
        assert!(matches!(
            cell(10),
            [
                CllInline::Text(open),
                CllInline::Link {
                    target,
                    inlines,
                    kind: CllLinkKind::Dictionary,
                },
                CllInline::Text(close),
            ] if open == "["
                && close == "]"
                && target == "jundi"
                && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "jundi")
        ));
        assert_eq!(cell(11), [CllInline::Text("-----".to_owned())]);
        assert_eq!(cell(12), [CllInline::Text("[cmavo: mi]".to_owned())]);
        assert_eq!(cell(13), [CllInline::Text("tense+ ki".to_owned())]);
        assert!(is_dictionary_word_link(cell(14), "do'e", "do'e"));
        assert_eq!(cell(15), [CllInline::Text("-----".to_owned())]);
        assert!(is_dictionary_miss_word(cell(16), "roinai"));
        assert!(is_dictionary_miss_word(cell(17), "pino'o"));
        assert!(is_dictionary_word_link(cell(18), ".ui", "ui"));
        assert!(is_dictionary_miss_word(cell(19), "Klama"));
        assert!(is_dictionary_miss_word(cell(20), "uih"));
        assert!(is_dictionary_miss_word(cell(21), "u.i"));
        assert!(cell(22).is_empty(), "a blank cell stays empty");

        let outside = probe_inlines("<para><valsi>klama</valsi></para>");
        assert!(
            is_dictionary_word_link(&outside, "klama", "klama"),
            "a valsi outside a cmavo table still links, got {outside:?}"
        );
        let folded = probe_inlines("<jbo><cmavo>Klama</cmavo></jbo>");
        assert!(
            is_dictionary_word_link(&folded, "Klama", "klama"),
            "a cmavo outside a table still uses the inline link, got {folded:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_valsi_inside_brackets_joins_without_padding() {
        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-entry>",
            "<gismu>[<valsi>jundi</valsi>]</gismu>",
            "</cmavo-entry></cmavo-list>",
        ));
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert_eq!(
            crate::cmavo_cell_plain_text(rows[0][0].inlines()),
            "[jundi]"
        );
        assert!(matches!(
            rows[0][0].inlines(),
            [
                CllInline::Text(open),
                CllInline::Link {
                    target,
                    inlines,
                    kind: CllLinkKind::Dictionary,
                },
                CllInline::Text(close),
            ] if open == "["
                && close == "]"
                && target == "jundi"
                && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "jundi")
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn adjacent_valsi_link_separately_and_a_space_keeps_one_candidate() {
        let shapes = [
            (
                "<valsi>roi</valsi><valsi>nai</valsi>",
                "roinai",
                &[word_part("roi", Some("roi")), word_part("nai", Some("nai"))]
                    as &[CllCmavoWordPart],
            ),
            (
                "<valsi>pi</valsi><valsi>no'o</valsi>",
                "pino'o",
                &[word_part("pi", Some("pi")), word_part("no'o", Some("no'o"))],
            ),
            (
                "<valsi>pi</valsi><valsi>rau</valsi>",
                "pirau",
                &[word_part("pi", Some("pi")), word_part("rau", Some("rau"))],
            ),
            (
                "<valsi>roi</valsi><valsi>zzzz</valsi>",
                "roizzzz",
                &[word_part("roi", Some("roi")), word_part("zzzz", None)],
            ),
            (
                r#"<valsi>roi</valsi><valsi valid="false">nai</valsi>"#,
                "roinai",
                &[word_part("roi", Some("roi")), word_part("nai", None)],
            ),
        ];
        for (inner, plain, expected) in shapes {
            let cell = word_cell_from_inner(inner);
            assert_eq!(cell.word_parts().as_deref(), Some(expected), "{inner}");
            assert!(cell.word_cell().is_none(), "{inner}");
            assert_eq!(
                crate::cmavo_cell_plain_text(cell.inlines()),
                plain,
                "{inner}"
            );
        }

        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-entry>",
            r#"<cmavo valid="false"><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            "</cmavo-entry></cmavo-list>",
        ));
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert_eq!(
            rows[0][0].word_parts().as_deref(),
            Some([word_part("roi", None), word_part("nai", None)].as_slice())
        );
        assert!(
            !rows[0][0]
                .inlines()
                .iter()
                .any(|inline| matches!(inline, CllInline::Link { .. }))
        );
        assert_eq!(crate::cmavo_cell_plain_text(rows[0][0].inlines()), "roinai");

        let spaced = word_cell_from_inner("<valsi>roi</valsi> <valsi>nai</valsi>");
        assert!(spaced.word_parts().is_none());
        assert_eq!(spaced.inlines(), [CllInline::Text("roi nai".to_owned())]);
        assert_eq!(crate::cmavo_cell_plain_text(spaced.inlines()), "roi nai");

        let compound = word_cell_from_inner("coico'o");
        assert!(compound.word_parts().is_none());
        assert!(
            is_dictionary_word_link(compound.inlines(), "coico'o", "coico'o"),
            "a plain compound still links as one word, got {compound:?}"
        );

        let site = embedded_cll_site().expect("embedded CLL should load");
        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-list-head><td>cmavo</td></cmavo-list-head>",
            "<cmavo-entry><cmavo><valsi>roi</valsi><valsi>nai</valsi></cmavo></cmavo-entry>",
            "</cmavo-list>",
        ));
        let block = &blocks[0];
        let html = render::render_block_html(site, block, CllLinkRenderMode::Web);
        assert!(
            html.contains(
                "<a href=\"../vlacku/roi\" class=\"spa-cll-link spa-cll-link-dictionary\">roi</a><a href=\"../vlacku/nai\" class=\"spa-cll-link spa-cll-link-dictionary\">nai</a>"
            ),
            "{html}"
        );
        let html_plain = render::render_block_html(site, block, CllLinkRenderMode::Plain);
        assert!(html_plain.contains("roinai"), "{html_plain}");
        assert!(!html_plain.contains("<a "), "{html_plain}");
        assert!(!html_plain.contains("roi nai"), "{html_plain}");

        let mut plain = String::new();
        render::render_block_markdown(site, block, &mut plain, 0, CllMarkdownDialect::GitHub);
        assert!(plain.contains("roinai"), "{plain}");
        assert!(!plain.contains("]("), "{plain}");
        assert!(!plain.contains("roi nai"), "{plain}");

        let mut discord = String::new();
        render::render_block_markdown(site, block, &mut discord, 0, CllMarkdownDialect::Discord);
        assert!(discord.contains("roinai"), "{discord}");
        assert!(!discord.contains("]("), "{discord}");

        let (apostrophe, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-entry>",
            "<cmavo><valsi>pi</valsi><valsi>no'o</valsi></cmavo>",
            "</cmavo-entry></cmavo-list>",
        ));
        let apostrophe_html =
            render::render_block_html(site, &apostrophe[0], CllLinkRenderMode::Web);
        assert!(
            apostrophe_html.contains(
                "<a href=\"../vlacku/pi\" class=\"spa-cll-link spa-cll-link-dictionary\">pi</a><a href=\"../vlacku/no'o\" class=\"spa-cll-link spa-cll-link-dictionary\">no'o</a>"
            ),
            "{apostrophe_html}"
        );
    }

    #[requires(!text.is_empty())]
    #[requires(!text.starts_with(is_xml_space) && !text.ends_with(is_xml_space))]
    #[requires(!text.contains(['\n', '\r']))]
    #[requires(target.is_none_or(|link| !link.is_empty() && crate::cmavo_table::is_dictionary_token(text)))]
    #[ensures(ret.text == text && ret.target == target)]
    fn word_part<'a>(text: &'a str, target: Option<&'a str>) -> CllCmavoWordPart<'a> {
        new!(CllCmavoWordPart { text, target })
    }

    #[requires(!inner.is_empty())]
    #[ensures(matches!(
        ret.as_data(),
        data!(CllCmavoListCell::Word { .. }) | data!(CllCmavoListCell::Adjacent { .. })
    ))]
    fn word_cell_from_inner(inner: &str) -> CllCmavoListCell {
        let xml =
            format!("<cmavo-list><cmavo-entry><cmavo>{inner}</cmavo></cmavo-entry></cmavo-list>");
        let (blocks, _) = probe_blocks(&xml);
        let CllBlock::CmavoList { mut rows, .. } = blocks.into_iter().next().unwrap() else {
            panic!("expected one cmavo list");
        };
        rows.remove(0).remove(0)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unlinked_valsi_part_stays_a_lojban_span_and_one_word() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let shapes = [
            (
                "<valsi>roi</valsi><valsi>nai</valsi><valsi>mi,o</valsi>",
                "roinaimi,o",
                &[
                    word_part("roi", Some("roi")),
                    word_part("nai", Some("nai")),
                    word_part("mi,o", None),
                ] as &[CllCmavoWordPart],
            ),
            (
                "<valsi>roi</valsi><valsi>mi,o</valsi>",
                "roimi,o",
                &[word_part("roi", Some("roi")), word_part("mi,o", None)],
            ),
        ];
        for (inner, plain, expected) in shapes {
            let cell = word_cell_from_inner(inner);
            assert_eq!(cell.word_parts().as_deref(), Some(expected), "{inner}");
            assert!(cell.word_cell().is_none(), "{inner}");
            assert!(
                cell.inlines()
                    .iter()
                    .all(|inline| !matches!(inline, CllInline::Text(_))),
                "{inner}: {cell:?}"
            );
            assert!(
                matches!(
                    cell.inlines().last(),
                    Some(CllInline::LanguageSpan {
                        kind: CllLanguageSpanKind::JboPhrase,
                        language: Some(language),
                        inlines,
                    }) if language.as_str() == "jbo"
                        && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "mi,o")
                ),
                "{inner}: {cell:?}"
            );
            assert_eq!(
                crate::cmavo_cell_plain_text(cell.inlines()),
                plain,
                "{inner}"
            );
            assert!(!plain.contains(' '), "{plain}");
        }

        let link = |word: &str| {
            format!(
                "<a href=\"../vlacku/{word}\" class=\"spa-cll-link spa-cll-link-dictionary\">{word}</a>"
            )
        };
        let span =
            |text: &str| format!("<span class=\"spa-cll-jbophrase\" lang=\"jbo\">{text}</span>");
        let cases = [
            (
                "all linked",
                "<cmavo><valsi>roi</valsi><valsi>nai</valsi></cmavo>",
                "roinai",
                format!("{}{}", link("roi"), link("nai")),
                "roinai".to_owned(),
                "roinai".to_owned(),
                "roinai".to_owned(),
            ),
            (
                "all unlinked",
                "<cmavo valid=\"false\"><valsi>roi</valsi><valsi>nai</valsi></cmavo>",
                "roinai",
                format!("{}{}", span("roi"), span("nai")),
                format!("{}{}", span("roi"), span("nai")),
                "roinai".to_owned(),
                "*roinai*".to_owned(),
            ),
            (
                "mixed",
                "<cmavo><valsi>roi</valsi><valsi valid=\"false\">nai</valsi></cmavo>",
                "roinai",
                format!("{}{}", link("roi"), span("nai")),
                format!("roi{}", span("nai")),
                "roinai".to_owned(),
                "roinai".to_owned(),
            ),
            (
                "non-token",
                "<cmavo><valsi>roi</valsi><valsi>nai</valsi><valsi>mi,o</valsi></cmavo>",
                "roinaimi,o",
                format!("{}{}{}", link("roi"), link("nai"), span("mi,o")),
                format!("roinai{}", span("mi,o")),
                "roinaimi,o".to_owned(),
                "roinaimi,o".to_owned(),
            ),
            (
                "one linked part",
                "<cmavo><valsi>roi</valsi><valsi>mi,o</valsi></cmavo>",
                "roimi,o",
                format!("{}{}", link("roi"), span("mi,o")),
                format!("roi{}", span("mi,o")),
                "roimi,o".to_owned(),
                "roimi,o".to_owned(),
            ),
            (
                "marked",
                "<cmavo><valsi>roi</valsi><valsi valid=\"maybe\">nai</valsi></cmavo>",
                "roinai",
                format!("{}{}", link("roi"), span("nai")),
                format!("roi{}", span("nai")),
                "roinai".to_owned(),
                "roinai".to_owned(),
            ),
            (
                "markup",
                "<cmavo><valsi>roi</valsi><valsi>[x](https://example.invalid)</valsi></cmavo>",
                "roi[x](https://example.invalid)",
                format!("{}{}", link("roi"), span("[x](https://example.invalid)")),
                format!("roi{}", span("[x](https://example.invalid)")),
                format!("roi{}", r"\[x\]\(<https://example.invalid>\)"),
                format!("roi{}", r"\[x\]\(https\://example.invalid\)"),
            ),
            (
                "html tag",
                "<cmavo><valsi>roi</valsi><valsi>&lt;a href=&quot;https://example.invalid&quot;&gt;</valsi></cmavo>",
                "roi<a href=\"https://example.invalid\">",
                format!(
                    "{}{}",
                    link("roi"),
                    span("&lt;a href=&quot;https://example.invalid&quot;&gt;")
                ),
                format!(
                    "roi{}",
                    span("&lt;a href=&quot;https://example.invalid&quot;&gt;")
                ),
                format!("roi{}", r#"\<a href="<https://example.invalid>"\>"#),
                format!("roi{}", r#"\<a href="https\://example.invalid"\>"#),
            ),
        ];
        for (name, cmavo, plain, html_web, html_plain, github, discord) in cases {
            for header in [false, true] {
                let block = cmavo_list_with_gloss(cmavo, header);
                let CllBlock::CmavoList { rows, .. } = &block else {
                    panic!("{name} should be a cmavo list");
                };
                assert_eq!(
                    crate::cmavo_cell_plain_text(rows[0][0].inlines()),
                    plain,
                    "{name}"
                );
                assert!(
                    rows[0][0]
                        .inlines()
                        .iter()
                        .all(|inline| !matches!(inline, CllInline::Text(_))),
                    "{name}"
                );
                let where_ = if header { "header" } else { "no header" };
                let html_web_text = render::render_block_html(site, &block, CllLinkRenderMode::Web);
                let html_plain_text =
                    render::render_block_html(site, &block, CllLinkRenderMode::Plain);
                assert_html_cell(&html_web_text, header, &html_web, name, where_);
                assert_html_cell(&html_plain_text, header, &html_plain, name, where_);
                let github_text = markdown_of(site, &block, CllMarkdownDialect::GitHub);
                assert_eq!(
                    github_text,
                    github_list(header, &github),
                    "{name} github {where_}"
                );
                assert!(!github_text.contains("]("), "{name} {github_text}");
                let discord_text = markdown_of(site, &block, CllMarkdownDialect::Discord);
                if header {
                    let fenced = format!("```\ncmavo | gloss\n{plain} | never\n```\n\n");
                    assert_eq!(discord_text, fenced, "{name} discord header");
                    assert!(!fenced.contains('*'), "{name}");
                    if !plain.contains("](") {
                        assert!(!fenced.contains("]("), "{name}");
                    }
                } else {
                    assert_eq!(
                        discord_text,
                        format!("{discord} · never\n\n"),
                        "{name} discord"
                    );
                    assert!(!discord_text.contains("*roi**nai*"), "{discord_text}");
                    assert!(!discord_text.contains("roi*nai*"), "{discord_text}");
                    assert!(!discord_text.contains("]("), "{discord_text}");
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_empty_valsi_part_keeps_its_neighbors_separate() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cell = word_cell_from_inner("<valsi>na'e</valsi><valsi></valsi><valsi>bo</valsi>");
        let expected = [word_part("na'e", Some("na'e")), word_part("bo", Some("bo"))];
        assert_eq!(cell.word_parts().as_deref(), Some(expected.as_slice()));
        assert!(cell.word_cell().is_none());
        assert_eq!(crate::cmavo_cell_plain_text(cell.inlines()), "na'ebo");
        assert!(
            !cell.inlines().iter().any(|inline| {
                matches!(inline, CllInline::Link { target, .. } if target == "na'ebo")
            }),
            "{cell:?}"
        );
        let blank = word_cell_from_inner("<valsi>na'e</valsi><valsi> </valsi><valsi>bo</valsi>");
        assert_eq!(blank.word_parts().as_deref(), Some(expected.as_slice()));
        let block = cmavo_list_with_gloss(
            "<cmavo><valsi>na'e</valsi><valsi></valsi><valsi>bo</valsi></cmavo>",
            false,
        );
        let rendered = markdown_of(&site, &block, CllMarkdownDialect::GitHub);
        assert_eq!(rendered, github_list(false, "na'ebo"));
        assert!(!rendered.contains("]("), "{rendered}");
    }

    /// Rule 12 is decided before empty text is discarded.
    ///
    /// An empty element does not opt the other parts out, and it does not
    /// send the remaining part through the ordinary text path. An all-empty
    /// cell has no text left. A header keeps that blank cell. A headerless
    /// row omits a blank cell, which is the same rule as any other empty cell.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_empty_valsi_keeps_rule_12_for_the_parts_that_remain() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let opted = word_cell_from_inner(r#"<valsi valid="false"/><valsi>coi</valsi>"#);
        assert!(matches!(
            opted.as_data(),
            data!(CllCmavoListCell::Adjacent { .. })
        ));
        assert!(opted.word_cell().is_none());
        assert_eq!(
            opted.word_parts().as_deref(),
            Some([word_part("coi", Some("coi"))].as_slice())
        );
        let opted_block = cmavo_list_with_gloss(
            r#"<cmavo><valsi valid="false"/><valsi>coi</valsi></cmavo>"#,
            false,
        );
        assert_eq!(
            markdown_of(&site, &opted_block, CllMarkdownDialect::GitHub),
            github_list(false, "coi")
        );

        let heading = word_cell_from_inner("<valsi/><valsi># heading</valsi>");
        assert_eq!(
            heading.word_parts().as_deref(),
            Some([word_part("# heading", None)].as_slice())
        );
        let heading_block =
            cmavo_list_with_gloss("<cmavo><valsi/><valsi># heading</valsi></cmavo>", false);
        assert_eq!(
            markdown_of(&site, &heading_block, CllMarkdownDialect::GitHub),
            github_list(false, r"\# heading")
        );

        let final_empty = word_cell_from_inner("<valsi>coi</valsi><valsi/>");
        assert_eq!(
            final_empty.word_parts().as_deref(),
            Some([word_part("coi", Some("coi"))].as_slice())
        );
        let final_block = cmavo_list_with_gloss("<cmavo><valsi>coi</valsi><valsi/></cmavo>", false);
        assert_eq!(
            markdown_of(&site, &final_block, CllMarkdownDialect::GitHub),
            github_list(false, "coi")
        );

        let all_empty = word_cell_from_inner("<valsi/><valsi/>");
        assert!(matches!(
            all_empty.as_data(),
            data!(CllCmavoListCell::Adjacent { inlines, .. }) if inlines.is_empty()
        ));
        assert_eq!(all_empty.word_parts().as_deref(), Some([].as_slice()));
        let empty_header = cmavo_list_with_gloss("<cmavo><valsi/><valsi/></cmavo>", true);
        assert_eq!(
            markdown_of(&site, &empty_header, CllMarkdownDialect::GitHub),
            github_list(true, "")
        );
        let empty_plain = cmavo_list_with_gloss("<cmavo><valsi/><valsi/></cmavo>", false);
        assert_eq!(
            markdown_of(&site, &empty_plain, CllMarkdownDialect::GitHub),
            "never\n\n"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_dictionary_token_stays_plain_and_line_start_markup_stays_text() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cases = [
            (
                "linked pause",
                "<cmavo><valsi>.ui</valsi><valsi>nai</valsi></cmavo>",
                false,
                ".uinai",
                ".uinai".to_owned(),
                ".uinai".to_owned(),
            ),
            (
                "linked pause in a table",
                "<cmavo><valsi>.ui</valsi><valsi>nai</valsi></cmavo>",
                true,
                ".uinai",
                ".uinai".to_owned(),
                String::new(),
            ),
            (
                "unlinked pause",
                "<cmavo valid=\"false\"><valsi>.ui</valsi><valsi>nai</valsi></cmavo>",
                false,
                ".uinai",
                ".uinai".to_owned(),
                "*.uinai*".to_owned(),
            ),
            (
                "unlinked pause in a table",
                "<cmavo valid=\"false\"><valsi>.ui</valsi><valsi>nai</valsi></cmavo>",
                true,
                ".uinai",
                ".uinai".to_owned(),
                String::new(),
            ),
            (
                "hash",
                "<cmavo><valsi># a</valsi><valsi>roi</valsi></cmavo>",
                false,
                "# aroi",
                r"\# aroi".to_owned(),
                r"\# aroi".to_owned(),
            ),
            (
                "hash in a table",
                "<cmavo><valsi># a</valsi><valsi>roi</valsi></cmavo>",
                true,
                "# aroi",
                "# aroi".to_owned(),
                String::new(),
            ),
            (
                "bullet",
                "<cmavo><valsi>- a</valsi><valsi>roi</valsi></cmavo>",
                false,
                "- aroi",
                r"\- aroi".to_owned(),
                r"\- aroi".to_owned(),
            ),
            (
                "bullet in a table",
                "<cmavo><valsi>- a</valsi><valsi>roi</valsi></cmavo>",
                true,
                "- aroi",
                "- aroi".to_owned(),
                String::new(),
            ),
            (
                "superscript",
                "<cmavo><valsi>roi</valsi><valsi>^2^</valsi></cmavo>",
                false,
                "roi^2^",
                r"roi\^2\^".to_owned(),
                "roi^2^".to_owned(),
            ),
            (
                "entity",
                "<cmavo><valsi>roi</valsi><valsi>&amp;copy;</valsi></cmavo>",
                false,
                "roi&copy;",
                r"roi\&copy;".to_owned(),
                "roi&copy;".to_owned(),
            ),
            (
                "ordered list",
                "<cmavo><valsi>1</valsi><valsi>. a</valsi><valsi>roi</valsi></cmavo>",
                false,
                "1. aroi",
                r"1\. aroi".to_owned(),
                r"1\. aroi".to_owned(),
            ),
            (
                "ordered list in a table",
                "<cmavo><valsi>1</valsi><valsi>. a</valsi><valsi>roi</valsi></cmavo>",
                true,
                "1. aroi",
                "1. aroi".to_owned(),
                String::new(),
            ),
            (
                "mid hyphen",
                "<cmavo><valsi>roi</valsi><valsi>-nai</valsi></cmavo>",
                false,
                "roi-nai",
                "roi-nai".to_owned(),
                "roi-nai".to_owned(),
            ),
            (
                "thematic break",
                "<cmavo><valsi>-</valsi><valsi>--</valsi></cmavo>",
                false,
                "---",
                r"\---".to_owned(),
                "*---*".to_owned(),
            ),
            (
                "thematic break in a table",
                "<cmavo><valsi>-</valsi><valsi>--</valsi></cmavo>",
                true,
                "---",
                "---".to_owned(),
                String::new(),
            ),
            (
                "hash word",
                "<cmavo><valsi>#a</valsi><valsi>roi</valsi></cmavo>",
                false,
                "#aroi",
                "#aroi".to_owned(),
                "#aroi".to_owned(),
            ),
            (
                "hyphen word",
                "<cmavo><valsi>-nai</valsi><valsi>roi</valsi></cmavo>",
                false,
                "-nairoi",
                "-nairoi".to_owned(),
                "-nairoi".to_owned(),
            ),
            (
                "ordered word",
                "<cmavo><valsi>1</valsi><valsi valid=\"false\">.a</valsi></cmavo>",
                false,
                "1.a",
                "1.a".to_owned(),
                "*1.a*".to_owned(),
            ),
        ];
        for (name, cmavo, header, plain_word, github, discord) in cases {
            let block = cmavo_list_with_gloss(cmavo, header);
            assert_eq!(
                crate::cmavo_cell_plain_text(match &block {
                    CllBlock::CmavoList { rows, .. } => rows[0][0].inlines(),
                    _ => panic!("{name} should be a cmavo list"),
                }),
                plain_word,
                "{name}"
            );
            let github_text = markdown_of(&site, &block, CllMarkdownDialect::GitHub);
            assert_eq!(github_text, github_list(header, &github), "{name} github");
            assert!(!github_text.contains("]("), "{name} {github_text}");
            let discord_text = markdown_of(&site, &block, CllMarkdownDialect::Discord);
            if header {
                let fenced = format!("```\ncmavo | gloss\n{plain_word} | never\n```\n\n");
                assert_eq!(discord_text, fenced, "{name} discord");
            } else {
                assert_eq!(
                    discord_text,
                    format!("{discord} · never\n\n"),
                    "{name} discord"
                );
                assert!(!discord_text.contains("]("), "{discord_text}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_thematic_break_without_a_description_stays_text() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let cmavo = "<cmavo><valsi>-</valsi><valsi>--</valsi></cmavo>";
        for header in [false, true] {
            let block = cmavo_list_cell_only(cmavo, header);
            let github = markdown_of(&site, &block, CllMarkdownDialect::GitHub);
            let discord = markdown_of(&site, &block, CllMarkdownDialect::Discord);
            if header {
                assert_eq!(github, "| cmavo |\n| --- |\n| --- |\n\n");
                let fenced = "```\ncmavo\n---\n```\n\n";
                assert_eq!(discord, fenced);
            } else {
                assert_eq!(github, "\\---\n\n");
                assert_eq!(discord, "*---*\n\n");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_newline_in_a_valsi_does_not_form_a_setext_heading() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let block = cmavo_list_with_gloss(
            "<cmavo><valsi>Title\n=</valsi><valsi>=</valsi></cmavo>",
            false,
        );
        assert_eq!(
            crate::cmavo_cell_plain_text(match &block {
                CllBlock::CmavoList { rows, .. } => rows[0][0].inlines(),
                _ => panic!("expected a cmavo list"),
            }),
            "Title =="
        );
        let github = markdown_of(&site, &block, CllMarkdownDialect::GitHub);
        assert_eq!(github, "Title == | never\n\n");
        let discord = markdown_of(&site, &block, CllMarkdownDialect::Discord);
        assert_eq!(discord, "*Title ==* · never\n\n");
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(matches!(ret, CllBlock::CmavoList { .. }))]
    fn cmavo_list_cell_only(cmavo: &str, header: bool) -> CllBlock {
        let head = if header {
            "<cmavo-list-head><td>cmavo</td></cmavo-list-head>"
        } else {
            ""
        };
        let (blocks, _) = probe_blocks(&format!(
            "<cmavo-list>{head}<cmavo-entry>{cmavo}</cmavo-entry></cmavo-list>"
        ));
        blocks.into_iter().next().expect("one cmavo list")
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_html_cell(html: &str, header: bool, cell: &str, name: &str, where_: &str) {
        assert!(
            html.contains("class=\"cll-cmavo-list\""),
            "{name} html {where_}: {html}"
        );
        assert!(
            html.contains(&format!("<td>{cell}</td><td>never</td>")),
            "{name} html {where_}: {html}"
        );
        if header {
            assert!(
                html.contains("<th>cmavo</th><th>gloss</th>"),
                "{name} html {where_}: {html}"
            );
        } else {
            assert!(!html.contains("<th>"), "{name} html {where_}: {html}");
        }
    }

    #[requires(true)]
    #[ensures(ret.contains(cell))]
    fn github_list(header: bool, cell: &str) -> String {
        if header {
            format!("| cmavo | gloss |\n| --- | --- |\n| {cell} | never |\n\n")
        } else {
            format!("{cell} | never\n\n")
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn markdown_of(site: &CllSite, block: &CllBlock, dialect: CllMarkdownDialect) -> String {
        let mut output = String::new();
        render::render_block_markdown(site, block, &mut output, 0, dialect);
        output
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn github_address_pipe_stays_in_one_table_cell() {
        let site = embedded_cll_site().expect("embedded CLL loads");
        let block = cmavo_list_with_gloss(
            "<cmavo><valsi>https://example.org/a|b</valsi><valsi>roi</valsi></cmavo>",
            true,
        );
        assert_eq!(
            markdown_of(&site, &block, CllMarkdownDialect::GitHub),
            "| cmavo | gloss |\n| --- | --- |\n| <https://example.org/a&#124;broi> | never |\n\n"
        );
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(matches!(ret, CllBlock::CmavoList { .. }))]
    fn cmavo_list_with_gloss(cmavo: &str, header: bool) -> CllBlock {
        let head = if header {
            "<cmavo-list-head><td>cmavo</td><td>gloss</td></cmavo-list-head>"
        } else {
            ""
        };
        let (blocks, _) = probe_blocks(&format!(
            "<cmavo-list>{head}<cmavo-entry>{cmavo}<description>never</description></cmavo-entry></cmavo-list>"
        ));
        blocks.into_iter().next().expect("one cmavo list")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_pause_dot_before_a_nested_valsi_stays_attached() {
        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-entry>",
            "<cmavo>.<valsi>ui</valsi></cmavo>",
            "</cmavo-entry></cmavo-list>",
        ));
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert_eq!(crate::inline_plain_text(rows[0][0].inlines()), ".ui");
        assert!(
            is_dictionary_word_link(rows[0][0].inlines(), ".ui", "ui"),
            "got {:?}",
            rows[0][0]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn hidden_markup_in_a_cmavo_cell_does_not_join_the_word() {
        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-entry><cmavo>",
            "coi<indexterm><primary>hidden term</primary></indexterm>",
            "<anchor xml:id=\"hidden-anchor\"/>.",
            "<phrase role=\"display-none\">hidden</phrase>co'o",
            "</cmavo></cmavo-entry></cmavo-list>",
        ));
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert_eq!(crate::inline_plain_text(rows[0][0].inlines()), "coi.co'o");
        assert_eq!(
            rows[0][0].inlines(),
            [CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::JboPhrase,
                language: Some(CllLanguage::lojban()),
                inlines: vec![CllInline::Text("coi.co'o".to_owned())],
            }]
            .as_slice()
        );
        assert!(
            !rows[0][0]
                .inlines()
                .iter()
                .any(|inline| matches!(inline, CllInline::Link { .. }))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_false_on_a_cmavo_cell_does_not_link() {
        assert_opted_out_cell(r#"<cmavo valid="false">coi</cmavo>"#, "coi");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn glossary_false_on_a_gismu_cell_does_not_link() {
        assert_opted_out_cell(r#"<gismu glossary="false">klama</gismu>"#, "klama");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_maybe_on_a_nested_valsi_does_not_link() {
        assert_opted_out_cell(r#"<cmavo><valsi valid="maybe">coi</valsi></cmavo>"#, "coi");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_dot_valsi_outside_a_word_cell_stays_plain() {
        for cell_xml in [
            "<description><valsi>.</valsi></description>",
            "<description>[<valsi>.</valsi>]</description>",
            "<description><valsi>...</valsi></description>",
            "<selmaho><valsi>.</valsi></selmaho>",
        ] {
            let xml = format!(
                "<cmavo-list><cmavo-entry><cmavo>coi</cmavo>{cell_xml}</cmavo-entry></cmavo-list>"
            );
            let (blocks, _) = probe_blocks(&xml);
            let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
                panic!("expected one cmavo list, got {blocks:?}");
            };
            assert!(
                matches!(rows[0][0].as_data(), data!(CllCmavoListCell::Word { .. })),
                "{cell_xml}"
            );
            assert!(
                matches!(rows[0][1].as_data(), data!(CllCmavoListCell::Other { .. })),
                "{cell_xml}"
            );
            let inlines = rows[0][1].inlines();
            assert!(
                rows[0][1].word_cell().is_none(),
                "{cell_xml} reached the word view: {inlines:?}"
            );
            let expected = if cell_xml.contains("[<valsi>") {
                "[.]"
            } else if cell_xml.contains("...") {
                "..."
            } else {
                "."
            };
            assert_eq!(crate::inline_plain_text(inlines), expected, "{cell_xml}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_english_bracket_in_a_description_stays_an_ordinary_cell() {
        let (blocks, _) = probe_blocks(concat!(
            "<cmavo-list><cmavo-entry><cmavo>coi</cmavo>",
            "<description>[idiom]</description>",
            "<description>[<valsi>klama</valsi>]</description>",
            "</cmavo-entry></cmavo-list>",
        ));
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert!(matches!(
            rows[0][1].as_data(),
            data!(CllCmavoListCell::Other { .. })
        ));
        assert_eq!(
            rows[0][1].inlines(),
            [CllInline::Text("[idiom]".to_owned())].as_slice()
        );
        // `[idiom]` has the bracket shape. The ordinary cell is what keeps
        // the reader from treating that text as a word cell.
        assert!(rows[0][1].word_inlines().is_none());
        assert_eq!(crate::inline_plain_text(rows[0][1].inlines()), "[idiom]");
        assert!(matches!(
            rows[0][2].as_data(),
            data!(CllCmavoListCell::Other { .. })
        ));
        assert_eq!(crate::inline_plain_text(rows[0][2].inlines()), "[klama]");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_marked_valsi_stays_an_unlinked_lojban_span() {
        for valid in ["false", "maybe"] {
            let xml = format!(
                "<cmavo-list><cmavo-entry><cmavo>coi</cmavo><description><valsi valid=\"{valid}\">coi</valsi></description></cmavo-entry></cmavo-list>"
            );
            let (blocks, _) = probe_blocks(&xml);
            let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
                panic!("expected one cmavo list, got {blocks:?}");
            };
            assert!(
                is_unlinked_lojban_word(rows[0][1].inlines(), "coi"),
                "valid={valid}: {:?}",
                rows[0][1]
            );
            assert!(rows[0][1].word_cell().is_none());
            assert_eq!(crate::inline_plain_text(rows[0][1].inlines()), "coi");

            let paragraph = format!("<para><valsi valid=\"{valid}\">coi</valsi></para>");
            let outside = probe_inlines(&paragraph);
            assert!(
                is_unlinked_lojban_word(&outside, "coi"),
                "valid={valid} outside a table: {outside:?}"
            );
            assert_eq!(paragraph_text(&paragraph), "coi");
        }
        let spaced = probe_inlines("<para>see <valsi valid=\"false\">coi ro</valsi> now</para>");
        assert!(
            matches!(
                spaced.as_slice(),
                [
                    CllInline::Text(lead),
                    CllInline::LanguageSpan {
                        kind: CllLanguageSpanKind::MarkedValsi,
                        language: Some(language),
                        inlines,
                    },
                    CllInline::Text(tail),
                ] if lead == "see "
                    && tail == " now"
                    && language.as_str() == "jbo"
                    && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "coi ro")
            ),
            "{spaced:?}"
        );
        assert_eq!(
            paragraph_text("<para>see <valsi valid=\"false\">coi ro</valsi> now</para>"),
            "see coi ro now"
        );
        let still_linked = probe_inlines("<para><valsi valid=\"true\">coi</valsi></para>");
        assert!(
            is_dictionary_word_link(&still_linked, "coi", "coi"),
            "valid=true still links, got {still_linked:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_paragraph_keeps_a_bracketed_valsi_tight() {
        // The source has no whitespace inside the brackets, so the plain
        // text has none either (#1411).
        let alone = paragraph_text("<para>[<valsi>klama</valsi>]</para>");
        let after_text = paragraph_text("<para>see [<valsi>klama</valsi>]</para>");
        let spaced = paragraph_text("<para>see [ <valsi>klama</valsi> ]</para>");
        assert_eq!(alone, "[klama]");
        assert_eq!(after_text, "see [klama]");
        assert_eq!(spaced, "see [ klama ]");
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_opted_out_cell(cell_xml: &str, text: &str) {
        let xml = format!("<cmavo-list><cmavo-entry>{cell_xml}</cmavo-entry></cmavo-list>");
        let (blocks, _) = probe_blocks(&xml);
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert!(
            is_unlinked_lojban_word(rows[0][0].inlines(), text),
            "got {:?}",
            rows[0][0]
        );
        assert_eq!(crate::inline_plain_text(rows[0][0].inlines()), text);
    }

    #[requires(!xml.is_empty())]
    #[ensures(!ret.is_empty())]
    fn paragraph_text(xml: &str) -> String {
        let (blocks, _) = probe_blocks(xml);
        match &blocks[0] {
            CllBlock::Paragraph { text, .. } => text.clone(),
            _ => panic!("expected one paragraph, got {blocks:?}"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_dictionary_word_link(cell: &[CllInline], display: &str, target: &str) -> bool {
        is_word_link(cell, CllLinkKind::Dictionary, display, target)
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_marked_bracket(cell: &[CllInline], word: &str) -> bool {
        matches!(
            cell,
            [
                CllInline::Text(open),
                CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::MarkedValsi,
                    language,
                    inlines,
                },
                CllInline::Text(close),
            ] if open == "["
                && close == "]"
                && language.as_ref().map(CllLanguage::as_str) == Some("jbo")
                && matches!(inlines.as_slice(), [CllInline::Text(shown)] if shown == word)
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_unlinked_lojban_word(cell: &[CllInline], text: &str) -> bool {
        matches!(
            cell,
            [CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::MarkedValsi,
                language,
                inlines,
            }] if language.as_ref().map(CllLanguage::as_str) == Some("jbo")
                && matches!(inlines.as_slice(), [CllInline::Text(shown)] if shown == text)
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_dictionary_miss_word(cell: &[CllInline], text: &str) -> bool {
        matches!(
            cell,
            [CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::JboPhrase,
                language,
                inlines,
            }] if language.as_ref().map(CllLanguage::as_str) == Some("jbo")
                && matches!(inlines.as_slice(), [CllInline::Text(shown)] if shown == text)
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_rafsi_word_link(cell: &[CllInline], display: &str, target: &str) -> bool {
        is_word_link(cell, CllLinkKind::Rafsi, display, target)
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_word_link(cell: &[CllInline], kind: CllLinkKind, display: &str, target: &str) -> bool {
        matches!(
            cell,
            [CllInline::Link {
                target: link_target,
                inlines,
                kind: link_kind,
            }] if link_kind == &kind
                && link_target == target
                && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == display)
        )
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_marked_lujvo_keeps_its_vlacku_link() {
        assert!(single_bare_lujvo("jbobliku"), "jbobliku is a lujvo");
        assert!(single_bare_lujvo("brivla"), "brivla is a lujvo");
        assert!(!single_bare_lujvo("klama"), "a gismu is not a lujvo");
        assert!(!single_bare_lujvo("coi"), "a cmavo is not a lujvo");
        assert!(
            !single_bare_lujvo("zzzz"),
            "a morphology error stays unlinked"
        );
        assert!(
            !single_bare_lujvo("coi ro"),
            "more than one word stays unlinked"
        );
        assert!(
            !single_bare_lujvo("zo jbobliku"),
            "a quote is not a bare lujvo"
        );
        assert!(crate::cmavo_table::is_dictionary_token("jbobliku"));
        assert!(crate::cmavo_table::is_dictionary_token("brivla"));

        for (valid, word) in [("maybe", "jbobliku"), ("false", "brivla")] {
            let paragraph = format!("<para><valsi valid=\"{valid}\">{word}</valsi></para>");
            let outside = probe_inlines(&paragraph);
            assert!(
                is_dictionary_word_link(&outside, word, word),
                "valid={valid} {word} links, got {outside:?}"
            );
            assert_eq!(paragraph_text(&paragraph), word);
        }

        // `brivla` is in the shipped dictionary. A cell mark does not opt it
        // out, so the ordinary lookup links it.
        for (valid, word) in [("false", "brivla")] {
            assert_linked_cell(&format!("<cmavo valid=\"{valid}\">{word}</cmavo>"), word);
            assert_linked_cell(
                &format!("<cmavo><valsi valid=\"{valid}\">{word}</valsi></cmavo>"),
                word,
            );
            let parts = word_cell_from_inner(&format!(
                "<valsi valid=\"{valid}\">{word}</valsi><valsi>coi</valsi>"
            ));
            assert_eq!(
                parts.word_parts().as_deref(),
                Some([word_part(word, Some(word)), word_part("coi", Some("coi"))].as_slice()),
                "valid={valid} {word} in a cmavo cell"
            );
            assert!(
                !entry_opted_out(&format!("<cmavo valid=\"{valid}\">{word}</cmavo>")),
                "{word}"
            );
        }

        // `jbobliku` is not in the shipped dictionary. A lujvo mark does not
        // add a link. The cell stores a marked span, so the word stays
        // searchable. The same span is used for a rule-12 part.
        for (valid, word) in [("maybe", "jbobliku")] {
            for cell_xml in [
                format!("<cmavo valid=\"{valid}\">{word}</cmavo>"),
                format!("<cmavo><valsi valid=\"{valid}\">{word}</valsi></cmavo>"),
            ] {
                let cell = entry_cell(&cell_xml);
                assert!(
                    is_unlinked_lojban_word(cell.inlines(), word),
                    "{cell_xml} got {cell:?}"
                );
                assert!(!entry_opted_out(&cell_xml), "{cell_xml}");
            }
            let parts = word_cell_from_inner(&format!(
                "<valsi valid=\"{valid}\">{word}</valsi><valsi>coi</valsi>"
            ));
            assert_eq!(
                parts.word_parts().as_deref(),
                Some([word_part(word, None), word_part("coi", Some("coi"))].as_slice()),
                "valid={valid} {word} in a cmavo cell"
            );
            assert!(
                matches!(
                    parts.inlines().first(),
                    Some(CllInline::LanguageSpan {
                        kind: CllLanguageSpanKind::MarkedValsi,
                        inlines,
                        ..
                    }) if matches!(inlines.as_slice(), [CllInline::Text(text)] if text == word)
                ),
                "valid={valid} {word} part is a marked span, got {parts:?}"
            );
        }

        for (valid, word) in [("maybe", "klama"), ("maybe", "coi"), ("false", "zzzz")] {
            let paragraph = format!("<para><valsi valid=\"{valid}\">{word}</valsi></para>");
            let outside = probe_inlines(&paragraph);
            assert!(
                is_unlinked_lojban_word(&outside, word),
                "valid={valid} {word} stays unlinked, got {outside:?}"
            );
            assert_opted_out_cell(&format!("<cmavo valid=\"{valid}\">{word}</cmavo>"), word);
            assert_opted_out_cell(
                &format!("<cmavo><valsi valid=\"{valid}\">{word}</valsi></cmavo>"),
                word,
            );
            let parts = word_cell_from_inner(&format!(
                "<valsi valid=\"{valid}\">{word}</valsi><valsi>coi</valsi>"
            ));
            assert_eq!(
                parts.word_parts().as_deref(),
                Some([word_part(word, None), word_part("coi", Some("coi"))].as_slice()),
                "valid={valid} {word} part stays unlinked"
            );
        }

        assert_opted_out_cell(r#"<gismu glossary="false">jbobliku</gismu>"#, "jbobliku");
        assert_opted_out_cell(
            r#"<cmavo glossary="false" valid="maybe">jbobliku</cmavo>"#,
            "jbobliku",
        );
        let quoted = probe_inlines(r#"<para><valsi valid="false">zo jbobliku</valsi></para>"#);
        assert!(
            is_unlinked_lojban_word(&quoted, "zo jbobliku"),
            "a quoted lujvo stays unlinked, got {quoted:?}"
        );
    }

    #[requires(!cell_xml.is_empty())]
    #[requires(!word.is_empty())]
    #[ensures(true)]
    fn assert_linked_cell(cell_xml: &str, word: &str) {
        let xml = format!("<cmavo-list><cmavo-entry>{cell_xml}</cmavo-entry></cmavo-list>");
        let (blocks, _) = probe_blocks(&xml);
        let CllBlock::CmavoList { rows, .. } = &blocks[0] else {
            panic!("expected one cmavo list, got {blocks:?}");
        };
        assert!(
            is_dictionary_word_link(rows[0][0].inlines(), word, word),
            "{cell_xml} got {:?}",
            rows[0][0]
        );
        assert_eq!(crate::inline_plain_text(rows[0][0].inlines()), word);
    }

    /// The vendored book has 210 valsi elements marked `valid="false"` or `valid="maybe"`.
    /// 153 of them are one bare lujvo and keep a vlacku link. 23 of those use
    /// `valid="false"`. 130 use `valid="maybe"`. None of the 210 sits in a cmavo list.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marked_lujvo_in_the_vendored_book_keep_vlacku_links() {
        const LINKED_SPELLINGS: &[&str] = &[
            ".enri'ykukte",
            ".enrykukte",
            "bakryta'o",
            "basygau",
            "bavlamdei",
            "bisycla",
            "bisydja",
            "blokle",
            "bridyvalsi",
            "bridyvla",
            "brivalsi",
            "cabnicte",
            "calkyguzme",
            "cibyseltuple",
            "cidjyspageti",
            "cmalyspageti",
            "cnidu'e",
            "dziseldru",
            "fetsygau",
            "ge'urzdani",
            "ge'uzda",
            "gerkyzda",
            "gerkyzdani",
            "gerzdani",
            "jbobliku",
            "jdaselsku",
            "karcykla",
            "kasmlu",
            "klamau",
            "klezba",
            "krespa",
            "lamgri",
            "lange'u",
            "likyri'a",
            "linku'i",
            "livgyterbilma",
            "lo'ikle",
            "lo'irlei",
            "logjybangirzu",
            "logjybangri",
            "logjybangygirzu",
            "logjybangygri",
            "logjybaugirzu",
            "logjybaugri",
            "lojbangirzu",
            "lojbangri",
            "lojbangygirzu",
            "lojbangygri",
            "lojbaugirzu",
            "lojbaugri",
            "lotkle",
            "lotlei",
            "manskapi",
            "matrai",
            "metcalfe",
            "mi'erxanpli",
            "mily'enri",
            "minkemxanpli",
            "naknykemcinctu",
            "naknykemcinctuca",
            "naknykemcinsyctu",
            "naknykemcinsyctuca",
            "nakykemcinctuca",
            "nakykemcinsyctu",
            "nakykemcinsyctuca",
            "nalcumki",
            "naltosymabru",
            "nelcymau",
            "nunctikezgau",
            "nunkilca'a",
            "nunklama",
            "paslinku'i",
            "posydji",
            "rairgugde",
            "risnyjelca",
            "saicli",
            "sairgoi",
            "seldzukla",
            "selgekmau",
            "seljdasku",
            "selkanla",
            "selkemdzukla",
            "selklamau",
            "selmacygu'e",
            "selnelcymau",
            "selselgekmau",
            "selseljdasku",
            "selsinxa",
            "selti'ifla",
            "selvau",
            "selzda",
            "sezydicra",
            "sikcurnu",
            "smabru",
            "soidji",
            "spageti'ykukte",
            "spagetykukte",
            "speranto",
            "tamsmi",
            "terci'e",
            "tergusni",
            "terkakpa",
            "terklamau",
            "terlantroge'u",
            "tervecnu",
            "ti'ifla",
            "tityjdu",
            "toldjuno",
            "tolmorji",
            "tolmutce",
            "tolpluka",
            "tosymabru",
            "turdu'i",
            "volratcu",
            "vu'irga'e",
            "xancypliminde",
            "xanmi'e",
            "xanplimi'e",
            "xasycakcurnu",
            "xelklama",
            "xukre'u",
            "zbikre",
            "zilpavypinxe",
            "zilrelselpinxe",
            "zuljamfu",
            "zunlyjamfu",
            "zunlyjma",
        ];
        let mut marked = 0usize;
        let mut in_cmavo_list = 0usize;
        let mut linked_rows = 0usize;
        let mut false_rows = 0usize;
        let mut maybe_rows = 0usize;
        let mut spellings = BTreeSet::new();
        for (source_path, _, compressed) in EMBEDDED_CLL_CHAPTERS {
            let xml = decode_chapter_xml(compressed).expect("embedded chapter decodes");
            let xml = sanitize_xml_entities(&xml);
            let document = Document::parse(&xml)
                .unwrap_or_else(|error| panic!("{source_path} parses: {error}"));
            for node in document.descendants() {
                if !node.is_element() || !node.has_tag_name("valsi") {
                    continue;
                }
                let valid = attr_value(node, "valid");
                if !matches!(valid, Some("false" | "maybe")) {
                    continue;
                }
                marked += 1;
                if node
                    .ancestors()
                    .any(|ancestor| ancestor.is_element() && ancestor.has_tag_name("cmavo-list"))
                {
                    in_cmavo_list += 1;
                }
                let text = visible_text(node);
                if matches!(marked_word_link(node, &text), MarkedWordLink::Lujvo) {
                    linked_rows += 1;
                    match valid {
                        Some("false") => false_rows += 1,
                        Some("maybe") => maybe_rows += 1,
                        _ => panic!("marked valsi has valid={valid:?}"),
                    }
                    spellings.insert(text);
                }
            }
        }
        // (marked, in a cmavo list, linked, linked valid=false, linked valid=maybe)
        assert_eq!(
            (marked, in_cmavo_list, linked_rows, false_rows, maybe_rows),
            (274, 0, 176, 1, 175)
        );
        assert_eq!(
            spellings,
            LINKED_SPELLINGS
                .iter()
                .map(|spelling| (*spelling).to_owned())
                .collect::<BTreeSet<_>>()
        );
    }

    /// One written lujvo covers its own span.
    ///
    /// Erasure, a second word, and separator punctuation stay unlinked.
    /// A pause period can sit outside the word span. An inner comma stays
    /// inside that span.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_marked_lujvo_is_one_written_word() {
        let rejected = [
            "jbobliku coi si",
            "coi si jbobliku",
            "coi su jbobliku",
            "coi sa ro jbobliku",
            "-jbobliku",
            "jbobliku-",
            "jbobliku?",
            ",jbobliku",
            "jbobliku,",
            "jbobliku ?",
            "[jbobliku]",
            "[ro'inre'o]",
            "zo jbobliku",
            "coi ro",
            "klama",
            "coi",
            "zzzz",
            "",
            "   ",
        ];
        for sample in rejected {
            assert!(
                !single_bare_lujvo(sample),
                "{sample:?} is not one written lujvo"
            );
            if is_all_xml_space(sample) {
                continue;
            }
            let paragraph = format!("<para><valsi valid=\"false\">{sample}</valsi></para>");
            let outside = probe_inlines(&paragraph);
            assert!(
                is_unlinked_lojban_word(&outside, sample),
                "{sample:?} stays unlinked, got {outside:?}"
            );
        }

        let cyrillic = "\u{04CF}jbobliku\u{04CF}";
        let kept = [
            (".jbobliku.", "jbobliku"),
            ("jbobli,ku", "jbobliku"),
            (cyrillic, "jbobliku"),
        ];
        for (shown, target) in kept {
            assert!(single_bare_lujvo(shown), "{shown:?} is one written lujvo");
            let paragraph = format!("<para><valsi valid=\"maybe\">{shown}</valsi></para>");
            let outside = probe_inlines(&paragraph);
            assert!(
                is_dictionary_word_link(&outside, shown, target),
                "{shown:?} links to {target}, got {outside:?}"
            );
        }

        // A child element adds no space (#1411): with no whitespace in the
        // source, the parts are one written word. Whitespace in the source
        // keeps two words.
        let joined =
            probe_inlines("<para><valsi valid=\"maybe\">jbo<phrase>bliku</phrase></valsi></para>");
        assert!(
            is_dictionary_word_link(&joined, "jbobliku", "jbobliku"),
            "a child with no whitespace joins the word, got {joined:?}"
        );
        let split =
            probe_inlines("<para><valsi valid=\"maybe\">jbo <phrase>bliku</phrase></valsi></para>");
        assert!(
            is_unlinked_lojban_word(&split, "jbo bliku"),
            "whitespace before a child keeps two words, got {split:?}"
        );

        for (cell_xml, word) in [
            (r#"<gismu valid="maybe">[jbobliku]</gismu>"#, "jbobliku"),
            (r#"<gismu valid="maybe">[ro'inre'o]</gismu>"#, "ro'inre'o"),
            (
                r#"<gismu>[<valsi valid="maybe">jbobliku</valsi>]</gismu>"#,
                "jbobliku",
            ),
            (
                r#"<gismu>[<valsi valid="maybe">ro'inre'o</valsi>]</gismu>"#,
                "ro'inre'o",
            ),
        ] {
            let cell = entry_cell(cell_xml);
            let target = if word == "ro'inre'o" {
                Some(word)
            } else {
                None
            };
            assert_eq!(
                cell.word_cell().and_then(|word_cell| word_cell.bracket()),
                Some((word, target)),
                "{cell_xml} got {cell:?}"
            );
            if target.is_none() {
                assert!(
                    is_marked_bracket(cell.inlines(), word),
                    "{cell_xml} got {cell:?}"
                );
            }
            assert!(!entry_opted_out(cell_xml), "{cell_xml} stays opted in");
        }

        let linked_gismu = entry_cell("<gismu>[jundi]</gismu>");
        assert_eq!(
            linked_gismu
                .word_cell()
                .and_then(|word_cell| word_cell.bracket()),
            Some(("jundi", Some("jundi")))
        );
        let plain_bracket = r#"<gismu valid="maybe">[jundi]</gismu>"#;
        let unlinked_gismu = entry_cell(plain_bracket);
        assert_eq!(
            unlinked_gismu
                .word_cell()
                .and_then(|word_cell| word_cell.bracket()),
            Some(("jundi", None)),
            "{unlinked_gismu:?}"
        );
        assert!(entry_opted_out(plain_bracket));
        assert!(
            is_marked_bracket(unlinked_gismu.inlines(), "jundi"),
            "{unlinked_gismu:?}"
        );
        let hidden_glossary = r#"<gismu glossary="false" valid="maybe">[jbobliku]</gismu>"#;
        let glossary = entry_cell(hidden_glossary);
        assert_eq!(
            glossary
                .word_cell()
                .and_then(|word_cell| word_cell.bracket()),
            Some(("jbobliku", None)),
            "{glossary:?}"
        );
        assert!(
            is_marked_bracket(glossary.inlines(), "jbobliku"),
            "{glossary:?}"
        );
        assert!(entry_opted_out(hidden_glossary));

        let lojbau = r#"<gismu valid="maybe"><valsi>lojbau</valsi><valsi>girzu</valsi></gismu>"#;
        let lojbau_cell = entry_cell(lojbau);
        assert_eq!(
            lojbau_cell.word_parts().as_deref(),
            Some(
                [
                    word_part("lojbau", Some("lojbau")),
                    word_part("girzu", Some("girzu")),
                ]
                .as_slice()
            ),
            "lojbaugirzu is one lujvo, got {lojbau_cell:?}"
        );
        assert!(!entry_opted_out(lojbau));

        // `jboblikugirzu` is a fu'ivla. The cell mark leaves both parts unlinked.
        let compound =
            r#"<gismu valid="maybe"><valsi>jbobliku</valsi><valsi>girzu</valsi></gismu>"#;
        let compound_cell = entry_cell(compound);
        assert_eq!(
            compound_cell.word_parts().as_deref(),
            Some([word_part("jbobliku", None), word_part("girzu", None)].as_slice()),
            "{compound_cell:?}"
        );
        assert!(entry_opted_out(compound));

        let empty_first = r#"<gismu valid="maybe"><valsi/><valsi>jbobliku</valsi></gismu>"#;
        let empty_cell = entry_cell(empty_first);
        assert_eq!(
            empty_cell.word_parts().as_deref(),
            Some([word_part("jbobliku", None)].as_slice()),
            "{empty_cell:?}"
        );
        assert!(!entry_opted_out(empty_first));

        let joined = r#"<gismu valid="maybe">jbo<phrase>bliku</phrase></gismu>"#;
        let joined_cell = entry_cell(joined);
        assert!(
            is_unlinked_lojban_word(joined_cell.inlines(), "jbobliku"),
            "{joined_cell:?}"
        );
        assert!(!entry_opted_out(joined));

        let phrase_part = r#"<gismu><valsi valid="maybe">jbo<phrase>bliku</phrase></valsi><valsi>coi</valsi></gismu>"#;
        let phrase_cell = entry_cell(phrase_part);
        assert_eq!(
            phrase_cell.word_parts().as_deref(),
            Some([word_part("jbobliku", None), word_part("coi", Some("coi")),].as_slice()),
            "{phrase_cell:?}"
        );
        assert!(!entry_opted_out(phrase_part));

        let hidden_lujvo =
            r#"<cmavo><phrase role="display-none" valid="false">jbobliku</phrase>coi</cmavo>"#;
        let hidden_cell = entry_cell(hidden_lujvo);
        assert!(
            is_unlinked_lojban_word(hidden_cell.inlines(), "coi"),
            "a hidden lujvo must not link coi, got {hidden_cell:?}"
        );
        assert!(entry_opted_out(hidden_lujvo));

        let hidden_noise =
            r#"<cmavo><phrase role="display-none" valid="false">zzzz</phrase>coi</cmavo>"#;
        let noise_cell = entry_cell(hidden_noise);
        assert!(
            is_unlinked_lojban_word(noise_cell.inlines(), "coi"),
            "{noise_cell:?}"
        );
        assert!(entry_opted_out(hidden_noise));
    }

    #[requires(!cell_xml.is_empty())]
    #[ensures(matches!(
        ret.as_data(),
        data!(CllCmavoListCell::Word { .. }) | data!(CllCmavoListCell::Adjacent { .. })
    ))]
    fn entry_cell(cell_xml: &str) -> CllCmavoListCell {
        let xml = format!("<cmavo-list><cmavo-entry>{cell_xml}</cmavo-entry></cmavo-list>");
        let (blocks, _) = probe_blocks(&xml);
        let CllBlock::CmavoList { mut rows, .. } = blocks.into_iter().next().unwrap() else {
            panic!("expected one cmavo list");
        };
        rows.remove(0).remove(0)
    }

    #[requires(!cell_xml.is_empty())]
    #[ensures(true)]
    fn entry_opted_out(cell_xml: &str) -> bool {
        let xml = format!("<cmavo-list><cmavo-entry>{cell_xml}</cmavo-entry></cmavo-list>");
        let document = Document::parse(&xml).unwrap_or_else(|error| panic!("{cell_xml}: {error}"));
        let cell = document
            .descendants()
            .find(|node| {
                node.is_element() && (node.has_tag_name("cmavo") || node.has_tag_name("gismu"))
            })
            .unwrap_or_else(|| panic!("{cell_xml} has no word cell"));
        cmavo_cell_opted_out(cell)
    }

    /// A rule-12 part keeps marks that sit inside it.
    ///
    /// Rule 12 starts on the cmavo or gismu tag. A nested valsi is not a
    /// second rule-12 cell. `glossary="false"` stays unlinked. A nested lujvo
    /// mark does not opt the part out. The dictionary lookup decides the
    /// link. A miss stores a marked span. A rule-12 cell does not unwrap a
    /// bracket pair.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_rule_12_part_keeps_nested_marks() {
        let nested_glossary = [
            r#"<cmavo><valsi><valsi glossary="false">co</valsi><valsi>i</valsi></valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><valsi><valsi glossary="false">coi</valsi><valsi/></valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><valsi><valsi valid="false">co</valsi><valsi>i</valsi></valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><valsi><phrase glossary="false">co</phrase><phrase>i</phrase></valsi><valsi>nai</valsi></cmavo>"#,
        ];
        for cell_xml in nested_glossary {
            let cell = entry_cell(cell_xml);
            assert_eq!(
                cell.word_parts().as_deref(),
                Some([word_part("coi", None), word_part("nai", Some("nai"))].as_slice()),
                "{cell_xml} got {cell:?}"
            );
            assert!(!entry_opted_out(cell_xml), "{cell_xml}");
        }

        let nested_lujvo = [
            r#"<gismu><valsi><phrase valid="maybe">jbobliku</phrase></valsi><valsi>coi</valsi></gismu>"#,
            r#"<gismu><valsi><valsi valid="maybe">jbobliku</valsi></valsi><valsi>coi</valsi></gismu>"#,
        ];
        for cell_xml in nested_lujvo {
            let cell = entry_cell(cell_xml);
            assert_eq!(
                cell.word_parts().as_deref(),
                Some([word_part("jbobliku", None), word_part("coi", Some("coi"))].as_slice()),
                "{cell_xml} got {cell:?}"
            );
            assert!(
                matches!(
                    cell.inlines().first(),
                    Some(CllInline::LanguageSpan {
                        kind: CllLanguageSpanKind::MarkedValsi,
                        inlines,
                        ..
                    }) if matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "jbobliku")
                ),
                "{cell_xml} got {cell:?}"
            );
            assert!(!entry_opted_out(cell_xml), "{cell_xml}");
        }

        let phrase_cell = entry_cell(r#"<gismu><phrase valid="maybe">jbobliku</phrase></gismu>"#);
        assert!(
            is_unlinked_lojban_word(phrase_cell.inlines(), "jbobliku"),
            "{phrase_cell:?}"
        );
        assert!(!entry_opted_out(
            r#"<gismu><phrase valid="maybe">jbobliku</phrase></gismu>"#
        ));

        let split_brackets = r#"<gismu valid="maybe"><valsi>[</valsi><valsi>jbobliku</valsi><valsi>]</valsi></gismu>"#;
        let bracket_cell = entry_cell(split_brackets);
        assert_eq!(
            bracket_cell.word_parts().as_deref(),
            Some(
                [
                    word_part("[", None),
                    word_part("jbobliku", None),
                    word_part("]", None),
                ]
                .as_slice()
            ),
            "{bracket_cell:?}"
        );
        assert!(entry_opted_out(split_brackets));
    }

    /// A marked descendant in a single-word cell unwraps one bracket pair.
    ///
    /// The paragraph arm and a rule-12 part keep the raw spelling. Brackets
    /// in those spellings stay unlinked.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_marked_descendant_unwraps_one_bracket_pair() {
        for cell_xml in [
            r#"<gismu><phrase valid="maybe">[jbobliku]</phrase></gismu>"#,
            r#"<gismu><valsi valid="maybe">[jbobliku]</valsi></gismu>"#,
        ] {
            let cell = entry_cell(cell_xml);
            assert!(cell.word_parts().is_none(), "{cell_xml} got {cell:?}");
            assert_eq!(
                cell.word_cell().and_then(|word_cell| word_cell.bracket()),
                Some(("jbobliku", None)),
                "{cell_xml} got {cell:?}"
            );
            assert!(
                is_marked_bracket(cell.inlines(), "jbobliku"),
                "{cell_xml} got {cell:?}"
            );
            assert!(!entry_opted_out(cell_xml), "{cell_xml}");
        }

        let paragraph = r#"<para><valsi valid="maybe">[jbobliku]</valsi></para>"#;
        let outside = probe_inlines(paragraph);
        assert!(
            is_unlinked_lojban_word(&outside, "[jbobliku]"),
            "a paragraph keeps the brackets, got {outside:?}"
        );

        let part = r#"<gismu><valsi valid="maybe">[jbobliku]</valsi><valsi>coi</valsi></gismu>"#;
        let part_cell = entry_cell(part);
        assert_eq!(
            part_cell.word_parts().as_deref(),
            Some([word_part("[jbobliku]", None), word_part("coi", Some("coi")),].as_slice()),
            "{part_cell:?}"
        );
        assert!(
            matches!(
                part_cell.inlines().first(),
                Some(CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::MarkedValsi,
                    inlines,
                    ..
                }) if matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "[jbobliku]")
            ),
            "{part_cell:?}"
        );
        assert!(!entry_opted_out(part), "{part}");
    }

    /// A rule-12 cell reads `glossary="false"` on a skipped hidden child.
    ///
    /// An index term, an anchor, and display-none text are skipped. The mark
    /// on that child leaves every part unlinked. A visible nested glossary
    /// does not opt out its sibling.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_rule_12_cell_obeys_glossary_false_on_a_hidden_child() {
        let hidden = [
            r#"<cmavo><phrase role="display-none" glossary="false">x</phrase><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><indexterm glossary="false"><primary>x</primary></indexterm><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><indexterm><primary glossary="false">x</primary></indexterm><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><anchor glossary="false" xml:id="hidden-glossary"/><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
        ];
        for cell_xml in hidden {
            let cell = entry_cell(cell_xml);
            assert_eq!(
                cell.word_parts().as_deref(),
                Some([word_part("roi", None), word_part("nai", None)].as_slice()),
                "{cell_xml} got {cell:?}"
            );
            assert!(entry_opted_out(cell_xml), "{cell_xml}");
        }
    }

    /// A rule-12 cell reads `valid` on a skipped hidden child.
    ///
    /// An index term, an anchor, and display-none text are skipped. The fold
    /// judges the joined cell spelling. `valid` of `false` or `maybe` leaves
    /// every part unlinked when that spelling is not one bare lujvo. A hidden
    /// bare lujvo keeps the links when the cell spelling is one bare lujvo.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_rule_12_cell_obeys_valid_on_a_hidden_child() {
        for valid in ["false", "maybe"] {
            let hidden = [
                format!(
                    "<cmavo><phrase role=\"display-none\" valid=\"{valid}\">x</phrase><valsi>roi</valsi><valsi>nai</valsi></cmavo>"
                ),
                format!(
                    "<cmavo><indexterm valid=\"{valid}\"><primary>x</primary></indexterm><valsi>roi</valsi><valsi>nai</valsi></cmavo>"
                ),
                format!(
                    "<cmavo><indexterm><primary valid=\"{valid}\">x</primary></indexterm><valsi>roi</valsi><valsi>nai</valsi></cmavo>"
                ),
                format!(
                    "<cmavo><anchor valid=\"{valid}\" xml:id=\"hidden-valid\"/><valsi>roi</valsi><valsi>nai</valsi></cmavo>"
                ),
            ];
            for cell_xml in hidden {
                let cell = entry_cell(&cell_xml);
                assert_eq!(
                    cell.word_parts().as_deref(),
                    Some([word_part("roi", None), word_part("nai", None)].as_slice()),
                    "{cell_xml} got {cell:?}"
                );
                assert!(entry_opted_out(&cell_xml), "{cell_xml}");
            }

            let hidden_lujvo = format!(
                "<cmavo><phrase role=\"display-none\" valid=\"{valid}\">jbobliku</phrase><valsi>roi</valsi><valsi>nai</valsi></cmavo>"
            );
            let cell = entry_cell(&hidden_lujvo);
            assert_eq!(
                cell.word_parts().as_deref(),
                Some([word_part("roi", None), word_part("nai", None)].as_slice()),
                "{hidden_lujvo} got {cell:?}"
            );
            assert!(entry_opted_out(&hidden_lujvo), "{hidden_lujvo}");

            let linked = format!(
                "<gismu><phrase role=\"display-none\" valid=\"{valid}\">jbobliku</phrase><valsi>lojbau</valsi><valsi>girzu</valsi></gismu>"
            );
            let cell = entry_cell(&linked);
            assert_eq!(
                cell.word_parts().as_deref(),
                Some(
                    [
                        word_part("lojbau", Some("lojbau")),
                        word_part("girzu", Some("girzu")),
                    ]
                    .as_slice()
                ),
                "{linked} got {cell:?}"
            );
            assert!(!entry_opted_out(&linked), "{linked}");
        }
    }

    /// Carbon's round 17 inputs for hidden marks, lujvo misses, and brackets.
    ///
    /// A hidden lujvo mark uses the cell spelling. A comma lujvo miss stays
    /// one marked span. A cell lujvo mark uses that same miss for each part.
    /// One marked span of a bracketed word is not a bracket cell.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn carbon_round_17_cell_inputs() {
        let opted_out_parts = [
            r#"<cmavo><phrase role="display-none" valid="false">jbobliku</phrase><valsi>coi</valsi><valsi/></cmavo>"#,
            r#"<cmavo><phrase role="display-none" valid="false">jbobliku</phrase><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><phrase role="display-none" valid="maybe">jbobliku</phrase><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><indexterm valid="false"><primary>jbobliku</primary></indexterm><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<cmavo><phrase role="display-none" valid="false">[jbobliku]</phrase><valsi>roi</valsi><valsi>nai</valsi></cmavo>"#,
            r#"<gismu><phrase role="display-none" valid="maybe">[jbobliku]</phrase><valsi>lojbau</valsi><valsi>girzu</valsi></gismu>"#,
        ];
        for cell_xml in opted_out_parts {
            assert!(entry_opted_out(cell_xml), "{cell_xml}");
            let cell = entry_cell(cell_xml);
            let parts = cell.word_parts().expect(cell_xml);
            assert!(
                parts.iter().all(|part| part.target.is_none()),
                "{cell_xml} got {cell:?}"
            );
        }

        let single_words = [
            (
                r#"<cmavo><phrase role="display-none" valid="false">jbobliku</phrase>coi</cmavo>"#,
                "coi",
            ),
            (
                r#"<cmavo><phrase role="display-none" valid="false">jbobliku</phrase>roinai</cmavo>"#,
                "roinai",
            ),
        ];
        for (cell_xml, shown) in single_words {
            assert!(entry_opted_out(cell_xml), "{cell_xml}");
            let cell = entry_cell(cell_xml);
            assert!(
                is_unlinked_lojban_word(cell.inlines(), shown),
                "{cell_xml} got {cell:?}"
            );
        }

        let linked = r#"<gismu><phrase role="display-none" valid="maybe">jbobliku</phrase><valsi>lojbau</valsi><valsi>girzu</valsi></gismu>"#;
        let linked_cell = entry_cell(linked);
        assert_eq!(
            linked_cell.word_parts().as_deref(),
            Some(
                [
                    word_part("lojbau", Some("lojbau")),
                    word_part("girzu", Some("girzu")),
                ]
                .as_slice()
            ),
            "{linked_cell:?}"
        );
        assert!(!entry_opted_out(linked));

        let comma_xml = r#"<gismu valid="maybe">jbobli,ku</gismu>"#;
        let comma = entry_cell(comma_xml);
        assert!(
            is_unlinked_lojban_word(comma.inlines(), "jbobli,ku"),
            "{comma:?}"
        );
        assert!(!entry_opted_out(comma_xml));
        assert!(comma.word_cell().is_none(), "{comma:?}");
        let site = embedded_cll_site().expect("embedded CLL site");
        let (blocks, _) = probe_blocks(&format!(
            "<cmavo-list><cmavo-entry>{comma_xml}</cmavo-entry></cmavo-list>"
        ));
        let comma_tags = super::super::block_tagged_words(&site, &blocks[0]);
        assert!(comma_tags.contains("jbobliku"), "{comma_tags:?}");

        let part_mark =
            entry_cell(r#"<gismu><valsi/><valsi valid="maybe">jbobliku</valsi></gismu>"#);
        assert!(
            is_unlinked_lojban_word(part_mark.inlines(), "jbobliku"),
            "{part_mark:?}"
        );
        let bare = entry_cell(r#"<gismu valid="maybe">jbobliku</gismu>"#);
        assert!(
            is_unlinked_lojban_word(bare.inlines(), "jbobliku"),
            "{bare:?}"
        );
        let cell_mark =
            entry_cell(r#"<gismu valid="maybe"><valsi/><valsi>jbobliku</valsi></gismu>"#);
        assert!(
            is_unlinked_lojban_word(cell_mark.inlines(), "jbobliku"),
            "{cell_mark:?}"
        );
        assert!(!entry_opted_out(
            r#"<gismu valid="maybe"><valsi/><valsi>jbobliku</valsi></gismu>"#
        ));

        let split =
            entry_cell(r#"<gismu valid="maybe"><valsi>jbobli</valsi><valsi>bliku</valsi></gismu>"#);
        assert!(
            matches!(
                split.inlines().first(),
                Some(CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::MarkedValsi,
                    inlines,
                    ..
                }) if matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "jbobli")
            ),
            "{split:?}"
        );
        assert!(
            matches!(
                split.inlines().get(1),
                Some(CllInline::Link {
                    target,
                    kind: CllLinkKind::Dictionary,
                    inlines,
                }) if target == "bliku"
                    && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "bliku")
            ),
            "{split:?}"
        );

        let noise = entry_cell(r#"<gismu valid="false">zo,is.</gismu>"#);
        assert!(
            matches!(noise.inlines(), [CllInline::Text(text)] if text == "zo,is."),
            "{noise:?}"
        );
        assert!(entry_opted_out(r#"<gismu valid="false">zo,is.</gismu>"#));

        let paragraph = probe_inlines(r#"<para><valsi valid="maybe">jbobli,ku</valsi></para>"#);
        assert!(
            matches!(
                paragraph.as_slice(),
                [CllInline::Link {
                    target,
                    kind: CllLinkKind::Dictionary,
                    inlines,
                }] if target == "jbobliku"
                    && matches!(inlines.as_slice(), [CllInline::Text(text)] if text == "jbobli,ku")
            ),
            "{paragraph:?}"
        );

        let bracket_span = marked_valsi_span("[jundi]");
        let bracket_inlines = [bracket_span];
        assert!(crate::cmavo_table::cmavo_word_cell(&bracket_inlines).is_none());
        let token_span = marked_valsi_span("jundi");
        let token_inlines = [token_span];
        let token = crate::cmavo_table::cmavo_word_cell(&token_inlines).expect("jundi");
        assert_eq!(token.unlinked_token(), Some("jundi"));
    }

    /// An unlinked marked word stays in the word search.
    ///
    /// The tags match a dictionary link for the same text. A `jbophrase`
    /// span does not add those tags. An unmarked dictionary miss in a cell
    /// does not add them either. A marked lujvo miss does. Section 4.7 still
    /// matches `slinku'i`.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unlinked_marked_word_stays_searchable() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let tags = |xml: &str| {
            let (blocks, _) = probe_blocks(xml);
            super::super::block_tagged_words(&site, &blocks[0])
        };
        assert!(tags(r#"<para><valsi valid="false">slinku'i</valsi></para>"#).contains("slinku'i"));
        assert!(!tags(r#"<para><jbophrase>slinku'i</jbophrase></para>"#).contains("slinku'i"));
        assert!(tags(
            r#"<cmavo-list><cmavo-entry><gismu glossary="false">klama</gismu></cmavo-entry></cmavo-list>"#
        )
        .contains("klama"));
        assert!(
            !tags(r#"<cmavo-list><cmavo-entry><gismu>jbobliku</gismu></cmavo-entry></cmavo-list>"#)
                .contains("jbobliku")
        );
        assert!(tags(
            r#"<cmavo-list><cmavo-entry><gismu valid="maybe">jbobliku</gismu></cmavo-entry></cmavo-list>"#
        )
        .contains("jbobliku"));
        let bracket_cell = entry_cell(r#"<gismu glossary="false">[jbobliku]</gismu>"#);
        assert!(is_marked_bracket(bracket_cell.inlines(), "jbobliku"));
        assert!(tags(
            r#"<cmavo-list><cmavo-entry><gismu glossary="false">[jbobliku]</gismu></cmavo-entry></cmavo-list>"#
        )
        .contains("jbobliku"));
        let miss_xml = r#"<cmavo-list><cmavo-entry><cmavo><valsi>jbobliku</valsi><valsi>coi</valsi></cmavo></cmavo-entry></cmavo-list>"#;
        let miss_tags = tags(miss_xml);
        assert!(miss_tags.contains("jbobliku"), "{miss_tags:?}");
        assert!(miss_tags.contains("coi"), "{miss_tags:?}");
        let miss_cell = entry_cell(r#"<cmavo><valsi>jbobliku</valsi><valsi>coi</valsi></cmavo>"#);
        assert!(
            matches!(
                miss_cell.inlines().first(),
                Some(CllInline::LanguageSpan {
                    kind: CllLanguageSpanKind::JboPhrase,
                    ..
                })
            ),
            "{miss_cell:?}"
        );
        let part_tags = tags(
            r#"<cmavo-list><cmavo-entry><cmavo><valsi valid="false">slinku'i</valsi><valsi>coi</valsi></cmavo></cmavo-entry></cmavo-list>"#,
        );
        assert!(part_tags.contains("slinku'i"), "{part_tags:?}");
        assert!(part_tags.contains("coi"), "{part_tags:?}");

        for xml in [
            r#"<para><valsi valid="false">zo,is.</valsi></para>"#,
            r#"<para><valsi>zo,is.</valsi></para>"#,
        ] {
            let words = tags(xml);
            assert!(words.contains("zo,is."));
            assert!(words.contains("zois"));
            assert!(!words.contains("zo"));
            assert!(!words.contains("is"));
        }

        assert!(
            site.search_chunks.iter().any(|chunk| {
                chunk.section_number.as_deref() == Some("4.7")
                    && chunk.tagged_words.contains("slinku'i")
            }),
            "slinku'i stays in section 4.7"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_search_keeps_terms_and_table_rows_separate() {
        let site = embedded_cll_site().unwrap();
        let tags = |xml: &str| {
            let (blocks, _) = probe_blocks(xml);
            super::super::block_tagged_words(site, &blocks[0])
        };
        let (invalid, _) = probe_blocks(r#"<para><valsi valid="false">slinku'i</valsi></para>"#);
        assert!(super::super::block_tagged_words(site, &invalid[0]).contains("slinku'i"));
        assert!(tags("<para><valsi>naa</valsi></para>").contains("naa"));
        let rafsi = tags("<para><rafsi>-bau</rafsi></para>");
        assert!(rafsi.contains("bau") && rafsi.contains("-bau"));
        let entry = site
            .sections_by_id
            .values()
            .flat_map(|section| &section.blocks)
            .find_map(|block| {
                let CllBlock::Ebnf { entries, .. } = block else {
                    return None;
                };
                entries
                    .iter()
                    .find(|entry| entry.rule_name == "bridi-tail-1")
            })
            .unwrap();
        let rule = super::super::block_tagged_words(
            site,
            &CllBlock::Ebnf {
                id: None,
                entries: vec![entry.clone()],
            },
        );
        assert!(rule.contains("bridi-tail-1"));
        assert!(!rule.contains("tail"));
        let adjacent = tags(
            "<cmavo-list><cmavo-entry><cmavo><valsi>roi</valsi><valsi>nai</valsi></cmavo></cmavo-entry></cmavo-list>",
        );
        assert!(adjacent.contains("roi nai"));
        let miss =
            tags("<cmavo-list><cmavo-entry><cmavo>roinai</cmavo></cmavo-entry></cmavo-list>");
        assert_eq!(miss, Default::default());
    }

    /// Every `valsi` element adds its word to the section search.
    ///
    /// The word can render as a link, as a Lojban span, or as text inside a
    /// cell. The two `ki` cells in section 10.27 stay one text node each.
    /// The section chunk still contains `ki`.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_valsi_element_inside_cell_text_stays_searchable() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let tags = |xml: &str| {
            let (blocks, _) = probe_blocks(xml);
            super::super::block_tagged_words(&site, &blocks[0])
        };
        let list =
            |cell: &str| format!("<cmavo-list><cmavo-entry>{cell}</cmavo-entry></cmavo-list>");

        let tense = entry_cell("<cmavo>tense+ <valsi>ki</valsi></cmavo>");
        assert!(matches!(tense.inlines(), [CllInline::Text(text)] if text == "tense+ ki"));
        assert_eq!(tense.valsi_words(), ["ki".to_owned()].as_slice());
        assert!(tags(&list("<cmavo>tense+ <valsi>ki</valsi></cmavo>")).contains("ki"));

        let alone = entry_cell("<cmavo><valsi>ki</valsi> alone</cmavo>");
        assert!(matches!(alone.inlines(), [CllInline::Text(text)] if text == "ki alone"));
        assert_eq!(alone.valsi_words(), ["ki".to_owned()].as_slice());
        assert!(tags(&list("<cmavo><valsi>ki</valsi> alone</cmavo>")).contains("ki"));

        assert!(site.search_chunks.iter().any(|chunk| {
            chunk.kind == CllSearchChunkKind::Section
                && chunk.section_number.as_deref() == Some("10.27")
                && chunk.tagged_words.contains("ki")
        }));
    }

    /// Every link target in `inlines`, at any depth.
    #[requires(true)]
    #[ensures(true)]
    fn link_targets(inlines: &[CllInline]) -> Vec<String> {
        let mut targets = Vec::new();
        for inline in inlines {
            match inline {
                CllInline::Link {
                    target, inlines, ..
                } => {
                    targets.push(target.clone());
                    targets.extend(link_targets(inlines));
                }
                CllInline::Emphasis { inlines, .. }
                | CllInline::Quote { inlines, .. }
                | CllInline::LanguageSpan { inlines, .. }
                | CllInline::CiteTitle { inlines }
                | CllInline::Subscript { inlines }
                | CllInline::Superscript { inlines }
                | CllInline::Elidable { inlines, .. } => targets.extend(link_targets(inlines)),
                CllInline::Text(_)
                | CllInline::Code(_)
                | CllInline::InlineMath { .. }
                | CllInline::Anchor { .. }
                | CllInline::Place { .. } => {}
            }
        }
        targets
    }

    /// #1403: the comment of a lojbanization line is not part of its body.
    /// Example 4.46 printed `| jbo | spageti (Lojbanize) | (Lojbanize) |`.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lojbanization_comment_prints_once_and_is_not_lojban() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let example = site
            .examples_by_id
            .values()
            .find(|example| example.reference.example_number.as_deref() == Some("4.46"))
            .expect("Example 4.46");
        let Some(CllBlock::Lojbanization { lines, .. }) = example
            .blocks
            .iter()
            .find(|block| matches!(block, CllBlock::Lojbanization { .. }))
        else {
            panic!(
                "Example 4.46 has a lojbanization block: {:?}",
                example.blocks
            );
        };
        let line = lines
            .iter()
            .find(|line| line.kind == CllLojbanizationLineKind::Jbo)
            .expect("a jbo line");
        assert_eq!(flat_text(&line.body), "spageti");
        assert_eq!(link_targets(&line.body), ["spageti".to_owned()]);
        let comment = line.comment.as_ref().expect("the line has a comment");
        assert_eq!(flat_text(&comment.inlines), "(Lojbanize)");
        assert!(link_targets(&comment.inlines).is_empty());
        // The edition marks this comment as English.
        assert_eq!(
            comment.language.as_ref().map(CllLanguage::as_str),
            Some("en")
        );

        let github = crate::render_example(
            site,
            example,
            CllRenderTarget::Markdown(CllMarkdownDialect::GitHub),
            crate::LojbanOrthography::Latin,
        );
        assert!(
            github.contains("| jbo | spageti | (Lojbanize) |"),
            "{github}"
        );
        let discord = crate::render_example(
            site,
            example,
            CllRenderTarget::Markdown(CllMarkdownDialect::Discord),
            crate::LojbanOrthography::Latin,
        );
        // Discord escapes the parentheses.
        assert!(discord.contains("spageti — \\(Lojbanize\\)\n"), "{discord}");
        for target in [
            CllRenderTarget::Html(CllLinkRenderMode::Web),
            CllRenderTarget::Html(CllLinkRenderMode::Plain),
        ] {
            let html =
                crate::render_example(site, example, target, crate::LojbanOrthography::Latin);
            assert_eq!(html.matches("Lojbanize").count(), 1, "{html}");
        }
        assert_eq!(github.matches("Lojbanize").count(), 1, "{github}");
        assert_eq!(discord.matches("Lojbanize").count(), 1, "{discord}");

        // The Lojban text of the example leaves the comments out, and its
        // plain text shows each line as the book prints it.
        assert!(!example.lojban.contains("Lojbanize"), "{}", example.lojban);
        // The Parse link holds only the Lojban lines.
        assert_eq!(
            example.parse_href.as_deref(),
            Some("../gentufa?text=spageti%20cid%2Cjr%2Cspageti%20djar%2Cspageti")
        );
        assert!(example.lojban.lines().any(|line| line == "spageti"));
        assert!(
            example
                .plain_text
                .lines()
                .any(|line| line == "spageti (Lojbanize)")
        );
        assert!(
            example
                .lines
                .iter()
                .filter(|line| line.kind.is_lojban())
                .all(|line| !line.text.contains('('))
        );
    }

    /// The comment keeps its `xml:lang`, every output prints it once, and the
    /// web HTML marks its language.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lojbanization_comment_keeps_its_language() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (blocks, _) = probe_blocks(concat!(
            "<lojbanization><natlang>spaghetti <comment>(from Italian)</comment></natlang>",
            "<jbo>spageti <comment xml:lang=\"en\">(Lojbanize)</comment></jbo></lojbanization>",
        ));
        let [block @ CllBlock::Lojbanization { lines, .. }] = blocks.as_slice() else {
            panic!("one lojbanization block: {blocks:?}");
        };
        let [natlang, jbo] = lines.as_slice() else {
            panic!("two lines: {lines:?}");
        };
        // The trailing space of a natural-language body is the inline parser's
        // own edge handling, which this test does not cover.
        assert_eq!(trim_xml_space_end(&flat_text(&natlang.body)), "spaghetti");
        let natlang_comment = natlang.comment.as_ref().expect("natlang comment");
        assert_eq!(flat_text(&natlang_comment.inlines), "(from Italian)");
        assert_eq!(natlang_comment.language, None);
        assert_eq!(flat_text(&jbo.body), "spageti");
        assert_eq!(link_targets(&jbo.body), ["spageti".to_owned()]);
        let jbo_comment = jbo.comment.as_ref().expect("jbo comment");
        assert_eq!(flat_text(&jbo_comment.inlines), "(Lojbanize)");
        assert_eq!(
            jbo_comment.language.as_ref().map(CllLanguage::as_str),
            Some("en")
        );
        assert!(link_targets(&jbo_comment.inlines).is_empty());

        let html = render::render_block_html(site, block, CllLinkRenderMode::Web);
        assert!(html.contains("<td lang=\"en\">(Lojbanize)</td>"), "{html}");
        assert!(html.contains("<td>(from Italian)</td>"), "{html}");
        let github = markdown_of(site, block, CllMarkdownDialect::GitHub);
        let discord = markdown_of(site, block, CllMarkdownDialect::Discord);
        for rendered in [&html, &github, &discord] {
            assert_eq!(rendered.matches("Lojbanize").count(), 1, "{rendered}");
            assert_eq!(rendered.matches("from Italian").count(), 1, "{rendered}");
        }
    }

    /// A lujvo-making line follows the same rule as a lojbanization line,
    /// and a Lojban line keeps a typed inline for each child element.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_making_comment_is_its_own_field() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (blocks, _) = probe_blocks(concat!(
            "<lujvo-making><jbo>cmalu <foreignphrase xml:lang=\"en\">small</foreignphrase> ",
            "<comment xml:lang=\"en\">(note)</comment></jbo>",
            "<natlang>small thing</natlang></lujvo-making>",
        ));
        let [block @ CllBlock::LujvoMaking { parts, .. }] = blocks.as_slice() else {
            panic!("one lujvo-making block: {blocks:?}");
        };
        let jbo = &parts[0];
        assert_eq!(jbo.kind, CllLujvoPartKind::Jbo);
        assert_eq!(link_targets(&jbo.body), ["cmalu".to_owned()]);
        assert!(
            jbo.body
                .iter()
                .any(|inline| matches!(inline, CllInline::LanguageSpan { .. })),
            "{:?}",
            jbo.body
        );
        assert!(!flat_text(&jbo.body).contains("note"));
        let comment = jbo.comment.as_ref().expect("comment");
        assert_eq!(flat_text(&comment.inlines), "(note)");
        assert_eq!(
            comment.language.as_ref().map(CllLanguage::as_str),
            Some("en")
        );
        assert_eq!(parts[1].comment, None);

        let html = render::render_block_html(site, block, CllLinkRenderMode::Web);
        assert!(
            html.contains("<span class=\"cll-lujvo-part-comment\" lang=\"en\">(note)</span>"),
            "{html}"
        );
        // Discord escapes the parentheses.
        for (dialect, expected) in [
            (CllMarkdownDialect::GitHub, " — (note)\n"),
            (CllMarkdownDialect::Discord, " — \\(note\\)\n"),
        ] {
            let markdown = markdown_of(site, block, dialect);
            assert!(markdown.contains(expected), "{markdown}");
            assert_eq!(markdown.matches("note").count(), 1, "{markdown}");
        }
    }

    /// The other readers of a Lojban line never link a comment as Lojban:
    /// a one-cell row, an aligned row and an itemized row.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interlinear_lojban_rows_do_not_link_a_comment() {
        let (plain, _) = probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi klama <comment>(note)</comment></jbo>",
            "<natlang>I go.</natlang></interlinear-gloss>",
        ));
        let [
            CllBlock::InterlinearGloss {
                aligned: false,
                lines,
                ..
            },
        ] = plain.as_slice()
        else {
            panic!("one plain interlinear block: {plain:?}");
        };
        let rows = interlinear_rows(lines);
        assert_eq!(flat_text(&rows[0].cells[0]), "mi klama (note)");
        assert_eq!(
            link_targets(&rows[0].cells[0]),
            ["mi".to_owned(), "klama".to_owned()]
        );

        let (typed, _) = probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi cusku <foreignphrase xml:lang=\"en\">hello</foreignphrase></jbo>",
            "<natlang>I say hello.</natlang></interlinear-gloss>",
        ));
        let [
            CllBlock::InterlinearGloss {
                aligned: false,
                lines,
                ..
            },
        ] = typed.as_slice()
        else {
            panic!("one plain interlinear block: {typed:?}");
        };
        let rows = interlinear_rows(lines);
        assert_eq!(
            link_targets(&rows[0].cells[0]),
            ["mi".to_owned(), "cusku".to_owned()]
        );
        assert!(
            rows[0].cells[0]
                .iter()
                .any(|inline| matches!(inline, CllInline::LanguageSpan { .. })),
            "{:?}",
            rows[0].cells[0]
        );

        let (aligned, _) = probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi klama <comment>(note)</comment></jbo>",
            "<gloss>I go <comment>(gloss note)</comment></gloss></interlinear-gloss>",
        ));
        let [
            CllBlock::InterlinearGloss {
                aligned: true,
                lines,
                ..
            },
        ] = aligned.as_slice()
        else {
            panic!("one aligned interlinear block: {aligned:?}");
        };
        let rows = interlinear_rows(lines);
        assert_eq!(flat_text(&rows[0].cells[2]), "(note)");
        assert!(link_targets(&rows[0].cells[2]).is_empty());

        let (itemized, _) = probe_blocks(concat!(
            "<interlinear-gloss-itemized><jbo><sumti>mi</sumti><selbri>klama</selbri>",
            "<comment>(note)</comment></jbo><gloss><sumti>I</sumti><selbri>go</selbri>",
            "<comment>(gloss note)</comment></gloss></interlinear-gloss-itemized>",
        ));
        let [
            CllBlock::InterlinearGloss {
                itemized: true,
                lines,
                ..
            },
        ] = itemized.as_slice()
        else {
            panic!("one itemized interlinear block: {itemized:?}");
        };
        let rows = interlinear_rows(lines);
        assert_eq!(flat_text(&rows[0].cells[2]), "(note)");
        assert!(link_targets(&rows[0].cells[2]).is_empty());
    }

    /// The plain lines of an example keep the comment apart from the text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn example_lines_keep_the_comment_apart() {
        let (_, examples) = probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/><lojbanization>",
            "<natlang>spaghetti <comment>(from Italian)</comment></natlang>",
            "<jbo>spageti <comment>(Lojbanize)</comment></jbo>",
            "</lojbanization></example>",
        ));
        let [example] = examples.as_slice() else {
            panic!("one example: {examples:?}");
        };
        let [natlang, jbo] = example.lines.as_slice() else {
            panic!("two lines: {:?}", example.lines);
        };
        assert_eq!(jbo.kind, CllExampleLineKind::Jbo);
        assert_eq!(jbo.text, "spageti");
        assert_eq!(jbo.comment.as_deref(), Some("(Lojbanize)"));
        assert_eq!(jbo.display_text(), "spageti (Lojbanize)");
        assert_eq!(natlang.text, "spaghetti");
        assert_eq!(natlang.comment.as_deref(), Some("(from Italian)"));
        assert_eq!(example.lojban, "spageti");
        assert_eq!(
            example.parse_href.as_deref(),
            Some("../gentufa?text=spageti")
        );
        assert_eq!(
            example.translation_en.as_deref(),
            Some("spaghetti (from Italian)")
        );
        assert_eq!(
            example.plain_text,
            "spaghetti (from Italian)\nspageti (Lojbanize)"
        );
    }

    /// The flat text of each cell of each row of an interlinear block.
    #[requires(true)]
    #[ensures(true)]
    fn interlinear_row_texts(block: &CllBlock) -> Vec<(CllInterlinearRowKind, Vec<String>)> {
        let CllBlock::InterlinearGloss { lines, .. } = block else {
            panic!("an interlinear gloss block: {block:?}");
        };
        interlinear_rows(lines)
            .into_iter()
            .map(|row| {
                (
                    row.kind,
                    row.cells.iter().map(|cell| flat_text(cell)).collect(),
                )
            })
            .collect()
    }

    /// The screen reflow joins a gloss that starts with `…` to the gloss
    /// before it (rule 2), and a line inside a gloss that starts with `…` to
    /// the line before it (rule 1), as `scripts/interlinear_reflow.rb` does.
    /// The shape is example c6e10d9 (06.xml:1579).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn continuation_glosses_join_the_rows_that_they_continue() {
        let (blocks, examples) = checked_probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/>",
            "<interlinear-gloss><jbo>mi ce do girzu</jbo>",
            "<gloss>I in-a-set-with you are-a-set.</gloss></interlinear-gloss>",
            "<interlinear-gloss><jbo>… .i lu'o ri gunma</jbo>",
            "<gloss>… - The-group-of it is-a-group.</gloss>",
            "<jbo>… .i vu'i ri porsi</jbo>",
            "<gloss>… - The-sequence-of it is-a-sequence</gloss>",
            "<natlang>The set is a set.</natlang></interlinear-gloss>",
            "</example>",
        ))
        .expect("the probe passes the markup checks");
        assert!(matches!(blocks.as_slice(), [CllBlock::Example { .. }]));
        let [example] = examples.as_slice() else {
            panic!("one example: {examples:?}");
        };
        let [block] = example.blocks.as_slice() else {
            panic!("the two glosses form one block: {:?}", example.blocks);
        };
        assert_eq!(
            interlinear_row_texts(block),
            vec![
                (
                    CllInterlinearRowKind::Jbo,
                    [
                        "mi", "ce", "do", "girzu", ".i", "lu'o", "ri", "gunma", ".i", "vu'i", "ri",
                        "porsi"
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                ),
                (
                    CllInterlinearRowKind::Gloss,
                    [
                        "I",
                        "in-a-set-with",
                        "you",
                        "are-a-set.",
                        "",
                        "The-group-of",
                        "it",
                        "is-a-group.",
                        "",
                        "The-sequence-of",
                        "it",
                        "is-a-sequence",
                    ]
                    .map(str::to_owned)
                    .to_vec(),
                ),
            ]
        );
        let CllBlock::InterlinearGloss { lines, .. } = block else {
            unreachable!("checked above");
        };
        assert!(matches!(
            lines.last(),
            Some(CllInterlinearLine::Note { note }) if note.kind == CllInterlinearNoteKind::Natlang
        ));
        let site = embedded_cll_site().expect("embedded CLL should load");
        let github = markdown_of(site, block, CllMarkdownDialect::GitHub);
        assert_eq!(
            github
                .lines()
                .filter(|line| line.starts_with("| --- "))
                .count(),
            1,
            "one table: {github}"
        );
        let discord = markdown_of(site, block, CllMarkdownDialect::Discord);
        assert!(
            discord.contains("- **jbo**: mi ce do girzu .i lu'o ri gunma .i vu'i ri porsi\n"),
            "{discord}"
        );
    }

    /// A line inside one gloss that starts with `…` joins the line before
    /// it (example c10e3d5, 10.xml:474), and the "…" leaves no cell.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn continuation_lines_join_inside_one_gloss() {
        let (blocks, _) = checked_probe_blocks(concat!(
            "<interlinear-gloss><jbo>lo nanmu ca'u</jbo>",
            "<gloss>The man [front]</gloss>",
            "<jbo>… ne'i batci</jbo>",
            "<gloss>… [within] bites</gloss>",
            "<natlang>The man bites.</natlang></interlinear-gloss>",
        ))
        .expect("the probe passes the markup checks");
        let [block] = blocks.as_slice() else {
            panic!("one block: {blocks:?}");
        };
        assert_eq!(
            interlinear_row_texts(block),
            vec![
                (
                    CllInterlinearRowKind::Jbo,
                    ["lo", "nanmu", "ca'u", "ne'i", "batci"]
                        .map(str::to_owned)
                        .to_vec(),
                ),
                (
                    CllInterlinearRowKind::Gloss,
                    ["The", "man", "[front]", "[within]", "bites"]
                        .map(str::to_owned)
                        .to_vec(),
                ),
            ]
        );
    }

    /// A `…` with nothing to join only loses its mark (rule 3): the first
    /// gloss of an example, or a gloss after an element that is not a gloss.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn continuation_marks_with_nothing_to_join_are_dropped() {
        let (_, examples) = checked_probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/>",
            "<interlinear-gloss><jbo>… ga la .paris.</jbo>",
            "<gloss>… either that-named Paris</gloss></interlinear-gloss>",
            "<para>text</para>",
            "<interlinear-gloss><jbo>… gi la .rom.</jbo>",
            "<gloss>… or that-named Rome</gloss></interlinear-gloss>",
            "</example>",
        ))
        .expect("the probe passes the markup checks");
        let [example] = examples.as_slice() else {
            panic!("one example: {examples:?}");
        };
        let [first, CllBlock::Paragraph { .. }, second] = example.blocks.as_slice() else {
            panic!("the glosses stay apart: {:?}", example.blocks);
        };
        assert_eq!(
            interlinear_row_texts(first)[0].1,
            ["ga", "la", ".paris."].map(str::to_owned).to_vec()
        );
        assert_eq!(
            interlinear_row_texts(second)[0].1,
            ["gi", "la", ".rom."].map(str::to_owned).to_vec()
        );
        // The example's Lojban text drops the marks too.
        assert_eq!(example.lojban, "ga la .paris.\ngi la .rom.");
    }

    /// A formula in an example line reads as its linear text, in the place
    /// where the line writes it. The text around the formula keeps its own
    /// spaces, so the period after it stays next to it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn example_lines_read_a_formula_as_its_linear_text() {
        let (_, examples) = checked_probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/>",
            "<interlinear-gloss><jbo>li re su'i re du li vo</jbo>",
            "<gloss>the-number two plus two equals the-number four</gloss>",
            "<natlang>So <mmlinlinemath><mrow><mn>2</mn><mtext>&#xA0;rats</mtext>",
            "<mo>+</mo><msub><mi>x</mi><mn>1</mn></msub><mo>&#x2062;</mo><mi>y</mi>",
            "</mrow></mmlinlinemath>.</natlang></interlinear-gloss>",
            "</example>",
        ))
        .expect("the probe passes the markup checks");
        let [example] = examples.as_slice() else {
            panic!("one example: {examples:?}");
        };
        assert_eq!(
            example.translation_en.as_deref(),
            Some("So 2\u{a0}rats+x₁y.")
        );
        // The plain text writes U+00A0 as an ordinary space.
        assert!(
            example.plain_text.ends_with("So 2 rats+x₁y."),
            "{:?}",
            example.plain_text
        );
    }

    /// A quotation reads with the marks that the book shows: “…” outside
    /// any quotation, ‘…’ inside one, and so on alternately. The example
    /// lines read the XML, so this checks that reader: the translation, the
    /// gloss and the plain text of the example.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn example_lines_keep_the_marks_of_a_quotation() {
        let (_, examples) = checked_probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/>",
            "<interlinear-gloss><jbo>zo cmalu glicyvla</jbo>",
            "<gloss>the-word <quote>small <quote>tiny <quote>wee</quote></quote></quote> ",
            "is-English-word</gloss>",
            "<natlang><quote> Small </quote> is an English word.</natlang>",
            "</interlinear-gloss></example>",
        ))
        .expect("the probe passes the markup checks");
        let [example] = examples.as_slice() else {
            panic!("one example: {examples:?}");
        };
        let gloss = "the-word \u{201c}small \u{2018}tiny \u{201c}wee\u{201d}\u{2019}\u{201d} is-English-word";
        let translation = "\u{201c}Small\u{201d} is an English word.";
        assert_eq!(example.gloss_en.as_deref(), Some(gloss));
        assert_eq!(example.translation_en.as_deref(), Some(translation));
        assert_eq!(
            example.plain_text,
            format!("zo cmalu glicyvla\n{gloss}\n{translation}")
        );
    }

    /// The XML reader writes the marks of a quotation only around visible
    /// text, as the import writes a quotation inline only when it has
    /// some. The hash behind a synthetic block id reads the text without
    /// the marks.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_xml_reader_marks_only_a_quotation_with_text() {
        let text_of = |xml: &str, reading: XmlTextReading| {
            let document = Document::parse(xml).unwrap_or_else(|error| panic!("{xml}: {error}"));
            normalized_plain_text(&visible_text_raw_with(document.root_element(), reading))
        };
        let quoted = "<para>a <quote> x <quote>y</quote> </quote> b</para>";
        assert_eq!(
            text_of(quoted, XmlTextReading::Book),
            "a \u{201c}x \u{2018}y\u{2019}\u{201d} b"
        );
        assert_eq!(text_of(quoted, XmlTextReading::BlockId), "a x y b");
        assert_eq!(
            text_of("<para>a <quote> </quote> b</para>", XmlTextReading::Book),
            "a b"
        );
    }

    /// Both readers of book text, the XML reader and the plain text of the
    /// imported inlines, write a space only where the source has XML
    /// whitespace (#1411). An element boundary adds no space, the space
    /// that the source writes before or after an element stays, and the
    /// edge whitespace of a quotation goes outside its marks. The rule
    /// reads only the source whitespace, so a word, a comma and a period
    /// after an element are all the same.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_text_spaces_only_where_the_source_has_whitespace() {
        let xml_text = |xml: &str| {
            let document = Document::parse(xml).unwrap_or_else(|error| panic!("{xml}: {error}"));
            normalized_plain_text(&visible_text_raw(document.root_element()))
        };
        let inline_text = |xml: &str| inline_plain_text(&probe_inlines(xml));
        for (xml, expected) in [
            (
                "<para>I say <quote>I'm John</quote>.</para>",
                "I say \u{201c}I'm John\u{201d}.",
            ),
            (
                "<para>a <foreignphrase>Homo sapiens</foreignphrase>.</para>",
                "a Homo sapiens.",
            ),
            (
                "<para>ratio, <mmlinlinemath><mi>φ</mi></mmlinlinemath>, phi</para>",
                "ratio, φ, phi",
            ),
            ("<para>the <valsi>zei</valsi>s from</para>", "the zeis from"),
            ("<para>a <emphasis>b</emphasis> c</para>", "a b c"),
            ("<para>a<emphasis>b</emphasis>c</para>", "abc"),
            ("<para>a<quote> </quote>b</para>", "a b"),
            (
                "<para>(<quote>roda</quote>)</para>",
                "(\u{201c}roda\u{201d})",
            ),
        ] {
            assert_eq!(xml_text(xml), expected, "XML reader: {xml}");
            assert_eq!(
                inline_text(xml),
                expected,
                "inline model: {xml}: {:?}",
                probe_inlines(xml)
            );
        }
        // The tree drops padding at the start of a wrapper's first text at
        // input trim (#1401), and so does the HTML. Only the XML reader
        // keeps that space; the book has no such quotation.
        let padded = "<para>a<quote> x </quote>b</para>";
        assert_eq!(xml_text(padded), "a \u{201c}x\u{201d} b");
        assert_eq!(inline_text(padded), "a\u{201c}x\u{201d} b");
        // The hash behind a synthetic block id keeps the text that the
        // published ids were made from, with a space around each element
        // other than a formula.
        let document = Document::parse(
            "<para>a<emphasis>b</emphasis>. <mmlinlinemath><mi>x</mi></mmlinlinemath>.</para>",
        )
        .expect("the probe is well formed");
        assert_eq!(
            normalized_plain_text(&visible_text_raw_with(
                document.root_element(),
                XmlTextReading::BlockId
            )),
            "a b . x."
        );
    }

    /// A paragraph's plain text keeps the marks of its quotations too. It
    /// reads the imported inlines, not the XML, so this checks the second
    /// reader. The HTML still writes `<q>`, which shows the same marks.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn paragraph_text_keeps_the_marks_of_a_quotation() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let (blocks, _) = probe_blocks(concat!(
            "<para><quote>Small</quote> is an English word, and ",
            "<quote>it means <quote>little <quote>tiny</quote></quote></quote>.</para>",
        ));
        let [block @ CllBlock::Paragraph { text, .. }] = blocks.as_slice() else {
            panic!("one paragraph: {blocks:?}");
        };
        let expected = concat!(
            "\u{201c}Small\u{201d} is an English word, and ",
            "\u{201c}it means \u{2018}little \u{201c}tiny\u{201d}\u{2019}\u{201d}."
        );
        assert_eq!(text, expected);
        assert_eq!(crate::blocks_plain_text(site, &blocks), expected);
        let html = render::render_block_html(site, block, CllLinkRenderMode::Web);
        assert_eq!(html.matches("<q>").count(), 4, "{html}");
        assert!(!html.contains('\u{201c}'), "{html}");
    }

    /// A formula on a row of its own is a line of the example: an `mmlmath`
    /// directly in an interlinear gloss, and the score of a lujvo. Each reads
    /// as a neutral text line in its place, and the Lojban, gloss and
    /// translation stay as they were.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_formula_row_is_a_text_line_of_the_example() {
        let probe = |xml: &str| {
            let (_, mut examples) =
                checked_probe_blocks(xml).expect("the probe passes the markup checks");
            assert_eq!(examples.len(), 1, "one example: {examples:?}");
            examples.remove(0)
        };
        let fraction = probe(concat!(
            "<example xml:id=\"probe-fraction\"><title/>",
            "<interlinear-gloss><jbo>re fi'u ze</jbo><gloss>two fraction seven</gloss>",
            "<mmlmath><mfrac><mn>2</mn><mn>7</mn></mfrac></mmlmath></interlinear-gloss>",
            "</example>",
        ));
        let score = probe(concat!(
            "<example xml:id=\"probe-score\"><title/><lujvo-making><jbo>zbasai</jbo>",
            "<rafsi>zba + sai</rafsi><score><mmlinlinemath><mrow><mn>3</mn><mo>=</mo>",
            "<mn>3</mn></mrow></mmlinlinemath></score></lujvo-making></example>",
        ));
        assert_eq!(fraction.plain_text, "re fi'u ze\ntwo fraction seven\n2/7");
        assert_eq!(
            fraction.lines.last(),
            Some(&new!(CllExampleLine {
                kind: CllExampleLineKind::Text,
                text: "2/7".to_owned(),
                comment: None,
            }))
        );
        assert_eq!(fraction.lojban, "re fi'u ze");
        assert_eq!(fraction.gloss_en.as_deref(), Some("two fraction seven"));
        assert_eq!(fraction.translation_en, None);
        assert_eq!(score.plain_text, "zbasai\n3=3");
        assert_eq!(score.lojban, "zbasai");
        assert_eq!(score.translation_en, None);
    }

    /// Only the continuation mark goes: a `…` at the start of a `jbo` or
    /// `gloss` line of an interlinear gloss. Every text built from the
    /// example lines leaves it out. A real ellipsis stays: inside a gloss
    /// line, at the start of a translation, and in prose.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_the_continuation_mark_leaves_the_example_texts() {
        let (_, examples) = checked_probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/>",
            "<interlinear-gloss><jbo>xu do sisti lozu'o</jbo>",
            "<gloss>is-it-true-that: you cease the-activity-of</gloss></interlinear-gloss>",
            "<interlinear-gloss><jbo>… do rapydarxi lodo fetspe</jbo>",
            "<gloss>… you repeat-hitting… your female-spouse?</gloss>",
            "<natlang>… or have you?</natlang></interlinear-gloss>",
            "</example>",
        ))
        .expect("the probe passes the markup checks");
        let [example] = examples.as_slice() else {
            panic!("one example: {examples:?}");
        };
        let texts = example
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            [
                "xu do sisti lozu'o",
                "is-it-true-that: you cease the-activity-of",
                "do rapydarxi lodo fetspe",
                "you repeat-hitting… your female-spouse?",
                "… or have you?",
            ]
        );
        assert_eq!(
            example.lojban,
            "xu do sisti lozu'o\ndo rapydarxi lodo fetspe"
        );
        assert_eq!(example.plain_text, texts.join("\n"));
        assert_eq!(example.translation_en.as_deref(), Some("… or have you?"));
        assert_eq!(
            example.parse_href.as_deref(),
            jbo_parse_href("xu do sisti lozu'o do rapydarxi lodo fetspe").as_deref()
        );

        let (blocks, _) = probe_blocks(concat!(
            "<para>Then… <jbophrase>… do rapydarxi</jbophrase></para>",
        ));
        let [CllBlock::Paragraph { text, .. }] = blocks.as_slice() else {
            panic!("one paragraph: {blocks:?}");
        };
        assert_eq!(text, "Then… … do rapydarxi");
    }

    /// The import stops where the book's reflow stops with an error.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn continuation_errors_match_the_books_reflow() {
        let error = checked_probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi klama</jbo><gloss>I go</gloss>",
            "<jbo>lo zarci</jbo><gloss>… the market</gloss></interlinear-gloss>",
        ))
        .expect_err("a marked gloss line needs a marked jbo line");
        assert!(error.contains("no continuation jbo line"), "{error}");

        let error = checked_probe_blocks(concat!(
            "<example xml:id=\"probe-example\"><title/>",
            "<interlinear-gloss><jbo>mi klama</jbo><gloss>I go</gloss>",
            "<natlang>I go.</natlang></interlinear-gloss>",
            "<interlinear-gloss><jbo>… lo zarci</jbo><gloss>… the market</gloss>",
            "</interlinear-gloss></example>",
        ))
        .expect_err("a continued gloss has only word lines");
        assert!(error.contains("only jbo and gloss lines"), "{error}");

        let error = checked_probe_blocks(concat!(
            "<interlinear-gloss><jbo>mi klama</jbo><gloss>I go</gloss>",
            "<jbo>… lo zarci</jbo><gloss>… the market</gloss>",
            "<gloss>… to-the market</gloss></interlinear-gloss>",
        ))
        .expect_err("each joined row needs a row to join");
        assert!(error.contains("no <gloss> row to join"), "{error}");
    }

    /// The vendored book: the continuation lines of examples c6e10d9,
    /// c10e3d5 and c10e15d7 join their rows, and the two glosses of
    /// example c10e15d6 form one block.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vendored_continuations_join_as_in_the_books_html() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        for (example_id, jbo) in [
            (
                "c6e10d9",
                "mi ce do girzu .i lu'o ri gunma .i vu'i ri porsi",
            ),
            (
                "c10e3d5",
                "lo nanmu ca'u vi ni'a va ri'u vu ne'i batci lo gerku",
            ),
            (
                "c10e15d6",
                "la .djan. ca cusku lo se du'u la .djordj. pu klama lo zarci",
            ),
            (
                "c10e15d7",
                "la .djan. pu cusku lo se du'u la .djordj. ca klama lo zarci",
            ),
        ] {
            let example = cll_lookup_example(site, example_id).expect("the example exists");
            let [block] = example.blocks.as_slice() else {
                panic!("{example_id} has one gloss block: {:?}", example.blocks);
            };
            let rows = interlinear_row_texts(block);
            assert_eq!(
                rows.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
                [CllInterlinearRowKind::Jbo, CllInterlinearRowKind::Gloss],
                "{example_id}"
            );
            assert_eq!(rows[0].1.join(" "), jbo, "{example_id}");
            assert_eq!(rows[0].1.len(), rows[1].1.len(), "{example_id}");
        }
    }

    /// The anchors of the selma'o catalog headings are link targets: a link
    /// to one shows its `xreflabel` and goes to the heading.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bridgehead_anchors_are_link_targets() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let anchor = site
            .anchors_by_id
            .get("BAI")
            .expect("the BAI heading anchor");
        assert_eq!(anchor.label, "BAI");
        assert_eq!(anchor.section_id, "section-index");
        assert_eq!(
            crate::cll_link_href(site, CllLinkKind::Section, "BAI"),
            "section/section-index#BAI"
        );
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn copied_phrase_has_one_literal() {
        let site = embedded_cll_site().unwrap();
        let (blocks, _) = probe_blocks("<para><valsi>se</valsi> <valsi>gleki</valsi></para>");
        assert!(!super::super::block_tagged_words(site, &blocks[0]).contains("se gleki"));
        for gap in [" ", "\u{a0}"] {
            let (blocks, _) = probe_blocks(&format!(
                r#"<para><phrase xml:lang="jbo">se{gap}gleki</phrase></para>"#
            ));
            let tags = super::super::block_tagged_words(site, &blocks[0]);
            assert!(tags.contains("se gleki"));
            let json = serde_json::to_value(tags).unwrap();
            assert_eq!(json["literals"].as_array().unwrap().len(), 1);
            let printed = serde_json::to_value(&blocks[0]).unwrap();
            let body = &printed["paragraph"]["inlines"][0]["language-span"]["inlines"];
            assert_eq!(body[0]["link"]["target"], "se");
            assert_eq!(body[1]["text"], gap);
            assert_eq!(body[2]["link"]["target"], "gleki");
        }
    }
}
