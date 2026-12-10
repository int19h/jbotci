//! Pretty-tree writer-trace, rendered-text parser, complete damaged-field mapper, and leaf/span oracle.

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_syntax::RecoveredSyntaxParse;
use jbotci_syntax::generated_model::TextSyntax as StrictTextSyntax;

use super::grammar_trace::{
    IndependentGrammarTrace, LexicalConstructorSchema, TraceLeafKindData, TraceOwnerPositionData,
    display_name_for_schema, find_lexical_schema, find_syntax_field_by_index, find_syntax_schema,
    find_syntax_schemas_by_display_name, syntax_schema_has_single_primary,
};
use crate::budget::OutputBudget;
use crate::tree::provenance::{
    ProvenanceItemId, ProvenanceLeafId, ProvenanceLeafKind, ProvenanceLeafKindData,
    ProvenanceNodeId, ProvenanceNodeKindData, ProvenanceSlot, ProvenanceSlotData,
    TreeProvenanceTable, WriterLeafRole, WriterTraceEvent, WriterTraceEventData,
};
use crate::tree::{
    TreeValue, pretty_generated_model_tree_with_options,
    projected_generated_syntax_tree_value_with_provenance,
    projected_recovered_generated_model_tree_value_with_provenance,
    render_tree_value_with_writer_trace,
};
use crate::{GlyphStyle, TreeRenderOptions, pretty_recovered_syntax_tree_with_options};

/// Counts collected while auditing one rendered syntax tree.
#[invariant(
    *no_single_primary_nodes_checked <= *syntax_nodes_checked
        && *no_single_primary_lexical_nodes_checked <= *lexical_nodes_checked
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeOrderAuditStats {
    pub syntax_nodes_checked: usize,
    pub no_single_primary_nodes_checked: usize,
    pub lexical_nodes_checked: usize,
    pub no_single_primary_lexical_nodes_checked: usize,
    pub labelled_entries_mapped: usize,
    pub unlabelled_entries_mapped: usize,
    pub free_modifier_entries_mapped: usize,
    pub node_trailing_entries_mapped: usize,
    pub collapsed_steps_verified: usize,
    pub visible_leaves_checked: usize,
}

impl TreeOrderAuditStats {
    #[requires(true)]
    #[ensures(ret.syntax_nodes_checked == 0 && ret.no_single_primary_nodes_checked == 0)]
    pub fn zero() -> Self {
        new!(TreeOrderAuditStats {
            syntax_nodes_checked: 0,
            no_single_primary_nodes_checked: 0,
            lexical_nodes_checked: 0,
            no_single_primary_lexical_nodes_checked: 0,
            labelled_entries_mapped: 0,
            unlabelled_entries_mapped: 0,
            free_modifier_entries_mapped: 0,
            node_trailing_entries_mapped: 0,
            collapsed_steps_verified: 0,
            visible_leaves_checked: 0,
        })
    }
}

#[requires(true)]
#[ensures(stats.no_single_primary_nodes_checked <= stats.syntax_nodes_checked)]
fn update_tree_stats(
    stats: &mut TreeOrderAuditStats,
    update: impl FnOnce(&mut TreeOrderAuditStatsData),
) {
    let mut data = (*stats).into_data();
    update(&mut data);
    *stats = TreeOrderAuditStats::from_data(data);
}

/// Full end-to-end grammar-order audit for a recovered parse's pretty-tree rendering.
#[requires(!options.color && !options.show_refs)]
#[ensures(ret.as_ref().is_ok_and(|stats| stats.syntax_nodes_checked > 0) || ret.is_err())]
pub fn verify_tree_grammar_order(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
) -> Result<TreeOrderAuditStats, String> {
    let trace = IndependentGrammarTrace::build_recovered(recovered, source, options)?;
    let public_rendered = pretty_recovered_syntax_tree_with_options(recovered, source, options)
        .map_err(|err| format!("public recovered tree render failed: {err}"))?;

    let mut provenance = TreeProvenanceTable::new();
    let budget = OutputBudget::unlimited();
    let tree_value = if recovered.errors.is_empty() {
        let valid = recovered
            .parse_tree
            .as_ref()
            .clone()
            .try_into_valid()
            .map_err(|err| format!("clean recovered tree failed try_into_valid: {err:?}"))?;
        projected_generated_syntax_tree_value_with_provenance(
            &valid,
            source,
            options,
            &budget,
            &mut provenance,
        )
        .map_err(|err| format!("provenance strict tree projection failed: {err}"))?
    } else {
        projected_recovered_generated_model_tree_value_with_provenance(
            recovered,
            source,
            options,
            &budget,
            &mut provenance,
        )
        .map_err(|err| format!("provenance recovered tree projection failed: {err}"))?
    };

    verify_tree_value_against_trace(
        &tree_value,
        &provenance,
        &trace,
        Some(&public_rendered),
        options,
    )
}

/// Full end-to-end grammar-order audit for a strict syntax parse's pretty-tree rendering.
#[requires(!options.color && !options.show_refs)]
#[ensures(ret.as_ref().is_ok_and(|stats| stats.syntax_nodes_checked > 0) || ret.is_err())]
pub fn verify_strict_tree_grammar_order(
    strict: &StrictTextSyntax,
    source: &str,
    options: TreeRenderOptions,
) -> Result<TreeOrderAuditStats, String> {
    let trace = IndependentGrammarTrace::build_strict(strict, source, options)?;
    let public_rendered = pretty_generated_model_tree_with_options(strict, source, options)
        .map_err(|err| format!("public strict tree render failed: {err}"))?;

    let mut provenance = TreeProvenanceTable::new();
    let budget = OutputBudget::unlimited();
    let tree_value = projected_generated_syntax_tree_value_with_provenance(
        strict,
        source,
        options,
        &budget,
        &mut provenance,
    )
    .map_err(|err| format!("provenance strict tree projection failed: {err}"))?;

    verify_tree_value_against_trace(
        &tree_value,
        &provenance,
        &trace,
        Some(&public_rendered),
        options,
    )
}

/// Internal entry point also used by mutation tests that perturb `TreeValue` before rendering.
#[requires(!options.color && !options.show_refs)]
#[ensures(ret.as_ref().is_ok_and(|stats| stats.syntax_nodes_checked > 0) || ret.is_err())]
pub(crate) fn verify_tree_value_against_trace(
    tree_value: &TreeValue,
    provenance: &TreeProvenanceTable,
    trace: &IndependentGrammarTrace,
    expected_public_text: Option<&str>,
    options: TreeRenderOptions,
) -> Result<TreeOrderAuditStats, String> {
    let mut writer_trace = Vec::new();
    let rendered_text =
        render_tree_value_with_writer_trace(tree_value, options, None, &mut writer_trace);
    if let Some(public_text) = expected_public_text
        && rendered_text != public_text
    {
        return Err(format!(
            "traced tree rendering diverged from public tree output ({} vs {} bytes)",
            rendered_text.len(),
            public_text.len()
        ));
    }

    verify_rendered_and_traced_tree(&rendered_text, &writer_trace, provenance, trace, options)
}

/// Verify an already-rendered text string against its writer trace, provenance table, and grammar trace.
#[requires(!options.color && !options.show_refs)]
#[ensures(ret.as_ref().is_ok_and(|stats| stats.syntax_nodes_checked > 0) || ret.is_err())]
pub(crate) fn verify_rendered_and_traced_tree(
    rendered_text: &str,
    writer_trace: &[WriterTraceEvent],
    provenance: &TreeProvenanceTable,
    trace: &IndependentGrammarTrace,
    options: TreeRenderOptions,
) -> Result<TreeOrderAuditStats, String> {
    let parsed = parse_rendered_pretty_tree(rendered_text, options)?;
    verify_parsed_pretty_tree_schema_only(&parsed, options)?;

    let mut event_cursor = 0usize;
    let traced = bind_parsed_tree_to_writer_trace(&parsed, writer_trace, &mut event_cursor)?;
    if event_cursor != writer_trace.len() {
        return Err(format!(
            "writer trace had {} unconsumed trailing events after parsed root",
            writer_trace.len() - event_cursor
        ));
    }

    if provenance.nodes.is_empty() {
        return Err("provenance table recorded zero syntax nodes".to_owned());
    }

    let mut stats = TreeOrderAuditStats::zero();
    let root_node_id = provenance.nodes[0].id;
    verify_root_traced_value(&traced, root_node_id, provenance, &mut stats)?;
    verify_leaves_and_spans(
        &traced,
        writer_trace,
        provenance,
        trace,
        options,
        &mut stats,
    )?;
    Ok(stats)
}

/// Pure rendered-text schema & span verification (independent of writer trace), catching
/// raw-text field inversions such as `NumberSumti` `li, value, loho -> li, loho, value`.
#[requires(!options.color && !options.show_refs)]
#[ensures(true)]
pub fn verify_rendered_pretty_tree_text_schema(
    rendered_text: &str,
    options: TreeRenderOptions,
) -> Result<(), String> {
    let parsed = parse_rendered_pretty_tree(rendered_text, options)?;
    verify_parsed_pretty_tree_schema_only(&parsed, options)
}

/// One entry inside a parsed pretty-tree node `{ ... }`.
#[invariant(end_byte >= start_byte && label.as_ref().is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedPrettyTreeEntry {
    pub start_byte: usize,
    pub end_byte: usize,
    pub depth: usize,
    pub label: Option<String>,
    pub value: ParsedPrettyTreeValue,
}

/// Parsed AST of the rendered pretty-tree text.
#[invariant(::Node => !constructor.is_empty() && end_byte > start_byte && span.is_none_or(|(s, e)| s <= e))]
#[invariant(::Collection => end_byte > start_byte)]
#[invariant(::Leaf => !constructor.is_empty() && end_byte > start_byte && span.is_none_or(|(s, e)| s <= e))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParsedPrettyTreeValue {
    Node {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        constructor: String,
        span: Option<(usize, usize)>,
        entries: Vec<ParsedPrettyTreeEntry>,
    },
    Collection {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        items: Vec<ParsedPrettyTreeValue>,
    },
    Leaf {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        constructor: String,
        span: Option<(usize, usize)>,
        spelling: String,
    },
}

/// Entry bound 1-to-1 to its [`WriterTraceEvent::EnterEntry`] / [`WriterTraceEvent::ExitEntry`].
#[invariant(end_byte >= start_byte && label.as_ref().is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TracedPrettyTreeEntry {
    start_byte: usize,
    end_byte: usize,
    depth: usize,
    label: Option<String>,
    provenance_item: Option<ProvenanceItemId>,
    value: TracedPrettyTreeValue,
}

/// Parsed pretty-tree value bound 1-to-1 to [`WriterTraceEvent`]s.
#[invariant(::Node => !constructor.is_empty() && end_byte > start_byte)]
#[invariant(::Collection => end_byte > start_byte)]
#[invariant(::Leaf => !constructor.is_empty() && end_byte > start_byte)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum TracedPrettyTreeValue {
    Node {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        constructor: String,
        span: Option<(usize, usize)>,
        provenance_node: Option<ProvenanceNodeId>,
        entries: Vec<TracedPrettyTreeEntry>,
    },
    Collection {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        items: Vec<TracedPrettyTreeValue>,
    },
    Leaf {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        role: WriterLeafRole,
        constructor: String,
        span: Option<(usize, usize)>,
        spelling: String,
        provenance_leaf: Option<ProvenanceLeafId>,
    },
}

#[invariant(*cursor <= input.len())]
struct PrettyTreeParser<'a> {
    input: &'a str,
    cursor: usize,
    span_leader: &'static str,
}

impl<'a> PrettyTreeParser<'a> {
    #[requires(true)]
    #[ensures(ret.cursor == 0)]
    fn new(input: &'a str, glyphs: GlyphStyle) -> Self {
        new!(PrettyTreeParser {
            input,
            cursor: 0,
            span_leader: glyphs.span_leader(),
        })
    }

    #[requires(true)]
    #[ensures(ret <= self.input.len())]
    fn pos(&self) -> usize {
        self.cursor
    }

    #[requires(true)]
    #[ensures(true)]
    fn rest(&self) -> &'a str {
        &self.input[self.cursor..]
    }

    #[requires(delta <= self.input.len() - self.cursor)]
    #[ensures(self.cursor == old(self.cursor) + delta)]
    fn bump(&mut self, delta: usize) {
        let mut data = std::mem::replace(
            self,
            new!(PrettyTreeParser {
                input: "",
                cursor: 0,
                span_leader: "..",
            }),
        )
        .into_data();
        data.cursor += delta;
        *self = Self::from_data(data);
    }

    #[requires(true)]
    #[ensures(true)]
    fn skip_ws(&mut self) {
        let trimmed_len =
            self.rest().len() - self.rest().trim_start_matches([' ', '\n', '\r']).len();
        self.bump(trimmed_len);
    }

    #[requires(true)]
    #[ensures(true)]
    fn eat_char(&mut self, ch: char) -> bool {
        if self.rest().starts_with(ch) {
            self.bump(ch.len_utf8());
            true
        } else {
            false
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_ident(&mut self) -> Option<String> {
        let rest = self.rest();
        let mut end = 0usize;
        for (idx, ch) in rest.char_indices() {
            if idx == 0 {
                if !(ch.is_ascii_alphabetic() || ch == '_') {
                    return None;
                }
            } else if !(ch.is_ascii_alphanumeric() || ch == '_') {
                break;
            }
            end = idx + ch.len_utf8();
        }
        if end == 0 {
            return None;
        }
        let ident = rest[..end].to_owned();
        self.bump(end);
        Some(ident)
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_usize(&mut self) -> Result<usize, String> {
        let rest = self.rest();
        let digits_len = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            return Err(format!("expected integer at byte {}", self.pos()));
        }
        let digits = &rest[..digits_len];
        let val = digits
            .parse::<usize>()
            .map_err(|err| format!("invalid usize `{digits}` at byte {}: {err}", self.pos()))?;
        self.bump(digits_len);
        Ok(val)
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_optional_span(&mut self) -> Result<Option<(usize, usize)>, String> {
        if !self.rest().starts_with(" @[") {
            return Ok(None);
        }
        self.bump(3);
        let start = self.parse_usize()?;
        if !self.rest().starts_with(self.span_leader) {
            return Err(format!(
                "expected span leader {:?} at byte {}",
                self.span_leader,
                self.pos()
            ));
        }
        self.bump(self.span_leader.len());
        let end = self.parse_usize()?;
        if !self.eat_char(')') {
            return Err(format!("expected `)` closing span at byte {}", self.pos()));
        }
        if start > end {
            return Err(format!("inverted parsed span @{start}..{end}"));
        }
        Ok(Some((start, end)))
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_json_string(&mut self) -> Result<String, String> {
        let rest = self.rest();
        if !rest.starts_with('"') {
            return Err(format!("expected `\"` at byte {}", self.pos()));
        }
        let bytes = rest.as_bytes();
        let mut idx = 1usize;
        while idx < bytes.len() {
            if bytes[idx] == b'\\' {
                idx += 2;
                continue;
            }
            if bytes[idx] == b'"' {
                let raw_lit = &rest[..=idx];
                let decoded = serde_json::from_str::<String>(raw_lit).map_err(|err| {
                    format!("invalid JSON string literal at byte {}: {err}", self.pos())
                })?;
                self.bump(idx + 1);
                return Ok(decoded);
            }
            idx += 1;
        }
        Err(format!(
            "unterminated string literal at byte {}",
            self.pos()
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_value(&mut self, depth: usize) -> Result<ParsedPrettyTreeValue, String> {
        let start_byte = self.pos();
        if self.eat_char('[') {
            let mut items = Vec::new();
            loop {
                self.skip_ws();
                if self.eat_char(']') {
                    break;
                }
                let item = self.parse_value(depth + 1)?;
                items.push(item);
                let _ = self.eat_char(',');
            }
            let end_byte = self.pos();
            return Ok(new!(ParsedPrettyTreeValue::Collection {
                start_byte,
                end_byte,
                depth,
                items,
            }));
        }

        let Some(constructor) = self.parse_ident() else {
            return Err(format!(
                "expected constructor or `[` at byte {}, found {:?}",
                self.pos(),
                &self.rest()[..self.rest().len().min(24)]
            ));
        };
        let span = self.parse_optional_span()?;

        if self.rest().starts_with(" {") || self.rest().starts_with('{') {
            if self.rest().starts_with(" {") {
                self.bump(2);
            } else {
                self.bump(1);
            }
            let mut entries = Vec::new();
            loop {
                self.skip_ws();
                if self.eat_char('}') {
                    break;
                }
                let entry_start = self.pos();
                let saved = self.pos();
                let mut label = None;
                if let Some(candidate) = self.parse_ident() {
                    if self.eat_char(':') {
                        let _ = self.eat_char(' ');
                        label = Some(candidate);
                    } else {
                        // Rewind: this identifier is an unlabeled value constructor!
                        let rewind = self.pos() - saved;
                        let mut data = std::mem::replace(
                            self,
                            new!(PrettyTreeParser {
                                input: "",
                                cursor: 0,
                                span_leader: "..",
                            }),
                        )
                        .into_data();
                        data.cursor -= rewind;
                        *self = Self::from_data(data);
                    }
                }
                let value = self.parse_value(depth + 1)?;
                let _ = self.eat_char(',');
                let entry_end = self.pos();
                entries.push(new!(ParsedPrettyTreeEntry {
                    start_byte: entry_start,
                    end_byte: entry_end,
                    depth: depth + 1,
                    label,
                    value,
                }));
            }
            let end_byte = self.pos();
            return Ok(new!(ParsedPrettyTreeValue::Node {
                start_byte,
                end_byte,
                depth,
                constructor,
                span,
                entries,
            }));
        }

        if !self.eat_char(' ') {
            return Err(format!(
                "expected space before leaf string literal after `{constructor}` at byte {}",
                self.pos()
            ));
        }
        let spelling = self.parse_json_string()?;
        let end_byte = self.pos();
        Ok(new!(ParsedPrettyTreeValue::Leaf {
            start_byte,
            end_byte,
            depth,
            constructor,
            span,
            spelling,
        }))
    }
}

#[requires(!options.color && !options.show_refs)]
#[ensures(true)]
pub(crate) fn parse_rendered_pretty_tree(
    rendered_text: &str,
    options: TreeRenderOptions,
) -> Result<ParsedPrettyTreeValue, String> {
    let mut parser = PrettyTreeParser::new(rendered_text, options.glyphs);
    let value = parser.parse_value(0)?;
    if parser.pos() != rendered_text.len() {
        return Err(format!(
            "unconsumed trailing text in rendered pretty tree starting at byte {} of {}",
            parser.pos(),
            rendered_text.len()
        ));
    }
    Ok(value)
}

#[requires(true)]
#[ensures(true)]
fn bind_parsed_tree_to_writer_trace(
    parsed: &ParsedPrettyTreeValue,
    events: &[WriterTraceEvent],
    cursor: &mut usize,
) -> Result<TracedPrettyTreeValue, String> {
    match parsed.as_data() {
        data!(ParsedPrettyTreeValue::Node {
            start_byte,
            end_byte,
            depth,
            constructor,
            span,
            entries,
        }) => {
            let Some(enter_ev) = events.get(*cursor) else {
                return Err(format!(
                    "missing EnterNode writer event for `{constructor}`"
                ));
            };
            *cursor += 1;
            let provenance_node = match enter_ev.as_data() {
                data!(WriterTraceEvent::EnterNode {
                    byte_offset,
                    depth: ev_depth,
                    constructor: ev_ctor,
                    span: ev_span,
                    provenance_node,
                }) => {
                    if *byte_offset != *start_byte
                        || *ev_depth != *depth
                        || *ev_ctor != constructor.as_str()
                        || *ev_span != *span
                    {
                        return Err(format!(
                            "EnterNode mismatch: parsed ({constructor}, {start_byte}, depth={depth}, span={span:?}) vs trace ({ev_ctor}, {byte_offset}, depth={ev_depth}, span={ev_span:?})"
                        ));
                    }
                    *provenance_node
                }
                other => {
                    return Err(format!(
                        "expected EnterNode for `{constructor}`, found {other:?}"
                    ));
                }
            };

            let mut traced_entries = Vec::with_capacity(entries.len());
            for entry in entries {
                let Some(enter_entry_ev) = events.get(*cursor) else {
                    return Err("missing EnterEntry writer event".to_owned());
                };
                *cursor += 1;
                let provenance_item = match enter_entry_ev.as_data() {
                    data!(WriterTraceEvent::EnterEntry {
                        byte_offset,
                        depth: ev_depth,
                        label: ev_label,
                        provenance_item,
                    }) => {
                        if *byte_offset != entry.start_byte
                            || *ev_depth != entry.depth
                            || *ev_label != entry.label.as_deref()
                        {
                            return Err(format!(
                                "EnterEntry mismatch at byte {}: parsed label={:?} depth={} vs trace label={:?} byte={} depth={}",
                                entry.start_byte,
                                entry.label,
                                entry.depth,
                                ev_label,
                                byte_offset,
                                ev_depth
                            ));
                        }
                        *provenance_item
                    }
                    other => {
                        return Err(format!("expected EnterEntry, found {other:?}"));
                    }
                };

                let traced_val = bind_parsed_tree_to_writer_trace(&entry.value, events, cursor)?;

                let Some(exit_entry_ev) = events.get(*cursor) else {
                    return Err("missing ExitEntry writer event".to_owned());
                };
                *cursor += 1;
                match exit_entry_ev.as_data() {
                    data!(WriterTraceEvent::ExitEntry {
                        start_byte: ev_start,
                        end_byte: ev_end,
                        depth: ev_depth,
                    }) => {
                        if *ev_start != entry.start_byte
                            || *ev_end != entry.end_byte
                            || *ev_depth != entry.depth
                        {
                            return Err(format!(
                                "ExitEntry mismatch: parsed ({}..{}, depth={}) vs trace ({}..{}, depth={})",
                                entry.start_byte,
                                entry.end_byte,
                                entry.depth,
                                ev_start,
                                ev_end,
                                ev_depth
                            ));
                        }
                    }
                    other => return Err(format!("expected ExitEntry, found {other:?}")),
                }

                traced_entries.push(new!(TracedPrettyTreeEntry {
                    start_byte: entry.start_byte,
                    end_byte: entry.end_byte,
                    depth: entry.depth,
                    label: entry.label.clone(),
                    provenance_item,
                    value: traced_val,
                }));
            }

            let Some(exit_ev) = events.get(*cursor) else {
                return Err(format!("missing ExitNode writer event for `{constructor}`"));
            };
            *cursor += 1;
            match exit_ev.as_data() {
                data!(WriterTraceEvent::ExitNode {
                    start_byte: ev_start,
                    end_byte: ev_end,
                    depth: ev_depth,
                }) => {
                    if *ev_start != *start_byte || *ev_end != *end_byte || *ev_depth != *depth {
                        return Err(format!(
                            "ExitNode mismatch for `{constructor}`: parsed ({start_byte}..{end_byte}, depth={depth}) vs trace ({ev_start}..{ev_end}, depth={ev_depth})"
                        ));
                    }
                }
                other => return Err(format!("expected ExitNode, found {other:?}")),
            }

            Ok(new!(TracedPrettyTreeValue::Node {
                start_byte: *start_byte,
                end_byte: *end_byte,
                depth: *depth,
                constructor: constructor.clone(),
                span: *span,
                provenance_node,
                entries: traced_entries,
            }))
        }
        data!(ParsedPrettyTreeValue::Collection {
            start_byte,
            end_byte,
            depth,
            items,
        }) => {
            let Some(enter_ev) = events.get(*cursor) else {
                return Err("missing EnterCollection writer event".to_owned());
            };
            *cursor += 1;
            match enter_ev.as_data() {
                data!(WriterTraceEvent::EnterCollection {
                    byte_offset,
                    depth: ev_depth,
                }) => {
                    if *byte_offset != *start_byte || *ev_depth != *depth {
                        return Err(format!(
                            "EnterCollection mismatch: parsed ({start_byte}, depth={depth}) vs trace ({byte_offset}, depth={ev_depth})"
                        ));
                    }
                }
                other => return Err(format!("expected EnterCollection, found {other:?}")),
            }

            let mut traced_items = Vec::with_capacity(items.len());
            for item in items {
                traced_items.push(bind_parsed_tree_to_writer_trace(item, events, cursor)?);
            }

            let Some(exit_ev) = events.get(*cursor) else {
                return Err("missing ExitCollection writer event".to_owned());
            };
            *cursor += 1;
            match exit_ev.as_data() {
                data!(WriterTraceEvent::ExitCollection {
                    start_byte: ev_start,
                    end_byte: ev_end,
                    depth: ev_depth,
                }) => {
                    if *ev_start != *start_byte || *ev_end != *end_byte || *ev_depth != *depth {
                        return Err(format!(
                            "ExitCollection mismatch: parsed ({start_byte}..{end_byte}, depth={depth}) vs trace ({ev_start}..{ev_end}, depth={ev_depth})"
                        ));
                    }
                }
                other => return Err(format!("expected ExitCollection, found {other:?}")),
            }

            Ok(new!(TracedPrettyTreeValue::Collection {
                start_byte: *start_byte,
                end_byte: *end_byte,
                depth: *depth,
                items: traced_items,
            }))
        }
        data!(ParsedPrettyTreeValue::Leaf {
            start_byte,
            end_byte,
            depth,
            constructor,
            span,
            spelling,
        }) => {
            let Some(leaf_ev) = events.get(*cursor) else {
                return Err(format!("missing Leaf writer event for `{constructor}`"));
            };
            *cursor += 1;
            match leaf_ev.as_data() {
                data!(WriterTraceEvent::Leaf {
                    start_byte: ev_start,
                    end_byte: ev_end,
                    depth: ev_depth,
                    role,
                    constructor: ev_ctor,
                    spelling: ev_spelling,
                    span: ev_span,
                    provenance_leaf,
                }) => {
                    if *ev_start != *start_byte
                        || *ev_end != *end_byte
                        || *ev_depth != *depth
                        || *ev_ctor != constructor.as_str()
                        || ev_spelling != spelling
                        || *ev_span != *span
                    {
                        return Err(format!(
                            "Leaf mismatch: parsed ({constructor} {spelling:?} @{span:?} {start_byte}..{end_byte} d={depth}) vs trace ({ev_ctor} {ev_spelling:?} @{ev_span:?} {ev_start}..{ev_end} d={ev_depth})"
                        ));
                    }
                    Ok(new!(TracedPrettyTreeValue::Leaf {
                        start_byte: *start_byte,
                        end_byte: *end_byte,
                        depth: *depth,
                        role: *role,
                        constructor: constructor.clone(),
                        span: *span,
                        spelling: spelling.clone(),
                        provenance_leaf: *provenance_leaf,
                    }))
                }
                other => Err(format!("expected Leaf writer event, found {other:?}")),
            }
        }
    }
}

/// Relative grammar order path from a surviving ancestor node down to one frontier child/leaf.
type OrderStepKey = (usize, (u8, usize, u8, usize, usize));

/// Frontier anchor beneath a node's entry.
#[invariant(!slots_from_ancestor.is_empty() && !order_path.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FrontierAnchor {
    slots_from_ancestor: Vec<ProvenanceSlot>,
    order_path: Vec<OrderStepKey>,
}

#[requires(true)]
#[ensures(true)]
fn slot_chain_to_ancestor(
    mut leaf_or_child_slot: ProvenanceSlot,
    ancestor_node: ProvenanceNodeId,
    provenance: &TreeProvenanceTable,
) -> Result<Vec<ProvenanceSlot>, String> {
    let mut rev_slots = vec![leaf_or_child_slot];
    let mut current_owner = leaf_or_child_slot.owner_node();
    let mut guard = 0usize;
    while current_owner != ancestor_node {
        guard += 1;
        if guard > provenance.nodes.len() + 1 {
            return Err("cycle detected in provenance node parent links".to_owned());
        }
        let rec = provenance.node(current_owner);
        let Some(enclosing) = rec.enclosing_slot else {
            return Err(format!(
                "provenance item owned by {:?} ({:?}) is not a descendant of enclosing rendered node {:?} ({:?})",
                current_owner,
                rec.kind,
                ancestor_node,
                provenance.node(ancestor_node).kind
            ));
        };
        leaf_or_child_slot = enclosing;
        rev_slots.push(leaf_or_child_slot);
        current_owner = leaf_or_child_slot.owner_node();
    }
    rev_slots.reverse();
    Ok(rev_slots)
}

#[requires(true)]
#[ensures(true)]
fn validate_slot_against_node_schema(
    slot: ProvenanceSlot,
    provenance: &TreeProvenanceTable,
) -> Result<(), String> {
    let owner_rec = provenance.node(slot.owner_node());
    match (owner_rec.kind.as_data(), slot.as_data()) {
        (
            data!(ProvenanceNodeKind::Syntax {
                raw_constructor,
                ..
            }),
            data!(ProvenanceSlot::SyntaxFieldPrefix {
                raw_constructor: slot_ctor,
                field_index,
                field_name,
                primary,
                ..
            })
            | data!(ProvenanceSlot::SyntaxFieldPayload {
                raw_constructor: slot_ctor,
                field_index,
                field_name,
                primary,
                ..
            })
            | data!(ProvenanceSlot::SyntaxFieldElided {
                raw_constructor: slot_ctor,
                field_index,
                field_name,
                primary,
                ..
            }),
        ) => {
            if *raw_constructor != *slot_ctor {
                return Err(format!(
                    "slot constructor `{slot_ctor}` mismatched owner node `{raw_constructor}`"
                ));
            }
            let schema = find_syntax_schema(raw_constructor).ok_or_else(|| {
                format!("unknown syntax constructor `{raw_constructor}` in provenance")
            })?;
            let field_schema =
                find_syntax_field_by_index(schema, *field_index).ok_or_else(|| {
                    format!("undeclared field index {field_index} on `{raw_constructor}`")
                })?;
            let expected_name = (!field_schema.positional).then_some(field_schema.name);
            if *field_name != expected_name || *primary != field_schema.primary {
                return Err(format!(
                    "field metadata mismatch on `{raw_constructor}`[{field_index}]: got ({field_name:?}, primary={primary}), expected ({expected_name:?}, primary={})",
                    field_schema.primary
                ));
            }
            Ok(())
        }
        (
            data!(ProvenanceNodeKind::Syntax {
                raw_constructor,
                ..
            }),
            data!(ProvenanceSlot::SyntaxFreeModifiers {
                raw_constructor: slot_ctor,
                field_index,
                field_name,
                primary,
                ..
            }),
        ) => {
            if *raw_constructor != *slot_ctor {
                return Err(format!(
                    "free_modifiers slot constructor `{slot_ctor}` mismatched owner `{raw_constructor}`"
                ));
            }
            let schema = find_syntax_schema(raw_constructor).ok_or_else(|| {
                format!("unknown syntax constructor `{raw_constructor}` in provenance")
            })?;
            let field_schema =
                find_syntax_field_by_index(schema, *field_index).ok_or_else(|| {
                    format!("undeclared field index {field_index} on `{raw_constructor}`")
                })?;
            if !field_schema.has_with_free_modifiers {
                return Err(format!(
                    "`{raw_constructor}` field `{}` has no WithFreeModifiers in schema",
                    field_schema.name
                ));
            }
            let expected_name = (!field_schema.positional).then_some(field_schema.name);
            if *field_name != expected_name || *primary != field_schema.primary {
                return Err(format!(
                    "free_modifiers outer field metadata mismatch on `{raw_constructor}`[{field_index}]"
                ));
            }
            Ok(())
        }
        (
            data!(ProvenanceNodeKind::Syntax {
                raw_constructor,
                ..
            }),
            data!(ProvenanceSlot::SyntaxNodeTrailing {
                raw_constructor: slot_ctor,
                ..
            }),
        ) => {
            if *raw_constructor != *slot_ctor {
                return Err(format!(
                    "trailing slot constructor `{slot_ctor}` mismatched owner `{raw_constructor}`"
                ));
            }
            if find_syntax_schema(raw_constructor).is_none() {
                return Err(format!(
                    "unknown syntax constructor `{raw_constructor}` on trailing slot"
                ));
            }
            Ok(())
        }
        (
            data!(ProvenanceNodeKind::Lexical { constructor }),
            data!(ProvenanceSlot::LexicalField {
                constructor: slot_ctor,
                field_index,
                field_name,
                primary,
                ..
            }),
        ) => {
            if *constructor != *slot_ctor {
                return Err(format!(
                    "lexical slot constructor `{slot_ctor}` mismatched owner `{constructor}`"
                ));
            }
            let schema = find_lexical_schema(constructor).ok_or_else(|| {
                format!("unknown lexical constructor `{constructor}` in provenance")
            })?;
            let field_schema = schema
                .fields
                .iter()
                .find(|f| f.field_index == *field_index)
                .ok_or_else(|| {
                    format!("undeclared lexical field index {field_index} on `{constructor}`")
                })?;
            if *field_name != field_schema.field_name || *primary != field_schema.primary {
                return Err(format!(
                    "lexical field metadata mismatch on `{constructor}`[{field_index}]"
                ));
            }
            Ok(())
        }
        (node_kind, slot_kind) => Err(format!(
            "incompatible node kind {node_kind:?} and slot kind {slot_kind:?}"
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn first_inner_slot_key_of_node(
    node_id: ProvenanceNodeId,
    entries: &[TracedPrettyTreeEntry],
    provenance: &TreeProvenanceTable,
) -> Option<OrderStepKey> {
    for entry in entries {
        if let Some(item_id) = entry.provenance_item
            && let Some(first_slot) = provenance.item(item_id).steps.first()
            && first_slot.owner_node() == node_id
        {
            return Some((node_id.index(), first_slot.intra_node_order_key()));
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn collect_frontier_anchors_and_recurse(
    value: &TracedPrettyTreeValue,
    ancestor_node: ProvenanceNodeId,
    provenance: &TreeProvenanceTable,
    anchors: &mut Vec<FrontierAnchor>,
    stats: &mut TreeOrderAuditStats,
) -> Result<(), String> {
    match value.as_data() {
        data!(TracedPrettyTreeValue::Node {
            constructor,
            provenance_node,
            entries,
            ..
        }) => {
            let child_id = provenance_node.ok_or_else(|| {
                format!("rendered node `{constructor}` is missing provenance_node")
            })?;
            let child_rec = provenance.node(child_id);
            let enclosing = child_rec.enclosing_slot.ok_or_else(|| {
                format!("non-root rendered node `{constructor}` has no enclosing provenance slot")
            })?;
            let slots = slot_chain_to_ancestor(enclosing, ancestor_node, provenance)?;
            for (idx, slot) in slots.iter().copied().enumerate() {
                validate_slot_against_node_schema(slot, provenance)?;
                if idx > 0 {
                    update_tree_stats(stats, |d| d.collapsed_steps_verified += 1);
                }
            }
            let mut order_path: Vec<OrderStepKey> = slots
                .iter()
                .map(|s| (s.owner_node().index(), s.intra_node_order_key()))
                .collect();
            // Disambiguate prefix vs suffix halves of a split chain-link node that shares `child_id`.
            if let Some(inner_key) = first_inner_slot_key_of_node(child_id, entries, provenance) {
                order_path.push(inner_key);
            }
            anchors.push(new!(FrontierAnchor {
                slots_from_ancestor: slots,
                order_path,
            }));
            verify_traced_node(child_id, constructor, entries, provenance, stats)?;
            Ok(())
        }
        data!(TracedPrettyTreeValue::Collection { items, .. }) => {
            if items.is_empty() {
                return Err("rendered pretty tree contained an empty `[ ]` collection".to_owned());
            }
            for item in items {
                collect_frontier_anchors_and_recurse(
                    item,
                    ancestor_node,
                    provenance,
                    anchors,
                    stats,
                )?;
            }
            Ok(())
        }
        data!(TracedPrettyTreeValue::Leaf {
            constructor,
            provenance_leaf,
            ..
        }) => {
            let leaf_id = provenance_leaf.ok_or_else(|| {
                format!("rendered leaf `{constructor}` is missing provenance_leaf")
            })?;
            let leaf_rec = provenance.leaf(leaf_id);
            let slots = slot_chain_to_ancestor(leaf_rec.enclosing_slot, ancestor_node, provenance)?;
            for (idx, slot) in slots.iter().copied().enumerate() {
                validate_slot_against_node_schema(slot, provenance)?;
                if idx > 0 {
                    update_tree_stats(stats, |d| d.collapsed_steps_verified += 1);
                }
            }
            let order_path: Vec<OrderStepKey> = slots
                .iter()
                .map(|s| (s.owner_node().index(), s.intra_node_order_key()))
                .collect();
            anchors.push(new!(FrontierAnchor {
                slots_from_ancestor: slots,
                order_path,
            }));
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn verify_root_traced_value(
    root: &TracedPrettyTreeValue,
    root_node_id: ProvenanceNodeId,
    provenance: &TreeProvenanceTable,
    stats: &mut TreeOrderAuditStats,
) -> Result<(), String> {
    if let data!(TracedPrettyTreeValue::Node {
        constructor,
        provenance_node: Some(node_id),
        entries,
        ..
    }) = root.as_data()
        && *node_id == root_node_id
    {
        return verify_traced_node(root_node_id, constructor, entries, provenance, stats);
    }

    // Root `TextSyntax` collapsed into its single entry or top-level collection.
    record_node_denominator(root_node_id, None, provenance, stats)?;
    let mut anchors = Vec::new();
    collect_frontier_anchors_and_recurse(root, root_node_id, provenance, &mut anchors, stats)?;
    verify_strictly_increasing_anchors(root_node_id, &anchors, provenance)
}

#[requires(true)]
#[ensures(true)]
fn record_node_denominator(
    node_id: ProvenanceNodeId,
    expected_display_ctor: Option<&str>,
    provenance: &TreeProvenanceTable,
    stats: &mut TreeOrderAuditStats,
) -> Result<(), String> {
    let rec = provenance.node(node_id);
    match rec.kind.as_data() {
        data!(ProvenanceNodeKind::Syntax {
            raw_constructor,
            display_constructor,
        }) => {
            let schema = find_syntax_schema(raw_constructor)
                .ok_or_else(|| format!("missing schema for syntax node `{raw_constructor}`"))?;
            if let Some(actual_display) = expected_display_ctor {
                let allowed = *display_constructor == actual_display
                    || (*display_constructor == "TextBody" && actual_display == "Text")
                    || display_name_for_schema(schema) == actual_display;
                if !allowed {
                    return Err(format!(
                        "rendered constructor `{actual_display}` disagreed with provenance `{raw_constructor}` (`{display_constructor}`)"
                    ));
                }
            }
            update_tree_stats(stats, |d| {
                d.syntax_nodes_checked += 1;
                if !syntax_schema_has_single_primary(schema) {
                    d.no_single_primary_nodes_checked += 1;
                }
            });
            Ok(())
        }
        data!(ProvenanceNodeKind::Lexical { constructor }) => {
            let schema = find_lexical_schema(constructor)
                .ok_or_else(|| format!("missing schema for lexical node `{constructor}`"))?;
            if let Some(actual_display) = expected_display_ctor
                && *constructor != actual_display
            {
                return Err(format!(
                    "rendered lexical constructor `{actual_display}` disagreed with provenance `{constructor}`"
                ));
            }
            let single_primary = schema.fields.iter().filter(|f| f.primary).count() == 1;
            update_tree_stats(stats, |d| {
                d.lexical_nodes_checked += 1;
                if !single_primary {
                    d.no_single_primary_lexical_nodes_checked += 1;
                }
            });
            Ok(())
        }
    }
}

#[requires(!display_constructor.is_empty())]
#[ensures(true)]
fn verify_traced_node(
    node_id: ProvenanceNodeId,
    display_constructor: &str,
    entries: &[TracedPrettyTreeEntry],
    provenance: &TreeProvenanceTable,
    stats: &mut TreeOrderAuditStats,
) -> Result<(), String> {
    record_node_denominator(node_id, Some(display_constructor), provenance, stats)?;

    let mut all_anchors = Vec::new();
    let mut seen_payload_fields_at_node = Vec::<usize>::new();
    let mut seen_scalar_payload_fields = Vec::<usize>::new();
    let mut seen_elided_fields = Vec::<usize>::new();

    for (entry_idx, entry) in entries.iter().enumerate() {
        let Some(item_id) = entry.provenance_item else {
            return Err(format!(
                "entry #{entry_idx} (label={:?}) in `{display_constructor}` is missing provenance_item",
                entry.label
            ));
        };
        let item_steps = &provenance.item(item_id).steps;
        let first_item_slot = item_steps[0];
        if first_item_slot.owner_node() != node_id {
            return Err(format!(
                "entry #{entry_idx} (label={:?}) in `{display_constructor}` has provenance_item owned by {:?} instead of {:?}",
                entry.label,
                first_item_slot.owner_node(),
                node_id
            ));
        }

        let start_anchor_idx = all_anchors.len();
        collect_frontier_anchors_and_recurse(
            &entry.value,
            node_id,
            provenance,
            &mut all_anchors,
            stats,
        )?;
        let entry_anchors = &all_anchors[start_anchor_idx..];
        if entry_anchors.is_empty() {
            return Err(format!(
                "entry #{entry_idx} in `{display_constructor}` produced zero frontier anchors"
            ));
        }

        // Verify label vs direct slot on EVERY frontier anchor of this entry (preventing a
        // collection entry from smuggling an item from another field after `entry_anchors[0]`).
        for (anchor_idx, anchor) in entry_anchors.iter().enumerate() {
            verify_entry_label_matches_slot(
                display_constructor,
                entry.label.as_deref(),
                anchor.slots_from_ancestor[0],
                first_item_slot,
                &seen_payload_fields_at_node,
                anchor_idx == 0,
                stats,
            )?;
        }

        for anchor in entry_anchors {
            let s0 = anchor.slots_from_ancestor[0];
            match s0.as_data() {
                data!(ProvenanceSlot::SyntaxFieldPayload {
                    raw_constructor,
                    field_index,
                    ..
                }) => {
                    if !seen_payload_fields_at_node.contains(field_index) {
                        seen_payload_fields_at_node.push(*field_index);
                    }
                    // Scalar non-sequence syntax field payload cannot repeat unless split around free_modifiers
                    // or lexical sub-leaves of one token; check non-duplicate scalar elided slots separately.
                    let _ = raw_constructor;
                }
                data!(ProvenanceSlot::SyntaxFieldElided { field_index, .. }) => {
                    if seen_elided_fields.contains(field_index) {
                        return Err(format!(
                            "duplicate elided terminator field index {field_index} on `{display_constructor}`"
                        ));
                    }
                    seen_elided_fields.push(*field_index);
                }
                data!(ProvenanceSlot::LexicalField {
                    constructor,
                    field_index,
                    ..
                }) => {
                    if let Some(lex_schema) = find_lexical_schema(constructor)
                        && let Some(f) = lex_schema
                            .fields
                            .iter()
                            .find(|f| f.field_index == *field_index)
                        && !f.is_sequence
                        && anchor.slots_from_ancestor.len() == 1
                    {
                        if seen_scalar_payload_fields.contains(field_index) {
                            return Err(format!(
                                "duplicate scalar lexical field `{:?}`[{field_index}] on `{display_constructor}`",
                                f.field_name
                            ));
                        }
                        seen_scalar_payload_fields.push(*field_index);
                    }
                }
                _ => {}
            }
        }
    }

    verify_strictly_increasing_anchors(node_id, &all_anchors, provenance)
}

#[requires(!display_constructor.is_empty())]
#[ensures(true)]
fn verify_entry_label_matches_slot(
    display_constructor: &str,
    label: Option<&str>,
    anchor_slot0: ProvenanceSlot,
    item_slot0: ProvenanceSlot,
    seen_payload_fields_at_node: &[usize],
    count_entry_stat: bool,
    stats: &mut TreeOrderAuditStats,
) -> Result<(), String> {
    match label {
        Some("free_modifiers")
            if matches!(
                anchor_slot0.as_data(),
                data!(ProvenanceSlot::SyntaxFreeModifiers { .. })
            ) =>
        {
            let data!(ProvenanceSlot::SyntaxFreeModifiers { field_index, .. }) =
                anchor_slot0.as_data()
            else {
                unreachable!();
            };
            if !matches!(
                item_slot0.as_data(),
                data!(ProvenanceSlot::SyntaxFreeModifiers {
                    field_index: item_f,
                    ..
                }) if *item_f == *field_index
            ) {
                return Err(format!(
                    "`free_modifiers` entry in `{display_constructor}` disagreed between item slot {item_slot0:?} and anchor slot {anchor_slot0:?}"
                ));
            }
            if !seen_payload_fields_at_node.contains(field_index) {
                return Err(format!(
                    "`free_modifiers` entry for field #{field_index} in `{display_constructor}` preceded its owning marker payload"
                ));
            }
            if count_entry_stat {
                update_tree_stats(stats, |d| {
                    d.free_modifier_entries_mapped += 1;
                    d.labelled_entries_mapped += 1;
                });
            }
            Ok(())
        }
        Some(actual_label) => {
            let (slot_field_index, slot_name, slot_primary) = match anchor_slot0.as_data() {
                data!(ProvenanceSlot::SyntaxFieldPrefix {
                    field_index,
                    field_name,
                    primary,
                    ..
                })
                | data!(ProvenanceSlot::SyntaxFieldPayload {
                    field_index,
                    field_name,
                    primary,
                    ..
                })
                | data!(ProvenanceSlot::SyntaxFieldElided {
                    field_index,
                    field_name,
                    primary,
                    ..
                })
                | data!(ProvenanceSlot::LexicalField {
                    field_index,
                    field_name,
                    primary,
                    ..
                }) => (*field_index, *field_name, *primary),
                other => {
                    return Err(format!(
                        "labelled entry `{actual_label}` in `{display_constructor}` mapped to incompatible slot {other:?}"
                    ));
                }
            };
            if slot_primary || slot_name != Some(actual_label) {
                return Err(format!(
                    "labelled entry `{actual_label}` in `{display_constructor}` mapped to slot (index={slot_field_index}, name={slot_name:?}, primary={slot_primary})"
                ));
            }
            if item_slot0.intra_node_order_key().1 != slot_field_index {
                return Err(format!(
                    "labelled entry `{actual_label}` in `{display_constructor}` item field index {} != anchor field index {slot_field_index}",
                    item_slot0.intra_node_order_key().1
                ));
            }
            if count_entry_stat {
                update_tree_stats(stats, |d| d.labelled_entries_mapped += 1);
            }
            Ok(())
        }
        None => match anchor_slot0.as_data() {
            data!(ProvenanceSlot::SyntaxNodeTrailing { trailing_index, .. }) => {
                if !matches!(
                    item_slot0.as_data(),
                    data!(ProvenanceSlot::SyntaxNodeTrailing {
                        trailing_index: item_t,
                        ..
                    }) if *item_t == *trailing_index
                ) {
                    return Err(format!(
                        "unlabelled trailing entry in `{display_constructor}` disagreed between item slot {item_slot0:?} and anchor slot {anchor_slot0:?}"
                    ));
                }
                if count_entry_stat {
                    update_tree_stats(stats, |d| {
                        d.node_trailing_entries_mapped += 1;
                        d.unlabelled_entries_mapped += 1;
                    });
                }
                Ok(())
            }
            data!(ProvenanceSlot::SyntaxFieldPrefix {
                field_index,
                field_name,
                primary,
                ..
            })
            | data!(ProvenanceSlot::SyntaxFieldPayload {
                field_index,
                field_name,
                primary,
                ..
            })
            | data!(ProvenanceSlot::SyntaxFieldElided {
                field_index,
                field_name,
                primary,
                ..
            })
            | data!(ProvenanceSlot::LexicalField {
                field_index,
                field_name,
                primary,
                ..
            }) => {
                if !*primary && field_name.is_some() {
                    return Err(format!(
                        "unlabelled entry in `{display_constructor}` mapped to named non-primary field {field_name:?} (index {field_index})"
                    ));
                }
                if item_slot0.intra_node_order_key().1 != *field_index {
                    return Err(format!(
                        "unlabelled entry in `{display_constructor}` item field index {} != anchor field index {field_index}",
                        item_slot0.intra_node_order_key().1
                    ));
                }
                if count_entry_stat {
                    update_tree_stats(stats, |d| d.unlabelled_entries_mapped += 1);
                }
                Ok(())
            }
            data!(ProvenanceSlot::SyntaxFreeModifiers { .. }) => Err(format!(
                "unlabelled entry in `{display_constructor}` mapped to SyntaxFreeModifiers without `free_modifiers:` label"
            )),
        },
    }
}

#[requires(true)]
#[ensures(true)]
fn verify_strictly_increasing_anchors(
    node_id: ProvenanceNodeId,
    anchors: &[FrontierAnchor],
    provenance: &TreeProvenanceTable,
) -> Result<(), String> {
    for pair in anchors.windows(2) {
        let prev = &pair[0];
        let curr = &pair[1];
        if prev.order_path >= curr.order_path {
            return Err(format!(
                "grammar order inversion inside node {:?} ({:?}): {:?} ({:?}) followed by {:?} ({:?})",
                node_id,
                provenance.node(node_id).kind,
                prev.order_path,
                prev.slots_from_ancestor,
                curr.order_path,
                curr.slots_from_ancestor,
            ));
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn verify_leaves_and_spans(
    traced: &TracedPrettyTreeValue,
    writer_trace: &[WriterTraceEvent],
    provenance: &TreeProvenanceTable,
    trace: &IndependentGrammarTrace,
    options: TreeRenderOptions,
    stats: &mut TreeOrderAuditStats,
) -> Result<(), String> {
    let expected_leaves = trace.visible_tree_leaves(options.show_elided);
    let actual_leaf_events: Vec<_> = writer_trace
        .iter()
        .filter_map(|ev| match ev.as_data() {
            data!(WriterTraceEvent::Leaf {
                role,
                constructor,
                spelling,
                span,
                provenance_leaf,
                ..
            }) => Some((
                *role,
                *constructor,
                spelling.as_str(),
                *span,
                *provenance_leaf,
            )),
            _ => None,
        })
        .collect();

    if actual_leaf_events.len() != expected_leaves.len() {
        return Err(format!(
            "visible leaf count mismatch: writer emitted {} leaves, independent grammar trace expected {}",
            actual_leaf_events.len(),
            expected_leaves.len()
        ));
    }

    let mut running_char_end: Option<usize> = None;
    let mut prev_leaf_id_index: Option<usize> = None;

    for (idx, (&(role, ctor, spelling, actual_span, prov_leaf_opt), expected_leaf)) in
        actual_leaf_events.iter().zip(&expected_leaves).enumerate()
    {
        let prov_leaf_id = prov_leaf_opt.ok_or_else(|| {
            format!("emitted leaf #{idx} (`{ctor}` {spelling:?}) is missing provenance_leaf")
        })?;
        if let Some(prev_idx) = prev_leaf_id_index
            && prov_leaf_id.index() <= prev_idx
        {
            return Err(format!(
                "leaf occurrence identity inversion at visible leaf #{idx} (`{ctor}` {spelling:?}): provenance_leaf {} followed {}",
                prov_leaf_id.index(),
                prev_idx
            ));
        }
        prev_leaf_id_index = Some(prov_leaf_id.index());

        let prov_leaf_rec = provenance.leaf(prov_leaf_id);
        verify_trace_position_matches_provenance_leaf(
            idx,
            expected_leaf,
            prov_leaf_rec.enclosing_slot,
            &prov_leaf_rec.kind,
            provenance,
        )?;

        let expected_span = match expected_leaf.kind.as_data() {
            data!(TraceLeafKind::Word {
                word_constructor,
                rendered_phonemes,
                char_span,
                ..
            }) => {
                if role != WriterLeafRole::NormalWord
                    || ctor != *word_constructor
                    || spelling != rendered_phonemes
                {
                    return Err(format!(
                        "visible leaf #{idx} mismatch: got ({role:?}, {ctor}, {spelling:?}), expected NormalWord ({word_constructor}, {rendered_phonemes:?})"
                    ));
                }
                running_char_end = Some(char_span.1);
                options.show_spans.then_some(*char_span)
            }
            data!(TraceLeafKind::Verbatim {
                trimmed_text,
                char_span,
                ..
            }) => {
                if role != WriterLeafRole::Verbatim
                    || ctor != "Verbatim"
                    || spelling != trimmed_text
                {
                    return Err(format!(
                        "visible verbatim leaf #{idx} mismatch: got ({role:?}, {ctor}, {spelling:?}), expected Verbatim {trimmed_text:?}"
                    ));
                }
                running_char_end = Some(char_span.1);
                options.show_spans.then_some(*char_span)
            }
            data!(TraceLeafKind::Error {
                text,
                char_span,
                ..
            }) => {
                if role != WriterLeafRole::Error || ctor != "Error" || spelling != text {
                    return Err(format!(
                        "visible error leaf #{idx} mismatch: got ({role:?}, {ctor}, {spelling:?}), expected Error {text:?}"
                    ));
                }
                running_char_end = running_char_end.max(Some(char_span.1));
                options.show_spans.then_some(*char_span)
            }
            data!(TraceLeafKind::Elided {
                rendered_phonemes,
                ..
            }) => {
                if role != WriterLeafRole::ElidedWord
                    || ctor != "Cmavo"
                    || spelling != rendered_phonemes
                {
                    return Err(format!(
                        "visible elided leaf #{idx} mismatch: got ({role:?}, {ctor}, {spelling:?}), expected ElidedWord Cmavo {rendered_phonemes:?}"
                    ));
                }
                options
                    .show_spans
                    .then(|| running_char_end.map(|end| (end, end)))
                    .flatten()
            }
        };

        if actual_span != expected_span {
            return Err(format!(
                "visible leaf #{idx} (`{ctor}` {spelling:?}) span mismatch: rendered {actual_span:?}, expected {expected_span:?}"
            ));
        }
        update_tree_stats(stats, |d| d.visible_leaves_checked += 1);
    }

    if options.show_spans {
        let _ = verify_traced_node_span_hulls(traced)?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn verify_trace_position_matches_provenance_leaf(
    leaf_idx: usize,
    expected: &super::grammar_trace::TraceLeafRecord,
    prov_slot: ProvenanceSlot,
    prov_kind: &ProvenanceLeafKind,
    provenance: &TreeProvenanceTable,
) -> Result<(), String> {
    // Walk up any Lexical nodes in `provenance` to reach the enclosing Syntax slot.
    let mut syntax_slot = prov_slot;
    let mut guard = 0usize;
    while matches!(
        syntax_slot.as_data(),
        data!(ProvenanceSlot::LexicalField { .. })
    ) {
        guard += 1;
        if guard > provenance.nodes.len() + 1 {
            return Err("cycle in lexical provenance chain".to_owned());
        }
        let owner = provenance.node(syntax_slot.owner_node());
        syntax_slot = owner
            .enclosing_slot
            .ok_or_else(|| format!("lexical node {:?} had no enclosing syntax slot", owner.kind))?;
    }

    match (expected.position.as_data(), syntax_slot.as_data()) {
        (
            data!(TraceOwnerPosition::FieldPrefix {
                field_index: ef,
                prefix_index: ep,
                ..
            }),
            data!(ProvenanceSlot::SyntaxFieldPrefix {
                raw_constructor,
                field_index: af,
                prefix_index: ap,
                ..
            }),
        ) if expected.owner_raw_constructor == *raw_constructor && *ef == *af && *ep == *ap => {}
        (
            data!(TraceOwnerPosition::FieldPayload {
                field_index: ef,
                sequence_index: es,
                ..
            }),
            data!(ProvenanceSlot::SyntaxFieldPayload {
                raw_constructor,
                field_index: af,
                sequence_index: as_idx,
                ..
            }),
        ) if expected.owner_raw_constructor == *raw_constructor
            && *ef == *af
            && es.unwrap_or(0) == as_idx.unwrap_or(0) => {}
        (
            data!(TraceOwnerPosition::FieldElided {
                field_index: ef,
                ..
            }),
            data!(ProvenanceSlot::SyntaxFieldElided {
                raw_constructor,
                field_index: af,
                ..
            }),
        ) if expected.owner_raw_constructor == *raw_constructor && *ef == *af => {}
        (
            data!(TraceOwnerPosition::FreeModifiers {
                field_index: ef,
                sequence_index: es,
                modifier_index: em,
                ..
            }),
            data!(ProvenanceSlot::SyntaxFreeModifiers {
                raw_constructor,
                field_index: af,
                sequence_index: as_idx,
                modifier_index: am,
                ..
            }),
        ) if expected.owner_raw_constructor == *raw_constructor
            && *ef == *af
            && *es == *as_idx
            && *em == am.unwrap_or(0) => {}
        (
            data!(TraceOwnerPosition::NodeTrailing {
                trailing_index: et,
                ..
            }),
            data!(ProvenanceSlot::SyntaxNodeTrailing {
                raw_constructor,
                trailing_index: at,
                ..
            }),
        ) if expected.owner_raw_constructor == *raw_constructor && *et == *at => {}
        _ => {
            return Err(format!(
                "visible leaf #{leaf_idx} syntax owner mismatch: trace expected ({}, {:?}) vs provenance {:?}",
                expected.owner_raw_constructor, expected.position, syntax_slot
            ));
        }
    }

    if let (
        data!(TraceLeafKind::Error {
            error_index: ei,
            ..
        }),
        data!(ProvenanceLeafKind::Error {
            error_index: ai,
            ..
        }),
    ) = (expected.kind.as_data(), prov_kind.as_data())
        && *ei != *ai
    {
        return Err(format!(
            "visible error leaf #{leaf_idx} diagnostic index mismatch: trace {ei} vs provenance {ai}"
        ));
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn verify_traced_node_span_hulls(
    value: &TracedPrettyTreeValue,
) -> Result<Option<(usize, usize)>, String> {
    match value.as_data() {
        data!(TracedPrettyTreeValue::Node {
            constructor,
            span,
            entries,
            ..
        }) => {
            let mut hull: Option<(usize, usize)> = None;
            for entry in entries {
                if let Some((cs, ce)) = verify_traced_node_span_hulls(&entry.value)? {
                    hull = Some(match hull {
                        Some((hs, he)) => (hs.min(cs), he.max(ce)),
                        None => (cs, ce),
                    });
                }
            }
            if *span != hull {
                return Err(format!(
                    "node `{constructor}` span @{span:?} disagreed with child span hull @{hull:?}"
                ));
            }
            Ok(hull)
        }
        data!(TracedPrettyTreeValue::Collection { items, .. }) => {
            let mut hull: Option<(usize, usize)> = None;
            for item in items {
                if let Some((cs, ce)) = verify_traced_node_span_hulls(item)? {
                    hull = Some(match hull {
                        Some((hs, he)) => (hs.min(cs), he.max(ce)),
                        None => (cs, ce),
                    });
                }
            }
            Ok(hull)
        }
        data!(TracedPrettyTreeValue::Leaf { span, .. }) => Ok(*span),
    }
}

/// Pure text-AST schema & span check (no writer trace or provenance table needed).
#[requires(!options.color && !options.show_refs)]
#[ensures(true)]
fn verify_parsed_pretty_tree_schema_only(
    root: &ParsedPrettyTreeValue,
    options: TreeRenderOptions,
) -> Result<(), String> {
    verify_parsed_value_schema_recursive(root)?;
    if options.show_spans {
        let _ = verify_parsed_span_hulls_recursive(root)?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn verify_parsed_span_hulls_recursive(
    value: &ParsedPrettyTreeValue,
) -> Result<Option<(usize, usize)>, String> {
    match value.as_data() {
        data!(ParsedPrettyTreeValue::Node {
            constructor,
            span,
            entries,
            ..
        }) => {
            let mut hull: Option<(usize, usize)> = None;
            for entry in entries {
                if let Some((cs, ce)) = verify_parsed_span_hulls_recursive(&entry.value)? {
                    hull = Some(match hull {
                        Some((hs, he)) => (hs.min(cs), he.max(ce)),
                        None => (cs, ce),
                    });
                }
            }
            if *span != hull {
                return Err(format!(
                    "parsed node `{constructor}` span @{span:?} != child hull @{hull:?}"
                ));
            }
            Ok(hull)
        }
        data!(ParsedPrettyTreeValue::Collection { items, .. }) => {
            let mut hull: Option<(usize, usize)> = None;
            for item in items {
                if let Some((cs, ce)) = verify_parsed_span_hulls_recursive(item)? {
                    hull = Some(match hull {
                        Some((hs, he)) => (hs.min(cs), he.max(ce)),
                        None => (cs, ce),
                    });
                }
            }
            Ok(hull)
        }
        data!(ParsedPrettyTreeValue::Leaf { span, .. }) => Ok(*span),
    }
}

#[requires(true)]
#[ensures(true)]
fn verify_parsed_value_schema_recursive(value: &ParsedPrettyTreeValue) -> Result<(), String> {
    match value.as_data() {
        data!(ParsedPrettyTreeValue::Node {
            constructor,
            entries,
            ..
        }) => {
            for entry in entries {
                verify_parsed_value_schema_recursive(&entry.value)?;
            }
            if let Some(lex_schema) = find_lexical_schema(constructor) {
                return verify_entries_against_lexical_text_schema(
                    constructor,
                    entries,
                    &lex_schema,
                );
            }
            let candidates = find_syntax_schemas_by_display_name(constructor);
            if candidates.is_empty() {
                return Err(format!(
                    "parsed rendered node constructor `{constructor}` matches neither syntax nor lexical schemas"
                ));
            }
            let mut preferred_err: Option<String> = None;
            let mut last_err = String::new();
            for schema in candidates {
                match verify_entries_against_syntax_text_schema(constructor, entries, schema) {
                    Ok(()) => return Ok(()),
                    Err(err) => {
                        if schema.enum_constructor.is_none() && preferred_err.is_none() {
                            preferred_err = Some(err.clone());
                        }
                        last_err = err;
                    }
                }
            }
            Err(preferred_err.unwrap_or(last_err))
        }
        data!(ParsedPrettyTreeValue::Collection { items, .. }) => {
            for item in items {
                verify_parsed_value_schema_recursive(item)?;
            }
            Ok(())
        }
        data!(ParsedPrettyTreeValue::Leaf { constructor, .. }) => {
            if !matches!(
                constructor.as_str(),
                "Cmavo" | "Gismu" | "Lujvo" | "Fuhivla" | "Cmevla" | "Verbatim" | "Error"
            ) {
                return Err(format!(
                    "unknown leaf constructor `{constructor}` in rendered text"
                ));
            }
            Ok(())
        }
    }
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn verify_entries_against_lexical_text_schema(
    constructor: &str,
    entries: &[ParsedPrettyTreeEntry],
    schema: &LexicalConstructorSchema,
) -> Result<(), String> {
    let single_primary = {
        let mut prims = schema.fields.iter().filter(|f| f.primary);
        let first = prims.next();
        if prims.next().is_none() {
            first.map(|f| f.field_index)
        } else {
            None
        }
    };
    let mut max_field_idx: Option<usize> = None;
    for entry in entries {
        let mapped_idx = match entry.label.as_deref() {
            Some(label) => {
                let f = schema
                    .fields
                    .iter()
                    .find(|f| !f.primary && f.field_name == Some(label))
                    .ok_or_else(|| format!("unknown lexical field `{label}` in `{constructor}`"))?;
                Some(f.field_index)
            }
            None => single_primary,
        };
        if let Some(idx) = mapped_idx {
            if let Some(prev) = max_field_idx
                && idx < prev
            {
                return Err(format!(
                    "lexical text field order inversion in `{constructor}`: field #{idx} followed field #{prev}"
                ));
            }
            max_field_idx = Some(idx);
        }
    }
    Ok(())
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn verify_entries_against_syntax_text_schema(
    constructor: &str,
    entries: &[ParsedPrettyTreeEntry],
    schema: &jbotci_syntax::generated_model::GeneratedModelConstructorSchema,
) -> Result<(), String> {
    let declared_free_modifiers_field = schema
        .fields
        .iter()
        .find(|f| !f.positional && !f.primary && f.name == "free_modifiers");
    let single_primary = if syntax_schema_has_single_primary(schema) {
        schema
            .fields
            .iter()
            .find(|f| f.primary)
            .map(|f| f.model_index)
    } else {
        None
    };

    // Track reachable `(max_field_idx, last_field_supports_modifiers)` states across entries.
    // A rule like `ExpSentenceTrailer` has BOTH a `.wf()` field (`connective`, field #0) whose
    // promoted modifiers render as `free_modifiers:` AND an explicit struct field `free_modifiers`
    // (field #3), so a `free_modifiers:` entry in pure text may legitimately be either.
    let mut states: Vec<(Option<usize>, bool)> = vec![(None, false)];
    let mut last_err = String::new();

    for entry in entries {
        let mut next_states: Vec<(Option<usize>, bool)> = Vec::new();
        let mut push_state = |st: (Option<usize>, bool)| {
            if !next_states.contains(&st) {
                next_states.push(st);
            }
        };

        match entry.label.as_deref() {
            Some("free_modifiers") => {
                for &(max_idx, can_promote) in &states {
                    if can_promote {
                        // Promoted modifier of the immediately preceding `WithFreeModifiers` field;
                        // keep `max_idx` and allow at most one `free_modifiers:` entry per marker.
                        push_state((max_idx, false));
                    }
                    if let Some(f) = declared_free_modifiers_field {
                        if max_idx.is_none_or(|prev| f.model_index >= prev) {
                            push_state((Some(f.model_index), f.has_with_free_modifiers));
                        } else if let Some(prev) = max_idx {
                            last_err = format!(
                                "rendered field order inversion in `{constructor}`: `free_modifiers` (field #{}) followed field #{prev}",
                                f.model_index
                            );
                        }
                    }
                }
                if next_states.is_empty() && last_err.is_empty() {
                    last_err = format!(
                        "rendered `free_modifiers` in `{constructor}` did not follow a WithFreeModifiers field"
                    );
                }
            }
            Some(label) => {
                let f = schema
                    .fields
                    .iter()
                    .find(|f| !f.positional && !f.primary && f.name == label)
                    .ok_or_else(|| {
                        format!(
                            "rendered field `{label}` does not exist as a non-primary field on `{constructor}` ({})",
                            schema.constructor
                        )
                    })?;
                for &(max_idx, _) in &states {
                    if let Some(prev) = max_idx
                        && f.model_index < prev
                    {
                        last_err = format!(
                            "rendered field order inversion in `{constructor}`: `{label}` (field #{}) followed field #{prev}",
                            f.model_index
                        );
                    } else {
                        push_state((Some(f.model_index), f.has_with_free_modifiers));
                    }
                }
            }
            None => {
                let is_error_leaf = matches!(
                    entry.value.as_data(),
                    data!(ParsedPrettyTreeValue::Leaf {
                        constructor: leaf_ctor,
                        ..
                    }) if leaf_ctor == "Error"
                );
                if is_error_leaf {
                    // In pure text (without writer provenance), an unlabelled Error leaf can be either
                    // a primary/positional prefix/replacement or a node-trailing error.
                    continue;
                }
                if schema.fields.iter().all(|f| !f.primary && !f.positional) {
                    return Err(format!(
                        "unlabelled non-Error entry appeared in `{constructor}` which has no primary or positional fields"
                    ));
                }
                for &(max_idx, _) in &states {
                    if let Some(primary_idx) = single_primary {
                        if let Some(prev) = max_idx
                            && primary_idx < prev
                        {
                            last_err = format!(
                                "rendered primary field inversion in `{constructor}`: primary field #{primary_idx} followed field #{prev}"
                            );
                        } else {
                            push_state((
                                Some(primary_idx),
                                schema.fields[primary_idx].has_with_free_modifiers,
                            ));
                        }
                    } else {
                        let can_wf = schema
                            .fields
                            .iter()
                            .any(|f| (f.primary || f.positional) && f.has_with_free_modifiers);
                        push_state((max_idx, can_wf));
                    }
                }
            }
        }

        if next_states.is_empty() {
            return Err(if last_err.is_empty() {
                format!("entry validation failed in `{constructor}`")
            } else {
                last_err
            });
        }
        states = next_states;
    }
    Ok(())
}
