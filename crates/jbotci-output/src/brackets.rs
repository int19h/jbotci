use crate::budget::ByteLimit;
use bityzba::{data, new};
#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures};
use bityzba::{invariant, requires};
use jbotci_morphology::{
    Cmavo, LeadingPauseContext, Phonemes, ValsiUnit, ValsiUnitData, Word, WordLike, WordLikeData,
};
use jbotci_orthography::render_latin_word_surface_for_script;
use jbotci_syntax::generated_model::{
    AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxTreeNode,
};
use jbotci_syntax::{
    Token, WithIndicators, WithIndicatorsData, elidable_terminator_for_absent_field_ref,
};
use jbotci_tree::{FieldRef, TreeVisitor};

use crate::{
    BracketRenderOptions, BracketSourceConstruct, BracketSourceFragment, BracketSourceRange,
    OutputError, sexpr, surface,
};
use sexpr::TextLayout;

#[derive(Debug, Clone)]
#[invariant(true)]
pub(crate) struct BracketContext {
    pub(crate) options: BracketRenderOptions,
    /// Shared byte budget for every quote in this rendering.
    pub(crate) leaf_budget: crate::budget::OutputBudget,
}

#[requires(true)]
#[ensures(words.is_empty() || ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub(crate) fn pretty_morphology_brackets_with_options(
    words: &[WordLike],
    source: &str,
    options: BracketRenderOptions,
) -> Result<String, OutputError> {
    pretty_morphology_brackets_with_limit(
        words,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_morphology_brackets_with_limit(
    words: &[WordLike],
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    let _ = source;
    render_word_brackets(words, options, limit, cancellation, word_like_brackets)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_valsi_brackets_with_limit(
    words: &[ValsiUnit],
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    render_word_brackets(words, options, limit, cancellation, valsi_unit_brackets)
}

#[requires(true)]
#[ensures(true)]
fn valsi_unit_brackets(
    unit: &ValsiUnit,
    context: &BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    Ok(match unit.as_data() {
        data!(ValsiUnit::PlainWord(word)) => word_leaf(word, context),
        data!(ValsiUnit::YLetterWord { word, .. }) => return word_like_brackets(word, context),
        data!(ValsiUnit::Hesitation { phonemes, .. }) => sexpr::leaf_with_range(
            format!(
                "[{} {}]",
                unit.category().name(),
                phonemes.render(context.options.phonemes)
            ),
            None,
        ),
    })
}

/// Clear-load counts of the word loop, document build, and write stages
/// of a word-bracket render, measured one stage at a time. Test code
/// compares the sum with a full render, so it needs boundaries that a
/// dropped stage cannot adapt to.
#[cfg(test)]
#[requires(!words.is_empty())]
#[ensures(ret.0 >= 1 && ret.1 >= 1)]
pub(crate) fn word_bracket_stage_load_counts<T>(
    words: &[T],
    options: BracketRenderOptions,
    limit: ByteLimit,
    render_word: impl Fn(&T, &BracketContext) -> Result<sexpr::SExpr, OutputError>,
) -> (usize, usize, usize) {
    use std::sync::atomic::Ordering;

    let leaves = crate::budget::OutputBudget::new(limit);
    let context = BracketContext {
        options,
        leaf_budget: leaves,
    };
    let (token, seen) = jbotci_interrupt::CancellationToken::counting();
    let mut children = Vec::with_capacity(words.len());
    for word in words {
        token.check().expect("clear flag checks the word");
        children.push(render_word(word, &context).expect("clear flag renders the word"));
    }
    let word_loads = seen.load(Ordering::Relaxed);
    let (doc_loads, write_loads) = sexpr::render_stage_load_counts(
        &sexpr::flatten(sexpr::node(children)),
        TextLayout::Groups,
        options,
        limit,
    );
    (word_loads, doc_loads, write_loads)
}

#[cfg(test)]
#[requires(!words.is_empty())]
#[ensures(ret.0 >= 1 && ret.1 >= 1)]
pub(crate) fn morphology_bracket_stage_load_counts(
    words: &[WordLike],
    options: BracketRenderOptions,
    limit: ByteLimit,
) -> (usize, usize, usize) {
    word_bracket_stage_load_counts(words, options, limit, word_like_brackets)
}

#[cfg(test)]
#[requires(!words.is_empty())]
#[ensures(ret.0 >= 1 && ret.1 >= 1)]
pub(crate) fn valsi_bracket_stage_load_counts(
    words: &[ValsiUnit],
    options: BracketRenderOptions,
    limit: ByteLimit,
) -> (usize, usize, usize) {
    word_bracket_stage_load_counts(words, options, limit, valsi_unit_brackets)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_word_brackets<T>(
    words: &[T],
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
    render_word: impl Fn(&T, &BracketContext) -> Result<sexpr::SExpr, OutputError>,
) -> Result<String, OutputError> {
    let leaves = crate::budget::OutputBudget::new(limit);
    let context = BracketContext {
        options,
        leaf_budget: leaves,
    };
    let mut children = Vec::with_capacity(words.len());
    for word in words {
        // One load per word. A cancelled segmentation render is not a bracket string.
        cancellation.check().map_err(|_| OutputError::Interrupted)?;
        children.push(render_word(word, &context)?);
    }
    let sexpr = sexpr::node(children);
    sexpr::render_text_with_limit(
        &sexpr::flatten(sexpr),
        TextLayout::Groups,
        options,
        limit,
        cancellation,
    )
}

#[requires(true)]
#[ensures(ret.is_ok())]
#[expensive_ensures(ret.as_ref().is_ok_and(|text| text.is_empty() == generated_text_is_empty(tree)) || ret.is_err())]
pub(crate) fn pretty_generated_model_brackets_with_options(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
) -> Result<String, OutputError> {
    pretty_generated_model_brackets_with_limit(
        tree,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|text| text.is_empty() == generated_text_is_empty(tree)) || ret.is_err())]
pub fn pretty_generated_model_text_with_limit(
    tree: &GeneratedTextSyntax,
    source: &str,
    layout: TextLayout,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    let leaves = crate::budget::OutputBudget::new(limit);
    let sexpr = generated_model_bracket_sexpr(tree, source, options, &leaves, cancellation)?;
    sexpr::render_text_with_limit(&sexpr::flatten(sexpr), layout, options, limit, cancellation)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_generated_model_brackets_with_limit(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    pretty_generated_model_text_with_limit(
        tree,
        source,
        TextLayout::Groups,
        options,
        limit,
        cancellation,
    )
}

#[requires(true)]
#[ensures(ret.is_ok())]
#[expensive_ensures(ret.as_ref().is_ok_and(|fragments| fragments.is_empty() == generated_text_is_empty(tree)) || ret.is_err())]
pub(crate) fn pretty_generated_model_bracket_source_fragments_with_options(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
) -> Result<Vec<BracketSourceFragment>, OutputError> {
    let flat = generated_model_flat_bracket_sexpr(tree, source, options)?;
    Ok(sexpr::render_source_fragments_with_options(
        &flat,
        TextLayout::Groups,
        options,
    ))
}

#[requires(true)]
#[ensures(ret.is_ok())]
#[expensive_ensures(ret.as_ref().is_ok_and(|(brackets, plain)| {
    brackets.is_empty() == plain.is_empty() && brackets.is_empty() == generated_text_is_empty(tree)
}) || ret.is_err())]
pub fn pretty_generated_model_source_fragment_pair_with_options(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
) -> Result<(Vec<BracketSourceFragment>, Vec<BracketSourceFragment>), OutputError> {
    let flat = generated_model_flat_bracket_sexpr(tree, source, options)?;
    Ok((
        sexpr::render_source_fragments_with_options(&flat, TextLayout::Groups, options),
        sexpr::render_source_fragments_with_options(&flat, TextLayout::Plain, options),
    ))
}

#[requires(true)]
#[ensures(true)]
fn generated_model_flat_bracket_sexpr(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
) -> Result<sexpr::SExpr, OutputError> {
    let leaves = crate::budget::OutputBudget::unlimited();
    let sexpr = generated_model_bracket_sexpr(
        tree,
        source,
        options,
        &leaves,
        &jbotci_interrupt::CancellationToken::never(),
    )?;
    Ok(sexpr::flatten(sexpr))
}

#[requires(true)]
#[ensures(ret == (tree.leading_nai.is_empty()
        && tree.leading_cmevla.is_empty()
        && tree.leading_indicators.is_empty()
        && tree.leading_free_modifiers.is_empty()
        && tree.leading_connective.is_none()
        && tree.leading_i_statements.is_empty()
        && tree.paragraphs.is_none()))]
pub(crate) fn generated_text_is_empty(tree: &GeneratedTextSyntax) -> bool {
    let text = tree;
    text.leading_nai.is_empty()
        && text.leading_cmevla.is_empty()
        && text.leading_indicators.is_empty()
        && text.leading_free_modifiers.is_empty()
        && text.leading_connective.is_none()
        && text.leading_i_statements.is_empty()
        && text.paragraphs.is_none()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn generated_model_bracket_sexpr(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<sexpr::SExpr, OutputError> {
    let _ = source;
    let context = BracketContext {
        options,
        leaf_budget: leaf_budget.clone(),
    };
    let mut visitor = GeneratedBracketVisitor::with_cancellation(&context, cancellation);
    tree.visit_in_order(&mut visitor);
    // The visitor keeps walking so the frame stack stays balanced, but a
    // cancelled walk has no bracket document to return.
    if visitor.cancelled {
        return Err(OutputError::Interrupted);
    }
    visitor.finish()
}

#[invariant(true)]
#[derive(Debug)]
struct GeneratedBracketFrame {
    children: Vec<sexpr::SExpr>,
    constructs: Vec<BracketSourceConstruct>,
}

#[invariant(true)]
#[derive(Debug)]
struct GeneratedBracketVisitor<'source> {
    source: &'source BracketContext,
    stack: Vec<GeneratedBracketFrame>,
    root: Option<sexpr::SExpr>,
    cancellation: jbotci_interrupt::CancellationToken,
    cancelled: bool,
    /// Frames skipped after the flag was set. Exits only unwind this count.
    skipped: usize,
    limit_error: Option<OutputError>,
}

impl<'source> GeneratedBracketVisitor<'source> {
    #[requires(true)]
    #[ensures(ret.stack.is_empty())]
    fn with_cancellation(
        source: &'source BracketContext,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Self {
        Self {
            source,
            stack: Vec::new(),
            root: None,
            cancellation: cancellation.clone(),
            cancelled: false,
            skipped: 0,
            limit_error: None,
        }
    }

    /// One acquire load. After the flag is set, later events keep the frame
    /// stack balanced and record nothing.
    #[requires(true)]
    #[ensures(true)]
    fn stop_requested(&mut self) -> bool {
        if self.cancelled || self.cancellation.is_cancelled() {
            self.cancelled = true;
            true
        } else {
            false
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> Result<sexpr::SExpr, OutputError> {
        if let Some(error) = self.limit_error {
            return Err(error);
        }
        Ok(self
            .root
            .expect("generated syntax bracket walk produced a root"))
    }

    #[requires(true)]
    #[ensures(matches!(self.stack.last(), Some(frame) if frame.children.is_empty()))]
    fn push_frame(&mut self, constructs: Vec<BracketSourceConstruct>) {
        self.stack.push(GeneratedBracketFrame {
            children: Vec::new(),
            constructs,
        });
    }

    #[requires(matches!(self.stack.last(), Some(_)))]
    #[ensures(true)]
    fn pop_frame(&mut self) {
        let frame = self
            .stack
            .pop()
            .expect("generated syntax bracket walker popped an entered frame");
        self.push_expr(sexpr::node_with_constructs(
            frame.children,
            frame.constructs,
        ));
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_expr(&mut self, expr: sexpr::SExpr) {
        if let Some(frame) = self.stack.last_mut() {
            frame.children.push(expr);
        } else {
            self.root = Some(expr);
        }
    }
}

impl<'tree> TreeVisitor<'tree> for GeneratedBracketVisitor<'_> {
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        if self.skipped > 0 || self.stop_requested() {
            self.skipped += 1;
            return;
        }
        self.push_frame(
            bracket_source_construct(node.constructor_name())
                .into_iter()
                .collect(),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        self.pop_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, _field: FieldRef) {
        if self.skipped > 0 || self.stop_requested() {
            self.skipped += 1;
            return;
        }
        self.push_frame(Vec::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        self.pop_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        if self.skipped > 0 || self.stop_requested() {
            self.skipped += 1;
            return;
        }
        self.push_frame(Vec::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        self.pop_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        if self.skipped > 0 || self.cancelled {
            return;
        }
        if !self.source.options.show_elided {
            return;
        }
        let Some(cmavo) = elidable_terminator_for_absent_field_ref(field) else {
            return;
        };
        let Some(frame) = self.stack.last_mut() else {
            return;
        };
        frame
            .children
            .push(elided_terminator_leaf(cmavo, &frame.children, self.source));
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.skipped > 0 || self.stop_requested() {
            return;
        }
        match atom {
            GeneratedSyntaxAtomRef::Token(token) => match word(token, self.source) {
                Ok(expr) => self.push_expr(expr),
                Err(error) => self.limit_error = Some(error),
            },
        }
    }
}

#[requires(!constructor.is_empty())]
#[ensures(true)]
pub(crate) fn bracket_source_construct(constructor: &str) -> Option<BracketSourceConstruct> {
    let constructor = constructor.strip_suffix("Syntax").unwrap_or(constructor);
    let label = jbotci_syntax::generated_model::GENERATED_MODEL_CONSTRUCTOR_LABELS
        .iter()
        .find_map(|(candidate, label)| (*candidate == constructor).then_some(*label))?;
    match label {
        "sumti" => Some(BracketSourceConstruct::Sumti),
        "bridi tail" => Some(BracketSourceConstruct::BridiTail),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn word(word: &Token, source: &BracketContext) -> Result<sexpr::SExpr, OutputError> {
    with_indicators_brackets(word.as_indicators(), source)
}

#[requires(true)]
#[ensures(true)]
fn with_indicators_brackets(
    word: &WithIndicators<WordLike>,
    source: &BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    match word.as_data() {
        data!(WithIndicators::Plain(word_like)) => word_like_brackets(word_like, source),
        data!(WithIndicators::Emphasized {
            bahe,
            extra_bahe,
            word_like,
        }) => {
            let mut children = vec![word_leaf(bahe, source)];
            children.extend(extra_bahe.iter().map(|bahe| word_leaf(bahe, source)));
            children.push(word_like_brackets(word_like, source)?);
            Ok(sexpr::node(children))
        }
        data!(WithIndicators::WithIndicator {
            base,
            indicator_bahe,
            indicator,
            nai_bahe,
            nai,
        }) => {
            let mut children = vec![with_indicators_brackets(base, source)?];
            children.extend(indicator_bahe.iter().map(|bahe| word_leaf(bahe, source)));
            children.push(word_leaf(indicator, source));
            if let Some(nai) = nai {
                children.extend(nai_bahe.iter().map(|bahe| word_leaf(bahe, source)));
                children.push(word_leaf(nai, source));
            }
            Ok(sexpr::node(children))
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn word_like_brackets(
    word_like: &WordLike,
    source: &BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    word_like_brackets_in_context(word_like, source, LeadingPauseContext::IndependentWord)
}

#[requires(true)]
#[ensures(true)]
fn word_like_brackets_in_context(
    word_like: &WordLike,
    source: &BracketContext,
    context: LeadingPauseContext,
) -> Result<sexpr::SExpr, OutputError> {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => Ok(word_leaf_in_context(word, source, context)),
        data!(WordLike::QuotedWord { zo, word }) => Ok(sexpr::node(vec![
            word_leaf(zo, source),
            word_leaf(word, source),
        ])),
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => Ok(sexpr::node(vec![
            word_leaf(mahoi, source),
            word_leaf(word, source),
        ])),
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter,
        }) => Ok(sexpr::node(vec![
            word_leaf(zoi, source),
            word_leaf(opening_delimiter, source),
            quoted_text_leaf(quoted_text, &source.leaf_budget)?,
            word_leaf(closing_delimiter, source),
        ])),
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu,
        }) => {
            let mut children = vec![word_leaf(lohu, source)];
            children.extend(quoted_words.iter().map(|word| word_leaf(word, source)));
            children.push(word_leaf(lehu, source));
            Ok(sexpr::node(children))
        }
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text,
        }) => Ok(sexpr::node(vec![
            word_leaf(marker, source),
            quoted_text_leaf(quoted_text, &source.leaf_budget)?,
        ])),
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            let mut children = Vec::new();
            for run in runs {
                children.push(word_leaf(&run.marker, source));
                for word in &run.words {
                    children.push(word_like_brackets(&word.word, source)?);
                }
            }
            children.push(word_leaf(lehai, source));
            Ok(sexpr::node(children))
        }
        data!(WordLike::LerfuWord { base, bu }) => Ok(sexpr::node(vec![
            word_like_brackets_in_context(base, source, LeadingPauseContext::BuLetterBase)?,
            word_leaf(bu, source),
        ])),
        data!(WordLike::ZeiCompound { left, zei, right }) => Ok(sexpr::node(vec![
            word_like_brackets(left, source)?,
            word_leaf(zei, source),
            word_leaf(right, source),
        ])),
    }
}

#[requires(true)]
#[ensures(true)]
fn word_leaf(word: &Word, source: &BracketContext) -> sexpr::SExpr {
    word_leaf_in_context(word, source, LeadingPauseContext::IndependentWord)
}

#[requires(true)]
#[ensures(true)]
fn word_leaf_in_context(
    word: &Word,
    source: &BracketContext,
    context: LeadingPauseContext,
) -> sexpr::SExpr {
    let latin = if source.options.decompose_lujvo
        && let Some(parts) = word.lujvo_parts()
    {
        parts
            .iter()
            .map(|part| part.phonemes().render(source.options.phonemes))
            .collect::<Vec<_>>()
            .join(source.options.glyphs.lujvo_separator())
    } else {
        surface::format_word_with_options_in_context(word, source.options.phonemes, context)
    };
    sexpr::leaf_with_range(
        render_latin_word_surface_for_script(source.options.script, word.kind(), &latin),
        Some(word_bracket_source_range(word)),
    )
}

#[requires(true)]
#[ensures(true)]
fn quoted_text_leaf(
    verbatim: &jbotci_morphology::Verbatim,
    leaf_budget: &crate::budget::OutputBudget,
) -> Result<sexpr::SExpr, OutputError> {
    // A tab stays a tab. The charge is the terminal escaped length.
    let trimmed = verbatim.text.trim();
    let Some(bytes) = crate::styled::escaped_byte_len_within(trimmed, leaf_budget.remaining())
    else {
        return Err(OutputError::Limit {
            limit: leaf_budget.limit(),
        });
    };
    let text = leaf_budget
        .copy_accounted(trimmed, bytes)
        .map_err(|error| OutputError::Limit { limit: error.limit })?;
    Ok(sexpr::leaf_with_range(
        text,
        Some(new!(BracketSourceRange {
            byte_start: verbatim.span.byte_start,
            byte_end: verbatim.span.byte_end,
        })),
    ))
}

#[requires(word.span().byte_start <= word.span().byte_end)]
#[ensures(ret.byte_start == word.span().byte_start)]
fn word_bracket_source_range(word: &Word) -> BracketSourceRange {
    new!(BracketSourceRange {
        byte_start: word.span().byte_start,
        byte_end: word.span().byte_end,
    })
}

#[requires(true)]
#[ensures(true)]
fn elided_terminator_leaf(
    cmavo: Cmavo,
    previous_siblings: &[sexpr::SExpr],
    source: &BracketContext,
) -> sexpr::SExpr {
    sexpr::elided_leaf_with_range(
        render_latin_word_surface_for_script(
            source.options.script,
            jbotci_morphology::WordKind::Cmavo,
            &elided_cmavo_text(cmavo, source.options.phonemes),
        ),
        last_child_end_range(previous_siblings),
    )
}

#[requires(true)]
#[ensures(true)]
fn last_child_end_range(children: &[sexpr::SExpr]) -> Option<BracketSourceRange> {
    children.iter().rev().find_map(expr_end_range)
}

#[requires(true)]
#[ensures(ret.is_none_or(|range| range.byte_start == range.byte_end))]
fn expr_end_range(expr: &sexpr::SExpr) -> Option<BracketSourceRange> {
    let range = match expr {
        sexpr::SExpr::Leaf { range, .. } | sexpr::SExpr::Node { range, .. } => *range,
    }?;
    Some(new!(BracketSourceRange {
        byte_start: range.byte_end,
        byte_end: range.byte_end,
    }))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn elided_cmavo_text(cmavo: Cmavo, options: jbotci_morphology::PhonemeRenderOptions) -> String {
    Phonemes::from_canonical(cmavo.canonical_text().to_owned())
        .expect("cmavo canonical text is valid phoneme text")
        .render(options)
}
