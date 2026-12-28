use std::collections::BTreeMap;

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, invariant, requires};
use roxmltree::Node;

use crate::visitor::{CllBlockVisitor, walk_block_mut, walk_inline_mut};

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct LinkResolution {
    label: String,
    kind: CllLinkKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub(crate) enum AnchorMode {
    TopLevel,
    Nested,
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|href| href.starts_with("../gentufa?text=")))]
pub(super) fn jbo_parse_href(snippet: &str) -> Option<String> {
    (!snippet.is_empty()).then(|| format!("../gentufa?text={}", percent_encode_plain(snippet)))
}

#[requires(nodes.iter().all(|node| node.is_element()))]
#[ensures(ret.as_ref().is_none_or(|href| href.starts_with("../gentufa?text=")))]
pub(super) fn top_level_jbo_parse_href(
    anchor_mode: AnchorMode,
    nodes: &[Node<'_, '_>],
) -> Option<String> {
    (anchor_mode == AnchorMode::TopLevel)
        .then(|| collect_jbo_snippet(nodes).and_then(|snippet| jbo_parse_href(&snippet)))
        .flatten()
}

/// The Lojban text of the `jbo` and `jbophrase` lines in `nodes`, as one
/// text to parse. A line drops its continuation mark
/// (`line_text_without_continuation_mark`).
#[requires(nodes.iter().all(|node| node.is_element()))]
#[ensures(true)]
pub(super) fn collect_jbo_snippet(nodes: &[Node<'_, '_>]) -> Option<String> {
    let lines = nodes
        .iter()
        .flat_map(|node| node.descendants())
        .filter(|descendant| {
            descendant.is_element()
                && (descendant.has_tag_name("jbo") || descendant.has_tag_name("jbophrase"))
        })
        // A comment and a span in another language are not Lojban, so they
        // are not part of the text to parse.
        .map(|line| line_text_without_continuation_mark(line, &lojban_line_text(line)).to_owned())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    (!lines.is_empty()).then(|| lines.join(" "))
}

#[requires(true)]
#[ensures(true)]
fn percent_encode_plain(text: &str) -> String {
    let mut output = String::new();
    for byte in text.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                output.push(char::from(*byte));
            }
            b' ' => output.push_str("%20"),
            value => output.push_str(&format!("%{value:02X}")),
        }
    }
    output
}

/// Registers each `<anchor>` child of `node` as a place in the section
/// `section_id`. A title and a paragraph both hold anchors this way.
#[requires(node.is_element())]
#[ensures(true)]
pub(super) fn collect_child_anchors(
    node: Node<'_, '_>,
    section_id: &str,
    label: &str,
    anchors: &mut Vec<(String, CllAnchor)>,
) {
    for anchor_id in node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("anchor"))
        .filter_map(xml_id)
    {
        anchors.push((
            anchor_id,
            new!(CllAnchor {
                section_id: section_id.to_owned(),
                label: label.to_owned(),
            }),
        ));
    }
}

#[requires(node.is_element())]
#[ensures(ret.is_none_or(|anchor| anchor.has_tag_name("anchor")))]
pub(super) fn first_anchor<'a, 'input>(node: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && child.has_tag_name("anchor"))
}

/// Groups the chapters' index terms into the book's index, ordered by key.
///
/// Terms with the same key are one entry. They must agree: the same markup,
/// and either all located or all the same `see` target. A `see` target must
/// be the primary of a located entry, and never the entry itself. Any other
/// case is an error, because choosing one of two different terms would be a
/// guess.
#[requires(true)]
#[ensures(true)]
#[bityzba::expensive_ensures(ret.as_ref().is_ok_and(|index| index.windows(2).all(|pair| pair[0].key() < pair[1].key())) || ret.is_err())]
pub(super) fn build_index_entries(
    entries: Vec<PendingIndexEntry>,
) -> Result<Vec<CllIndexEntry>, CllError> {
    let mut grouped: BTreeMap<String, CllIndexEntry> = BTreeMap::new();
    for entry in entries {
        let key = entry.path.key();
        if entry.see.as_ref() == Some(&entry.path) {
            return Err(CllError::Parse(format!(
                "index entry {key:?} sends the reader to itself"
            )));
        }
        let Some(existing) = grouped.remove(&key) else {
            let first = match entry.see {
                Some(target) => new!(CllIndexEntry::See {
                    path: entry.path,
                    target
                }),
                None => new!(CllIndexEntry::Located {
                    path: entry.path,
                    section_ids: vec![entry.section_id]
                }),
            };
            grouped.insert(key, first);
            continue;
        };
        let merged = match (existing.into_data(), entry.see) {
            (data!(CllIndexEntry::Located { path, mut section_ids }), None)
                if path == entry.path =>
            {
                if !section_ids.contains(&entry.section_id) {
                    section_ids.push(entry.section_id);
                }
                new!(CllIndexEntry::Located { path, section_ids })
            }
            (data!(CllIndexEntry::See { path, target }), Some(see))
                if path == entry.path && target == see =>
            {
                new!(CllIndexEntry::See { path, target })
            }
            _ => {
                return Err(CllError::Parse(format!(
                    "index entry {key:?} is written two different ways"
                )));
            }
        };
        grouped.insert(key, merged);
    }
    let located_primaries = grouped
        .values()
        .filter(|entry| !entry.section_ids().is_empty())
        .map(|entry| entry.path().terms[0].sort_text.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for (key, entry) in &grouped {
        if let data!(CllIndexEntry::See { target, .. }) = entry.as_data()
            && !located_primaries.contains(target.terms[0].sort_text.as_str())
        {
            return Err(CllError::Parse(format!(
                "index entry {key:?} sees {:?}, which is not the primary of a located entry",
                target.key()
            )));
        }
    }
    Ok(grouped.into_values().collect())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn build_section_reference_index(site: &CllSite) -> BTreeMap<String, String> {
    let mut index = BTreeMap::new();
    for section in site.sections_by_id.values() {
        insert_reference(&mut index, &section.section_id, &section.section_id);
        // Appendix sections have no number to cite: their stable `xml:id`,
        // registered above and recorded in fixture provenance, is their
        // addressable form, and their title is their displayed designation.
        if let Some(number) = section.number {
            insert_reference(&mut index, &number.to_string(), &section.section_id);
            insert_reference(
                &mut index,
                &format!("section-{number}"),
                &section.section_id,
            );
        }
    }
    for (anchor_id, anchor) in &site.anchors_by_id {
        if let Some(section_id) = resolve_anchor_section_id(site, anchor) {
            insert_reference(&mut index, anchor_id, section_id);
        }
    }
    index
}

#[requires(true)]
#[ensures(true)]
pub(super) fn build_example_reference_index(site: &CllSite) -> BTreeMap<String, String> {
    let mut index = BTreeMap::new();
    // What can follow `Example ` in the label of an anchor, with the example
    // that it names. The label and the number of an example share one map, so
    // the first example that matches in either way keeps the text.
    let mut example_ids_by_label_suffix: BTreeMap<&str, &str> = BTreeMap::new();
    for (id, example) in &site.examples_by_id {
        for suffix in example
            .label
            .strip_prefix("Example ")
            .into_iter()
            .chain(example.reference.example_number.as_deref())
        {
            example_ids_by_label_suffix
                .entry(suffix)
                .or_insert(&example.anchor_id);
        }
        insert_reference(&mut index, id, id);
        insert_reference(&mut index, &example.label, id);
        if let Some(example_number) = &example.reference.example_number {
            insert_reference(&mut index, example_number, id);
        }
        if let Some(example_id) = &example.reference.example_id {
            insert_reference(&mut index, example_id, id);
        }
    }
    for (anchor_id, anchor) in &site.anchors_by_id {
        if let Some(suffix) = anchor.label.strip_prefix("Example ")
            && let Some(example_id) = example_ids_by_label_suffix.get(suffix)
        {
            insert_reference(&mut index, anchor_id, example_id);
        }
    }
    index
}

#[requires(true)]
#[ensures(true)]
pub(super) fn resolve_site_links(site: CllSite) -> CllSite {
    let resolutions = build_link_resolutions(&site);
    let mut site_data = site.into_data();
    site_data.chapters = site_data
        .chapters
        .into_iter()
        .map(|chapter| {
            let mut chapter_data = chapter.into_data();
            resolve_block_links(&mut chapter_data.prelude_blocks, &resolutions);
            CllChapter::from_data(chapter_data)
        })
        .collect();
    site_data.examples_by_id = site_data
        .examples_by_id
        .into_iter()
        .map(|(id, example)| {
            let mut example_data = example.into_data();
            resolve_block_links(&mut example_data.blocks, &resolutions);
            (id, CllExample::from_data(example_data))
        })
        .collect();
    let site = CllSite::from_data(site_data);
    let example_plain_texts = site
        .examples_by_id
        .iter()
        .map(|(id, example)| (id.clone(), example_plain_text(example)))
        .collect::<BTreeMap<_, _>>();
    let mut site_data = site.into_data();
    site_data.examples_by_id = site_data
        .examples_by_id
        .into_iter()
        .map(|(id, example)| {
            let mut example_data = example.into_data();
            if let Some(plain_text) = example_plain_texts.get(&id) {
                example_data.plain_text = plain_text.clone();
            }
            (id, CllExample::from_data(example_data))
        })
        .collect();
    site_data.sections_by_id = site_data
        .sections_by_id
        .into_iter()
        .map(|(id, section)| {
            let mut section_data = section.into_data();
            // A title is an inline run, so a cross-reference in it resolves
            // the same way as one in the body.
            LinkResolutionVisitor {
                resolutions: &resolutions,
            }
            .visit_inline_run_mut(&mut section_data.title_inlines);
            resolve_block_links(&mut section_data.blocks, &resolutions);
            (id, CllSection::from_data(section_data))
        })
        .collect();
    let site = CllSite::from_data(site_data);
    let mut section_plain_texts = site
        .sections_by_id
        .iter()
        .map(|(id, section)| (id.clone(), blocks_plain_text(&site, &section.blocks)))
        .collect::<BTreeMap<_, _>>();
    let mut site_data = site.into_data();
    site_data.sections_by_id = site_data
        .sections_by_id
        .into_iter()
        .map(|(id, section)| {
            let mut section_data = section.into_data();
            if let Some(plain_text) = section_plain_texts.remove(&id) {
                section_data.plain_text = plain_text;
            }
            (id, CllSection::from_data(section_data))
        })
        .collect();
    CllSite::from_data(site_data)
}

#[requires(true)]
#[ensures(true)]
fn build_link_resolutions(site: &CllSite) -> BTreeMap<String, LinkResolution> {
    let mut resolutions = BTreeMap::new();
    for section in site.sections_by_id.values() {
        resolutions.insert(
            section.section_id.clone(),
            LinkResolution {
                label: format_section_display_title(section),
                kind: CllLinkKind::Section,
            },
        );
    }
    for (anchor_id, anchor) in &site.anchors_by_id {
        resolutions.insert(
            anchor_id.clone(),
            LinkResolution {
                label: anchor.label.clone(),
                kind: if anchor.label.starts_with("Example ") {
                    CllLinkKind::Example
                } else {
                    CllLinkKind::Section
                },
            },
        );
    }
    for example in site.examples_by_id.values() {
        resolutions.insert(
            example.anchor_id.clone(),
            LinkResolution {
                label: example.label.clone(),
                kind: CllLinkKind::Example,
            },
        );
        insert_link_resolution(
            &mut resolutions,
            &example.label,
            LinkResolution {
                label: example.label.clone(),
                kind: CllLinkKind::Example,
            },
        );
        if let Some(example_number) = &example.reference.example_number {
            insert_link_resolution(
                &mut resolutions,
                example_number,
                LinkResolution {
                    label: example.label.clone(),
                    kind: CllLinkKind::Example,
                },
            );
        }
    }
    resolutions
}

#[requires(!key.is_empty())]
#[ensures(true)]
fn insert_link_resolution(
    resolutions: &mut BTreeMap<String, LinkResolution>,
    key: &str,
    resolution: LinkResolution,
) {
    resolutions.entry(key.to_owned()).or_insert(resolution);
}

#[requires(true)]
#[ensures(true)]
fn resolve_block_links(blocks: &mut [CllBlock], resolutions: &BTreeMap<String, LinkResolution>) {
    let mut visitor = LinkResolutionVisitor { resolutions };
    visitor.visit_blocks_mut(blocks);
}

#[invariant(true)]
struct LinkResolutionVisitor<'a> {
    resolutions: &'a BTreeMap<String, LinkResolution>,
}

#[contract_trait]
impl CllBlockVisitor for LinkResolutionVisitor<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_block_mut(&mut self, block: &mut CllBlock) {
        match block {
            CllBlock::Paragraph { inlines, text, .. } => {
                self.visit_inline_run_mut(inlines);
                *text = inline_plain_text(inlines);
            }
            CllBlock::Heading { inlines, title, .. } => {
                self.visit_inline_run_mut(inlines);
                *title = inline_plain_text(inlines);
            }
            _ => walk_block_mut(self, block),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline_mut(&mut self, inline: &mut CllInline) {
        match inline {
            CllInline::Link {
                target,
                inlines,
                kind,
            } => {
                self.visit_inline_run_mut(inlines);
                if *kind == CllLinkKind::Section
                    && let Some(resolution) = self.resolutions.get(target)
                {
                    *kind = resolution.kind;
                    if inline_plain_text(inlines) == *target {
                        *inlines = vec![CllInline::Text(resolution.label.clone())];
                    }
                }
            }
            _ => walk_inline_mut(self, inline),
        }
    }
}

#[requires(!reference.is_empty())]
#[requires(!value.is_empty())]
#[ensures(true)]
fn insert_reference(index: &mut BTreeMap<String, String>, reference: &str, value: &str) {
    let normalized = normalize_reference(reference);
    if !normalized.is_empty() {
        index.entry(normalized).or_insert_with(|| value.to_owned());
    }
}

#[requires(true)]
#[ensures(true)]
pub fn cll_resolve_section_reference(site: &CllSite, reference: &str) -> Option<String> {
    site.section_ids_by_normalized_reference
        .get(&normalize_reference(reference))
        .cloned()
}

#[requires(true)]
#[ensures(true)]
pub fn cll_resolve_example_reference(site: &CllSite, reference: &str) -> Option<String> {
    site.example_ids_by_normalized_reference
        .get(&normalize_reference(reference))
        .cloned()
}

#[requires(true)]
#[ensures(true)]
pub fn cll_link_href(site: &CllSite, kind: CllLinkKind, target: &str) -> String {
    match kind {
        CllLinkKind::Section | CllLinkKind::Example => {
            if let Some(example_id) = cll_resolve_example_reference(site, target)
                && let Some(example) = cll_lookup_example(site, &example_id)
            {
                return format!(
                    "{}#{}",
                    section_href(&example.reference.section_id),
                    example.anchor_id
                );
            }
            if let Some(anchor) = site.anchors_by_id.get(target)
                && let Some(section_id) = resolve_anchor_section_id(site, anchor)
            {
                if section_id == target {
                    return section_href(section_id);
                }
                return format!("{}#{target}", section_href(section_id));
            }
            cll_resolve_section_reference(site, target)
                .map(|section_id| section_href(&section_id))
                .unwrap_or_else(|| format!("#{target}"))
        }
        CllLinkKind::Dictionary => format!("../vlacku/{target}"),
        CllLinkKind::Rafsi => format!("../vlacku?mode=rafsi&q={target}"),
        CllLinkKind::Parse => format!("../gentufa?text={target}"),
        CllLinkKind::Asset => target.to_owned(),
        CllLinkKind::External => target.to_owned(),
    }
}

#[requires(!section_id.is_empty())]
#[ensures(ret.contains(section_id))]
pub fn section_href(section_id: &str) -> String {
    format!("section/{section_id}")
}

#[requires(true)]
#[ensures(ret.is_none_or(|section_id| site.sections_by_id.contains_key(section_id)))]
fn resolve_anchor_section_id<'a>(site: &'a CllSite, anchor: &CllAnchor) -> Option<&'a str> {
    if let Some((section_id, _)) = site.sections_by_id.get_key_value(&anchor.section_id) {
        return Some(section_id);
    }
    site.chapters
        .iter()
        .find(|chapter| chapter.chapter_id == anchor.section_id)
        .and_then(|chapter| chapter.root_section_ids.first())
        .map(String::as_str)
}

#[requires(true)]
#[ensures(true)]
pub fn cll_search_chunk_href(chunk: &CllSearchChunk) -> String {
    if chunk.anchor_id == chunk.section_id {
        section_href(&chunk.section_id)
    } else {
        format!("{}#{}", section_href(&chunk.section_id), chunk.anchor_id)
    }
}

#[requires(true)]
#[ensures(true)]
fn normalize_reference(reference: &str) -> String {
    reference
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase()
}

#[cfg(test)]
mod link_tests {
    use super::*;

    /// `example` with a new `label` and example number.
    #[requires(!label.is_empty() && !number.is_empty())]
    #[ensures(ret.anchor_id == example.anchor_id)]
    fn relabelled(example: &CllExample, label: &str, number: &str) -> CllExample {
        example.clone().with_data(data! {
            label: label.to_owned(),
            reference: example.reference.clone().with_data(data! {
                example_number: Some(number.to_owned()),
            }),
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_example_anchor_names_the_first_example_with_its_label_or_number() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut examples = site.examples_by_id.values();
        let first = relabelled(examples.next().expect("an example"), "Example 7", "8");
        let second = relabelled(examples.next().expect("two examples"), "Example 8", "7");
        let (first_id, second_id) = (first.anchor_id.clone(), second.anchor_id.clone());
        assert!(first_id < second_id, "the first example comes first");
        let anchor = |label: &str| {
            new!(CllAnchor {
                section_id: first.reference.section_id.clone(),
                label: label.to_owned(),
            })
        };
        let anchors_by_id = BTreeMap::from([
            ("fresh-7".to_owned(), anchor("Example 7")),
            ("fresh-8".to_owned(), anchor("Example 8")),
            ("fresh-9".to_owned(), anchor("Example 9")),
            ("fresh-text".to_owned(), anchor("Examples 7")),
            // The second example has this ID already.
            (second_id.clone(), anchor("Example 7")),
        ]);
        let site = site.clone().with_data(data! {
            examples_by_id: BTreeMap::from([
                (first_id.clone(), first),
                (second_id.clone(), second),
            ]),
            example_ids_by_normalized_reference: BTreeMap::new(),
            anchors_by_id: anchors_by_id,
            section_ids_by_normalized_reference: BTreeMap::new(),
        });

        let index = build_example_reference_index(&site);

        // The first example matches both: by its label, and by its number.
        assert_eq!(index.get("fresh-7"), Some(&first_id));
        assert_eq!(index.get("fresh-8"), Some(&first_id));
        assert_eq!(index.get("fresh-9"), None);
        assert_eq!(index.get("fresh-text"), None);
        assert_eq!(index.get(&second_id), Some(&second_id));
    }
}
