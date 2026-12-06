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

/// Trips inside each rendering stage, not only at the exit load.
///
/// Each renderer builds a document in one walk and writes it in a later
/// walk. A single early trip proves nothing about the later walk, so for
/// each renderer this test first counts the clear loads of a finished
/// render, asserts an input-scaled floor, and then trips early, in the
/// middle, and near the end of that counted range. A stage that stopped
/// getting the caller's flag would shrink the total below the floor or
/// let the trip inside it finish instead of stopping.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_mid_loop_trip_stops_inside_each_renderer() {
    let text = "lo prenu cu broda i ".repeat(24);
    let words = segment_words_with_modifiers(&text).expect("valid morphology");
    let valsi_units = jbotci_morphology::lex_words(
        &text,
        &jbotci_morphology::MorphologyOptions::default(),
        None,
    )
    .into_data()
    .result
    .expect("valid lexical segmentation");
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

    let broken = "mi @@@ do ".repeat(24);
    let broken_words = jbotci_morphology::segment_words_with_modifiers_recovered(&broken);
    assert!(!broken_words.errors.is_empty());

    let tree_refs = TreeRenderOptions {
        show_refs: true,
        ..TreeRenderOptions::default()
    };

    let renderers: Vec<(
        &str,
        Box<dyn Fn(&jbotci_interrupt::CancellationToken) -> Result<String, OutputError>>,
    )> = vec![
        (
            "generated brackets",
            Box::new(|token| {
                pretty_generated_model_brackets_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "generated plain text",
            Box::new(|token| {
                pretty_generated_model_text_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    TextLayout::Plain,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "generated tree",
            Box::new(|token| {
                pretty_generated_model_tree_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    TreeRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "generated tree with refs",
            Box::new(|token| {
                pretty_generated_model_tree_with_limit(
                    parse.parse_tree.as_ref(),
                    &text,
                    tree_refs,
                    limit,
                    token,
                )
            }),
        ),
        (
            "morphology brackets",
            Box::new(|token| {
                pretty_morphology_brackets_with_limit(
                    &words,
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "valsi brackets",
            Box::new(|token| {
                pretty_valsi_brackets_with_limit(
                    &valsi_units,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "morphology tree",
            Box::new(|token| {
                pretty_morphology_tree_with_limit(
                    &words,
                    &text,
                    TreeRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "recovered syntax brackets",
            Box::new(|token| {
                pretty_recovered_syntax_brackets_with_limit(
                    &recovered,
                    &bad,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "recovered syntax plain text",
            Box::new(|token| {
                pretty_recovered_syntax_text_with_limit(
                    &recovered,
                    &bad,
                    TextLayout::Plain,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "recovered morphology brackets",
            Box::new(|token| {
                pretty_recovered_morphology_brackets_with_limit(
                    &broken_words,
                    &broken,
                    BracketRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
        (
            "recovered morphology tree",
            Box::new(|token| {
                pretty_recovered_morphology_tree_with_limit(
                    &broken_words,
                    &broken,
                    TreeRenderOptions::default(),
                    limit,
                    token,
                )
            }),
        ),
    ];

    let mut loads_by_name: Vec<(&str, usize)> = Vec::new();
    for (name, render) in &renderers {
        let (counting, seen) = jbotci_interrupt::CancellationToken::counting();
        let finished = render(&counting).expect("clear flag renders");
        assert!(!finished.is_empty(), "{name} must render a document");
        let loads = seen.load(std::sync::atomic::Ordering::Relaxed);
        loads_by_name.push((name, loads));
        assert!(
            loads >= 30,
            "{name} over the repeated text must load the flag at least 30 times, saw {loads}"
        );
        for trip_at in [10, loads / 2, loads - 2] {
            let token = jbotci_interrupt::CancellationToken::trip_after_checks(trip_at);
            let stopped = render(&token);
            assert!(
                matches!(stopped, Err(OutputError::Interrupted)),
                "{name}: trip at load {trip_at} of {loads} must stop inside a rendering stage"
            );
        }
    }
    // The generated text path builds an s-expression in one walk and
    // renders it in a later walk. The full call must load the flag at
    // least the sum of the two stages measured one at a time; a stage
    // that dropped the flag would shrink the total below that sum.
    let (counting, seen) = jbotci_interrupt::CancellationToken::counting();
    let leaves = crate::budget::OutputBudget::new(limit);
    let sexpr = crate::brackets::generated_model_bracket_sexpr(
        parse.parse_tree.as_ref(),
        &text,
        BracketRenderOptions::default(),
        &leaves,
        &counting,
    )
    .expect("clear flag builds the s-expression");
    let build_loads = seen.load(std::sync::atomic::Ordering::Relaxed);
    let (doc_build_loads, write_loads) = crate::sexpr::render_stage_load_counts(
        &crate::sexpr::flatten(sexpr),
        TextLayout::Plain,
        BracketRenderOptions::default(),
        limit,
    );
    assert!(
        build_loads >= 30 && doc_build_loads >= 30 && write_loads >= 10,
        "each generated-text stage must load the flag many times: sexpr {build_loads}, document {doc_build_loads}, write {write_loads}"
    );
    let generated_text_loads = loads_by_name
        .iter()
        .find(|(name, _)| *name == "generated plain text")
        .map(|(_, loads)| *loads)
        .expect("the generated text renderer was measured");
    assert!(
        generated_text_loads + 2 >= build_loads + doc_build_loads + write_loads,
        "the full generated-text render must load the flag in every stage: total {generated_text_loads}, sexpr {build_loads}, document {doc_build_loads}, write {write_loads}"
    );
    // Trips inside the document-build and write stages of both generated
    // renderers, at counts taken from those stages' own measured loads.
    let (groups_doc_loads, groups_write_loads) = crate::sexpr::render_stage_load_counts(
        &crate::sexpr::flatten(
            crate::brackets::generated_model_bracket_sexpr(
                parse.parse_tree.as_ref(),
                &text,
                BracketRenderOptions::default(),
                &crate::budget::OutputBudget::new(limit),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("clear flag builds the brackets s-expression"),
        ),
        TextLayout::Groups,
        BracketRenderOptions::default(),
        limit,
    );
    let generated_brackets_loads = loads_by_name
        .iter()
        .find(|(name, _)| *name == "generated brackets")
        .map(|(_, loads)| *loads)
        .expect("the generated brackets renderer was measured");
    assert!(
        generated_brackets_loads + 2 >= build_loads + groups_doc_loads + groups_write_loads,
        "the full generated-brackets render must load the flag in every stage: total {generated_brackets_loads}, sexpr {build_loads}, document {groups_doc_loads}, write {groups_write_loads}"
    );
    for (name, trip_at) in [
        ("generated text document build", build_loads + 10),
        ("generated text write", build_loads + doc_build_loads + 10),
        ("generated brackets document build", build_loads + 10),
        (
            "generated brackets write",
            build_loads + groups_doc_loads + 10,
        ),
    ] {
        let token = jbotci_interrupt::CancellationToken::trip_after_checks(trip_at);
        let stopped = if name.contains("text") {
            pretty_generated_model_text_with_limit(
                parse.parse_tree.as_ref(),
                &text,
                TextLayout::Plain,
                BracketRenderOptions::default(),
                limit,
                &token,
            )
        } else {
            pretty_generated_model_brackets_with_limit(
                parse.parse_tree.as_ref(),
                &text,
                BracketRenderOptions::default(),
                limit,
                &token,
            )
        };
        assert!(
            matches!(stopped, Err(OutputError::Interrupted)),
            "{name}: trip at load {trip_at} must stop inside its stage"
        );
    }
    // The word-bracket renderers: one poll per word, then the same
    // document and write stages. Each stage is measured on its own, and
    // trips land inside the document and write stages of both renderers.
    for (name, stage_counts, total_loads) in [
        (
            "morphology brackets",
            crate::brackets::morphology_bracket_stage_load_counts(
                &words,
                BracketRenderOptions::default(),
                limit,
            ),
            loads_by_name
                .iter()
                .find(|(name, _)| *name == "morphology brackets")
                .map(|(_, loads)| *loads)
                .expect("the morphology brackets renderer was measured"),
        ),
        (
            "valsi brackets",
            crate::brackets::valsi_bracket_stage_load_counts(
                &valsi_units,
                BracketRenderOptions::default(),
                limit,
            ),
            loads_by_name
                .iter()
                .find(|(name, _)| *name == "valsi brackets")
                .map(|(_, loads)| *loads)
                .expect("the valsi brackets renderer was measured"),
        ),
    ] {
        let (word_loads, word_doc_loads, word_write_loads) = stage_counts;
        assert!(
            total_loads + 2 >= word_loads + word_doc_loads + word_write_loads,
            "{name} must load the flag in every stage: total {total_loads}, words {word_loads}, document {word_doc_loads}, write {word_write_loads}"
        );
        for trip_at in [word_loads + 10, word_loads + word_doc_loads + 10] {
            let token = jbotci_interrupt::CancellationToken::trip_after_checks(trip_at);
            let stopped = if name == "morphology brackets" {
                pretty_morphology_brackets_with_limit(
                    &words,
                    &text,
                    BracketRenderOptions::default(),
                    limit,
                    &token,
                )
            } else {
                pretty_valsi_brackets_with_limit(
                    &valsi_units,
                    BracketRenderOptions::default(),
                    limit,
                    &token,
                )
            };
            assert!(
                matches!(stopped, Err(OutputError::Interrupted)),
                "{name}: trip at load {trip_at} must stop inside its stage"
            );
        }
    }
    // The `show_refs` stage must add the reference-analysis loads on top
    // of the plain tree render; a tree renderer that dropped the flag for
    // that stage would lose them.
    let plain_tree_loads = loads_by_name
        .iter()
        .find(|(name, _)| *name == "generated tree")
        .map(|(_, loads)| *loads)
        .expect("the plain tree renderer was measured");
    let refs_tree_loads = loads_by_name
        .iter()
        .find(|(name, _)| *name == "generated tree with refs")
        .map(|(_, loads)| *loads)
        .expect("the refs tree renderer was measured");
    let (counting, seen) = jbotci_interrupt::CancellationToken::counting();
    let _ = jbotci_semantics::references::analyze_generated_references(
        parse.parse_tree.as_ref(),
        &counting,
    )
    .expect("clear flag analyzes for the tree");
    let analysis_loads = seen.load(std::sync::atomic::Ordering::Relaxed);
    assert!(
        refs_tree_loads >= plain_tree_loads + analysis_loads,
        "reference analysis must add its loads over the plain tree render: refs {refs_tree_loads}, plain {plain_tree_loads}, analysis {analysis_loads}"
    );
    // A trip inside the tree render itself, past every analysis load.
    let token = jbotci_interrupt::CancellationToken::trip_after_checks(analysis_loads + 10);
    let stopped = pretty_generated_model_tree_with_limit(
        parse.parse_tree.as_ref(),
        &text,
        tree_refs,
        limit,
        &token,
    );
    assert!(
        matches!(stopped, Err(OutputError::Interrupted)),
        "a trip at load {} must stop inside the tree render stage",
        analysis_loads + 10
    );
    // The raw renderer is not in this list. It formats an already-built
    // list under a byte budget and has only entry and exit loads by
    // design, so its exit check above is the right proof for it.
}
