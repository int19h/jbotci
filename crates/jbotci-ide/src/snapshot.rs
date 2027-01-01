use once_cell::sync::OnceCell;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_diagnostics::{Diagnostic, DiagnosticLabel};
use jbotci_interrupt::{CancellationToken, Interrupted};
use jbotci_morphology::{RecoveredMorphologySegmentation, WordLike};
use jbotci_source::SourceSpan;
use jbotci_syntax::{SyntaxRecoveryParse, SyntaxRecoveryParseData};
use jbotci_web_core::GentufaSourceAnalysis;
#[cfg(test)]
use jbotci_web_core::{
    GentufaWebOptions, analyze_gentufa_morphology_indexed, complete_gentufa_indexed_analysis,
};

use crate::{LineIndex, PositionEncoding, PositionRange};

mod completion;
mod hover;
mod incremental_diagnostics;
mod inlays;
mod semantic_tokens;
mod structure_inlays;
mod tree_regions;

pub use completion::{
    COMPLETION_GRAMMAR_TIME_LIMIT, CompletionCancellationToken, CompletionDocumentationHandle,
    CompletionIncompleteReason, CompletionInterpretation, CompletionItem, CompletionKind,
    CompletionProvenance, CompletionProvenanceData, CompletionResult, CompletionResultData,
    completion_documentation_markdown,
};
pub use hover::HoverContent;
pub use incremental_diagnostics::{
    DiagnosticSnapshot, IndexedDocumentAnalysis, PreparedDocumentAnalysis,
};
pub use inlays::{Inlay, InlayKind, InlayOptions, StructureBracketInlayOptions};
pub use semantic_tokens::{SemanticToken, SemanticTokenKind};
use structure_inlays::{DecorationFragment, build_decoration_fragments};
pub use structure_inlays::{
    DecorationProfile, RawBracketsOptions, StructureConstructFilter, StructureInlay,
    StructureInlayKind,
};
use tree_regions::TreeRegionProjection;
pub use tree_regions::{FoldingRange, SelectionRangeChain};

/// The immutable word stream and its source coordinates, available before syntax.
#[invariant(words.words.len() == word_spans.len(), "every segmented word has one query span")]
#[invariant(text.len() == line_index.byte_len(), "text and line index byte lengths must agree")]
#[expensive_invariant(text.as_ref() == line_index.text(), "text and line index content must agree")]
#[expensive_invariant(semantic_tokens.windows(2).all(|tokens| tokens[0].span.char_end <= tokens[1].span.char_start), "semantic tokens must be in source order and non-overlapping")]
#[derive(Debug, Clone)]
pub struct WordSnapshot {
    pub text: Arc<str>,
    pub version: i64,
    pub line_index: LineIndex,
    pub words: Arc<RecoveredMorphologySegmentation>,
    word_spans: Vec<SourceSpan>,
    semantic_tokens: Vec<SemanticToken>,
}

/// A grammar result and its independently shared display projections.
#[invariant(!matches!(parse.as_data(), data!(SyntaxRecoveryParse::Interrupted)))]
#[derive(Debug, Clone)]
pub struct DocumentSnapshot {
    word_snapshot: Arc<WordSnapshot>,
    pub parse: SyntaxRecoveryParse,
    pub diagnostics: Vec<Diagnostic>,
    structure_fragments: OnceCell<Vec<DecorationFragment>>,
    tree_regions: OnceCell<TreeRegionProjection>,
}

impl std::ops::Deref for DocumentSnapshotData {
    type Target = WordSnapshot;
    #[requires(true)]
    #[ensures(std::ptr::eq(ret, self.word_snapshot.as_ref()))]
    fn deref(&self) -> &Self::Target {
        &self.word_snapshot
    }
}

impl DocumentSnapshot {
    #[requires(true)]
    #[ensures(ret.version == version)]
    #[ensures(std::ptr::eq(ret.text.as_ref(), ret.line_index.text()))]
    pub fn new(text: String, version: i64) -> Self {
        let never = CancellationToken::never();
        PreparedDocumentAnalysis::prepare_indexed(LineIndex::new(Arc::from(text)), version, &never)
            .and_then(|prepared| prepared.confirm(&never))
            .expect("a never token cannot interrupt analysis")
    }

    #[requires(Arc::ptr_eq(&words.words, &analysis.morphology))]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn from_analysis(
        words: Arc<WordSnapshot>,
        analysis: GentufaSourceAnalysis,
        cancellation: &CancellationToken,
    ) -> Result<Self, Interrupted> {
        let analysis = analysis.into_data();
        if cancellation.is_cancelled()
            || matches!(
                analysis.parse.as_data(),
                data!(SyntaxRecoveryParse::Interrupted)
            )
        {
            return Err(Interrupted);
        }
        Ok(new!(DocumentSnapshot {
            word_snapshot: words,
            parse: analysis.parse,
            diagnostics: analysis.diagnostics,
            structure_fragments: OnceCell::new(),
            tree_regions: OnceCell::new(),
        }))
    }

    /// Initialize only the requested projection. Interruption leaves the cell empty.
    #[requires(true)]
    #[ensures(ret.is_ok() == self.structure_fragments.get().is_some() || cancellation.is_cancelled_uninstrumented())]
    #[bityzba::expensive_ensures(self.structure_fragments.get().is_none_or(|fragments| fragments.iter().all(|fragment| fragment.ranges_are_within(self.text.len()))))]
    pub fn prepare_brackets(&self, cancellation: &CancellationToken) -> Result<(), Interrupted> {
        self.structure_fragments
            .get_or_try_init(|| {
                build_decoration_fragments(
                    &self.parse,
                    self.line_index.indexed_source(),
                    cancellation,
                )
            })
            .map(|_| ())
    }

    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[bityzba::expensive_ensures(self.tree_regions.get().is_none_or(|regions| regions.ranges_are_within(self.text.len(), self.line_index.char_len())))]
    pub fn prepare_regions(&self, cancellation: &CancellationToken) -> Result<(), Interrupted> {
        self.tree_regions
            .get_or_try_init(|| {
                TreeRegionProjection::build(
                    &self.parse,
                    &self.words.words,
                    &self.line_index,
                    cancellation,
                )
            })
            .map(|_| ())
    }

    #[requires(true)]
    #[ensures(true)]
    fn regions(&self) -> &TreeRegionProjection {
        self.prepare_regions(&CancellationToken::never())
            .expect("uncancelled regions");
        self.tree_regions.get().expect("initialized regions")
    }

    /// Iterate diagnostics and lazily resolved labels without per-query allocation.
    #[requires(true)]
    #[ensures(ret.len() == self.diagnostics.len())]
    pub fn diagnostics(
        &self,
        encoding: PositionEncoding,
    ) -> impl ExactSizeIterator<Item = ResolvedDiagnostic<'_>> + '_ {
        self.diagnostics.iter().map(move |diagnostic| {
            new!(ResolvedDiagnostic {
                diagnostic,
                line_index: &self.line_index,
                encoding,
            })
        })
    }
}

impl WordSnapshot {
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn build(
        line_index: LineIndex,
        version: i64,
        words: Arc<RecoveredMorphologySegmentation>,
        cancellation: &CancellationToken,
    ) -> Result<Self, Interrupted> {
        let word_spans = word_spans(&words.words, cancellation)?;
        let semantic_tokens =
            semantic_tokens::build_semantic_tokens(&words.words, &word_spans, cancellation)?;
        Ok(new!(WordSnapshot {
            text: line_index.shared_text(),
            version,
            line_index,
            words,
            word_spans,
            semantic_tokens
        }))
    }

    /// Find the recovered morphology item whose full char span contains `offset`.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|word| word.span.char_start <= offset && offset < word.span.char_end))]
    pub fn word_at(&self, offset: usize) -> Option<WordAt<'_>> {
        let index = self
            .word_spans
            .partition_point(|span| span.char_end <= offset);
        let span = self.word_spans.get(index)?;
        if offset < span.char_start || span.char_end <= offset {
            return None;
        }
        Some(new!(WordAt {
            word: &self.words.words[index],
            span,
            index,
        }))
    }

    /// Iterate morphology-derived semantic tokens in source order.
    ///
    /// Token spans stay in source coordinates so transport adapters can resolve
    /// them through [`LineIndex`] using their negotiated position encoding.
    #[requires(true)]
    #[ensures(ret.len() == self.semantic_tokens.len())]
    pub fn semantic_tokens(&self) -> impl ExactSizeIterator<Item = &SemanticToken> {
        self.semantic_tokens.iter()
    }
}

/// A diagnostic reference whose labels can be viewed in one position encoding.
#[invariant(!diagnostic.labels.is_empty())]
#[derive(Debug, Clone, Copy)]
pub struct ResolvedDiagnostic<'snapshot> {
    pub diagnostic: &'snapshot Diagnostic,
    line_index: &'snapshot LineIndex,
    encoding: PositionEncoding,
}

impl<'snapshot> ResolvedDiagnostic<'snapshot> {
    #[requires(true)]
    #[ensures(ret.len() == self.diagnostic.labels.len())]
    pub fn labels(&self) -> impl ExactSizeIterator<Item = ResolvedLabel<'snapshot>> + '_ {
        self.diagnostic.labels.iter().map(|label| {
            new!(ResolvedLabel {
                label,
                span: &label.span,
                positions: self
                    .line_index
                    .positions_for_span(&label.span, self.encoding),
            })
        })
    }
}

/// One primary or secondary diagnostic label resolved to editor positions.
#[invariant(positions.start <= positions.end)]
#[derive(Debug, Clone, Copy)]
pub struct ResolvedLabel<'snapshot> {
    pub label: &'snapshot DiagnosticLabel,
    pub span: &'snapshot SourceSpan,
    pub positions: PositionRange,
}

/// A recovered morphology item and its full half-open source span.
#[invariant(span.byte_start < span.byte_end && span.char_start < span.char_end)]
#[derive(Debug, Clone, Copy)]
pub struct WordAt<'snapshot> {
    pub word: &'snapshot WordLike,
    pub span: &'snapshot SourceSpan,
    index: usize,
}

/// The full source span of each word.
///
/// The loop reads `cancellation` once per word.
/// The result is `Interrupted` only when that flag is set.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|spans| spans.len() == words.len()))]
fn word_spans(
    words: &[WordLike],
    cancellation: &CancellationToken,
) -> Result<Vec<SourceSpan>, Interrupted> {
    let mut result = Vec::with_capacity(words.len());
    let mut component_spans = Vec::new();
    for word in words {
        if cancellation.is_cancelled() {
            return Err(Interrupted);
        }
        component_spans.clear();
        word.source_spans_into(&mut component_spans);
        let first = component_spans
            .first()
            .expect("every morphology word-like has at least one source component");
        let last = component_spans
            .last()
            .expect("every morphology word-like has at least one source component");
        result.push(
            SourceSpan::new(
                first.source_id.clone(),
                first.byte_start,
                last.byte_end,
                first.char_start,
                last.char_end,
            )
            .expect("ordered word components must produce an ordered full span"),
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_web_core::{GentufaWebResult, parse_gentufa_indexed_for_web};

    #[requires(true)]
    #[ensures(true)]
    fn web_diagnostics(source: &str) -> Vec<Diagnostic> {
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(source),
            &GentufaWebOptions::default(),
        );
        match result {
            GentufaWebResult::Blank => Vec::new(),
            GentufaWebResult::Success(success) => success.diagnostics,
            GentufaWebResult::Error(error) => error.diagnostics,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn snapshot_reparses_skipped_statements_with_one_source_index() {
        use jbotci_source::measure_source_index_work;

        let statements = 12;
        let text = format!(
            "ku\n{}{}",
            ".i mi klama lo\n".repeat(statements),
            " ".repeat(4096)
        );
        let document_scalars = text.chars().count();
        let (snapshot, work) = measure_source_index_work(|| {
            let snapshot = DocumentSnapshot::new(text, 1);
            assert!(snapshot.structure_fragments.get().is_none());
            assert!(snapshot.tree_regions.get().is_none());
            snapshot
                .prepare_brackets(&CancellationToken::never())
                .unwrap();
            assert!(snapshot.tree_regions.get().is_none());
            let brackets = snapshot.structure_fragments.get().unwrap().as_ptr();
            snapshot
                .prepare_brackets(&CancellationToken::never())
                .unwrap();
            assert_eq!(
                brackets,
                snapshot.structure_fragments.get().unwrap().as_ptr()
            );
            let cancelled = jbotci_interrupt::CancellationSource::new();
            cancelled.cancel();
            assert_eq!(
                snapshot.prepare_regions(&cancelled.token()),
                Err(Interrupted)
            );
            assert!(snapshot.tree_regions.get().is_none());
            snapshot
                .prepare_regions(&CancellationToken::never())
                .unwrap();
            snapshot
        });

        assert_eq!(snapshot.diagnostics.len(), 1);
        assert_eq!(snapshot.diagnostics[0].code, "syntax.unexpected-cmavo");
        assert_eq!(work.table_builds, 1, "{work:?}");
        assert_eq!(work.indexed_scalars, document_scalars, "{work:?}");
        eprintln!("{statements} broken statements: {work:?}");
    }

    /// A flag that the owner sets during the bracket walk of a parsed document
    /// stops the projection. The walk reads the same flag, and the result is `Interrupted`.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_flag_set_inside_the_bracket_walk_leaves_the_cell_empty() {
        let stage = jbotci_interrupt::CancellationStage::new("output.sexpr-build");
        for (source_text, recovered) in [
            ("lo prenu cu broda .i ".repeat(24), false),
            ("ku\n.i mi klama lo\n.i do cadzu lo\n".to_owned(), true),
        ] {
            let line_index = LineIndex::new(Arc::from(source_text));
            let options = GentufaWebOptions::default();
            let never = CancellationToken::never();
            let morphology =
                analyze_gentufa_morphology_indexed(line_index.indexed_source(), &options, &never)
                    .expect("the default dialect compiles and a never token does not stop");
            let analysis = complete_gentufa_indexed_analysis(
                line_index.indexed_source(),
                &options,
                morphology,
                &never,
            );
            assert_eq!(
                matches!(
                    analysis.parse.as_data(),
                    data!(SyntaxRecoveryParse::Recovered { .. })
                ),
                recovered
            );
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            observer.arm_at_first_work(&source, stage);
            let words =
                WordSnapshot::build(line_index, 1, Arc::clone(&analysis.morphology), &never)
                    .unwrap();
            let snapshot =
                DocumentSnapshot::from_analysis(Arc::new(words), analysis, &never).unwrap();
            let result = snapshot.prepare_brackets(&token);
            assert!(observer.trigger_fired(), "recovered={recovered}");
            assert!(
                observer.work_saw(stage, &token),
                "recovered={recovered}: the walk must read the generation flag"
            );
            assert_eq!(result, Err(Interrupted), "recovered={recovered}");
            assert!(snapshot.structure_fragments.get().is_none());
            snapshot.prepare_brackets(&never).unwrap();
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_set_flag_stops_the_skipped_statement_reparses() {
        // The leading `ku` makes recovery skip the statements after it.
        // Each projection then reparses those statements one by one.
        let line_index = LineIndex::new(Arc::from("ku\n.i mi klama lo\n.i do cadzu lo\n"));
        let options = GentufaWebOptions::default();
        let never = CancellationToken::never();
        let morphology =
            analyze_gentufa_morphology_indexed(line_index.indexed_source(), &options, &never)
                .expect("the default dialect compiles and a never token does not stop");
        let analysis = complete_gentufa_indexed_analysis(
            line_index.indexed_source(),
            &options,
            morphology,
            &never,
        );
        assert!(matches!(
            analysis.parse.as_data(),
            data!(SyntaxRecoveryParse::Recovered { .. })
        ));
        let cancelled = jbotci_interrupt::CancellationSource::new();
        cancelled.cancel();
        let cancelled = cancelled.token();

        assert!(
            build_decoration_fragments(&analysis.parse, line_index.indexed_source(), &never)
                .is_ok()
        );
        assert_eq!(
            build_decoration_fragments(&analysis.parse, line_index.indexed_source(), &cancelled)
                .err(),
            Some(Interrupted),
            "the structure reparse must read the flag"
        );
        assert!(
            TreeRegionProjection::build(
                &analysis.parse,
                &analysis.morphology.words,
                &line_index,
                &never
            )
            .is_ok()
        );
        assert_eq!(
            TreeRegionProjection::build(
                &analysis.parse,
                &analysis.morphology.words,
                &line_index,
                &cancelled
            )
            .err(),
            Some(Interrupted),
            "the region reparse must read the flag"
        );
        assert_eq!(
            WordSnapshot::build(line_index, 1, Arc::clone(&analysis.morphology), &cancelled).err(),
            Some(Interrupted)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn snapshot_diagnostics_equal_web_orchestration() {
        for source in ["mi klama", "mi ku i do", "mi @ do"] {
            let snapshot = DocumentSnapshot::new(source.to_owned(), 17);
            assert_eq!(snapshot.diagnostics, web_diagnostics(source), "{source:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_generated_syntax_warning_preserves_snapshot_web_equivalence() {
        const SOURCE: &str = "mi cusku zo'oi kitten";
        let snapshot = DocumentSnapshot::new(SOURCE.to_owned(), 17);
        let web = web_diagnostics(SOURCE);

        assert_eq!(snapshot.diagnostics, web);
        assert_eq!(snapshot.diagnostics.len(), 1);
        assert_eq!(
            snapshot.diagnostics[0].code,
            "syntax.warning.experimental-zoh-oi-quote",
        );
        assert_eq!(
            snapshot.diagnostics[0].severity,
            jbotci_diagnostics::DiagnosticSeverity::Warning,
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostics_resolve_primary_and_secondary_labels() {
        let snapshot = DocumentSnapshot::new("mi ku i do".to_owned(), 1);
        let resolved = snapshot
            .diagnostics(PositionEncoding::Utf16)
            .next()
            .expect("recovered syntax must report a diagnostic");
        let labels = resolved.labels().collect::<Vec<_>>();
        assert_eq!(labels.len(), resolved.diagnostic.labels.len());
        assert!(labels.iter().any(|label| label.label.primary));
        assert!(
            labels
                .iter()
                .all(|label| label.positions.start <= label.positions.end)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_at_uses_adjacent_morphology_spans_without_text_scanning() {
        let snapshot = DocumentSnapshot::new("lenu mi klama".to_owned(), -4);
        let le = snapshot.word_at(0).expect("le must cover the first char");
        assert_eq!((le.span.char_start, le.span.char_end), (0, 2));
        assert_eq!(snapshot.word_at(1).map(|word| word.span), Some(le.span));
        let nu = snapshot
            .word_at(2)
            .expect("nu must begin without whitespace");
        assert_eq!((nu.span.char_start, nu.span.char_end), (2, 4));
        assert!(
            snapshot.word_at(4).is_none(),
            "inter-word whitespace is not a word"
        );
        assert_eq!(
            snapshot.version, -4,
            "document versions are opaque signed values"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn semantic_token_fixtures_cover_the_complete_legend() {
        let fixtures: &[(&str, &[SemanticTokenKind])] = &[
            ("klama", &[SemanticTokenKind::Gismu]),
            ("lojybau", &[SemanticTokenKind::Lujvo]),
            ("djarspageti", &[SemanticTokenKind::Fuhivla]),
            (".alis.", &[SemanticTokenKind::Cmevla]),
            ("mi", &[SemanticTokenKind::SumtiWord]),
            ("go'i", &[SemanticTokenKind::SelbriWord]),
            ("je", &[SemanticTokenKind::Connective]),
            ("ku", &[SemanticTokenKind::Terminator]),
            (
                "zo klama",
                &[
                    SemanticTokenKind::QuotationMarker,
                    SemanticTokenKind::String,
                ],
            ),
            ("pa", &[SemanticTokenKind::Number]),
            ("by", &[SemanticTokenKind::Letteral]),
            ("ui", &[SemanticTokenKind::Attitudinal]),
            ("pu", &[SemanticTokenKind::TenseModal]),
            ("cu", &[SemanticTokenKind::Cmavo]),
            (
                "zoi gy non-Lojban text gy",
                &[
                    SemanticTokenKind::QuotationMarker,
                    SemanticTokenKind::QuotationMarker,
                    SemanticTokenKind::String,
                    SemanticTokenKind::QuotationMarker,
                ],
            ),
        ];

        let mut covered = Vec::new();
        for (source, expected) in fixtures {
            let snapshot = DocumentSnapshot::new((*source).to_owned(), 1);
            let actual = snapshot
                .semantic_tokens()
                .map(|token| token.kind)
                .collect::<Vec<_>>();
            assert_eq!(actual, *expected, "{source:?}");
            for kind in actual {
                if !covered.contains(&kind) {
                    covered.push(kind);
                }
            }
        }
        assert!(
            SemanticTokenKind::ALL
                .iter()
                .all(|kind| covered.contains(kind)),
            "fixtures must exercise every advertised token kind: {covered:?}",
        );

        // One token for each restored cmavo, in the color for its class.
        let restored = [
            ("bi'e", SemanticTokenKind::Cmavo),
            ("bo", SemanticTokenKind::Cmavo),
            ("boi", SemanticTokenKind::Terminator),
            ("cei", SemanticTokenKind::Cmavo),
            ("da'o", SemanticTokenKind::Attitudinal),
            ("doi", SemanticTokenKind::Cmavo),
            ("do'u", SemanticTokenKind::Terminator),
            ("fe'e", SemanticTokenKind::TenseModal),
            ("fe'u", SemanticTokenKind::Terminator),
            ("fi'o", SemanticTokenKind::TenseModal),
            ("foi", SemanticTokenKind::Letteral),
            ("fu'e", SemanticTokenKind::Attitudinal),
            ("fu'o", SemanticTokenKind::Attitudinal),
            ("ge'u", SemanticTokenKind::Terminator),
            ("jai", SemanticTokenKind::Cmavo),
            ("ke", SemanticTokenKind::Cmavo),
            ("ke'e", SemanticTokenKind::Terminator),
            ("kei", SemanticTokenKind::Terminator),
            ("ki", SemanticTokenKind::TenseModal),
            ("ku'e", SemanticTokenKind::Terminator),
            ("ku'o", SemanticTokenKind::Terminator),
            ("lu'u", SemanticTokenKind::Terminator),
            ("ma'o", SemanticTokenKind::Cmavo),
            ("me", SemanticTokenKind::SelbriWord),
            ("me'u", SemanticTokenKind::Terminator),
            ("mo'e", SemanticTokenKind::Cmavo),
            ("na'u", SemanticTokenKind::Cmavo),
            ("ni'e", SemanticTokenKind::Cmavo),
            ("nu'a", SemanticTokenKind::SelbriWord),
            ("nu'i", SemanticTokenKind::Cmavo),
            ("nu'u", SemanticTokenKind::Terminator),
            ("pe'o", SemanticTokenKind::Cmavo),
            ("ra'o", SemanticTokenKind::Cmavo),
            ("se'u", SemanticTokenKind::Terminator),
            ("tei", SemanticTokenKind::Letteral),
            ("te'u", SemanticTokenKind::Terminator),
            ("tu'u", SemanticTokenKind::Terminator),
            ("vu'o", SemanticTokenKind::Cmavo),
            ("zi'e", SemanticTokenKind::Connective),
        ];
        for (source, kind) in restored {
            let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
            let actual = snapshot
                .semantic_tokens()
                .map(|token| token.kind)
                .collect::<Vec<_>>();
            assert_eq!(actual, vec![kind], "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn semantic_tokens_preserve_spaceless_boundaries_and_skip_erased_words() {
        let snapshot = DocumentSnapshot::new("lenu".to_owned(), 1);
        let tokens = snapshot.semantic_tokens().collect::<Vec<_>>();
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].kind, SemanticTokenKind::SumtiWord);
        assert_eq!((tokens[0].span.char_start, tokens[0].span.char_end), (0, 2),);
        assert_eq!(tokens[1].kind, SemanticTokenKind::SelbriWord);
        assert_eq!((tokens[1].span.char_start, tokens[1].span.char_end), (2, 4),);

        let erased = DocumentSnapshot::new("mi si do".to_owned(), 1);
        let tokens = erased.semantic_tokens().collect::<Vec<_>>();
        assert_eq!(tokens.len(), 1, "SI and the word it erases stay unstyled");
        assert_eq!(tokens[0].kind, SemanticTokenKind::SumtiWord);
        assert_eq!((tokens[0].span.char_start, tokens[0].span.char_end), (6, 8),);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gismu_hover_snapshots_dictionary_markdown_and_full_span() {
        let hover = DocumentSnapshot::new("klama".to_owned(), 1)
            .hover(0)
            .expect("klama has hover documentation");

        assert_eq!((hover.span.char_start, hover.span.char_end), (0, 5));
        assert_eq!(
            hover.markdown,
            concat!(
                "### `klama` — *gismu*\n\n",
                "𝑥₁ comes/goes to destination 𝑥₂ from origin 𝑥₃ via route 𝑥₄ ",
                "using means/vehicle 𝑥₅.\n\n",
                "**Glosses:** `come`\n\n",
                "**Rafsi:** `kla`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_hover_snapshots_morphology_decomposition_and_component_cards() {
        let hover = DocumentSnapshot::new("sutykla".to_owned(), 1)
            .hover(0)
            .expect("sutykla has hover documentation");

        assert_eq!((hover.span.char_start, hover.span.char_end), (0, 7));
        assert_eq!(
            hover.markdown,
            concat!(
                "### `sutykla` — *lujvo*\n\n",
                "**Decomposition:** `sut`·`y`·`kla` → `sutra` + `klama`\n\n",
                "---\n\n",
                "### `sutra` — *gismu*\n\n",
                "𝑥₁ is fast/swift/quick/hastes/rapid at doing/being/bringing about 𝑥₂ ",
                "\\(event/state\\).\n\n",
                "**Glosses:** `fast`, `quick (fast)`, `rapid`\n\n",
                "**Rafsi:** `sut`\n\n---\n\n",
                "### `klama` — *gismu*\n\n",
                "𝑥₁ comes/goes to destination 𝑥₂ from origin 𝑥₃ via route 𝑥₄ ",
                "using means/vehicle 𝑥₅.\n\n",
                "**Glosses:** `come`\n\n",
                "**Rafsi:** `kla`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_lujvo_hover_prefers_its_own_card() {
        let hover = DocumentSnapshot::new("blari'o".to_owned(), 1)
            .hover(0)
            .expect("blari'o has hover documentation");

        assert!(hover.markdown.starts_with(
            "### `blari'o` — *lujvo*\n\n**Decomposition:** `bla`·`ri'o` → `blanu` + `crino`"
        ));
        assert!(!hover.markdown.contains("**Component definitions**"));
        assert!(!hover.markdown.contains("### `blanu`"));
        assert!(!hover.markdown.contains("### `crino`"));
        assert!(!hover.markdown.contains("**Word type:**"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmavo_sequence_hover_replaces_constituents_and_uses_the_full_span() {
        let snapshot = DocumentSnapshot::new("a'acu'i".to_owned(), 1);
        let first = snapshot.hover(0).expect("a'a has hover documentation");
        let second = snapshot.hover(3).expect("cu'i has hover documentation");

        assert_eq!((first.span.char_start, first.span.char_end), (0, 7));
        assert_eq!((second.span.char_start, second.span.char_end), (0, 7));
        assert_eq!(
            first.markdown,
            concat!(
                "### `a'acu'i` — *cmavo sequence* · **UI\\*1**\n\n",
                "attitudinal: attentive - inattentive - avoiding.\n\n",
                "**Glosses:** `inattentive`",
            ),
        );
        assert_eq!(second.markdown, first.markdown);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unattested_zei_compound_hover_stacks_component_cards() {
        let snapshot = DocumentSnapshot::new("gleki zei py.".to_owned(), 1);
        let expected = concat!(
            "### `gleki zei py` — *ZEI compound*\n\n",
            "---\n\n",
            "### `gleki` — *gismu*\n\n",
            "𝑥₁ is happy/merry/glad/gleeful about 𝑥₂ \\(event/state\\).\n\n",
            "**Glosses:** `happy`\n\n",
            "**Rafsi:** `gei`, `gek`\n\n",
            "---\n\n",
            "### `py` — *cmavo* · **BY2**\n\n",
            "letteral for p.\n\n",
            "**Glosses:** `p`",
        );

        for offset in [0, 7, 11] {
            let hover = snapshot
                .hover(offset)
                .expect("every ZEI compound component has hover documentation");
            assert_eq!((hover.span.char_start, hover.span.char_end), (0, 12));
            assert_eq!(hover.markdown, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn attested_zei_compound_hover_prefers_the_compound_card() {
        let snapshot = DocumentSnapshot::new("a bu zei sance".to_owned(), 1);
        let hover = snapshot
            .hover(6)
            .expect("the attested ZEI compound has hover documentation");

        assert_eq!((hover.span.char_start, hover.span.char_end), (0, 14));
        assert_eq!(
            hover.markdown,
            concat!(
                "### `abu zei sance` — *ZEI compound*\n\n",
                "𝑥₁ is an open/low central unrounded vowel sound produced by 𝑥₂.\n\n",
                "**Glosses:** `A sound (sound of the letter A in Lojban and many other languages)`, ",
                "`low central unrounded vowel (phone)`, `open central unrounded vowel (phone)`, ",
                "`open/low central unrounded vowel sound`",
            ),
        );
        assert!(!hover.markdown.contains("### `abu`"));
        assert!(!hover.markdown.contains("### `sance`"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ziholafti_excerpts_distinguish_plain_and_zei_compound_gleki() {
        const PLAIN_EXCERPT: &str = ".i pe'a lo gleki djedi zo'u";
        const ZEI_EXCERPT: &str = "lo gleki zei py. ku zifre cilce";

        let plain_start = PLAIN_EXCERPT.find("gleki").expect("plain excerpt");
        let plain = DocumentSnapshot::new(PLAIN_EXCERPT.to_owned(), 1)
            .hover(plain_start)
            .expect("plain gleki has hover documentation");
        assert_eq!(
            (plain.span.char_start, plain.span.char_end),
            (plain_start, plain_start + "gleki".len()),
        );
        assert!(plain.markdown.starts_with("### `gleki` — *gismu*"));
        assert!(!plain.markdown.contains("ZEI compound"));

        let zei_start = ZEI_EXCERPT.find("gleki").expect("ZEI excerpt");
        let zei = DocumentSnapshot::new(ZEI_EXCERPT.to_owned(), 1)
            .hover(zei_start)
            .expect("ZEI compound gleki has hover documentation");
        assert_eq!(
            (zei.span.char_start, zei.span.char_end),
            (zei_start, zei_start + "gleki zei py".len()),
        );
        assert!(
            zei.markdown
                .starts_with("### `gleki zei py` — *ZEI compound*")
        );
        assert!(zei.markdown.contains("### `gleki` — *gismu*"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuhivla_and_cmevla_hovers_follow_dictionary_boundary() {
        let fuhivla = DocumentSnapshot::new("djarspageti".to_owned(), 1)
            .hover(0)
            .expect("dictionary fu'ivla has hover documentation");
        assert_eq!(
            fuhivla.markdown,
            concat!(
                "### `djarspageti` — *fu'ivla*\n\n",
                "𝑥₁ is a quantity of spaghetti \\(long, thin cylindrical pasta\\).\n\n",
                "**Glosses:** `spaghetti`",
            ),
        );

        let cmevla = DocumentSnapshot::new(".alis.".to_owned(), 1)
            .hover(1)
            .expect("name word has morphology hover documentation");
        assert_eq!(cmevla.markdown, "### `alis` — *name word \\(cmevla\\)*");
        assert_eq!((cmevla.span.char_start, cmevla.span.char_end), (1, 5));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unknown_dictionary_word_returns_morphological_classification() {
        let hover = DocumentSnapshot::new("brapu".to_owned(), 1)
            .hover(0)
            .expect("valid unknown gismu still has hover documentation");

        assert_eq!(hover.markdown, "### `brapu` — *gismu*");
        assert_eq!((hover.span.char_start, hover.span.char_end), (0, 5));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_invalid_cursor_text_has_no_hover() {
        let snapshot = DocumentSnapshot::new("pruxrpóltyrgaiste".to_owned(), 1);

        assert!(snapshot.hover(0).is_none());
        assert!(snapshot.hover(8).is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lenu_hovers_show_only_the_attested_sequence_card_and_full_span() {
        let snapshot = DocumentSnapshot::new("lenu".to_owned(), 1);
        let le = snapshot.hover(0).expect("le has hover documentation");
        let nu = snapshot.hover(2).expect("nu has hover documentation");

        assert_eq!((le.span.char_start, le.span.char_end), (0, 4));
        assert_eq!((nu.span.char_start, nu.span.char_end), (0, 4));
        assert_eq!(le.markdown, nu.markdown);
        assert_eq!(
            le.markdown,
            concat!(
                "### `lenu` — *cmavo sequence* · **LE\\***\n\n",
                "specific event descriptor: contraction of {le nu} and identical in meaning.\n\n",
                "**Glosses:** `the specific event of`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn minu_hovers_have_no_unattested_sequence_section() {
        let snapshot = DocumentSnapshot::new("minu".to_owned(), 1);
        let mi = snapshot.hover(0).expect("mi has hover documentation");
        let nu = snapshot.hover(2).expect("nu has hover documentation");

        assert_eq!((mi.span.char_start, mi.span.char_end), (0, 2));
        assert_eq!((nu.span.char_start, nu.span.char_end), (2, 4));
        assert_eq!(
            mi.markdown,
            concat!(
                "### `mi` — *cmavo* · **KOhA3**\n\n",
                "pro-sumti: me/we the speaker\\(s\\)/author\\(s\\); identified by self-vocative.\n\n",
                "**Glosses:** `me`, `I`\n\n",
                "**Rafsi:** `mib`",
            ),
        );
        assert_eq!(
            nu.markdown,
            concat!(
                "### `nu` — *cmavo* · **NU**\n\n",
                "abstractor: generalized event abstractor; 𝑥₁ is ",
                "state/process/achievement/activity of \\[bridi\\].\n\n",
                "**Glosses:** `event abstract`\n\n",
                "**Rafsi:** `nun`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn spaced_and_solid_ije_have_identical_je_hover_content() {
        let solid = DocumentSnapshot::new("ije".to_owned(), 1)
            .hover(1)
            .expect("solid je has hover documentation");
        let spaced = DocumentSnapshot::new("i je".to_owned(), 1)
            .hover(2)
            .expect("spaced je has hover documentation");

        assert_eq!((solid.span.char_start, solid.span.char_end), (0, 3));
        assert_eq!((spaced.span.char_start, spaced.span.char_end), (0, 4));
        assert_eq!(solid.markdown, spaced.markdown);
        assert_eq!(
            solid.markdown,
            concat!(
                "### `ije` — *cmavo sequence* · **JA\\***\n\n",
                "logical connective: sentence afterthought and.\n\n",
                "**Glosses:** `sentence and`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ije_hover_contains_no_constituent_card() {
        let hover = DocumentSnapshot::new("ije".to_owned(), 1)
            .hover(1)
            .expect("je has hover documentation");

        assert!(hover.markdown.starts_with("### `ije` — *cmavo sequence*"));
        assert!(
            hover
                .markdown
                .contains("logical connective: sentence afterthought and.")
        );
        assert!(!hover.markdown.contains("### `je`"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn containing_cmavo_sequences_render_only_the_longest_attested_match() {
        let hover = DocumentSnapshot::new("binonovo".to_owned(), 1)
            .hover(0)
            .expect("bi has hover documentation");

        assert_eq!((hover.span.char_start, hover.span.char_end), (0, 8));
        assert!(
            hover
                .markdown
                .starts_with("### `binonovo` — *cmavo sequence*")
        );
        assert!(!hover.markdown.contains("### `binono`"));
        assert!(!hover.markdown.contains("### `bino`"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_payloads_enforce_semantic_hover_boundaries() {
        for (source, payload_offset) in [("zoi gy klama gy", 8), ("la'o gy klama gy", 9)] {
            let snapshot = DocumentSnapshot::new(source.to_owned(), 1);
            assert!(
                snapshot.word_at(payload_offset).is_some(),
                "the outer morphology quote contains its payload in {source:?}",
            );
            assert!(
                snapshot.hover(payload_offset).is_none(),
                "non-Lojban quote payload has no hover in {source:?}",
            );
        }

        let lohu = DocumentSnapshot::new("lo'u klama le'u".to_owned(), 1)
            .hover(5)
            .expect("LOhU payload has morphology-only hover");
        assert_eq!(lohu.markdown, "### `klama` — *gismu*");
        assert_eq!((lohu.span.char_start, lohu.span.char_end), (5, 10));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn whitespace_pause_and_erased_words_have_no_hover() {
        let spaced = DocumentSnapshot::new("mi klama".to_owned(), 1);
        assert!(spaced.hover(2).is_none());

        let cmevla = DocumentSnapshot::new(".alis.".to_owned(), 1);
        assert!(cmevla.hover(0).is_none());
        assert!(cmevla.hover(5).is_none());

        let erased = DocumentSnapshot::new("mi si do".to_owned(), 1);
        assert!(erased.hover(0).is_none(), "SI erased its preceding word");
        assert!(erased.hover(3).is_none(), "the SI eraser is not hoverable");
    }
}
