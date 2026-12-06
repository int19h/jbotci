//! The web gentufa entry the server calls returns a typed interruption.
//!
//! A flag that is already set must not come back as a syntax or morphology
//! failure inside [`GentufaWebResult`]. The same sentence with a clear flag
//! still parses.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{CancellationSource, assert_exit_check};

use crate::{GentufaWebOptions, GentufaWebRequest, parse_gentufa_for_web_with_limits};

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_is_a_web_interruption_and_not_a_parse_error() {
    // `GentufaWebRequest` carries only the audited no-op invariant, so it has
    // no generated constructor.
    let request = GentufaWebRequest {
        text: "mi klama le zarci".to_owned(),
        options: GentufaWebOptions::default(),
    };
    let clear = parse_gentufa_for_web_with_limits(
        &request,
        None,
        &jbotci_interrupt::CancellationToken::never(),
    )
    .expect("a clear flag parses");
    assert!(!matches!(clear, crate::GentufaWebResult::Error(_)));

    let source = CancellationSource::new();
    source.cancel();
    let error = parse_gentufa_for_web_with_limits(&request, None, &source.token())
        .expect_err("a set flag must not return a page");
    assert!(error.is_interrupted());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_inside_web_svg_export() {
    use crate::{
        GentufaExportFormat, GentufaScript, GentufaSuccess, GentufaWebResult,
        render_gentufa_blocks_web_export_with_limits,
    };
    let request = GentufaWebRequest {
        text: "mi klama".to_owned(),
        options: GentufaWebOptions::default(),
    };
    let GentufaWebResult::Success(GentufaSuccess { blocks_layout, .. }) =
        parse_gentufa_for_web_with_limits(
            &request,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("parse")
    else {
        panic!("expected a layout");
    };
    let limits = bityzba::new!(jbotci_gentufa::GentufaRenderLimits {
        max_blocks: 64,
        max_columns: 64,
        max_pixels: 4_000_000,
        max_bytes: 4_000_000,
    });
    let svg = assert_exit_check(
        |token| {
            render_gentufa_blocks_web_export_with_limits(
                &blocks_layout,
                false,
                GentufaScript::Latin,
                GentufaExportFormat::Svg,
                Some(limits),
                token,
            )
        },
        |error| error.is_interrupted(),
    );
    assert!(svg.content_type.contains("svg"));
    let text = std::str::from_utf8(&svg.bytes).expect("svg export is utf-8");
    assert!(text.contains("<svg"));
}

/// Trips inside each stage of the web parse, through the public entry.
///
/// `parse_gentufa_for_web_with_limits` runs morphology, then syntax,
/// then (on the valid path) the blocks projection and the brackets
/// renderer, or (on the recovered path) the recovered brackets renderer.
/// Stage boundaries are measured with counting tokens on the in-crate
/// stage entries, and each trip lands past its stage boundary. A stage
/// that stopped getting the caller's flag would shrink the counted
/// total or let the trip inside it finish instead of stopping.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_mid_loop_trip_stops_inside_each_web_parse_stage() {
    use std::sync::atomic::Ordering;

    use crate::{analyze_gentufa_morphology_source, gentufa_syntax_for_web};

    let loads_of = |run: &dyn Fn(&jbotci_interrupt::CancellationToken)| -> usize {
        let (counting, seen) = jbotci_interrupt::CancellationToken::counting();
        run(&counting);
        seen.load(Ordering::Relaxed)
    };

    // Valid path: projection and brackets run after syntax.
    let text = "lo prenu cu broda i ".repeat(40);
    let request = GentufaWebRequest {
        text,
        options: GentufaWebOptions::default(),
    };
    let morphology_loads = loads_of(&|token| {
        let _ = analyze_gentufa_morphology_source(&request.text, &request.options, token);
    });
    let syntax_loads = loads_of(&|token| {
        let _ = gentufa_syntax_for_web(&request, token);
    });
    let total_loads = loads_of(&|token| {
        let _ = parse_gentufa_for_web_with_limits(&request, None, token);
    });
    // The stages after syntax are the blocks projection and then the
    // brackets renderer. Each is measured on its own, and the full parse
    // must load the flag at least the sum of all three stages.
    let stage_words =
        jbotci_morphology::segment_words_with_modifiers(&request.text).expect("morphology");
    let stage_parse = jbotci_syntax::parse_syntax_tree(&stage_words).expect("syntax");
    let projection_loads = loads_of(&|token| {
        let _ = crate::generated_model_gentufa_blocks_projection(
            stage_parse.parse_tree.as_ref(),
            &request.text,
            &stage_words,
            &crate::gentufa_blocks_projection_options(&request.options),
            token,
        );
    });
    let brackets_loads = loads_of(&|token| {
        let _ = jbotci_output::pretty_generated_model_brackets_with_limit(
            stage_parse.parse_tree.as_ref(),
            &request.text,
            crate::bracket_render_options(&crate::gentufa_render_options(&request.options)),
            jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive limit"),
            token,
        );
    });
    assert!(
        syntax_loads >= morphology_loads + 10 && projection_loads > 10 && brackets_loads > 10,
        "stage loads: morphology {morphology_loads}, syntax {syntax_loads}, projection {projection_loads}, brackets {brackets_loads}"
    );
    assert!(
        total_loads + 5 >= syntax_loads + projection_loads + brackets_loads,
        "the full parse must load the flag in every stage: total {total_loads}, syntax {syntax_loads}, projection {projection_loads}, brackets {brackets_loads}"
    );
    for trip_at in [morphology_loads + 10, syntax_loads + 10, total_loads - 2] {
        let token = jbotci_interrupt::CancellationToken::trip_after_checks(trip_at);
        let stopped = parse_gentufa_for_web_with_limits(&request, None, &token);
        let error = stopped.expect_err("each stage trip must stop the web parse");
        assert!(error.is_interrupted(), "trip at load {trip_at}: {error}");
    }

    // Recovered path: the recovered brackets renderer runs after syntax.
    let bad_text = "mi klama le ".repeat(24);
    let bad_request = GentufaWebRequest {
        text: bad_text,
        options: GentufaWebOptions::default(),
    };
    let recovered_syntax_loads = loads_of(&|token| {
        let _ = gentufa_syntax_for_web(&bad_request, token);
    });
    let recovered_total_loads = loads_of(&|token| {
        let _ = parse_gentufa_for_web_with_limits(&bad_request, None, token);
    });
    assert!(
        recovered_syntax_loads + 10 <= recovered_total_loads,
        "recovered brackets must add loads: syntax {recovered_syntax_loads}, total {recovered_total_loads}"
    );
    for trip_at in [recovered_syntax_loads + 10, recovered_total_loads - 2] {
        let token = jbotci_interrupt::CancellationToken::trip_after_checks(trip_at);
        let stopped = parse_gentufa_for_web_with_limits(&bad_request, None, &token);
        let error = stopped.expect_err("each recovered-stage trip must stop the web parse");
        assert!(
            error.is_interrupted(),
            "recovered trip at load {trip_at}: {error}"
        );
    }
}

/// A trip inside the morphology scan of the web parse, through the entry.
///
/// The long single word spends its loads in the cmevla boundary scan.
/// The boundary budget counts only that scan, so a morphology stage that
/// dropped the flag walks past the budget instead of reaching syntax.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_mid_loop_trip_stops_inside_web_morphology() {
    let request = GentufaWebRequest {
        text: format!("{}y", "zbasu".repeat(400)),
        options: GentufaWebOptions::default(),
    };
    let token = jbotci_interrupt::CancellationToken::trip_after_checks(1_000);
    let (result, visits) = jbotci_morphology::with_cmevla_boundary_budget(1_000, || {
        parse_gentufa_for_web_with_limits(&request, None, &token)
    });
    assert!(visits > 0, "the web parse must reach the boundary scan");
    let error = result.expect_err("the morphology trip must stop the web parse");
    assert!(error.is_interrupted(), "{error}");
}

/// A trip inside the gentufa render loops, through the web export entry.
///
/// The exit check above can pass even when the web layer passes a fresh
/// flag to the renderer, because the web entry load then becomes the last
/// load. This test sets a budget of 200 diagram checkpoints in the
/// renderer and trips the flag at the same count. A renderer that never
/// gets the caller's flag walks past the budget and panics. A renderer
/// that does get it stops with a web interruption.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_mid_loop_trip_stops_inside_web_svg_and_png_export() {
    use crate::{
        GentufaExportFormat, GentufaScript, GentufaSuccess, GentufaWebResult,
        render_gentufa_blocks_web_export_with_limits,
    };
    let request = GentufaWebRequest {
        text: "mi klama le zarci .i ".repeat(24),
        options: GentufaWebOptions::default(),
    };
    let GentufaWebResult::Success(GentufaSuccess { blocks_layout, .. }) =
        parse_gentufa_for_web_with_limits(
            &request,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("parse")
    else {
        panic!("expected a layout");
    };
    let limits = bityzba::new!(jbotci_gentufa::GentufaRenderLimits {
        max_blocks: 4096,
        max_columns: 4096,
        max_pixels: 4_000_000,
        max_bytes: 4_000_000,
    });
    for format in [GentufaExportFormat::Svg, GentufaExportFormat::Png] {
        let token = jbotci_interrupt::CancellationToken::trip_after_checks(200);
        let (result, visits) = jbotci_gentufa::with_render_poll_budget(200, || {
            render_gentufa_blocks_web_export_with_limits(
                &blocks_layout,
                false,
                GentufaScript::Latin,
                format,
                Some(limits),
                &token,
            )
        });
        assert!(
            visits > 2,
            "the export must pass entry checkpoints into a loop"
        );
        let error = result.expect_err("the mid-loop trip must stop the web export");
        assert!(error.is_interrupted(), "{error}");
    }
}
