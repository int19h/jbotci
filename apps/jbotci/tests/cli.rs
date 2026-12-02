#![recursion_limit = "512"]

use jbotci_cli::test_harness::*;

#[path = "support/cli.rs"]
mod cli;

#[path = "support/recovery_diagnostics.rs"]
mod recovery_diagnostics;

#[path = "support/trace_registry.rs"]
mod trace_registry;
