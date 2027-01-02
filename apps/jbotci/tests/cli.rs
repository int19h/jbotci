#![recursion_limit = "512"]

use bityzba::{ensures, requires};
use jbotci_cli::test_harness::*;

#[path = "support/cli.rs"]
mod cli;

#[path = "support/recovery_diagnostics.rs"]
mod recovery_diagnostics;

#[path = "support/trace_registry.rs"]
mod trace_registry;

#[test]
#[requires(true)]
#[ensures(true)]
fn invalid_dialect_word_reports_error_without_panicking() {
    for command in ["vlasei", "gentufa", "vlatai"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"))
            .args([command, "--dialect", "((aaa <-> eee))", "klama"])
            .output()
            .expect("start jbotci");
        assert_eq!(output.status.code(), Some(1), "{command}");
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
        assert!(
            stderr.contains("dialect word is not morphologically valid: aaa"),
            "{command}: {stderr}"
        );
        assert!(!stderr.contains("panicked"), "{command}: {stderr}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn leading_name_reports_experimental_indicator() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_jbotci"))
        .args(["gentufa", "djan ko'oi mi klama"])
        .output()
        .expect("start jbotci");
    assert!(output.status.success());
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
    assert!(stderr.contains("experimental cmavo: ko'oi"), "{stderr}");
}
