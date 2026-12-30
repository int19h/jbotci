use std::collections::{BTreeMap, HashMap};

pub use crate::ebnf_index::ebnf_rule_anchor_id;
use crate::ebnf_index::{collect_ebnf_rule_sections, extract_ebnf_rule_name, is_ebnf_section};
use crate::xml_space::{is_all_xml_space, is_xml_space};
#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use roxmltree::Node;
use serde::{Deserialize, Serialize};

use super::{
    AnchorMode, CllAnchor, CllBlock, SectionParseContext, attr_string, attr_value,
    block_anchor_id_for, child_element, cll_import_metadata, normalized_plain_text, section_href,
    visible_text, visible_text_raw, xml_id,
};

include!(concat!(env!("OUT_DIR"), "/embedded_cll_ebnf_rules.rs"));

/// The section and HTML anchor of one EBNF rule in the vendored book.
#[invariant(!section_id.is_empty())]
#[invariant(anchor_id.starts_with("ebnf-rule-"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CllEbnfRuleLocation {
    pub section_id: &'static str,
    pub anchor_id: &'static str,
}

/// Returns the section ID and anchor ID of `rule_name` in the vendored book,
/// or `None` if the book does not define that rule.
///
/// Reads only the build-time table and never imports the embedded book.
#[requires(true)]
#[ensures(ret.is_none_or(|location| !location.section_id.is_empty() && location.anchor_id.starts_with("ebnf-rule-")))]
pub fn ebnf_rule_location(rule_name: &str) -> Option<CllEbnfRuleLocation> {
    let index = EMBEDDED_CLL_EBNF_RULES
        .binary_search_by_key(&rule_name, |&(name, _, _)| name)
        .ok()?;
    let (_, section_id, anchor_id) = EMBEDDED_CLL_EBNF_RULES[index];
    Some(new!(CllEbnfRuleLocation {
        section_id,
        anchor_id,
    }))
}

#[invariant(!id.is_empty())]
#[invariant(!label.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingEbnfAnchor {
    id: String,
    label: String,
}

#[invariant(!rule_name.is_empty())]
#[invariant(!anchor_id.is_empty())]
#[invariant(rule_href.as_ref().is_none_or(|href| !href.is_empty()))]
#[invariant(!rhs.is_empty())]
#[invariant(source_anchor_ids.iter().all(|id| !id.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CllEbnfEntry {
    pub rule_name: String,
    pub anchor_id: String,
    pub rule_href: Option<String>,
    pub rhs: Vec<CllEbnfToken>,
    pub source_anchor_ids: Vec<String>,
}

#[invariant(::Text { .. } => true)]
#[invariant(::Operator { .. } => true)]
#[invariant(::Hash { .. } => true)]
#[invariant(::Terminal { .. } => true)]
#[invariant(::ElidableTerminator { .. } => true)]
#[invariant(::Nonterminal { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllEbnfToken {
    Text { body: String },
    Operator { body: String },
    Hash { body: String },
    Terminal { body: String, href: Option<String> },
    ElidableTerminator { body: String, href: Option<String> },
    Nonterminal { body: String, href: Option<String> },
}

#[requires(node.is_element())]
#[ensures(ret.is_none_or(|section| {
    section.has_tag_name("section")
        && attr_value(section, "id") == Some(cll_import_metadata().ebnf_section_id.as_str())
}))]
pub(super) fn ebnf_section_ancestor<'a, 'input>(
    node: Node<'a, 'input>,
) -> Option<Node<'a, 'input>> {
    let ebnf_section_id = cll_import_metadata().ebnf_section_id.as_str();
    node.ancestors()
        .find(|ancestor| is_ebnf_section(*ancestor, ebnf_section_id))
}

#[requires(node.is_element())]
#[requires(ebnf_section_ancestor(node).is_some())]
#[bityzba::expensive_requires(ebnf_section_ancestor(node).unwrap().descendants()
    .filter(|section| section.has_tag_name("section"))
    .all(|section| section_ids.contains_key(&section.id())))]
#[ensures(ret.as_ref().is_none_or(|block| {
    matches!(block, CllBlock::Ebnf { entries, .. } if !entries.is_empty())
}))]
pub(super) fn parse_ebnf_block(
    node: Node<'_, '_>,
    context: &SectionParseContext,
    section_ids: &HashMap<roxmltree::NodeId, String>,
    anchors: &mut Vec<(String, CllAnchor)>,
) -> Option<CllBlock> {
    let entry_nodes = node
        .children()
        .filter(|child| child.is_element() && child.has_tag_name("varlistentry"));
    // Rules can span several lists and subsection pages. Resolve their targets
    // across the enclosing grammar, while keeping local links on this page.
    let grammar = ebnf_section_ancestor(node).expect("grammar lists have a grammar ancestor");
    let defined_rules = collect_ebnf_rule_sections(grammar, section_ids)
        .into_iter()
        .map(|(rule, section_id)| {
            let page = if section_id == context.section_id {
                String::new()
            } else {
                section_href(&section_id)
            };
            let href = format!("{page}#{}", ebnf_rule_anchor_id(&rule));
            (rule, href)
        })
        .collect::<BTreeMap<_, _>>();
    let mut entries = Vec::new();
    let mut pending_source_anchors = Vec::new();
    for entry in entry_nodes {
        let Some(term) = child_element(entry, "term") else {
            continue;
        };
        pending_source_anchors.extend(parse_ebnf_source_anchors(term));
        let source_anchor_ids = pending_source_anchors
            .iter()
            .map(|anchor| anchor.id.clone())
            .collect();
        let Some(parsed) = parse_ebnf_entry(entry, &defined_rules, source_anchor_ids) else {
            pending_source_anchors = Vec::new();
            continue;
        };
        for source_anchor in pending_source_anchors {
            let data!(PendingEbnfAnchor { id, label }) = source_anchor.into_data();
            anchors.push((
                id,
                new!(CllAnchor {
                    section_id: context.section_id.clone(),
                    label,
                }),
            ));
        }
        pending_source_anchors = child_element(entry, "listitem")
            .into_iter()
            .flat_map(parse_ebnf_source_anchors)
            .collect();
        entries.push(parsed);
    }
    (!entries.is_empty()).then_some(CllBlock::Ebnf {
        id: block_anchor_id_for("ebnf", AnchorMode::TopLevel, context, node),
        entries,
    })
}

#[requires(entry.is_element())]
#[ensures(
    ret.as_ref()
        .is_none_or(|entry| entry.source_anchor_ids.len() == old(source_anchor_ids.len()))
)]
#[expensive_ensures(
    ret.as_ref()
        .is_none_or(|entry| entry.source_anchor_ids == old(source_anchor_ids.clone()))
)]
fn parse_ebnf_entry(
    entry: Node<'_, '_>,
    defined_rules: &BTreeMap<String, String>,
    source_anchor_ids: Vec<String>,
) -> Option<CllEbnfEntry> {
    let term = child_element(entry, "term")?;
    let listitem = child_element(entry, "listitem")?;
    let para = child_element(listitem, "para")?;
    let rule_name = extract_ebnf_rule_name(&visible_text(term));
    let rhs_text = normalized_plain_text(&visible_text_raw(para));
    if rule_name.is_empty() || rhs_text.is_empty() {
        return None;
    }
    Some(new!(CllEbnfEntry {
        anchor_id: ebnf_rule_anchor_id(&rule_name),
        rule_href: ebnf_symbol_href(&rule_name),
        rhs: tokenize_ebnf_rule_rhs(&rule_name, defined_rules, &rhs_text),
        rule_name,
        source_anchor_ids,
    }))
}

#[requires(node.is_element())]
#[ensures(ret.iter().all(|anchor| !anchor.id.is_empty() && !anchor.label.is_empty()))]
fn parse_ebnf_source_anchors(node: Node<'_, '_>) -> Vec<PendingEbnfAnchor> {
    node.descendants()
        .filter(|descendant| descendant.is_element() && descendant.has_tag_name("anchor"))
        .filter_map(|anchor| {
            let id = xml_id(anchor)?;
            let label = attr_string(anchor, "xreflabel").unwrap_or_else(|| id.clone());
            Some(new!(PendingEbnfAnchor { id, label }))
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn tokenize_ebnf_rule_rhs(
    rule_name: &str,
    defined_rules: &BTreeMap<String, String>,
    rhs_text: &str,
) -> Vec<CllEbnfToken> {
    if rule_name == "any-word" || rule_name == "anything" {
        return vec![CllEbnfToken::Text {
            body: rhs_text.to_owned(),
        }];
    }
    tokenize_ebnf_tokens(defined_rules, rhs_text)
}

#[requires(true)]
#[ensures(true)]
fn tokenize_ebnf_tokens(
    defined_rules: &BTreeMap<String, String>,
    rhs_text: &str,
) -> Vec<CllEbnfToken> {
    let chars = rhs_text.chars().collect::<Vec<_>>();
    let mut index = 0usize;
    let mut tokens = Vec::new();
    while index < chars.len() {
        let character = chars[index];
        if is_xml_space(character) {
            let start = index;
            while index < chars.len() && is_xml_space(chars[index]) {
                index += 1;
            }
            tokens.push(CllEbnfToken::Text {
                body: chars[start..index].iter().collect(),
            });
        } else if character == '\u{201c}' {
            let start = index;
            index += 1;
            while index < chars.len() && chars[index] != '\u{201d}' {
                index += 1;
            }
            if index < chars.len() {
                index += 1;
            }
            tokens.push(CllEbnfToken::Text {
                body: chars[start..index].iter().collect(),
            });
        } else if character == '/' {
            if let Some((body, symbol, next_index)) = parse_ebnf_elidable(&chars, index) {
                tokens.push(CllEbnfToken::ElidableTerminator {
                    body,
                    href: ebnf_symbol_href(&symbol),
                });
                index = next_index;
            } else {
                tokens.push(CllEbnfToken::Operator {
                    body: character.to_string(),
                });
                index += 1;
            }
        } else if index + 3 <= chars.len() && chars[index..index + 3] == ['.', '.', '.'] {
            tokens.push(CllEbnfToken::Operator {
                body: "...".to_owned(),
            });
            index += 3;
        } else if is_ebnf_boundary(character) {
            let body = character.to_string();
            if character == '#' {
                tokens.push(CllEbnfToken::Hash { body });
            } else {
                tokens.push(CllEbnfToken::Operator { body });
            }
            index += 1;
        } else if is_ebnf_identifier_char(character) {
            let start = index;
            while index < chars.len() && is_ebnf_identifier_char(chars[index]) {
                index += 1;
            }
            let body = chars[start..index].iter().collect::<String>();
            tokens.push(classify_ebnf_identifier(&body, defined_rules));
        } else {
            tokens.push(CllEbnfToken::Text {
                body: character.to_string(),
            });
            index += 1;
        }
    }
    tokens
}

#[requires(index < chars.len())]
#[ensures(true)]
fn parse_ebnf_elidable(chars: &[char], index: usize) -> Option<(String, String, usize)> {
    let mut cursor = index + 1;
    let symbol_start = cursor;
    while cursor < chars.len() && is_ebnf_identifier_char(chars[cursor]) {
        cursor += 1;
    }
    if cursor == symbol_start {
        return None;
    }
    let symbol = chars[symbol_start..cursor].iter().collect::<String>();
    if cursor < chars.len() && chars[cursor] == '/' {
        cursor += 1;
        return Some((chars[index..cursor].iter().collect(), symbol, cursor));
    }
    if cursor + 1 < chars.len() && chars[cursor] == '#' && chars[cursor + 1] == '/' {
        cursor += 2;
        return Some((chars[index..cursor].iter().collect(), symbol, cursor));
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn classify_ebnf_identifier(body: &str, defined_rules: &BTreeMap<String, String>) -> CllEbnfToken {
    if let Some(href) = ebnf_symbol_href(body) {
        return CllEbnfToken::Terminal {
            body: body.to_owned(),
            href: Some(href),
        };
    }
    if let Some(href) = defined_rules.get(body) {
        return CllEbnfToken::Nonterminal {
            body: body.to_owned(),
            href: Some(href.clone()),
        };
    }
    let letters = body
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<Vec<_>>();
    if !letters.is_empty()
        && letters
            .iter()
            .all(|character| !character.is_ascii_lowercase())
    {
        return CllEbnfToken::Terminal {
            body: body.to_owned(),
            href: ebnf_symbol_href(body),
        };
    }
    if letters
        .iter()
        .any(|character| character.is_ascii_lowercase())
    {
        return CllEbnfToken::Nonterminal {
            body: body.to_owned(),
            href: None,
        };
    }
    CllEbnfToken::Text {
        body: body.to_owned(),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn ebnf_symbol_href(symbol: &str) -> Option<String> {
    if let Some(section_id) = cll_import_metadata().ebnf_symbols.get(symbol) {
        return Some(section_href(section_id));
    }
    if symbol
        .chars()
        .any(|character| character.is_ascii_uppercase())
    {
        Some(format!("{}#{symbol}", section_href("section-index")))
    } else {
        None
    }
}

#[requires(true)]
#[ensures(true)]
fn is_ebnf_boundary(character: char) -> bool {
    matches!(character, '|' | '&' | '[' | ']' | '(' | ')' | '=' | '#')
}

#[requires(true)]
#[ensures(true)]
fn is_ebnf_identifier_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-' || character == '\''
}

#[requires(true)]
#[ensures(true)]
pub fn wrap_ebnf_choice_lines(tokens: &[CllEbnfToken]) -> Vec<Vec<CllEbnfToken>> {
    let mut lines = Vec::new();
    let mut current = Vec::new();
    let mut depth = 0usize;
    for token in tokens {
        if depth == 0 && matches!(token, CllEbnfToken::Operator { body } if body == "|") {
            current.push(token.clone());
            push_trimmed_ebnf_line(&mut lines, &mut current);
        } else {
            depth = next_ebnf_depth(depth, token);
            current.push(token.clone());
        }
    }
    push_trimmed_ebnf_line(&mut lines, &mut current);
    if lines.len() <= 1 {
        vec![tokens.to_vec()]
    } else {
        lines
    }
}

#[requires(true)]
#[ensures(current.is_empty())]
fn push_trimmed_ebnf_line(lines: &mut Vec<Vec<CllEbnfToken>>, current: &mut Vec<CllEbnfToken>) {
    let line = std::mem::take(current);
    let start = line
        .iter()
        .position(|token| !ebnf_token_is_whitespace(token))
        .unwrap_or(line.len());
    let end = line
        .iter()
        .rposition(|token| !ebnf_token_is_whitespace(token))
        .map(|index| index + 1)
        .unwrap_or(start);
    if start < end {
        lines.push(line[start..end].to_vec());
    }
}

#[requires(true)]
#[ensures(true)]
fn ebnf_token_is_whitespace(token: &CllEbnfToken) -> bool {
    matches!(token, CllEbnfToken::Text { body } if is_all_xml_space(body))
}

#[requires(true)]
#[ensures(true)]
fn next_ebnf_depth(depth: usize, token: &CllEbnfToken) -> usize {
    match token {
        CllEbnfToken::Operator { body } if body == "[" || body == "(" => depth + 1,
        CllEbnfToken::Operator { body } if body == "]" || body == ")" => depth.saturating_sub(1),
        _ => depth,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::embedded_cll_site;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn build_time_ebnf_rule_table_matches_imported_book() {
        #[cfg(feature = "site_access_probe")]
        let before_reads = crate::embedded_site_access_count();

        assert!(
            EMBEDDED_CLL_EBNF_RULES
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0),
            "build-time EBNF rule table must be strictly sorted by rule name"
        );
        assert!(
            ebnf_rule_location("not-a-book-rule").is_none(),
            "undefined EBNF rule must return None"
        );
        let free_location = ebnf_rule_location("free").expect("free rule exists");
        assert_eq!(free_location.section_id, "ebnf-free");
        assert_eq!(free_location.anchor_id, "ebnf-rule-free");

        #[cfg(feature = "site_access_probe")]
        assert_eq!(
            crate::embedded_site_access_count(),
            before_reads,
            "ebnf_rule_location must not read the embedded book"
        );

        let site = embedded_cll_site().expect("embedded CLL loads");
        let mut imported_rules = BTreeMap::<String, (String, String)>::new();
        for section in site.sections_by_id.values() {
            for block in &section.blocks {
                if let CllBlock::Ebnf { entries, .. } = block {
                    for entry in entries {
                        let previous = imported_rules.insert(
                            entry.rule_name.clone(),
                            (section.section_id.clone(), entry.anchor_id.clone()),
                        );
                        assert!(
                            previous.is_none(),
                            "duplicate imported EBNF rule {:?}",
                            entry.rule_name
                        );
                    }
                }
            }
        }

        let build_rules = EMBEDDED_CLL_EBNF_RULES
            .iter()
            .map(|&(rule, section_id, anchor_id)| {
                (
                    rule.to_owned(),
                    (section_id.to_owned(), anchor_id.to_owned()),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(build_rules, imported_rules);

        for (rule, (section_id, anchor_id)) in &imported_rules {
            let location = ebnf_rule_location(rule)
                .unwrap_or_else(|| panic!("build table missing imported rule {rule:?}"));
            assert_eq!(location.section_id, section_id);
            assert_eq!(location.anchor_id, anchor_id);
        }
    }
}
