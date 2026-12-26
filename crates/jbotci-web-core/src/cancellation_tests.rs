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
        GentufaExportFormat, GentufaOrthography, GentufaSuccess, GentufaWebResult,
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
    let limits = bityzba::new!(struct jbotci_gentufa::GentufaRenderLimits {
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
                GentufaOrthography::Latin,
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

/// Cancellation inside each stage of the web parse, through the entry.
///
/// The stage observer cancels the real source inside a named stage of
/// `parse_gentufa_for_web_with_limits`, both at the first work
/// checkpoint and immediately after the first clear work checkpoint.
/// Each case asserts that the trigger fired, that a work checkpoint in
/// that stage saw the root flag, and that the parse returned its
/// interrupted error.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_inside_each_web_parse_stage() {
    let text = "lo prenu cu broda i ".repeat(40);
    let request = GentufaWebRequest {
        text,
        options: GentufaWebOptions::default(),
    };
    for stage_name in [
        "morphology.segment",
        "syntax.parse",
        "semantics.discourse",
        "output.document-build",
    ] {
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
            let stopped = parse_gentufa_for_web_with_limits(&request, None, &token);
            let error = stopped.expect_err("each stage case must stop the web parse");
            assert!(observer.trigger_fired(), "{stage_name} trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "{stage_name} work must see the root flag"
            );
            assert!(error.is_interrupted(), "{stage_name}: {error}");
        }
    }

    // Recovered path: syntax recovery and the recovered brackets writer run after strict syntax fails.
    let bad_request = GentufaWebRequest {
        text: "mi klama le ".repeat(24),
        options: GentufaWebOptions::default(),
    };
    for stage_name in ["syntax.recovery", "output.write"] {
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
            let stopped = parse_gentufa_for_web_with_limits(&bad_request, None, &token);
            let error = stopped.expect_err("the recovered-stage case must stop the web parse");
            assert!(
                observer.trigger_fired(),
                "{stage_name} recovered trigger must fire"
            );
            assert!(
                observer.work_saw(stage, &token),
                "{stage_name} recovered work must see the root flag"
            );
            assert!(error.is_interrupted(), "{stage_name}: {error}");
        }
    }
}

/// Cancellation inside the morphology scan of the web parse.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_inside_web_morphology() {
    let request = GentufaWebRequest {
        text: format!("{}y", "zbasu".repeat(64)),
        options: GentufaWebOptions::default(),
    };
    for after_first_clear in [false, true] {
        let stage = jbotci_interrupt::CancellationStage::new("morphology.segment");
        let source = CancellationSource::new();
        let token = source.token();
        let observer = jbotci_interrupt::StageObserver::begin();
        if after_first_clear {
            observer.arm_after_first_clear(&source, stage);
        } else {
            observer.arm_at_first_work(&source, stage);
        }
        let result = parse_gentufa_for_web_with_limits(&request, None, &token);
        let error = result.expect_err("the morphology case must stop the web parse");
        assert!(observer.trigger_fired(), "the morphology trigger must fire");
        assert!(
            observer.work_saw(stage, &token),
            "morphology work must see the root flag"
        );
        assert!(error.is_interrupted(), "{error}");
    }
}

/// Cancellation inside the gentufa render stages, through the web
/// export entry, for both document formats.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_inside_web_svg_and_png_export() {
    use crate::{
        GentufaExportFormat, GentufaOrthography, GentufaSuccess, GentufaWebResult,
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
    let limits = bityzba::new!(struct jbotci_gentufa::GentufaRenderLimits {
        max_blocks: 4096,
        max_columns: 4096,
        max_pixels: 4_000_000,
        max_bytes: 4_000_000,
    });
    for format in [GentufaExportFormat::Svg, GentufaExportFormat::Png] {
        for stage_name in ["gentufa.layout", "gentufa.document"] {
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
                let result = render_gentufa_blocks_web_export_with_limits(
                    &blocks_layout,
                    false,
                    GentufaOrthography::Latin,
                    format,
                    Some(limits),
                    &token,
                );
                let error = result.expect_err("each export stage case must stop the web export");
                assert!(observer.trigger_fired(), "{stage_name} trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "{stage_name} work must see the root flag"
                );
                assert!(error.is_interrupted(), "{error}");
            }
        }
    }
}
