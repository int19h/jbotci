//! Real model/pack regressions. Run explicitly with JBOTCI_MCP_REAL_DATA pointing
//! to a directory containing model/index and model/models from embedding setup.
use bityzba::{ensures, requires};
use std::process::Command;

#[test]
#[ignore = "requires a locally provisioned default embedding model and pack"]
#[requires(true)]
#[ensures(true)]
fn real_pack_search_failures_and_recovery() {
    let data = std::env::var_os("JBOTCI_MCP_REAL_DATA").expect("set JBOTCI_MCP_REAL_DATA");
    for script in ["mcp_real_files.py", "mcp_real_retry.py"] {
        let output = Command::new("python3")
            .arg(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/support")
                    .join(script),
            )
            .env("JBOTCI_MCP_REAL_DATA", &data)
            .env("JBOTCI_MCP_TEST_CLI", env!("CARGO_BIN_EXE_jbotci"))
            .output()
            .expect("run real-pack regression");
        assert!(
            output.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
