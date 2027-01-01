use std::cell::RefCell;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_interrupt::{CancellationToken, Interrupted};
use jbotci_output::{
    BracketRenderOptions, BracketSourceConstruct, BracketSourceFragment, BracketSourceRange,
    OutputError, pretty_bracket_source_fragments_with_cancellation,
    pretty_recovered_syntax_bracket_source_fragments_with_cancellation,
};
use jbotci_source::{IndexedSource, SourceSpan};
use jbotci_syntax::{
    ParseOptions, SyntaxRecoveryItem, SyntaxRecoveryParse, SyntaxRecoveryParseData,
    SyntaxTextUnitGranularity, Token, generated_model, parse_syntax_tokens_with_recovery_indexed,
    partition_syntax_text_units,
};
use serde::{Deserialize, Serialize};

use super::DocumentSnapshot;
use crate::LineIndex;

/// A glyph vocabulary and selection policy applied to tree-anchored fragments.
///
/// New decoration systems such as pandi belong here as new profiles; the
/// fragment traversal and range/anchor logic remain shared.
#[invariant(::RawBrackets { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "profile")]
pub enum DecorationProfile {
    RawBrackets {
        #[serde(flatten)]
        options: RawBracketsOptions,
    },
}

impl Default for DecorationProfile {
    #[requires(true)]
    #[ensures(matches!(ret, Self::RawBrackets { .. }))]
    fn default() -> Self {
        Self::RawBrackets {
            options: RawBracketsOptions::default(),
        }
    }
}

/// Selection options for the raw-brackets decoration profile.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RawBracketsOptions {
    /// One-based maximum structural nesting depth. Zero suppresses all hints.
    pub max_nesting_depth: Option<usize>,
    pub constructs: StructureConstructFilter,
}

impl Default for RawBracketsOptions {
    #[requires(true)]
    #[ensures(ret.max_nesting_depth.is_none())]
    #[ensures(ret.constructs == StructureConstructFilter::All)]
    fn default() -> Self {
        Self {
            max_nesting_depth: None,
            constructs: StructureConstructFilter::All,
        }
    }
}

/// Grammar-boundary subset selected by a decoration profile.
#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StructureConstructFilter {
    #[default]
    All,
    SumtiBoundaries,
    BridiTails,
}

/// Whether an inlay opens or closes one structural fragment.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StructureInlayKind {
    Open,
    Close,
}

/// One transport-independent decoration anchored to a zero-width source span.
#[invariant(anchor.is_empty(), "structure inlays must have zero-width anchors")]
#[invariant(!label.is_empty(), "structure inlays must have visible labels")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureInlay {
    pub anchor: SourceSpan,
    pub label: String,
    pub kind: StructureInlayKind,
}

#[invariant(constructs.iter().enumerate().all(|(index, construct)| {
    !constructs[..index].contains(construct)
}), "decoration fragment construct tags must be unique")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DecorationFragment {
    range: Option<BracketSourceRange>,
    constructs: Vec<BracketSourceConstruct>,
    children: Vec<DecorationFragment>,
}

impl DecorationFragment {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn ranges_are_within(&self, byte_len: usize) -> bool {
        self.range.is_none_or(|range| range.byte_end <= byte_len)
            && self
                .children
                .iter()
                .all(|child| child.ranges_are_within(byte_len))
    }
}

#[invariant(!open.is_empty() && !close.is_empty())]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoundaryLabels {
    open: &'static str,
    close: &'static str,
}

impl DecorationProfile {
    #[requires(true)]
    #[ensures(true)]
    fn boundary_labels(
        &self,
        zero_based_depth: usize,
        constructs: &[BracketSourceConstruct],
    ) -> Option<BoundaryLabels> {
        match self {
            Self::RawBrackets { options } => {
                let nesting_depth = zero_based_depth
                    .checked_add(1)
                    .expect("a syntax tree cannot exhaust usize nesting depth");
                if options
                    .max_nesting_depth
                    .is_some_and(|maximum| nesting_depth > maximum)
                    || !options.constructs.includes(constructs)
                {
                    return None;
                }
                let (open, close) = raw_bracket_pair(zero_based_depth);
                Some(new!(BoundaryLabels { open, close }))
            }
        }
    }
}

impl StructureConstructFilter {
    #[requires(true)]
    #[ensures(true)]
    fn includes(self, constructs: &[BracketSourceConstruct]) -> bool {
        match self {
            Self::All => true,
            Self::SumtiBoundaries => constructs.contains(&BracketSourceConstruct::Sumti),
            Self::BridiTails => constructs.contains(&BracketSourceConstruct::BridiTail),
        }
    }
}

impl DocumentSnapshot {
    /// Return profile decorations whose anchor positions lie in `range`.
    ///
    /// An empty `range` returns no decorations.
    /// A nonempty `range` includes its start byte, and it includes its end byte
    /// only at the end of the document.
    /// Adjacent requests therefore return each decoration once.
    ///
    /// Both input and output stay in source coordinates.
    /// Transport adapters resolve requested ranges and returned zero-width
    /// anchors through [`LineIndex`] with their negotiated position encoding.
    #[requires(range.byte_end <= self.text.len())]
    #[requires(range.char_end <= self.line_index.char_len())]
    #[ensures(ret.iter().all(|inlay| anchor_is_in_range(inlay.anchor.byte_start, range, self.line_index.byte_len())))]
    pub fn structure_inlays(
        &self,
        profile: &DecorationProfile,
        range: &SourceSpan,
    ) -> Vec<StructureInlay> {
        let mut inlays = Vec::new();
        self.prepare_brackets(&CancellationToken::never())
            .expect("uncancelled brackets");
        collect_structure_inlays(
            self.structure_fragments
                .get()
                .expect("initialized fragments"),
            profile,
            range,
            &self.line_index,
            0,
            &mut inlays,
        );
        inlays
    }
}

/// Collect the bracket fragments of `parse`.
///
/// The reparse of each skipped statement uses `cancellation`.
/// The result is `Interrupted` only when that flag is set.
#[requires(!matches!(parse.as_data(), data!(SyntaxRecoveryParse::Interrupted)))]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
pub(super) fn build_decoration_fragments(
    parse: &SyntaxRecoveryParse,
    source: &IndexedSource<'_>,
    cancellation: &CancellationToken,
) -> Result<Vec<DecorationFragment>, Interrupted> {
    let options = BracketRenderOptions::default();
    let source_fragments = parse_source_fragments(parse, source, options, cancellation)?;
    let mut fragments = collect_decoration_fragments(source_fragments, cancellation)?;
    if let data!(SyntaxRecoveryParse::Recovered { parse }) = parse.as_data() {
        augment_skipped_token_fragments(&mut fragments, parse, source, options, cancellation)?;
    }
    Ok(fragments)
}

/// The bracket fragments of a parse that the flag did not stop.
///
/// The tree walk reads `cancellation`.
/// The result is `Interrupted` only when that flag is set.
#[requires(!matches!(parse.as_data(), data!(SyntaxRecoveryParse::Interrupted)))]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn parse_source_fragments(
    parse: &SyntaxRecoveryParse,
    source: &IndexedSource<'_>,
    options: BracketRenderOptions,
    cancellation: &CancellationToken,
) -> Result<Vec<BracketSourceFragment>, Interrupted> {
    let fragments = match parse.as_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            pretty_bracket_source_fragments_with_cancellation(
                parse.parse_tree.as_ref(),
                source.text(),
                options,
                cancellation,
            )
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => {
            pretty_recovered_syntax_bracket_source_fragments_with_cancellation(
                parse,
                source.text(),
                options,
                cancellation,
            )
        }
        data!(SyntaxRecoveryParse::Interrupted) => {
            panic!("the precondition excludes an interrupted parse")
        }
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { .. }) => {
            panic!("RecoveredMorphologySegmentation words must have ordered source attribution")
        }
    };
    match fragments {
        Ok(fragments) => Ok(fragments),
        // The walk used `cancellation`, so the flag is set.
        Err(OutputError::Interrupted) => Err(Interrupted),
        Err(error) => panic!("a snapshot's bracket fragments must match its source: {error}"),
    }
}

#[invariant(runs.borrow().iter().all(|run| !run.is_empty()), "syntax recovery never records an empty skipped-token run")]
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

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn augment_skipped_token_fragments(
    fragments: &mut Vec<DecorationFragment>,
    parse: &jbotci_syntax::RecoveredSyntaxParse,
    source: &IndexedSource<'_>,
    options: BracketRenderOptions,
    cancellation: &CancellationToken,
) -> Result<(), Interrupted> {
    let mut collector = new!(SkippedTokenRunCollector {
        runs: RefCell::new(Vec::new()),
    });
    generated_model::recovered::TreeWalkable::walk_with(parse.parse_tree.as_ref(), &mut collector);
    let data!(SkippedTokenRunCollector { runs }) = collector.into_data();
    for run in runs.into_inner() {
        append_skipped_text_unit_fragments(fragments, run, source, options, cancellation)?;
    }
    Ok(())
}

/// Recover independent text units inside a syntax error without interpreting
/// raw source whitespace. I and NIhO are formal text boundaries, while LU,
/// TUhE, and TO open nested texts whose internal boundaries stay nested.
#[requires(!tokens.is_empty())]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn append_skipped_text_unit_fragments(
    fragments: &mut Vec<DecorationFragment>,
    tokens: &[Token],
    source: &IndexedSource<'_>,
    options: BracketRenderOptions,
    cancellation: &CancellationToken,
) -> Result<(), Interrupted> {
    let units = partition_syntax_text_units(tokens, SyntaxTextUnitGranularity::Statement)
        .expect("tokens from syntax_tokens must have ordered source attribution");
    for unit in units {
        append_text_unit_fragments(
            fragments,
            &tokens[unit.token_start..unit.token_end],
            source,
            options,
            cancellation,
        )?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn append_text_unit_fragments(
    fragments: &mut Vec<DecorationFragment>,
    tokens: &[Token],
    source: &IndexedSource<'_>,
    options: BracketRenderOptions,
    cancellation: &CancellationToken,
) -> Result<(), Interrupted> {
    if tokens.is_empty() {
        return Ok(());
    }
    let parse = parse_syntax_tokens_with_recovery_indexed(
        tokens,
        source,
        &ParseOptions::default().with_cancellation(cancellation),
    )
    .result;
    // This parse used `cancellation`, so an interrupted parse means that the flag is set.
    if matches!(parse.as_data(), data!(SyntaxRecoveryParse::Interrupted)) {
        return Err(Interrupted);
    }
    let source_fragments = parse_source_fragments(&parse, source, options, cancellation)?;
    for fragment in collect_decoration_fragments(source_fragments, cancellation)? {
        if fragment.range.is_some() {
            insert_decoration_fragment(fragments, fragment);
        }
    }
    Ok(())
}

#[requires(fragment.range.is_some())]
#[ensures(true)]
fn insert_decoration_fragment(
    fragments: &mut Vec<DecorationFragment>,
    fragment: DecorationFragment,
) {
    let range = fragment
        .range
        .expect("the precondition requires a source-backed fragment");
    let container_index = fragments.iter().position(|container| {
        container.range.is_some_and(|container_range| {
            container_range.byte_start <= range.byte_start
                && range.byte_end <= container_range.byte_end
                && container_range != range
        })
    });
    if let Some(container_index) = container_index {
        let container = fragments.remove(container_index);
        let data!(DecorationFragment {
            range: container_range,
            constructs,
            mut children,
        }) = container.into_data();
        insert_decoration_fragment(&mut children, fragment);
        sort_decoration_fragments(&mut children);
        fragments.insert(
            container_index,
            new!(DecorationFragment {
                range: container_range,
                constructs,
                children,
            }),
        );
        return;
    }
    fragments.push(fragment);
    sort_decoration_fragments(fragments);
}

#[requires(true)]
#[ensures(true)]
fn sort_decoration_fragments(fragments: &mut [DecorationFragment]) {
    fragments.sort_by_key(|fragment| {
        fragment.range.map_or((usize::MAX, usize::MAX), |range| {
            (range.byte_start, range.byte_end)
        })
    });
}

/// Keep the span fragments and drop the text fragments.
///
/// The loop reads `cancellation` once per fragment.
/// The result is `Interrupted` only when that flag is set.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn collect_decoration_fragments(
    fragments: Vec<BracketSourceFragment>,
    cancellation: &CancellationToken,
) -> Result<Vec<DecorationFragment>, Interrupted> {
    let mut collected = Vec::with_capacity(fragments.len());
    for fragment in fragments {
        if cancellation.is_cancelled() {
            return Err(Interrupted);
        }
        match fragment {
            BracketSourceFragment::Text { .. } => {}
            BracketSourceFragment::Span {
                range,
                constructs,
                children,
            } => {
                let children = collect_decoration_fragments(children, cancellation)?;
                collected.push(new!(DecorationFragment {
                    range,
                    constructs,
                    children,
                }));
            }
        }
    }
    Ok(collected)
}

#[requires(query_range.byte_end <= line_index.byte_len())]
#[ensures(true)]
fn collect_structure_inlays(
    fragments: &[DecorationFragment],
    profile: &DecorationProfile,
    query_range: &SourceSpan,
    line_index: &LineIndex,
    depth: usize,
    inlays: &mut Vec<StructureInlay>,
) {
    for fragment in fragments {
        let labels = profile.boundary_labels(depth, &fragment.constructs);
        if let (Some(range), Some(labels)) = (fragment.range, labels)
            && anchor_is_in_range(range.byte_start, query_range, line_index.byte_len())
        {
            inlays.push(structure_inlay(
                range.byte_start,
                labels.open,
                StructureInlayKind::Open,
                line_index,
            ));
        }

        collect_structure_inlays(
            &fragment.children,
            profile,
            query_range,
            line_index,
            depth
                .checked_add(1)
                .expect("a syntax tree cannot exhaust usize nesting depth"),
            inlays,
        );

        if let (Some(range), Some(labels)) = (fragment.range, labels)
            && anchor_is_in_range(range.byte_end, query_range, line_index.byte_len())
        {
            inlays.push(structure_inlay(
                range.byte_end,
                labels.close,
                StructureInlayKind::Close,
                line_index,
            ));
        }
    }
}

#[requires(query_range.byte_end <= document_byte_len)]
#[ensures(ret -> (query_range.byte_start < query_range.byte_end && query_range.byte_start <= byte_offset && byte_offset <= query_range.byte_end))]
pub(super) fn anchor_is_in_range(
    byte_offset: usize,
    query_range: &SourceSpan,
    document_byte_len: usize,
) -> bool {
    query_range.byte_start < query_range.byte_end
        && query_range.byte_start <= byte_offset
        && (byte_offset < query_range.byte_end
            || (byte_offset == query_range.byte_end && query_range.byte_end == document_byte_len))
}

#[requires(byte_offset <= line_index.byte_len())]
#[requires(!label.is_empty())]
#[ensures(ret.anchor.byte_start == byte_offset)]
fn structure_inlay(
    byte_offset: usize,
    label: &str,
    kind: StructureInlayKind,
    line_index: &LineIndex,
) -> StructureInlay {
    let offsets = line_index.offsets_for_byte(byte_offset);
    assert_eq!(
        offsets.byte, byte_offset,
        "tree-anchored bracket ranges must end on Unicode scalar boundaries",
    );
    let anchor = SourceSpan::new(None, byte_offset, byte_offset, offsets.char, offsets.char)
        .expect("equal source offsets are ordered");
    new!(StructureInlay {
        anchor,
        label: label.to_owned(),
        kind,
    })
}

#[requires(true)]
#[ensures(!ret.0.is_empty() && !ret.1.is_empty())]
fn raw_bracket_pair(depth: usize) -> (&'static str, &'static str) {
    match depth % 3 {
        0 => ("(", ")"),
        1 => ("[", "]"),
        _ => ("{", "}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use bityzba::data;

    use super::*;
    use crate::{InlayKind, InlayOptions, Position, PositionEncoding, PositionRange};

    const STRUCTURE_INLAY_SNAPSHOT: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/structure-inlays.snapshot.txt",
    ));

    // Recovery tries the regular-text boundary first. It skips the first paragraph marker
    // and its sentence. Issue #979 records this order. The snapshot records the current output.
    const DOCUMENT_SCALE_RECOVERED_SOURCE: &str = concat!(
        "ni'o\n",
        ".i mi cusku lu do cusku lu mi klama li'u li'u\n",
        "ni'o\n",
        ".i do ku viska le mlatu\n",
        "ni'o\n",
        ".i mi tavla lu do klama li'u\n",
    );

    #[requires(true)]
    #[ensures(ret.byte_end == snapshot.text.len())]
    fn whole_document_span(snapshot: &DocumentSnapshot) -> SourceSpan {
        SourceSpan::new(
            None,
            0,
            snapshot.text.len(),
            0,
            snapshot.line_index.char_len(),
        )
        .expect("whole-document offsets are ordered")
    }

    #[requires(true)]
    #[ensures(matches!(ret, DecorationProfile::RawBrackets { .. }))]
    fn raw_profile(
        max_nesting_depth: Option<usize>,
        constructs: StructureConstructFilter,
    ) -> DecorationProfile {
        DecorationProfile::RawBrackets {
            options: RawBracketsOptions {
                max_nesting_depth,
                constructs,
            },
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_profiles_match_tree_anchored_golden() {
        let fixtures = [
            (
                "nested-quotes",
                "mi cusku lu do cusku lu mi klama li'u li'u\n",
            ),
            ("recovered-mid-document", "mi ku i do viska le mlatu\n"),
            ("document-scale-recovered", DOCUMENT_SCALE_RECOVERED_SOURCE),
        ];
        let profiles = [
            ("full", raw_profile(None, StructureConstructFilter::All)),
            (
                "depth-2",
                raw_profile(Some(2), StructureConstructFilter::All),
            ),
            (
                "sumti-boundaries",
                raw_profile(None, StructureConstructFilter::SumtiBoundaries),
            ),
            (
                "bridi-tails",
                raw_profile(None, StructureConstructFilter::BridiTails),
            ),
        ];
        let mut actual = String::new();

        for (fixture_index, (fixture_name, source)) in fixtures.into_iter().enumerate() {
            if fixture_index > 0 {
                actual.push('\n');
            }
            let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
            writeln!(actual, "fixture {fixture_name}").expect("string writes cannot fail");
            writeln!(actual, "source {source:?}").expect("string writes cannot fail");
            writeln!(
                actual,
                "parse {}",
                match snapshot.parse.as_data() {
                    data!(SyntaxRecoveryParse::Valid { .. }) => "valid",
                    data!(SyntaxRecoveryParse::Recovered { .. }) => "recovered",
                    data!(SyntaxRecoveryParse::Interrupted) => "interrupted",
                    data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { .. }) =>
                        "invalid token order",
                },
            )
            .expect("string writes cannot fail");

            for (profile_name, profile) in &profiles {
                writeln!(actual, "profile {profile_name}").expect("string writes cannot fail");
                for inlay in snapshot.structure_inlays(profile, &whole_document_span(&snapshot)) {
                    let position = snapshot
                        .line_index
                        .position_for_byte(inlay.anchor.byte_start, PositionEncoding::Utf32);
                    writeln!(
                        actual,
                        "  {}:{} byte={} {:?} {:?}",
                        position.line,
                        position.column,
                        inlay.anchor.byte_start,
                        inlay.kind,
                        inlay.label,
                    )
                    .expect("string writes cannot fail");
                }
            }
        }

        assert_eq!(actual, STRUCTURE_INLAY_SNAPSHOT);
    }

    #[requires(start <= end)]
    #[ensures(true)]
    fn default_inlays_for_positions(
        snapshot: &DocumentSnapshot,
        start: Position,
        end: Position,
        encoding: PositionEncoding,
    ) -> Vec<(usize, String)> {
        let positions = PositionRange::new(start, end);
        let range = snapshot
            .line_index
            .span_for_positions(&positions, encoding, None);
        let structure = snapshot.structure_inlays(&DecorationProfile::default(), &range);
        let all = snapshot.inlays(&InlayOptions::default(), &range);
        assert_eq!(all.len(), structure.len());
        for (inlay, expected) in all.iter().zip(&structure) {
            assert_eq!(inlay.anchor, expected.anchor);
            assert_eq!(inlay.label, expected.label);
            assert_eq!(
                inlay.kind,
                InlayKind::Structure {
                    boundary: expected.kind,
                }
            );
        }
        structure
            .into_iter()
            .map(|inlay| {
                let inlay = inlay.into_data();
                let anchor_positions = snapshot
                    .line_index
                    .positions_for_span(&inlay.anchor, encoding);
                assert_eq!(anchor_positions.start, anchor_positions.end);
                assert_eq!(anchor_positions.start.line, 0);
                (anchor_positions.start.column, inlay.label)
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_closing_inlays_include_full_and_clamped_requests_without_newline() {
        let snapshot = DocumentSnapshot::new("mi klama".to_owned(), 1);
        let expected = vec![(0, "(".to_owned()), (8, ")".to_owned())];
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 0),
                Position::new(0, 8),
                PositionEncoding::Utf16,
            ),
            expected,
        );
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 0),
                Position::new(10, 0),
                PositionEncoding::Utf16,
            ),
            expected,
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_closing_inlays_include_final_byte_request() {
        let snapshot = DocumentSnapshot::new("mi klama".to_owned(), 1);
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 7),
                Position::new(0, 8),
                PositionEncoding::Utf8,
            ),
            vec![(8, ")".to_owned())],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_inlay_controls_keep_empty_and_newline_requests_unchanged() {
        let no_eol = DocumentSnapshot::new("mi klama".to_owned(), 1);
        assert_eq!(
            default_inlays_for_positions(
                &no_eol,
                Position::new(0, 8),
                Position::new(0, 8),
                PositionEncoding::Utf16,
            ),
            Vec::<(usize, String)>::new(),
        );
        assert_eq!(
            default_inlays_for_positions(
                &no_eol,
                Position::new(0, 8),
                Position::new(10, 0),
                PositionEncoding::Utf16,
            ),
            Vec::<(usize, String)>::new(),
        );

        let expected = vec![(0, "(".to_owned()), (8, ")".to_owned())];
        let lf = DocumentSnapshot::new("mi klama\n".to_owned(), 1);
        let crlf = DocumentSnapshot::new("mi klama\r\n".to_owned(), 1);
        assert_eq!(
            default_inlays_for_positions(
                &lf,
                Position::new(0, 0),
                Position::new(1, 0),
                PositionEncoding::Utf16,
            ),
            expected,
        );
        assert_eq!(
            default_inlays_for_positions(
                &crlf,
                Position::new(0, 0),
                Position::new(1, 0),
                PositionEncoding::Utf16,
            ),
            expected,
        );
        assert_eq!(
            default_inlays_for_positions(
                &lf,
                Position::new(0, 0),
                Position::new(0, 8),
                PositionEncoding::Utf16,
            ),
            vec![(0, "(".to_owned())],
        );
        assert_eq!(
            default_inlays_for_positions(
                &lf,
                Position::new(0, 8),
                Position::new(1, 0),
                PositionEncoding::Utf16,
            ),
            vec![(8, ")".to_owned())],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_closing_inlays_split_adjacent_requests_without_duplication() {
        let snapshot = DocumentSnapshot::new("mi viska lo mlatu".to_owned(), 1);
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 0),
                Position::new(0, 9),
                PositionEncoding::Utf8,
            ),
            vec![(0, "(".to_owned()), (3, "[".to_owned())],
        );
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 9),
                Position::new(0, 17),
                PositionEncoding::Utf8,
            ),
            vec![
                (9, "{".to_owned()),
                (17, "}".to_owned()),
                (17, "]".to_owned()),
                (17, ")".to_owned()),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_closing_inlays_keep_all_recovered_closes_at_eof() {
        let snapshot = DocumentSnapshot::new("mi ku i do viska le mlatu".to_owned(), 1);
        assert!(matches!(
            snapshot.parse.as_data(),
            data!(SyntaxRecoveryParse::Recovered { .. })
        ));
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 24),
                Position::new(0, 25),
                PositionEncoding::Utf8,
            ),
            vec![
                (25, "}".to_owned()),
                (25, "]".to_owned()),
                (25, ")".to_owned()),
                (25, "}".to_owned()),
                (25, "]".to_owned()),
                (25, ")".to_owned()),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn eof_closing_inlays_keep_multibyte_close_in_utf8_and_utf16() {
        let snapshot = DocumentSnapshot::new("mí klama".to_owned(), 1);
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 0),
                Position::new(0, 9),
                PositionEncoding::Utf8,
            ),
            vec![(0, "(".to_owned()), (9, ")".to_owned())],
        );
        assert_eq!(
            default_inlays_for_positions(
                &snapshot,
                Position::new(0, 0),
                Position::new(0, 8),
                PositionEncoding::Utf16,
            ),
            vec![(0, "(".to_owned()), (8, ")".to_owned())],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_quotes_depth_and_range_are_structural() {
        let nested_source = "mi cusku lu do cusku lu mi klama li'u li'u\n";
        let nested = DocumentSnapshot::new(nested_source.to_owned(), 1);
        let nested_range = whole_document_span(&nested);
        let full = nested.structure_inlays(&DecorationProfile::default(), &nested_range);
        let depth_two = nested.structure_inlays(
            &raw_profile(Some(2), StructureConstructFilter::All),
            &nested_range,
        );
        assert!(!full.is_empty());
        assert!(depth_two.len() < full.len());
        assert!(
            nested
                .structure_inlays(
                    &raw_profile(Some(0), StructureConstructFilter::All),
                    &nested_range,
                )
                .is_empty(),
            "a zero depth limit suppresses every structural level",
        );
        let quoted_start = nested_source.find("do cusku").expect("quoted text fixture");
        let quoted_end = nested_source
            .rfind("li'u")
            .expect("outer quote terminator fixture");
        assert!(
            full.iter().any(|inlay| {
                quoted_start < inlay.anchor.byte_start && inlay.anchor.byte_start < quoted_end
            }),
            "nested quote syntax must retain anchors inside its quoted text",
        );

        let recovered_source = "mi ku i do viska le mlatu\n";
        let recovered = DocumentSnapshot::new(recovered_source.to_owned(), 1);
        assert!(matches!(
            recovered.parse.as_data(),
            data!(SyntaxRecoveryParse::Recovered { .. })
        ));
        let recovered_inlays = recovered.structure_inlays(
            &DecorationProfile::default(),
            &whole_document_span(&recovered),
        );
        assert!(
            recovered_inlays
                .iter()
                .any(|inlay| inlay.anchor.byte_start > "mi ku".len()),
            "recovered syntax after the error must still produce inlays",
        );

        let subset_start = recovered_source.find("do").expect("subset fixture");
        let subset_end = recovered_source.len() - 1;
        let positions = PositionRange::new(
            recovered
                .line_index
                .position_for_byte(subset_start, PositionEncoding::Utf32),
            recovered
                .line_index
                .position_for_byte(subset_end, PositionEncoding::Utf32),
        );
        let subset_range =
            recovered
                .line_index
                .span_for_positions(&positions, PositionEncoding::Utf32, None);
        let subset = recovered.structure_inlays(&DecorationProfile::default(), &subset_range);
        assert!(!subset.is_empty());
        assert!(subset.len() < recovered_inlays.len());
        assert!(subset.iter().all(|inlay| {
            subset_range.byte_start <= inlay.anchor.byte_start
                && inlay.anchor.byte_start < subset_range.byte_end
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn document_scale_recovery_preserves_inner_density_across_paragraphs() {
        let snapshot = DocumentSnapshot::new(DOCUMENT_SCALE_RECOVERED_SOURCE.to_owned(), 1);
        assert!(matches!(
            snapshot.parse.as_data(),
            data!(SyntaxRecoveryParse::Recovered { .. })
        ));
        let inlays = snapshot.structure_inlays(
            &DecorationProfile::default(),
            &whole_document_span(&snapshot),
        );
        assert!(
            inlays.len() >= 30,
            "a recovered multi-paragraph document must retain dense inner structure; got {} hints",
            inlays.len(),
        );

        let first_paragraph_start = DOCUMENT_SCALE_RECOVERED_SOURCE
            .find("mi cusku")
            .expect("first paragraph marker");
        let second_paragraph_start = DOCUMENT_SCALE_RECOVERED_SOURCE
            .find("do ku")
            .expect("second paragraph marker");
        let third_paragraph_start = DOCUMENT_SCALE_RECOVERED_SOURCE
            .find("mi tavla")
            .expect("third paragraph marker");
        let paragraph_ranges = [
            (first_paragraph_start, second_paragraph_start),
            (second_paragraph_start, third_paragraph_start),
            (third_paragraph_start, DOCUMENT_SCALE_RECOVERED_SOURCE.len()),
        ];
        for (paragraph_index, (start, end)) in paragraph_ranges.into_iter().enumerate() {
            let inner_count = inlays
                .iter()
                .filter(|inlay| start < inlay.anchor.byte_start && inlay.anchor.byte_start < end)
                .count();
            assert!(
                inner_count >= 3,
                "paragraph {} must retain inner structure, got {inner_count} hints",
                paragraph_index + 1,
            );
        }
    }
}
