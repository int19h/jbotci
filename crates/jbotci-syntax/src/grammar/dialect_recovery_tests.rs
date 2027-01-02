use std::ops::Range;

use jbotci_dialect::{DialectDefinition, parse_dialect_definition};
use jbotci_morphology::{
    MorphologyOptions, WordLikeData, segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_tree::{FieldRef, RecoveryItemKind};

use super::*;
use crate::SyntaxErrorKind;

const D: &str = "((ko'oi -> lo ku))";
const D2: &str = "((ko'oi -> ke'oi) (ke'oi -> lo ku))";
const DB: &str = "((ko'oi -> lo ba'e ku))";
const DD: &str = "((ko'oi -> lo ku lo ku))";
const DN: &str = "((ko'oi -> lo nu mi viska lo ku kei ku))";
const DESCRIPTION: &str = "descriptor_with_gadri_sumti";

#[invariant(true)]
struct Case {
    source: &'static str,
    dialect: Option<&'static str>,
    tokens: &'static [(&'static str, Range<usize>)],
    ku_locations: &'static [usize],
}

const CASES: &[Case] = &[
    Case {
        source: "mi viska ko'oi",
        dialect: Some(D),
        tokens: &[("mi", 0..2), ("viska", 3..8), ("lo", 9..14), ("ku", 9..14)],
        ku_locations: &[3],
    },
    Case {
        source: "mi viska lo ku",
        dialect: None,
        tokens: &[("mi", 0..2), ("viska", 3..8), ("lo", 9..11), ("ku", 12..14)],
        ku_locations: &[3],
    },
    Case {
        source: "mi viska ba'e ko'oi",
        dialect: Some(D),
        tokens: &[
            ("mi", 0..2),
            ("viska", 3..8),
            ("ba'e lo", 9..19),
            ("ku", 14..19),
        ],
        ku_locations: &[3],
    },
    Case {
        source: "ko'oi cu klama",
        dialect: Some(D),
        tokens: &[("lo", 0..5), ("ku", 0..5), ("cu", 6..8), ("klama", 9..14)],
        ku_locations: &[1],
    },
    Case {
        source: "mi viska ko'oi .i do klama",
        dialect: Some(D),
        tokens: &[
            ("mi", 0..2),
            ("viska", 3..8),
            ("lo", 9..14),
            ("ku", 9..14),
            ("i", 16..17),
            ("do", 18..20),
            ("klama", 21..26),
        ],
        ku_locations: &[3],
    },
    Case {
        source: "mi viska ko'oi ba'e do",
        dialect: Some(D),
        tokens: &[
            ("mi", 0..2),
            ("viska", 3..8),
            ("lo", 9..14),
            ("ku", 9..14),
            ("ba'e do", 15..22),
        ],
        ku_locations: &[3],
    },
    Case {
        source: "mi viska ko'oi",
        dialect: Some(DB),
        tokens: &[
            ("mi", 0..2),
            ("viska", 3..8),
            ("lo", 9..14),
            ("ba'e ku", 9..14),
        ],
        ku_locations: &[3],
    },
    Case {
        source: "mi viska ko'oi",
        dialect: Some(D2),
        tokens: &[("mi", 0..2), ("viska", 3..8), ("lo", 9..14), ("ku", 9..14)],
        ku_locations: &[3],
    },
    Case {
        source: "mi viska ko'oi",
        dialect: Some(DD),
        tokens: &[
            ("mi", 0..2),
            ("viska", 3..8),
            ("lo", 9..14),
            ("ku", 9..14),
            ("lo", 9..14),
            ("ku", 9..14),
        ],
        ku_locations: &[3, 5],
    },
    Case {
        source: "mi cusku ko'oi",
        dialect: Some(DN),
        tokens: &[
            ("mi", 0..2),
            ("cusku", 3..8),
            ("lo", 9..14),
            ("nu", 9..14),
            ("mi", 9..14),
            ("viska", 9..14),
            ("lo", 9..14),
            ("ku", 9..14),
            ("kei", 9..14),
            ("ku", 9..14),
        ],
        ku_locations: &[7],
    },
    Case {
        source: "mi cusku zo ko'oi",
        dialect: Some(D),
        tokens: &[("mi", 0..2), ("cusku", 3..8), ("zo ko'oi", 9..17)],
        ku_locations: &[],
    },
    Case {
        source: "mi cusku lu mi viska ko'oi li'u",
        dialect: Some(D),
        tokens: &[
            ("mi", 0..2),
            ("cusku", 3..8),
            ("lu", 9..11),
            ("mi", 12..14),
            ("viska", 15..20),
            ("lo", 21..26),
            ("ku", 21..26),
            ("li'u", 27..31),
        ],
        ku_locations: &[6],
    },
];

#[requires(true)]
#[ensures(true)]
fn prepare(case: &Case) -> (Vec<Token>, ParseOptions) {
    let dialect = case
        .dialect
        .map_or_else(DialectDefinition::baseline, |source| {
            parse_dialect_definition(source).expect("valid test dialect")
        });
    let options = issue_1180_test_options().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(
        case.source,
        &MorphologyOptions::default()
            .with_dialect_definition(&dialect)
            .with_cancellation(&options.cancellation),
        None,
    )
    .expect("valid test morphology");
    (syntax_tokens(&words), options)
}

#[requires(true)]
#[ensures(true)]
fn test_token_text(token: &Token) -> String {
    let mut text = String::new();
    if let data!(WithIndicators::Emphasized {
        bahe,
        extra_bahe,
        ..
    }) = token.as_indicators().as_data()
    {
        assert!(extra_bahe.is_empty());
        text.push_str(&bahe.canonical_phonemes());
        text.push(' ');
    }
    match token.core_word().as_data() {
        data!(WordLike::PlainWord(word)) => text.push_str(&word.canonical_phonemes()),
        data!(WordLike::QuotedWord { zo, word }) => {
            text.push_str(&zo.canonical_phonemes());
            text.push(' ');
            text.push_str(&word.canonical_phonemes());
        }
        word => panic!("unexpected token in test data: {word:?}"),
    }
    text
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_prepared_token_locations() {
    for case in CASES {
        let (tokens, _) = prepare(case);
        assert_eq!(tokens.len(), case.tokens.len(), "{}", case.source);
        for (token, (text, span)) in tokens.iter().zip(case.tokens) {
            assert_eq!(test_token_text(token), *text, "{}", case.source);
            assert_eq!(
                tokens::word_byte_range(token).as_ref(),
                Some(span),
                "{}",
                case.source
            );
        }
        for pair in tokens.windows(2) {
            assert!(!Token::ptr_eq(&pair[0], &pair[1]));
        }
    }
    assert_eq!(
        syntax_location_byte_offsets(&prepare(&CASES[0]).0),
        [0, 3, 9, 9, 14]
    );
    assert_eq!(
        syntax_location_byte_offsets(&prepare(&CASES[1]).0),
        [0, 3, 9, 12, 14]
    );
    assert_eq!(
        syntax_location_byte_offsets(&prepare(&CASES[2]).0),
        [0, 3, 9, 14, 19]
    );
}

#[invariant(true)]
struct RecoveryOrder<'a> {
    tokens: &'a [Token],
    fields: Vec<FieldRef>,
    events: Vec<RecoveryEvent>,
}

#[invariant(::Token(_) => true)]
#[invariant(::Missing => true)]
#[derive(Debug, PartialEq, Eq)]
enum RecoveryEvent {
    Token(usize),
    Missing {
        next_location: usize,
        error_index: usize,
        byte: usize,
    },
}

impl<'tree> TreeVisitor<'tree> for RecoveryOrder<'_> {
    type Node = generated_model::recovered::NodeRef<'tree>;
    type Atom = generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(self.fields.len() == old(self.fields.len()) + 1)]
    fn enter_field(&mut self, field: FieldRef) {
        self.fields.push(field);
    }

    #[requires(!self.fields.is_empty())]
    #[ensures(self.fields.len() + 1 == old(self.fields.len()))]
    fn exit_field(&mut self, field: FieldRef) {
        assert_eq!(self.fields.pop(), Some(field));
    }

    #[requires(true)]
    #[ensures(self.events.len() == old(self.events.len()) + 1)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let generated_model::recovered::AtomRef::Token(token) = atom;
        self.events.push(RecoveryEvent::Token(
            self.tokens
                .iter()
                .position(|prepared| Token::ptr_eq(prepared, token))
                .expect("tree token retains its prepared identity"),
        ));
    }

    #[requires(true)]
    #[ensures(self.events.len() == old(self.events.len()) + 1)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        assert_eq!(item.recovery_item_kind(), RecoveryItemKind::Missing);
        assert_eq!(
            self.fields.last().and_then(|field| field.name),
            Some("tail")
        );
        let next_location = self
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                RecoveryEvent::Token(location) => Some(location + 1),
                RecoveryEvent::Missing { .. } => None,
            })
            .expect("the description head precedes the missing tail");

        let error_index = item
            .recovery_error_index()
            .expect("missing item has an error index");
        let mut spans = Vec::new();
        item.visit_source_spans(&mut |span| spans.push(span.clone()));
        let [span] = spans.as_slice() else {
            panic!("expected one missing span, got {spans:?}")
        };
        assert_eq!(span.byte_start, span.byte_end);
        let expected = new!(SyntaxRecoveryItem::MissingRequiredField {
            error_index,
            span: Arc::new(span.clone()),
            expected: DESCRIPTION.to_owned(),
        });
        assert_eq!(
            serde_json::to_value(item).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        self.events.push(RecoveryEvent::Missing {
            next_location,
            error_index,
            byte: span.byte_start,
        });
    }
}

#[requires(true)]
#[ensures(true)]
fn assert_recovery(case: &Case) {
    let (tokens, options) = prepare(case);
    let strict = generated_model::parse_text(&tokens, &options);
    assert_eq!(strict.is_ok(), case.ku_locations.is_empty());
    let result = parse_generated_model_syntax_tokens_with_recovery_attempt(
        tokens.clone(),
        Some(&IndexedSource::borrowed(case.source)),
        &options,
    )
    .result;
    if case.ku_locations.is_empty() {
        assert!(matches!(
            result.as_data(),
            SyntaxRecoveryParseData::Valid { .. }
        ));
        return;
    }

    let SyntaxRecoveryParseData::Recovered { parse } = result.as_data() else {
        panic!("expected a recovered tree, got {result:?}");
    };
    assert_eq!(
        parse.errors.len(),
        case.ku_locations.len(),
        "{:?}",
        parse.errors
    );
    for (&location, error) in case.ku_locations.iter().zip(&parse.errors) {
        let SyntaxError::Parse {
            kind,
            byte_start,
            byte_end,
            ..
        } = error
        else {
            panic!("expected syntax failure, got {error:?}");
        };
        assert_eq!(
            (*kind, *byte_start..*byte_end),
            (
                SyntaxErrorKind::UnexpectedCmavo,
                case.tokens[location].1.clone()
            )
        );
    }

    let mut order = RecoveryOrder {
        tokens: &tokens,
        fields: Vec::new(),
        events: Vec::new(),
    };
    generated_model::recovered::TreeNode::visit_in_order(parse.parse_tree.as_ref(), &mut order);
    let mut expected = Vec::new();
    let mut failures = case.ku_locations.iter().enumerate().peekable();
    for location in 0..tokens.len() {
        if let Some(&(error_index, &next_location)) = failures.peek()
            && next_location == location
        {
            expected.push(RecoveryEvent::Missing {
                next_location,
                error_index,
                byte: case.tokens[location].1.start,
            });
            failures.next();
        }
        expected.push(RecoveryEvent::Token(location));
    }
    assert!(failures.next().is_none());
    assert_eq!(order.events, expected);
}

macro_rules! recovery_tests {
    ($($(#[$attribute:meta])* $name:ident => $index:literal),+ $(,)?) => {
        $(
            $(#[$attribute])*
            #[test]
            #[requires(true)]
            #[ensures(true)]
            fn $name() {
                assert_recovery(&CASES[$index]);
            }
        )+
    };
}

recovery_tests! {
    issue_1180_expanded_description => 0,
    issue_1180_explicit_description => 1,
    issue_1180_emphasized_head => 2,
    issue_1180_subject_description => 3,
    issue_1180_next_clause => 4,
    issue_1180_emphasized_next_argument => 5,
    issue_1180_emphasized_terminator => 6,
    issue_1180_sequential_expansion => 7,
    issue_1180_adjacent_descriptions => 8,
    issue_1180_nested_description => 9,
    issue_1180_opaque_quotation => 10,
    issue_1180_transparent_quotation => 11,
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_sibling_diagnostics_keep_only_the_furthest_location() {
    use super::location::{FailureSite, RuleInstance};
    use crate::{SyntaxExpectedToken, SyntaxExpectedTokenData};

    let (tokens, options) = prepare(&CASES[0]);
    let lo = TokenLocation::at_index(2, tokens.len());
    let ku = lo.next(tokens.len());
    let span = SimpleSpan::from(9..14);
    let failure = |at: TokenLocation, expected: &str| {
        SyntaxParseError::expected(
            span,
            vec![new!(SyntaxExpectedToken::Named(expected.to_owned()))],
        )
        .at_site(FailureSite::new(at, at.next(tokens.len())))
    };
    let earlier = failure(lo, "before lo");
    let later = failure(ku, "before ku");
    let mut state = ParserState::new_with_recovery_branches(&tokens, &options);

    state.push_syntax_rule(RuleInstance::new(DESCRIPTION, lo));
    state.record_diagnostic_candidate(earlier.clone());
    state.pop_syntax_rule();
    state.push_syntax_rule(RuleInstance::new(DESCRIPTION, ku));
    state.record_diagnostic_candidate(later.clone());
    state.pop_syntax_rule();

    let (at, ranks) = state.recovery_frame_ranks();
    assert_eq!(at, Some(ku));
    assert_eq!(ranks.len(), 1);
    assert_eq!(ranks[0].frame.instance.start, ku);

    let selected = tokens::select_located_syntax_error(vec![earlier], Some(later.clone()))
        .expect("one error at the later sibling");
    assert_eq!(selected.position(), Some(ku));
    assert_eq!(selected.expectations(), later.expectations());

    let alternative = failure(ku, "another expectation at ku");
    let both = tokens::select_located_syntax_error(vec![later], Some(alternative))
        .expect("one error at the common location");
    assert_eq!(both.position(), Some(ku));
    assert_eq!(both.expectations().len(), 2);

    let token_failure = failure(ku, "before ku");
    let zero_width_failure = token_failure.clone().at_site(FailureSite::new(ku, ku));
    let mut state = ParserState::new(&tokens, &options);
    state.record_diagnostic_candidate(zero_width_failure);
    state.record_diagnostic_candidate(token_failure.clone());
    assert_eq!(state.diagnostic_candidates_snapshot().len(), 1);
    assert_eq!(
        state.diagnostic_candidate().unwrap().site(),
        token_failure.site(),
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_sibling_checkpoints_and_memo_targets_keep_their_instances() {
    use super::location::RuleInstance;

    let (tokens, options) = prepare(&CASES[0]);
    let lo = TokenLocation::at_index(2, tokens.len());
    let ku = lo.next(tokens.len());
    let earlier = RuleInstance::new(DESCRIPTION, lo);
    let later = RuleInstance::new(DESCRIPTION, ku);
    let checkpoint = RecoveryCheckpoint::new(earlier, ku, 2, RecoveryCheckpointKind::FieldStart);
    let checkpoints = RecoveryCheckpointIndex::from_checkpoints(vec![checkpoint]);
    assert!(checkpoints.contains_local_exact_site(earlier, ku, ResumeTarget::Field { step: 2 }));
    assert!(!checkpoints.contains_local_exact_site(later, ku, ResumeTarget::Field { step: 2 }));

    let directives = [RecoveryDirective::new(
        later,
        ku,
        ku,
        ResumeTarget::Field { step: 2 },
        0,
        SyntaxError::NotImplemented,
    )];
    let mut session = SyntaxRecoveryMemoSession::new();
    let mut state = ParserState::new_with_recovery(
        &tokens,
        None,
        &options,
        &directives,
        session.begin_trial(SyntaxMemoGrade::Full),
        None,
        None,
    );
    assert!(!state.recovery_rule_parser_enabled(earlier));
    assert!(state.recovery_rule_parser_enabled(later));
    state.begin_syntax_memo_rule_frame();
    state.observe_syntax_rule(earlier);
    let (node, _) = state.current_syntax_memo_observations();
    let node = node.expect("an insensitive observation has a memo node");
    assert_eq!(
        state.syntax_rule_observation_latest_recovery_target_index(&node),
        None
    );
    let trial = state.recovery_trial.as_ref().unwrap();
    assert_eq!(trial.rule_target_last_indices.get(&earlier), None);
    assert_eq!(trial.rule_target_last_indices.get(&later), Some(&0));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_complete_before_boundary_relocates_a_failure_on_the_later_sibling() {
    use super::generated_runtime::complete_before_selmaho;
    use super::parser_core::{Input, Parser, custom};

    let (tokens, options) = prepare(&CASES[0]);
    let spanned = tokens::spanned_tokens(&tokens);
    let mut state = ParserState::new(&tokens, &options);
    let guard = complete_before_selmaho(
        tokens::cmavo(Cmavo::Lo).ignore_then(tokens::cmavo(Cmavo::Kei)),
        Selmaho::Ku,
        "description boundary",
    );
    let parser = custom(move |input| {
        input.next();
        input.next();
        input.parse(&guard)
    });
    let errors = parser
        .parse_with_state(
            spanned.as_slice().split_spanned(SimpleSpan::from(14..14)),
            &mut state,
        )
        .into_result()
        .expect_err("the inner probe fails on ku");
    assert_eq!(
        errors[0].position(),
        Some(TokenLocation::at_index(2, tokens.len()))
    );
    assert_eq!(
        errors[0].site().map(|site| site.extent_end),
        Some(TokenLocation::at_index(3, tokens.len())),
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_completion_reaches_the_same_cut_with_expansion() {
    let dialect = parse_dialect_definition(D).expect("valid test dialect");
    let morphology = MorphologyOptions::default().with_dialect_definition(&dialect);
    for (expanded, explicit) in [
        ("mi viska ko'oi", "mi viska lo ku"),
        ("mi viska ba'e ko'oi", "mi viska ba'e lo ku"),
        ("mi viska ko'oi ba'e", "mi viska lo ku ba'e"),
    ] {
        let options = issue_1180_test_options().with_dialect_definition(&dialect);
        let words =
            segment_words_with_modifiers_with_options_and_source_id(expanded, &morphology, None)
                .expect("valid expanded prefix morphology");
        let expanded = crate::expected_continuations(&words, &options)
            .expect("completion reaches the expanded cut");
        let words = jbotci_morphology::segment_words_with_modifiers(explicit)
            .expect("valid prefix morphology");
        let explicit = crate::expected_continuations(&words, &issue_1180_test_options())
            .expect("completion reaches the explicit cut");
        assert!(!explicit.is_empty());
        assert_eq!(expanded, explicit);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_memo_ranges_follow_failed_reads_instead_of_full_span_bytes() {
    use super::generated_runtime::{not, word_category};
    use super::parser_core::{Input, Parser, custom};

    let (tokens, options) = prepare(&CASES[0]);
    let spanned = tokens::spanned_tokens(&tokens);
    let lo = TokenLocation::at_index(2, tokens.len());
    let ku = lo.next(tokens.len());
    let mut state = ParserState::new(&tokens, &options);
    let parser = custom(|input| {
        input.next();
        input.next();
        input.parse(tokens::cmavo(Cmavo::Ku))
    });
    let errors = parser
        .parse_with_state(
            spanned.as_slice().split_spanned(SimpleSpan::from(14..14)),
            &mut state,
        )
        .into_result()
        .expect_err("lo does not match ku");
    let [error] = errors.as_slice() else {
        panic!("expected one terminal failure")
    };
    let site = error
        .site()
        .expect("the terminal failure recorded its read");
    assert_eq!((site.at, site.extent_end), (lo, ku));
    state.begin_syntax_memo_rule_frame();
    let context = state.syntax_memo_context();
    assert!(state.store_syntax_memo_failure(
        "terminal",
        lo,
        context,
        new!(Failure::Report(error.clone())),
        lo
    ));
    let memo = &state.syntax_failure_memo.reports()[&location::RuleInstance::new("terminal", lo)];
    assert_eq!(
        (memo.start_location, memo.end_location, memo.exit_location),
        (lo, ku, lo)
    );
    let abandoned = BoundaryAbandonedRange::new(lo, ku);
    assert!(abandoned.intersects(memo.start_location, memo.end_location));
    assert!(!abandoned.intersects(ku, ku));
    assert!(!abandoned.intersects(ku, ku.next(tokens.len())));
    state.finish_syntax_memo_rule_frame();

    let words = jbotci_morphology::segment_words_with_modifiers("mi viska do .e pu bo klama")
        .expect("valid guard input");
    let tokens = syntax_tokens(&words);
    let spanned = tokens::spanned_tokens(&tokens);
    let guard_start = TokenLocation::at_index(3, tokens.len());
    let guard_end = TokenLocation::at_index(7, tokens.len());
    assert!(tokens[guard_start.as_index()].is_cmavo(Cmavo::E));
    assert!(tokens[guard_end.as_index() - 1].core_word().is_brivla());
    let eof = spanned.last().unwrap().span.end;
    let mut state = ParserState::new(&tokens, &issue_1180_test_options());

    // This input takes the connective, tense, BO, and selbri branch of
    // term_loose_connection_guard. Inspect the refusal before report selection.
    let guard = not(tokens::cmavo(Cmavo::E)
        .then(tokens::cmavo(Cmavo::Pu))
        .then(tokens::cmavo(Cmavo::Bo))
        .then(word_category(crate::SyntaxWordCategory::SelbriWord)));
    let parser = custom(move |input| {
        input.next();
        input.next();
        input.next();
        input.parse(&guard)
    });
    let errors = parser
        .parse_with_state(
            spanned.as_slice().split_spanned(SimpleSpan::from(eof..eof)),
            &mut state,
        )
        .into_result()
        .expect_err("a matching negative guard refuses the continuation");
    let [error] = errors.as_slice() else {
        panic!("expected one guard refusal")
    };
    let site = error
        .site()
        .expect("the refusal recorded the matched input");
    assert_eq!((site.at, site.extent_end), (guard_start, guard_end));
    state.begin_syntax_memo_rule_frame();
    let context = state.syntax_memo_context();
    assert!(state.store_syntax_memo_failure(
        "guard",
        guard_start,
        context,
        new!(Failure::Report(error.clone())),
        guard_start
    ));
    let memo =
        &state.syntax_failure_memo.reports()[&location::RuleInstance::new("guard", guard_start)];
    assert_eq!(
        (memo.start_location, memo.end_location, memo.exit_location),
        (guard_start, guard_end, guard_start)
    );
    state.finish_syntax_memo_rule_frame();
}

#[invariant(true)]
#[derive(Debug, PartialEq, Eq)]
struct SelectedRecovery {
    directives: Vec<RecoveryDirective>,
    effective_failures: Vec<TokenLocation>,
}

thread_local! {
    static CAPTURE_SELECTION: Cell<bool> = const { Cell::new(false) };
    static RECOVERY_SELECTION: RefCell<Option<SelectedRecovery>> = const { RefCell::new(None) };
}

#[requires(directives.len() == effective_failures.len())]
#[ensures(true)]
pub(super) fn record_selected_recovery(
    directives: &[RecoveryDirective],
    effective_failures: &[TokenLocation],
) {
    if CAPTURE_SELECTION.get() {
        RECOVERY_SELECTION.with_borrow_mut(|selection| {
            assert!(selection.is_none());
            *selection = Some(SelectedRecovery {
                directives: directives.to_vec(),
                effective_failures: effective_failures.to_vec(),
            });
        });
    }
}

#[invariant(true)]
#[derive(Debug, PartialEq)]
struct ParserOutcome {
    strict_error: Option<SyntaxError>,
    tree: serde_json::Value,
    errors: Vec<SyntaxError>,
    warnings: Vec<SyntaxWarning>,
    recovery: Option<SelectedRecovery>,
}

#[requires(true)]
#[ensures(true)]
fn parser_outcome(
    source: &str,
    tokens: Vec<Token>,
    mut options: ParseOptions,
    trace: bool,
    memo_reuse: bool,
) -> ParserOutcome {
    if trace {
        options = options.with_trace_options(crate::TraceOptions::enabled(
            crate::TraceLevel::Top,
            None,
            crate::TracePhase::Syntax,
            100_000,
        ));
    }
    let entry = SyntaxParseEntry::Text;
    let tracked =
        generated_model::parse_entry_detailed_tracked_attempt(entry, &tokens, &options).into_data();
    let failure = match tracked.result {
        Ok(parsed) => {
            let result =
                valid_syntax_recovery_attempt(parsed, &tokens, &options, tracked.trace).result;
            let data!(SyntaxRecoveryParse::Valid { parse }) = result.into_data() else {
                panic!("strict success remains valid in the recovery path");
            };
            return ParserOutcome {
                strict_error: None,
                tree: serde_json::to_value(&parse.parse_tree).unwrap(),
                errors: Vec::new(),
                warnings: parse.warnings.clone(),
                recovery: None,
            };
        }
        Err(failure) => failure,
    };
    let strict_error = failure.public_error.clone();
    let recover = || {
        recover_after_strict_failure(
            entry,
            tokens,
            Some(&IndexedSource::borrowed(source)),
            &options,
            failure,
            tracked.trace,
            None,
            None,
        )
    };
    assert!(!CAPTURE_SELECTION.replace(true));
    let result = if memo_reuse {
        recover()
    } else {
        without_syntax_memo_lookups(recover)
    };
    CAPTURE_SELECTION.set(false);
    let recovery = RECOVERY_SELECTION.with_borrow_mut(Option::take);
    let data!(RecoveryParseOutcome::Recovered { parse, .. }) = result.into_data() else {
        panic!("recovery was interrupted");
    };
    ParserOutcome {
        strict_error: Some(strict_error),
        tree: serde_json::to_value(&parse.parse_tree).unwrap(),
        errors: parse.errors.clone(),
        warnings: parse.warnings.clone(),
        recovery,
    }
}

#[requires(true)]
#[ensures(true)]
fn dialect_parser_outcome(case: &Case, trace: bool) -> ParserOutcome {
    let (tokens, options) = prepare(case);
    let token_count = tokens.len();
    let outcome = parser_outcome(case.source, tokens, options, trace, true);
    if case.ku_locations.is_empty() {
        assert!(outcome.strict_error.is_none());
        assert!(outcome.recovery.is_none());
    } else {
        let recovery = outcome
            .recovery
            .as_ref()
            .expect("the driver selected directives");
        let expected_locations: Vec<_> = case
            .ku_locations
            .iter()
            .map(|&index| TokenLocation::at_index(index, token_count))
            .collect();
        assert_eq!(recovery.effective_failures, expected_locations);
        assert_eq!(recovery.directives.len(), case.ku_locations.len());
        for (directive, &ku_index) in recovery.directives.iter().zip(case.ku_locations) {
            assert_eq!(
                directive.instance,
                RuleInstance::new(
                    DESCRIPTION,
                    TokenLocation::at_index(ku_index - 1, token_count)
                ),
            );
            assert_eq!(
                directive.fail_token_index,
                TokenLocation::at_index(ku_index, token_count)
            );
        }
    }
    outcome
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_tracing_and_reachability_keep_the_same_recovery() {
    for case in CASES {
        let expected = dialect_parser_outcome(case, false);
        for trace in [false, true] {
            let measured = dialect_parser_outcome(case, trace);
            assert_eq!(measured, expected, "{} with trace {trace}", case.source);
            #[cfg(feature = "expensive_contracts")]
            for filter_enabled in [false, true] {
                let (measured, _) =
                    with_recovery_reachability_instrumentation(filter_enabled, || {
                        dialect_parser_outcome(case, trace)
                    });
                assert_eq!(
                    measured, expected,
                    "{} with filter {filter_enabled}",
                    case.source
                );
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_short_recovery_agrees_with_memo_lookups_disabled() {
    // All section 6 recovery cases hit the baseline time limit without memo lookups.
    // These controls reach the recovery driver and finish quickly on the baseline.
    for source in ["ku", "mi ku"] {
        let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
        let tokens = syntax_tokens(&words);
        let parse = |trace, memo_reuse| {
            parser_outcome(
                source,
                tokens.clone(),
                issue_1180_test_options(),
                trace,
                memo_reuse,
            )
        };
        let expected = parse(false, true);
        assert!(expected.strict_error.is_some());
        assert!(!expected.errors.is_empty());
        for trace in [false, true] {
            assert_eq!(parse(trace, false), expected, "{source}, trace {trace}");
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn issue_1180_natural_stop_can_follow_a_rule_start_at_the_same_byte() {
    let case = &CASES[8];
    let (tokens, options) = prepare(case);
    let [first_ku, second_ku] = case.ku_locations else {
        panic!("this expansion produces two descriptions");
    };
    let start = TokenLocation::at_index(*first_ku - 1, tokens.len());
    let stop = TokenLocation::at_index(*first_ku, tokens.len());
    let declared = TokenLocation::at_index(*second_ku - 1, tokens.len());
    let resume = TokenLocation::at_index(*second_ku, tokens.len());
    let instance = RuleInstance::new(DESCRIPTION, start);
    let directives = [RecoveryDirective::new(
        instance,
        declared,
        resume,
        ResumeTarget::Return,
        0,
        SyntaxError::NotImplemented,
    )
    .with_natural_stop_enabled()];
    let mut session = SyntaxRecoveryMemoSession::new();
    let mut state = ParserState::new_with_recovery(
        &tokens,
        Some(&IndexedSource::borrowed(case.source)),
        &options,
        &directives,
        session.begin_trial(SyntaxMemoGrade::Full),
        None,
        None,
    );
    assert_eq!(
        state.byte_offset_for_location(start),
        state.byte_offset_for_location(stop)
    );
    assert!(
        state
            .recovery_field_action_at_natural_stop(instance, 2, start, false)
            .is_none()
    );
    let (_, _, resumed_at) = state
        .recovery_field_action_at_natural_stop(instance, 2, stop, false)
        .expect("the cursor advanced to the first KU")
        .into_parts();
    assert_eq!(resumed_at, Some(resume));
    assert_eq!(
        state
            .recovery_trial
            .as_ref()
            .unwrap()
            .effective_fail_token_indices,
        [stop]
    );
}
