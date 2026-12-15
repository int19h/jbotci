//! Renderers return [`OutputError::Interrupted`] when the flag is set.
//!
//! Bracket, tree, and morphology-bracket rendering of a real sentence finish
//! too quickly for a delayed flag to be a reliable stop. Each format is
//! rendered twice. A clear flag returns a document. A flag set before the
//! call returns the interrupted error and no document. Removing the load
//! makes the second call return the document.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{CancellationSource, assert_exit_check};
use jbotci_morphology::segment_words_with_modifiers;
use jbotci_syntax::parse_syntax_tree;

use crate::budget::ByteLimit;
use crate::{
    BracketRenderOptions, OutputError, TextLayout, TreeRenderOptions,
    pretty_generated_model_brackets_with_limit, pretty_generated_model_text_with_limit,
    pretty_generated_model_tree_with_limit, pretty_morphology_brackets_with_limit,
    pretty_morphology_tree_with_limit, pretty_recovered_morphology_brackets_with_limit,
    pretty_recovered_morphology_raw_with_limit, pretty_recovered_morphology_tree_with_limit,
    pretty_recovered_syntax_brackets_with_limit, pretty_recovered_syntax_text_with_limit,
    pretty_valsi_brackets_with_limit,
};

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_stops_bracket_tree_and_morphology_rendering() {
    let text = "lo prenu cu broda i ".repeat(12);
    let words = segment_words_with_modifiers(&text).expect("valid morphology");
    let parse = parse_syntax_tree(&words).expect("valid syntax");
    let limit = ByteLimit::new(2_000_000).expect("positive limit");
    let source = CancellationSource::new();
    source.cancel();
    let token = source.token();
    let clear = jbotci_interrupt::CancellationToken::never();

    let brackets = pretty_generated_model_brackets_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        BracketRenderOptions::default(),
        limit,
        &clear,
    )
    .expect("clear flag renders brackets");
    assert!(!brackets.is_empty());
    let stopped = pretty_generated_model_brackets_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        BracketRenderOptions::default(),
        limit,
        &token,
    );
    assert!(matches!(stopped, Err(OutputError::Interrupted)));

    let plain = pretty_generated_model_text_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        TextLayout::Plain,
        BracketRenderOptions::default(),
        limit,
        &clear,
    )
    .expect("clear flag renders plain text");
    assert!(!plain.is_empty());
    let stopped = pretty_generated_model_text_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        TextLayout::Plain,
        BracketRenderOptions::default(),
        limit,
        &token,
    );
    assert!(matches!(stopped, Err(OutputError::Interrupted)));

    let tree = pretty_generated_model_tree_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        TreeRenderOptions::default(),
        limit,
        &clear,
    )
    .expect("clear flag renders a tree");
    assert!(!tree.is_empty());
    let stopped = pretty_generated_model_tree_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        TreeRenderOptions::default(),
        limit,
        &token,
    );
    assert!(matches!(stopped, Err(OutputError::Interrupted)));

    let morphology = pretty_morphology_brackets_with_limit(
        &words,
        &text,
        BracketRenderOptions::default(),
        limit,
        &clear,
    )
    .expect("clear flag renders morphology brackets");
    assert!(!morphology.is_empty());
    let stopped = pretty_morphology_brackets_with_limit(
        &words,
        &text,
        BracketRenderOptions::default(),
        limit,
        &token,
    );
    assert!(matches!(stopped, Err(OutputError::Interrupted)));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pre_cancelled_empty_renderers_return_interrupted() {
    let source = CancellationSource::new();
    source.cancel();
    let token = source.token();
    let recovered = jbotci_morphology::segment_words_with_modifiers_recovered("");
    assert!(recovered.errors.is_empty());
    assert_eq!(
        pretty_morphology_brackets_with_limit(
            &[],
            "",
            BracketRenderOptions::default(),
            ByteLimit::new(8).unwrap(),
            &token,
        ),
        Err(OutputError::Interrupted)
    );
    assert_eq!(
        pretty_valsi_brackets_with_limit(
            &[],
            BracketRenderOptions::default(),
            ByteLimit::new(8).unwrap(),
            &token,
        ),
        Err(OutputError::Interrupted)
    );
    assert_eq!(
        pretty_recovered_morphology_brackets_with_limit(
            &recovered,
            "",
            BracketRenderOptions::default(),
            ByteLimit::new(8).unwrap(),
            &token,
        ),
        Err(OutputError::Interrupted)
    );
}

#[requires(true)]
#[ensures(true)]
fn is_interrupted(error: &OutputError) -> bool {
    matches!(error, OutputError::Interrupted)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_inside_each_renderer() {
    let text = "mi klama le zarci";
    let words = segment_words_with_modifiers(text).expect("morphology");
    let parse = parse_syntax_tree(&words).expect("syntax");
    let bad = "mi klama le ???";
    let bad_words = segment_words_with_modifiers(bad).expect("bad morphology");
    let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
        &bad_words,
        bad,
        &jbotci_syntax::ParseOptions::default(),
    )
    .expect("an uninterrupted recovered parse returns a tree");
    assert!(
        !recovered.errors.is_empty(),
        "the recovered-bracket path must use a tree the post-walk load sees"
    );
    let limit = ByteLimit::new(2_000_000).expect("positive limit");
    let morphology_words = segment_words_with_modifiers("mi klama").expect("morphology");
    let broken = "mi @@@ do";
    let broken_words = jbotci_morphology::segment_words_with_modifiers_recovered(broken);
    assert!(
        !broken_words.errors.is_empty(),
        "recovered morphology rendering must see an error, not the plain path"
    );

    let morphology = assert_exit_check(
        |token| {
            pretty_morphology_brackets_with_limit(
                &words,
                text,
                BracketRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!morphology.is_empty());

    let brackets = assert_exit_check(
        |token| {
            pretty_generated_model_brackets_with_limit(
                parse.parse_tree.as_ref(),
                text,
                BracketRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!brackets.is_empty());

    let tree = assert_exit_check(
        |token| {
            pretty_generated_model_tree_with_limit(
                parse.parse_tree.as_ref(),
                text,
                TreeRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!tree.is_empty());

    let recovered_brackets = assert_exit_check(
        |token| {
            pretty_recovered_syntax_brackets_with_limit(
                &recovered,
                bad,
                BracketRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!recovered_brackets.is_empty());

    let recovered_plain = assert_exit_check(
        |token| {
            pretty_recovered_syntax_text_with_limit(
                &recovered,
                bad,
                TextLayout::Plain,
                BracketRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!recovered_plain.is_empty());

    let morphology_tree = assert_exit_check(
        |token| {
            pretty_morphology_tree_with_limit(
                &morphology_words,
                "mi klama",
                TreeRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!morphology_tree.is_empty());

    let recovered_morphology_brackets = assert_exit_check(
        |token| {
            pretty_recovered_morphology_brackets_with_limit(
                &broken_words,
                broken,
                BracketRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!recovered_morphology_brackets.is_empty());

    let recovered_morphology_tree = assert_exit_check(
        |token| {
            pretty_recovered_morphology_tree_with_limit(
                &broken_words,
                broken,
                TreeRenderOptions::default(),
                limit,
                token,
            )
        },
        is_interrupted,
    );
    assert!(!recovered_morphology_tree.is_empty());

    let recovered_morphology_raw = assert_exit_check(
        |token| {
            pretty_recovered_morphology_raw_with_limit(&broken_words, broken, None, limit, token)
        },
        is_interrupted,
    );
    assert!(!recovered_morphology_raw.is_empty());
}

/// Cancellation inside each rendering stage, through the public roots.
///
/// The stage observer cancels the real source inside a named stage of
/// each renderer. Each case asserts that the trigger fired, that a work
/// checkpoint in that stage saw the root flag, and that the renderer
/// returned its interrupted result instead of a finished document.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_inside_each_renderer() {
    let text = "lo prenu cu broda i ".repeat(24);
    let words = segment_words_with_modifiers(&text).expect("valid morphology");
    let valsi_units = jbotci_morphology::analyze_valsi(&text)
        .into_data()
        .result
        .into_data()
        .words;
    assert!(!valsi_units.is_empty());
    let parse = parse_syntax_tree(&words).expect("valid syntax");
    let limit = ByteLimit::new(2_000_000).expect("positive limit");

    let bad = "mi klama le ??? ".repeat(24);
    let bad_words = segment_words_with_modifiers(&bad).expect("bad morphology");
    let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
        &bad_words,
        &bad,
        &jbotci_syntax::ParseOptions::default(),
    )
    .expect("an uninterrupted recovered parse returns a tree");
    assert!(!recovered.errors.is_empty());

    let tree_refs = TreeRenderOptions {
        show_refs: true,
        ..TreeRenderOptions::default()
    };

    type Render<'a> =
        dyn Fn(&jbotci_interrupt::CancellationToken) -> Result<String, OutputError> + 'a;
    let cases: Vec<(&str, &str, Box<Render>)> = vec![
        (
            "generated brackets sexpr-build",
            "output.sexpr-build",
            Box::new(|t| {
                pretty_generated_model_brackets_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "generated brackets document-build",
            "output.document-build",
            Box::new(|t| {
                pretty_generated_model_brackets_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "generated brackets write",
            "output.write",
            Box::new(|t| {
                pretty_generated_model_brackets_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "generated text document-build",
            "output.document-build",
            Box::new(|t| {
                pretty_generated_model_text_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    TextLayout::Plain,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "generated text write",
            "output.write",
            Box::new(|t| {
                pretty_generated_model_text_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    TextLayout::Plain,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "morphology brackets word-loop",
            "output.word-loop",
            Box::new(|t| {
                pretty_morphology_brackets_with_limit(
                    &words,
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "valsi brackets word-loop",
            "output.word-loop",
            Box::new(|t| {
                pretty_valsi_brackets_with_limit(
                    &valsi_units,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "generated tree render",
            "output.tree-render",
            Box::new(|t| {
                pretty_generated_model_tree_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    TreeRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "generated tree analysis",
            "semantics.index",
            Box::new(|t| {
                pretty_generated_model_tree_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    tree_refs,
                    limit,
                    t,
                )
            }),
        ),
        (
            "recovered syntax document-build",
            "output.document-build",
            Box::new(|t| {
                pretty_recovered_syntax_brackets_with_limit(
                    &recovered,
                    &bad,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
        (
            "recovered syntax write",
            "output.write",
            Box::new(|t| {
                pretty_recovered_syntax_text_with_limit(
                    &recovered,
                    &bad,
                    TextLayout::Plain,
                    BracketRenderOptions::default(),
                    limit,
                    t,
                )
            }),
        ),
    ];

    for (name, stage_name, render) in &cases {
        for after_first_clear in [false, true] {
            let stage = jbotci_interrupt::CancellationStage::new(stage_name);
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let stopped = render(&token);
            assert!(observer.trigger_fired(), "{name}: trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "{name}: work must see the root flag"
            );
            assert!(
                matches!(stopped, Err(OutputError::Interrupted)),
                "{name}: must return the interrupted result"
            );
        }
    }
    // The raw renderer has no stage instrumentation: it formats an
    // already-built list under a byte budget, so its exit check in the
    // late-trip test above remains its proof.
}
