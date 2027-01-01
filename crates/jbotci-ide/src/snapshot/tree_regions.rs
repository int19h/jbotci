use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BTreeSet;

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
use jbotci_interrupt::{CancellationToken, Interrupted};
use jbotci_morphology::{WordLike, WordLikeData};
use jbotci_source::SourceSpan;
use jbotci_syntax::{
    ParseOptions, SyntaxRecoveryItem, SyntaxRecoveryParse, SyntaxRecoveryParseData,
    SyntaxTextUnitGranularity, Token, generated_model, parse_syntax_tokens_with_recovery_indexed,
    partition_syntax_text_units, syntax_tokens,
};
use jbotci_tree::{RecoveryItemState, TreeVisitor};

use super::DocumentSnapshot;
use crate::{LineIndex, MAX_POSITION_VALUE, Position, PositionEncoding, PositionRange};

/// A strict inner-to-outer source-span chain for one requested cursor offset.
#[invariant(!spans.is_empty(), "selection chains always contain at least the document span")]
#[expensive_invariant(spans.windows(2).all(|pair| {
    let inner = &pair[0];
    let outer = &pair[1];
    outer.byte_start <= inner.byte_start
        && inner.byte_end <= outer.byte_end
        && outer.char_start <= inner.char_start
        && inner.char_end <= outer.char_end
        && (outer.byte_start < inner.byte_start || inner.byte_end < outer.byte_end)
        && (outer.char_start < inner.char_start || inner.char_end < outer.char_end)
}), "selection parents must be strict source-coordinate supersets")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionRangeChain {
    pub spans: Vec<SourceSpan>,
}

/// One transport-independent inclusive line range suitable for folding.
#[invariant(*start_line < *end_line, "folds must span at least two lines")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldingRange {
    pub start_line: usize,
    pub end_line: usize,
}

#[invariant(byte_start < byte_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ByteBounds {
    byte_start: usize,
    byte_end: usize,
}

impl ByteBounds {
    #[requires(byte_start < byte_end)]
    #[ensures(ret.byte_start == byte_start && ret.byte_end == byte_end)]
    fn new(byte_start: usize, byte_end: usize) -> Self {
        new!(ByteBounds {
            byte_start,
            byte_end,
        })
    }

    #[requires(other.byte_start < other.byte_end)]
    #[ensures(ret.byte_start <= self.byte_start && ret.byte_start <= other.byte_start)]
    #[ensures(ret.byte_end >= self.byte_end && ret.byte_end >= other.byte_end)]
    fn including(self, other: Self) -> Self {
        new!(ByteBounds {
            byte_start: self.byte_start.min(other.byte_start),
            byte_end: self.byte_end.max(other.byte_end),
        })
    }
}

#[invariant(span.byte_start < span.byte_end && span.char_start < span.char_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeRegion {
    span: SourceSpan,
    foldable: bool,
}

#[expensive_invariant(regions.windows(2).all(|pair| {
    (pair[0].span.byte_start, pair[0].span.byte_end)
        < (pair[1].span.byte_start, pair[1].span.byte_end)
}), "tree regions must be source-ordered and deduplicated")]
#[derive(Debug, Clone)]
pub(super) struct TreeRegionProjection {
    regions: Vec<TreeRegion>,
}

impl TreeRegionProjection {
    /// Project the regions of `parse`.
    ///
    /// The reparse of each skipped statement uses `cancellation`.
    /// The result is `Interrupted` only when that flag is set.
    #[requires(!matches!(parse.as_data(), SyntaxRecoveryParseData::Interrupted))]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[expensive_ensures(ret.is_err() || ret.as_ref().is_ok_and(|projection| projection.ranges_are_within(line_index.byte_len(), line_index.char_len())))]
    pub(super) fn build(
        parse: &SyntaxRecoveryParse,
        words: &[WordLike],
        line_index: &LineIndex,
        cancellation: &CancellationToken,
    ) -> Result<Self, Interrupted> {
        let mut regions = collect_parse_regions(parse, line_index, cancellation)?;
        let tokens = syntax_tokens(words)
            .expect("RecoveredMorphologySegmentation words must have ordered source attribution");
        if cancellation.is_cancelled() {
            return Err(Interrupted);
        }
        append_paragraph_regions(&mut regions, &tokens, line_index);

        if let SyntaxRecoveryParseData::Recovered { parse } = parse.as_data() {
            let mut skipped = new!(SkippedTokenRunCollector {
                runs: RefCell::new(Vec::new()),
            });
            generated_model::recovered::TreeWalkable::walk_with(
                parse.parse_tree.as_ref(),
                &mut skipped,
            );
            let data!(SkippedTokenRunCollector { runs }) = skipped.into_data();
            for run in runs.into_inner() {
                append_recovered_run_regions(&mut regions, run, line_index, cancellation)?;
            }
        }

        if cancellation.is_cancelled() {
            return Err(Interrupted);
        }
        regions.sort_by_key(|region| (region.span.byte_start, region.span.byte_end));
        let mut deduplicated: Vec<TreeRegion> = Vec::with_capacity(regions.len());
        for region in regions {
            if let Some(previous) = deduplicated.last_mut()
                && previous.span.byte_start == region.span.byte_start
                && previous.span.byte_end == region.span.byte_end
            {
                if region.foldable && !previous.foldable {
                    *previous = previous.clone().with_data(data! {
                        foldable: true,
                    });
                }
                continue;
            }
            deduplicated.push(region);
        }
        Ok(new!(TreeRegionProjection {
            regions: deduplicated,
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn ranges_are_within(&self, byte_len: usize, char_len: usize) -> bool {
        self.regions
            .iter()
            .all(|region| region.span.byte_end <= byte_len && region.span.char_end <= char_len)
    }
}

impl DocumentSnapshot {
    /// Return strict, encoding-independent selection chains in request order.
    #[requires(true)]
    #[ensures(ret.len() == char_offsets.len())]
    #[expensive_ensures(ret.iter().all(|chain| chain.spans.windows(2).all(|pair| {
        strict_span_container(&pair[1], &pair[0])
    })), "every returned parent must strictly contain its child")]
    pub fn selection_ranges(&self, char_offsets: &[usize]) -> Vec<SelectionRangeChain> {
        char_offsets
            .iter()
            .map(|offset| self.selection_range(*offset))
            .collect()
    }

    /// Return source-ordered, encoding-independent multiline folding regions.
    #[requires(true)]
    #[expensive_ensures(ret.iter().all(|range| range.start_line < range.end_line))]
    pub fn folding_ranges(&self) -> Vec<FoldingRange> {
        let mut lines = BTreeSet::new();
        for region in &self.tree_regions.regions {
            if !region.foldable {
                continue;
            }
            let positions = self
                .line_index
                .positions_for_span(&region.span, PositionEncoding::Utf32);
            if positions.start.line < positions.end.line {
                lines.insert((positions.start.line, positions.end.line));
            }
        }
        let mut lines = lines.into_iter().collect::<Vec<_>>();
        lines.sort_by_key(|(start, end)| (*start, Reverse(*end)));
        lines
            .into_iter()
            .map(|(start_line, end_line)| {
                new!(FoldingRange {
                    start_line,
                    end_line,
                })
            })
            .collect()
    }

    #[requires(true)]
    #[ensures(!ret.spans.is_empty())]
    fn selection_range(&self, char_offset: usize) -> SelectionRangeChain {
        let char_offset = char_offset.min(self.line_index.char_len());
        let document = document_span(&self.line_index);
        let mut spans = Vec::new();

        if let Some(word) = self.word_at(char_offset) {
            spans.push(word.span.clone());
            if let Some(sequence) = self.attested_cmavo_sequence_span(word.index)
                && strict_span_container(&sequence, spans.last().expect("word span was pushed"))
            {
                spans.push(sequence);
            }
        }

        let mut covering = self
            .tree_regions
            .regions
            .iter()
            .filter(|region| {
                span_covers_offset(&region.span, char_offset, self.line_index.char_len())
                    && !same_span(&region.span, &document)
            })
            .map(|region| &region.span)
            .collect::<Vec<_>>();
        covering.sort_by_key(|span| {
            (
                span.byte_end - span.byte_start,
                Reverse(span.byte_start),
                span.byte_end,
            )
        });

        let mut appended_structural_superset = false;
        for span in covering {
            if spans
                .last()
                .is_none_or(|inner| strict_span_container(span, inner))
            {
                appended_structural_superset |= !spans.is_empty();
                spans.push(span.clone());
            }
        }

        if !appended_structural_superset {
            let line = line_span(&self.line_index, char_offset);
            if spans
                .last()
                .is_none_or(|inner| strict_span_container(&line, inner))
                && !same_span(&line, &document)
            {
                spans.push(line);
            }
        }

        if spans
            .last()
            .is_none_or(|inner| strict_span_container(&document, inner))
        {
            spans.push(document);
        }
        debug_assert!(!spans.is_empty(), "the document always closes the chain");
        new!(SelectionRangeChain { spans })
    }
}

#[invariant(!constructor.is_empty(), "generated constructor names are never empty")]
#[derive(Debug, Clone, Copy)]
struct NodeFrame {
    constructor: &'static str,
    bounds: Option<ByteBounds>,
    contains_lohu_quote: bool,
}

#[expensive_invariant(nodes.borrow().iter().all(|node| !node.constructor.is_empty()), "every open traversal frame names its generated constructor")]
struct TreeRegionCollector<'index> {
    line_index: &'index LineIndex,
    nodes: RefCell<Vec<NodeFrame>>,
    regions: RefCell<Vec<TreeRegion>>,
}

impl<'index> TreeRegionCollector<'index> {
    #[requires(true)]
    #[ensures(ret.nodes.borrow().is_empty() && ret.regions.borrow().is_empty())]
    fn new(line_index: &'index LineIndex) -> Self {
        new!(TreeRegionCollector {
            line_index,
            nodes: RefCell::new(Vec::new()),
            regions: RefCell::new(Vec::new()),
        })
    }

    #[requires(!constructor.is_empty())]
    #[ensures(self.nodes.borrow().len() == old(self.nodes.borrow().len()) + 1)]
    fn enter_node(&self, constructor: &'static str) {
        self.nodes.borrow_mut().push(new!(NodeFrame {
            constructor,
            bounds: None,
            contains_lohu_quote: false,
        }));
    }

    #[requires(!self.nodes.borrow().is_empty())]
    #[ensures(self.nodes.borrow().len() == old(self.nodes.borrow().len()) - 1)]
    fn exit_node(&self, constructor: &'static str) {
        let frame = self
            .nodes
            .borrow_mut()
            .pop()
            .expect("generated traversal exits every entered node");
        debug_assert_eq!(frame.constructor, constructor);
        let Some(bounds) = frame.bounds else {
            return;
        };
        let span = span_for_bounds(bounds, self.line_index);
        self.regions.borrow_mut().push(new!(TreeRegion {
            span,
            foldable: foldable_constructor(constructor, frame.contains_lohu_quote),
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_token(&self, token: &Token) {
        if let Some(range) = token.core_word().byte_range()
            && range.start < range.end
        {
            self.include_bounds(ByteBounds::new(range.start, range.end));
        }
        if matches!(
            token.core_word().as_data(),
            data!(WordLike::QuotedWords { .. })
        ) {
            for node in self.nodes.borrow_mut().iter_mut() {
                *node = node.clone().with_data(data! {
                    contains_lohu_quote: true,
                });
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(&self, item: &SyntaxRecoveryItem) {
        item.visit_source_spans(&mut |span| {
            if span.byte_start < span.byte_end {
                self.include_bounds(ByteBounds::new(span.byte_start, span.byte_end));
            }
        });
    }

    #[requires(bounds.byte_start < bounds.byte_end)]
    #[ensures(true)]
    fn include_bounds(&self, bounds: ByteBounds) {
        for node in self.nodes.borrow_mut().iter_mut() {
            let included = node
                .bounds
                .map_or(bounds, |existing| existing.including(bounds));
            *node = node.clone().with_data(data! {
                bounds: Some(included),
            });
        }
    }
}

/// The walk stops at its next event after `cancellation` is set.
#[expensive_invariant(collector.nodes.borrow().iter().all(|node| !node.constructor.is_empty()), "the valid-tree visitor preserves collector frame names")]
struct ValidTreeRegionVisitor<'index> {
    collector: TreeRegionCollector<'index>,
    cancellation: &'index CancellationToken,
}

impl<'tree> TreeVisitor<'tree> for ValidTreeRegionVisitor<'_> {
    type Node = generated_model::NodeRef<'tree>;
    type Atom = generated_model::AtomRef<'tree>;

    /// One flag load per event, so a replaced analysis stops inside the walk.
    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.cancellation.is_cancelled() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.collector.enter_node(node.constructor_name());
    }

    #[requires(!self.collector.nodes.borrow().is_empty())]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        self.collector.exit_node(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let generated_model::AtomRef::Token(token) = atom;
        self.collector.visit_token(token);
    }
}

/// The walk stops at its next event after `cancellation` is set.
#[expensive_invariant(collector.nodes.borrow().iter().all(|node| !node.constructor.is_empty()), "the recovered-tree visitor preserves collector frame names")]
struct RecoveredTreeRegionVisitor<'index> {
    collector: TreeRegionCollector<'index>,
    cancellation: &'index CancellationToken,
}

impl<'tree> TreeVisitor<'tree> for RecoveredTreeRegionVisitor<'_> {
    type Node = generated_model::recovered::NodeRef<'tree>;
    type Atom = generated_model::recovered::AtomRef<'tree>;

    /// One flag load per event, so a replaced analysis stops inside the walk.
    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.cancellation.is_cancelled() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.collector.enter_node(node.constructor_name());
    }

    #[requires(!self.collector.nodes.borrow().is_empty())]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        self.collector.exit_node(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let generated_model::recovered::AtomRef::Token(token) = atom;
        self.collector.visit_token(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.collector.visit_recovered_error(item);
    }
}

#[expensive_invariant(runs.borrow().iter().all(|run| !run.is_empty()), "syntax recovery never records empty skipped-token runs")]
struct SkippedTokenRunCollector<'tree> {
    runs: RefCell<Vec<&'tree [Token]>>,
}

impl<'tree> generated_model::recovered::TreeWalker<'tree> for SkippedTokenRunCollector<'tree> {
    #[requires(true)]
    #[ensures(true)]
    fn walk_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
        if let Some(tokens) = item.skipped_tokens() {
            self.runs.borrow_mut().push(tokens);
        }
    }
}

/// The regions of every node in `parse`.
///
/// The walk reads `cancellation` at every event.
/// The result is `Interrupted` only when that flag is set.
#[requires(!matches!(parse.as_data(), SyntaxRecoveryParseData::Interrupted))]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|regions| regions.iter().all(|region| region.span.byte_end <= line_index.byte_len())))]
fn collect_parse_regions(
    parse: &SyntaxRecoveryParse,
    line_index: &LineIndex,
    cancellation: &CancellationToken,
) -> Result<Vec<TreeRegion>, Interrupted> {
    let collector = match parse.as_data() {
        SyntaxRecoveryParseData::Valid { parse } => {
            let mut visitor = new!(ValidTreeRegionVisitor {
                collector: TreeRegionCollector::new(line_index),
                cancellation,
            });
            let _ = generated_model::TreeNode::try_visit_in_order(&parse.parse_tree, &mut visitor);
            let data!(ValidTreeRegionVisitor { collector, .. }) = visitor.into_data();
            collector
        }
        SyntaxRecoveryParseData::Recovered { parse } => {
            let mut visitor = new!(RecoveredTreeRegionVisitor {
                collector: TreeRegionCollector::new(line_index),
                cancellation,
            });
            let _ = generated_model::recovered::TreeNode::try_visit_in_order(
                &parse.parse_tree,
                &mut visitor,
            );
            let data!(RecoveredTreeRegionVisitor { collector, .. }) = visitor.into_data();
            collector
        }
        // The caller returns `Interrupted` for a stopped parse.
        SyntaxRecoveryParseData::Interrupted => {
            panic!("the precondition excludes an interrupted parse")
        }
        SyntaxRecoveryParseData::InvalidPreparedTokenOrder { .. } => {
            panic!("RecoveredMorphologySegmentation words must have ordered source attribution")
        }
    };
    // A walk that the flag stopped left open frames and no complete regions.
    if cancellation.is_cancelled_exit() {
        return Err(Interrupted);
    }
    let data!(TreeRegionCollector { regions, .. }) = collector.into_data();
    Ok(regions.into_inner())
}

#[requires(true)]
#[ensures(regions.len() >= old(regions.len()))]
fn append_paragraph_regions(
    regions: &mut Vec<TreeRegion>,
    tokens: &[Token],
    line_index: &LineIndex,
) {
    let units = partition_syntax_text_units(tokens, SyntaxTextUnitGranularity::Paragraph)
        .expect("tokens from syntax_tokens must have ordered source attribution");
    for unit in units {
        if let Some(bounds) = token_slice_bounds(&tokens[unit.token_start..unit.token_end]) {
            regions.push(new!(TreeRegion {
                span: span_for_bounds(bounds, line_index),
                foldable: true,
            }));
        }
    }
}

#[requires(!tokens.is_empty())]
#[ensures(regions.len() >= old(regions.len()))]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn append_recovered_run_regions(
    regions: &mut Vec<TreeRegion>,
    tokens: &[Token],
    line_index: &LineIndex,
    cancellation: &CancellationToken,
) -> Result<(), Interrupted> {
    let paragraphs = partition_syntax_text_units(tokens, SyntaxTextUnitGranularity::Paragraph)
        .expect("tokens from syntax_tokens must have ordered source attribution");
    for paragraph in paragraphs {
        let paragraph_tokens = &tokens[paragraph.token_start..paragraph.token_end];
        if let Some(bounds) = token_slice_bounds(paragraph_tokens) {
            regions.push(new!(TreeRegion {
                span: span_for_bounds(bounds, line_index),
                foldable: true,
            }));
        }
        let statements =
            partition_syntax_text_units(paragraph_tokens, SyntaxTextUnitGranularity::Statement)
                .expect("tokens from syntax_tokens must have ordered source attribution");
        for statement in statements {
            let statement_tokens = &paragraph_tokens[statement.token_start..statement.token_end];
            let parse = parse_syntax_tokens_with_recovery_indexed(
                statement_tokens,
                line_index.indexed_source(),
                &ParseOptions::default().with_cancellation(cancellation),
            )
            .result;
            // This parse used `cancellation`, so the flag is set.
            if matches!(parse.as_data(), SyntaxRecoveryParseData::Interrupted) {
                return Err(Interrupted);
            }
            regions.extend(collect_parse_regions(&parse, line_index, cancellation)?);
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_none_or(|bounds| bounds.byte_start < bounds.byte_end))]
fn token_slice_bounds(tokens: &[Token]) -> Option<ByteBounds> {
    let mut bounds = None;
    for token in tokens {
        let Some(range) = token.core_word().byte_range() else {
            continue;
        };
        if range.start == range.end {
            continue;
        }
        let token = ByteBounds::new(range.start, range.end);
        bounds = Some(bounds.map_or(token, |existing: ByteBounds| existing.including(token)));
    }
    bounds
}

#[requires(bounds.byte_end <= line_index.byte_len())]
#[ensures(ret.byte_start == bounds.byte_start && ret.byte_end == bounds.byte_end)]
fn span_for_bounds(bounds: ByteBounds, line_index: &LineIndex) -> SourceSpan {
    let start = line_index.offsets_for_byte(bounds.byte_start);
    let end = line_index.offsets_for_byte(bounds.byte_end);
    SourceSpan::new(None, start.byte, end.byte, start.char, end.char)
        .expect("ordered byte bounds map to ordered source offsets")
}

#[requires(true)]
#[ensures(ret.byte_start == 0 && ret.byte_end == line_index.byte_len())]
fn document_span(line_index: &LineIndex) -> SourceSpan {
    SourceSpan::new(None, 0, line_index.byte_len(), 0, line_index.char_len())
        .expect("document offsets are ordered")
}

#[requires(true)]
#[ensures(ret.byte_end <= line_index.byte_len() && ret.char_end <= line_index.char_len())]
fn line_span(line_index: &LineIndex, char_offset: usize) -> SourceSpan {
    let line = line_index
        .position_for_char(
            char_offset.min(line_index.char_len()),
            PositionEncoding::Utf32,
        )
        .line;
    line_index.span_for_positions(
        &PositionRange::new(
            Position::new(line, 0),
            Position::new(line, MAX_POSITION_VALUE),
        ),
        PositionEncoding::Utf32,
        None,
    )
}

#[requires(true)]
#[ensures(true)]
fn same_span(left: &SourceSpan, right: &SourceSpan) -> bool {
    left.byte_start == right.byte_start
        && left.byte_end == right.byte_end
        && left.char_start == right.char_start
        && left.char_end == right.char_end
}

#[requires(true)]
#[ensures(ret -> !same_span(outer, inner))]
fn strict_span_container(outer: &SourceSpan, inner: &SourceSpan) -> bool {
    outer.byte_start <= inner.byte_start
        && inner.byte_end <= outer.byte_end
        && outer.char_start <= inner.char_start
        && inner.char_end <= outer.char_end
        && !same_span(outer, inner)
}

#[requires(offset <= document_char_len)]
#[ensures(true)]
fn span_covers_offset(span: &SourceSpan, offset: usize, document_char_len: usize) -> bool {
    span.char_start <= offset
        && (offset < span.char_end
            || (offset == document_char_len && span.char_end == document_char_len))
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
fn foldable_constructor(constructor: &str, contains_lohu_quote: bool) -> bool {
    matches!(
        constructor,
        "ParagraphSyntax"
            | "NihoParagraphSyntax"
            | "BridiStatementSyntax"
            | "BridiTailSyntax"
            | "SentenceBridiTailSyntax"
            | "RelativeClauseListSyntax"
            | "SumtiAssociationRelativeClauseSyntax"
            | "RestrictiveBridiRelativeClauseSyntax"
            | "IncidentalBridiRelativeClauseSyntax"
            | "AbstractionTanruUnitSyntax"
            | "TextQuoteSyntax"
            | "ParentheticalTextSyntax"
            | "TermsetGroupSyntax"
            | "ForethoughtTermsetSyntax"
            | "NuhiTermsetSyntax"
            | "GroupedTanruUnitSyntax"
    ) || (constructor == "GenericCompoundQuoteSyntax" && contains_lohu_quote)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reversed_regions_require_expensive_contracts() {
        let regions = [1, 0]
            .into_iter()
            .map(|start| {
                new!(TreeRegion {
                    span: SourceSpan::new(None, start, start + 1, start, start + 1).unwrap(),
                    foldable: false,
                })
            })
            .collect();
        let result = bityzba::try_new!(TreeRegionProjection { regions });
        assert_eq!(result.is_err(), cfg!(feature = "expensive_contracts"));
    }

    #[requires(true)]
    #[ensures(ret.len() == chain.spans.len())]
    fn char_ranges(chain: &SelectionRangeChain) -> Vec<(usize, usize)> {
        chain
            .spans
            .iter()
            .map(|span| (span.char_start, span.char_end))
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_tanru_selection_chain_is_strict_and_reaches_the_document() {
        let source = "le ke melbi xunre ke'e rozgu cu se viska";
        let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
        let offset = source.find("xunre").expect("fixture word") + 2;
        let chain = &snapshot.selection_ranges(&[offset])[0];
        let ranges = char_ranges(chain);

        assert_eq!(ranges.first(), Some(&(12, 17)));
        assert_eq!(ranges.last(), Some(&(0, source.len())));
        assert!(
            ranges.contains(&(3, 22)),
            "grouped tanru must be a selection ancestor: {ranges:?}"
        );
        assert!(
            ranges.contains(&(3, 28)),
            "description selbri must be a selection ancestor: {ranges:?}"
        );
        assert!(
            chain
                .spans
                .windows(2)
                .all(|pair| strict_span_container(&pair[1], &pair[0]))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn subordinate_quotation_selection_climbs_through_inner_and_outer_bridi() {
        let source = "mi cusku lu do poi ke'a tavla cu klama li'u";
        let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
        let offset = source.find("tavla").expect("fixture word") + 1;
        let ranges = char_ranges(&snapshot.selection_ranges(&[offset])[0]);

        assert_eq!(ranges.first(), Some(&(24, 29)));
        assert!(
            ranges.iter().any(|(start, end)| {
                *start <= source.find("do poi").expect("inner bridi")
                    && source.find("klama").expect("inner selbri") + 5 <= *end
            }),
            "inner quotation bridi must be represented: {ranges:?}"
        );
        assert_eq!(ranges.last(), Some(&(0, source.len())));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn solid_cmavo_run_starts_at_word_then_attested_sequence() {
        let snapshot = DocumentSnapshot::new("ije mi klama".to_owned(), 1);
        let ranges = char_ranges(&snapshot.selection_ranges(&[1])[0]);

        assert_eq!(ranges[0], (1, 3), "selection starts at morphology word je");
        assert_eq!(ranges[1], (0, 3), "attested ije is the next expansion");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn whole_skip_recovery_falls_back_through_line_to_document() {
        // The error is at the first token, so recovery has no construct to
        // retain and the whole text is one skipped region with no tree node
        // narrower than the document around the second line's `ku`.
        let source = "ku klama\ncu ku\nzo'e";
        let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
        let offset = source.rfind("ku").expect("recovered word");
        let ranges = char_ranges(&snapshot.selection_ranges(&[offset])[0]);

        assert_eq!(ranges.first(), Some(&(12, 14)));
        assert!(
            ranges.contains(&(9, 14)),
            "recovered selection must include its source line: {ranges:?}"
        );
        assert_eq!(ranges.last(), Some(&(0, source.len())));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selection_ranges_preserve_request_order_and_clamp_offsets() {
        let snapshot = DocumentSnapshot::new("mi klama".to_owned(), 1);
        let chains = snapshot.selection_ranges(&[4, 0, usize::MAX]);

        assert_eq!(chains.len(), 3);
        assert_eq!(char_ranges(&chains[0]).first(), Some(&(3, 8)));
        assert_eq!(char_ranges(&chains[1]).first(), Some(&(0, 2)));
        assert_eq!(
            char_ranges(&chains[2]).last(),
            Some(&(0, snapshot.line_index.char_len()))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn folding_covers_multiline_structures_and_omits_single_line_nodes() {
        let source = concat!(
            "ni'o mi djuno lo du'u\n",
            "do poi ke'a tavla\n",
            "cu klama kei\n",
            ".i mi cusku lu\n",
            "do cusku lo'u coi\n",
            "ni'o li'u le'u\n",
            ".i do tavla\n",
            "li'u\n",
            "ni'o mi ku cu klama",
        );
        let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
        let folds = snapshot.folding_ranges();

        assert!(folds.iter().all(|fold| fold.start_line < fold.end_line));
        assert_eq!(
            folds
                .iter()
                .map(|fold| (fold.start_line, fold.end_line))
                .collect::<Vec<_>>(),
            vec![(0, 7), (0, 2), (3, 7), (4, 6), (4, 5)],
            "the recovered multi-paragraph fixture has stable outer, abstraction, LU, and nested LOhU folds",
        );
        assert!(
            folds.iter().all(|fold| fold.start_line != 8),
            "single-line final paragraph must not fold: {folds:?}"
        );
        assert!(
            folds.iter().all(|fold| fold.start_line != 5),
            "NIhO quoted inside LOhU must not start a fold: {folds:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn folding_handles_lohu_parentheticals_termsets_and_grouped_tanru() {
        let source = concat!(
            "lo'u coi\n",
            "ni'o li'u\n",
            "le'u cu se cusku\n",
            "to do\n",
            "tavla toi\n",
            "nu'i mi\n",
            "ce'e do nu'u cu klama\n",
            "le ke melbi\n",
            "xunre ke'e rozgu cu se viska\n",
            "ni'o mi viska le prenu poi\n",
            "ke'a tavla\n",
            "ku'o",
        );
        let folds = DocumentSnapshot::new(source.to_owned(), 1).folding_ranges();

        for expected in [(0, 2), (3, 4), (5, 6), (7, 8), (9, 11)] {
            assert!(
                folds
                    .iter()
                    .any(|fold| (fold.start_line, fold.end_line) == expected),
                "missing fold {expected:?} in {folds:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn folding_keeps_to_and_toi_parentheticals_around_niho() {
        for opener in ["to", "to'i"] {
            let source = format!("mi klama\n{opener}\ndo cadzu\nni'o mi tavla\ntoi\n.i do klama");
            let snapshot = DocumentSnapshot::new(source, 1);
            assert!(
                snapshot.diagnostics.is_empty(),
                "{opener} parenthetical is clean: {:?}",
                snapshot.diagnostics
            );
            assert_eq!(
                snapshot
                    .folding_ranges()
                    .iter()
                    .map(|fold| (fold.start_line, fold.end_line))
                    .collect::<Vec<_>>(),
                vec![(0, 5), (0, 4), (1, 4)],
                "{opener}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quoted_boundaries_do_not_create_false_paragraph_or_quote_folds() {
        let source = concat!(
            "mi cusku lu\n",
            "do cusku lo'u ni'o li'u le'u\n",
            "li'u\n",
            ".i mi klama",
        );
        let folds = DocumentSnapshot::new(source.to_owned(), 1).folding_ranges();

        assert!(
            folds
                .iter()
                .any(|fold| fold.start_line == 0 && fold.end_line == 2),
            "real LU quote must fold: {folds:?}"
        );
        assert!(
            folds.iter().all(|fold| fold.start_line != 1),
            "quoted NIhO/LIhU must not create top-level folds: {folds:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn folding_line_ranges_are_encoding_independent_and_survive_recovery() {
        let ascii = "mi cusku lu\ndo tavla\nli'u\n.i ku cu klama";
        let multibyte = "mí cusku lu\ndo tavla\nli'u\n.i ku cu klama";
        let ascii_folds = DocumentSnapshot::new(ascii.to_owned(), 1).folding_ranges();
        let multibyte_folds = DocumentSnapshot::new(multibyte.to_owned(), 1).folding_ranges();

        assert_eq!(ascii_folds, multibyte_folds);
        assert!(
            ascii_folds
                .iter()
                .any(|fold| fold.start_line == 0 && fold.end_line == 2),
            "quotation fold must survive the later recovery error: {ascii_folds:?}"
        );
    }
}
