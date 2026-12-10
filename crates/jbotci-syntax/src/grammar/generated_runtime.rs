//! Generic runtime primitives for declarative generated syntax parsers.

use bityzba::{contract_trait, invariant, new, requires};
use jbotci_diagnostics::{TraceEventKind, TraceLevel, TraceReplayOutcome};
use jbotci_dialect::{DialectFeature, DialectFeatureCondition, DialectFeatureSet};
use jbotci_morphology::{Cmavo, Selmaho};
use std::{
    any::{Any, TypeId},
    rc::Rc,
};

use super::location::{FailureSite, RuleInstance, TokenLocation};
pub(crate) use super::parser_core::SharedSyntaxOutput;
use super::{
    BoxedParser, ParserInput, RecoveryCheckpointKind, SyntaxFound, SyntaxFoundData,
    SyntaxMemoContext, SyntaxParseError,
    parser_core::{
        Checkpoint, InputRef, LabelError, MapExtra, Parser, ProbeFailure, custom,
        empty as parser_empty,
    },
    tokens::{
        ExperimentalCmavoContext, cmavo_trace_label, is_brivla_relation_word, is_cmevla_word,
        is_koha_argument, is_letter_word, is_relation_word, tanru_unit_relation_word_categories,
        token_matching, token_matching_with_experimental_context,
    },
};
use crate::{
    ExperimentalConstruct, ParseOptions, SyntaxExpectedToken, SyntaxExpectedTokenData,
    SyntaxWordCategory, Token,
    tree::{SyntaxRecoveryItem, WithFreeModifiers},
};

/// Removes the recovery wrapper introduced when an ordinary generated rule is
/// reused as a recursive parser implementation.
///
/// A valid outer slot can still contain recovery items in the node's fields;
/// those remain intact. An outer error or prefix cannot be represented by the
/// recursive node type itself, so it is returned to the containing recovery
/// owner instead of being discarded.
#[requires(!expected.is_empty())]
#[ensures(true)]
pub(crate) fn recovered_recursive_output<'tokens, T, P>(
    parser: P,
    expected: &'static str,
) -> BoxedParser<'tokens, T>
where
    T: 'tokens,
    P: Parser<'tokens, jbotci_tree::Recovered<T, SyntaxRecoveryItem>> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        let before = input.save();
        let diagnostic_snapshot = input.state().diagnostic_checkpoint();
        match input.parse(&parser) {
            Ok(jbotci_tree::Recovered::Valid(value)) => Ok(*value),
            Ok(jbotci_tree::Recovered::Error(_) | jbotci_tree::Recovered::Prefix(_)) => {
                input.rewind(before);
                input.state().restore_diagnostics(diagnostic_snapshot);
                Err(expected_found_named_at_current(input, expected.to_owned()))
            }
            Err(error) => {
                input.rewind(before);
                Err(error)
            }
        }
    })
    .boxed()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[invariant(true)]
pub(crate) struct SyntaxGrammarEnv {
    pub dialect: SyntaxGrammarDialect,
}

impl SyntaxGrammarEnv {
    #[requires(true)]
    #[ensures(ret.dialect.features == DialectFeatureSet::from_features(&options.dialect.features))]
    pub(crate) fn from_options(options: &ParseOptions) -> Self {
        Self {
            dialect: SyntaxGrammarDialect::from_options(options),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[invariant(true)]
pub(crate) struct SyntaxGrammarDialect {
    pub features: DialectFeatureSet,
}

impl SyntaxGrammarDialect {
    #[requires(true)]
    #[ensures(ret.features == DialectFeatureSet::from_features(&options.dialect.features))]
    pub(crate) fn from_options(options: &ParseOptions) -> Self {
        Self {
            features: DialectFeatureSet::from_features(&options.dialect.features),
        }
    }
}

#[invariant(!rule.is_empty())]
#[derive(Clone)]
struct RecoveryRuleParser<RF, R, P, O> {
    rule: &'static str,
    recovered_factory: RF,
    plain_parser: P,
    parser_types: std::marker::PhantomData<fn() -> (R, O)>,
}

#[requires(!rule.is_empty())]
#[ensures(true)]
pub(crate) fn recovery_rule_parser<'tokens, O, R, P, RF>(
    rule: &'static str,
    recovered_factory: RF,
    plain_parser: P,
) -> impl Parser<'tokens, O> + Clone
where
    O: Clone,
    R: Parser<'tokens, O> + Clone,
    P: Parser<'tokens, O> + Clone,
    RF: Fn() -> R + Clone,
{
    new!(RecoveryRuleParser {
        rule,
        recovered_factory,
        plain_parser,
        parser_types: std::marker::PhantomData,
    })
}

#[contract_trait]
impl<'tokens, O, R, P, RF> Parser<'tokens, O> for RecoveryRuleParser<RF, R, P, O>
where
    R: Parser<'tokens, O>,
    P: Parser<'tokens, O>,
    RF: Fn() -> R,
{
    #[inline(always)]
    fn drive_emit(&self, input: &mut InputRef<'tokens, '_>) -> Result<O, ()> {
        if recovery_rule_evaluation_enabled(input, self.rule) {
            mark_recovered_rule_path_cold();
            (self.recovered_factory)().drive_emit(input)
        } else {
            self.plain_parser.drive_emit(input)
        }
    }

    #[inline(always)]
    fn drive_check(&self, input: &mut InputRef<'tokens, '_>) -> Result<(), ()> {
        if recovery_rule_evaluation_enabled(input, self.rule) {
            mark_recovered_rule_path_cold();
            (self.recovered_factory)().drive_check(input)
        } else {
            self.plain_parser.drive_check(input)
        }
    }
}

#[requires(true)]
#[ensures(true)]
#[cold]
#[inline(never)]
fn mark_recovered_rule_path_cold() {}

#[requires(!rule.is_empty())]
#[ensures(true)]
// Keep the selector out of the generated rule monomorphizations. It returns
// before either concrete parser descends, so this does not add to the recursive
// parser stack; `RecoveryRuleParser::drive_*` stays always-inlined to preserve
// static dispatch into the selected parser body.
#[inline(never)]
fn recovery_rule_evaluation_enabled(input: &mut InputRef<'_, '_>, rule: &'static str) -> bool {
    let location = ParserInput::cursor_location(input.cursor().inner());
    let instance = RuleInstance::new(rule, location);
    if let Some(frame) = input.state().active_syntax_rules().last()
        && frame.instance == instance
    {
        return frame.recovery_enabled();
    }
    input.state().recovery_rule_parser_enabled(instance)
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct AcceptedConstructionTraceStart {
    occurrence_start: usize,
    emission_start: usize,
    entered_struct_occurrence: bool,
}

#[cfg(not(any(test, feature = "fixture-test-support")))]
type AcceptedConstructionTraceStart = ();

/// Bookkeeping a rule keeps while its body runs.
///
/// The exit helpers take it by reference, so it lives in linear memory and the rule's
/// recursion-path frame holds one pointer instead of every field as a separate Wasm local.
/// Safari's WebAssembly tiers reserve native stack for every local of every frame on the
/// recursion path, so this keeps the per-rule native frame small (#913).
#[invariant(
    *start_location == ParserInput::cursor_location(checkpoint.cursor().inner()),
    "a rule run starts at its checkpoint"
)]
struct RuleRun<'tokens, 'parse> {
    checkpoint: Checkpoint<'tokens, 'parse>,
    start_location: TokenLocation,
    memo_context: SyntaxMemoContext,
    warning_start: usize,
    accepted_trace_start: AcceptedConstructionTraceStart,
    start_byte: usize,
    track_recovery_branches: bool,
}

/// Outcome of entering a rule: a memoized replay, a memoized failure, or a body to run.
#[invariant(::Replay(_) => true)]
#[invariant(::Fail(_) => true)]
#[invariant(::Run(_) => true)]
enum RuleEntry<'tokens, 'parse> {
    Replay(Rc<dyn Any>),
    Fail(SyntaxParseError<'tokens>),
    Run(RuleRun<'tokens, 'parse>),
}

/// Mark a rule instance that returns without running (#1168): its result
/// came from a memo entry, or the rule is already in progress at this
/// location. The trace gets one replay event carrying the construct label,
/// the rule, the span of the entry's tokens, and the outcome, so a traced
/// parse still accounts for every construct it visits. A rule without a
/// construct label emits nothing, exactly as when it runs.
#[requires(!name.is_empty())]
#[requires(context.is_none_or(|construct| !construct.is_empty()))]
#[requires(start_location <= end_location)]
#[ensures(true)]
fn trace_rule_enter_replay<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    name: &'static str,
    context: Option<&'static str>,
    outcome: TraceReplayOutcome,
    start_location: TokenLocation,
    end_location: TokenLocation,
) {
    // An untraced parse must not pay for the event: no label selection, no
    // span conversion, no recorder call (#1168).
    if !input.state().trace_enabled() {
        return;
    }
    // A rule without a construct label emits no construct events when it
    // runs, so it emits no replay event either (#1168).
    let Some(label) = context else {
        return;
    };
    #[cfg(test)]
    if input.state().replay_event_suppressed(name) {
        return;
    }
    let span = input.byte_span_for_locations(start_location, end_location);
    input
        .state()
        .trace_replayed_construct(label, name, outcome, span.start, span.end);
}

/// Count one `rule_enter` early return for the exactness test (#1168). This
/// is deliberately separate from [`trace_rule_enter_replay`]: the test must
/// not share its ground truth with the emitter, so each branch records its
/// return here whether or not the emitter then produces the event.
#[cfg(test)]
#[requires(!name.is_empty())]
#[requires(context.is_none_or(|construct| !construct.is_empty()))]
#[requires(start_location <= end_location)]
#[ensures(true)]
fn record_rule_enter_branch<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    name: &'static str,
    context: Option<&'static str>,
    outcome: TraceReplayOutcome,
    start_location: TokenLocation,
    end_location: TokenLocation,
) {
    if !input.state().trace_enabled() {
        return;
    }
    // No replay event, no return record: a construct-less rule is invisible
    // to the trace on both paths (#1168).
    let Some(label) = context else {
        return;
    };
    let span = input.byte_span_for_locations(start_location, end_location);
    let (byte_start, byte_end) = (span.start, span.end);
    input
        .state()
        .record_rule_enter_return(new!(super::RuleEnterReturnRecord {
            rule: name.to_owned(),
            label: label.to_owned(),
            byte_start,
            byte_end,
            outcome,
        }));
}

/// Memo lookup and entry bookkeeping shared by every generated rule wrapper.
///
/// `output_type` is the rule's output type; a memoized value of another type is ignored
/// exactly as the previous generic downcast ignored it. Out of line and non-generic on
/// purpose: it runs before the rule recurses, so its frame is never on the recursion path,
/// and sharing one body across all rules keeps Binaryen from inlining it back.
#[requires(!name.is_empty())]
#[requires(context.is_none_or(|construct| !construct.is_empty()))]
#[ensures(true)]
#[inline(never)]
fn rule_enter<'tokens, 'parse>(
    input: &mut InputRef<'tokens, 'parse>,
    name: &'static str,
    context: Option<&'static str>,
    output_type: TypeId,
) -> RuleEntry<'tokens, 'parse> {
    let checkpoint = input.save();
    let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
    let memo_context = input.state().syntax_memo_context();
    input.state().begin_syntax_memo_rule_frame();
    if input.state().trace_enabled() {
        input.state().mark_syntax_memo_rule_trace_no_replay();
    }
    let replay_hit = input
        .state()
        .syntax_memo_success(name, start_location, memo_context.clone());
    if let Some(hit) = replay_hit {
        let value = hit.value();
        if (*value).type_id() == output_type {
            let replay = input.state().apply_syntax_memo_success(hit);
            #[cfg(test)]
            record_rule_enter_branch(
                input,
                name,
                context,
                TraceReplayOutcome::Success,
                start_location,
                replay.end_location,
            );
            trace_rule_enter_replay(
                input,
                name,
                context,
                TraceReplayOutcome::Success,
                start_location,
                replay.end_location,
            );
            advance_to_location(input, replay.end_location);
            input
                .state()
                .replay_syntax_memo_side_effects(&replay.side_effects);
            input.state().finish_syntax_memo_rule_frame();
            return RuleEntry::Replay(value);
        }
    }
    let failure = input
        .state()
        .syntax_memo_failure(name, start_location, memo_context.clone());
    if let Some(failure) = failure {
        #[cfg(test)]
        record_rule_enter_branch(
            input,
            name,
            context,
            TraceReplayOutcome::Failure,
            start_location,
            failure.exit_location,
        );
        trace_rule_enter_replay(
            input,
            name,
            context,
            TraceReplayOutcome::Failure,
            start_location,
            failure.exit_location,
        );
        input.rewind(checkpoint);
        input.state().replay_syntax_diagnostic_observations(
            failure.diagnostic_observations.as_ref(),
            &failure.caller_rules,
        );
        let caller_rules = input.state().active_syntax_rule_stack();
        input.state().finish_syntax_memo_rule_frame();
        return RuleEntry::Fail(failure.into_error_for(&caller_rules));
    }
    match input
        .state()
        .enter_syntax_memo_rule(name, start_location, memo_context.clone())
    {
        super::SyntaxMemoRuleEntry::Entered => {}
        super::SyntaxMemoRuleEntry::AlreadyInProgress => {
            #[cfg(test)]
            record_rule_enter_branch(
                input,
                name,
                context,
                TraceReplayOutcome::InProgress,
                start_location,
                start_location,
            );
            trace_rule_enter_replay(
                input,
                name,
                context,
                TraceReplayOutcome::InProgress,
                start_location,
                start_location,
            );
            input.rewind(checkpoint);
            input.state().finish_syntax_memo_rule_frame();
            return RuleEntry::Fail(expected_found_named_at_current(input, name.to_owned()));
        }
        super::SyntaxMemoRuleEntry::Stopped => {
            #[cfg(test)]
            input.state().record_rule_enter_stopped();
            // The parse is stopping, not replaying anything: no event.
            input.rewind(checkpoint);
            input.state().finish_syntax_memo_rule_frame();
            return RuleEntry::Fail(expected_found_named_at_current(input, name.to_owned()));
        }
    }
    let warning_start = input.state().warning_count();
    #[cfg(any(test, feature = "fixture-test-support"))]
    let accepted_trace_start: AcceptedConstructionTraceStart = {
        let occurrence_start = input.state().accepted_rule_occurrence_count();
        let emission_start = input.state().accepted_recovery_emission_count();
        let entered_struct_occurrence =
            super::generated::generated_model::syntax_grammar_rule_by_name(name)
                .is_some_and(|rule| rule.kind == "struct");
        if entered_struct_occurrence {
            input.state().enter_accepted_struct_rule_occurrence(name);
        }
        AcceptedConstructionTraceStart {
            occurrence_start,
            emission_start,
            entered_struct_occurrence,
        }
    };
    #[cfg(not(any(test, feature = "fixture-test-support")))]
    let accepted_trace_start: AcceptedConstructionTraceStart = ();
    // A full-token byte start (see `ParserState::byte_offset_for_location`),
    // the same kind as error and trace spans (#1174).
    let start_byte = input.state().byte_offset_for_location(start_location);
    input
        .state()
        .observe_syntax_rule(RuleInstance::new(name, start_location));
    let track_recovery_branches = input.state().recovery_branch_tracking_enabled();
    if track_recovery_branches {
        input
            .state()
            .push_syntax_rule(RuleInstance::new(name, start_location));
    }
    if let Some(construct) = context {
        if input
            .state()
            .trace_should_record(TraceLevel::Top, construct)
        {
            input
                .state()
                .trace_enter_construct(TraceLevel::Top, construct, 0, 0);
        }
        input
            .state()
            .push_syntax_context(construct, start_location, start_byte);
    }
    RuleEntry::Run(new!(RuleRun {
        checkpoint,
        start_location,
        memo_context,
        warning_start,
        accepted_trace_start,
        start_byte,
        track_recovery_branches,
    }))
}

/// Success bookkeeping shared by every generated rule wrapper; see [`rule_enter`].
#[requires(!name.is_empty())]
#[requires(context.is_none_or(|construct| !construct.is_empty()))]
#[ensures(true)]
#[inline(never)]
fn rule_exit_success<'tokens, 'parse>(
    input: &mut InputRef<'tokens, 'parse>,
    name: &'static str,
    context: Option<&'static str>,
    run: &RuleRun<'tokens, 'parse>,
    memo_value: Rc<dyn Any>,
) {
    let end_location = ParserInput::cursor_location(input.cursor().inner());
    if let Some(construct) = context {
        let span = input.byte_span_for_locations(run.start_location, end_location);
        trace_rule_exit(input, construct, TraceEventKind::ConstructSuccess, span);
        input.state().pop_syntax_context();
    }
    #[cfg(any(test, feature = "fixture-test-support"))]
    if run.accepted_trace_start.entered_struct_occurrence {
        input.state().exit_accepted_struct_rule_occurrence(name);
    }
    let warnings = input.state().warnings_since(run.warning_start);
    #[cfg(any(test, feature = "fixture-test-support"))]
    let accepted_construction_trace = input.state().accepted_construction_trace_since(
        run.accepted_trace_start.occurrence_start,
        run.accepted_trace_start.emission_start,
    );
    input.state().store_syntax_memo_success_with_emissions(
        name,
        run.start_location,
        run.memo_context.clone(),
        end_location,
        super::SyntaxMemoValue::from_shared(memo_value),
        warnings,
        #[cfg(any(test, feature = "fixture-test-support"))]
        accepted_construction_trace,
    );
    if run.track_recovery_branches {
        input.state().pop_syntax_rule();
    }
    input
        .state()
        .exit_syntax_memo_rule(name, run.start_location, run.memo_context.clone());
    input.state().finish_syntax_memo_rule_frame();
}

/// Failure bookkeeping shared by every generated rule wrapper; see [`rule_enter`].
///
/// The rule's failure span is the input consumed by its body before it failed, measured
/// before the rewind below, which is what the former per-rule error mapper recorded.
#[requires(!name.is_empty())]
#[requires(context.is_none_or(|construct| !construct.is_empty()))]
#[ensures(true)]
#[inline(never)]
fn rule_exit_failure<'tokens, 'parse>(
    input: &mut InputRef<'tokens, 'parse>,
    name: &'static str,
    context: Option<&'static str>,
    run: &RuleRun<'tokens, 'parse>,
    error: SyntaxParseError<'tokens>,
) -> SyntaxParseError<'tokens> {
    let failure_location = ParserInput::cursor_location(input.cursor().inner());
    let error = if let Some(construct) = context {
        let span = input.byte_span_for_locations(run.start_location, failure_location);
        trace_rule_exit(input, construct, TraceEventKind::ConstructFailure, span);
        let error = error.with_rule_context_from_progress(
            construct,
            run.start_byte,
            failure_location > run.start_location,
        );
        let error = error
            .with_active_contexts(input.state().active_syntax_context_stack())
            .with_active_rule_contexts(input.state().active_syntax_rule_stack());
        input.state().pop_syntax_context();
        error
    } else {
        error
    };
    input
        .state()
        .record_continuation_rule_failure(run.start_location, failure_location, &error);
    if run.track_recovery_branches {
        input.state().pop_syntax_rule();
    }
    input.rewind(run.checkpoint.clone());
    input.state().store_syntax_memo_failure(
        name,
        run.start_location,
        run.memo_context.clone(),
        error.clone(),
        failure_location,
    );
    input
        .state()
        .exit_syntax_memo_rule(name, run.start_location, run.memo_context.clone());
    input.state().finish_syntax_memo_rule_frame();
    error
}

#[requires(!name.is_empty())]
#[requires(context.is_none_or(|construct| !construct.is_empty()))]
#[ensures(true)]
pub(crate) fn rule_wrapper<'tokens, O, P>(
    name: &'static str,
    context: Option<&'static str>,
    parser: P,
) -> BoxedParser<'tokens, SharedSyntaxOutput<O>>
where
    O: Clone + 'static,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input: &mut InputRef<'tokens, '_>| {
            let run = match rule_enter(input, name, context, TypeId::of::<O>()) {
                RuleEntry::Replay(value) => {
                    let value = value
                        .downcast::<O>()
                        .unwrap_or_else(|_| unreachable!("rule_enter checked the memo value type"));
                    return Ok(SharedSyntaxOutput::from_shared(value));
                }
                RuleEntry::Fail(error) => return Err(error),
                RuleEntry::Run(run) => run,
            };
            match input.parse(&parser) {
                Ok(output) => {
                    let output = SharedSyntaxOutput::new(output);
                    rule_exit_success(input, name, context, &run, output.clone().into_shared());
                    Ok(output)
                }
                Err(error) => Err(rule_exit_failure(input, name, context, &run, error)),
            }
        },
    )
    .boxed()
}

/// Record the synthetic outer `text.paragraphs` (`parser_field_index = 6`) struct-rule occurrence
/// when `SyntaxParseEntry::NihoParagraphs` parses `text_niho_paragraphs` directly and wraps it in
/// [`super::generated::generated_model::recovered_text_of_niho_paragraphs`].
#[requires(true)]
#[ensures(true)]
pub(crate) fn with_synthetic_root_text_paragraphs_occurrence<'tokens, 'parse, T>(
    input: &mut InputRef<'tokens, 'parse>,
    f: impl FnOnce(&mut InputRef<'tokens, 'parse>) -> Result<T, SyntaxParseError<'tokens>>,
) -> Result<T, SyntaxParseError<'tokens>> {
    #[cfg(any(test, feature = "fixture-test-support"))]
    {
        let checkpoint = input.save();
        input.state().enter_accepted_struct_rule_occurrence("text");
        let step_depth = input.state().push_active_struct_field_step("text", 6, None);
        let result = f(input);
        input.state().truncate_active_struct_field_steps(step_depth);
        input.state().exit_accepted_struct_rule_occurrence("text");
        if result.is_err() {
            input.rewind(checkpoint);
        }
        result
    }
    #[cfg(not(any(test, feature = "fixture-test-support")))]
    {
        f(input)
    }
}

/// Record the synthetic target struct-rule occurrence when `.map_to(target)` converts an inner
/// grammar output into a target struct node (such as `baseline_term_tense_modal.map_to(tense_modal)`).
#[requires(!target_rule.is_empty())]
#[ensures(true)]
#[allow(dead_code)]
pub(crate) fn recovered_map_to_struct_parser<'tokens, I, O, P>(
    target_rule: &'static str,
    inner_parser: P,
) -> BoxedParser<'tokens, O>
where
    I: Into<O> + 'tokens,
    O: 'tokens,
    P: Parser<'tokens, I> + Clone + 'tokens,
{
    custom::<_, _>(move |input: &mut InputRef<'tokens, '_>| {
        #[cfg(any(test, feature = "fixture-test-support"))]
        {
            let first_stored_step =
                super::generated::generated_model::syntax_grammar_rule_by_name(target_rule)
                    .and_then(|rule| {
                        (rule.kind == "struct").then(|| {
                            rule.fields
                                .iter()
                                .filter(|f| f.kind == "field" || f.kind == "require")
                                .position(|f| f.kind == "field")
                        })
                    })
                    .flatten()
                    .expect("mapped struct rule must have a stored field");
            let checkpoint = input.save();
            input
                .state()
                .enter_accepted_struct_rule_occurrence(target_rule);
            let step_depth =
                input
                    .state()
                    .push_active_struct_field_step(target_rule, first_stored_step, None);
            let result = input.parse(&inner_parser);
            input.state().truncate_active_struct_field_steps(step_depth);
            input
                .state()
                .exit_accepted_struct_rule_occurrence(target_rule);
            match result {
                Ok(value) => Ok(value.into()),
                Err(err) => {
                    input.rewind(checkpoint);
                    Err(err)
                }
            }
        }
        #[cfg(not(any(test, feature = "fixture-test-support")))]
        {
            input.parse(&inner_parser).map(Into::into)
        }
    })
    .boxed()
}

#[requires(!construct.is_empty())]
#[requires(kind != TraceEventKind::ConstructReplayed)]
#[requires(span.start <= span.end)]
#[ensures(true)]
fn trace_rule_exit<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    construct: &'static str,
    kind: TraceEventKind,
    span: std::ops::Range<usize>,
) {
    input.state().trace_exit_construct(
        TraceLevel::Top,
        kind,
        construct,
        span.start,
        span.end,
        || None,
    );
}

#[requires(true)]
#[ensures(true)]
fn advance_to_location<'tokens>(input: &mut InputRef<'tokens, '_>, end_location: TokenLocation) {
    while ParserInput::cursor_location(input.cursor().inner()) < end_location {
        if input.next().is_none() {
            break;
        }
    }
}

/// Carry out a `SkipThrough` field action: move the input over the active directive's claimed
/// region and return the recovery item for exactly the range covered. The item is never built from
/// the directive's resume index, so it can only claim tokens this frame consumed.
#[requires(true)]
#[ensures(true)]
fn skip_through<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    resume_token_index: TokenLocation,
) -> crate::tree::SyntaxRecoveryItem {
    let start = ParserInput::cursor_location(input.cursor().inner());
    advance_to_location(input, resume_token_index);
    let end = ParserInput::cursor_location(input.cursor().inner());
    input.state().skipped_item_for_advance(start, end)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn empty<'tokens>() -> BoxedParser<'tokens, ()> {
    parser_empty().boxed()
}

/// Keep inline warning probes outside the caller's memo and checkpoint state.
#[requires(true)]
#[ensures(true)]
pub(crate) fn inline_warn_if<'tokens, O, P>(
    parser: P,
    construct: ExperimentalConstruct,
) -> BoxedParser<'tokens, ()>
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        let anchor = input.peek_token();
        if input.isolated_probe(&parser).is_ok() {
            if let Some(anchor) = anchor {
                input.state().warn(construct, anchor);
            }
        }
        Ok(())
    })
    .boxed()
}

/// Probe a strict continuation and retain only the requested warning.
/// Both outcomes preserve the cursor and all diagnostics from before the probe.
#[requires(true)]
#[ensures(true)]
pub(crate) fn warn_if<'tokens, O, P>(
    parser: P,
    construct: ExperimentalConstruct,
    conditions: &'static [DialectFeatureCondition],
) -> BoxedParser<'tokens, ()>
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        let dialect = input.state().syntax_grammar_env().dialect;
        if conditions
            .iter()
            .any(|condition| !condition.enabled(dialect.features))
        {
            return Ok(());
        }
        let checkpoint = input.save();
        let anchor = input.next();
        input.rewind(checkpoint);
        if input.probe(&parser).is_ok() {
            if let Some(anchor) = anchor {
                input.state().warn(construct, &anchor);
            }
        }
        Ok(())
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn feature_gate<'tokens, O, P>(
    feature: DialectFeature,
    parser: P,
) -> impl Parser<'tokens, O> + Clone
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    feature_condition_gate(
        DialectFeatureCondition {
            feature,
            negated: false,
        },
        parser,
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn feature_condition_gate<'tokens, O, P>(
    condition: DialectFeatureCondition,
    parser: P,
) -> impl Parser<'tokens, O> + Clone
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            if condition.enabled(input.state().syntax_grammar_env().dialect.features) {
                return input.parse(&parser);
            }

            Err(expected_found_named_at_current(
                input,
                condition.expected_name(),
            ))
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn strict_optional<'tokens, O, P>(parser: P) -> impl Parser<'tokens, Option<O>> + Clone
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let checkpoint = input.save();
            match input.parse(&parser) {
                Ok(output) => Ok(Some(output)),
                Err(error) => {
                    input.rewind(checkpoint);
                    input.state().record_diagnostic_candidate(error);
                    Ok(None)
                }
            }
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn strict_greedy_many_parser<
    'tokens,
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
>(
    parser: P,
) -> impl Parser<'tokens, Vec<O>> + Clone {
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let mut values = Vec::new();
            loop {
                let checkpoint = input.save();
                let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
                match input.parse(&parser) {
                    Ok(output) => {
                        let end_location = ParserInput::cursor_location(input.cursor().inner());
                        // This helper runs the plain field body. A zero-width
                        // success is an empty repetition. Recovery synthesis
                        // uses the recovered helper, which counts a recovery
                        // state change as progress.
                        if end_location == start_location {
                            debug_assert!(
                                false,
                                "generated repetition parser accepted empty input"
                            );
                            input.rewind(checkpoint);
                            break;
                        }
                        values.push(output);
                    }
                    Err(error) => {
                        input.rewind(checkpoint);
                        input.state().record_diagnostic_candidate(error);
                        break;
                    }
                }
            }
            Ok(values)
        },
    )
}

#[requires(true)]
#[ensures(true)]
fn strict_greedy_many_parser_without_diagnostics<
    'tokens,
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
>(
    parser: P,
) -> impl Parser<'tokens, Vec<O>> + Clone {
    strict_greedy_many_parser(parser)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn strict_greedy_many1_parser<
    'tokens,
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
>(
    parser: P,
) -> impl Parser<'tokens, Vec<O>> + Clone {
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let first_checkpoint = input.save();
            let first_start_location =
                ParserInput::cursor_location(first_checkpoint.cursor().inner());
            let first = match input.parse(&parser) {
                Ok(output) => {
                    let first_end_location = ParserInput::cursor_location(input.cursor().inner());
                    if first_end_location == first_start_location {
                        debug_assert!(
                            false,
                            "generated non-empty repetition parser accepted empty input"
                        );
                        input.rewind(first_checkpoint);
                        return Ok(Vec::new());
                    }
                    output
                }
                Err(error) => {
                    input.rewind(first_checkpoint);
                    return Err(error);
                }
            };

            let mut values = vec![first];
            loop {
                let checkpoint = input.save();
                let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
                match input.parse(&parser) {
                    Ok(output) => {
                        let end_location = ParserInput::cursor_location(input.cursor().inner());
                        // This helper runs the plain field body. A zero-width
                        // success is an empty repetition. Recovery synthesis
                        // uses the recovered helper, which counts a recovery
                        // state change as progress.
                        if end_location == start_location {
                            debug_assert!(
                                false,
                                "generated non-empty repetition parser accepted empty input"
                            );
                            input.rewind(checkpoint);
                            break;
                        }
                        values.push(output);
                    }
                    Err(error) => {
                        input.rewind(checkpoint);
                        input.state().record_diagnostic_candidate(error);
                        break;
                    }
                }
            }
            Ok(values)
        },
    )
}

#[requires(true)]
#[ensures(ret.0.is_clean() && ret.1.is_none())]
#[inline(always)]
pub(crate) fn clean_recovered_field_pair<O>(
    value: O,
) -> (
    jbotci_tree::RecoveredField<O, SyntaxRecoveryItem>,
    Option<SyntaxRecoveryItem>,
) {
    (jbotci_tree::RecoveredField::clean(value), None)
}

#[requires(!rule.is_empty())]
#[ensures(true)]
pub(crate) fn recovery_checkpoint_field_parser<'tokens, O, P>(
    rule: &'static str,
    field_index: usize,
    parser: P,
) -> impl Parser<'tokens, O> + Clone
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            #[cfg(any(test, feature = "fixture-test-support"))]
            let occurrence_start = input.state().accepted_rule_occurrence_count();
            let start_location = ParserInput::cursor_location(input.cursor().inner());
            let instance = input.state().recovery_rule_instance(rule, start_location);
            input.state().record_recovery_checkpoint(
                instance,
                start_location,
                field_index,
                RecoveryCheckpointKind::FieldStart,
            );
            #[cfg(any(test, feature = "fixture-test-support"))]
            let step_depth = input
                .state()
                .push_active_struct_field_step(rule, field_index, None);
            let parsed = input.parse(&parser);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().truncate_active_struct_field_steps(step_depth);
            let value = match parsed {
                Ok(v) => v,
                Err(err) => {
                    #[cfg(any(test, feature = "fixture-test-support"))]
                    input
                        .state()
                        .truncate_accepted_rule_occurrences(occurrence_start);
                    return Err(err);
                }
            };
            let end_location = ParserInput::cursor_location(input.cursor().inner());
            input.state().record_recovery_checkpoint(
                instance,
                end_location,
                field_index,
                RecoveryCheckpointKind::Trailing,
            );
            Ok(value)
        },
    )
}

#[requires(!rule.is_empty())]
#[requires(min_count <= 1)]
#[ensures(true)]
pub(crate) fn recovery_checkpoint_greedy_many_field_parser<'tokens, O, P>(
    rule: &'static str,
    field_index: usize,
    min_count: usize,
    parser: P,
) -> impl Parser<'tokens, Vec<O>> + Clone
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            #[cfg(any(test, feature = "fixture-test-support"))]
            let occurrence_start = input.state().accepted_rule_occurrence_count();
            let mut values = Vec::new();
            loop {
                let checkpoint = input.save();
                let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
                let instance = input.state().recovery_rule_instance(rule, start_location);
                input.state().record_recovery_checkpoint(
                    instance,
                    start_location,
                    field_index,
                    RecoveryCheckpointKind::FieldStart,
                );
                #[cfg(any(test, feature = "fixture-test-support"))]
                let step_depth = input.state().push_active_struct_field_step(
                    rule,
                    field_index,
                    Some(values.len()),
                );
                let parsed = input.parse(&parser);
                #[cfg(any(test, feature = "fixture-test-support"))]
                input.state().truncate_active_struct_field_steps(step_depth);
                match parsed {
                    Ok(output) => {
                        let end_location = ParserInput::cursor_location(input.cursor().inner());
                        // This helper runs the plain field body. A zero-width
                        // success is an empty repetition. Recovery synthesis
                        // uses the recovered helper, which counts a recovery
                        // state change as progress.
                        if end_location == start_location {
                            debug_assert!(
                                false,
                                "generated repetition parser accepted empty input"
                            );
                            input.rewind(checkpoint);
                            break;
                        }
                        values.push(output);
                    }
                    Err(error) => {
                        input.rewind(checkpoint);
                        if values.len() < min_count {
                            #[cfg(any(test, feature = "fixture-test-support"))]
                            input
                                .state()
                                .truncate_accepted_rule_occurrences(occurrence_start);
                            return Err(error);
                        }
                        input.state().record_diagnostic_candidate(error);
                        break;
                    }
                }
            }
            Ok(values)
        },
    )
}

#[requires(!rule.is_empty())]
#[requires(min_count <= 1)]
#[ensures(true)]
pub(crate) fn recovery_checkpoint_recovered_greedy_many_field_parser<'tokens, O, P>(
    rule: &'static str,
    field_index: usize,
    min_count: usize,
    parser: P,
) -> impl Parser<'tokens, Vec<O>> + Clone
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            #[cfg(any(test, feature = "fixture-test-support"))]
            let occurrence_start = input.state().accepted_rule_occurrence_count();
            let mut values = Vec::new();
            loop {
                let checkpoint = input.save();
                let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
                let instance = input.state().recovery_rule_instance(rule, start_location);
                input.state().record_recovery_checkpoint(
                    instance,
                    start_location,
                    field_index,
                    RecoveryCheckpointKind::FieldStart,
                );
                #[cfg(any(test, feature = "fixture-test-support"))]
                let step_depth = input.state().push_active_struct_field_step(
                    rule,
                    field_index,
                    Some(values.len()),
                );
                let parsed = input.parse(&parser);
                #[cfg(any(test, feature = "fixture-test-support"))]
                input.state().truncate_active_struct_field_steps(step_depth);
                match parsed {
                    Ok(output) => {
                        let end_location = ParserInput::cursor_location(input.cursor().inner());
                        if end_location == start_location {
                            let end_checkpoint = input.save();
                            if !end_checkpoint.recovery_state_changed_since(&checkpoint) {
                                input.rewind(checkpoint);
                                if values.len() < min_count {
                                    #[cfg(any(test, feature = "fixture-test-support"))]
                                    input
                                        .state()
                                        .truncate_accepted_rule_occurrences(occurrence_start);
                                    return Err(expected_found_at_current(
                                        input,
                                        "non-empty recovered repetition item",
                                    ));
                                }
                                break;
                            }
                        }
                        values.push(output);
                    }
                    Err(error) => {
                        input.rewind(checkpoint);
                        if values.len() < min_count {
                            #[cfg(any(test, feature = "fixture-test-support"))]
                            input
                                .state()
                                .truncate_accepted_rule_occurrences(occurrence_start);
                            return Err(error);
                        }
                        input.state().record_diagnostic_candidate(error);
                        break;
                    }
                }
            }
            Ok(values)
        },
    )
}

/// Repeat a recovered parser while either input or recovery-directive state
/// advances. A recovered required field may synthesize an item without
/// consuming a token, so input position alone cannot establish progress.
#[requires(true)]
#[ensures(true)]
#[allow(dead_code)]
pub(crate) fn recovered_greedy_many_parser<'tokens, O: 'tokens>(
    parser: BoxedParser<'tokens, O>,
) -> BoxedParser<'tokens, Vec<O>> {
    custom::<_, _>(move |input| {
        let mut values = Vec::new();
        loop {
            let checkpoint = input.save();
            let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
            #[cfg(any(test, feature = "fixture-test-support"))]
            let step_depth = input
                .state()
                .push_active_sequence_element_step(values.len());
            let parsed = input.parse(&parser);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().truncate_active_struct_field_steps(step_depth);
            match parsed {
                Ok(output) => {
                    let end_location = ParserInput::cursor_location(input.cursor().inner());
                    if end_location == start_location {
                        let end_checkpoint = input.save();
                        if !end_checkpoint.recovery_state_changed_since(&checkpoint) {
                            debug_assert!(
                                false,
                                "generated repetition parser accepted empty input"
                            );
                            input.rewind(checkpoint);
                            break;
                        }
                    }
                    values.push(output);
                }
                Err(error) => {
                    input.rewind(checkpoint);
                    input.state().record_diagnostic_candidate(error);
                    break;
                }
            }
        }
        Ok(values)
    })
    .boxed()
}

/// Repeat a recovered parser at least once, counting recovery-directive state
/// advancement as progress when it produces a zero-width missing item.
#[requires(true)]
#[ensures(true)]
pub(crate) fn recovered_greedy_many1_parser<
    'tokens,
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
>(
    parser: P,
) -> impl Parser<'tokens, Vec<O>> + Clone {
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let first_checkpoint = input.save();
            let first_start_location =
                ParserInput::cursor_location(first_checkpoint.cursor().inner());
            #[cfg(any(test, feature = "fixture-test-support"))]
            let step_depth = input.state().push_active_sequence_element_step(0);
            let first_parsed = input.parse(&parser);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().truncate_active_struct_field_steps(step_depth);
            let first = match first_parsed {
                Ok(output) => {
                    let first_end_location = ParserInput::cursor_location(input.cursor().inner());
                    if first_end_location == first_start_location {
                        let first_end_checkpoint = input.save();
                        if !first_end_checkpoint.recovery_state_changed_since(&first_checkpoint) {
                            input.rewind(first_checkpoint);
                            return Err(expected_found_at_current(
                                input,
                                "non-empty recovered repetition item",
                            ));
                        }
                    }
                    output
                }
                Err(error) => {
                    input.rewind(first_checkpoint);
                    return Err(error);
                }
            };

            let mut values = vec![first];
            loop {
                let checkpoint = input.save();
                let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
                #[cfg(any(test, feature = "fixture-test-support"))]
                let step_depth = input
                    .state()
                    .push_active_sequence_element_step(values.len());
                let parsed = input.parse(&parser);
                #[cfg(any(test, feature = "fixture-test-support"))]
                input.state().truncate_active_struct_field_steps(step_depth);
                match parsed {
                    Ok(output) => {
                        let end_location = ParserInput::cursor_location(input.cursor().inner());
                        if end_location == start_location {
                            let end_checkpoint = input.save();
                            if !end_checkpoint.recovery_state_changed_since(&checkpoint) {
                                input.rewind(checkpoint);
                                break;
                            }
                        }
                        values.push(output);
                    }
                    Err(error) => {
                        input.rewind(checkpoint);
                        input.state().record_diagnostic_candidate(error);
                        break;
                    }
                }
            }
            Ok(values)
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn recovered_chain_zero_or_more_parser<'tokens, E: 'tokens, L: 'tokens>(
    first_parser: BoxedParser<'tokens, E>,
    link_parser: BoxedParser<'tokens, L>,
) -> BoxedParser<'tokens, jbotci_tree::Chain<E, Vec<L>>> {
    custom::<_, _>(move |input| {
        #[cfg(any(test, feature = "fixture-test-support"))]
        let first_depth = input.state().push_active_chain_element_step(0);
        let first_res = input.parse(&first_parser);
        #[cfg(any(test, feature = "fixture-test-support"))]
        input
            .state()
            .truncate_active_struct_field_steps(first_depth);
        let first = first_res?;

        let mut links = Vec::new();
        loop {
            let checkpoint = input.save();
            let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
            #[cfg(any(test, feature = "fixture-test-support"))]
            let link_depth = input
                .state()
                .push_active_chain_element_step(links.len() + 1);
            let link_res = input.parse(&link_parser);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().truncate_active_struct_field_steps(link_depth);
            match link_res {
                Ok(link) => {
                    let end_location = ParserInput::cursor_location(input.cursor().inner());
                    if end_location == start_location {
                        let end_checkpoint = input.save();
                        if !end_checkpoint.recovery_state_changed_since(&checkpoint) {
                            debug_assert!(
                                false,
                                "generated chain repetition parser accepted empty input"
                            );
                            input.rewind(checkpoint);
                            break;
                        }
                    }
                    links.push(link);
                }
                Err(error) => {
                    input.rewind(checkpoint);
                    input.state().record_diagnostic_candidate(error);
                    break;
                }
            }
        }
        Ok(jbotci_tree::Chain::new(first, links))
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
#[allow(dead_code)]
pub(crate) fn recovered_chain_one_or_more_parser<'tokens, E: 'tokens, L: 'tokens>(
    first_parser: BoxedParser<'tokens, E>,
    link_parser: BoxedParser<'tokens, L>,
) -> BoxedParser<'tokens, jbotci_tree::Chain<E, vec1::Vec1<L>>> {
    custom::<_, _>(move |input| {
        #[cfg(any(test, feature = "fixture-test-support"))]
        let first_depth = input.state().push_active_chain_element_step(0);
        let first_res = input.parse(&first_parser);
        #[cfg(any(test, feature = "fixture-test-support"))]
        input
            .state()
            .truncate_active_struct_field_steps(first_depth);
        let first = first_res?;

        let first_link_checkpoint = input.save();
        let first_link_start = ParserInput::cursor_location(first_link_checkpoint.cursor().inner());
        #[cfg(any(test, feature = "fixture-test-support"))]
        let first_link_depth = input.state().push_active_chain_element_step(1);
        let first_link_res = input.parse(&link_parser);
        #[cfg(any(test, feature = "fixture-test-support"))]
        input
            .state()
            .truncate_active_struct_field_steps(first_link_depth);
        let first_link = match first_link_res {
            Ok(link) => {
                let end_location = ParserInput::cursor_location(input.cursor().inner());
                if end_location == first_link_start {
                    let end_checkpoint = input.save();
                    if !end_checkpoint.recovery_state_changed_since(&first_link_checkpoint) {
                        input.rewind(first_link_checkpoint);
                        return Err(expected_found_at_current(
                            input,
                            "non-empty recovered chain link",
                        ));
                    }
                }
                link
            }
            Err(error) => {
                input.rewind(first_link_checkpoint);
                return Err(error);
            }
        };

        let mut links = vec![first_link];
        loop {
            let checkpoint = input.save();
            let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
            #[cfg(any(test, feature = "fixture-test-support"))]
            let link_depth = input
                .state()
                .push_active_chain_element_step(links.len() + 1);
            let link_res = input.parse(&link_parser);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().truncate_active_struct_field_steps(link_depth);
            match link_res {
                Ok(link) => {
                    let end_location = ParserInput::cursor_location(input.cursor().inner());
                    if end_location == start_location {
                        let end_checkpoint = input.save();
                        if !end_checkpoint.recovery_state_changed_since(&checkpoint) {
                            input.rewind(checkpoint);
                            break;
                        }
                    }
                    links.push(link);
                }
                Err(error) => {
                    input.rewind(checkpoint);
                    input.state().record_diagnostic_candidate(error);
                    break;
                }
            }
        }
        let links = vec1::Vec1::try_from_vec(links)
            .expect("chain parser expression has statically non-zero link cardinality");
        Ok(jbotci_tree::Chain::new(first, links))
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
#[allow(dead_code)]
pub(crate) fn recovered_pair_parser<'tokens, A: 'tokens, B: 'tokens, PA, PB>(
    left_parser: PA,
    right_parser: PB,
) -> BoxedParser<'tokens, (A, B)>
where
    PA: Parser<'tokens, A> + Clone + 'tokens,
    PB: Parser<'tokens, B> + Clone + 'tokens,
{
    custom::<_, _>(move |input: &mut InputRef<'tokens, '_>| {
        #[cfg(any(test, feature = "fixture-test-support"))]
        let occurrence_start = input.state().accepted_rule_occurrence_count();
        #[cfg(any(test, feature = "fixture-test-support"))]
        let emission_start = input.state().accepted_recovery_emission_count();
        #[cfg(any(test, feature = "fixture-test-support"))]
        let left_depth = input.state().push_active_sequence_element_step(0);
        let left_res = input.parse(&left_parser);
        #[cfg(any(test, feature = "fixture-test-support"))]
        input.state().truncate_active_struct_field_steps(left_depth);
        let left = match left_res {
            Ok(val) => val,
            Err(err) => {
                #[cfg(any(test, feature = "fixture-test-support"))]
                {
                    input
                        .state()
                        .truncate_accepted_rule_occurrences(occurrence_start);
                    input
                        .state()
                        .truncate_accepted_recovery_emissions(emission_start);
                }
                return Err(err);
            }
        };
        #[cfg(any(test, feature = "fixture-test-support"))]
        let right_depth = input.state().push_active_sequence_element_step(1);
        let right_res = input.parse(&right_parser);
        #[cfg(any(test, feature = "fixture-test-support"))]
        input
            .state()
            .truncate_active_struct_field_steps(right_depth);
        match right_res {
            Ok(right) => Ok((left, right)),
            Err(err) => {
                #[cfg(any(test, feature = "fixture-test-support"))]
                {
                    input
                        .state()
                        .truncate_accepted_rule_occurrences(occurrence_start);
                    input
                        .state()
                        .truncate_accepted_recovery_emissions(emission_start);
                }
                Err(err)
            }
        }
    })
    .boxed()
}

/// The empty tail of a typed ordered-choice alternative list.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(crate) struct ChoiceNil;

/// One alternative of a typed ordered choice followed by the remaining alternatives.
///
/// Alternatives form a cons list of concrete parser types instead of a `Vec` of boxed
/// parsers so the whole choice, including each alternative's dispatch, inlines into the
/// enclosing rule's parser function. Every boxed alternative used to be a separate
/// vtable target and therefore a separate native frame on the parser's recursion path,
/// which is what exhausts Safari's WebAssembly stack (#913).
#[invariant(true)]
#[derive(Clone)]
pub(crate) struct ChoiceCons<P, Rest> {
    head: P,
    rest: Rest,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn choice_nil() -> ChoiceNil {
    ChoiceNil
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn choice_cons<P, Rest>(head: P, rest: Rest) -> ChoiceCons<P, Rest> {
    ChoiceCons { head, rest }
}

/// One alternative that exists only under dialect features (an enum arm under
/// `when feature(...)`), followed by the remaining alternatives.
///
/// While a feature is off, the alternative is not part of the grammar. The choice then skips
/// it without running it, so a disabled alternative adds no expectation to the choice's
/// error. If it ran and failed instead, its "feature" expectation would join the errors of
/// the other alternatives at the same position, and as the earlier error it would win a tie
/// against them. Only when every alternative of the choice is skipped does the choice report
/// the first disabled feature, because it then has no other error to report.
#[invariant(!features.is_empty(), "a feature-gated alternative names at least one feature")]
#[derive(Clone)]
pub(crate) struct ChoiceFeatureCons<P, Rest> {
    features: &'static [DialectFeatureCondition],
    head: P,
    rest: Rest,
}

#[requires(!features.is_empty())]
#[ensures(true)]
pub(crate) fn choice_feature_cons<P, Rest>(
    features: &'static [DialectFeatureCondition],
    head: P,
    rest: Rest,
) -> ChoiceFeatureCons<P, Rest> {
    new!(ChoiceFeatureCons {
        features,
        head,
        rest,
    })
}

/// Ordered-choice driving over a typed alternative list.
///
/// `Err(())` means every alternative failed and `abandoned` holds the merged error of
/// all failed alternatives; the caller turns it into the choice's own error.
#[contract_trait]
pub(crate) trait OrderedChoiceAlternatives<'tokens, O> {
    #[requires(true)]
    #[ensures(ret.is_err() -> abandoned.is_some())]
    fn drive_emit_alternatives(
        &self,
        input: &mut InputRef<'tokens, '_>,
        abandoned: &mut Option<SyntaxParseError<'tokens>>,
    ) -> Result<O, ()>;

    /// Whether the list has no alternative left.
    #[requires(true)]
    #[ensures(true)]
    fn is_empty(&self) -> bool;
}

/// The empty tail is only driven after a preceding alternative failed, so the abandoned
/// error is already recorded; [`strict_ordered_choice`] never takes a bare `ChoiceNil`.
#[contract_trait]
impl<'tokens, O> OrderedChoiceAlternatives<'tokens, O> for ChoiceNil {
    #[inline(always)]
    fn drive_emit_alternatives(
        &self,
        _input: &mut InputRef<'tokens, '_>,
        abandoned: &mut Option<SyntaxParseError<'tokens>>,
    ) -> Result<O, ()> {
        debug_assert!(
            abandoned.is_some(),
            "the empty tail follows a failed alternative"
        );
        Err(())
    }

    #[inline(always)]
    fn is_empty(&self) -> bool {
        true
    }
}

#[contract_trait]
impl<'tokens, O, P, Rest> OrderedChoiceAlternatives<'tokens, O> for ChoiceCons<P, Rest>
where
    P: Parser<'tokens, O>,
    Rest: OrderedChoiceAlternatives<'tokens, O>,
{
    #[inline(always)]
    fn drive_emit_alternatives(
        &self,
        input: &mut InputRef<'tokens, '_>,
        abandoned: &mut Option<SyntaxParseError<'tokens>>,
    ) -> Result<O, ()> {
        let checkpoint = input.save();
        match input.parse(&self.head) {
            Ok(output) => {
                record_abandoned_choice_error(input, abandoned);
                Ok(output)
            }
            Err(error) => {
                input.rewind(checkpoint);
                merge_abandoned_choice_error(abandoned, error);
                self.rest.drive_emit_alternatives(input, abandoned)
            }
        }
    }

    #[inline(always)]
    fn is_empty(&self) -> bool {
        false
    }
}

#[contract_trait]
impl<'tokens, O, P, Rest> OrderedChoiceAlternatives<'tokens, O> for ChoiceFeatureCons<P, Rest>
where
    P: Parser<'tokens, O>,
    Rest: OrderedChoiceAlternatives<'tokens, O>,
{
    #[inline(always)]
    fn drive_emit_alternatives(
        &self,
        input: &mut InputRef<'tokens, '_>,
        abandoned: &mut Option<SyntaxParseError<'tokens>>,
    ) -> Result<O, ()> {
        let dialect = input.state().syntax_grammar_env().dialect;
        let disabled = self
            .features
            .iter()
            .copied()
            .find(|feature| !feature.enabled(dialect.features));
        let Some(disabled) = disabled else {
            let checkpoint = input.save();
            return match input.parse(&self.head) {
                Ok(output) => {
                    record_abandoned_choice_error(input, abandoned);
                    Ok(output)
                }
                Err(error) => {
                    input.rewind(checkpoint);
                    merge_abandoned_choice_error(abandoned, error);
                    self.rest.drive_emit_alternatives(input, abandoned)
                }
            };
        };
        if self.rest.is_empty() && abandoned.is_none() {
            // Every alternative of the choice was skipped.
            *abandoned = Some(expected_found_named_at_current(
                input,
                disabled.expected_name(),
            ));
            return Err(());
        }
        self.rest.drive_emit_alternatives(input, abandoned)
    }

    #[inline(always)]
    fn is_empty(&self) -> bool {
        false
    }
}

/// Records the errors of the alternatives abandoned before a successful one, as diagnostic
/// candidates. Kept out of line so the recursion-path frame stays small.
#[requires(true)]
#[ensures(abandoned.is_none())]
#[inline(never)]
fn record_abandoned_choice_error<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    abandoned: &mut Option<SyntaxParseError<'tokens>>,
) {
    if let Some(error) = abandoned.take() {
        input.state().record_diagnostic_candidate(error);
    }
}

/// Merges one more failed alternative's error into the abandoned error. Kept out of line so
/// the recursion-path frame stays small.
#[requires(true)]
#[ensures(abandoned.is_some())]
#[inline(never)]
fn merge_abandoned_choice_error<'tokens>(
    abandoned: &mut Option<SyntaxParseError<'tokens>>,
    error: SyntaxParseError<'tokens>,
) {
    *abandoned = Some(match abandoned.take() {
        None => error,
        Some(previous) => merge_choice_errors(previous, error),
    });
}

/// A typed alternative list that starts with a cons cell, so it is never empty.
#[contract_trait]
pub(crate) trait NonEmptyChoiceAlternatives {}

#[contract_trait]
impl<P, Rest> NonEmptyChoiceAlternatives for ChoiceCons<P, Rest> {}

#[contract_trait]
impl<P, Rest> NonEmptyChoiceAlternatives for ChoiceFeatureCons<P, Rest> {}

/// Ordered choice over a typed alternative list; see [`ChoiceCons`].
///
/// Taking a list that starts with a cons cell makes an empty choice unrepresentable: an
/// empty list would have no abandoned error to report.
#[requires(true)]
#[ensures(true)]
pub(crate) fn strict_ordered_choice<'tokens, O, L>(
    alternatives: L,
) -> impl Parser<'tokens, O> + Clone
where
    O: 'tokens,
    L: OrderedChoiceAlternatives<'tokens, O> + NonEmptyChoiceAlternatives + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let mut abandoned = None;
            match alternatives.drive_emit_alternatives(input, &mut abandoned) {
                Ok(output) => Ok(output),
                Err(()) => {
                    Err(abandoned.expect("a non-empty ordered choice records the abandoned error"))
                }
            }
        },
    )
}

#[requires(true)]
#[ensures(true)]
fn merge_choice_errors<'tokens>(
    previous: SyntaxParseError<'tokens>,
    error: SyntaxParseError<'tokens>,
) -> SyntaxParseError<'tokens> {
    // The parser merge keeps the furthest failure by logical position, and unions the
    // expectations of two failures at the same position.
    previous.merge_for_parser(error)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn strict_free_modifier_list_parser<'tokens, F, P>(
    free_modifier: P,
) -> impl Parser<'tokens, Vec<F>> + Clone
where
    F: 'tokens,
    P: Parser<'tokens, F> + Clone + 'tokens,
{
    strict_greedy_many_parser_without_diagnostics(free_modifier)
}

/// Parses the supplied free-modifier list only when `feature` is enabled.
///
/// The disabled branch succeeds without touching the input, so callers can retain a
/// `WithFreeModifiers` model field while making the corresponding grammar slot absent.
#[requires(true)]
#[ensures(true)]
pub(crate) fn feature_free_modifier_list_parser<'tokens, F, P>(
    feature: DialectFeature,
    enabled_parser: P,
) -> impl Parser<'tokens, Vec<F>> + Clone
where
    F: 'tokens,
    P: Parser<'tokens, Vec<F>> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let env = input.state().syntax_grammar_env();
            if env.dialect.features.contains(feature) {
                input.parse(&enabled_parser)
            } else {
                Ok(Vec::new())
            }
        },
    )
}

#[contract_trait]
pub(crate) trait RecoveredSyntaxSlot: Sized {
    #[requires(true)]
    #[ensures(true)]
    fn empty_recovery_slot() -> Option<Self> {
        None
    }

    #[requires(true)]
    #[ensures(true)]
    #[allow(dead_code)]
    fn replacement_sequence_index() -> Option<usize> {
        None
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self;
}

#[contract_trait]
impl<T> RecoveredSyntaxSlot for jbotci_tree::Recovered<T, SyntaxRecoveryItem> {
    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        Self::error(item)
    }
}

#[contract_trait]
trait RecoveredSyntaxRequiredSlot: RecoveredSyntaxSlot {}

impl<T> RecoveredSyntaxRequiredSlot for jbotci_tree::Recovered<T, SyntaxRecoveryItem> {}

#[contract_trait]
impl<T> RecoveredSyntaxSlot for Vec<T>
where
    T: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(Vec::is_empty))]
    fn empty_recovery_slot() -> Option<Self> {
        Some(Vec::new())
    }

    #[requires(true)]
    #[ensures(ret == Some(0))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(0)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        vec![T::from_recovery_item(item)]
    }
}

impl<T> RecoveredSyntaxRequiredSlot for Vec<T> where T: RecoveredSyntaxSlot {}

#[contract_trait]
impl<T> RecoveredSyntaxSlot for vec1::Vec1<T>
where
    T: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret == Some(0))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(0)
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        vec1::Vec1::new(T::from_recovery_item(item))
    }
}

impl<T> RecoveredSyntaxRequiredSlot for vec1::Vec1<T> where T: RecoveredSyntaxSlot {}

#[contract_trait]
impl<A> RecoveredSyntaxSlot for smallvec::SmallVec<A>
where
    A: smallvec::Array,
    A::Item: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(smallvec::SmallVec::is_empty))]
    fn empty_recovery_slot() -> Option<Self> {
        Some(smallvec::SmallVec::new())
    }

    #[requires(true)]
    #[ensures(ret == Some(0))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(0)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        smallvec::SmallVec::from_vec(vec![A::Item::from_recovery_item(item)])
    }
}

impl<A> RecoveredSyntaxRequiredSlot for smallvec::SmallVec<A>
where
    A: smallvec::Array,
    A::Item: RecoveredSyntaxSlot,
{
}

#[contract_trait]
impl<A> RecoveredSyntaxSlot for vec1::smallvec_v1::SmallVec1<A>
where
    A: smallvec::Array,
    A::Item: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret == Some(0))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(0)
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        vec1::smallvec_v1::SmallVec1::try_from_vec(vec![A::Item::from_recovery_item(item)])
            .expect("one recovery item creates non-empty SmallVec1")
    }
}

impl<A> RecoveredSyntaxRequiredSlot for vec1::smallvec_v1::SmallVec1<A>
where
    A: smallvec::Array,
    A::Item: RecoveredSyntaxSlot,
{
}

#[contract_trait]
impl<T> RecoveredSyntaxSlot for Option<T>
where
    T: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret.as_ref().is_some_and(Option::is_none))]
    fn empty_recovery_slot() -> Option<Self> {
        Some(None)
    }

    #[requires(true)]
    #[ensures(true)]
    fn replacement_sequence_index() -> Option<usize> {
        T::replacement_sequence_index()
    }

    #[requires(true)]
    #[ensures(ret.is_some())]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        Some(T::from_recovery_item(item))
    }
}

#[contract_trait]
impl<T> RecoveredSyntaxSlot for Box<T>
where
    T: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(true)]
    fn replacement_sequence_index() -> Option<usize> {
        T::replacement_sequence_index()
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        Box::new(T::from_recovery_item(item))
    }
}

impl<T> RecoveredSyntaxRequiredSlot for Box<T> where T: RecoveredSyntaxSlot {}

#[contract_trait]
impl<T> RecoveredSyntaxSlot for std::sync::Arc<T>
where
    T: Clone + RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(true)]
    fn replacement_sequence_index() -> Option<usize> {
        T::replacement_sequence_index()
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        std::sync::Arc::new(T::from_recovery_item(item))
    }
}

impl<T> RecoveredSyntaxRequiredSlot for std::sync::Arc<T> where T: Clone + RecoveredSyntaxSlot {}

#[contract_trait]
impl<T, F> RecoveredSyntaxSlot for WithFreeModifiers<T, F>
where
    T: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(true)]
    fn replacement_sequence_index() -> Option<usize> {
        T::replacement_sequence_index()
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        Self {
            value: T::from_recovery_item(item),
            free_modifiers: Vec::new(),
        }
    }
}

impl<T, F> RecoveredSyntaxRequiredSlot for WithFreeModifiers<T, F> where T: RecoveredSyntaxSlot {}

#[contract_trait]
impl<T, F> RecoveredSyntaxSlot for super::generated_model::recovered::WithFreeModifiers<T, F>
where
    T: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(true)]
    fn replacement_sequence_index() -> Option<usize> {
        T::replacement_sequence_index()
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        Self {
            value: T::from_recovery_item(item),
            free_modifiers: Vec::new(),
        }
    }
}

impl<T, F> RecoveredSyntaxRequiredSlot
    for super::generated_model::recovered::WithFreeModifiers<T, F>
where
    T: RecoveredSyntaxSlot,
{
}

#[contract_trait]
impl<E, Links> RecoveredSyntaxSlot for jbotci_tree::Chain<E, Links>
where
    E: RecoveredSyntaxSlot,
    Links: Default,
{
    #[requires(true)]
    #[ensures(ret == Some(0))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(0)
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        Self {
            first: E::from_recovery_item(item),
            links: Links::default(),
        }
    }
}

impl<E, Links> RecoveredSyntaxRequiredSlot for jbotci_tree::Chain<E, Links>
where
    E: RecoveredSyntaxSlot,
    Links: Default,
{
}

#[contract_trait]
impl<A, B> RecoveredSyntaxSlot for (Option<A>, B)
where
    A: RecoveredSyntaxSlot,
    B: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret == Some(1))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(1)
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        (None, B::from_recovery_item(item))
    }
}

#[contract_trait]
impl<A, B> RecoveredSyntaxSlot for (A, Option<B>)
where
    A: RecoveredSyntaxRequiredSlot,
    B: RecoveredSyntaxSlot,
{
    #[requires(true)]
    #[ensures(ret == Some(0))]
    fn replacement_sequence_index() -> Option<usize> {
        Some(0)
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_recovery_item(item: SyntaxRecoveryItem) -> Self {
        (A::from_recovery_item(item), None)
    }
}

#[requires(!rule.is_empty())]
#[ensures(true)]
pub(crate) fn recovered_field_parser<'tokens, O, P>(
    rule: &'static str,
    field_index: usize,
    parser: P,
) -> BoxedParser<
    'tokens,
    (
        jbotci_tree::RecoveredField<O, SyntaxRecoveryItem>,
        Option<SyntaxRecoveryItem>,
    ),
>
where
    O: RecoveredSyntaxSlot + 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        #[cfg(any(test, feature = "fixture-test-support"))]
        let occurrence_start = input.state().accepted_rule_occurrence_count();
        #[cfg(any(test, feature = "fixture-test-support"))]
        let emission_start = input.state().accepted_recovery_emission_count();
        let checkpoint = input.save();
        let location = ParserInput::cursor_location(checkpoint.cursor().inner());
        let instance = input.state().recovery_rule_instance(rule, location);
        let empty_slot = O::empty_recovery_slot();
        input.state().record_recovery_checkpoint(
            instance,
            location,
            field_index,
            RecoveryCheckpointKind::FieldStart,
        );
        let action = input.state().recovery_field_action(
            instance,
            field_index,
            location,
            empty_slot.is_some(),
        );
        let mut prefix = Vec::new();
        match action.map(super::RecoveryFieldAction::into_parts) {
            Some((super::RecoveryFieldActionKind::Abandon, None, _resume_token_index)) => {
                let value = empty_slot
                    .expect("itemless abandon recovery actions occur only on absent-capable slots");
                return Ok((jbotci_tree::RecoveredField::clean(value), None));
            }
            Some((super::RecoveryFieldActionKind::Abandon, Some(item), _resume_token_index)) => {
                assert!(
                    empty_slot.is_none(),
                    "absent-capable recovery slots never carry an abandoned recovery item"
                );
                #[cfg(any(test, feature = "fixture-test-support"))]
                input.state().record_accepted_recovery_emission(
                    rule,
                    field_index,
                    O::replacement_sequence_index(),
                    super::ParserRecoveryEmissionSite::PayloadReplacement,
                    &item,
                );
                return Ok((
                    jbotci_tree::RecoveredField::clean(O::from_recovery_item(item)),
                    None,
                ));
            }
            // Only a required field is handed a skipped region: an absent-capable field is abandoned
            // empty instead, so there is no empty slot to prefer here.
            Some((super::RecoveryFieldActionKind::SkipThrough, _, Some(resume_token_index))) => {
                let item = skip_through(input, resume_token_index);
                #[cfg(any(test, feature = "fixture-test-support"))]
                input.state().record_accepted_recovery_emission(
                    rule,
                    field_index,
                    O::replacement_sequence_index(),
                    super::ParserRecoveryEmissionSite::PayloadReplacement,
                    &item,
                );
                return Ok((
                    jbotci_tree::RecoveredField::clean(O::from_recovery_item(item)),
                    None,
                ));
            }
            Some((super::RecoveryFieldActionKind::SkipThrough, _, None)) => {
                unreachable!("skip-through actions carry a resume token index")
            }
            Some((super::RecoveryFieldActionKind::BoundaryResync, _, _)) => {
                unreachable!("boundary resync actions are produced only after a field failure")
            }
            Some((super::RecoveryFieldActionKind::Resume, item, Some(resume_token_index))) => {
                advance_to_location(input, resume_token_index);
                if let Some(item) = item {
                    #[cfg(any(test, feature = "fixture-test-support"))]
                    input.state().record_accepted_recovery_emission(
                        rule,
                        field_index,
                        None,
                        super::ParserRecoveryEmissionSite::PreFieldPrefix,
                        &item,
                    );
                    prefix.push(jbotci_tree::RecoveryError::new(item));
                }
            }
            Some((super::RecoveryFieldActionKind::Resume, _, None)) => {
                unreachable!("resume recovery actions carry a resume token index")
            }
            None => {}
        }
        let parse_checkpoint = input.save();
        let parse_start_location = ParserInput::cursor_location(parse_checkpoint.cursor().inner());
        #[cfg(any(test, feature = "fixture-test-support"))]
        let step_depth = input
            .state()
            .push_active_struct_field_step(rule, field_index, None);
        let parsed_value = input.parse(&parser);
        #[cfg(any(test, feature = "fixture-test-support"))]
        input.state().truncate_active_struct_field_steps(step_depth);
        let value = match parsed_value {
            Ok(value) => value,
            Err(error) => {
                if !input.state().boundary_resync_catches_field_failure(
                    instance,
                    field_index,
                    parse_start_location,
                ) {
                    #[cfg(any(test, feature = "fixture-test-support"))]
                    {
                        input
                            .state()
                            .truncate_accepted_rule_occurrences(occurrence_start);
                        input
                            .state()
                            .truncate_accepted_recovery_emissions(emission_start);
                    }
                    return Err(error);
                }
                input.rewind(parse_checkpoint);
                let action = input
                    .state()
                    .boundary_resync_field_action_after_failure(
                        instance,
                        field_index,
                        parse_start_location,
                    )
                    .into_parts();
                match action {
                    (
                        super::RecoveryFieldActionKind::BoundaryResync,
                        Some(item),
                        Some(resume_token_index),
                    ) => {
                        advance_to_location(input, resume_token_index);
                        #[cfg(any(test, feature = "fixture-test-support"))]
                        input.state().record_accepted_recovery_emission(
                            rule,
                            field_index,
                            O::replacement_sequence_index(),
                            super::ParserRecoveryEmissionSite::PayloadReplacement,
                            &item,
                        );
                        return Ok((
                            jbotci_tree::RecoveredField::from_parts(
                                prefix,
                                O::from_recovery_item(item),
                            ),
                            None,
                        ));
                    }
                    (super::RecoveryFieldActionKind::Resume, item, Some(resume_token_index)) => {
                        advance_to_location(input, resume_token_index);
                        if let Some(item) = item {
                            #[cfg(any(test, feature = "fixture-test-support"))]
                            input.state().record_accepted_recovery_emission(
                                rule,
                                field_index,
                                None,
                                super::ParserRecoveryEmissionSite::PreFieldPrefix,
                                &item,
                            );
                            prefix.push(jbotci_tree::RecoveryError::new(item));
                        }
                        #[cfg(any(test, feature = "fixture-test-support"))]
                        let retry_depth =
                            input
                                .state()
                                .push_active_struct_field_step(rule, field_index, None);
                        let retry_res = input.parse(&parser);
                        #[cfg(any(test, feature = "fixture-test-support"))]
                        input
                            .state()
                            .truncate_active_struct_field_steps(retry_depth);
                        match retry_res {
                            Ok(retried) => retried,
                            Err(retry_err) => {
                                #[cfg(any(test, feature = "fixture-test-support"))]
                                {
                                    input
                                        .state()
                                        .truncate_accepted_rule_occurrences(occurrence_start);
                                    input
                                        .state()
                                        .truncate_accepted_recovery_emissions(emission_start);
                                }
                                return Err(retry_err);
                            }
                        }
                    }
                    (super::RecoveryFieldActionKind::BoundaryResync, None, _) => {
                        unreachable!("boundary resync of a failed field carries a skipped item")
                    }
                    (
                        super::RecoveryFieldActionKind::Abandon
                        | super::RecoveryFieldActionKind::SkipThrough,
                        _,
                        _,
                    ) => {
                        unreachable!("failed-field boundary recovery never returns local abandon")
                    }
                    (super::RecoveryFieldActionKind::BoundaryResync, _, None) => {
                        unreachable!("boundary resync actions carry a resume token index")
                    }
                    (super::RecoveryFieldActionKind::Resume, _, None) => {
                        unreachable!("resume recovery actions carry a resume token index")
                    }
                }
            }
        };
        let location = ParserInput::cursor_location(input.cursor().inner());
        input.state().record_recovery_checkpoint(
            instance,
            location,
            field_index,
            RecoveryCheckpointKind::Trailing,
        );
        let trailing_item = if let Some((item, resume_token_index)) = input
            .state()
            .trailing_recovery_field_action(instance, field_index, location)
        {
            advance_to_location(input, resume_token_index);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().record_accepted_recovery_emission(
                rule,
                field_index,
                None,
                super::ParserRecoveryEmissionSite::AfterFieldTrailing,
                &item,
            );
            Some(item)
        } else {
            None
        };
        Ok((
            jbotci_tree::RecoveredField::from_parts(prefix, value),
            trailing_item,
        ))
    })
    .boxed()
}

#[requires(!rule.is_empty())]
#[requires(min_count <= 1)]
#[ensures(true)]
pub(crate) fn recovered_greedy_many_field_parser<'tokens, O, P>(
    rule: &'static str,
    field_index: usize,
    min_count: usize,
    recovery_boundary: bool,
    parser: P,
) -> BoxedParser<'tokens, Vec<O>>
where
    O: RecoveredSyntaxSlot + 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        #[cfg(any(test, feature = "fixture-test-support"))]
        let occurrence_start = input.state().accepted_rule_occurrence_count();
        #[cfg(any(test, feature = "fixture-test-support"))]
        let emission_start = input.state().accepted_recovery_emission_count();
        let mut values = Vec::new();
        loop {
            let checkpoint = input.save();
            let start_location = ParserInput::cursor_location(checkpoint.cursor().inner());
            let instance = input
                .state()
                .recovery_rule_instance(rule, start_location);
            input.state().record_recovery_checkpoint(
                instance,
                start_location,
                field_index,
                RecoveryCheckpointKind::FieldStart,
            );
            let action = input.state().recovery_field_action(
                instance,
                field_index,
                start_location,
                values.len() >= min_count,
            );
            match action.map(super::RecoveryFieldAction::into_parts) {
                Some((super::RecoveryFieldActionKind::Abandon, item, _resume_token_index)) => {
                    if let Some(item) = item {
                        #[cfg(any(test, feature = "fixture-test-support"))]
                        input.state().record_accepted_recovery_emission(
                            rule,
                            field_index,
                            Some(values.len()),
                            super::ParserRecoveryEmissionSite::PayloadReplacement,
                            &item,
                        );
                        values.push(O::from_recovery_item(item));
                    }
                    if values.len() >= min_count {
                        break;
                    }
                }
                Some((
                    super::RecoveryFieldActionKind::SkipThrough,
                    _,
                    Some(resume_token_index),
                )) => {
                    let item = skip_through(input, resume_token_index);
                    #[cfg(any(test, feature = "fixture-test-support"))]
                    input.state().record_accepted_recovery_emission(
                        rule,
                        field_index,
                        Some(values.len()),
                        super::ParserRecoveryEmissionSite::PayloadReplacement,
                        &item,
                    );
                    values.push(O::from_recovery_item(item));
                    if values.len() >= min_count {
                        break;
                    }
                }
                Some((super::RecoveryFieldActionKind::SkipThrough, _, None)) => {
                    unreachable!("skip-through actions carry a resume token index")
                }
                Some((super::RecoveryFieldActionKind::BoundaryResync, _, _)) => {
                    unreachable!(
                        "boundary resync actions are produced only after a repetition item failure"
                    )
                }
                Some((super::RecoveryFieldActionKind::Resume, item, Some(resume_token_index))) => {
                    advance_to_location(input, resume_token_index);
                    if let Some(item) = item {
                        #[cfg(any(test, feature = "fixture-test-support"))]
                        input.state().record_accepted_recovery_emission(
                            rule,
                            field_index,
                            Some(values.len()),
                            super::ParserRecoveryEmissionSite::PayloadReplacement,
                            &item,
                        );
                        values.push(O::from_recovery_item(item));
                    }
                    continue;
                }
                Some((super::RecoveryFieldActionKind::Resume, _, None)) => {
                    unreachable!("resume recovery actions carry a resume token index")
                }
                None => {}
            }

            #[cfg(any(test, feature = "fixture-test-support"))]
            let step_depth =
                input
                    .state()
                    .push_active_struct_field_step(rule, field_index, Some(values.len()));
            let parsed_elem = input.parse(&parser);
            #[cfg(any(test, feature = "fixture-test-support"))]
            input.state().truncate_active_struct_field_steps(step_depth);

            match parsed_elem {
                Ok(output) => {
                    let end_location = ParserInput::cursor_location(input.cursor().inner());
                    // A recovered required field can build an item without consuming a token.
                    // Recovery-state advance counts as progress, just as in the other recovered
                    // repetition helpers. A success with neither cursor advance nor recovery-state
                    // advance is still an empty accept.
                    if end_location == start_location {
                        let end_checkpoint = input.save();
                        if !end_checkpoint.recovery_state_changed_since(&checkpoint) {
                            debug_assert!(
                                false,
                                "generated repetition parser accepted empty input"
                            );
                            input.rewind(checkpoint);
                            break;
                        }
                    }
                    if recovery_boundary {
                        input
                            .state()
                            .record_completed_recovery_boundary(start_location);
                    }
                    values.push(output);
                }
                Err(error) => {
                    input.rewind(checkpoint);
                    if input.state().boundary_resync_catches_field_failure(
                        instance,
                        field_index,
                        start_location,
                    ) {
                        let action = input
                            .state()
                            .boundary_resync_field_action_after_failure(
                                instance,
                                field_index,
                                start_location,
                            )
                            .into_parts();
                        match action {
                            (
                                super::RecoveryFieldActionKind::BoundaryResync,
                                Some(item),
                                Some(resume_token_index),
                            ) => {
                                advance_to_location(input, resume_token_index);
                                #[cfg(any(test, feature = "fixture-test-support"))]
                                input.state().record_accepted_recovery_emission(
                                    rule,
                                    field_index,
                                    Some(values.len()),
                                    super::ParserRecoveryEmissionSite::PayloadReplacement,
                                    &item,
                                );
                                values.push(O::from_recovery_item(item));
                                break;
                            }
                            (
                                super::RecoveryFieldActionKind::Resume,
                                Some(item),
                                Some(resume_token_index),
                            ) => {
                                advance_to_location(input, resume_token_index);
                                #[cfg(any(test, feature = "fixture-test-support"))]
                                input.state().record_accepted_recovery_emission(
                                    rule,
                                    field_index,
                                    Some(values.len()),
                                    super::ParserRecoveryEmissionSite::PayloadReplacement,
                                    &item,
                                );
                                values.push(O::from_recovery_item(item));
                                continue;
                            }
                            (
                                super::RecoveryFieldActionKind::BoundaryResync
                                | super::RecoveryFieldActionKind::Resume,
                                None,
                                _,
                            ) => {
                                unreachable!(
                                    "boundary resync of a failed repetition item carries a skipped item"
                                )
                            }
                            (
                                super::RecoveryFieldActionKind::Abandon
                                | super::RecoveryFieldActionKind::SkipThrough,
                                _,
                                _,
                            ) => {
                                unreachable!(
                                    "failed repetition boundary recovery never returns local abandon"
                                )
                            }
                            (super::RecoveryFieldActionKind::BoundaryResync, _, None) => {
                                unreachable!(
                                    "boundary resync actions carry a resume token index"
                                )
                            }
                            (super::RecoveryFieldActionKind::Resume, _, None) => {
                                unreachable!("resume recovery actions carry a resume token index")
                            }
                        }
                    }
                    let action = input.state().recovery_field_action_at_natural_stop(
                        instance,
                        field_index,
                        start_location,
                        values.len() >= min_count,
                    );
                    match action.map(super::RecoveryFieldAction::into_parts) {
                        Some((super::RecoveryFieldActionKind::Abandon, item, _)) => {
                            if let Some(item) = item {
                                #[cfg(any(test, feature = "fixture-test-support"))]
                                input.state().record_accepted_recovery_emission(
                                    rule,
                                    field_index,
                                    Some(values.len()),
                                    super::ParserRecoveryEmissionSite::PayloadReplacement,
                                    &item,
                                );
                                values.push(O::from_recovery_item(item));
                            }
                            if values.len() >= min_count {
                                break;
                            }
                        }
                        Some((
                            super::RecoveryFieldActionKind::SkipThrough,
                            _,
                            Some(resume_token_index),
                        )) => {
                            let item = skip_through(input, resume_token_index);
                            #[cfg(any(test, feature = "fixture-test-support"))]
                            input.state().record_accepted_recovery_emission(
                                rule,
                                field_index,
                                Some(values.len()),
                                super::ParserRecoveryEmissionSite::PayloadReplacement,
                                &item,
                            );
                            values.push(O::from_recovery_item(item));
                            if values.len() >= min_count {
                                break;
                            }
                        }
                        Some((super::RecoveryFieldActionKind::SkipThrough, _, None)) => {
                            unreachable!("skip-through actions carry a resume token index")
                        }
                        Some((
                            super::RecoveryFieldActionKind::Resume,
                            item,
                            Some(resume_token_index),
                        )) => {
                            advance_to_location(input, resume_token_index);
                            if let Some(item) = item {
                                #[cfg(any(test, feature = "fixture-test-support"))]
                                input.state().record_accepted_recovery_emission(
                                    rule,
                                    field_index,
                                    Some(values.len()),
                                    super::ParserRecoveryEmissionSite::PayloadReplacement,
                                    &item,
                                );
                                values.push(O::from_recovery_item(item));
                            }
                            continue;
                        }
                        Some((super::RecoveryFieldActionKind::BoundaryResync, _, _)) => {
                            unreachable!(
                                "boundary resync actions are produced only after a repetition item failure"
                            )
                        }
                        Some((super::RecoveryFieldActionKind::Resume, _, None)) => {
                            unreachable!("resume recovery actions carry a resume token index")
                        }
                        None => {}
                    }
                    if values.len() >= min_count {
                        input.state().record_diagnostic_candidate(error);
                        break;
                    }
                    #[cfg(any(test, feature = "fixture-test-support"))]
                    {
                        input
                            .state()
                            .truncate_accepted_rule_occurrences(occurrence_start);
                        input
                            .state()
                            .truncate_accepted_recovery_emissions(emission_start);
                    }
                    return Err(error);
                }
            }
        }
        if values.len() < min_count {
            #[cfg(any(test, feature = "fixture-test-support"))]
            {
                input
                    .state()
                    .truncate_accepted_rule_occurrences(occurrence_start);
                input
                    .state()
                    .truncate_accepted_recovery_emissions(emission_start);
            }
            return Err(expected_found_named_at_current(input, rule.to_owned()));
        }
        Ok(values)
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn recovered_free_modifier_list_parser<'tokens, F>(
    free_modifier: BoxedParser<'tokens, F>,
) -> BoxedParser<'tokens, Vec<jbotci_tree::Recovered<F, crate::tree::SyntaxRecoveryItem>>>
where
    F: 'tokens,
{
    strict_free_modifier_list_parser(free_modifier)
        .map(|free_modifiers| {
            free_modifiers
                .into_iter()
                .map(jbotci_tree::Recovered::valid)
                .collect()
        })
        .boxed()
}

#[contract_trait]
pub(crate) trait SyntaxFirstWord {
    #[requires(true)]
    #[ensures(true)]
    fn first_word(&self) -> Option<&Token>;
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn strict_cll_prohibited_free_modifier_list_parser<'tokens, F, P>(
    free_modifier: P,
) -> impl Parser<'tokens, Vec<F>> + Clone
where
    F: SyntaxFirstWord + 'tokens,
    P: Parser<'tokens, F> + Clone + 'tokens,
{
    strict_greedy_many_parser_without_diagnostics(free_modifier.map_with(
        |free_modifier, extra: &mut MapExtra<'tokens, '_>| {
            if let Some(anchor) = free_modifier.first_word() {
                extra.state().warn(
                    ExperimentalConstruct::CllProhibitedFreeModifierPlacement,
                    anchor,
                );
            }
            free_modifier
        },
    ))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn recovered_cll_prohibited_free_modifier_list_parser<'tokens, F>(
    free_modifier: BoxedParser<'tokens, F>,
) -> BoxedParser<'tokens, Vec<jbotci_tree::Recovered<F, crate::tree::SyntaxRecoveryItem>>>
where
    F: SyntaxFirstWord + 'tokens,
{
    strict_cll_prohibited_free_modifier_list_parser(free_modifier)
        .map(|free_modifiers| {
            free_modifiers
                .into_iter()
                .map(jbotci_tree::Recovered::valid)
                .collect()
        })
        .boxed()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn with_free_modifier_list<'tokens, O, F, P, L>(
    inner: P,
    free_modifier_list: L,
) -> impl Parser<'tokens, WithFreeModifiers<O, F>> + Clone
where
    O: 'tokens,
    F: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
    L: Parser<'tokens, Vec<F>> + Clone + 'tokens,
{
    custom::<_, _>(
        #[inline(always)]
        move |input| {
            let value = input.parse(&inner)?;
            let free_modifiers = input.parse(&free_modifier_list)?;
            Ok(WithFreeModifiers::new(value, free_modifiers))
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn not_next_selmaho<'tokens>(selmaho: Selmaho) -> BoxedParser<'tokens, ()> {
    custom::<_, _>(move |input| {
        let checkpoint = input.save();
        match input.next() {
            Some(token) if token.is_selmaho(selmaho) => {
                input.rewind(checkpoint);
                Err(expected_found_named_at_current(
                    input,
                    format!("not {}", selmaho.name()),
                ))
            }
            _ => {
                input.rewind(checkpoint);
                Ok(())
            }
        }
    })
    .boxed()
}

/// The expectation that a failing positive probe (`lookahead`, or the guard of `followed_by`)
/// reports when the probed construct has no label of its own and the probe failed after its
/// first token. Generated code passes the rule or alias label instead where there is one.
pub(crate) const POSITIVE_PREDICATE_LABEL: &str = "positive predicate";

/// Parses `inner` where `guard` matches right after it, without consuming what `guard`
/// matched. The guard is a probe (see `lookahead`): if it fails, the failure is reported at the
/// position after `inner` (see `failed_probe_error`), with `guard_construct`, the label of the
/// construct that `guard` tests, if it has one.
#[requires(guard_construct.is_none_or(|label| !label.is_empty()))]
#[ensures(true)]
pub(crate) fn followed_by<'tokens, O, GO, G, P>(
    inner: P,
    guard: G,
    guard_construct: Option<&'static str>,
) -> BoxedParser<'tokens, O>
where
    O: 'tokens,
    GO: 'tokens,
    G: Parser<'tokens, GO> + Clone + 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        let before = input.save();
        let value = match input.parse(&inner) {
            Ok(value) => value,
            Err(error) => {
                input.rewind(before);
                return Err(error);
            }
        };
        match input.probe(&guard) {
            Ok(_) => Ok(value),
            Err(failure) => {
                let error = failed_probe_error(input, failure, guard_construct);
                input.rewind(before);
                Err(error)
            }
        }
    })
    .boxed()
}

#[requires(!expected.is_empty())]
#[ensures(true)]
pub(crate) fn complete_before_selmaho<'tokens, O, P>(
    inner: P,
    selmaho: Selmaho,
    expected: &'static str,
) -> BoxedParser<'tokens, O>
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    complete_before_boundary(inner, expected, move |token| {
        token.is_some_and(|token| token.is_selmaho(selmaho))
    })
}

#[requires(!expected.is_empty())]
#[ensures(true)]
fn complete_before_boundary<'tokens, O, P, B>(
    inner: P,
    expected: &'static str,
    is_boundary: B,
) -> BoxedParser<'tokens, O>
where
    O: 'tokens,
    B: Fn(Option<&Token>) -> bool + Clone + 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        let before = input.save();
        let start_location = ParserInput::cursor_location(before.cursor().inner());
        let diagnostic_snapshot = input.state().diagnostic_checkpoint();
        match input.parse(&inner) {
            Ok(value) => {
                let after_inner = input.save();
                let next = input.next();
                let at_boundary = is_boundary(next.as_ref());
                input.rewind(after_inner);
                if at_boundary {
                    Ok(value)
                } else {
                    input.rewind(before);
                    input.state().restore_diagnostics(diagnostic_snapshot);
                    Err(expected_found_at_current(input, expected))
                }
            }
            Err(error) => {
                input.rewind(before);
                input
                    .state()
                    .restore_diagnostics_preserving_location(diagnostic_snapshot, start_location);
                if error.failure_location() == start_location {
                    Err(error)
                } else {
                    Err(expected_found_at_current(input, expected))
                }
            }
        }
    })
    .boxed()
}

#[requires(!expected.is_empty())]
#[ensures(true)]
fn expected_found_at_current<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    expected: &'static str,
) -> SyntaxParseError<'tokens> {
    expected_found_named_at_current(input, expected.to_owned())
}

#[requires(!expected.is_empty())]
#[ensures(true)]
fn expected_found_named_at_current<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    expected: String,
) -> SyntaxParseError<'tokens> {
    expected_found_tokens_at_current(input, vec![new!(SyntaxExpectedToken::Named(expected))])
}

#[requires(!expected.is_empty())]
#[ensures(true)]
fn expected_found_tokens_at_current<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    expected: Vec<SyntaxExpectedToken>,
) -> SyntaxParseError<'tokens> {
    let position = input.position();
    let checkpoint = input.save();
    let cursor = input.cursor();
    let found = input
        .next()
        .map(|token| new!(SyntaxFound::Token(token)))
        .unwrap_or_else(|| new!(SyntaxFound::EndOfInput));
    let span = input.span_since(&cursor);
    let site = FailureSite::new(position, input.position());
    input.rewind(checkpoint);
    SyntaxParseError::expected_found(span, expected, found).at_site(site)
}

/// Succeeds where `parser` matches, without consuming input. Nothing that `parser` collects on
/// the way outlives the probe; see `InputRef::probe`.
///
/// Where `parser` does not match, the failure is reported at the probe position (see
/// `failed_probe_error`), with `construct`, the label of the construct that `parser` tests, if
/// it has one. The error of `parser` itself never reaches the caller: it can point far past
/// the probe position, at input that the probe only looked at.
#[requires(construct.is_none_or(|label| !label.is_empty()))]
#[ensures(true)]
pub(crate) fn lookahead<'tokens, O, P>(
    parser: P,
    construct: Option<&'static str>,
) -> BoxedParser<'tokens, O>
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| match input.probe(&parser) {
        Ok(success) => Ok(success.value),
        Err(failure) => Err(failed_probe_error(input, failure, construct)),
    })
    .boxed()
}

/// The error of a positive probe that failed at the current position.
///
/// If the probed parser failed at the probe position, the error holds the expectations that
/// the parser's alternatives tried there: the tokens that can start the construct here, as
/// the parser itself decides them. If the parser consumed the token at the probe position and
/// failed further in, those expectations were dropped when the furthest failure won the
/// merge, so the error is an expectation of the construct label, or of the positive-predicate
/// label for a construct without one.
///
/// A construct label is applied as a labelled rule applies its label to a failure at its own
/// start, so a probe of a rule or alias that is a diagnostic context reports that construct,
/// as the probed rule itself would if it failed where the probe started.
#[requires(construct.is_none_or(|label| !label.is_empty()))]
#[ensures(
    ParserInput::cursor_location(input.cursor().inner())
        == old(ParserInput::cursor_location(input.cursor().inner()))
)]
fn failed_probe_error<'tokens>(
    input: &mut InputRef<'tokens, '_>,
    failure: ProbeFailure<'tokens>,
    construct: Option<&'static str>,
) -> SyntaxParseError<'tokens> {
    match failure {
        ProbeFailure::AtProbePosition(failure) => failure.into_report(construct),
        ProbeFailure::FurtherIn => {
            let label = construct.unwrap_or(POSITIVE_PREDICATE_LABEL);
            let mut error = expected_found_named_at_current(input, label.to_owned());
            LabelError::label_with(&mut error, label);
            error
        }
    }
}

/// What a probe found at the current position: the next token, or the end of input.
#[requires(true)]
#[ensures(
    ParserInput::cursor_location(input.cursor().inner())
        == old(ParserInput::cursor_location(input.cursor().inner()))
)]
fn found_at_current(input: &mut InputRef<'_, '_>) -> SyntaxFound {
    let checkpoint = input.save();
    let found = input
        .next()
        .map(|token| new!(SyntaxFound::Token(token)))
        .unwrap_or_else(|| new!(SyntaxFound::EndOfInput));
    input.rewind(checkpoint);
    found
}

thread_local! {
    /// The generated-rule stack captured at the most recent traced `reject_output` entry.
    ///
    /// Debug-trace plumbing only: a classifier's `rejects` method is handed a completed
    /// candidate and nothing else, so this is where it reads the consumer that invoked it.
    static OUTPUT_REJECTION_SITE: std::cell::RefCell<Vec<&'static str>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether any classifier trace that reads the consumer site is switched on.
///
/// The seam costs a snapshot of `&'static str` rule names per refinement, so it is off unless one
/// of the traces below is asking for it. A new classifier trace joins this disjunction.
#[requires(true)]
#[ensures(true)]
fn classifier_site_tracing_enabled() -> bool {
    crate::grammar::sumti_operand_tier::trace_enabled()
        || crate::grammar::description_leading::trace_enabled()
}

/// Collects the source extent a recovered candidate covers, recovery items included.
///
/// The endpoints are one field rather than two so that "seen nothing yet" cannot be spelled
/// half-way; every combination of the single field is a valid state.
#[invariant(true)]
struct RecoveredSourceExtentProbe {
    extent: Option<(usize, usize)>,
}

impl RecoveredSourceExtentProbe {
    #[requires(byte_start <= byte_end)]
    #[ensures(self.extent.is_some())]
    fn observe(&mut self, byte_start: usize, byte_end: usize) {
        self.extent = Some(self.extent.map_or((byte_start, byte_end), |(start, end)| {
            (start.min(byte_start), end.max(byte_end))
        }));
    }
}

impl<'tree> jbotci_tree::TreeVisitor<'tree> for RecoveredSourceExtentProbe {
    type Node = super::generated_model::recovered::NodeRef<'tree>;
    type Atom = super::generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let super::generated_model::recovered::AtomRef::Token(token) = atom;
        for span in token.source_spans() {
            self.observe(span.byte_start, span.byte_end);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error<E: jbotci_tree::RecoveryItemState + serde::Serialize>(
        &mut self,
        item: &'tree E,
    ) {
        let mut observed = Vec::new();
        item.visit_source_spans(&mut |span| observed.push((span.byte_start, span.byte_end)));
        for (byte_start, byte_end) in observed {
            self.observe(byte_start, byte_end);
        }
    }
}

/// The source extent a recovered candidate covers, recovery items included.
///
/// Trace support for the classifier traces in this crate: a rejected candidate is rewound and
/// leaves no trace of the input it covered, so the extent has to be read off the candidate while
/// the classifier still holds it.
#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
pub(crate) fn recovered_source_extent(
    node: &impl super::generated_model::recovered::TreeNode,
) -> Option<(usize, usize)> {
    let mut probe = RecoveredSourceExtentProbe { extent: None };
    super::generated_model::recovered::TreeNode::visit_in_order(node, &mut probe);
    probe.extent
}

#[requires(true)]
#[ensures(true)]
fn publish_output_rejection_site(frames: &[crate::grammar::SyntaxRuleFrame]) {
    OUTPUT_REJECTION_SITE.with_borrow_mut(|site| {
        site.clear();
        site.extend(frames.iter().map(crate::grammar::SyntaxRuleFrame::rule));
    });
}

/// The generated-rule stack, outermost first, at the classifier call now running.
///
/// Empty unless a classifier trace is switched on; see
/// [`crate::grammar::sumti_operand_tier::trace_enabled`].
#[requires(true)]
#[ensures(true)]
pub(crate) fn output_rejection_site<T>(read: impl FnOnce(&[&'static str]) -> T) -> T {
    OUTPUT_REJECTION_SITE.with_borrow(|site| read(site))
}

/// A typed refinement that can reject an otherwise successful parser output.
#[contract_trait]
pub(crate) trait OutputRejection<O> {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn rejected_name(&self) -> &'static str;

    #[requires(true)]
    #[ensures(true)]
    fn rejects(&self, value: &O) -> bool;

    /// Refine against the actual parse axis when ownership depends on dialect.
    /// Existing structural refinements remain independent of that context.
    #[requires(true)]
    #[ensures(true)]
    fn rejects_in_dialect(&self, value: &O, _dialect: SyntaxGrammarDialect) -> bool {
        self.rejects(value)
    }
}

/// Rejects a completed typed match and rewinds all state to the route's start.
#[requires(true)]
#[ensures(true)]
pub(crate) fn reject_output<'tokens, O, P, R>(inner: P, rejection: R) -> BoxedParser<'tokens, O>
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
    R: OutputRejection<O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| {
        let before = input.save();
        let diagnostic_snapshot = input.state().diagnostic_checkpoint();
        let value = match input.parse(&inner) {
            Ok(value) => value,
            Err(error) => {
                input.rewind(before);
                return Err(error);
            }
        };
        // The classifier sees only the completed candidate, never the parser state, so a
        // classifier that traces its own answers cannot say WHICH consumer invoked it. Publishing
        // the active rule stack here is the seam that answers that; it costs a snapshot of
        // `&'static str` names and runs only while such a trace is switched on.
        if classifier_site_tracing_enabled() {
            publish_output_rejection_site(input.state().active_syntax_rules());
        }
        let dialect = input.state().syntax_grammar_env().dialect;
        if !rejection.rejects_in_dialect(&value, dialect) {
            return Ok(value);
        }
        input.rewind(before);
        input.state().restore_diagnostics(diagnostic_snapshot);
        Err(expected_found_named_at_current(
            input,
            format!("not {}", rejection.rejected_name()),
        ))
    })
    .boxed()
}

/// Succeeds where `parser` does not match, without consuming input. Nothing that `parser`
/// collects on the way outlives the probe; see `InputRef::probe`.
///
/// Where `parser` matches, the failure covers what `parser` matched and names the token at
/// the probe position as the one found. It has no expectation: the refused construct is not
/// something to write, and no token is known to be the one to write instead.
#[requires(true)]
#[ensures(true)]
pub(crate) fn not<'tokens, O, P>(parser: P) -> BoxedParser<'tokens, ()>
where
    O: 'tokens,
    P: Parser<'tokens, O> + Clone + 'tokens,
{
    custom::<_, _>(move |input| match input.probe(&parser) {
        Ok(success) => Err(SyntaxParseError::unexpected_found(
            success.span,
            found_at_current(input),
        )
        .at_site(FailureSite::new(input.position(), success.end_location))),
        Err(_) => Ok(()),
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn word_category<'tokens>(category: SyntaxWordCategory) -> BoxedParser<'tokens, Token> {
    if category == SyntaxWordCategory::ReplacementQuote {
        return token_matching(
            "replacement quote",
            category.trace_label(),
            vec![
                new!(SyntaxExpectedToken::Cmavo(Cmavo::Lohai)),
                new!(SyntaxExpectedToken::Cmavo(Cmavo::Sahai)),
                new!(SyntaxExpectedToken::Cmavo(Cmavo::Lehai)),
            ],
            move |token, _state| token_matches_word_category(token, category),
        )
        .map_with(|token, extra: &mut MapExtra<'tokens, '_>| {
            super::replacement::warn_markers(&token, extra.state());
            token
        })
        .boxed();
    }
    token_matching_with_experimental_context(
        category.display_name(),
        category.trace_label(),
        vec![new!(SyntaxExpectedToken::WordCategory(category))],
        word_category_experimental_context(category),
        move |token, _state| token_matches_word_category(token, category),
    )
}

#[requires(true)]
#[ensures(true)]
fn word_category_experimental_context(category: SyntaxWordCategory) -> ExperimentalCmavoContext {
    match category {
        SyntaxWordCategory::ProSumti => ExperimentalCmavoContext::Selmaho(Selmaho::Koha),
        SyntaxWordCategory::LetterWord => ExperimentalCmavoContext::Selmaho(Selmaho::By),
        _ => ExperimentalCmavoContext::Label(category.display_name()),
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn quote_marker<'tokens>(marker: Cmavo) -> BoxedParser<'tokens, Token> {
    token_matching(
        "quote marker",
        cmavo_trace_label(marker),
        vec![new!(SyntaxExpectedToken::Cmavo(marker))],
        move |token, _state| token.quote_marker_cmavo() == Some(marker),
    )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn tanru_unit_relation_word<'tokens>() -> BoxedParser<'tokens, Token> {
    let categories = tanru_unit_relation_word_categories();
    let brivla = token_matching(
        categories.selbri_word.display_name(),
        categories.selbri_word.trace_label(),
        vec![new!(SyntaxExpectedToken::WordCategory(
            categories.selbri_word,
        ))],
        move |token, _state| is_brivla_relation_word(token),
    );
    // `word_category` supplies the cmevla label and the cmevla predicate.
    // The warning stays here because only this alternative is experimental.
    let cbm_cmevla =
        word_category(categories.cmevla).map_with(|word, extra: &mut MapExtra<'tokens, '_>| {
            extra.state().warn(
                ExperimentalConstruct::ExperimentalCbmCmevlaSelbriWord,
                &word,
            );
            word
        });
    let with_cbm = brivla.clone().or(cbm_cmevla);
    // Without the CBM feature, a cmevla is not a selbri word, so its alternative is not tried
    // at all: a failed feature gate would add a "CBM feature" expectation that a reader cannot
    // satisfy (see `choice_feature_cons`).
    custom::<_, _>(move |input| {
        if input
            .state()
            .syntax_grammar_env()
            .dialect
            .features
            .contains(DialectFeature::Cbm)
        {
            input.parse(&with_cbm)
        } else {
            input.parse(&brivla)
        }
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn text_leading_cmevla_word<'tokens>() -> BoxedParser<'tokens, Token> {
    custom::<_, _>(move |input| {
        let checkpoint = input.save();
        if input
            .state()
            .syntax_grammar_env()
            .dialect
            .features
            .contains(DialectFeature::Cbm)
        {
            input.rewind(checkpoint);
            return Err(expected_found_at_current(input, "non-CBM leading CMEVLA"));
        }

        let is_continuation_sentinel = input.next_is_continuation_sentinel();
        match input.next() {
            Some(word) if !is_continuation_sentinel && is_cmevla_word(&word) => Ok(word),
            Some(_) | None => {
                input.rewind(checkpoint);
                Err(expected_found_tokens_at_current(
                    input,
                    vec![new!(SyntaxExpectedToken::WordCategory(
                        SyntaxWordCategory::Cmevla,
                    ))],
                ))
            }
        }
    })
    .boxed()
}

#[requires(true)]
#[ensures(true)]
fn token_matches_word_category(token: &Token, category: SyntaxWordCategory) -> bool {
    match category {
        SyntaxWordCategory::Brivla => is_brivla_relation_word(token),
        SyntaxWordCategory::Cmevla => is_cmevla_word(token),
        SyntaxWordCategory::SelbriWord => is_relation_word(token),
        SyntaxWordCategory::ProSumti => is_koha_argument(token),
        SyntaxWordCategory::LetterWord => is_letter_word(token),
        SyntaxWordCategory::Quote => token_is_compound_quote(token),
        SyntaxWordCategory::ReplacementQuote => matches!(
            token.core_word().as_data(),
            bityzba::data!(jbotci_morphology::WordLike::ReplacementQuote { .. })
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn token_is_compound_quote(token: &Token) -> bool {
    matches!(
        token.core_word().as_data(),
        bityzba::data!(jbotci_morphology::WordLike::QuotedWord { .. })
            | bityzba::data!(jbotci_morphology::WordLike::SelmahoQuotedWord { .. })
            | bityzba::data!(jbotci_morphology::WordLike::DelimitedWordQuote { .. })
            | bityzba::data!(jbotci_morphology::WordLike::DelimitedNonLojbanQuote { .. })
            | bityzba::data!(jbotci_morphology::WordLike::QuotedWords { .. })
    )
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use bityzba::requires;
    use jbotci_diagnostics::{
        TraceEventKind, TraceLevel, TraceOptions, TracePhase, TraceReplayOutcome,
    };
    use jbotci_morphology::segment_words_with_modifiers;

    use super::{
        super::{
            ParserInput, ParserState, SyntaxMemoRuleEntry,
            parser_core::{Input, Parser, SimpleSpan, custom, empty as parser_empty},
            reset_rule_enter_returns, syntax_tokens, take_rule_enter_returns,
            tokens::spanned_tokens,
        },
        RuleEntry, rule_enter, rule_wrapper, tanru_unit_relation_word,
    };
    use crate::{ParseOptions, SyntaxWordCategory};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rule_enter_marks_prepopulated_in_progress_key() {
        // #1168: public parses cannot reach `AlreadyInProgress` because the
        // grammar has no zero-consumption cycle, so drive `rule_enter`
        // directly with a pre-populated in-progress key and verify the
        // emitted `InProgress` event's rule, label, span, and outcome.
        let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let spanned = spanned_tokens(&tokens);
        let eoi_offset = spanned.last().map_or(0, |token| token.span.end);
        let eoi = SimpleSpan::from(eoi_offset..eoi_offset);
        let expected_byte = spanned[1].span.start;
        assert!(
            expected_byte > 0,
            "second token starts at a nonzero byte offset"
        );

        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let mut state = ParserState::new(&tokens, &traced_options);

        reset_rule_enter_returns();
        let driver = custom::<_, _>(|input| {
            // Advance past "mi" so the replayed span is at a nonzero offset.
            let first = input.next();
            assert!(first.is_some());
            let location = ParserInput::cursor_location(input.cursor().inner());
            assert_eq!(location, super::TokenLocation::at_index(1, tokens.len()));

            input.state().begin_syntax_memo_rule_frame();
            let memo_context = input.state().syntax_memo_context();
            assert_eq!(
                input.state().enter_syntax_memo_rule(
                    "example_rule",
                    location,
                    memo_context.clone()
                ),
                SyntaxMemoRuleEntry::Entered
            );

            let entry = rule_enter(
                input,
                "example_rule",
                Some("example_construct"),
                TypeId::of::<()>(),
            );
            assert!(
                matches!(entry, RuleEntry::Fail(_)),
                "an already-in-progress key must return RuleEntry::Fail"
            );

            input
                .state()
                .exit_syntax_memo_rule("example_rule", location, memo_context);
            input.state().finish_syntax_memo_rule_frame();
            Ok(())
        });
        let _ = driver.parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state);

        let records = take_rule_enter_returns();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].rule, "example_rule");
        assert_eq!(records[0].label, "example_construct");
        assert_eq!(records[0].byte_start, expected_byte);
        assert_eq!(records[0].byte_end, expected_byte);
        assert_eq!(records[0].outcome, TraceReplayOutcome::InProgress);

        let trace = state
            .finish()
            .trace
            .expect("the traced state reports its events");
        assert_eq!(
            trace.events.len(),
            1,
            "rule_enter must emit exactly one event for the in-progress key"
        );
        let event = &trace.events[0];
        assert_eq!(event.kind, TraceEventKind::ConstructReplayed);
        assert_eq!(event.label, "example_construct");
        let event_replay = event
            .replay
            .as_ref()
            .expect("a replayed event carries its replay");
        assert_eq!(event_replay.rule, "example_rule");
        assert_eq!(event_replay.outcome, TraceReplayOutcome::InProgress);
        assert_eq!(event.byte_start, expected_byte);
        assert_eq!(event.byte_end, expected_byte);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn contextless_rule_emits_no_construct_or_replay_events() {
        // #1168: a rule with no construct label emits no construct events
        // when it runs, so a memo replay of it must emit none either. The
        // wrapper is invoked twice at one location; the second call replays
        // the first call's memoized success.
        let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let spanned = spanned_tokens(&tokens);
        let eoi_offset = spanned.last().map_or(0, |token| token.span.end);
        let eoi = SimpleSpan::from(eoi_offset..eoi_offset);
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let mut state = ParserState::new(&tokens, &traced_options);
        reset_rule_enter_returns();
        let driver = custom::<_, _>(|input| {
            let first = rule_wrapper("contextless_example", None, parser_empty());
            let second = rule_wrapper("contextless_example", None, parser_empty());
            assert!(input.parse(&first).is_ok(), "first call runs the body");
            assert!(input.parse(&second).is_ok(), "second call replays it");
            Ok(())
        });
        let _ = driver.parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state);
        assert!(
            take_rule_enter_returns().is_empty(),
            "no early return is recorded for a construct-less rule"
        );
        let trace = state
            .finish()
            .trace
            .expect("the traced state reports its events");
        assert!(
            trace.events.is_empty(),
            "no construct or replay events for a construct-less rule: {:?}",
            trace.events
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tanru_unit_relation_word_records_its_own_category_label() {
        // A swap of the two category fields makes the brivla parser record
        // the cmevla label, or the cmevla parser record the selbri-word label.
        // The registry stores the labels as a set, so this parse is the check.
        let selbri_label = SyntaxWordCategory::SelbriWord.trace_label();
        let cmevla_label = SyntaxWordCategory::Cmevla.trace_label();
        assert_ne!(selbri_label, cmevla_label);

        let brivla_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Primitives,
            None,
            TracePhase::Syntax,
            100,
        ));
        let brivla_label = relation_word_success_label("klama", &brivla_options);
        assert_eq!(brivla_label, selbri_label);
        assert_ne!(brivla_label, cmevla_label);

        let dialect = jbotci_dialect::parse_dialect_definition("(+CBM)").expect("CBM dialect");
        let cmevla_options = ParseOptions::default()
            .with_dialect_definition(&dialect)
            .with_trace_options(TraceOptions::enabled(
                TraceLevel::Primitives,
                None,
                TracePhase::Syntax,
                100,
            ));
        let recorded = relation_word_success_label(".alis.", &cmevla_options);
        assert_eq!(recorded, cmevla_label);
        assert_ne!(recorded, selbri_label);
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn relation_word_success_label(source: &str, options: &ParseOptions) -> String {
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let spanned = spanned_tokens(&tokens);
        assert_eq!(spanned.len(), 1, "{source} is one token");
        let end = spanned[0].span.end;
        let eoi = SimpleSpan::from(end..end);
        let mut state = ParserState::new(&tokens, options);
        let parsed = tanru_unit_relation_word()
            .parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state)
            .into_result();
        assert!(parsed.is_ok(), "{source} matches a relation word");
        let trace = state
            .finish()
            .trace
            .expect("the traced parse reports events");
        let mut labels = trace
            .events
            .iter()
            .filter(|event| event.kind == TraceEventKind::TerminalSuccess)
            .map(|event| event.label.as_str());
        let label = labels
            .next()
            .expect("the matching alternative records one success")
            .to_owned();
        assert!(
            labels.next().is_none(),
            "{source} records one terminal success"
        );
        label
    }
}
