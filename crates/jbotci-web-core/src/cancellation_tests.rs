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
        assert!(visits > 0, "the export must reach a diagram checkpoint");
        let error = result.expect_err("the mid-loop trip must stop the web export");
        assert!(error.is_interrupted(), "{error}");
    }
}
