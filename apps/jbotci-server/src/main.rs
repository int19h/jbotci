use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, anyhow, bail};
#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_embeddings::native::setup_embeddings_with_progress;
use jbotci_embeddings::{SetupOptions, SetupProgress, UsePrecomputed};
#[cfg(feature = "request_memory")]
use jbotci_server::memory::CountingAllocator;

#[cfg(feature = "request_memory")]
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[tokio::main]
#[requires(true)]
#[ensures(true)]
async fn main() -> ExitCode {
    match run_args(std::env::args_os().skip(1).collect()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("jbotci-server: {error}");
            ExitCode::FAILURE
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
async fn run_args(args: Vec<OsString>) -> Result<()> {
    match args.split_first() {
        None => jbotci_server::run_server(jbotci_server::config_from_env()).await,
        Some((command, rest)) if command == OsStr::new("setup") => run_setup_args(rest),
        Some((command, _)) if command == OsStr::new("--help") || command == OsStr::new("-h") => {
            print_help();
            Ok(())
        }
        Some((command, _)) => bail!(
            "unknown command `{}`; run `jbotci-server --help` for usage",
            command.to_string_lossy()
        ),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_setup_args(args: &[OsString]) -> Result<()> {
    let mut embedding = false;
    let mut discord_commands = false;
    let mut dry_run = false;
    let mut guild: Option<String> = None;
    let mut force = false;
    let mut use_precomputed = UsePrecomputed::Auto;
    let mut skip_validation = false;
    let mut model = jbotci_server::SERVER_DEFAULT_EMBEDDING_MODEL_KEY.to_owned();
    let mut index_dir = None;
    let mut model_dir = None;

    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let Some(text) = arg.to_str() else {
            bail!(
                "setup option is not valid UTF-8: `{}`",
                arg.to_string_lossy()
            );
        };
        match text {
            "--embedding" => embedding = true,
            "--discord-commands" => discord_commands = true,
            "--dry-run" => dry_run = true,
            "--guild" => {
                index += 1;
                guild = Some(next_utf8_value(args, index, "--guild")?);
            }
            _ if text.starts_with("--guild=") => {
                guild = Some(option_suffix(text, "--guild=")?.to_owned());
            }
            "--force" => force = true,
            "--skip-validation" => skip_validation = true,
            "--help" | "-h" => {
                print_setup_help();
                return Ok(());
            }
            "--model" => {
                index += 1;
                model = next_utf8_value(args, index, "--model")?;
            }
            "--index-dir" => {
                index += 1;
                index_dir = Some(next_path_value(args, index, "--index-dir")?);
            }
            "--model-dir" => {
                index += 1;
                model_dir = Some(next_path_value(args, index, "--model-dir")?);
            }
            "--use-precomputed" => {
                index += 1;
                let value = next_utf8_value(args, index, "--use-precomputed")?;
                use_precomputed = parse_use_precomputed(&value)?;
            }
            _ if text.starts_with("--model=") => {
                model = option_suffix(text, "--model=")?.to_owned();
            }
            _ if text.starts_with("--index-dir=") => {
                index_dir = Some(PathBuf::from(option_suffix(text, "--index-dir=")?));
            }
            _ if text.starts_with("--model-dir=") => {
                model_dir = Some(PathBuf::from(option_suffix(text, "--model-dir=")?));
            }
            _ if text.starts_with("--use-precomputed=") => {
                use_precomputed =
                    parse_use_precomputed(option_suffix(text, "--use-precomputed=")?)?;
            }
            _ => bail!("unknown setup option `{text}`"),
        }
        index += 1;
    }

    if !embedding && !discord_commands {
        bail!(
            "Choose at least one setup task, e.g. `jbotci-server setup --embedding` or `jbotci-server setup --discord-commands`."
        );
    }
    if !discord_commands && (dry_run || guild.is_some()) {
        bail!("`--dry-run` and `--guild` apply to `--discord-commands`.");
    }
    if discord_commands {
        jbotci_server::register_discord_commands_from_env(guild.as_deref(), dry_run)?;
        if !dry_run {
            println!("Discord command registration complete.");
        }
    }
    if !embedding {
        return Ok(());
    }
    let mut last_progress_key = String::new();
    let mut progress = |progress: SetupProgress| {
        let progress_key = format!(
            "{:?}:{}:{:?}",
            progress.phase, progress.kind, progress.percent
        );
        if progress_key == last_progress_key {
            return;
        }
        last_progress_key = progress_key;
        if let Some(percent) = progress.percent {
            eprintln!(
                "embedding setup: {}: {} ({percent}%)",
                progress.label, progress.detail
            );
        } else {
            eprintln!("embedding setup: {}: {}", progress.label, progress.detail);
        }
    };
    let report = setup_embeddings_with_progress(
        &SetupOptions {
            model_key: model,
            force,
            use_precomputed,
            skip_validation,
            index_dir,
            model_dir,
            ..SetupOptions::default()
        },
        &mut progress,
    )
    .map_err(|error| anyhow!(error.to_string()))?;
    println!(
        "Embedding setup complete.\nmodel: {}\nindex: {}\npack: {}\nsource: {}\ndictionary rows: {}\nCLL rows: {}",
        report
            .model_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "not checked".to_owned()),
        report.index_root.display(),
        report.pack_id,
        report.index_source.as_str(),
        report.dictionary_rows,
        report.cll_rows
    );
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|value| !value.is_empty()) || ret.is_err())]
fn next_utf8_value(args: &[OsString], index: usize, option: &str) -> Result<String> {
    let value = args
        .get(index)
        .ok_or_else(|| anyhow!("{option} requires a value"))?
        .to_str()
        .ok_or_else(|| anyhow!("{option} value is not valid UTF-8"))?;
    if value.is_empty() {
        bail!("{option} requires a non-empty value");
    }
    Ok(value.to_owned())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| !path.as_os_str().is_empty()) || ret.is_err())]
fn next_path_value(args: &[OsString], index: usize, option: &str) -> Result<PathBuf> {
    let value = args
        .get(index)
        .ok_or_else(|| anyhow!("{option} requires a path"))?;
    if value.is_empty() {
        bail!("{option} requires a non-empty path");
    }
    Ok(PathBuf::from(value))
}

#[requires(text.starts_with(prefix))]
#[ensures(ret.as_ref().is_ok_and(|value| !value.is_empty()) || ret.is_err())]
fn option_suffix<'a>(text: &'a str, prefix: &str) -> Result<&'a str> {
    let value = &text[prefix.len()..];
    if value.is_empty() {
        bail!(
            "{} requires a non-empty value",
            prefix.trim_end_matches('=')
        );
    }
    Ok(value)
}

#[requires(!value.is_empty())]
#[ensures(true)]
fn parse_use_precomputed(value: &str) -> Result<UsePrecomputed> {
    match value {
        "auto" => Ok(UsePrecomputed::Auto),
        "always" => Ok(UsePrecomputed::Always),
        "never" => Ok(UsePrecomputed::Never),
        _ => bail!("unknown --use-precomputed value `{value}`; expected auto, always, or never"),
    }
}

#[requires(true)]
#[ensures(true)]
fn print_help() {
    println!(
        "Usage: jbotci-server [COMMAND]\n\nCommands:\n  setup    Prepare deployment assets such as native embeddings\n\nOptions:\n  -h, --help    Print help"
    );
}

#[requires(true)]
#[ensures(true)]
fn print_setup_help() {
    println!(
        "Usage: jbotci-server setup [OPTIONS]\n\nOptions:\n      --embedding\n      --discord-commands                    Register the jbotci slash command\n      --guild <GUILD_ID>                     Register it in one guild only\n      --dry-run                              Print the registration without sending it\n      --force\n      --use-precomputed <auto|always|never>  [default: auto]\n      --skip-validation\n      --model <MODEL>                        [default: f2llm-v2-80m-q4-k-m-320]\n      --index-dir <INDEX_DIR>\n      --model-dir <MODEL_DIR>\n  -h, --help                                Print help"
    );
}

#[cfg(test)]
mod memory_tests {
    use std::num::NonZeroUsize;
    use std::sync::{Arc, Barrier};

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_server::memory::{BudgetAccount, BudgetScope};

    #[requires(size > 0 && align.is_power_of_two())]
    #[ensures(ret >= size)]
    fn expected_charge(size: usize, align: usize) -> usize {
        let prefix = std::mem::size_of::<usize>();
        let offset = (prefix + align - 1) & !(align - 1);
        offset + size
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_counts_zeroed_cross_thread_and_sticky_charges() {
        let charge_40 = expected_charge(40, 1);
        let charge_24 = expected_charge(24, 1);
        let charge_25 = expected_charge(25, 1);
        if std::mem::size_of::<usize>() == 8 {
            assert_eq!((charge_40, charge_24, charge_25), (48, 32, 33));
        }
        let account = Arc::new(BudgetAccount::standalone(
            NonZeroUsize::new(charge_40 + charge_24).unwrap(),
        ));
        let cancellation = account.cancellation_token();
        let second_slot = Arc::new(std::sync::Mutex::new(None));
        let barrier = Arc::new(Barrier::new(2));
        let helper = std::thread::spawn({
            let second_slot = Arc::clone(&second_slot);
            let barrier = Arc::clone(&barrier);
            move || {
                barrier.wait();
                drop(second_slot.lock().unwrap().take());
                barrier.wait();
            }
        });
        {
            let _scope = BudgetScope::enter(Arc::clone(&account));
            let first = Vec::<u8>::with_capacity(40);
            assert_eq!(account.snapshot().live, charge_40);
            let second = Vec::<u8>::with_capacity(24);
            assert_eq!(account.snapshot().live, charge_40 + charge_24);
            *second_slot.lock().unwrap() = Some(second);
            barrier.wait();
            barrier.wait();
            assert_eq!(account.snapshot().live, charge_40);
            let zeroed = vec![0_u8; 25];
            assert!(zeroed.iter().all(|byte| *byte == 0));
            assert_eq!(account.snapshot().live, charge_40 + charge_25);
            assert_eq!(
                account.snapshot().peak,
                (charge_40 + charge_24).max(charge_40 + charge_25)
            );
            assert!(account.memory_limit_exceeded());
            assert!(cancellation.is_cancelled_uninstrumented());
            drop(zeroed);
            drop(first);
            assert_eq!(account.snapshot().live, 0);
            assert!(account.memory_limit_exceeded());
        }
        helper.join().unwrap();
        assert!(cancellation.is_cancelled_uninstrumented());
    }

    #[invariant(true)]
    #[repr(align(64))]
    struct OverAligned([u8; 24]);

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_reassigns_moving_over_aligned_allocations() {
        let element = std::mem::size_of::<OverAligned>();
        let align = std::mem::align_of::<OverAligned>();
        let charge_8 = expected_charge(element * 8, align);
        let charge_12 = expected_charge(element * 12, align);
        let charge_2 = expected_charge(element * 2, align);
        if std::mem::size_of::<usize>() == 8 {
            assert_eq!(
                (element, charge_8, charge_12, charge_2),
                (64, 576, 832, 192)
            );
        }
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let mut escaped = Vec::with_capacity(4);
        escaped.extend((0..4).map(|_| OverAligned([0; 24])));
        assert_eq!(account.snapshot().live, 0);
        {
            let _scope = BudgetScope::enter(Arc::clone(&account));
            escaped.reserve_exact(8 - escaped.len());
            assert_eq!(escaped.capacity(), 8);
            assert_eq!(account.snapshot().live, charge_8);
            assert_eq!(account.snapshot().peak, charge_8);
        }
        assert_eq!(account.snapshot().live, charge_8);
        escaped.extend((0..4).map(|_| OverAligned([0; 24])));
        {
            let _scope = BudgetScope::enter(Arc::clone(&account));
            escaped.reserve_exact(12 - escaped.len());
            assert_eq!(escaped.capacity(), 12);
            assert_eq!(account.snapshot().live, charge_12);
            assert_eq!(account.snapshot().peak, charge_8 + charge_12);
        }
        escaped.truncate(2);
        escaped.shrink_to_fit();
        assert!(escaped.iter().all(|value| value.0 == [0; 24]));
        assert_eq!(escaped.capacity(), 2);
        assert_eq!(account.snapshot().live, charge_2);
        std::thread::spawn(move || drop(escaped)).join().unwrap();
        assert_eq!(account.snapshot().live, 0);
        assert!(!account.memory_limit_exceeded());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_joins_simultaneous_helpers_before_scope_exit() {
        let charge = expected_charge(1024, 1);
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let barrier = Arc::new(Barrier::new(3));
        let mut helpers = Vec::new();
        for _ in 0..2 {
            let account = Arc::clone(&account);
            let barrier = Arc::clone(&barrier);
            helpers.push(std::thread::spawn(move || {
                let _scope = BudgetScope::enter(account);
                let bytes = Vec::<u8>::with_capacity(1024);
                barrier.wait();
                drop(bytes);
            }));
        }
        barrier.wait();
        for helper in helpers {
            helper.join().unwrap();
        }
        assert_eq!(account.snapshot().live, 0);
        assert_eq!(account.snapshot().peak, 2 * charge);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn snapshots_stay_consistent_during_concurrent_reserve_and_release() {
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut helpers = Vec::new();
        for _ in 0..2 {
            let account = Arc::clone(&account);
            let running = Arc::clone(&running);
            helpers.push(std::thread::spawn(move || {
                let _scope = BudgetScope::enter(account);
                while running.load(std::sync::atomic::Ordering::Acquire) {
                    let bytes = Vec::<u8>::with_capacity(64);
                    std::hint::spin_loop();
                    drop(bytes);
                }
            }));
        }
        for _ in 0..10_000 {
            let usage = account.snapshot();
            assert!(usage.live <= usage.peak);
        }
        running.store(false, std::sync::atomic::Ordering::Release);
        for helper in helpers {
            helper.join().unwrap();
        }
        assert_eq!(account.snapshot().live, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_keeps_escaped_blocks_until_their_actual_free() {
        let charge = expected_charge(1024, 1);
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let escaped = {
            let _scope = BudgetScope::enter(Arc::clone(&account));
            Vec::<u8>::with_capacity(1024)
        };
        assert_eq!(account.snapshot().live, charge);
        std::thread::spawn(move || drop(escaped)).join().unwrap();
        assert_eq!(account.snapshot().live, 0);
    }

    #[requires(true)]
    #[ensures(true)]
    async fn gentufa_response(app: &axum::Router, text: String) -> axum::response::Response {
        use tower::ServiceExt;
        app.clone()
            .oneshot(
                axum::http::Request::post("/api/gentufa")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&jbotci_web_core::GentufaWebRequest {
                            text,
                            options: Default::default(),
                        })
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    #[requires(true)]
    #[ensures(true)]
    fn test_config() -> jbotci_server::ServerConfig {
        jbotci_server::ServerConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            "/",
            std::path::PathBuf::from("public"),
        )
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn real_parser_crossing_returns_the_typed_memory_error() {
        let policy = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(NonZeroUsize::MIN);
        let app = jbotci_server::router_with_policy(test_config(), policy);
        let response = gentufa_response(&app, "mi klama".to_owned()).await;
        assert_eq!(
            response.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            response.headers()["x-jbotci-error"],
            "memory_limit_exceeded"
        );
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert_eq!(
            body.as_ref(),
            b"The operation exceeded the server memory limit. Try a shorter input."
        );

        use tower::ServiceExt;
        let export = app
            .clone()
            .oneshot(
                axum::http::Request::get("/gentufa.svg?text=mi+klama")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            export.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(export.headers()["x-jbotci-error"], "memory_limit_exceeded");
        drop(export);

        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": "memory-test",
            "method": "tools/call",
            "params": {
                "name": "gentufa",
                "arguments": {"text": "mi klama", "format": "tree"}
            }
        });
        let mcp = app
            .oneshot(
                axum::http::Request::post("/mcp")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&request).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mcp.status(), axum::http::StatusCode::OK);
        let body = axum::body::to_bytes(mcp.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["id"], "memory-test");
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["structuredContent"]["error"]["code"],
            "memory_limit_exceeded"
        );
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn issue_rows_stop_on_memory_and_leave_the_server_healthy() {
        use tower::ServiceExt;
        let ordinary = jbotci_server::router(test_config());
        let policy = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(NonZeroUsize::new(4 * 1024 * 1024).unwrap());
        let app = jbotci_server::router_with_policy(test_config(), policy);
        for (count, suffix, units) in [
            (99, "ku", 497),
            (199, "ku", 997),
            (399, "ku", 1997),
            (599, "ku", 2997),
            (799, "ku ku", 4000),
            (798, "mi klama", 3998),
        ] {
            let text = format!("{}{suffix}", "tu'e ".repeat(count));
            assert_eq!(text.encode_utf16().count(), units);
            let response = gentufa_response(&app, text).await;
            assert_eq!(
                response.status(),
                axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                "units={units}"
            );
            assert_eq!(
                response.headers()["x-jbotci-error"],
                "memory_limit_exceeded"
            );
            drop(response);

            let health = app
                .clone()
                .oneshot(
                    axum::http::Request::get("/api/health")
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(health.status(), axum::http::StatusCode::OK);
            let response = gentufa_response(&ordinary, "mi klama".to_owned()).await;
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
                .await
                .unwrap();
            drop(body);
        }
    }
}

#[cfg(test)]
mod memory_measurement_tests {
    use std::io::Write;
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_server::memory::MemoryUsage;

    #[invariant(true)]
    #[derive(serde::Serialize)]
    struct MeasurementRow {
        id: String,
        path: String,
        dialect_mode: &'static str,
        dialect: Option<String>,
        format: &'static str,
        utf16_units: usize,
        peak: Option<usize>,
        live: Option<usize>,
        status: u16,
        error: Option<String>,
    }

    #[invariant(true)]
    struct ProbeResponse {
        usage: Option<MemoryUsage>,
        status: axum::http::StatusCode,
        error: Option<String>,
    }

    #[requires(true)]
    #[ensures(ret.encode_utf16().count() <= 4000)]
    fn cut_to_server_units(text: &str) -> String {
        let mut units = 0;
        let mut end = text.len();
        for (index, character) in text.char_indices() {
            let next = units + character.len_utf16();
            if next > 4000 {
                end = index;
                break;
            }
            units = next;
        }
        text[..end].to_owned()
    }

    #[requires(true)]
    #[ensures(ret.1 > 0 && ret.0 < ret.1)]
    fn measurement_shard() -> (usize, usize) {
        let Some(text) = std::env::var_os("JBOTCI_MEMORY_MEASUREMENT_SHARD") else {
            return (0, 1);
        };
        let text = text.to_str().expect("ASCII measurement shard");
        let (index, count) = text.split_once('/').expect("measurement shard index/count");
        let index = index.parse::<usize>().expect("measurement shard index");
        let count = count.parse::<usize>().expect("measurement shard count");
        assert!(index < count, "measurement shard index must be below count");
        (index, count)
    }

    #[requires(true)]
    #[ensures(true)]
    fn measurement_config() -> jbotci_server::ServerConfig {
        jbotci_server::ServerConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            "/",
            PathBuf::from("public"),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    async fn measure_mcp(
        app: &axum::Router,
        text: String,
        dialect: Option<String>,
        format: &'static str,
    ) -> ProbeResponse {
        use tower::ServiceExt;
        let mut arguments = serde_json::json!({
            "text": text,
            "format": format,
        });
        if let Some(dialect) = dialect {
            arguments["dialect"] = serde_json::Value::String(dialect);
        }
        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "tools/call",
            "params": {
                "name": "gentufa",
                "arguments": arguments,
            }
        });
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::post("/mcp")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&request).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let usage = response.extensions().get::<MemoryUsage>().copied();
        let status = response.status();
        let error = response
            .headers()
            .get("x-jbotci-error")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        drop(body);
        ProbeResponse {
            usage,
            status,
            error,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn write_measurement(
        output: &mut impl Write,
        loaded: &xtask_common::fixtures::LoadedTestCase,
        dialect_mode: &'static str,
        format: &'static str,
        text: String,
        response: ProbeResponse,
    ) {
        let test_case = &loaded.test_case;
        let row = MeasurementRow {
            id: test_case.id.clone(),
            path: loaded.path.display().to_string(),
            dialect_mode,
            dialect: (dialect_mode == "fixture")
                .then(|| test_case.dialect.clone())
                .flatten(),
            format,
            utf16_units: text.encode_utf16().count(),
            peak: response.usage.map(|usage| usage.peak),
            live: response.usage.map(|usage| usage.live),
            status: response.status.as_u16(),
            error: response.error,
        };
        serde_json::to_writer(&mut *output, &row).unwrap();
        output.write_all(b"\n").unwrap();
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    #[ignore = "long real-text measurement; set JBOTCI_MEMORY_MEASUREMENT_OUTPUT"]
    async fn measure_every_real_text_and_server_format() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("tests/fixtures");
        let output_path = std::env::var_os("JBOTCI_MEMORY_MEASUREMENT_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/build/jbotci/scratch/issue-1308/real-text-memory.jsonl")
            });
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut output = std::io::BufWriter::new(std::fs::File::create(output_path).unwrap());
        let policy = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(
                NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>())
                    .unwrap(),
            )
            .with_source_total_units_for_probe(usize::MAX)
            .with_deadline_for_probe(std::time::Duration::from_secs(3600));
        let app = jbotci_server::router_with_policy(measurement_config(), policy);
        let formats = ["tree", "brackets", "plain", "raw", "json", "svg", "png"];
        let shard = measurement_shard();
        for (path_index, path) in xtask_common::fixtures::fixture_paths(&root)
            .unwrap()
            .into_iter()
            .enumerate()
        {
            if path_index % shard.1 != shard.0 {
                continue;
            }
            let loaded = xtask_common::fixtures::load_fixture_path(path).unwrap();
            let text = cut_to_server_units(&loaded.test_case.lojban);
            for dialect_mode in ["default", "fixture"] {
                if dialect_mode == "fixture" && loaded.test_case.dialect.is_none() {
                    continue;
                }
                let dialect = (dialect_mode == "fixture")
                    .then(|| loaded.test_case.dialect.clone())
                    .flatten();
                for format in formats {
                    let response = measure_mcp(&app, text.clone(), dialect.clone(), format).await;
                    write_measurement(
                        &mut output,
                        &loaded,
                        dialect_mode,
                        format,
                        text.clone(),
                        response,
                    );
                }
            }
            output.flush().unwrap();
        }
    }
}

#[cfg(all(test, unix))]
mod allocator_benchmark_tests {
    use std::num::NonZeroUsize;
    use std::time::Duration;

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use sha2::{Digest, Sha256};

    #[invariant(true)]
    #[derive(Debug, Default, Clone, Copy)]
    struct ResourceUsage {
        cpu: Duration,
        peak_rss_bytes: u64,
    }

    #[requires(true)]
    #[ensures(true)]
    fn resource_usage() -> ResourceUsage {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
        assert_eq!(status, 0);
        let usage = unsafe { usage.assume_init() };
        let seconds = |time: libc::timeval| {
            Duration::from_secs(time.tv_sec as u64) + Duration::from_micros(time.tv_usec as u64)
        };
        ResourceUsage {
            cpu: seconds(usage.ru_utime) + seconds(usage.ru_stime),
            peak_rss_bytes: (usage.ru_maxrss as u64) * 1024,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn run_tool(app: &axum::Router, text: &str) -> (Vec<u8>, Option<usize>) {
        use tower::ServiceExt;
        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "tools/call",
            "params": {
                "name": "gentufa",
                "arguments": {"text": text, "format": "tree"}
            }
        });
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::post("/mcp")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&request).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let peak = response
            .extensions()
            .get::<jbotci_server::memory::MemoryUsage>()
            .map(|usage| usage.peak);
        let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec();
        (bytes, peak)
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    #[ignore = "allocator cost benchmark; run with --nocapture in each allocator mode"]
    async fn allocator_cost_benchmark() {
        let policy = jbotci_server::ServerPolicy::default().with_request_memory_bytes_for_probe(
            NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>()).unwrap(),
        );
        let app = jbotci_server::router_with_policy(
            jbotci_server::ServerConfig::new(
                "127.0.0.1:0".parse().unwrap(),
                "/",
                std::path::PathBuf::from("public"),
            ),
            policy,
        );
        for (label, text, iterations) in [
            ("mi-klama", "mi klama".to_owned(), 16),
            ("nested-valid", format!("{}mi klama", "tu'e ".repeat(30)), 3),
            ("nested-error", format!("{}ku", "tu'e ".repeat(20)), 2),
        ] {
            let _ = run_tool(&app, &text).await;
            let before = resource_usage();
            let mut digest = Sha256::new();
            let mut peak = 0;
            for _ in 0..iterations {
                let (bytes, request_peak) = run_tool(&app, &text).await;
                digest.update(&bytes);
                peak = peak.max(request_peak.unwrap_or(0));
            }
            let after = resource_usage();
            println!(
                "{{\"allocator\":{:?},\"text\":{:?},\"iterations\":{},\"cpu_ns\":{},\"peak_live\":{},\"peak_rss\":{},\"response_sha256\":{:?}}}",
                if cfg!(feature = "request_memory") {
                    "counting"
                } else {
                    "system"
                },
                label,
                iterations,
                (after.cpu - before.cpu).as_nanos(),
                peak,
                after.peak_rss_bytes,
                base16ct::lower::encode_string(&digest.finalize()),
            );
        }
    }
}
