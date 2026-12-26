use crate::budget::ByteLimit;
use bityzba::{data, new};
#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures};
use bityzba::{invariant, requires};
use jbotci_morphology::{
    Cmavo, LeadingPauseContext, Phonemes, ValsiUnit, ValsiUnitData, Word, WordLike, WordLikeData,
};
use jbotci_orthography::render_latin_word_surface_for_orthography;
use jbotci_syntax::generated_model::{
    AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxTreeNode,
};
use jbotci_syntax::{Token, WithIndicators, WithIndicatorsData, elidable_terminator_for_field};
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
    /// One projection account for every copied leaf and mandatory separator.
    pub(crate) leaf_budget: crate::budget::OutputBudget,
    has_projection_text: std::cell::Cell<bool>,
    projection_line_empty: std::cell::Cell<bool>,
}

impl BracketContext {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(
        options: BracketRenderOptions,
        leaf_budget: crate::budget::OutputBudget,
    ) -> Self {
        Self {
            options,
            leaf_budget,
            has_projection_text: std::cell::Cell::new(false),
            projection_line_empty: std::cell::Cell::new(true),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn admit_separator(&self, text: &str) -> Result<(), OutputError> {
        if self.has_projection_text.get()
            && !self.projection_line_empty.get()
            && !text.starts_with(['\n', '\r'])
        {
            self.leaf_budget
                .charge(1)
                .map_err(|error| OutputError::Limit { limit: error.limit })?;
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn complete_admitted_leaf(&self, text: &str) {
        self.projection_line_empty.set(text.ends_with(['\n', '\r']));
        self.has_projection_text.set(true);
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn admit_copied_leaf(&self, text: &str) -> Result<(), OutputError> {
        self.admit_separator(text)?;
        self.leaf_budget
            .charge(2 * "‼".len())
            .map_err(|error| OutputError::Limit { limit: error.limit })?;
        self.complete_admitted_leaf(text);
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn admit_leaf(&self, text: &str) -> Result<(), OutputError> {
        if text.is_empty() {
            return Ok(());
        }
        self.admit_separator(text)?;
        let Some(bytes) =
            crate::styled::escaped_byte_len_within(text, self.leaf_budget.remaining())
        else {
            return Err(OutputError::Limit {
                limit: self.leaf_budget.limit(),
            });
        };
        self.leaf_budget
            .charge(bytes)
            .map_err(|error| OutputError::Limit { limit: error.limit })?;
        self.complete_admitted_leaf(text);
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    static WORD_VISITS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("bracket word formatting") };
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.1 <= limit)]
fn with_word_visit_budget<R>(limit: usize, run: impl FnOnce() -> R) -> (R, usize) {
    jbotci_budget::WorkCounter::with_usize_budget(&WORD_VISITS, limit, run)
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn quote_body_copy_count<R>(run: impl FnOnce() -> R) -> (R, usize) {
    let (result, counts) = crate::measurement::measure(run);
    (result, counts.quote_copies)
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
    let request = crate::budget::RequestOutput::for_text(limit);
    render_word_brackets(
        words.iter(),
        options,
        &request,
        cancellation,
        word_like_brackets,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_valsi_brackets_with_limit(
    words: &[ValsiUnit],
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    let request = crate::budget::RequestOutput::for_text(limit);
    render_word_brackets(
        words.iter(),
        options,
        &request,
        cancellation,
        valsi_unit_brackets,
    )
}

#[requires(true)]
#[ensures(true)]
fn valsi_unit_brackets(
    unit: &ValsiUnit,
    context: &BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    Ok(match unit.as_data() {
        data!(ValsiUnit::PlainWord(word)) => return word_leaf(word, context),
        data!(ValsiUnit::YLetterWord { word, .. }) => return word_like_brackets(word, context),
        data!(ValsiUnit::Hesitation { phonemes, .. }) => {
            // A hesitation is written like a cmavo, as `vlatai` writes a
            // single hesitation. Only the word inside the brackets is
            // converted; the category name stays as it is.
            let word = render_latin_word_surface_for_orthography(
                context.options.orthography,
                jbotci_morphology::WordKind::Cmavo,
                &surface::render_phonemes(phonemes, context.options.view_phonemes()),
            );
            let text = format!("[{} {word}]", unit.category().name());
            context.admit_leaf(&text)?;
            sexpr::leaf_with_range(text, None)
        }
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= request.response().limit().get()) || ret.is_err())]
pub(crate) fn render_word_brackets<T>(
    words: impl IntoIterator<Item = T>,
    options: BracketRenderOptions,
    request: &crate::budget::RequestOutput,
    cancellation: &jbotci_interrupt::CancellationToken,
    render_word: impl Fn(T, &BracketContext) -> Result<sexpr::SExpr, OutputError>,
) -> Result<String, OutputError> {
    let limit = request.response().limit();
    cancellation
        .check_entry()
        .map_err(|_| OutputError::Interrupted)?;
    let context = BracketContext::new(options, request.projection());
    let mut output = request.response().writer();
    let mut serializer =
        crate::styled::StyledSerializer::new(&mut output, options.color, cancellation);
    let mut words = words.into_iter();
    let result: Result<(), OutputError> = (|| {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "output.word-loop",
        ));
        let first = loop {
            let Some(word) = words.next() else {
                serializer
                    .finish()
                    .map_err(|error| OutputError::from_render_io(error, limit))?;
                return Ok(());
            };
            cancellation.check().map_err(|_| OutputError::Interrupted)?;
            let expr = sexpr::flatten(render_word(word, &context)?);
            if sexpr::has_text(&expr) {
                break expr;
            }
        };
        let second = loop {
            let Some(word) = words.next() else {
                sexpr::write_text_at_depth_into(
                    &first,
                    0,
                    TextLayout::Groups,
                    options,
                    &mut serializer,
                    cancellation,
                    request,
                    &context.leaf_budget,
                )
                .map_err(|error| OutputError::from_render_io(error, limit))?;
                serializer
                    .finish()
                    .map_err(|error| OutputError::from_render_io(error, limit))?;
                return Ok(());
            };
            cancellation.check().map_err(|_| OutputError::Interrupted)?;
            let expr = sexpr::flatten(render_word(word, &context)?);
            if sexpr::has_text(&expr) {
                break expr;
            }
        };
        let (open, close) = sexpr::bracket_pair(0, options.insert_hair_space);
        context
            .leaf_budget
            .charge(open.len() + close.len())
            .map_err(|error| OutputError::Limit { limit: error.limit })?;
        serializer
            .write_text(open, crate::styled::TextStyle::for_depth(0))
            .map_err(|error| OutputError::from_render_io(error, limit))?;
        sexpr::write_text_at_depth_into(
            &first,
            1,
            TextLayout::Groups,
            options,
            &mut serializer,
            cancellation,
            request,
            &context.leaf_budget,
        )
        .map_err(|error| OutputError::from_render_io(error, limit))?;
        let mut current = second;
        'remaining: loop {
            if !sexpr::bracketed_starts_with_line_break(&current) {
                serializer
                    .write_text(" ", crate::styled::TextStyle::default())
                    .map_err(|error| OutputError::from_render_io(error, limit))?;
            }
            sexpr::write_text_at_depth_into(
                &current,
                1,
                TextLayout::Groups,
                options,
                &mut serializer,
                cancellation,
                request,
                &context.leaf_budget,
            )
            .map_err(|error| OutputError::from_render_io(error, limit))?;
            current = loop {
                let Some(word) = words.next() else {
                    break 'remaining;
                };
                cancellation.check().map_err(|_| OutputError::Interrupted)?;
                let expr = sexpr::flatten(render_word(word, &context)?);
                if sexpr::has_text(&expr) {
                    break expr;
                }
            };
        }
        serializer
            .write_text(close, crate::styled::TextStyle::for_depth(0))
            .map_err(|error| OutputError::from_render_io(error, limit))?;
        serializer
            .finish()
            .map_err(|error| OutputError::from_render_io(error, limit))?;
        Ok(())
    })();
    result?;
    Ok(output.into_string().expect("bracket output is UTF-8"))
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
    let request = crate::budget::RequestOutput::for_text(limit);
    let leaves = request.projection();
    let sexpr = generated_model_bracket_sexpr(tree, source, options, &leaves, cancellation)?;
    let flat = sexpr::flatten(sexpr);
    sexpr::charge_projection_shape(&flat, 0, layout, options, &leaves)?;
    sexpr::render_text_with_request(&flat, layout, options, &request, cancellation)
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
    pretty_generated_model_bracket_source_fragments_with_cancellation(
        tree,
        source,
        options,
        &jbotci_interrupt::CancellationToken::never(),
    )
}

/// The bracket fragments of `tree`. The tree walk reads `cancellation`.
///
/// The result is `Interrupted` only when that flag is set.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(ret.as_ref().is_ok_and(|fragments| fragments.is_empty() == generated_text_is_empty(tree)) || ret.is_err())]
pub(crate) fn pretty_generated_model_bracket_source_fragments_with_cancellation(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Vec<BracketSourceFragment>, OutputError> {
    let flat = generated_model_flat_bracket_sexpr(tree, source, options, cancellation)?;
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
    let flat = generated_model_flat_bracket_sexpr(
        tree,
        source,
        options,
        &jbotci_interrupt::CancellationToken::never(),
    )?;
    Ok((
        sexpr::render_source_fragments_with_options(&flat, TextLayout::Groups, options),
        sexpr::render_source_fragments_with_options(&flat, TextLayout::Plain, options),
    ))
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn generated_model_flat_bracket_sexpr(
    tree: &GeneratedTextSyntax,
    source: &str,
    options: BracketRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<sexpr::SExpr, OutputError> {
    let leaves = crate::budget::OutputBudget::unlimited();
    let sexpr = generated_model_bracket_sexpr(tree, source, options, &leaves, cancellation)?;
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
    let context = BracketContext::new(options, leaf_budget.clone());
    let mut visitor = GeneratedBracketVisitor::with_cancellation(&context, cancellation);
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "output.sexpr-build",
        ));
        let _ = tree.try_visit_in_order(&mut visitor);
    }
    // A cancelled or rejected walk has no bracket document to return.
    if visitor.cancelled {
        return Err(OutputError::Interrupted);
    }
    visitor.finish()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|occurrences| occurrences.iter().enumerate().all(|(index, occurrence)| occurrence.id == index)) || ret.is_err())]
pub(crate) fn generated_model_plain_occurrences<T: GeneratedSyntaxTreeNode>(
    tree: &T,
    options: BracketRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Vec<crate::mekso::PlainOccurrence>, OutputError> {
    let context = BracketContext::new(options, leaf_budget.clone());
    let mut visitor = GeneratedBracketVisitor::with_occurrences(&context, cancellation);
    let _ = tree.try_visit_in_order(&mut visitor);
    if visitor.cancelled {
        return Err(OutputError::Interrupted);
    }
    if let Some(error) = visitor.limit_error {
        return Err(error);
    }
    Ok(visitor
        .occurrences
        .expect("occurrence projection enables occurrence storage"))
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
    last_byte_end: Option<usize>,
    cancellation: jbotci_interrupt::CancellationToken,
    cancelled: bool,
    limit_error: Option<OutputError>,
    occurrences: Option<Vec<crate::mekso::PlainOccurrence>>,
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
            last_byte_end: None,
            cancellation: cancellation.clone(),
            cancelled: false,
            limit_error: None,
            occurrences: None,
        }
    }

    #[requires(true)]
    #[ensures(ret.occurrences.as_ref().is_some_and(Vec::is_empty))]
    fn with_occurrences(
        source: &'source BracketContext,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Self {
        let mut visitor = Self::with_cancellation(source, cancellation);
        visitor.occurrences = Some(Vec::new());
        visitor
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_occurrence(&mut self, expr: &sexpr::SExpr) {
        if let Some(occurrences) = &mut self.occurrences {
            let id = occurrences.len();
            occurrences.push(sexpr::plain_occurrence(id, expr));
        }
    }

    /// One acquire load. The walk stops before another event after the flag is set.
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
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.cancelled || self.limit_error.is_some() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        if self.stop_requested() {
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
        self.pop_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, _field: FieldRef) {
        if self.stop_requested() {
            return;
        }
        self.push_frame(Vec::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        self.pop_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        if self.stop_requested() {
            return;
        }
        self.push_frame(Vec::new());
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        self.pop_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        if self.stop_requested() {
            return;
        }
        if !self.source.options.show_elided {
            return;
        }
        let Some(cmavo) = elidable_terminator_for_field(field) else {
            return;
        };
        match elided_terminator_leaf_at_byte_end(cmavo, self.last_byte_end, self.source) {
            Ok(leaf) => {
                self.record_occurrence(&leaf);
                let Some(frame) = self.stack.last_mut() else {
                    return;
                };
                frame.children.push(leaf);
            }
            Err(error) => self.limit_error = Some(error),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.stop_requested() {
            return;
        }
        match atom {
            GeneratedSyntaxAtomRef::Token(token) => {
                if let Some(span) = token.source_spans().into_iter().last() {
                    self.last_byte_end = Some(span.byte_end);
                }
                match word(token, self.source) {
                    Ok(expr) => {
                        self.record_occurrence(&expr);
                        self.push_expr(expr);
                    }
                    Err(error) => self.limit_error = Some(error),
                }
            }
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
    jbotci_tree::with_tree_stack(|| with_indicators_brackets_step(word, source))
}

#[requires(true)]
#[ensures(true)]
fn with_indicators_brackets_step(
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
            let mut children = vec![word_leaf(bahe, source)?];
            for bahe in extra_bahe {
                children.push(word_leaf(bahe, source)?);
            }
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
            for bahe in indicator_bahe {
                children.push(word_leaf(bahe, source)?);
            }
            children.push(word_leaf(indicator, source)?);
            if let Some(nai) = nai {
                for bahe in nai_bahe {
                    children.push(word_leaf(bahe, source)?);
                }
                children.push(word_leaf(nai, source)?);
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
    jbotci_tree::with_tree_stack(|| word_like_brackets_in_context_step(word_like, source, context))
}

#[requires(true)]
#[ensures(true)]
fn word_like_brackets_in_context_step(
    word_like: &WordLike,
    source: &BracketContext,
    context: LeadingPauseContext,
) -> Result<sexpr::SExpr, OutputError> {
    #[cfg(test)]
    WORD_VISITS.with(jbotci_budget::WorkCounter::charge);
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => word_leaf_in_context(word, source, context),
        data!(WordLike::QuotedWord { zo, word }) => Ok(sexpr::node(vec![
            word_leaf(zo, source)?,
            word_leaf(word, source)?,
        ])),
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => Ok(sexpr::node(vec![
            word_leaf(mahoi, source)?,
            word_leaf(word, source)?,
        ])),
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter,
        }) => Ok(sexpr::node(vec![
            word_leaf(zoi, source)?,
            word_leaf(opening_delimiter, source)?,
            quoted_text_leaf(quoted_text, source)?,
            word_leaf(closing_delimiter, source)?,
        ])),
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu,
        }) => {
            let mut children = vec![word_leaf(lohu, source)?];
            for word in quoted_words {
                children.push(word_leaf(word, source)?);
            }
            children.push(word_leaf(lehu, source)?);
            Ok(sexpr::node(children))
        }
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text,
        }) => Ok(sexpr::node(vec![
            word_leaf(marker, source)?,
            quoted_text_leaf(quoted_text, source)?,
        ])),
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            let mut children = Vec::new();
            for run in runs {
                children.push(word_leaf(&run.marker, source)?);
                for word in &run.words {
                    children.push(word_like_brackets(&word.word, source)?);
                }
            }
            children.push(word_leaf(lehai, source)?);
            Ok(sexpr::node(children))
        }
        data!(WordLike::LerfuWord { base, bu }) => Ok(sexpr::node(vec![
            word_like_brackets_in_context(base, source, LeadingPauseContext::BuLetterBase)?,
            word_leaf(bu, source)?,
        ])),
        data!(WordLike::ZeiCompound { left, zei, right }) => Ok(sexpr::node(vec![
            word_like_brackets(left, source)?,
            word_leaf(zei, source)?,
            word_leaf(right, source)?,
        ])),
    }
}

#[requires(true)]
#[ensures(true)]
fn word_leaf(word: &Word, source: &BracketContext) -> Result<sexpr::SExpr, OutputError> {
    word_leaf_in_context(word, source, LeadingPauseContext::IndependentWord)
}

#[requires(true)]
#[ensures(true)]
fn word_leaf_in_context(
    word: &Word,
    source: &BracketContext,
    context: LeadingPauseContext,
) -> Result<sexpr::SExpr, OutputError> {
    let latin = if source.options.decompose_lujvo
        && let Some(parts) = word.lujvo_parts()
    {
        parts
            .iter()
            .map(|part| surface::render_phonemes(part.phonemes(), source.options.view_phonemes()))
            .collect::<Vec<_>>()
            .join(source.options.glyphs.lujvo_separator())
    } else {
        surface::format_word_with_options_in_context(word, source.options.view_phonemes(), context)
    };
    let text =
        render_latin_word_surface_for_orthography(source.options.orthography, word.kind(), &latin);
    source.admit_leaf(&text)?;
    Ok(sexpr::leaf_with_range(
        text,
        Some(word_bracket_source_range(word)),
    ))
}

#[requires(true)]
#[ensures(true)]
fn quoted_text_leaf(
    verbatim: &jbotci_morphology::Verbatim,
    source: &BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    // A tab stays a tab. The charge is the terminal escaped length.
    let trimmed = verbatim.text.trim();
    if trimmed.is_empty() {
        return Ok(sexpr::empty_node());
    }
    source.admit_separator(trimmed)?;
    let Some(bytes) =
        crate::styled::escaped_byte_len_within(trimmed, source.leaf_budget.remaining())
    else {
        return Err(OutputError::Limit {
            limit: source.leaf_budget.limit(),
        });
    };
    #[cfg(test)]
    crate::measurement::quote_copy();
    let text = source
        .leaf_budget
        .copy_accounted(trimmed, bytes)
        .map_err(|error| OutputError::Limit { limit: error.limit })?;
    source.complete_admitted_leaf(trimmed);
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
pub(crate) fn elided_terminator_leaf_at_byte_end(
    cmavo: Cmavo,
    byte_end: Option<usize>,
    source: &BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    let text = render_latin_word_surface_for_orthography(
        source.options.orthography,
        jbotci_morphology::WordKind::Cmavo,
        &elided_cmavo_text(cmavo, source.options.view_phonemes()),
    );
    source.admit_leaf(&text)?;
    Ok(sexpr::elided_leaf_with_range(
        text,
        byte_end.map(|end| {
            new!(BracketSourceRange {
                byte_start: end,
                byte_end: end,
            })
        }),
    ))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn elided_cmavo_text(cmavo: Cmavo, options: jbotci_morphology::PhonemeRenderOptions) -> String {
    let phonemes = Phonemes::from_canonical(cmavo.canonical_text().to_owned())
        .expect("cmavo canonical text is valid phoneme text");
    surface::render_phonemes(&phonemes, options)
}

#[cfg(test)]
mod streaming_tests {
    use super::*;
    use crate::pretty_recovered_morphology_brackets_with_limit;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_brackets_stop_formatting_after_the_first_rejected_word() {
        for n in [4, 16, 64, 256, 1_024] {
            let source = "mi ".repeat(n);
            let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
            let ((result, visits), counts) = crate::measurement::measure(|| {
                with_word_visit_budget(3, || {
                    pretty_morphology_brackets_with_limit(
                        &words,
                        &source,
                        BracketRenderOptions::default(),
                        ByteLimit::new(8).unwrap(),
                        &jbotci_interrupt::CancellationToken::never(),
                    )
                })
            });
            assert!(matches!(result, Err(OutputError::Limit { .. })));
            assert_eq!(visits, 3, "n={n}");
            assert_eq!(counts.phoneme_conversions, 3, "n={n}");
            assert_eq!(counts.quote_copies, 0, "n={n}");
            assert_eq!(counts.error_copies, 0, "n={n}");
            assert!(counts.sink_events > 0, "n={n}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn streaming_word_brackets_match_the_buffered_renderer() {
        for items in [
            vec![],
            vec![sexpr::leaf("mi".to_owned())],
            vec![
                sexpr::leaf("mi".to_owned()),
                sexpr::leaf("klama".to_owned()),
            ],
            vec![sexpr::leaf(String::new())],
            vec![sexpr::leaf(String::new()), sexpr::leaf("mi".to_owned())],
            vec![sexpr::leaf("mi".to_owned()), sexpr::leaf(String::new())],
            vec![
                sexpr::leaf("mi".to_owned()),
                sexpr::leaf("\nklama".to_owned()),
            ],
            vec![
                sexpr::leaf("mi".to_owned()),
                sexpr::leaf("\rklama".to_owned()),
            ],
            vec![sexpr::node(vec![]), sexpr::leaf("mi".to_owned())],
        ] {
            for color in [false, true] {
                for insert_hair_space in [false, true] {
                    let options = BracketRenderOptions {
                        color,
                        insert_hair_space,
                        ..BracketRenderOptions::default()
                    };
                    let expected = sexpr::render_text_with_limit(
                        &sexpr::flatten(sexpr::node(items.clone())),
                        TextLayout::Groups,
                        options,
                        ByteLimit::new(usize::MAX).unwrap(),
                        &jbotci_interrupt::CancellationToken::never(),
                    )
                    .unwrap();
                    let render = |limit| {
                        let request = crate::budget::RequestOutput::for_text(limit);
                        render_word_brackets(
                            items.clone(),
                            options,
                            &request,
                            &jbotci_interrupt::CancellationToken::never(),
                            |item, _context| Ok(item),
                        )
                    };
                    assert_eq!(
                        render(ByteLimit::new(usize::MAX).unwrap()).unwrap(),
                        expected
                    );
                    assert_eq!(
                        render(ByteLimit::new(expected.len().max(1)).unwrap()).unwrap(),
                        expected
                    );
                    if expected.len() > 1 {
                        assert!(matches!(
                            render(ByteLimit::new(expected.len() - 1).unwrap()),
                            Err(OutputError::Limit { .. })
                        ));
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn public_word_renderers_preserve_hair_space_root_layouts() {
        let options = BracketRenderOptions {
            insert_hair_space: true,
            ..BracketRenderOptions::default()
        };
        for (source, expected) in [
            ("", ""),
            ("broda", "bróda"),
            ("broda brode", "(\u{200a}bróda bróde\u{200a})"),
        ] {
            let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
            assert_eq!(
                pretty_morphology_brackets_with_limit(
                    &words,
                    source,
                    options,
                    ByteLimit::new(usize::MAX).unwrap(),
                    &jbotci_interrupt::CancellationToken::never(),
                )
                .unwrap(),
                expected
            );
            let result = jbotci_morphology::analyze_valsi(source)
                .into_data()
                .result
                .into_data();
            let units = result
                .word
                .into_iter()
                .chain(result.words)
                .collect::<Vec<_>>();
            assert_eq!(
                pretty_valsi_brackets_with_limit(
                    &units,
                    options,
                    ByteLimit::new(usize::MAX).unwrap(),
                    &jbotci_interrupt::CancellationToken::never(),
                )
                .unwrap(),
                expected
            );
            let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);
            assert_eq!(
                pretty_recovered_morphology_brackets_with_limit(
                    &recovered,
                    source,
                    options,
                    ByteLimit::new(usize::MAX).unwrap(),
                    &jbotci_interrupt::CancellationToken::never(),
                )
                .unwrap(),
                expected
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_brackets_preserve_empty_single_and_multiple_root_layouts() {
        for (source, expected) in [("", ""), ("mi", "mi"), ("mi klama", "(mi kláma)")] {
            let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
            let render = |limit| {
                pretty_morphology_brackets_with_limit(
                    &words,
                    source,
                    BracketRenderOptions::default(),
                    limit,
                    &jbotci_interrupt::CancellationToken::never(),
                )
            };
            assert_eq!(
                render(ByteLimit::new(usize::MAX).unwrap()).unwrap(),
                expected
            );
            assert_eq!(
                render(ByteLimit::new(expected.len().max(1)).unwrap()).unwrap(),
                expected
            );
            if expected.len() > 1 {
                assert!(matches!(
                    render(ByteLimit::new(expected.len() - 1).unwrap()),
                    Err(OutputError::Limit { .. })
                ));
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_brackets_stream_the_exact_linear_output() {
        for n in [4, 16, 64, 256, 1_024] {
            let source = "mi ".repeat(n);
            let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
            let ((result, visits), counts) = crate::measurement::measure(|| {
                with_word_visit_budget(n, || {
                    pretty_morphology_brackets_with_limit(
                        &words,
                        &source,
                        BracketRenderOptions::default(),
                        ByteLimit::new(1_048_576).unwrap(),
                        &jbotci_interrupt::CancellationToken::never(),
                    )
                })
            });
            assert_eq!(result.unwrap().len(), 3 * n + 1);
            assert_eq!(visits, n);
            assert_eq!(counts.phoneme_conversions, n);
            assert_eq!(counts.quote_copies, 0);
            assert_eq!(counts.error_copies, 0);
            assert!(counts.sink_events > 0);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_producers_stop_visiting_words_after_mandatory_text_is_refused() {
        for recovered in [false, true] {
            for n in [2, 16, 64] {
                let source = vec!["zo mi"; n].join(" .i ");
                let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
                let options = jbotci_syntax::ParseOptions::default();
                let valid =
                    jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                        &words, &source, &options,
                    )
                    .unwrap();
                let damaged = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words, &source, &options,
                )
                .unwrap();
                let (result, visits) = with_word_visit_budget(2, || {
                    if recovered {
                        crate::pretty_recovered_syntax_text_with_limit(
                            &damaged,
                            &source,
                            TextLayout::Plain,
                            BracketRenderOptions::default(),
                            ByteLimit::new(5).unwrap(),
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    } else {
                        pretty_generated_model_text_with_limit(
                            &valid,
                            &source,
                            TextLayout::Plain,
                            BracketRenderOptions::default(),
                            ByteLimit::new(5).unwrap(),
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    }
                });
                assert!(matches!(result, Err(OutputError::Limit { .. })));
                assert_eq!(visits, 2, "recovered={recovered} n={n}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_producers_copy_no_quote_body_after_the_next_separator_is_refused() {
        for recovered in [false, true] {
            for n in [2, 3, 16, 64] {
                let source = vec!["zoi gy. x .gy."; n].join(" .i ");
                let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
                let options = jbotci_syntax::ParseOptions::default();
                let valid =
                    jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                        &words, &source, &options,
                    )
                    .unwrap();
                let damaged = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words, &source, &options,
                )
                .unwrap();
                let (result, copies) = quote_body_copy_count(|| {
                    if recovered {
                        crate::pretty_recovered_syntax_text_with_limit(
                            &damaged,
                            &source,
                            TextLayout::Plain,
                            BracketRenderOptions::default(),
                            ByteLimit::new(28).unwrap(),
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    } else {
                        pretty_generated_model_text_with_limit(
                            &valid,
                            &source,
                            TextLayout::Plain,
                            BracketRenderOptions::default(),
                            ByteLimit::new(28).unwrap(),
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    }
                });
                assert_eq!(copies, 2, "recovered={recovered} n={n}");
                if n == 2 {
                    assert_eq!(
                        result.unwrap(),
                        "zoĭ gy x gy .i zoĭ gy x gy",
                        "recovered={recovered}"
                    );
                } else {
                    assert!(matches!(result, Err(OutputError::Limit { .. })));
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_exact_and_one_byte_short(
        render: impl Fn(ByteLimit) -> Result<String, OutputError>,
        expected: &str,
    ) {
        assert_eq!(
            render(ByteLimit::new(expected.len()).unwrap()).unwrap(),
            expected
        );
        assert!(matches!(
            render(ByteLimit::new(expected.len() - 1).unwrap()),
            Err(OutputError::Limit { .. })
        ));
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_lu_bu_chain(
        suffixes: usize,
        layout: TextLayout,
        limit: ByteLimit,
    ) -> (
        Result<String, OutputError>,
        crate::measurement::ProjectionCounts,
        crate::budget::CapacitySnapshot,
    ) {
        let source = format!("lu mi{}", " bu".repeat(suffixes));
        let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
        let tree = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .unwrap();
        let request = crate::budget::RequestOutput::for_text(limit);
        let options = BracketRenderOptions::default();
        let cancellation = jbotci_interrupt::CancellationToken::never();
        let (result, counts) = crate::measurement::measure(|| {
            let expr = generated_model_bracket_sexpr(
                &tree,
                &source,
                options,
                &request.projection(),
                &cancellation,
            )?;
            let flat = sexpr::flatten(expr);
            sexpr::charge_projection_shape(&flat, 0, layout, options, &request.projection())?;
            sexpr::render_text_with_request(&flat, layout, options, &request, &cancellation)
        });
        (result, counts, request.capacity())
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lu_bu_refusal_stops_at_the_next_separator_and_releases_the_base() {
        let (plain_full, _, _) =
            render_lu_bu_chain(600, TextLayout::Plain, ByteLimit::new(usize::MAX).unwrap());
        let refusal_limit = ByteLimit::new(plain_full.unwrap().len()).unwrap();
        for layout in [TextLayout::Plain, TextLayout::Groups] {
            let (full, full_counts, full_capacity) =
                render_lu_bu_chain(600, layout, ByteLimit::new(usize::MAX).unwrap());
            let full = full.unwrap();
            assert_eq!(full_capacity.current, 0);
            let exact = ByteLimit::new(full.len()).unwrap();
            let (fitted, _, fitted_capacity) = render_lu_bu_chain(600, layout, exact);
            assert_eq!(fitted.unwrap(), full);
            assert_eq!(fitted_capacity.current, 0);

            let short = ByteLimit::new(full.len() - 1).unwrap();
            let (refused, _, refused_capacity) = render_lu_bu_chain(600, layout, short);
            assert!(matches!(refused, Err(OutputError::Limit { .. })));
            assert_eq!(refused_capacity.current, 0);

            let (next, next_counts, next_capacity) = render_lu_bu_chain(601, layout, refusal_limit);
            assert!(matches!(next, Err(OutputError::Limit { .. })));
            assert_eq!(next_capacity.current, 0);
            assert_eq!(
                next_counts.phoneme_conversions,
                full_counts.phoneme_conversions + 1
            );
            let (later, later_counts, later_capacity) =
                render_lu_bu_chain(602, layout, refusal_limit);
            assert!(matches!(later, Err(OutputError::Limit { .. })));
            assert_eq!(later_capacity.current, 0);
            assert_eq!(
                later_counts.phoneme_conversions, next_counts.phoneme_conversions,
                "{layout:?}: next={next_counts:?} later={later_counts:?} full={full_counts:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn option_b_group_projection_bounds_hold_across_the_probe_family() {
        for n in [24, 48, 96, 192, 384] {
            let source = format!("{}zoi gy. {} .gy.", "zo mi .i ".repeat(n), "x".repeat(73));
            let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
            let valid = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                &source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &words,
                &source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            for clean_recovered in [false, true] {
                let render = |layout, limit| {
                    if clean_recovered {
                        crate::pretty_recovered_syntax_text_with_limit(
                            &recovered,
                            &source,
                            layout,
                            BracketRenderOptions::default(),
                            limit,
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    } else {
                        pretty_generated_model_text_with_limit(
                            &valid,
                            &source,
                            layout,
                            BracketRenderOptions::default(),
                            limit,
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    }
                };
                let plain = render(TextLayout::Plain, ByteLimit::new(usize::MAX).unwrap()).unwrap();
                let body_end = plain.find("xxx").unwrap() + 73;
                for (cut, quote_copies) in [(body_end - 1, 0), (body_end, 1)] {
                    let (result, counts) = crate::measurement::measure(|| {
                        render(TextLayout::Groups, ByteLimit::new(cut).unwrap())
                    });
                    assert!(
                        matches!(result, Err(OutputError::Limit { .. })),
                        "n={n} clean_recovered={clean_recovered} cut={cut}"
                    );
                    assert_eq!(counts.quote_copies, quote_copies, "n={n} cut={cut}");
                    assert_eq!(counts.error_copies, 0, "n={n} cut={cut}");
                    assert_eq!(counts.sink_events, 0, "n={n} cut={cut}");
                    assert_eq!(
                        counts.phoneme_conversions,
                        3 * n + 2 + quote_copies,
                        "n={n} clean_recovered={clean_recovered} cut={cut}"
                    );
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn option_b_mixed_recovery_counts_each_selected_error_copy() {
        let source = format!("@ zoi gy. {} .gy.", "x".repeat(73));
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(&source);
        let (result, counts) = crate::measurement::measure(|| {
            crate::pretty_recovered_morphology_brackets_with_limit(
                &recovered,
                &source,
                BracketRenderOptions::default(),
                ByteLimit::new(73).unwrap(),
                &jbotci_interrupt::CancellationToken::never(),
            )
        });
        assert!(matches!(result, Err(OutputError::Limit { .. })));
        assert_eq!(counts.quote_copies, 0);
        assert_eq!(counts.error_copies, 2);
        assert_eq!(counts.sink_events, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_quote_bodies_use_emission_visibility_at_exact_limits() {
        for recovered in [false, true] {
            for (source, plain, groups) in [
                ("zoi gy.  .gy.", "zoĭ gy gy", "(zoĭ gy gy)"),
                (
                    "zoi gy.  .gy. .i zoi gy.  .gy.",
                    "zoĭ gy gy .i zoĭ gy gy",
                    "([zoĭ gy gy] [.i {zoĭ gy gy}])",
                ),
            ] {
                let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
                let options = jbotci_syntax::ParseOptions::default();
                let valid =
                    jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                        &words, source, &options,
                    )
                    .unwrap();
                let damaged = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words, source, &options,
                )
                .unwrap();
                for (layout, expected) in [(TextLayout::Plain, plain), (TextLayout::Groups, groups)]
                {
                    assert_exact_and_one_byte_short(
                        |limit| {
                            if recovered {
                                crate::pretty_recovered_syntax_text_with_limit(
                                    &damaged,
                                    source,
                                    layout,
                                    BracketRenderOptions::default(),
                                    limit,
                                    &jbotci_interrupt::CancellationToken::never(),
                                )
                            } else {
                                pretty_generated_model_text_with_limit(
                                    &valid,
                                    source,
                                    layout,
                                    BracketRenderOptions::default(),
                                    limit,
                                    &jbotci_interrupt::CancellationToken::never(),
                                )
                            }
                        },
                        expected,
                    );
                }
            }
        }

        let source = "zoi gy.  .gy.";
        let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
        assert_exact_and_one_byte_short(
            |limit| {
                pretty_morphology_brackets_with_limit(
                    &words,
                    source,
                    BracketRenderOptions::default(),
                    limit,
                    &jbotci_interrupt::CancellationToken::never(),
                )
            },
            "(zoĭ gy gy)",
        );

        let quote = WordLike::single_word_quote(
            Word::from_kind(
                jbotci_morphology::WordKind::Cmavo,
                Phonemes::from_canonical("zo'oi".to_owned()).unwrap(),
                jbotci_source::SourceSpan::new(None, 0, 5, 0, 5).unwrap(),
            ),
            jbotci_morphology::Verbatim::new(
                jbotci_source::SourceSpan::new(None, 0, 3, 0, 3).unwrap(),
                "   ".to_owned(),
            ),
        );
        let expected = pretty_morphology_brackets_with_limit(
            std::slice::from_ref(&quote),
            "zo'oi   ",
            BracketRenderOptions::default(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap();
        assert_exact_and_one_byte_short(
            |limit| {
                pretty_morphology_brackets_with_limit(
                    std::slice::from_ref(&quote),
                    "zo'oi   ",
                    BracketRenderOptions::default(),
                    limit,
                    &jbotci_interrupt::CancellationToken::never(),
                )
            },
            &expected,
        );

        assert_exact_and_one_byte_short(
            |limit| {
                let request = crate::budget::RequestOutput::for_text(limit);
                render_word_brackets(
                    vec![sexpr::error_leaf_with_range(String::new(), None)],
                    BracketRenderOptions::default(),
                    &request,
                    &jbotci_interrupt::CancellationToken::never(),
                    |item, _context| Ok(item),
                )
            },
            "‼‼",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_quote_children_keep_their_positions_at_exact_limits() {
        for source in ["zoi gy.  .gy. .i mi", "mi .i zoi gy.  .gy."] {
            let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
            let valid = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            for layout in [TextLayout::Plain, TextLayout::Groups] {
                let expected = pretty_generated_model_text_with_limit(
                    &valid,
                    source,
                    layout,
                    BracketRenderOptions::default(),
                    ByteLimit::new(usize::MAX).unwrap(),
                    &jbotci_interrupt::CancellationToken::never(),
                )
                .unwrap();
                assert_exact_and_one_byte_short(
                    |limit| {
                        pretty_generated_model_text_with_limit(
                            &valid,
                            source,
                            layout,
                            BracketRenderOptions::default(),
                            limit,
                            &jbotci_interrupt::CancellationToken::never(),
                        )
                    },
                    &expected,
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mixed_recovery_shares_one_projection_account_before_a_quote_copy() {
        let source = format!("@ zoi gy. {} .gy.", "x".repeat(73));
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(&source);
        let (result, copies) = quote_body_copy_count(|| {
            crate::pretty_recovered_morphology_brackets_with_limit(
                &recovered,
                &source,
                BracketRenderOptions::default(),
                ByteLimit::new(73).unwrap(),
                &jbotci_interrupt::CancellationToken::never(),
            )
        });
        assert!(matches!(result, Err(OutputError::Limit { .. })));
        assert_eq!(copies, 0);
    }
}
