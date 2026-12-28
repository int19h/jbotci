//! Structural renderers for recovered morphology and syntax results.

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_ensures, invariant, new, requires};
use jbotci_morphology::{MorphologyError, RecoveredMorphologySegmentation, WordLike};
use jbotci_source::SourceSpan;
use jbotci_syntax::{RecoveredSyntaxParse, SyntaxError};
use jbotci_tree::pretty_debug::{NamedField, PrettyDebug, RawDebug};
use jbotci_tree::{FieldRef, RecoveryItemState, RecoveryProjection, TreeVisitor};
use serde::Serialize;
#[cfg(test)]
use serde_json::{Map, Value};

use crate::budget::ByteLimit;
#[cfg(test)]
use crate::json;
use crate::supplied::supplied_terminator;
use crate::tree::{self, RecoveryTreeError, TreeValue};
use crate::{
    BracketRenderOptions, BracketSourceConstruct, BracketSourceRange, Indentation,
    JsonRenderOptions, OutputError, TreeRenderOptions, brackets, sexpr,
};

#[invariant(error_index < diagnostic_count, "recovery error indices must resolve to a diagnostic")]
#[invariant(!diagnostic_code.is_empty(), "recovery errors must identify their diagnostic")]
#[invariant(!expected.is_empty(), "recovery errors must describe what was expected")]
#[invariant(span.is_empty() == text.is_empty(), "zero-width recovery markers have no source text")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecoveryRenderItem {
    pub(crate) error_index: usize,
    pub(crate) diagnostic_count: usize,
    pub(crate) diagnostic_code: String,
    pub(crate) expected: Vec<String>,
    pub(crate) span: SourceSpan,
    pub(crate) text: crate::budget::AccountedString,
}

#[contract_trait]
impl PrettyDebug for RecoveryRenderItem {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(
        &self,
        out: &mut jbotci_tree::pretty_debug::PrettyDebugWriter<'_>,
    ) -> std::fmt::Result {
        let text = self.text.as_str();
        out.record(
            "RecoveryRenderItem",
            &[
                new!(NamedField {
                    name: "error_index",
                    value: &self.error_index,
                }),
                new!(NamedField {
                    name: "diagnostic_count",
                    value: &self.diagnostic_count,
                }),
                new!(NamedField {
                    name: "diagnostic_code",
                    value: &self.diagnostic_code,
                }),
                new!(NamedField {
                    name: "expected",
                    value: &self.expected,
                }),
                new!(NamedField {
                    name: "span",
                    value: &self.span,
                }),
                new!(NamedField {
                    name: "text",
                    value: &text,
                }),
            ],
        )
    }
}

/// The escaping a recovery leaf is charged for.
///
/// Terminal text, a JSON string, and a Rust `Debug` string escape the same
/// source to different lengths.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeafEncoding {
    Terminal,
    JsonString,
    Debug,
}

#[invariant(::Valid { .. } => true)]
#[invariant(::Error { item } => item.error_index < item.diagnostic_count)]
#[derive(Debug, jbotci_tree::PrettyDebug)]
enum RecoveredMorphologySequenceItem<'tree> {
    Valid {
        word: &'tree jbotci_morphology::WordLike,
    },
    Error {
        item: RecoveryRenderItem,
    },
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn recovery_item_from_span(
    error_index: usize,
    diagnostic_count: usize,
    diagnostic_code: String,
    expected: Vec<String>,
    span: SourceSpan,
    source: &str,
    max_bytes: &crate::budget::OutputBudget,
    encoding: LeafEncoding,
) -> Result<RecoveryRenderItem, OutputError> {
    // The original span is still a borrow here. An oversized span copies nothing.
    let Some(borrowed) = source.get(span.byte_start..span.byte_end) else {
        return Err(OutputError::Recovery(format!(
            "recovery span {}..{} is outside the source text",
            span.byte_start, span.byte_end
        )));
    };
    let Some(bytes) = escaped_leaf_len(borrowed, max_bytes.remaining(), encoding) else {
        return Err(OutputError::Limit {
            limit: max_bytes.limit(),
        });
    };
    #[cfg(test)]
    crate::measurement::error_copy();
    let text = max_bytes
        .copy_accounted(borrowed, bytes)
        .map_err(|error| OutputError::Limit { limit: error.limit })?;
    if error_index >= diagnostic_count {
        return Err(OutputError::Recovery(format!(
            "recovery error index {error_index} is outside {diagnostic_count} diagnostics"
        )));
    }
    if diagnostic_code.is_empty() || expected.is_empty() || span.is_empty() != text.is_empty() {
        return Err(OutputError::Recovery(
            "recovery item metadata violates renderer invariants".to_owned(),
        ));
    }
    Ok(new!(RecoveryRenderItem {
        error_index,
        diagnostic_count,
        diagnostic_code,
        expected,
        span,
        text,
    }))
}

/// Count the Rust `Debug` bytes written for `text` until `room` is passed.
#[requires(true)]
#[ensures(ret.is_none_or(|len| len <= room))]
fn debug_string_len_within(text: &str, room: usize) -> Option<usize> {
    let mut sink = crate::styled::CountingSink::limited(room);
    std::io::Write::write_fmt(&mut sink, format_args!("{text:?}")).ok()?;
    Some(sink.count())
}

#[requires(true)]
#[ensures(ret.is_some_and(|len| len <= room) || ret.is_none())]
fn escaped_leaf_len(text: &str, room: usize, encoding: LeafEncoding) -> Option<usize> {
    match encoding {
        LeafEncoding::Terminal => crate::styled::escaped_byte_len_within(text, room),
        LeafEncoding::JsonString => crate::json_writer::json_string_body_len_within(text, room),
        LeafEncoding::Debug => debug_string_len_within(text, room),
    }
}

#[requires(error_index < errors.len())]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn morphology_recovery_item(
    error_index: usize,
    errors: &[MorphologyError],
    span: &SourceSpan,
    source: &str,
    max_bytes: &crate::budget::OutputBudget,
    encoding: LeafEncoding,
) -> Result<RecoveryRenderItem, OutputError> {
    let (diagnostic_code, expected) = match &errors[error_index] {
        MorphologyError::Invalid { kind, .. } => (
            kind.code().to_owned(),
            vec![errors[error_index].diagnostic_message()],
        ),
        MorphologyError::UnterminatedZoiQuote { delimiter, .. } => (
            "morphology.unterminated-zoi-quote".to_owned(),
            vec![format!("closing delimiter `{delimiter}`")],
        ),
        MorphologyError::DialectExpansion(failure) => (
            "morphology.dialect-expansion-limit".to_owned(),
            vec![failure.to_string()],
        ),
        MorphologyError::SourceSpan(_) => (
            "morphology.source-span".to_owned(),
            vec!["valid source span".to_owned()],
        ),
        MorphologyError::Interrupted => return Err(OutputError::Interrupted),
    };
    recovery_item_from_span(
        error_index,
        errors.len(),
        diagnostic_code,
        expected,
        span.clone(),
        source,
        max_bytes,
        encoding,
    )
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn syntax_recovery_item<E: RecoveryItemState + Serialize>(
    item: &E,
    errors: &[SyntaxError],
    source: &str,
    max_bytes: &crate::budget::OutputBudget,
    encoding: LeafEncoding,
) -> Result<RecoveryRenderItem, OutputError> {
    let error_index = item.recovery_error_index().ok_or_else(|| {
        OutputError::Recovery("syntax recovery item has no diagnostic index".to_owned())
    })?;
    let error = errors.get(error_index).ok_or_else(|| {
        OutputError::Recovery(format!(
            "syntax recovery error index {error_index} is outside {} diagnostics",
            errors.len()
        ))
    })?;
    let (diagnostic_code, expected) = match error {
        SyntaxError::InvalidPreparedTokenOrder(error) => {
            return Err(OutputError::Recovery(error.to_string()));
        }
        SyntaxError::NotImplemented => (
            "syntax.not-implemented".to_owned(),
            vec!["implemented syntax parser".to_owned()],
        ),
        SyntaxError::Parse { kind, expected, .. } => (
            kind.code().to_owned(),
            if expected.is_empty() {
                vec![kind.message().to_owned()]
            } else {
                expected.clone()
            },
        ),
        SyntaxError::Interrupted => return Err(OutputError::Interrupted),
    };
    let span = recovery_item_span(item).ok_or_else(|| {
        OutputError::Recovery("syntax recovery item has no source span".to_owned())
    })?;
    recovery_item_from_span(
        error_index,
        errors.len(),
        diagnostic_code,
        expected,
        span,
        source,
        max_bytes,
        encoding,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|span| span.byte_start <= span.byte_end && span.char_start <= span.char_end))]
fn recovery_item_span(item: &impl RecoveryItemState) -> Option<SourceSpan> {
    let mut result: Option<SourceSpan> = None;
    item.visit_source_spans(&mut |span| {
        result = Some(match result.take() {
            None => span.clone(),
            Some(existing) => SourceSpan::new(
                existing
                    .source_id
                    .clone()
                    .or_else(|| span.source_id.clone()),
                existing.byte_start.min(span.byte_start),
                existing.byte_end.max(span.byte_end),
                existing.char_start.min(span.char_start),
                existing.char_end.max(span.char_end),
            )
            .expect("unions of valid source spans remain ordered"),
        });
    });
    result
}

#[invariant(recovered.errors.len() == recovered.error_regions.len())]
struct RecoveredMorphologySequence<'tree> {
    recovered: &'tree RecoveredMorphologySegmentation,
    source: &'tree str,
    words: std::iter::Peekable<std::slice::Iter<'tree, jbotci_morphology::WordLike>>,
    errors: std::iter::Peekable<std::iter::Enumerate<std::slice::Iter<'tree, SourceSpan>>>,
    max_bytes: crate::budget::OutputBudget,
    encoding: LeafEncoding,
}

#[requires(recovered.errors.len() == recovered.error_regions.len())]
#[ensures(true)]
fn recovered_morphology_sequence<'tree>(
    recovered: &'tree RecoveredMorphologySegmentation,
    source: &'tree str,
    max_bytes: &crate::budget::OutputBudget,
    encoding: LeafEncoding,
) -> RecoveredMorphologySequence<'tree> {
    new!(RecoveredMorphologySequence {
        recovered,
        source,
        words: recovered.words.iter().peekable(),
        errors: recovered.error_regions.iter().enumerate().peekable(),
        max_bytes: max_bytes.clone(),
        encoding,
    })
}

impl<'tree> Iterator for RecoveredMorphologySequence<'tree> {
    type Item = Result<RecoveredMorphologySequenceItem<'tree>, OutputError>;

    #[requires(true)]
    #[ensures(true)]
    fn next(&mut self) -> Option<Self::Item> {
        let replacement = recovered_morphology_sequence(
            self.recovered,
            self.source,
            &self.max_bytes,
            self.encoding,
        );
        let mut data = std::mem::replace(self, replacement).into_data();
        let result = (|| {
            let word_start = data
                .words
                .peek()
                .and_then(|word| word.byte_range())
                .map(|range| range.start);
            let error_start = data.errors.peek().map(|(_, span)| span.byte_start);
            if error_start.is_some() && (word_start.is_none() || error_start < word_start) {
                let (error_index, span) = data.errors.next().expect("peeked error exists");
                Some(
                    morphology_recovery_item(
                        error_index,
                        &data.recovered.errors,
                        span,
                        data.source,
                        &data.max_bytes,
                        data.encoding,
                    )
                    .map(|item| new!(RecoveredMorphologySequenceItem::Error { item })),
                )
            } else {
                data.words
                    .next()
                    .map(|word| Ok(new!(RecoveredMorphologySequenceItem::Valid { word })))
            }
        })();
        *self = RecoveredMorphologySequence::from_data(data);
        result
    }
}

#[requires(true)]
#[ensures(recovered.words.is_empty() || ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn pretty_recovered_morphology_brackets_with_options(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: BracketRenderOptions,
) -> Result<String, OutputError> {
    pretty_recovered_morphology_brackets_with_limit(
        recovered,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_morphology_brackets_with_limit(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    if recovered.errors.is_empty() {
        return crate::pretty_morphology_brackets_with_limit(
            &recovered.words,
            source,
            options,
            limit,
            cancellation,
        );
    }
    let request = crate::budget::RequestOutput::for_text(limit);
    let leaves = request.projection();
    brackets::render_word_brackets(
        recovered_morphology_sequence(recovered, source, &leaves, LeafEncoding::Terminal),
        options,
        &request,
        cancellation,
        |item, context| match item?.into_data() {
            data!(RecoveredMorphologySequenceItem::Valid { word }) => {
                brackets::word_like_brackets(word, context)
            }
            data!(RecoveredMorphologySequenceItem::Error { item }) => {
                recovery_error_sexpr(&item, context)
            }
        },
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn pretty_recovered_morphology_tree_with_options(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: TreeRenderOptions,
) -> Result<String, OutputError> {
    pretty_recovered_morphology_tree_with_limit(
        recovered,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_morphology_tree_with_limit(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: TreeRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    if recovered.errors.is_empty() {
        return crate::pretty_morphology_tree_with_limit(
            &recovered.words,
            source,
            options,
            limit,
            cancellation,
        );
    }
    let request = crate::budget::RequestOutput::for_text(limit);
    let leaves = request.projection();
    let mut values = Vec::new();
    for item in recovered_morphology_sequence(recovered, source, &leaves, LeafEncoding::JsonString)
    {
        values.push(match item?.into_data() {
            data!(RecoveredMorphologySequenceItem::Valid { word }) => {
                tree::morphology_tree_value(word, source, options, &leaves)?
            }
            data!(RecoveredMorphologySequenceItem::Error { item }) => {
                recovery_error_tree_value(&item)
            }
        });
    }
    tree::render_tree_value_with_budget(
        &tree::collapse_value(TreeValue::Collection(values)),
        options,
        None,
        request.response(),
        cancellation,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn compact_recovered_morphology_json_string_with_options(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: JsonRenderOptions,
) -> Result<String, OutputError> {
    compact_recovered_morphology_json_string_with_limit(
        recovered,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn compact_recovered_morphology_json_string_with_limit(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: JsonRenderOptions,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    compact_recovered_morphology_json_string_with_limits(recovered, source, options, limit, limit)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= text_limit.get()) || ret.is_err())]
pub fn compact_recovered_morphology_json_string_with_limits(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: JsonRenderOptions,
    text_limit: ByteLimit,
    projection_limit: ByteLimit,
) -> Result<String, OutputError> {
    if recovered.errors.is_empty() {
        return crate::compact_morphology_json_string_with_limits(
            &recovered.words,
            options,
            text_limit,
            projection_limit,
        );
    }
    let mut document =
        recovered_morphology_json_document(recovered, source, projection_limit)?.compact();
    crate::json_elision::render_phoneme_fields(&mut document, options.phonemes);
    crate::json_writer::render_document(&document, 0, options, true, text_limit)
}

#[requires(recovered.errors.len() == recovered.error_regions.len())]
#[ensures(ret.as_ref().is_ok_and(|document| document.root().0 < document.nodes.len()) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|document| {
    let projection = new!(RecoveredMorphologyProjection { recovered, source });
    let expected = crate::json_document::JsonDocument::from_serde(&projection)
        .expect("the recovered morphology Serde reference serializes");
    document.assert_json_equal(&expected);
    true
}) || ret.is_err())]
fn recovered_morphology_json_document(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    projection_limit: ByteLimit,
) -> Result<crate::json_document::JsonDocument, OutputError> {
    // Check before projection so a cancelled segmentation stays `OutputError::Interrupted`.
    if recovered.errors.iter().any(MorphologyError::is_interrupted) {
        return Err(OutputError::Interrupted);
    }
    let mut builder =
        crate::json_builder::MorphologyJsonSequenceBuilder::new(projection_limit, None);
    let mut items = RecoveredMorphologyItems::new(recovered);
    while let Some(item) = items.next() {
        match item {
            RecoveredMorphologyItem::Word(word) => builder.push_word(word)?,
            RecoveredMorphologyItem::Error { index, span, error } => {
                let code = match error {
                    MorphologyError::Invalid { kind, .. } => kind.code(),
                    MorphologyError::UnterminatedZoiQuote { .. } => {
                        "morphology.unterminated-zoi-quote"
                    }
                    MorphologyError::DialectExpansion(_) => "morphology.dialect-expansion-limit",
                    MorphologyError::SourceSpan(_) => "morphology.source-span",
                    MorphologyError::Interrupted => return Err(OutputError::Interrupted),
                };
                let text = source.get(span.byte_start..span.byte_end).ok_or_else(|| {
                    OutputError::Json("recovery span is outside the source".to_owned())
                })?;
                let fields = new!(MorphologyRecoveryErrorProjection {
                    span: [span.char_start, span.char_end],
                    text,
                    expected: ExpectedMorphologyError(error),
                    error_index: index,
                    diagnostic_code: code,
                });
                builder.push_error(&MorphologyErrorConstructor { error: fields })?;
            }
        }
    }
    builder.finish()
}

#[invariant(::Word(_) => true)]
#[invariant(::Error { .. } => true)]
#[derive(Debug, Clone, Copy)]
enum RecoveredMorphologyItem<'a> {
    Word(&'a WordLike),
    Error {
        index: usize,
        span: &'a SourceSpan,
        error: &'a MorphologyError,
    },
}

#[invariant(true)]
struct RecoveredMorphologyItems<'a> {
    recovered: &'a RecoveredMorphologySegmentation,
    words: std::iter::Peekable<std::slice::Iter<'a, WordLike>>,
    errors: std::iter::Peekable<std::iter::Enumerate<std::slice::Iter<'a, SourceSpan>>>,
    word_start: Option<Option<usize>>,
}

impl<'a> RecoveredMorphologyItems<'a> {
    #[requires(recovered.errors.len() == recovered.error_regions.len())]
    #[ensures(ret.word_start.is_none())]
    fn new(recovered: &'a RecoveredMorphologySegmentation) -> Self {
        Self {
            recovered,
            words: recovered.words.iter().peekable(),
            errors: recovered.error_regions.iter().enumerate().peekable(),
            word_start: None,
        }
    }

    #[requires(true)]
    #[ensures(ret == self.word_start.expect("a cached word start"))]
    fn pending_word_start(&mut self) -> Option<usize> {
        if self.word_start.is_none() {
            #[cfg(test)]
            if self.words.peek().is_some() {
                WORD_START_QUERIES.with(|count| count.set(count.get() + 1));
            }
            self.word_start = Some(
                self.words
                    .peek()
                    .and_then(|word| word.byte_range())
                    .map(|range| range.start),
            );
        }
        self.word_start.expect("a cached word start")
    }
}

impl<'a> Iterator for RecoveredMorphologyItems<'a> {
    type Item = RecoveredMorphologyItem<'a>;

    #[requires(true)]
    #[ensures(true)]
    fn next(&mut self) -> Option<Self::Item> {
        let word_start = self.pending_word_start();
        let error_start = self.errors.peek().map(|(_, span)| span.byte_start);
        if error_start.is_some() && (word_start.is_none() || error_start < word_start) {
            let (index, span) = self.errors.next().expect("peeked recovery region");
            let error = &self.recovered.errors[index];
            Some(RecoveredMorphologyItem::Error { index, span, error })
        } else {
            self.word_start = None;
            self.words.next().map(RecoveredMorphologyItem::Word)
        }
    }
}

#[cfg(test)]
thread_local! {
    static WORD_START_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn reset_word_start_queries() {
    WORD_START_QUERIES.with(|count| count.set(0));
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn word_start_queries() -> usize {
    WORD_START_QUERIES.with(std::cell::Cell::get)
}

#[invariant(recovered.errors.len() == recovered.error_regions.len())]
struct RecoveredMorphologyProjection<'a> {
    recovered: &'a RecoveredMorphologySegmentation,
    source: &'a str,
}
impl Serialize for RecoveredMorphologyProjection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::{Error, SerializeSeq};
        let mut sequence = serializer.serialize_seq(None)?;
        let mut words = self.recovered.words.iter().peekable();
        let mut errors = self.recovered.error_regions.iter().enumerate().peekable();
        while words.peek().is_some() || errors.peek().is_some() {
            let word_start = words
                .peek()
                .and_then(|word| word.byte_range())
                .map(|range| range.start);
            let error_start = errors.peek().map(|(_, span)| span.byte_start);
            #[cfg(test)]
            json::record_reference_projection_visit();
            if error_start.is_some() && (word_start.is_none() || error_start < word_start) {
                let (index, span) = errors.next().expect("peeked recovery region");
                let error = &self.recovered.errors[index];
                let code = match error {
                    MorphologyError::Invalid { kind, .. } => kind.code(),
                    MorphologyError::UnterminatedZoiQuote { .. } => {
                        "morphology.unterminated-zoi-quote"
                    }
                    MorphologyError::DialectExpansion(_) => "morphology.dialect-expansion-limit",
                    MorphologyError::SourceSpan(_) => "morphology.source-span",
                    // `compact_recovered_morphology_json_string_with_limits`
                    // returns `OutputError::Interrupted` before serialize.
                    MorphologyError::Interrupted => {
                        return Err(S::Error::custom(
                            "interrupted morphology reached the JSON projection",
                        ));
                    }
                };
                let text = self
                    .source
                    .get(span.byte_start..span.byte_end)
                    .ok_or_else(|| S::Error::custom("recovery span is outside the source"))?;
                let fields = new!(MorphologyRecoveryErrorProjection {
                    span: [span.char_start, span.char_end],
                    text,
                    expected: ExpectedMorphologyError(error),
                    error_index: index,
                    diagnostic_code: code,
                });
                sequence.serialize_element(&MorphologyErrorConstructor { error: fields })?;
            } else {
                sequence.serialize_element(words.next().expect("peeked word"))?;
            }
        }
        sequence.end()
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= text_limit.get()) || ret.is_err())]
pub(crate) fn compact_recovered_morphology_json_string_with_serde_for_test(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    options: JsonRenderOptions,
    text_limit: ByteLimit,
    projection_limit: ByteLimit,
) -> Result<String, OutputError> {
    let projection = new!(RecoveredMorphologyProjection { recovered, source });
    let mut value = crate::compact_json_value_with_limit(&projection, projection_limit)?;
    json::render_phoneme_fields_in_json_value(&mut value, options.phonemes);
    crate::render_compact_json_value_with_limit(&value, options, text_limit)
}

#[invariant(span[0] <= span[1] && !diagnostic_code.is_empty())]
#[derive(Serialize)]
struct MorphologyRecoveryErrorProjection<'a> {
    span: [usize; 2],
    text: &'a str,
    expected: ExpectedMorphologyError<'a>,
    error_index: usize,
    diagnostic_code: &'static str,
}
#[invariant(true)]
#[derive(Serialize)]
pub(crate) struct MorphologyErrorConstructor<'a> {
    #[serde(rename = "Error")]
    error: MorphologyRecoveryErrorProjection<'a>,
}
#[invariant(true)]
struct ExpectedMorphologyError<'a>(&'a MorphologyError);
impl Serialize for ExpectedMorphologyError<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // collect_str writes the diagnostic directly into serde_json's bounded sink.
        struct_display_expected(self.0, serializer)
    }
}
#[requires(true)]
#[ensures(true)]
fn struct_display_expected<S: serde::Serializer>(
    error: &MorphologyError,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut sequence = serializer.serialize_seq(Some(1))?;
    sequence.serialize_element(&MorphologyExpectation(error))?;
    sequence.end()
}
#[invariant(true)]
struct MorphologyExpectation<'a>(&'a MorphologyError);
impl Serialize for MorphologyExpectation<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl std::fmt::Display for MorphologyExpectation<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            MorphologyError::Invalid { .. } => {
                let message = self.0.diagnostic_message();
                formatter.write_str(&message)
            }
            MorphologyError::UnterminatedZoiQuote { delimiter, .. } => {
                write!(formatter, "closing delimiter `{delimiter}`")
            }
            MorphologyError::DialectExpansion(failure) => write!(formatter, "{failure}"),
            MorphologyError::SourceSpan(_) => formatter.write_str("valid source span"),
            MorphologyError::Interrupted => formatter.write_str("computation interrupted"),
        }
    }
}

#[requires(indent.is_none_or(|indent| indent.spaces() == 0))]
#[ensures(ret.as_ref().is_ok_and(|text| text.ends_with('\n')) || ret.is_err())]
pub fn pretty_recovered_morphology_raw(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    indent: Option<Indentation>,
) -> Result<String, OutputError> {
    if recovered.errors.is_empty() {
        return Ok(debug_output(&recovered.words, indent));
    }
    Ok(debug_output(
        &recovered_morphology_sequence(
            recovered,
            source,
            &crate::budget::OutputBudget::unlimited(),
            LeafEncoding::Debug,
        )
        .collect::<Result<Vec<_>, _>>()?,
        indent,
    ))
}

#[requires(true)]
#[ensures(true)]
fn recovery_error_sexpr(
    item: &RecoveryRenderItem,
    context: &brackets::BracketContext,
) -> Result<sexpr::SExpr, OutputError> {
    context.admit_copied_leaf(&item.text)?;
    #[cfg(test)]
    crate::measurement::error_copy();
    Ok(sexpr::error_leaf_with_range(
        item.text.clone(),
        Some(new!(BracketSourceRange {
            byte_start: item.span.byte_start,
            byte_end: item.span.byte_end,
        })),
    ))
}

#[requires(true)]
#[ensures(true)]
fn recovery_error_tree_value(item: &RecoveryRenderItem) -> TreeValue {
    #[cfg(test)]
    crate::measurement::error_copy();
    TreeValue::Error {
        error: new!(RecoveryTreeError {
            text: item.text.clone(),
            span: Some((item.span.char_start, item.span.char_end)),
            error_index: item.error_index,
            diagnostic_count: item.diagnostic_count,
            diagnostic_code: item.diagnostic_code.clone(),
            expected: item.expected.clone(),
        }),
        provenance_leaf: None,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(matches!(ret, Value::Object(_)))]
fn recovery_error_json_value(item: &RecoveryRenderItem) -> Value {
    let mut fields = Map::new();
    fields.insert(
        "span".to_owned(),
        Value::Array(vec![item.span.char_start.into(), item.span.char_end.into()]),
    );
    fields.insert(
        "text".to_owned(),
        Value::String(item.text.as_str().to_owned()),
    );
    fields.insert(
        "expected".to_owned(),
        Value::Array(item.expected.iter().cloned().map(Value::String).collect()),
    );
    fields.insert("error_index".to_owned(), item.error_index.into());
    fields.insert(
        "diagnostic_code".to_owned(),
        Value::String(item.diagnostic_code.clone()),
    );
    json::constructor_value("Error", Value::Object(fields))
}

#[requires(indent.is_none_or(|indent| indent.spaces() == 0))]
#[ensures(ret.ends_with('\n'))]
fn debug_output(value: &impl PrettyDebug, indent: Option<Indentation>) -> String {
    if indent == Some(Indentation::compact()) {
        format!("{value:?}\n")
    } else {
        let mut output = String::new();
        RawDebug(value).write(&mut output).expect("write to string");
        output.push('\n');
        output
    }
}

#[invariant(true)]
#[derive(Debug)]
struct RecoveredBracketFrame {
    children: Vec<sexpr::SExpr>,
    constructs: Vec<BracketSourceConstruct>,
}

#[invariant(true)]
#[derive(Debug)]
struct RecoveredBracketBuilder<'source, 'errors> {
    context: brackets::BracketContext,
    source: &'source str,
    errors: &'errors [SyntaxError],
    stack: Vec<RecoveredBracketFrame>,
    root: Option<sexpr::SExpr>,
    last_byte_end: Option<usize>,
    render_error: Option<OutputError>,
    recovery_projection: RecoveryProjection,
    cancellation: jbotci_interrupt::CancellationToken,
    occurrences: Option<Vec<crate::mekso::PlainOccurrence>>,
}

impl<'source, 'errors> RecoveredBracketBuilder<'source, 'errors> {
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.source, source))]
    #[ensures(ret.errors.as_ptr() == errors.as_ptr() && ret.errors.len() == errors.len())]
    #[ensures(ret.stack.is_empty() && ret.root.is_none() && ret.render_error.is_none())]
    fn new(
        source: &'source str,
        errors: &'errors [SyntaxError],
        options: BracketRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Self {
        Self {
            context: brackets::BracketContext::new(options, leaf_budget.clone()),
            source,
            errors,
            stack: Vec::new(),
            root: None,
            last_byte_end: None,
            render_error: None,
            recovery_projection: RecoveryProjection::default(),
            cancellation: cancellation.clone(),
            occurrences: None,
        }
    }

    #[requires(true)]
    #[ensures(ret.occurrences.as_ref().is_some_and(Vec::is_empty))]
    fn with_occurrences(
        source: &'source str,
        errors: &'errors [SyntaxError],
        options: BracketRenderOptions,
        leaf_budget: &crate::budget::OutputBudget,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Self {
        let mut visitor = Self::new(source, errors, options, leaf_budget, cancellation);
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

    #[requires(self.render_error.is_some() || self.stack.is_empty())]
    #[ensures(true)]
    #[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn finish(self) -> Result<sexpr::SExpr, OutputError> {
        if let Some(error) = self.render_error {
            return Err(error);
        }
        self.root.ok_or_else(|| {
            OutputError::Recovery("recovered bracket walk produced no root".to_owned())
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn push(&mut self, value: sexpr::SExpr) {
        if let Some(frame) = self.stack.last_mut() {
            frame.children.push(value);
        } else {
            self.root = Some(value);
        }
    }

    #[requires(!self.stack.is_empty())]
    #[ensures(true)]
    fn pop(&mut self) {
        let frame = self.stack.pop().expect("entered bracket frame exists");
        self.push(sexpr::node_with_constructs(
            frame.children,
            frame.constructs,
        ));
    }
}

impl<'tree> TreeVisitor<'tree> for RecoveredBracketBuilder<'_, '_> {
    type Node = jbotci_syntax::generated_model::recovered::NodeRef<'tree>;
    type Atom = jbotci_syntax::generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.render_error.is_some() || self.cancellation.is_cancelled() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.stack.push(RecoveredBracketFrame {
            children: Vec::new(),
            constructs: brackets::bracket_source_construct(node.constructor_name())
                .into_iter()
                .collect(),
        });
    }

    #[requires(!self.stack.is_empty())]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        self.pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, _field: FieldRef) {
        self.stack.push(RecoveredBracketFrame {
            children: Vec::new(),
            constructs: Vec::new(),
        });
    }

    #[requires(!self.stack.is_empty())]
    #[ensures(true)]
    fn exit_field(&mut self, _field: FieldRef) {
        self.pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.stack.push(RecoveredBracketFrame {
            children: Vec::new(),
            constructs: Vec::new(),
        });
    }

    #[requires(!self.stack.is_empty())]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        self.pop();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let jbotci_syntax::generated_model::recovered::AtomRef::Token(token) = atom;
        if let Some(span) = token.source_spans().into_iter().last() {
            self.last_byte_end = Some(span.byte_end);
        }
        self.recovery_projection.separate();
        match brackets::word(token, &self.context) {
            Ok(value) => {
                self.record_occurrence(&value);
                self.push(value);
            }
            Err(error) => self.render_error = Some(error),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: FieldRef) {
        if self.render_error.is_some() || !self.context.options.show_elided {
            return;
        }
        let Some(supplied) = supplied_terminator(field) else {
            return;
        };
        self.recovery_projection.separate();
        match brackets::elided_terminator_leaf_at_byte_end(
            supplied,
            self.last_byte_end,
            &self.context,
        ) {
            Ok(value) => {
                self.record_occurrence(&value);
                self.push(value);
            }
            Err(error) => self.render_error = Some(error),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        if !self.recovery_projection.include(item) {
            return;
        }
        match syntax_recovery_item(
            item,
            self.errors,
            self.source,
            &self.context.leaf_budget,
            LeafEncoding::Terminal,
        ) {
            Ok(item) => {
                self.last_byte_end = self.last_byte_end.max(Some(item.span.byte_end));
                match recovery_error_sexpr(&item, &self.context) {
                    Ok(value) => {
                        self.record_occurrence(&value);
                        self.push(value);
                    }
                    Err(error) => self.render_error = Some(error),
                }
            }
            Err(error) => self.render_error = Some(error),
        }
    }
}

#[requires(true)]
#[ensures(!recovered.errors.is_empty() || ret.is_ok())]
#[expensive_ensures(ret.as_ref().is_ok_and(|text| !text.is_empty() || recovered.errors.is_empty()) || ret.is_err())]
pub fn pretty_recovered_syntax_brackets_with_options(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
) -> Result<String, OutputError> {
    pretty_recovered_syntax_brackets_with_limit(
        recovered,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        &jbotci_interrupt::CancellationToken::never(),
    )
}

/// Render recovered brackets or plain text until `cancellation` is set.
///
/// The flag is read before the walk and again when it returns; a set flag
/// discards the s-expression instead of rendering it. Render errors stop the
/// walk immediately. The string writer also reads the flag at each node.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_syntax_text_with_limit(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    layout: sexpr::TextLayout,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    if cancellation.is_cancelled_entry() {
        return Err(OutputError::Interrupted);
    }
    let request = crate::budget::RequestOutput::for_text(limit);
    let leaves = request.projection();
    let mut visitor =
        RecoveredBracketBuilder::new(source, &recovered.errors, options, &leaves, cancellation);
    let _ = jbotci_syntax::generated_model::recovered::TreeNode::try_visit_in_order(
        recovered.parse_tree.as_ref(),
        &mut visitor,
    );
    if cancellation.is_cancelled_exit() {
        return Err(OutputError::Interrupted);
    }
    let value = sexpr::flatten(visitor.finish()?);
    sexpr::charge_projection_shape(&value, 0, layout, options, &leaves)?;
    sexpr::render_text_with_request(&value, layout, options, &request, cancellation)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_syntax_brackets_with_limit(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    pretty_recovered_syntax_text_with_limit(
        recovered,
        source,
        sexpr::TextLayout::Groups,
        options,
        limit,
        cancellation,
    )
}

#[requires(true)]
#[ensures(!recovered.errors.is_empty() || ret.is_ok())]
#[expensive_ensures(ret.as_ref().is_ok_and(|fragments| !fragments.is_empty() || recovered.errors.is_empty()) || ret.is_err())]
pub fn pretty_recovered_syntax_bracket_source_fragments_with_options(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
) -> Result<Vec<crate::BracketSourceFragment>, OutputError> {
    pretty_recovered_syntax_bracket_source_fragments_with_cancellation(
        recovered,
        source,
        options,
        &jbotci_interrupt::CancellationToken::never(),
    )
}

/// The bracket fragments of a recovered tree. The tree walk reads `cancellation`.
///
/// The result is `Interrupted` only when that flag is set.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented() || !recovered.errors.is_empty())]
#[ensures(!matches!(ret, Err(OutputError::Interrupted)) || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(ret.as_ref().is_ok_and(|fragments| !fragments.is_empty() || recovered.errors.is_empty()) || ret.is_err())]
pub fn pretty_recovered_syntax_bracket_source_fragments_with_cancellation(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Vec<crate::BracketSourceFragment>, OutputError> {
    let value = recovered_flat_bracket_sexpr(recovered, source, options, cancellation)?;
    Ok(sexpr::render_source_fragments_with_options(
        &value,
        sexpr::TextLayout::Groups,
        options,
    ))
}

#[requires(true)]
#[ensures(!recovered.errors.is_empty() || ret.is_ok())]
#[expensive_ensures(ret.as_ref().is_ok_and(|(brackets, plain)| {
    (!brackets.is_empty() || recovered.errors.is_empty())
        && (!plain.is_empty() || recovered.errors.is_empty())
}) || ret.is_err())]
pub fn pretty_recovered_syntax_source_fragment_pair_with_options(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
) -> Result<
    (
        Vec<crate::BracketSourceFragment>,
        Vec<crate::BracketSourceFragment>,
    ),
    OutputError,
> {
    let value = recovered_flat_bracket_sexpr(
        recovered,
        source,
        options,
        &jbotci_interrupt::CancellationToken::never(),
    )?;
    Ok((
        sexpr::render_source_fragments_with_options(&value, sexpr::TextLayout::Groups, options),
        sexpr::render_source_fragments_with_options(&value, sexpr::TextLayout::Plain, options),
    ))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|occurrences| occurrences.iter().enumerate().all(|(index, occurrence)| occurrence.id == index)) || ret.is_err())]
pub(crate) fn recovered_plain_occurrences<T>(
    node: &T,
    errors: &[SyntaxError],
    source: &str,
    options: BracketRenderOptions,
    leaf_budget: &crate::budget::OutputBudget,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Vec<crate::mekso::PlainOccurrence>, OutputError>
where
    T: jbotci_syntax::generated_model::recovered::TreeNode,
{
    let mut visitor = RecoveredBracketBuilder::with_occurrences(
        source,
        errors,
        options,
        leaf_budget,
        cancellation,
    );
    let _ =
        jbotci_syntax::generated_model::recovered::TreeNode::try_visit_in_order(node, &mut visitor);
    if let Some(error) = visitor.render_error {
        return Err(error);
    }
    // A walk that the flag stopped has only part of the occurrences.
    if cancellation.is_cancelled_exit() {
        return Err(OutputError::Interrupted);
    }
    Ok(visitor
        .occurrences
        .expect("occurrence projection enables occurrence storage"))
}

#[requires(true)]
#[ensures(!matches!(ret, Err(OutputError::Interrupted)) || cancellation.is_cancelled_uninstrumented())]
fn recovered_flat_bracket_sexpr(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<sexpr::SExpr, OutputError> {
    let leaves = crate::budget::OutputBudget::unlimited();
    let mut visitor =
        RecoveredBracketBuilder::new(source, &recovered.errors, options, &leaves, cancellation);
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "output.sexpr-build",
        ));
        let _ = jbotci_syntax::generated_model::recovered::TreeNode::try_visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );
    }
    // A walk that the flag stopped has no complete bracket tree.
    if cancellation.is_cancelled_exit() {
        return Err(OutputError::Interrupted);
    }
    Ok(sexpr::flatten(visitor.finish()?))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn pretty_recovered_syntax_tree_with_options(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
) -> Result<String, OutputError> {
    pretty_recovered_syntax_tree_with_limit(
        recovered,
        source,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_syntax_tree_with_limit(
    recovered: &RecoveredSyntaxParse,
    source: &str,
    options: TreeRenderOptions,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    tree::pretty_recovered_generated_model_tree_with_limit(recovered, source, options, limit)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn compact_recovered_syntax_json_string_with_options(
    recovered: &RecoveredSyntaxParse,
    options: JsonRenderOptions,
) -> Result<String, OutputError> {
    compact_recovered_syntax_json_string_with_limits(
        recovered,
        options,
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
        ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn compact_recovered_syntax_json_string_with_limits(
    recovered: &RecoveredSyntaxParse,
    options: JsonRenderOptions,
    limit: ByteLimit,
    projection_limit: ByteLimit,
) -> Result<String, OutputError> {
    let document = crate::json_builder::recovered_json_document(
        recovered.parse_tree.as_ref(),
        projection_limit,
    )?;
    crate::render_generated_json_document(document, options, limit)
}

#[requires(indent.is_none_or(|indent| indent.spaces() == 0))]
#[ensures(ret.ends_with('\n'))]
pub fn pretty_recovered_syntax_raw(
    recovered: &RecoveredSyntaxParse,
    indent: Option<Indentation>,
) -> String {
    match recovered.parse_tree.as_ref().clone().try_into_valid() {
        Ok(valid) => debug_output(&valid, indent),
        Err(_) => debug_output(recovered.parse_tree.as_ref(), indent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jbotci_morphology::RecoveredMorphologySegmentationData;
    use jbotci_syntax::{ParseOptions, SyntaxErrorKind};

    #[invariant(true)]
    #[derive(Default)]
    struct DebugWriteCount {
        writes: usize,
        bytes: usize,
    }

    impl std::fmt::Write for DebugWriteCount {
        #[requires(true)]
        #[ensures(self.writes == old(self.writes) + 1)]
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.writes += 1;
            self.bytes += text.len();
            Ok(())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn debug_write_count(value: &(impl PrettyDebug + ?Sized)) -> DebugWriteCount {
        let mut count = DebugWriteCount::default();
        RawDebug(value).write(&mut count).expect("count writes");
        count
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pretty_raw_writes_each_indent_once() {
        let quotes = |levels| {
            let source = format!("{}mi{}", "lu ".repeat(levels), " li'u".repeat(levels));
            let words =
                jbotci_morphology::segment_words_with_modifiers(&source).expect("quote morphology");
            let parsed = jbotci_syntax::parse_syntax_tree(&words).expect("quote syntax");
            debug_write_count(parsed.parse_tree.as_ref())
        };
        let letter_words = |levels| {
            let source = format!("mi{}", " bu".repeat(levels));
            let words = jbotci_morphology::segment_words_with_modifiers(&source)
                .expect("letter morphology");
            debug_write_count(&words)
        };
        for (label, small, large) in [
            ("quotes", quotes(8), quotes(16)),
            ("letter words", letter_words(64), letter_words(128)),
        ] {
            // The output contains more indentation, but each line still
            // writes its prefix in one call.
            assert!(large.bytes > 3 * small.bytes, "{label}");
            assert!(large.writes > small.writes, "{label}");
            assert!(
                2 * large.writes <= 5 * small.writes,
                "doubling {label} depth grew {} writes to {}",
                small.writes,
                large.writes,
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pretty_raw_matches_native_debug() {
        let expect_native = |actual: String, native: String, markers: &[&str]| {
            for marker in markers {
                assert!(native.contains(marker), "input must format {marker}");
            }
            assert_eq!(actual, native);
        };
        let limit = ByteLimit::new(usize::MAX).expect("positive byte limit");
        for (source, markers) in [
            (
                "lu lu mi nelci zoi gy. (\\\"a,b\"), [{}] .gy li'u li'u",
                &[][..],
            ),
            (
                "ba'e mi ui nai cu klama",
                &["Emphasized {", "WithIndicator {"],
            ),
            (
                "lo bramlatu cu sutra to mi cadzu toi",
                &["Lujvo {", "WithFreeModifiers {", "Parenthetical"],
            ),
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("morphology");
            let parsed = jbotci_syntax::parse_syntax_tree(&words).expect("syntax");
            let model = parsed.parse_tree.as_ref();
            expect_native(
                raw_with_limit(model, None, limit).expect("raw syntax"),
                format!("{model:#?}\n"),
                markers,
            );
        }
        for (source, markers) in [
            (
                "mi viska lo",
                &["Chain {", "MissingRequiredField {", "Error("][..],
            ),
            (
                "mi klama to mi cadzu toi li'u le le cu cu",
                &[
                    "WithFreeModifiers {",
                    "PrefixedField {",
                    "SkippedTokens {",
                    "Valid(",
                ],
            ),
        ] {
            let recovered = parse_recovered_syntax(source);
            let model = recovered.parse_tree.as_ref();
            expect_native(
                pretty_recovered_syntax_raw_with_limit(&recovered, None, limit)
                    .expect("raw recovered syntax"),
                format!("{model:#?}\n"),
                markers,
            );
        }

        let source = "mi zoi .a. b";
        let recovered = recovered_words(source);
        let items = recovered_morphology_sequence(
            &recovered,
            source,
            &crate::budget::OutputBudget::unlimited(),
            LeafEncoding::Debug,
        )
        .collect::<Result<Vec<_>, _>>()
        .expect("recovered morphology sequence");
        expect_native(
            pretty_recovered_morphology_raw_with_limit(
                &recovered,
                source,
                None,
                limit,
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("raw recovered morphology"),
            format!("{items:#?}\n"),
            &["Valid {", "Error {", "RecoveryRenderItem {"],
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_recovered_syntax(source: &str) -> RecoveredSyntaxParse {
        let words = jbotci_morphology::segment_words_with_modifiers(source)
            .expect("syntax recovery probes use valid morphology");
        jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_only_terminal_field_still_collapses() {
        let source = "toi";
        let recovered = parse_recovered_syntax(source);
        assert_eq!(recovered.errors.len(), 1);
        assert_eq!(
            pretty_recovered_syntax_tree_with_options(
                &recovered,
                source,
                TreeRenderOptions::default(),
            )
            .expect("recovered tree"),
            "Error \"toi\"",
        );

        let json = compact_recovered_syntax_json_string_with_options(
            &recovered,
            JsonRenderOptions::default(),
        )
        .expect("recovered JSON");
        let json: Value = serde_json::from_str(&json).expect("JSON value");
        let err = &json["trailing"][0]["Error"];
        assert_eq!(err["kind"], "skipped-tokens");
        assert_eq!(err["error_index"], 0);
        assert_eq!(
            err["tokens"][0]["Plain"]["PlainWord"]["Cmavo"]["phonemes"],
            "toĭ"
        );
        assert_eq!(
            err["tokens"][0]["Plain"]["PlainWord"]["Cmavo"]["span"],
            serde_json::json!([0, 3])
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn merge_fixture(error_starts: &[usize]) -> RecoveredMorphologySegmentation {
        let source = " mi do";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("merge fixture words");
        let errors = error_starts
            .iter()
            .map(|start| MorphologyError::Invalid {
                kind: jbotci_morphology::MorphologyErrorKind::ExpectedWord,
                char_start: *start,
                char_end: *start,
                text: String::new(),
                context: None,
                detail: None,
            })
            .collect::<Vec<_>>();
        let error_regions = error_starts
            .iter()
            .map(|start| SourceSpan::new(None, *start, *start, *start, *start).expect("empty span"))
            .collect();
        new!(RecoveredMorphologySegmentation {
            words,
            errors,
            error_regions,
            warnings: Vec::new(),
            lexical_attempts: Vec::new(),
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_merge_preserves_order_and_caches_word_starts() {
        for (errors, expected) in [
            (&[0][..], "eww"),
            (&[3][..], "wew"),
            (&[6][..], "wwe"),
            (&[1][..], "wew"),
            (&[0, 0][..], "eeww"),
        ] {
            let recovered = merge_fixture(errors);
            reset_word_start_queries();
            let actual = RecoveredMorphologyItems::new(&recovered)
                .map(|item| match item {
                    RecoveredMorphologyItem::Word(_) => 'w',
                    RecoveredMorphologyItem::Error { .. } => 'e',
                })
                .collect::<String>();
            assert_eq!(actual, expected);
            assert_eq!(word_start_queries(), 2);

            let options = JsonRenderOptions {
                indent: Indentation::compact(),
                ..JsonRenderOptions::default()
            };
            let unlimited = ByteLimit::new(usize::MAX).unwrap();
            let actual = compact_recovered_morphology_json_string_with_limits(
                &recovered, " mi do", options, unlimited, unlimited,
            )
            .expect("merged morphology JSON");
            let expected = compact_recovered_morphology_json_string_with_serde_for_test(
                &recovered, " mi do", options, unlimited, unlimited,
            )
            .expect("merged morphology Serde reference");
            assert_eq!(actual, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_limits_name_the_reduced_budget() {
        let source = "mi zoi gy";
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);
        let options = JsonRenderOptions {
            indent: Indentation::compact(),
            ..JsonRenderOptions::default()
        };
        let unlimited = ByteLimit::new(usize::MAX).unwrap();
        let projection = new!(RecoveredMorphologyProjection {
            recovered: &recovered,
            source
        });
        let raw_size = crate::budget::bounded_json(&projection, unlimited)
            .expect("recovered raw reference")
            .len();
        let full = compact_recovered_morphology_json_string_with_limits(
            &recovered, source, options, unlimited, unlimited,
        )
        .expect("unlimited recovered morphology");
        let exact_raw = ByteLimit::new(raw_size).unwrap();
        let exact_text = ByteLimit::new(full.len()).unwrap();
        let decoded = compact_recovered_morphology_json_string_with_limits(
            &recovered, source, options, exact_text, exact_raw,
        )
        .expect("exact recovered limits");
        assert_eq!(decoded, full);
        let value: Value = serde_json::from_str(&decoded).expect("decoded recovered JSON");
        assert_eq!(value.as_array().map(Vec::len), Some(2));

        let short_raw = ByteLimit::new(raw_size - 1).unwrap();
        assert!(matches!(
            compact_recovered_morphology_json_string_with_limits(
                &recovered, source, options, exact_text, short_raw,
            ),
            Err(OutputError::Limit { limit }) if limit == short_raw
        ));
        let short_text = ByteLimit::new(full.len() - 1).unwrap();
        assert!(matches!(
            compact_recovered_morphology_json_string_with_limits(
                &recovered, source, options, short_text, exact_raw,
            ),
            Err(OutputError::Limit { limit }) if limit == short_text
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_sequence_counts_each_attempt_once() {
        let source = "mi zoi gy";
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);
        assert_eq!(recovered.words.len(), 1);
        assert_eq!(recovered.errors.len(), 1);
        let unlimited = ByteLimit::new(usize::MAX).unwrap();
        crate::json::reset_projection_visits();
        crate::json::reset_reference_projection_visits();
        let document = recovered_morphology_json_document(&recovered, source, unlimited)
            .expect("recovered morphology document");
        // One word and one error make two attempts. The builder counts each
        // attempt once, so the word does not count a second time.
        assert_eq!(crate::json::projection_visits(), 2);
        let crate::json_document::JsonNode::Array(roots) = document.node(document.root()).clone()
        else {
            panic!("recovered morphology root is a sequence");
        };
        assert_eq!(roots.len(), 2);
        // The Serde reference count stays separate from the product count.
        crate::json::reset_reference_projection_visits();
        let projection = new!(RecoveredMorphologyProjection {
            recovered: &recovered,
            source
        });
        let _expected = crate::json_document::JsonDocument::from_serde(&projection)
            .expect("recovered morphology Serde reference");
        assert_eq!(crate::json::reference_projection_visits(), 2);
        assert_eq!(crate::json::projection_visits(), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_phoneme_modes_match_main() {
        let source = "micyclaxu zoi gy";
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);
        let unlimited = ByteLimit::new(usize::MAX).unwrap();
        for mark_stress in [
            jbotci_morphology::StressMark::None,
            jbotci_morphology::StressMark::Caps,
            jbotci_morphology::StressMark::Acute,
        ] {
            for mark_glides in [
                jbotci_morphology::GlideMark::None,
                jbotci_morphology::GlideMark::Breve,
            ] {
                let options = JsonRenderOptions {
                    indent: Indentation::compact(),
                    phonemes: jbotci_morphology::PhonemeRenderOptions {
                        mark_stress,
                        mark_glides,
                    },
                    ..JsonRenderOptions::default()
                };
                let actual = compact_recovered_morphology_json_string_with_limits(
                    &recovered, source, options, unlimited, unlimited,
                )
                .expect("recovered morphology phonemes");
                let expected = compact_recovered_morphology_json_string_with_serde_for_test(
                    &recovered, source, options, unlimited, unlimited,
                )
                .expect("recovered main phoneme oracle");
                assert_eq!(actual, expected, "{mark_stress:?} {mark_glides:?}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_json_handles_empty_interrupted_and_invalid_inputs() {
        let options = JsonRenderOptions::default();
        let unlimited = ByteLimit::new(usize::MAX).unwrap();
        let empty = jbotci_morphology::segment_words_with_modifiers_recovered("");
        assert!(empty.errors.is_empty());
        assert_eq!(
            compact_recovered_morphology_json_string_with_limits(
                &empty, "", options, unlimited, unlimited,
            )
            .expect("empty morphology JSON"),
            "[]"
        );

        let interrupted = new!(RecoveredMorphologySegmentation {
            words: Vec::new(),
            errors: vec![MorphologyError::Interrupted],
            error_regions: vec![SourceSpan::new(None, 0, 0, 0, 0).expect("empty span")],
            warnings: Vec::new(),
            lexical_attempts: Vec::new(),
        });
        assert!(matches!(
            compact_recovered_morphology_json_string_with_limits(
                &interrupted,
                "",
                options,
                unlimited,
                unlimited,
            ),
            Err(OutputError::Interrupted)
        ));

        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered("zoi gy");
        let data = recovered.into_data();
        let recovered =
            RecoveredMorphologySegmentation::from_data(data!(RecoveredMorphologySegmentation {
                errors: vec![MorphologyError::UnterminatedZoiQuote {
                    char_offset: 100,
                    delimiter: "gy".to_owned(),
                    context: None,
                }],
                error_regions: vec![
                    SourceSpan::new(None, 100, 101, 100, 101).expect("ordered invalid span")
                ],
                ..data
            }));
        assert!(matches!(
            compact_recovered_morphology_json_string_with_limits(
                &recovered,
                "zoi gy",
                options,
                unlimited,
                unlimited,
            ),
            Err(OutputError::Json(message)) if message == "recovery span is outside the source"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replacement_quote_keeps_its_marker_in_strict_and_recovered_syntax() {
        let strict_source = "le'ai bu klama";
        let strict = parse_generated_syntax(strict_source);
        let options = TreeRenderOptions {
            show_spans: true,
            ..TreeRenderOptions::default()
        };
        let strict_tree =
            crate::pretty_generated_model_tree_with_options(&strict, strict_source, options)
                .expect("strict tree");

        let damaged_source = "le'ai bu klama toi";
        let recovered = parse_recovered_syntax(damaged_source);
        assert_eq!(recovered.errors.len(), 1);
        let recovered_tree =
            pretty_recovered_syntax_tree_with_options(&recovered, damaged_source, options)
                .expect("recovered tree");
        let replacement = concat!(
            "ReplacementQuote @[0‥5) {\n",
            "        lehai: Cmavo @[0‥5) \"le'aĭ\",\n",
            "      },",
        );
        assert!(strict_tree.contains(replacement), "{strict_tree}");
        assert!(recovered_tree.contains(replacement), "{recovered_tree}");

        let json = recovered_syntax_json(&recovered);
        let quote = serde_json::json!({
            "ReplacementQuote": {"lehai": {"Cmavo": {"phonemes": "le'aĭ", "span": [0, 5]}}},
        });
        let quote_str = quote.to_string();
        assert!(json.to_string().contains(&quote_str), "{json}");

        let strict_json = crate::compact_generated_model_json_value(&strict).expect("strict JSON");
        assert!(
            strict_json.to_string().contains(&quote_str),
            "{strict_json}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_valid_empty_text_has_empty_bracket_renderings() {
        let source = "le broda sa le si";
        let recovered = parse_recovered_syntax(source);
        assert!(recovered.errors.is_empty());
        assert_eq!(
            pretty_recovered_syntax_brackets_with_options(
                &recovered,
                source,
                BracketRenderOptions::default(),
            )
            .expect("recovered syntax brackets"),
            ""
        );
        assert_eq!(
            pretty_recovered_syntax_bracket_source_fragments_with_options(
                &recovered,
                source,
                BracketRenderOptions::default(),
            )
            .expect("recovered syntax bracket source fragments"),
            Vec::new()
        );
    }

    // The streamed recovery projection and the tree projection both name every
    // morphology error variant; a dialect expansion failure must render with the
    // same code and message on both paths.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_json_renders_dialect_expansion_failures() {
        let formula = format!("({})", "(mi -> mi mi) ".repeat(12).trim_end());
        let options = jbotci_morphology::MorphologyOptions::default()
            .try_with_dialect_definition(
                &jbotci_dialect::parse_dialect_definition(&formula).expect("formula parses"),
            )
            .expect("formula compiles");
        let source = "mi do mi";
        let recovered =
            jbotci_morphology::segment_words_with_modifiers_recovered_with_options_and_source_id(
                source, &options, None,
            );
        assert_eq!(recovered.errors.len(), 2);
        assert!(
            recovered
                .errors
                .iter()
                .all(|error| matches!(error, MorphologyError::DialectExpansion(_))),
            "{:?}",
            recovered.errors
        );
        let json: Value = serde_json::from_str(
            &compact_recovered_morphology_json_string_with_options(
                &recovered,
                source,
                JsonRenderOptions::default(),
            )
            .expect("morphology JSON"),
        )
        .expect("valid morphology JSON");
        let items = json.as_array().expect("morphology sequence");
        assert_eq!(items.len(), 3);
        for (item, error_index, span) in [(&items[0], 0, [0, 2]), (&items[2], 1, [6, 8])] {
            assert_eq!(item["Error"]["span"], serde_json::json!(span));
            assert_eq!(item["Error"]["error_index"], error_index);
            assert_eq!(
                item["Error"]["diagnostic_code"],
                "morphology.dialect-expansion-limit"
            );
            assert_eq!(
                item["Error"]["expected"],
                serde_json::json!([recovered.errors[error_index].to_string()])
            );
        }
        assert_eq!(items[1]["PlainWord"]["Cmavo"]["phonemes"], "do");
    }

    #[requires(true)]
    #[ensures(ret.as_object().is_some())]
    fn recovered_syntax_json(recovered: &RecoveredSyntaxParse) -> Value {
        serde_json::from_str(
            &compact_recovered_syntax_json_string_with_options(
                recovered,
                JsonRenderOptions::default(),
            )
            .expect("recovered syntax JSON"),
        )
        .expect("valid recovered syntax JSON")
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_error_objects<'value>(
        value: &'value Value,
        errors: &mut Vec<&'value Map<String, Value>>,
    ) {
        match value {
            Value::Object(object) => {
                if let Some(Value::Object(error)) = object.get("Error") {
                    errors.push(error);
                    return;
                }
                for child in object.values() {
                    collect_error_objects(child, errors);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect_error_objects(item, errors);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn count_error_source_fragments(fragments: &[crate::BracketSourceFragment]) -> usize {
        fragments
            .iter()
            .map(|fragment| match fragment {
                crate::BracketSourceFragment::Text { role, .. } => {
                    usize::from(*role == crate::BracketSourceFragmentRole::Error)
                }
                crate::BracketSourceFragment::Span { children, .. } => {
                    count_error_source_fragments(children)
                }
            })
            .sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn count_construct_source_fragments(
        fragments: &[crate::BracketSourceFragment],
        expected: crate::BracketSourceConstruct,
    ) -> usize {
        fragments
            .iter()
            .map(|fragment| match fragment {
                crate::BracketSourceFragment::Text { .. } => 0,
                crate::BracketSourceFragment::Span {
                    constructs,
                    children,
                    ..
                } => {
                    usize::from(constructs.contains(&expected))
                        + count_construct_source_fragments(children, expected)
                }
            })
            .sum()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bracket_source_fragments_retain_filterable_grammar_constructs() {
        for source in ["mi viska le mlatu", "mi ku i do viska le mlatu"] {
            let recovered = parse_recovered_syntax(source);
            let (bracket_fragments, plain_fragments) =
                pretty_recovered_syntax_source_fragment_pair_with_options(
                    &recovered,
                    source,
                    BracketRenderOptions::default(),
                )
                .expect("source fragment pair");

            for (kind, fragments) in [("bracket", &bracket_fragments), ("plain", &plain_fragments)]
            {
                assert!(
                    count_construct_source_fragments(
                        fragments,
                        crate::BracketSourceConstruct::Sumti,
                    ) > 0,
                    "sumti boundaries must survive flattening for {kind} fragments of {source:?}",
                );
                assert!(
                    count_construct_source_fragments(
                        fragments,
                        crate::BracketSourceConstruct::BridiTail,
                    ) > 0,
                    "bridi-tail boundaries must survive flattening for {kind} fragments of {source:?}",
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(!ret.0.is_empty() && ret.1.0 <= ret.1.1)]
    fn syntax_error_code_and_span(error: &SyntaxError) -> (&'static str, (usize, usize)) {
        match error {
            SyntaxError::InvalidPreparedTokenOrder(error) => (
                "syntax.invalid-prepared-token-order",
                (error.byte_start, error.byte_start),
            ),
            SyntaxError::NotImplemented => ("syntax.not-implemented", (0, 0)),
            SyntaxError::Interrupted => ("syntax.interrupted", (0, 0)),
            SyntaxError::Parse {
                kind,
                byte_start,
                byte_end,
                ..
            } => (kind.code(), (*byte_start, *byte_end)),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_mi_ku_i_do_preserves_both_statements_and_the_error_position() {
        let source = "mi ku i do";
        let recovered = parse_recovered_syntax(source);

        let brackets = pretty_recovered_syntax_brackets_with_options(
            &recovered,
            source,
            BracketRenderOptions::default(),
        )
        .expect("brackets");
        assert_eq!(brackets, "(mi [‼ku‼ {.i do}])");

        let leaves = crate::budget::OutputBudget::unlimited();
        let mut bracket_builder = RecoveredBracketBuilder::new(
            source,
            &recovered.errors,
            BracketRenderOptions::default(),
            &leaves,
            &jbotci_interrupt::CancellationToken::never(),
        );
        let _ = jbotci_syntax::generated_model::recovered::TreeNode::try_visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut bracket_builder,
        );
        let bracket_tree = bracket_builder.finish().expect("bracket tree");
        let mut error_leaves = Vec::new();
        collect_error_sexprs(&bracket_tree, &mut error_leaves);
        assert_eq!(error_leaves.len(), 1);
        let (text, range) = error_leaves[0];
        assert_eq!(text, "ku");
        assert_eq!(
            range.map(|range| (range.byte_start, range.byte_end)),
            Some((3, 5))
        );

        let tree = pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions {
                show_refs: false,
                show_spans: true,
                ..TreeRenderOptions::default()
            },
        )
        .expect("tree");
        let mi = tree.find("Cmavo @[0‥2) \"mi\"").expect("initial mi");
        let error = tree.find("Error @[3‥5) \"ku\"").expect("ku error");
        let following = tree
            .find("ParagraphStatement @[6‥10)")
            .expect("following statement");
        let do_word = tree.find("Cmavo @[8‥10) \"do\"").expect("following do");
        assert!(tree.starts_with("ParagraphStatementSequence"));
        assert!(
            mi < error && error < following && following < do_word,
            "{tree}"
        );

        let json = recovered_syntax_json(&recovered);
        let seq = &json["paragraphs"]["TextParagraphWithAdditionalNiho"]["first"];
        assert_eq!(
            seq["initial"]["FragmentStatement"]["TermsFragment"]["terms"][0]["SumtiTerm"]["base_sumti"]
                ["leading_sumti"]["leading_sumti"]["leading_sumti"]["SimpleSumti"]["base_sumti"]["SumtiBase"]
                ["ProSumti"]["Plain"]["PlainWord"]["Cmavo"]["phonemes"],
            "mi"
        );
        let following = &seq["following"];
        assert_eq!(following["prefix"][0]["Error"]["kind"], "skipped-tokens");
        assert_eq!(following["prefix"][0]["Error"]["error_index"], 0);
        assert_eq!(
            following["prefix"][0]["Error"]["tokens"][0]["Plain"]["PlainWord"]["Cmavo"]["span"],
            serde_json::json!([3, 5])
        );
        assert_eq!(
            following["prefix"][0]["Error"]["tokens"][0]["Plain"]["PlainWord"]["Cmavo"]["phonemes"],
            "ku"
        );
        assert_eq!(
            following["value"][0]["i"]["Plain"]["PlainWord"]["Cmavo"]["phonemes"],
            "i"
        );
        assert_eq!(
            following["value"][0]["statement"]["FragmentStatement"]["TermsFragment"]["terms"][0]["SumtiTerm"]
                ["base_sumti"]["leading_sumti"]["leading_sumti"]["leading_sumti"]["SimpleSumti"]["base_sumti"]
                ["SumtiBase"]["ProSumti"]["Plain"]["PlainWord"]["Cmavo"]["phonemes"],
            "do"
        );

        let raw = pretty_recovered_syntax_raw(&recovered, Some(Indentation::compact()));
        assert!(raw.starts_with("TextSyntax {"), "{raw}");
        assert!(
            raw.contains("Prefixed(PrefixedField { prefix: [RecoveryError { item: SkippedTokens { error_index: 0"),
            "{raw}"
        );
        assert!(raw.contains("byte_start: 3, byte_end: 5"));
        assert!(raw.contains("FollowingParagraphStatementSyntax"));
        assert!(raw.contains("text: \"mi\""));
        assert!(raw.contains("text: \"do\""));
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_error_sexprs<'expr>(
        expr: &'expr sexpr::SExpr,
        errors: &mut Vec<(&'expr str, Option<BracketSourceRange>)>,
    ) {
        match expr {
            sexpr::SExpr::Leaf {
                text,
                range,
                role: sexpr::LeafRole::Error,
            } => errors.push((text, *range)),
            sexpr::SExpr::Leaf { .. } => {}
            sexpr::SExpr::Node { children, .. } => {
                for child in children {
                    collect_error_sexprs(child, errors);
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_description_renders_the_missing_tail_between_expansion_siblings() {
        let replacement = jbotci_dialect::parse_dialect_definition("((ko'oi -> lo ku))")
            .expect("valid replacement formula");
        let mut description_expectations = Vec::new();
        for (source, dialect, brackets, span) in [
            (
                "mi viska ko'oi",
                replacement.clone(),
                "(mi [viska {lo ‼‼ ku}])",
                9..14,
            ),
            (
                "mi viska lo ku",
                jbotci_dialect::DialectDefinition::baseline(),
                "(mi [viska {lo ‼‼ ku}])",
                12..14,
            ),
            (
                "mi viska ba'e ko'oi",
                replacement,
                "(mi [viska {(ba'e lo) ‼‼ ku}])",
                14..19,
            ),
        ] {
            let cancellation = jbotci_interrupt::CancellationToken::trip_after_checks(1_000_000);
            let morphology = jbotci_morphology::MorphologyOptions::default()
                .with_dialect_definition(&dialect)
                .with_cancellation(&cancellation);
            let words = jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &morphology,
                None,
            )
            .expect("valid morphology");
            let options = ParseOptions::default()
                .with_dialect_definition(&dialect)
                .with_cancellation(&cancellation);
            let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                &words, source, &options,
            )
            .expect("recovered description");
            let render_options = BracketRenderOptions {
                phonemes: crate::PhonemeRenderOptions {
                    mark_stress: crate::StressMark::None,
                    mark_glides: crate::GlideMark::None,
                },
                ..BracketRenderOptions::default()
            };

            assert_eq!(
                pretty_recovered_syntax_brackets_with_options(&recovered, source, render_options)
                    .unwrap(),
                brackets,
            );
            let [error] = recovered.errors.as_slice() else {
                panic!("expected one description diagnostic for {source}");
            };
            let SyntaxError::Parse {
                expected,
                expectations,
                ..
            } = error
            else {
                panic!("expected a syntax error for {source}");
            };
            assert!(
                expectations
                    .iter()
                    .flat_map(|item| &item.tokens)
                    .all(|token| {
                        !matches!(
                            token.as_data(),
                            data!(jbotci_syntax::SyntaxExpectedToken::EndOfInput)
                        )
                    })
            );
            description_expectations.push((expected.clone(), expectations.clone()));

            let diagnostic = error.to_diagnostic(None, source);
            assert_eq!(diagnostic.code, "syntax.unexpected-cmavo");
            let primary = &diagnostic
                .labels
                .iter()
                .find(|label| label.primary)
                .expect("primary description diagnostic")
                .span;
            assert_eq!(primary.byte_start..primary.byte_end, span);

            let json = recovered_syntax_json(&recovered);
            let mut errors = Vec::new();
            collect_error_objects(&json, &mut errors);
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0]["kind"], "missing-required-field");
            assert_eq!(
                errors[0]["span"],
                serde_json::json!([span.start, span.start])
            );
            assert!(
                errors[0]["expected"]
                    .as_str()
                    .is_some_and(|expected| !expected.is_empty())
            );
            assert_eq!(errors[0]["error_index"], 0);
        }
        assert!(
            description_expectations
                .windows(2)
                .all(|pair| pair[0] == pair[1])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_eof_error_keeps_prefix_and_zero_width_markers() {
        let source = "mi viska lo";
        let recovered = parse_recovered_syntax(source);
        assert!(matches!(
            recovered.errors.as_slice(),
            [SyntaxError::Parse {
                kind: SyntaxErrorKind::IncompleteSumti,
                byte_start: 11,
                byte_end: 11,
                ..
            }]
        ));

        let brackets = pretty_recovered_syntax_brackets_with_options(
            &recovered,
            source,
            BracketRenderOptions::default(),
        )
        .expect("brackets");
        assert_eq!(brackets, "(mi [víska {lo ‼‼}])");

        let source_fragments = pretty_recovered_syntax_bracket_source_fragments_with_options(
            &recovered,
            source,
            BracketRenderOptions::default(),
        )
        .expect("bracket source fragments");
        assert_eq!(count_error_source_fragments(&source_fragments), 1);

        let tree = pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions {
                show_refs: false,
                show_spans: true,
                ..TreeRenderOptions::default()
            },
        )
        .expect("tree");
        assert!(tree.starts_with("BridiWithLeadingTerms @[0‥11)"), "{tree}");
        let mi = tree.find("Cmavo @[0‥2) \"mi\"").expect("mi prefix");
        let viska = tree.find("Gismu @[3‥8) \"víska\"").expect("viska prefix");
        let lo = tree.find("Cmavo @[9‥11) \"lo\"").expect("lo prefix");
        let marker = tree.find("Error @[11‥11) \"\"").expect("missing marker");
        assert!(mi < viska && viska < lo && lo < marker, "{tree}");
        assert_eq!(tree.matches("Error @[11‥11) \"\"").count(), 1, "{tree}");

        let json = recovered_syntax_json(&recovered);
        let bridi = &json["paragraphs"]["TextParagraphWithAdditionalNiho"]["first"]["initial"]["StatementOrFragmentStatement"]
            ["StatementBase"]["BridiStatement"]["BridiWithLeadingTerms"];
        assert_eq!(
            bridi["leading_terms"][0]["SumtiTerm"]["base_sumti"]["leading_sumti"]["leading_sumti"]
                ["leading_sumti"]["SimpleSumti"]["base_sumti"]["SumtiBase"]["ProSumti"]["Plain"]["PlainWord"]
                ["Cmavo"]["phonemes"],
            "mi"
        );
        assert_eq!(
            bridi["bridi_tail"]["BridiTailWithPossibleTailTerms"]["first"]["first"]["first"]["SelbriSimpleBridiTail"]
                ["selbri"]["UntaggedSelbri"]["CoSelbri"]["leading_selbri"]["first_selbri"]["leading_selbri"]
                ["leading_selbri"]["PlainBoTanruUnit"]["leading_unit"]["base"]["base"]["base"]["WordTanruUnit"]
                ["Plain"]["PlainWord"]["Gismu"]["phonemes"],
            "víska"
        );
        let mut errors = Vec::new();
        collect_error_objects(&json, &mut errors);
        assert_eq!(errors.len(), 1);
        assert!(
            errors
                .iter()
                .all(|error| error["kind"] == "missing-required-field")
        );
        assert!(
            errors
                .iter()
                .all(|error| error["span"] == serde_json::json!([11, 11]))
        );
        assert!(errors.iter().all(|error| error["error_index"] == 0));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_empty_quote_body_precedes_terminator_and_error() {
        let source = "to toi toi";
        let recovered = parse_recovered_syntax(source);
        assert_eq!(recovered.errors.len(), 1);

        let tree = pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions {
                show_spans: true,
                ..TreeRenderOptions::default()
            },
        )
        .expect("tree");
        let text = tree.find("text: Text {}").expect("empty quote body");
        let toi = tree.find("Cmavo @[3‥6)").expect("terminator");
        let error = tree.find("Error @[7‥10)").expect("extra toi");
        assert!(text < toi && toi < error, "{tree}");

        let json = compact_recovered_syntax_json_string_with_options(
            &recovered,
            JsonRenderOptions::default(),
        )
        .expect("JSON");
        let text = json.find("\"text\":").expect("empty quote body");
        let toi = json.find("\"toi\":").expect("terminator");
        let error = json.find("\"Error\":").expect("extra toi");
        assert!(text < toi && toi < error, "{json}");

        let json: Value = serde_json::from_str(&json).expect("JSON value");
        let quote = &json["leading_free_modifiers"][0]["ParentheticalText"];
        assert_eq!(quote["text"], serde_json::json!({}));
        assert_eq!(
            quote["toi"]["Plain"]["PlainWord"]["Cmavo"]["span"],
            serde_json::json!([3, 6])
        );
        assert_eq!(
            quote["trailing"][0]["Error"]["tokens"][0]["Plain"]["PlainWord"]["Cmavo"]["span"],
            serde_json::json!([7, 10])
        );
    }

    #[requires(!source.is_empty() && !expected.is_empty())]
    #[ensures(true)]
    fn assert_elided_recovered_order(source: &str, expected: &[&str], json_keys: &[&str]) {
        let recovered = parse_recovered_syntax(source);
        assert!(!recovered.errors.is_empty(), "{source}");
        let tree = pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions {
                show_elided: true,
                show_spans: true,
                ..TreeRenderOptions::default()
            },
        )
        .expect("tree");
        let mut remaining = tree.as_str();
        for fragment in expected {
            remaining = remaining
                .split_once(fragment)
                .unwrap_or_else(|| panic!("missing ordered fragment {fragment:?} in {tree}"))
                .1;
        }

        let json = compact_recovered_syntax_json_string_with_options(
            &recovered,
            JsonRenderOptions {
                show_elided: true,
                ..JsonRenderOptions::default()
            },
        )
        .expect("JSON");
        let mut remaining = json.as_str();
        for key in json_keys {
            remaining = remaining
                .split_once(key)
                .unwrap_or_else(|| panic!("missing ordered JSON fragment {key:?} in {json}"))
                .1;
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_boi_keeps_its_place_before_free_modifiers() {
        assert_elided_recovered_order(
            "li pa sei broda se'u boi lo'o",
            &[
                "PaRunQuantifier @[3‥20)",
                "number: NumberWords",
                "boi: Cmavo @[5‥5)",
                "free_modifiers:",
                "Error @[21‥24)",
            ],
            &[
                r#""NumberMekso""#,
                r#""number":"#,
                r#""free_modifiers":"#,
                r#""loho": {"#,
                r#""Error""#,
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_lihu_follows_the_missing_quote_body() {
        assert_elided_recovered_order(
            "lu toi li'u toi",
            &[
                "lu: Cmavo @[0‥2)",
                "text: [",
                "Error @[3‥15)",
                "Error @[3‥3)",
                "lihu: Cmavo @[15‥15)",
            ],
            &[
                r#""TextQuote""#,
                r#""lu":"#,
                r#""text": {"#,
                r#""prefix": ["#,
                r#""Error""#,
                r#""value": {"#,
                r#""Error""#,
                r#""lihu":"#,
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_kuhe_follows_the_missing_operands() {
        assert_elided_recovered_order(
            "lu do toi li.u toi",
            &["operands: [", "Error @[15‥15)", "kuhe: Cmavo @[18‥18)"],
            &[r#""ForethoughtCallMekso""#, r#""operands":"#, r#""kuhe":"#],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_beho_follows_the_missing_link() {
        assert_elided_recovered_order(
            "to be a stickler",
            &["first_link: Error @[6‥6)", "beho: Cmavo @[6‥6)"],
            &[
                r#""LinkedSumtiFragment""#,
                r#""first_link":"#,
                r#""Error""#,
                r#""toi":"#,
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_ku_follows_the_value_and_its_trailing_error() {
        assert_elided_recovered_order(
            "reverse it",
            &[
                "Gismu @[2‥7)",
                "ku: [",
                "Error @[8‥10)",
                "Cmavo @[10‥10) \"ku\"",
            ],
            &[
                r#""DescriptorWithoutGadriSumti""#,
                r#""ku": {"#,
                r#""prefix": ["#,
                r#""Error""#,
                r#""value": {"#,
                r#""Cmavo""#,
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_quotes_advance_elision_after_the_outer_body_error() {
        assert_elided_recovered_order(
            "lu lu mi klama li'u toi",
            &[
                "TextQuote @[0‥23)",
                "TextQuote @[3‥19)",
                "lihu: Cmavo @[15‥19)",
                "bridi_tail: Error @[20‥23)",
                "lihu: Cmavo @[23‥23)",
            ],
            &[
                r#""TextQuote""#,
                r#""TextQuote""#,
                r#""lihu":"#,
                r#""bridi_tail":"#,
                r#""Error""#,
                r#""lihu":"#,
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn earlier_recovery_item_does_not_move_a_nested_elided_word_past_its_quote() {
        assert_elided_recovered_order(
            "mi klama .e to broda toi nai .i do cadzu",
            &[
                "ExpSentenceTrailer",
                "ParentheticalText @[12‥24)",
                "vau: Cmavo @[20‥20)",
                "toi: Cmavo @[21‥24)",
                "tag_bo: Error @[25‥28)",
            ],
            &[
                r#""ExpTrailedBridi""#,
                r#""ParentheticalText""#,
                r#""vau":"#,
                r#""toi":"#,
                r#""tag_bo": {"#,
                r#""Error""#,
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_two_errors_link_json_to_diagnostics_in_source_order() {
        let source = "mi ku i do ku i mi klama";
        let recovered = parse_recovered_syntax(source);
        assert_eq!(recovered.errors.len(), 2);

        let brackets = pretty_recovered_syntax_brackets_with_options(
            &recovered,
            source,
            BracketRenderOptions::default(),
        )
        .expect("brackets");
        assert_eq!(brackets, "(mi [‼ku‼ {(.i do) ‼ku‼ (.i [mi kláma])}])");

        let tree = pretty_recovered_syntax_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions {
                show_refs: false,
                show_spans: true,
                ..TreeRenderOptions::default()
            },
        )
        .expect("tree");
        let first = tree.find("Error @[3‥5) \"ku\"").expect("first error");
        let do_word = tree.find("Cmavo @[8‥10) \"do\"").expect("middle statement");
        let second = tree.find("Error @[11‥13) \"ku\"").expect("second error");
        let klama = tree
            .find("Gismu @[19‥24) \"kláma\"")
            .expect("final statement");
        assert!(
            first < do_word && do_word < second && second < klama,
            "{tree}"
        );

        let json = recovered_syntax_json(&recovered);
        let mut errors = Vec::new();
        collect_error_objects(&json, &mut errors);
        assert_eq!(errors.len(), 2);
        for (source_order, error) in errors.iter().enumerate() {
            let error_index = error["error_index"].as_u64().expect("error index") as usize;
            assert_eq!(error_index, source_order);
            assert_eq!(error["kind"], "skipped-tokens");
            let (code, (start, end)) = syntax_error_code_and_span(&recovered.errors[error_index]);
            assert_eq!(code, "syntax.unexpected-cmavo");
            let token_cmavo = &error["tokens"][0]["Plain"]["PlainWord"]["Cmavo"];
            assert_eq!(token_cmavo["span"], serde_json::json!([start, end]));
            assert_eq!(token_cmavo["phonemes"], "ku");
        }
        let following =
            &json["paragraphs"]["TextParagraphWithAdditionalNiho"]["first"]["following"]["value"];
        assert_eq!(following[1]["Error"]["error_index"], 1);
        assert_eq!(
            following[2]["statement"]["StatementOrFragmentStatement"]["StatementBase"]["BridiStatement"]
                ["BridiWithLeadingTerms"]["bridi_tail"]["BridiTailWithPossibleTailTerms"]["first"]
                ["first"]["first"]["SelbriSimpleBridiTail"]["selbri"]["UntaggedSelbri"]["CoSelbri"]
                ["leading_selbri"]["first_selbri"]["leading_selbri"]["leading_selbri"]["PlainBoTanruUnit"]
                ["leading_unit"]["base"]["base"]["base"]["WordTanruUnit"]["Plain"]["PlainWord"]["Gismu"]
                ["phonemes"],
            "kláma"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_generated_syntax(source: &str) -> Box<jbotci_syntax::generated_model::TextSyntax> {
        let words = jbotci_morphology::segment_words_with_modifiers(source)
            .expect("generated syntax probes use valid morphology");
        jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("an uninterrupted generated parse returns a tree")
    }

    #[requires(true)]
    #[ensures(true)]
    fn plain_with_options(source: &str, options: BracketRenderOptions) -> String {
        crate::pretty_generated_model_text_with_limit(
            &parse_generated_syntax(source),
            source,
            sexpr::TextLayout::Plain,
            options,
            crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("plain output")
    }

    #[requires(true)]
    #[ensures(true)]
    fn fragment_contains_role(
        fragment: &crate::BracketSourceFragment,
        role: crate::BracketSourceFragmentRole,
    ) -> bool {
        match fragment {
            crate::BracketSourceFragment::Text { role: actual, .. } => *actual == role,
            crate::BracketSourceFragment::Span { children, .. } => children
                .iter()
                .any(|child| fragment_contains_role(child, role)),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn fragment_text(fragment: &crate::BracketSourceFragment) -> String {
        match fragment {
            crate::BracketSourceFragment::Text { text, .. } => text.clone(),
            crate::BracketSourceFragment::Span { children, .. } => children
                .iter()
                .map(fragment_text)
                .collect::<Vec<_>>()
                .join(""),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_uses_the_same_normalized_words_and_elided_terminators_as_brackets() {
        let options = BracketRenderOptions {
            show_elided: true,
            ..BracketRenderOptions::default()
        };
        let source = "mi klama lo zarci";
        let tree = parse_generated_syntax(source);
        let brackets = crate::pretty_generated_model_brackets_with_limit(
            &tree,
            source,
            options,
            crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("brackets");
        assert_eq!(brackets, "(mi [kláma {lo zárci ku} vaŭ])");
        assert_eq!(
            plain_with_options(source, options),
            "mi kláma lo zárci ku vaŭ"
        );
        assert_eq!(
            plain_with_options("mi klama lo nu do klama", options),
            "mi kláma lo nu do kláma vaŭ keĭ ku vaŭ"
        );

        let (_, fragments) =
            crate::pretty_generated_model_source_fragment_pair_with_options(&tree, source, options)
                .expect("source fragment pair");
        assert_eq!(
            fragments
                .iter()
                .map(fragment_text)
                .collect::<Vec<_>>()
                .join(""),
            "mi kláma lo zárci ku vaŭ"
        );
        assert!(fragments.iter().any(|fragment| matches!(
            fragment,
            crate::BracketSourceFragment::Span { range: Some(_), .. }
        )));
        assert!(fragments.iter().any(|fragment| {
            fragment_contains_role(fragment, crate::BracketSourceFragmentRole::Elided)
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_honors_stress_glide_orthography_quotes_and_paragraphs() {
        assert_eq!(
            plain_with_options(
                "mi klama lo zarci",
                BracketRenderOptions {
                    phonemes: jbotci_morphology::PhonemeRenderOptions {
                        mark_stress: crate::StressMark::None,
                        mark_glides: crate::GlideMark::None,
                    },
                    ..BracketRenderOptions::default()
                }
            ),
            "mi klama lo zarci"
        );
        assert_eq!(
            plain_with_options("coi", BracketRenderOptions::default()),
            "coĭ"
        );
        assert_eq!(
            plain_with_options(
                "coi",
                BracketRenderOptions {
                    phonemes: jbotci_morphology::PhonemeRenderOptions {
                        mark_glides: crate::GlideMark::None,
                        ..jbotci_morphology::PhonemeRenderOptions::default()
                    },
                    ..BracketRenderOptions::default()
                }
            ),
            "coi"
        );
        assert_eq!(
            plain_with_options(
                "coi",
                BracketRenderOptions {
                    orthography: crate::LojbanOrthography::Zbalermorna,
                    ..BracketRenderOptions::default()
                }
            ),
            "\u{ed86}\u{eda8}"
        );
        assert_eq!(
            plain_with_options("zo. mi klama", BracketRenderOptions::default()),
            "zo mi kláma"
        );
        assert_eq!(
            plain_with_options(
                "mi klama lo zarci .i do djica lo nu pinxe lo djacu",
                BracketRenderOptions::default()
            ),
            "mi kláma lo zárci .i do djíca lo nu pínxe lo djácu"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_color_resets_every_styled_leaf_and_every_line() {
        let color = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let elided = BracketRenderOptions {
            show_elided: true,
            ..color
        };
        for (source, options) in [
            ("coi", color),
            ("mi klama lo zarci", color),
            ("mi klama lo zarci", elided),
        ] {
            let rendered = plain_with_options(source, options);
            assert!(rendered.ends_with("\x1b[0m"), "{rendered:?}");
            for (index, _) in rendered.match_indices(' ') {
                assert!(rendered[..index].ends_with("\x1b[0m"), "{rendered:?}");
            }
        }
        assert_eq!(plain_with_options("coi", color), "\x1b[35mcoĭ\x1b[0m");

        let source = "mi ku .i do";
        let recovered = parse_recovered_syntax(source);
        let rendered = pretty_recovered_syntax_text_with_limit(
            &recovered,
            source,
            sexpr::TextLayout::Plain,
            color,
            crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored recovered plain");
        assert!(rendered.ends_with("\x1b[0m"), "{rendered:?}");
        for (index, _) in rendered.match_indices(' ') {
            assert!(rendered[..index].ends_with("\x1b[0m"), "{rendered:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_multiline_quotes_reset_bracket_and_plain_lines() {
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        for source in [
            "zoi gy hello\nworld gy",
            "zoi gy hello\n\nworld gy",
            "zoi gy hello\r\nworld gy",
            "la'o gy hello\nworld gy",
        ] {
            let tree = parse_generated_syntax(source);
            let bracketed = crate::pretty_generated_model_brackets_with_limit(
                &tree,
                source,
                options,
                crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("colored multiline quote brackets");
            let plain = plain_with_options(source, options);
            for rendered in [&bracketed, &plain] {
                assert!(
                    rendered
                        .lines()
                        .all(|line| line.is_empty() || line.ends_with("\x1b[0m")),
                    "{source:?}: {rendered:?}"
                );
                assert!(rendered.contains("hello\x1b[0m"), "{source:?}");
                assert!(rendered.contains("world"), "{source:?}");
            }
            if source == "zoi gy hello\n\nworld gy" {
                assert_eq!(plain.lines().nth(1), Some(""), "{plain:?}");
                assert_eq!(bracketed.lines().nth(1), Some(""), "{bracketed:?}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_multiline_error_restores_strikethrough_in_brackets_and_plain() {
        let source = "mi ku\nku .i do";
        let recovered = parse_recovered_syntax(source);
        assert!(!recovered.errors.is_empty());
        let options = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let bracketed = pretty_recovered_syntax_brackets_with_options(&recovered, source, options)
            .expect("multiline error brackets");
        let plain = pretty_recovered_syntax_text_with_limit(
            &recovered,
            source,
            sexpr::TextLayout::Plain,
            options,
            crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("multiline error plain");
        for rendered in [&bracketed, &plain] {
            assert!(
                rendered.contains("\n\x1b[91m\x1b[9mku\x1b[29m"),
                "{rendered:?}"
            );
            assert_eq!(rendered.matches('‼').count(), 2, "{rendered:?}");
            assert!(
                rendered
                    .lines()
                    .all(|line| line.is_empty() || line.ends_with("\x1b[0m")),
                "{rendered:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_quotes_keep_whitespace_and_cr_lines_unstyled() {
        let color = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let cases = [
            ("zoi gy hello\n   \nworld gy", "hello\n   \nworld"),
            ("zoi gy hello\n\r\r\nworld gy", "hello\n\r\r\nworld"),
            ("zoi gy hello\rworld gy", "hello\rworld"),
            ("la'o gy hello\n\t\nworld gy", "hello\n\t\nworld"),
        ];
        for (source, payload) in cases {
            let tree = parse_generated_syntax(source);
            let bracketed = crate::pretty_generated_model_brackets_with_limit(
                &tree,
                source,
                color,
                crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("colored quote brackets");
            let plain = plain_with_options(source, color);
            let plain_brackets = crate::pretty_generated_model_brackets_with_limit(
                &tree,
                source,
                BracketRenderOptions::default(),
                crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("plain quote brackets");
            let plain_text = plain_with_options(source, BracketRenderOptions::default());
            for rendered in [&bracketed, &plain] {
                assert_colored_break_lines(rendered);
                assert!(rendered.contains("hello"), "{source:?}: {rendered:?}");
                assert!(rendered.contains("world"), "{source:?}: {rendered:?}");
            }
            for rendered in [&plain_brackets, &plain_text] {
                assert!(rendered.contains(payload), "{source:?}: {rendered:?}");
                assert!(!rendered.contains('\u{1b}'), "{source:?}: {rendered:?}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_control_in_a_quote_is_a_visible_escape() {
        let source = "mi nelci zoi gy.a\u{1b}b\u{07}\u{7f}\u{80}.gy";
        let tree = parse_generated_syntax(source);
        let cancel = jbotci_interrupt::CancellationToken::never();
        let limit = crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit");
        for color in [false, true] {
            let options = BracketRenderOptions {
                color,
                ..BracketRenderOptions::default()
            };
            let bracketed = crate::pretty_generated_model_brackets_with_limit(
                &tree, source, options, limit, &cancel,
            )
            .expect("control quote brackets");
            let plain = crate::pretty_generated_model_text_with_limit(
                &tree,
                source,
                sexpr::TextLayout::Plain,
                options,
                limit,
                &cancel,
            )
            .expect("control quote plain");
            for rendered in [&bracketed, &plain] {
                assert!(
                    rendered.contains("a\\u{1b}b\\u{7}\u{7f}\u{80}"),
                    "{rendered:?}"
                );
                assert!(rendered.contains('\u{7f}'), "{rendered:?}");
                assert!(rendered.contains('\u{80}'), "{rendered:?}");
                if !color {
                    assert!(!rendered.contains('\u{1b}'), "{rendered:?}");
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_megabyte_quote_stops_at_32_bytes() {
        // A long run of letters makes the vowel parser recurse until the
        // stack overflows. `#` is one byte, it is not a letter, and it is
        // not a word separator, so this quote stays one megabyte of text.
        let source = format!("zoi gy.{}.gy", "#".repeat(1_000_000));
        let words =
            jbotci_morphology::segment_words_with_modifiers(&source).expect("a quote segments");
        let generated = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            &source,
            &ParseOptions::default(),
        )
        .expect("a quote parses");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            &source,
            &ParseOptions::default(),
        )
        .expect("a recovered quote parses");
        let limit = crate::budget::ByteLimit::new(32).expect("positive limit");
        let cancel = jbotci_interrupt::CancellationToken::never();
        let options = BracketRenderOptions::default();
        let tree_options = crate::TreeRenderOptions::default();
        let leaves = crate::budget::OutputBudget::new(limit);
        let projections = [
            crate::brackets::generated_model_bracket_sexpr(
                &generated, &source, options, &leaves, &cancel,
            )
            .map(|_| ()),
            crate::tree::projected_generated_syntax_tree_value_with_index(
                &generated,
                &source,
                tree_options,
                &leaves,
                None,
            )
            .map(|_| ()),
            crate::tree::morphology_tree_value(&words[0], &source, tree_options, &leaves)
                .map(|_| ()),
        ];
        for projection in projections {
            assert!(
                matches!(projection, Err(crate::OutputError::Limit { .. })),
                "{projection:?}"
            );
        }
        for color in [false, true] {
            let options = BracketRenderOptions {
                color,
                ..BracketRenderOptions::default()
            };
            let results = [
                crate::pretty_generated_model_brackets_with_limit(
                    &generated, &source, options, limit, &cancel,
                ),
                crate::pretty_generated_model_text_with_limit(
                    &generated,
                    &source,
                    sexpr::TextLayout::Plain,
                    options,
                    limit,
                    &cancel,
                ),
                pretty_recovered_syntax_brackets_with_limit(
                    &recovered, &source, options, limit, &cancel,
                ),
                pretty_recovered_syntax_text_with_limit(
                    &recovered,
                    &source,
                    sexpr::TextLayout::Plain,
                    options,
                    limit,
                    &cancel,
                ),
                crate::pretty_morphology_brackets_with_limit(
                    &words, &source, options, limit, &cancel,
                ),
            ];
            for result in results {
                assert!(
                    matches!(result, Err(crate::OutputError::Limit { .. })),
                    "{color}: {result:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_projection_limit_does_not_shorten_a_quote() {
        let source = "mi ku .i mi nelci zoi gy.abcdefghijklmnop.gy";
        let recovered = parse_recovered_syntax(source);
        let options = JsonRenderOptions::default();
        let text_limit = ByteLimit::new(8_192).expect("positive text limit");
        let projection_limit = ByteLimit::new(8_192).expect("positive projection limit");
        let json = compact_recovered_syntax_json_string_with_limits(
            &recovered,
            options,
            text_limit,
            projection_limit,
        )
        .expect("both limits hold the quote");
        let value: Value = serde_json::from_str(&json).expect("json");
        let verbatim = verbatim_fields(&value).expect("verbatim");
        assert_eq!(verbatim["text"], "abcdefghijklmnop");
        assert_eq!(verbatim["span"], serde_json::json!([25, 41]));
        let small_projection = compact_recovered_syntax_json_string_with_limits(
            &recovered,
            options,
            text_limit,
            ByteLimit::new(4).expect("positive projection limit"),
        );
        assert!(
            matches!(small_projection, Err(OutputError::Limit { .. })),
            "{small_projection:?}"
        );
        let small_text = compact_recovered_syntax_json_string_with_limits(
            &recovered,
            options,
            ByteLimit::new(8).expect("positive text limit"),
            projection_limit,
        );
        assert!(
            matches!(small_text, Err(OutputError::Limit { .. })),
            "{small_text:?}"
        );

        let trimmed = "mi ku .i mi nelci zoi gy.abcd efgh.gy";
        let trimmed_recovered = parse_recovered_syntax(trimmed);
        let trimmed_small = compact_recovered_syntax_json_string_with_limits(
            &trimmed_recovered,
            options,
            text_limit,
            ByteLimit::new(4).expect("positive projection limit"),
        );
        assert!(
            matches!(trimmed_small, Err(OutputError::Limit { .. })),
            "{trimmed_small:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_short_limit_rejects_a_long_recovery_span() {
        let mut source = String::from("mi ku");
        source.push_str(&" ".repeat(1_000_000));
        source.push_str("ku .i do");
        let recovered = parse_recovered_syntax(&source);
        assert!(!recovered.errors.is_empty());
        let limit = ByteLimit::new(32).expect("positive limit");
        let text_limit = ByteLimit::new(8_192).expect("positive text limit");
        let cancel = jbotci_interrupt::CancellationToken::never();
        let options = BracketRenderOptions::default();
        let plain = pretty_recovered_syntax_text_with_limit(
            &recovered,
            &source,
            sexpr::TextLayout::Plain,
            options,
            limit,
            &cancel,
        );
        assert!(matches!(plain, Err(OutputError::Limit { .. })), "{plain:?}");
        let brackets = pretty_recovered_syntax_brackets_with_limit(
            &recovered, &source, options, limit, &cancel,
        );
        assert!(
            matches!(brackets, Err(OutputError::Limit { .. })),
            "{brackets:?}"
        );
        let tree = pretty_recovered_syntax_tree_with_limit(
            &recovered,
            &source,
            TreeRenderOptions::default(),
            limit,
        );
        assert!(matches!(tree, Err(OutputError::Limit { .. })), "{tree:?}");
        let json = compact_recovered_syntax_json_string_with_limits(
            &recovered,
            JsonRenderOptions::default(),
            text_limit,
            limit,
        );
        assert!(matches!(json, Err(OutputError::Limit { .. })), "{json:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn verbatim_fields(value: &Value) -> Option<&Map<String, Value>> {
        match value {
            Value::Object(object) => {
                if let Some(Value::Object(verbatim)) = object.get("quoted_text") {
                    return Some(verbatim);
                }
                object.values().find_map(verbatim_fields)
            }
            Value::Array(items) => items.iter().find_map(verbatim_fields),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_oversized_spaced_quote_is_not_shortened() {
        let source = format!("mi nelci zoi gy.a{}b.gy", " ".repeat(8_192));
        assert_quote_limit(&source, ByteLimit::new(4_096).expect("positive tree limit"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cut_inside_spaces_does_not_hide_the_overflow() {
        let source = format!("mi nelci zoi gy.a{}b.gy", " ".repeat(4_096));
        assert_quote_limit(&source, ByteLimit::new(4_096).expect("positive tree limit"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_shared_leaf_budget_stops_when_later_text_no_longer_fits() {
        let source = "mi ku .i mi nelci zoi gy.abcdefghijklmnop.gy";
        let recovered = parse_recovered_syntax(source);
        assert!(!recovered.errors.is_empty());
        // The recovery text and the quote share one budget. Sixteen bytes
        // hold either charge alone and do not hold both.
        let tight = tree::recovered_generated_model_tree_value(
            &recovered,
            source,
            TreeRenderOptions::default(),
            &crate::budget::OutputBudget::new(ByteLimit::new(16).expect("positive leaf budget")),
        );
        assert!(matches!(tight, Err(OutputError::Limit { .. })), "{tight:?}");
        let tree = tree::recovered_generated_model_tree_value(
            &recovered,
            source,
            TreeRenderOptions::default(),
            &crate::budget::OutputBudget::new(ByteLimit::new(64).expect("positive leaf budget")),
        )
        .expect("recovery text and quote fit");
        let rendered = format!("{tree:?}");
        assert!(rendered.contains("abcdefghijklmnop"), "{rendered}");
        let json = compact_recovered_syntax_json_string_with_limits(
            &recovered,
            JsonRenderOptions::default(),
            ByteLimit::new(8_192).expect("positive text limit"),
            ByteLimit::new(16).expect("positive projection limit"),
        );
        assert!(matches!(json, Err(OutputError::Limit { .. })), "{json:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovered_words(source: &str) -> jbotci_morphology::RecoveredMorphologySegmentation {
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);
        assert!(!recovered.errors.is_empty(), "{source:?}");
        recovered
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_brackets_accept_tabs_that_a_json_tree_rejects() {
        let source = format!("zoi gy. {}", "\t".repeat(29));
        let recovered = recovered_words(&source);
        let limit = ByteLimit::new(64).expect("positive limit");
        let cancel = jbotci_interrupt::CancellationToken::never();
        let brackets = pretty_recovered_morphology_brackets_with_limit(
            &recovered,
            &source,
            BracketRenderOptions::default(),
            limit,
            &cancel,
        )
        .expect("terminal tabs fit in 64 bytes");
        assert!(brackets.contains('\t'), "{brackets:?}");
        assert!(brackets.len() <= 64, "{}", brackets.len());
        let tree = pretty_recovered_morphology_tree_with_limit(
            &recovered,
            &source,
            TreeRenderOptions::default(),
            limit,
            &cancel,
        );
        assert!(matches!(tree, Err(OutputError::Limit { .. })), "{tree:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_brackets_accept_quotes_that_a_json_tree_rejects() {
        let source = format!("zoi gy. {}", "\"".repeat(29));
        let recovered = recovered_words(&source);
        let limit = ByteLimit::new(64).expect("positive limit");
        let cancel = jbotci_interrupt::CancellationToken::never();
        let brackets = pretty_recovered_morphology_brackets_with_limit(
            &recovered,
            &source,
            BracketRenderOptions::default(),
            limit,
            &cancel,
        )
        .expect("terminal quotes fit in 64 bytes");
        assert!(brackets.contains('"'), "{brackets:?}");
        assert!(brackets.len() <= 64, "{}", brackets.len());
        let tree = pretty_recovered_morphology_tree_with_limit(
            &recovered,
            &source,
            TreeRenderOptions::default(),
            limit,
            &cancel,
        );
        assert!(matches!(tree, Err(OutputError::Limit { .. })), "{tree:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_brackets_reject_controls_that_a_json_tree_accepts() {
        let cancel = jbotci_interrupt::CancellationToken::never();
        let tight = ByteLimit::new(40).expect("positive tight limit");
        let wide = ByteLimit::new(256).expect("positive wide limit");
        for (source, escape) in [
            (format!("zoi gy. {}", "\u{8}".repeat(15)), "\\b"),
            (format!("zoi gy. {}", "\u{c}".repeat(15)), "\\f"),
        ] {
            let recovered = recovered_words(&source);
            let brackets = pretty_recovered_morphology_brackets_with_limit(
                &recovered,
                &source,
                BracketRenderOptions::default(),
                tight,
                &cancel,
            );
            assert!(
                matches!(brackets, Err(OutputError::Limit { .. })),
                "{source:?} {brackets:?}"
            );
            let tree = pretty_recovered_morphology_tree_with_limit(
                &recovered,
                &source,
                TreeRenderOptions::default(),
                wide,
                &cancel,
            )
            .expect("json control escape fits");
            assert!(tree.contains(escape), "{tree}");
            assert!(!tree.contains('\u{8}'), "{tree:?}");
            assert!(!tree.contains('\u{c}'), "{tree:?}");
            assert!(tree.len() <= 256, "{}", tree.len());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_terminal_text_accepts_tabs_that_a_json_tree_rejects() {
        let source = format!("mi ku{}ku", "\t".repeat(39));
        let recovered = parse_recovered_syntax(&source);
        assert!(!recovered.errors.is_empty());
        let limit = ByteLimit::new(80).expect("positive limit");
        let cancel = jbotci_interrupt::CancellationToken::never();
        let options = BracketRenderOptions::default();
        let brackets = pretty_recovered_syntax_brackets_with_limit(
            &recovered, &source, options, limit, &cancel,
        )
        .expect("syntax brackets fit");
        let plain = pretty_recovered_syntax_text_with_limit(
            &recovered,
            &source,
            sexpr::TextLayout::Plain,
            options,
            limit,
            &cancel,
        )
        .expect("syntax plain fits");
        for rendered in [&brackets, &plain] {
            assert!(rendered.contains('\t'), "{rendered:?}");
            assert!(rendered.len() <= 80, "{}", rendered.len());
        }
        let tree = pretty_recovered_syntax_tree_with_limit(
            &recovered,
            &source,
            TreeRenderOptions::default(),
            limit,
        );
        assert!(matches!(tree, Err(OutputError::Limit { .. })), "{tree:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_quote_limit(source: &str, limit: ByteLimit) {
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("quote segments");
        let generated = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("quote parses");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("recovered quote parses");
        let cancel = jbotci_interrupt::CancellationToken::never();
        let options = BracketRenderOptions::default();
        let tree_options = TreeRenderOptions::default();
        let results = [
            crate::pretty_generated_model_tree_with_limit(
                &generated,
                source,
                tree_options,
                limit,
                &cancel,
            ),
            crate::pretty_generated_model_brackets_with_limit(
                &generated, source, options, limit, &cancel,
            ),
            crate::pretty_generated_model_text_with_limit(
                &generated,
                source,
                sexpr::TextLayout::Plain,
                options,
                limit,
                &cancel,
            ),
            pretty_recovered_syntax_tree_with_limit(&recovered, source, tree_options, limit),
            pretty_recovered_syntax_brackets_with_limit(
                &recovered, source, options, limit, &cancel,
            ),
            pretty_recovered_syntax_text_with_limit(
                &recovered,
                source,
                sexpr::TextLayout::Plain,
                options,
                limit,
                &cancel,
            ),
            crate::pretty_morphology_tree_with_limit(&words, source, tree_options, limit, &cancel),
            crate::pretty_morphology_brackets_with_limit(&words, source, options, limit, &cancel),
        ];
        for result in results {
            assert!(
                matches!(result, Err(OutputError::Limit { .. })),
                "{result:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn colored_recovered_error_keeps_the_whitespace_line_unstyled() {
        let source = "mi ku\n   \nku .i do";
        let recovered = parse_recovered_syntax(source);
        assert!(!recovered.errors.is_empty());
        let color = BracketRenderOptions {
            color: true,
            ..BracketRenderOptions::default()
        };
        let bracketed = pretty_recovered_syntax_brackets_with_options(&recovered, source, color)
            .expect("colored error brackets");
        let plain = pretty_recovered_syntax_text_with_limit(
            &recovered,
            source,
            sexpr::TextLayout::Plain,
            color,
            crate::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("colored error plain");
        let plain_brackets = pretty_recovered_syntax_brackets_with_options(
            &recovered,
            source,
            BracketRenderOptions::default(),
        )
        .expect("plain error brackets");
        for rendered in [&bracketed, &plain] {
            assert_colored_break_lines(rendered);
            assert!(rendered.contains("\x1b[9m"), "{rendered:?}");
            assert!(rendered.contains('‼'), "{rendered:?}");
        }
        assert!(plain_brackets.contains("\n   \n"), "{plain_brackets:?}");
        assert!(!plain_brackets.contains('\u{1b}'), "{plain_brackets:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_colored_break_lines(rendered: &str) {
        for line in split_all_breaks(rendered) {
            let visible = strip_ansi(line);
            if visible.chars().all(char::is_whitespace) {
                assert!(!line.contains('\u{1b}'), "{line:?} in {rendered:?}");
            } else if line.contains('\u{1b}') {
                assert!(line.ends_with("\x1b[0m"), "{line:?} in {rendered:?}");
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn split_all_breaks(text: &str) -> Vec<&str> {
        let mut lines = Vec::new();
        let bytes = text.as_bytes();
        let mut start = 0;
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'\n' || bytes[index] == b'\r' {
                lines.push(&text[start..index]);
                if bytes[index] == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
                    index += 2;
                } else {
                    index += 1;
                }
                start = index;
            } else {
                index += 1;
            }
        }
        lines.push(&text[start..]);
        lines
    }

    #[requires(true)]
    #[ensures(true)]
    fn strip_ansi(text: &str) -> String {
        let mut visible = String::new();
        let mut chars = text.chars();
        while let Some(character) = chars.next() {
            if character == '\u{1b}' {
                for next in chars.by_ref() {
                    if next == 'm' {
                        break;
                    }
                }
            } else {
                visible.push(character);
            }
        }
        visible
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_marks_invalid_region_between_valid_words() {
        let source = "mi @@@ do";
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);

        let brackets = pretty_recovered_morphology_brackets_with_options(
            &recovered,
            source,
            BracketRenderOptions::default(),
        )
        .expect("morphology brackets");
        assert_eq!(brackets, "(mi ‼@@@ ‼ do)");

        let tree = pretty_recovered_morphology_tree_with_options(
            &recovered,
            source,
            TreeRenderOptions::default(),
        )
        .expect("morphology tree");
        let mi = tree.find("Cmavo \"mi\"").expect("mi");
        let error = tree.find("Error \"@@@ \"").expect("error");
        let do_word = tree.find("Cmavo \"do\"").expect("do");
        assert!(mi < error && error < do_word, "{tree}");

        let json: Value = serde_json::from_str(
            &compact_recovered_morphology_json_string_with_options(
                &recovered,
                source,
                JsonRenderOptions::default(),
            )
            .expect("morphology JSON"),
        )
        .expect("valid morphology JSON");
        let items = json.as_array().expect("morphology sequence");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["PlainWord"]["Cmavo"]["phonemes"], "mi");
        assert_eq!(items[1]["Error"]["span"], serde_json::json!([3, 7]));
        assert_eq!(items[1]["Error"]["text"], "@@@ ");
        assert_eq!(items[1]["Error"]["error_index"], 0);
        assert_eq!(items[2]["PlainWord"]["Cmavo"]["phonemes"], "do");

        let raw = pretty_recovered_morphology_raw(&recovered, source, Some(Indentation::compact()))
            .expect("raw");
        let mi = raw.find("text: \"mi\"").expect("raw mi");
        let error = raw.find("text: \"@@@ \"").expect("raw error");
        let do_word = raw.find("text: \"do\"").expect("raw do");
        assert!(mi < error && error < do_word, "{raw}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_single_error_has_no_root_brackets() {
        let source = "@@@";
        let recovered = jbotci_morphology::segment_words_with_modifiers_recovered(source);
        assert_eq!(
            pretty_recovered_morphology_brackets_with_options(
                &recovered,
                source,
                BracketRenderOptions::default(),
            )
            .unwrap(),
            "‼@@@‼"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_recovered_renderers_are_byte_identical_to_strict_renderers() {
        for source in [
            "",
            "mi",
            "mi klama",
            "lo nu mi klama",
            "to coi",
            "zoi gy hello world gy",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("morphology");
            let recovered_morphology =
                jbotci_morphology::segment_words_with_modifiers_recovered(source);
            assert!(recovered_morphology.errors.is_empty(), "{source}");

            assert_eq!(
                pretty_recovered_morphology_brackets_with_options(
                    &recovered_morphology,
                    source,
                    BracketRenderOptions::default(),
                ),
                crate::pretty_morphology_brackets_with_options(
                    &words,
                    source,
                    BracketRenderOptions::default(),
                ),
                "morphology brackets: {source}",
            );
            assert_eq!(
                pretty_recovered_morphology_tree_with_options(
                    &recovered_morphology,
                    source,
                    TreeRenderOptions::default(),
                ),
                crate::pretty_morphology_tree_with_options(
                    &words,
                    source,
                    TreeRenderOptions::default(),
                ),
                "morphology tree: {source}",
            );
            assert_eq!(
                compact_recovered_morphology_json_string_with_options(
                    &recovered_morphology,
                    source,
                    JsonRenderOptions::default(),
                ),
                crate::compact_morphology_json_string_with_options(
                    &words,
                    JsonRenderOptions::default(),
                ),
                "morphology JSON: {source}",
            );
            assert_eq!(
                pretty_recovered_morphology_raw(
                    &recovered_morphology,
                    source,
                    Some(Indentation::compact())
                )
                .expect("recovered morphology raw"),
                debug_output(&words, Some(Indentation::compact())),
                "morphology raw: {source}",
            );

            let strict = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .expect("strict syntax");
            let recovered = parse_recovered_syntax(source);
            assert!(recovered.errors.is_empty(), "{source}");

            let bracket_options = BracketRenderOptions::default();
            assert_eq!(
                pretty_recovered_syntax_brackets_with_options(&recovered, source, bracket_options,),
                crate::pretty_generated_model_brackets_with_options(
                    &strict,
                    source,
                    bracket_options,
                ),
                "syntax brackets: {source}",
            );
            let tree_options = TreeRenderOptions {
                show_refs: false,
                ..TreeRenderOptions::default()
            };
            assert_eq!(
                pretty_recovered_syntax_tree_with_options(&recovered, source, tree_options),
                crate::pretty_generated_model_tree_with_options(&strict, source, tree_options),
                "syntax tree: {source}",
            );
            assert_eq!(
                compact_recovered_syntax_json_string_with_options(
                    &recovered,
                    JsonRenderOptions::default(),
                ),
                crate::compact_generated_model_json_string_with_options(
                    &strict,
                    JsonRenderOptions::default(),
                ),
                "syntax JSON: {source}",
            );
            assert_eq!(
                pretty_recovered_syntax_raw(&recovered, Some(Indentation::compact())),
                debug_output(strict.as_ref(), Some(Indentation::compact())),
                "syntax raw: {source}",
            );
        }

        let source = "to coi";
        let recovered = parse_recovered_syntax(source);
        let color_options = BracketRenderOptions {
            color: true,
            show_elided: true,
            ..BracketRenderOptions::default()
        };
        let current =
            pretty_recovered_syntax_brackets_with_options(&recovered, source, color_options)
                .expect("color brackets");
        let legacy = current
            .replace("\x1b[3m", "\x1b[9m")
            .replace("\x1b[23m", "\x1b[29m");
        let mechanically_restyled = legacy
            .replace("\x1b[9m", "\x1b[3m")
            .replace("\x1b[29m", "\x1b[23m");
        assert_eq!(mechanically_restyled, current);
        assert!(current.contains("\x1b[3mtoĭ\x1b[23m"), "{current:?}");
        assert!(!current.contains("\x1b[9m"), "{current:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raw_recovered_morphology_charges_debug_length_not_json_length() {
        let source = format!("mi {} klama", "\u{0001}".repeat(1000));
        let recovered = recovered_words(&source);
        assert!(!recovered.errors.is_empty());
        let cancel = jbotci_interrupt::CancellationToken::never();
        let unlimited = ByteLimit::new(usize::MAX).expect("positive unlimited limit");
        let full = pretty_recovered_morphology_raw_with_limit(
            &recovered,
            &source,
            Some(Indentation::compact()),
            unlimited,
            &cancel,
        )
        .expect("unrestricted raw recovered morphology");
        let error_span = &recovered.error_regions[0];
        let error_text = &source[error_span.byte_start..error_span.byte_end];
        let old_json_charge =
            crate::json_writer::json_string_body_len_within(error_text, usize::MAX)
                .expect("json charge");
        assert!(
            full.len() < old_json_charge,
            "printed raw output ({}) must be smaller than the old JSON charge ({old_json_charge})",
            full.len()
        );
        let between = ByteLimit::new((full.len() + old_json_charge) / 2).expect("positive limit");
        assert_eq!(
            pretty_recovered_morphology_raw_with_limit(
                &recovered,
                &source,
                Some(Indentation::compact()),
                between,
                &cancel,
            )
            .expect("limit between printed size and old JSON charge must fit"),
            full
        );
        let exact = ByteLimit::new(full.len()).expect("positive exact limit");
        assert_eq!(
            pretty_recovered_morphology_raw_with_limit(
                &recovered,
                &source,
                Some(Indentation::compact()),
                exact,
                &cancel,
            )
            .expect("exact printed size must fit"),
            full
        );
        let too_small = ByteLimit::new(full.len() - 1).expect("positive smaller limit");
        assert!(matches!(
            pretty_recovered_morphology_raw_with_limit(
                &recovered,
                &source,
                Some(Indentation::compact()),
                too_small,
                &cancel,
            ),
            Err(OutputError::Limit { .. })
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_render_of_many_lone_cr_lines_is_linear() {
        let build_cr_quote = |lines: usize| {
            let mut source = String::with_capacity(32 + lines * 9);
            source.push_str("mi cusku zoi gy. ");
            for index in 0..lines {
                if index > 0 {
                    source.push('\r');
                }
                source.push_str("abcdefgh");
            }
            source.push_str(" .gy");
            source
        };
        let small_lines = 25_000usize;
        let large_lines = small_lines * 4;
        let small_source = build_cr_quote(small_lines);
        let large_source = build_cr_quote(large_lines);
        let small_tree = parse_generated_syntax(&small_source);
        let large_tree = parse_generated_syntax(&large_source);
        let options = BracketRenderOptions::default();
        let unlimited = ByteLimit::new(usize::MAX).expect("positive unlimited limit");
        let cancel = jbotci_interrupt::CancellationToken::never();

        let render = |tree, source: &str| {
            crate::pretty_generated_model_text_with_limit(
                tree,
                source,
                sexpr::TextLayout::Plain,
                options,
                unlimited,
                &cancel,
            )
            .expect("plain render of lone-CR quote")
        };

        // This count guards line-break scans in function bodies on the render path.
        // It catches a body scan that grows with the remaining text.
        // It cannot see a scan inside a contract predicate.
        // The contract-layer rule covers that case.
        // The small source is 225,020 bytes and the scan records 225,018 visits.
        // The ceiling is 4 times the source length, which is linear in the input.
        // A scan that continues after the first break records 2,812,587,519 visits.
        // The large input is rendered once, under ten times the small visit count.
        let small_char_limit = (small_source.len() as u64)
            .checked_mul(4)
            .expect("the linear ceiling overflows");
        let (small_out, small_visits) =
            crate::styled::with_line_break_char_budget(small_char_limit, || {
                render(&small_tree, &small_source)
            });
        assert_eq!(
            small_out.bytes().filter(|&byte| byte == b'\r').count(),
            small_lines - 1
        );
        assert!(
            small_visits > 0,
            "the line-break scan recorded no characters"
        );
        let (large_out, large_visits) =
            crate::styled::with_line_break_char_budget(small_visits.saturating_mul(10), || {
                render(&large_tree, &large_source)
            });
        assert_eq!(
            large_out.bytes().filter(|&byte| byte == b'\r').count(),
            large_lines - 1
        );
        assert!(
            large_visits >= small_visits.saturating_mul(2),
            "4x lines recorded {large_visits} visits after {small_visits}"
        );
    }
}

#[requires(indent.is_none_or(|indent| indent.spaces() == 0))]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_syntax_raw_with_limit(
    recovered: &RecoveredSyntaxParse,
    indent: Option<Indentation>,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    match recovered.parse_tree.as_ref().clone().try_into_valid() {
        Ok(valid) => raw_with_limit(&valid, indent, limit),
        Err(_) => raw_with_limit(recovered.parse_tree.as_ref(), indent, limit),
    }
}

#[requires(indent.is_none_or(|indent| indent.spaces() == 0))]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn pretty_recovered_morphology_raw_with_limit(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
    indent: Option<Indentation>,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<String, OutputError> {
    // Debug formatting of an already-built list has no inner checkpoint.
    // The load after it is the one a late flag must turn into an interrupt.
    cancellation
        .check_entry()
        .map_err(|_| OutputError::Interrupted)?;
    let rendered = if recovered.errors.is_empty() {
        raw_with_limit(&recovered.words, indent, limit)?
    } else {
        let items = recovered_morphology_sequence(
            recovered,
            source,
            &crate::budget::OutputBudget::new(limit),
            LeafEncoding::Debug,
        )
        .collect::<Result<Vec<_>, _>>()?;
        raw_with_limit(&items, indent, limit)?
    };
    cancellation
        .check_exit()
        .map_err(|_| OutputError::Interrupted)?;
    Ok(rendered)
}

#[requires(indent.is_none_or(|indent| indent.spaces() == 0))]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn raw_with_limit(
    value: &(impl PrettyDebug + ?Sized),
    indent: Option<Indentation>,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    use std::io::Write as _;

    let result = if indent == Some(Indentation::compact()) {
        crate::budget::bounded_format(format_args!("{value:?}\n"), limit)
    } else {
        crate::budget::bounded_format_with(limit, |output| {
            RawDebug(value).write_io(output)?;
            output.write_all(b"\n")
        })
    };
    result.map_err(|error| OutputError::from_render_io(error, limit))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn recovered_morphology_sequence_for_json_test(
    recovered: &RecoveredMorphologySegmentation,
    source: &str,
) -> Value {
    Value::Array(
        recovered_morphology_sequence(
            recovered,
            source,
            &crate::budget::OutputBudget::unlimited(),
            LeafEncoding::JsonString,
        )
        .map(|item| match item.unwrap().into_data() {
            data!(RecoveredMorphologySequenceItem::Valid { word }) => {
                json::morphology_word_like_value(word, crate::PhonemeRenderOptions::default())
            }
            data!(RecoveredMorphologySequenceItem::Error { item }) => {
                recovery_error_json_value(&item)
            }
        })
        .collect(),
    )
}
