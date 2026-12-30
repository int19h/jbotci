//! Shared XML helpers for finding EBNF grammar rules and their sections.
//!
//! Both `build.rs` and the runtime importer compile this file, so the
//! build-time rule table uses the same section ID rules and rule-name rules
//! as the importer.

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use roxmltree::Node;

use crate::xml_space::{is_all_xml_space, trim_xml_space};

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn child_element<'a, 'input>(
    node: Node<'a, 'input>,
    name: &str,
) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && child.has_tag_name(name))
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn xml_id(node: Node<'_, '_>) -> Option<String> {
    node.attribute(("http://www.w3.org/XML/1998/namespace", "id"))
        .or_else(|| node.attribute("xml:id"))
        .or_else(|| node.attribute("id"))
        .map(str::to_owned)
}

/// The borrowed form of an attribute value, matching either its exact name or
/// its local name.
#[requires(!name.is_empty())]
#[ensures(true)]
pub(crate) fn attr_value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attribute(name).or_else(|| {
        let local_name = name.rsplit(':').next().unwrap_or(name);
        node.attributes()
            .find(|attribute| attribute.name() == local_name)
            .map(|attribute| attribute.value())
    })
}

#[requires(node.is_element())]
#[ensures(true)]
pub(crate) fn is_display_none_element(node: Node<'_, '_>) -> bool {
    attr_value(node, "role")
        .is_some_and(|role| trim_xml_space(role).eq_ignore_ascii_case("display-none"))
}

/// True for an index term, an anchor, or a display-none element.
#[requires(node.is_element())]
#[ensures((node.has_tag_name("indexterm") || node.has_tag_name("anchor")) -> ret)]
pub(crate) fn is_skipped_text_child(node: Node<'_, '_>) -> bool {
    node.has_tag_name("indexterm") || node.has_tag_name("anchor") || is_display_none_element(node)
}

/// The id a section without an `xml:id` gets: its container's id (the
/// chapter's for a top-level section, the parent's for a subsection) and its
/// position, so it is unique within the container and stable across imports.
#[requires(!container_id.is_empty())]
#[ensures(ret.starts_with(container_id))]
pub(crate) fn positional_section_id(container_id: &str, index: NonZeroUsize) -> String {
    format!("{container_id}-s{index}")
}

/// Resolve a section's explicit ID or its position within its container.
/// The chapter-wide map applies this rule to both pages and link targets.
#[requires(section_node.is_element())]
#[requires(!container_id.is_empty())]
#[ensures(!ret.is_empty())]
pub(crate) fn section_id_for(
    section_node: Node<'_, '_>,
    container_id: &str,
    section_index: NonZeroUsize,
) -> String {
    xml_id(section_node).unwrap_or_else(|| positional_section_id(container_id, section_index))
}

/// Resolve identities before parsing content because grammar links can target
/// a sibling page that the importer has not reached yet. This chapter-local
/// map uses node IDs from one immutable XML document for both page ownership
/// and link destinations, including generated IDs for unnamed sections.
#[requires(container.is_element())]
#[requires(!container_id.is_empty())]
#[ensures(section_ids.len() >= old(section_ids.len()))]
#[bityzba::expensive_ensures(container.children()
    .filter(|node| node.has_tag_name("section"))
    .all(|node| section_ids.get(&node.id()).is_some_and(|id| !id.is_empty())))]
pub(crate) fn collect_section_ids(
    container: Node<'_, '_>,
    container_id: &str,
    section_ids: &mut HashMap<roxmltree::NodeId, String>,
) {
    let mut pending = vec![container];
    while let Some(parent) = pending.pop() {
        for (position, section) in parent
            .children()
            .filter(|node| node.has_tag_name("section"))
            .enumerate()
        {
            let index = NonZeroUsize::new(position + 1).expect("sections are counted from one");
            let parent_id = if parent == container {
                container_id
            } else {
                &section_ids[&parent.id()]
            };
            let section_id = section_id_for(section, parent_id, index);
            section_ids.insert(section.id(), section_id);
            pending.push(section);
        }
    }
}

/// True when `node` is the `<section>` element with ID `ebnf_section_id`.
#[requires(!ebnf_section_id.is_empty())]
#[ensures(ret -> node.has_tag_name("section"))]
pub(crate) fn is_ebnf_section(node: Node<'_, '_>, ebnf_section_id: &str) -> bool {
    node.has_tag_name("section") && attr_value(node, "id") == Some(ebnf_section_id)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn extract_ebnf_rule_name(text: &str) -> String {
    trim_xml_space(text)
        .chars()
        .take_while(|character| {
            character.is_ascii_alphanumeric() || *character == '-' || *character == '\''
        })
        .collect()
}

#[requires(!rule_name.is_empty())]
#[ensures(ret.starts_with("ebnf-rule-"))]
pub fn ebnf_rule_anchor_id(rule_name: &str) -> String {
    let slug = rule_name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    format!("ebnf-rule-{slug}")
}

#[requires(node.is_element())]
#[ensures(output.len() >= old(output.len()))]
fn append_ebnf_visible_text(node: Node<'_, '_>, output: &mut String) {
    for child in node.children() {
        if child.is_text() {
            output.push_str(child.text().unwrap_or_default());
        } else if child.is_element() && !is_skipped_text_child(child) {
            append_ebnf_visible_text(child, output);
        }
    }
}

#[requires(node.is_element())]
#[ensures(true)]
fn ebnf_node_has_visible_text(node: Node<'_, '_>) -> bool {
    if node.has_tag_name("mmlmath") || node.has_tag_name("mmlinlinemath") {
        return true;
    }
    for child in node.children() {
        if child.is_text() && child.text().is_some_and(|text| !is_all_xml_space(text)) {
            return true;
        }
        if child.is_element() && !is_skipped_text_child(child) && ebnf_node_has_visible_text(child)
        {
            return true;
        }
    }
    false
}

/// Maps each EBNF rule name defined inside `grammar` to the section ID that
/// holds its entry.
#[requires(grammar.is_element())]
#[bityzba::expensive_requires(grammar.descendants()
    .filter(|section| section.has_tag_name("section"))
    .all(|section| section_ids.contains_key(&section.id())))]
#[ensures(ret.iter().all(|(rule, section_id)| !rule.is_empty() && !section_id.is_empty()))]
pub(crate) fn collect_ebnf_rule_sections(
    grammar: Node<'_, '_>,
    section_ids: &HashMap<roxmltree::NodeId, String>,
) -> BTreeMap<String, String> {
    grammar
        .descendants()
        .filter(|entry| {
            entry.has_tag_name("varlistentry")
                && entry
                    .parent()
                    .is_some_and(|parent| parent.has_tag_name("variablelist"))
                && !entry
                    .ancestors()
                    .take_while(|ancestor| *ancestor != grammar)
                    .any(|ancestor| ancestor.is_element() && is_display_none_element(ancestor))
        })
        .filter_map(|entry| {
            let term = child_element(entry, "term")?;
            let listitem = child_element(entry, "listitem")?;
            let para = child_element(listitem, "para")?;
            let mut term_text = String::new();
            append_ebnf_visible_text(term, &mut term_text);
            let rule = extract_ebnf_rule_name(&term_text);
            if rule.is_empty() || !ebnf_node_has_visible_text(para) {
                return None;
            }
            let section_id = entry
                .ancestors()
                .find(|ancestor| ancestor.has_tag_name("section"))
                .map(|section| section_ids[&section.id()].clone())
                .expect("grammar rules belong to a resolved section");
            Some((rule, section_id))
        })
        .collect()
}
