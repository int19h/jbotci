#![recursion_limit = "1024"]

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, anyhow, bail};
#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_embeddings::native::setup_embeddings_with_progress;
use jbotci_embeddings::{
    SetupOptions, SetupProgress, SetupProgressPhase, SetupReport, UsePrecomputed,
};
#[cfg(not(feature = "benchmark_system_allocator"))]
use jbotci_server::memory::CountingAllocator;

#[cfg(not(feature = "benchmark_system_allocator"))]
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[requires(true)]
#[ensures(true)]
fn main() -> ExitCode {
    jbotci_server::install_panic_hook();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to start server runtime");
    match runtime.block_on(run_args(std::env::args_os().skip(1).collect())) {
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
    let options = SetupOptions {
        model_key: model,
        force,
        use_precomputed,
        skip_validation,
        index_dir,
        model_dir,
        ..SetupOptions::default()
    };
    let report = run_embedding_setup(&options)?;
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
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_embedding_setup(options: &SetupOptions) -> Result<SetupReport> {
    run_embedding_setup_with_stderr(options, &mut std::io::stderr())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_embedding_setup_with_stderr(
    options: &SetupOptions,
    stderr: &mut impl std::io::Write,
) -> Result<SetupReport> {
    let mut last_progress_key = String::new();
    let mut in_index_download = false;
    let mut progress = |progress: SetupProgress| {
        match progress.phase {
            SetupProgressPhase::DownloadingIndex => in_index_download = true,
            SetupProgressPhase::ValidatingIndex | SetupProgressPhase::Error => {}
            _ => in_index_download = false,
        }
        if progress.phase == SetupProgressPhase::Error {
            return;
        }
        let progress_key = format!(
            "{:?}:{}:{:?}",
            progress.phase, progress.kind, progress.percent
        );
        if progress_key == last_progress_key {
            return;
        }
        last_progress_key = progress_key;
        if let Some(percent) = progress.percent {
            let _ = writeln!(
                stderr,
                "embedding setup: {}: {} ({percent}%)",
                progress.label, progress.detail
            );
        } else {
            let _ = writeln!(
                stderr,
                "embedding setup: {}: {}",
                progress.label, progress.detail
            );
        }
    };
    setup_embeddings_with_progress(options, &mut progress).map_err(|error| {
        anyhow!(format_server_setup_failure(
            &error.to_string(),
            in_index_download
        ))
    })
}

#[requires(!cause.is_empty())]
#[ensures(!ret.is_empty())]
fn format_server_setup_failure(cause: &str, failed_index_download: bool) -> String {
    if !failed_index_download {
        return cause.to_owned();
    }
    let trimmed = cause.trim_end();
    if trimmed.ends_with('.') {
        format!(
            "{trimmed} Retry with `jbotci-server setup --embedding` and the same embedding options."
        )
    } else {
        format!(
            "{trimmed}. Retry with `jbotci-server setup --embedding` and the same embedding options."
        )
    }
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
        "Usage: jbotci-server setup [OPTIONS]\n\nOptions:\n      --embedding\n      --discord-commands                    Register the jbotci slash command\n      --guild <GUILD_ID>                     Register it in one guild only\n      --dry-run                              Print the registration without sending it\n      --force\n      --use-precomputed <auto|always|never>  [default: auto]\n      --skip-validation                     Skip the model hash comparison for precomputed packs. Local builds always compare it.\n      --model <MODEL>                        [default: f2llm-v2-80m-q4-k-m-320]\n      --index-dir <INDEX_DIR>\n      --model-dir <MODEL_DIR>\n  -h, --help                                Print help"
    );
}

#[cfg(test)]
mod setup_recovery_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn server_setup_catalog_503_prints_embedding_only_retry_guidance() {
        let listener = xtask_common::stub_io::bind_loopback(TcpListener::bind)
            .expect("bind loopback 503 server");
        let address = listener.local_addr().expect("loopback address");
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept catalog request");
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .expect("set read timeout");
            stream
                .set_write_timeout(Some(std::time::Duration::from_secs(5)))
                .expect("set write timeout");
            let mut buf = [0_u8; 1024];
            let _ = stream.read(&mut buf);
            stream
                .write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .expect("write 503 response");
        });

        let root = tempfile::tempdir().expect("temp dir");
        let index_dir = root.path().join("index");
        let model_dir = root.path().join("models");
        std::fs::create_dir_all(&index_dir).expect("index dir");
        let spec = jbotci_embeddings::model_spec("f2llm-v2-80m-q4-k-m-320").expect("80M spec");
        let model_path = jbotci_embeddings::model_file_path(&model_dir, &spec);
        std::fs::create_dir_all(model_path.parent().expect("model parent")).expect("model parent");
        std::fs::File::create(&model_path)
            .expect("create dummy model")
            .set_len(spec.native_size_bytes)
            .expect("size dummy model");

        let options = SetupOptions {
            model_key: spec.model_key,
            use_precomputed: UsePrecomputed::Auto,
            skip_validation: true,
            index_dir: Some(index_dir),
            model_dir: Some(model_dir),
            precomputed_base_url: format!("http://{address}"),
            ..SetupOptions::default()
        };
        let mut stderr = Vec::new();
        let error = run_embedding_setup_with_stderr(&options, &mut stderr)
            .expect_err("catalog 503 fails server setup")
            .to_string();
        let _ = writeln!(stderr, "jbotci-server: {error}");
        worker.join().expect("503 server thread finishes");

        let retry = "Retry with `jbotci-server setup --embedding` and the same embedding options.";
        let expected_cause =
            format!("failed to fetch `http://{address}/catalog.json`: http status: 503");
        let full_stderr = String::from_utf8(stderr).expect("utf8 stderr");
        assert_eq!(error.matches(&expected_cause).count(), 1, "{error}");
        assert_eq!(error.matches(retry).count(), 1, "{error}");
        assert_eq!(
            full_stderr.matches(&expected_cause).count(),
            1,
            "{full_stderr}"
        );
        assert!(
            full_stderr.ends_with(&format!("jbotci-server: {expected_cause}. {retry}\n")),
            "{full_stderr}"
        );

        let unknown = SetupOptions {
            model_key: "unknown-model".to_owned(),
            ..SetupOptions::default()
        };
        let mut unknown_stderr = Vec::new();
        let unknown_error = run_embedding_setup_with_stderr(&unknown, &mut unknown_stderr)
            .expect_err("unknown model fails")
            .to_string();
        assert!(unknown_error.contains("unsupported embedding model"));
        assert!(!unknown_error.contains(retry));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn server_setup_remote_miss_and_outdated_manifests_stderr_omit_local_advice() {
        let root = tempfile::tempdir().expect("temp dir");
        let index_dir = root.path().join("index");
        let model_dir = root.path().join("models");
        std::fs::create_dir_all(&index_dir).expect("index dir");
        let spec = jbotci_embeddings::model_spec("f2llm-v2-80m-q4-k-m-320").expect("80M spec");
        let model_path = jbotci_embeddings::model_file_path(&model_dir, &spec);
        std::fs::create_dir_all(model_path.parent().expect("model parent")).expect("model parent");
        std::fs::File::create(&model_path)
            .expect("create dummy model")
            .set_len(spec.native_size_bytes)
            .expect("size dummy model");

        let make_manifest = |vector_space: &str, model_sha256: &str, window_scheme: &str| {
            serde_json::json!({
                "vector_space": vector_space,
                "model_sha256": model_sha256,
                "vector_parameters": {
                    "window_size": 2048,
                    "window_scheme": window_scheme,
                    "pooling": "token_weighted_mean_normalized_windows"
                },
                "schema_version": jbotci_embeddings::INDEX_SCHEMA_VERSION,
                "model_key": spec.model_key,
                "model_revision": spec.model_revision,
                "pack_id": "test-pack-id",
                "input_format_version": spec.input_format_version,
                "built_by": { "runtime": "fixture", "version": "test" },
                "dimensions": spec.dimensions,
                "element_type": "f32le",
                "normalized": true,
                "distance": "dot",
                "compatible_query_runtimes": [],
                "corpora": []
            })
            .to_string()
            .into_bytes()
        };
        let catalog_with_model = serde_json::json!({
            "schema_version": jbotci_embeddings::INDEX_SCHEMA_VERSION,
            "models": [{
                "model_key": spec.model_key,
                "latest_pack_id": "test-pack-id",
                "manifest_url": "manifest.json"
            }]
        })
        .to_string()
        .into_bytes();

        let retry = "Retry with `jbotci-server setup --embedding` and the same embedding options.";
        let cases: [(&str, UsePrecomputed, Vec<u8>, Option<Vec<u8>>, String); 4] = [
            (
                "catalog-without-model-always",
                UsePrecomputed::Always,
                br#"{"schema_version":1,"models":[]}"#.to_vec(),
                None,
                format!(
                    "no compatible embedding vector pack found for `{}` in remote catalog",
                    spec.model_key
                ),
            ),
            (
                "manifest-vector-space",
                UsePrecomputed::Auto,
                catalog_with_model.clone(),
                Some(make_manifest(
                    "jbotci-native-f2llm-q4-k-m-windowed-2048-v2",
                    &spec.native_sha256,
                    "nfc-content-windows-with-eos-single-sequence-v3",
                )),
                format!(
                    "native vector space `jbotci-native-f2llm-q4-k-m-windowed-2048-v2` differs from `{}`",
                    jbotci_embeddings::F2LLM_NATIVE_VECTOR_SPACE_KEY
                ),
            ),
            (
                "manifest-model-hash",
                UsePrecomputed::Auto,
                catalog_with_model.clone(),
                Some(make_manifest(
                    jbotci_embeddings::F2LLM_NATIVE_VECTOR_SPACE_KEY,
                    &"0".repeat(64),
                    "nfc-content-windows-with-eos-single-sequence-v3",
                )),
                "embedding pack GGUF SHA-256 mismatch".to_owned(),
            ),
            (
                "manifest-preprocessing",
                UsePrecomputed::Auto,
                catalog_with_model,
                Some(make_manifest(
                    jbotci_embeddings::F2LLM_NATIVE_VECTOR_SPACE_KEY,
                    &spec.native_sha256,
                    "nfc-content-windows-with-eos-single-sequence-v2",
                )),
                "embedding pack preprocessing, window, or pooling differs".to_owned(),
            ),
        ];

        for (label, policy, catalog_body, manifest_body, expected_cause) in cases {
            let listener = xtask_common::stub_io::bind_loopback(TcpListener::bind)
                .expect("bind loopback server");
            let address = listener.local_addr().expect("loopback address");
            let expected_requests = if manifest_body.is_some() { 2 } else { 1 };
            let worker = std::thread::spawn(move || {
                for step in 0..expected_requests {
                    let (mut stream, _) = listener.accept().expect("accept request");
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                        .expect("read timeout");
                    stream
                        .set_write_timeout(Some(std::time::Duration::from_secs(5)))
                        .expect("write timeout");
                    let mut buf = [0_u8; 1024];
                    let _ = stream.read(&mut buf);
                    let body = if step == 0 {
                        &catalog_body
                    } else {
                        manifest_body.as_ref().expect("manifest body")
                    };
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(header.as_bytes()).expect("write header");
                    stream.write_all(body).expect("write body");
                }
            });

            let options = SetupOptions {
                model_key: spec.model_key.clone(),
                use_precomputed: policy,
                skip_validation: true,
                index_dir: Some(index_dir.clone()),
                model_dir: Some(model_dir.clone()),
                precomputed_base_url: format!("http://{address}"),
                ..SetupOptions::default()
            };
            let mut stderr = Vec::new();
            let error = run_embedding_setup_with_stderr(&options, &mut stderr)
                .expect_err("remote setup fails")
                .to_string();
            let _ = writeln!(stderr, "jbotci-server: {error}");
            worker.join().expect("server thread finishes");

            let full_stderr = String::from_utf8(stderr).expect("utf8 stderr");
            let expected_final = format!("jbotci-server: {expected_cause}. {retry}\n");
            assert!(
                full_stderr.ends_with(&expected_final),
                "{label}: {full_stderr}"
            );
            assert_eq!(
                full_stderr.matches(&expected_cause).count(),
                1,
                "{label}: {full_stderr}"
            );
            assert!(
                !full_stderr.contains("embedding setup: Embedding setup failed:"),
                "{label}: {full_stderr}"
            );
            for forbidden in [
                "jbotci setup --embedding",
                "Rebuild with --force",
                "--force",
                "--adopt-legacy-pack",
                "--reuse-index-dir",
            ] {
                assert!(
                    !full_stderr.contains(forbidden),
                    "{label} stderr contains `{forbidden}`: {full_stderr}"
                );
            }
        }
    }
}

#[cfg(all(test, not(feature = "benchmark_system_allocator")))]
mod memory_tests {
    use std::num::NonZeroUsize;
    use std::sync::{Arc, Barrier};

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_server::memory::{BudgetAccount, with_budget_scope};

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
        with_budget_scope(Arc::clone(&account), || {
            let first = Vec::<u8>::with_capacity(40);
            assert_eq!(account.snapshot_for_test().live, charge_40);
            let second = Vec::<u8>::with_capacity(24);
            assert_eq!(account.snapshot_for_test().live, charge_40 + charge_24);
            *second_slot.lock().unwrap() = Some(second);
            barrier.wait();
            barrier.wait();
            assert_eq!(account.snapshot_for_test().live, charge_40);
            let zeroed = vec![0_u8; 25];
            assert!(zeroed.iter().all(|byte| *byte == 0));
            assert_eq!(account.snapshot_for_test().live, charge_40 + charge_25);
            assert_eq!(
                account.snapshot_for_test().peak,
                (charge_40 + charge_24).max(charge_40 + charge_25)
            );
            assert!(account.memory_limit_exceeded());
            assert!(cancellation.is_cancelled_uninstrumented());
            drop(zeroed);
            drop(first);
            assert_eq!(account.snapshot_for_test().live, 0);
            assert!(account.memory_limit_exceeded());
        });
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
        assert_eq!(account.snapshot_for_test().live, 0);
        with_budget_scope(Arc::clone(&account), || {
            escaped.reserve_exact(8 - escaped.len());
            assert_eq!(escaped.capacity(), 8);
            assert_eq!(account.snapshot_for_test().live, charge_8);
            assert_eq!(account.snapshot_for_test().peak, charge_8);
        });
        assert_eq!(account.snapshot_for_test().live, charge_8);
        escaped.extend((0..4).map(|_| OverAligned([0; 24])));
        with_budget_scope(Arc::clone(&account), || {
            escaped.reserve_exact(12 - escaped.len());
            assert_eq!(escaped.capacity(), 12);
            assert_eq!(account.snapshot_for_test().live, charge_12);
            assert_eq!(account.snapshot_for_test().peak, charge_8 + charge_12);
        });
        escaped.truncate(2);
        escaped.shrink_to_fit();
        assert!(escaped.iter().all(|value| value.0 == [0; 24]));
        assert_eq!(escaped.capacity(), 2);
        assert_eq!(account.snapshot_for_test().live, charge_2);
        std::thread::spawn(move || drop(escaped)).join().unwrap();
        assert_eq!(account.snapshot_for_test().live, 0);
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
                with_budget_scope(account, || {
                    let bytes = Vec::<u8>::with_capacity(1024);
                    barrier.wait();
                    drop(bytes);
                });
            }));
        }
        barrier.wait();
        for helper in helpers {
            helper.join().unwrap();
        }
        assert_eq!(account.snapshot_for_test().live, 0);
        assert_eq!(account.snapshot_for_test().peak, 2 * charge);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_and_unwinding_scopes_restore_the_previous_job() {
        let outer = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let inner = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        with_budget_scope(Arc::clone(&outer), || {
            let outer_bytes = Vec::<u8>::with_capacity(40);
            assert!(outer.snapshot_for_test().live > 0);
            with_budget_scope(Arc::clone(&inner), || {
                let inner_bytes = Vec::<u8>::with_capacity(24);
                assert!(inner.snapshot_for_test().live > 0);
                drop(inner_bytes);
            });
            assert_eq!(inner.snapshot_for_test().live, 0);
            let before_nested = outer.snapshot_for_test().live;
            let after_inner = Vec::<u8>::with_capacity(24);
            assert!(outer.snapshot_for_test().live > before_nested);
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                with_budget_scope(Arc::clone(&inner), || {
                    let _inner_bytes = Vec::<u8>::with_capacity(24);
                    panic!("exercise scope restoration during unwinding");
                });
            }));
            assert!(unwound.is_err());
            drop(unwound);
            let inner_before = inner.snapshot_for_test().live;
            let before_unwind = outer.snapshot_for_test().live;
            let after_unwind = Vec::<u8>::with_capacity(24);
            assert!(outer.snapshot_for_test().live > before_unwind);
            assert_eq!(inner.snapshot_for_test().live, inner_before);
            drop((outer_bytes, after_inner, after_unwind));
            assert_eq!(inner.snapshot_for_test().live, inner_before);
        });
        assert_eq!(outer.snapshot_for_test().live, 0);
        let unowned = Vec::<u8>::with_capacity(24);
        assert_eq!(outer.snapshot_for_test().live, 0);
        drop(unowned);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn snapshots_wait_for_writers_not_scopes() {
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let reserved = Arc::new(Barrier::new(3));
        let release_first = Arc::new(Barrier::new(2));
        let release_second = Arc::new(Barrier::new(2));
        let first = std::thread::spawn({
            let account = Arc::clone(&account);
            let reserved = Arc::clone(&reserved);
            let release = Arc::clone(&release_first);
            move || {
                with_budget_scope(Arc::clone(&account), || {
                    account.charge_for_test(32);
                    reserved.wait();
                    release.wait();
                });
            }
        });
        let second = std::thread::spawn({
            let account = Arc::clone(&account);
            let reserved = Arc::clone(&reserved);
            let release = Arc::clone(&release_second);
            move || {
                with_budget_scope(Arc::clone(&account), || {
                    account.charge_for_test(32);
                    reserved.wait();
                    release.wait();
                });
            }
        });
        reserved.wait();
        let active = account.snapshot().unwrap();
        assert_eq!((active.live, active.peak), (64, 64));
        release_first.wait();
        first.join().unwrap();
        assert!(account.snapshot().is_some());
        release_second.wait();
        second.join().unwrap();
        let usage = account.snapshot().unwrap();
        assert_eq!((usage.live, usage.peak), (64, 64));
    }

    #[cfg(feature = "memory_probe")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn snapshots_refuse_late_resize_writers() {
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let (first, second) = with_budget_scope(Arc::clone(&account), || {
            (Vec::<u8>::with_capacity(8), Vec::<u8>::with_capacity(8))
        });
        let pause = account.pause_next_reservations_for_test(3);
        let first_thread = std::thread::spawn({
            let account = Arc::clone(&account);
            move || {
                let mut first = first;
                first.reserve(32);
                drop(account);
                first
            }
        });
        let second_thread = std::thread::spawn({
            let account = Arc::clone(&account);
            move || {
                let mut second = second;
                second.reserve(32);
                drop(account);
                second
            }
        });
        pause.wait_started();
        let (other_tx, other_rx) = std::sync::mpsc::channel();
        let other = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let other_thread = std::thread::spawn({
            let other = Arc::clone(&other);
            move || {
                with_budget_scope(other, || {
                    let _bytes = Vec::<u8>::with_capacity(64);
                    other_tx.send(()).unwrap();
                });
            }
        });
        // The other allocation either finishes, or enters this account's pause
        // and waits there for good. Wait for whichever event comes first. The
        // short timeout only paces the check of the pause count, so load on
        // the runner cannot change the outcome.
        let other_finished = loop {
            match other_rx.recv_timeout(std::time::Duration::from_millis(10)) {
                Ok(()) => break true,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if pause.entered() == 2 => {}
                Err(_) => break false,
            }
        };
        let entered = pause.entered();
        let overlapping = account.snapshot();
        pause.release();
        let first = first_thread.join().unwrap();
        let second = second_thread.join().unwrap();
        drop(pause);
        // A failed check leaves the other thread blocked in the pause, so the
        // test joins it only after the check.
        assert!(
            other_finished && entered == 2,
            "an allocation on another account must not join the pause"
        );
        other_thread.join().unwrap();
        assert!(overlapping.is_none());
        let usage = account.snapshot().unwrap();
        assert_eq!((usage.live, usage.peak), (80, 112));
        drop((first, second));
        assert_eq!(account.snapshot().unwrap().live, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reservation_rollbacks_restore_the_reduced_counter_range() {
        let account = BudgetAccount::standalone_with_counter_limit_for_test(NonZeroUsize::MAX, 255);
        account.charge_for_test(16);
        account.charge_for_test(16);
        account.charge_for_test(120);
        account.charge_for_test(120);
        account.release_for_test(120);
        account.charge_for_test(120);
        account.release_for_test(120);
        account.release_for_test(16);
        account.release_for_test(16);
        assert_eq!(account.snapshot_for_test().live, 0);
        assert!(account.memory_limit_exceeded());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_overflow_resize_has_an_exact_later_free() {
        let account = Arc::new(BudgetAccount::standalone_with_counter_limit_for_test(
            NonZeroUsize::MAX,
            255,
        ));
        let mut bytes = with_budget_scope(Arc::clone(&account), || {
            let mut bytes = Vec::with_capacity(16);
            bytes.extend(0_u8..16);
            bytes
        });
        assert_eq!(account.snapshot_for_test().live, expected_charge(16, 1));
        with_budget_scope(Arc::clone(&account), || bytes.reserve(256));
        assert!(account.memory_limit_exceeded());
        assert!(bytes.iter().copied().eq(0_u8..16));
        assert_eq!(account.snapshot_for_test().live, 0);
        drop(bytes);
        assert_eq!(account.snapshot_for_test().live, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_keeps_escaped_blocks_until_their_actual_free() {
        let charge = expected_charge(1024, 1);
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let escaped = with_budget_scope(Arc::clone(&account), || Vec::<u8>::with_capacity(1024));
        assert_eq!(account.snapshot_for_test().live, charge);
        std::thread::spawn(move || drop(escaped)).join().unwrap();
        assert_eq!(account.snapshot_for_test().live, 0);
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

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    fn probe_config() -> jbotci_server::ServerConfig {
        jbotci_server::ServerConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            "/jbotci",
            std::path::PathBuf::from("public"),
        )
    }

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    async fn probe_request(
        request: axum::http::Request<axum::body::Body>,
        policy: jbotci_server::ServerPolicy,
        expected: axum::http::StatusCode,
    ) -> (jbotci_server::memory::MemoryUsage, Vec<u8>) {
        use tower::ServiceExt;
        let (app, probe) = jbotci_server::router_with_policy_for_probe(probe_config(), policy);
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec();
        let samples = probe.finish(std::time::Duration::from_secs(30)).await;
        let [jbotci_server::FinalSample::Finished(usage)] = samples.as_slice() else {
            panic!("expected one final sample, got {samples:?}");
        };
        assert_eq!(usage.live, 0, "a finished request owns no live bytes");
        (*usage, body)
    }

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    fn collect_with_account(
        probe: &jbotci_server::MemoryProbe,
        account: Arc<BudgetAccount>,
        wait: std::time::Duration,
    ) -> Vec<jbotci_server::FinalSample> {
        with_budget_scope(account, || {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(probe.finish(wait))
            })
        })
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn repeated_completion_has_allocation_balance() {
        let (_app, probe) = jbotci_server::router_with_policy_for_probe(
            probe_config(),
            jbotci_server::ServerPolicy::default(),
        );
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let mut baseline = None;
        for _ in 0..5 {
            let sender = with_budget_scope(Arc::clone(&account), || probe.channel_for_test());
            sender
                .send(jbotci_server::FinalSample::WriterActive)
                .unwrap();
            let samples = collect_with_account(
                &probe,
                Arc::clone(&account),
                std::time::Duration::from_secs(1),
            );
            assert_eq!(samples, [jbotci_server::FinalSample::WriterActive]);
            drop(samples);
            let live = account.snapshot_for_test().live;
            if let Some(baseline) = baseline {
                assert_eq!(live, baseline);
            } else {
                baseline = Some(live);
            }
        }
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn timeout_then_completion_has_allocation_balance() {
        let (_app, probe) = jbotci_server::router_with_policy_for_probe(
            probe_config(),
            jbotci_server::ServerPolicy::default(),
        );
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let sender = with_budget_scope(Arc::clone(&account), || probe.channel_for_test());
        let samples = collect_with_account(&probe, Arc::clone(&account), std::time::Duration::ZERO);
        assert_eq!(samples, [jbotci_server::FinalSample::Unfinished]);
        drop(samples);
        sender
            .send(jbotci_server::FinalSample::WriterActive)
            .unwrap();
        let samples = collect_with_account(
            &probe,
            Arc::clone(&account),
            std::time::Duration::from_secs(1),
        );
        assert_eq!(samples, [jbotci_server::FinalSample::WriterActive]);
        drop(samples);
        assert_eq!(account.snapshot_for_test().live, 0);
        assert!(probe.finish(std::time::Duration::ZERO).await.is_empty());
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn every_admitted_outcome_has_one_final_sample() {
        use axum::http::StatusCode;
        let json_request = |path: &str, value: serde_json::Value| {
            axum::http::Request::post(path)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(serde_json::to_vec(&value).unwrap()))
                .unwrap()
        };
        let unlimited = jbotci_server::ServerPolicy::default();
        let one_byte = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(NonZeroUsize::MIN);
        let gentufa = serde_json::json!({"text": "mi klama", "options": jbotci_web_core::GentufaWebOptions::default()});
        let mcp = |text: &str| {
            serde_json::json!({
                "jsonrpc": "2.0", "id": 0, "method": "tools/call",
                "params": {"name": "gentufa", "arguments": {"text": text, "format": "tree"}}
            })
        };
        let gimfihi = serde_json::json!({
            "sources": [{"language": "eng", "word": "ˈkla.ma", "weight": 100}],
            "scorer": "phonetic", "c-vwl": 8.0, "shapes": ["ccvcv"],
            "check-collisions": "none", "count": 1, "highlight": "klama", "format": "json"
        });
        let cases = vec![
            (
                json_request("/api/gentufa", gentufa.clone()),
                one_byte.clone(),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                axum::http::Request::get("/jbotci/gentufa.png?text=perhaps")
                    .body(axum::body::Body::empty())
                    .unwrap(),
                unlimited.clone(),
                StatusCode::BAD_REQUEST,
            ),
            (
                json_request("/api/gentufa", gentufa),
                unlimited.clone(),
                StatusCode::OK,
            ),
            (
                json_request("/api/gimfihi", gimfihi),
                unlimited
                    .clone()
                    .with_data(bityzba::data! { text_bytes: 64 * 1024 * 1024, response_bytes: 64 * 1024 * 1024 })
                    .with_request_memory_bytes_for_probe(
                        NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>())
                            .unwrap(),
                    ),
                StatusCode::OK,
            ),
            (
                axum::http::Request::get("/jbotci/gentufa.svg?text=mi+klama")
                    .body(axum::body::Body::empty())
                    .unwrap(),
                unlimited.clone(),
                StatusCode::OK,
            ),
            (
                axum::http::Request::get("/jbotci/gentufa.png?text=mi+klama")
                    .body(axum::body::Body::empty())
                    .unwrap(),
                unlimited.clone(),
                StatusCode::OK,
            ),
            (
                json_request("/mcp", mcp("mi klama")),
                unlimited.clone(),
                StatusCode::OK,
            ),
            (
                json_request("/mcp", mcp("perhaps")),
                unlimited.clone(),
                StatusCode::OK,
            ),
            (
                json_request("/mcp", mcp("mi klama")),
                one_byte.clone(),
                StatusCode::OK,
            ),
            (
                json_request(
                    "/api/gentufa",
                    serde_json::json!({"text": "mi klama", "options": jbotci_web_core::GentufaWebOptions::default()}),
                ),
                unlimited
                    .clone()
                    .with_data(bityzba::data! { response_bytes: 64 }),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
        ];
        for (request, policy, expected) in cases {
            let (_, body) = probe_request(request, policy, expected).await;
            if expected == StatusCode::OK {
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) {
                    if value.get("jsonrpc").is_some() {
                        assert!(value.get("result").is_some());
                    }
                }
            }
        }
        let (_, body) = probe_request(
            json_request("/mcp", mcp("perhaps")),
            unlimited.clone(),
            StatusCode::OK,
        )
        .await;
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["result"]["isError"], true);

        let (_, body) = probe_request(
            json_request("/mcp", mcp("mi klama")),
            one_byte,
            StatusCode::OK,
        )
        .await;
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["structuredContent"]["error"]["code"],
            "memory_limit_exceeded"
        );
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn a_request_without_admission_has_no_sample() {
        use tower::ServiceExt;
        let policy = jbotci_server::ServerPolicy::default()
            .with_data(bityzba::data! { source_field_units: 1 });
        let (app, probe) = jbotci_server::router_with_policy_for_probe(probe_config(), policy);
        let response = app
            .oneshot(
                axum::http::Request::post("/api/gentufa")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::to_vec(&serde_json::json!({
                            "text": "mi klama", "options": jbotci_web_core::GentufaWebOptions::default()
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        drop(response);
        assert!(probe.finish(std::time::Duration::ZERO).await.is_empty());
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
            b"The operation exceeds the server memory limit."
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

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn meaning_cukta_card_projection_is_the_only_stage_that_crosses() {
        let output = jbotci_cll::CuktaSearchOutput {
            mode: jbotci_cll::CuktaSearchMode::Meaning,
            query: "water".to_owned(),
            count: 1,
            matches: vec![jbotci_cll::CllSearchMatch {
                chunk_index: 0,
                rank: 1,
                similarity: None,
                chunk: bityzba::new!(struct jbotci_cll::CllSearchChunk {
                    kind: jbotci_cll::CllSearchChunkKind::Section,
                    role: None,
                    section_id: "1".to_owned(),
                    anchor_id: "1".to_owned(),
                    section_number: Some("1".to_owned()),
                    section_title: "Water".to_owned(),
                    label: "water".to_owned(),
                    text: "x".repeat(1024 * 1024),
                    tagged_words: Default::default(),
                }),
            }],
            message: None,
            has_more: false,
        };
        let mut empty = output.clone();
        empty.matches.clear();
        empty.count = 0;
        let before = jbotci_server::measure_cukta_projection_for_probe(
            empty,
            NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>()).unwrap(),
        )
        .await;
        assert_eq!(before.tool_status, "success");
        let before_peak = before.usage.unwrap().peak;
        let probe = jbotci_server::measure_cukta_projection_for_probe(
            output,
            NonZeroUsize::new(before_peak).unwrap(),
        )
        .await;
        assert_eq!(probe.tool_status, "memory_limit_exceeded");
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn private_edit_body_preparation_is_the_final_stage_that_crosses() {
        let reason = "reason ".repeat(96 * 1024);
        let encoding_policy = jbotci_server::ServerPolicy::default()
            .with_data(bityzba::data! { response_bytes: 128 })
            .with_request_memory_bytes_for_probe(
                NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>())
                    .unwrap(),
            );
        let encoded =
            jbotci_server::measure_private_note_for_probe(reason.clone(), encoding_policy).await;
        assert_eq!(encoded.tool_status, "encoded");
        assert!(encoded.requests.is_empty());
        let encoded_peak = encoded.usage.unwrap().peak;
        let refused = jbotci_server::measure_private_note_for_probe(
            reason,
            jbotci_server::ServerPolicy::default()
                .with_request_memory_bytes_for_probe(NonZeroUsize::new(encoded_peak).unwrap()),
        )
        .await;
        assert_eq!(refused.tool_status, "memory_limit_exceeded");
        assert_eq!(refused.requests.len(), 1);
        assert!(
            String::from_utf8_lossy(&refused.requests[0].body)
                .contains("The operation exceeds the server memory limit.")
        );
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn public_edit_body_preparation_is_the_final_stage_that_crosses() {
        let text = "mi klama lo zarci ".repeat(200);
        let encoding_policy = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(
                NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>())
                    .unwrap(),
            );
        let encoded = jbotci_server::measure_gentufa_preparation_for_probe(
            text.clone(),
            None,
            false,
            encoding_policy,
        )
        .await;
        assert!(encoded.tool_status.starts_with("gentufa · brackets"));
        assert!(encoded.clear_before_encoding);
        let before = encoded.before_encoding.expect("before encoding");
        let after = encoded.after_encoding.expect("after encoding");
        assert!(before.peak < after.peak, "{before:?} {after:?}");
        let budget = after.peak - 1;
        let refused = jbotci_server::measure_gentufa_preparation_for_probe(
            text,
            None,
            false,
            jbotci_server::ServerPolicy::default()
                .with_request_memory_bytes_for_probe(NonZeroUsize::new(budget).unwrap()),
        )
        .await;
        assert_eq!(refused.tool_status, "memory_limit_exceeded");
        assert!(refused.clear_before_encoding);
        assert!(refused.crossed_during_encoding);
        assert!(refused.before_encoding.unwrap().peak < budget);
        let memory_requests = refused
            .requests
            .iter()
            .filter(|request| {
                String::from_utf8_lossy(&request.body)
                    .contains("The operation exceeds the server memory limit.")
            })
            .count();
        assert_eq!(memory_requests, 1, "{:?}", refused.requests);
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn empty_private_note_probe_stays_bounded() {
        let probe = jbotci_server::measure_private_note_for_probe(
            String::new(),
            jbotci_server::ServerPolicy::default()
                .with_request_memory_bytes_for_probe(NonZeroUsize::new(64 * 1024).unwrap()),
        )
        .await;
        assert_eq!(probe.tool_status, "encoded");
        assert!(probe.usage.is_some());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_allocator_records_a_crossing_after_morphology() {
        let request = jbotci_web_core::GentufaWebRequest {
            text: format!("{}ku", "tu'e ".repeat(20)),
            options: Default::default(),
        };
        let source = jbotci_source::IndexedSource::borrowed(&request.text);
        let warm = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let morphology_peak = with_budget_scope(Arc::clone(&warm), || {
            let cancellation = warm.cancellation_token();
            let morphology = jbotci_web_core::analyze_gentufa_morphology_indexed(
                &source,
                &request.options,
                &cancellation,
            )
            .unwrap();
            let peak = warm.snapshot_for_test().peak;
            drop(morphology);
            peak
        });
        let account = Arc::new(BudgetAccount::standalone(
            NonZeroUsize::new(morphology_peak).unwrap(),
        ));
        let (stage, crossed) = with_budget_scope(Arc::clone(&account), || {
            let cancellation = account.cancellation_token();
            let mut stage = "morphology";
            let morphology = jbotci_web_core::analyze_gentufa_morphology_indexed(
                &source,
                &request.options,
                &cancellation,
            )
            .unwrap();
            assert!(
                !account.memory_limit_exceeded(),
                "unexpected first crossing stage: {stage}"
            );
            stage = "after morphology";
            let analysis = jbotci_web_core::complete_gentufa_indexed_analysis(
                &source,
                &request.options,
                morphology,
                &cancellation,
            );
            drop(analysis);
            (stage, account.memory_limit_exceeded())
        });
        assert!(
            crossed,
            "the stage after morphology must cross the morphology-only budget"
        );
        assert_eq!(stage, "after morphology");
    }

    /// A parse interns its diagnostic payloads on its own thread. Once the
    /// parse result drops, the account that ran the parse owns no live bytes,
    /// also for a later parse on the same thread (#1335).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_finished_parse_leaves_no_charged_bytes() {
        let request = jbotci_web_core::GentufaWebRequest {
            text: "lu mi klama su do cusku li'u".to_owned(),
            options: Default::default(),
        };
        let source = jbotci_source::IndexedSource::borrowed(&request.text);
        for parse in ["first", "second"] {
            let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
            with_budget_scope(Arc::clone(&account), || {
                let cancellation = account.cancellation_token();
                let morphology = jbotci_web_core::analyze_gentufa_morphology_indexed(
                    &source,
                    &request.options,
                    &cancellation,
                )
                .unwrap();
                let analysis = jbotci_web_core::complete_gentufa_indexed_analysis(
                    &source,
                    &request.options,
                    morphology,
                    &cancellation,
                );
                drop(analysis);
            });
            let usage = account.snapshot_for_test();
            assert!(usage.peak > 0, "the {parse} parse ran in the scope");
            assert_eq!(usage.live, 0, "live bytes after the {parse} parse");
        }
    }

    /// A process table that a request builds belongs to no request: the
    /// account that is active while it builds is not charged (#1335).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_process_table_built_in_a_scope_is_not_charged() {
        static TABLE: jbotci_process_table::ProcessTable<Vec<u8>> =
            jbotci_process_table::ProcessTable::new(|| vec![7; 4096]);
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let read = with_budget_scope(Arc::clone(&account), || (TABLE.len(), TABLE[4095]));
        assert_eq!(read, (4096, 7), "the table is readable");
        let usage = account.snapshot_for_test();
        assert_eq!((usage.live, usage.peak), (0, 0));
    }

    /// The control for the test above: the same table as a raw `LazyLock`
    /// stays charged to the request that built it. So the test above can
    /// tell the two apart.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_raw_lazy_static_built_in_a_scope_stays_charged() {
        static RAW: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| vec![7; 4096]);
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        let read = with_budget_scope(Arc::clone(&account), || (RAW.len(), RAW[4095]));
        assert_eq!(read, (4096, 7));
        assert!(account.snapshot_for_test().live >= 4096);
    }

    /// A block that a request owns keeps its owner when it grows while a
    /// process table builds, and its bytes come back when it drops.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_request_block_grown_during_a_table_build_stays_charged() {
        thread_local! {
            static BLOCK: std::cell::RefCell<Option<Vec<u8>>> =
                const { std::cell::RefCell::new(None) };
        }
        // The first access registers the slot's destructor, which can
        // allocate. It happens here, outside the account.
        BLOCK.with(|_| ());
        let account = Arc::new(BudgetAccount::standalone(NonZeroUsize::MAX));
        with_budget_scope(Arc::clone(&account), || {
            BLOCK.with(|block| *block.borrow_mut() = Some(Vec::with_capacity(16)));
            jbotci_process_table::build_outside_request(|| {
                BLOCK.with(|block| {
                    block
                        .borrow_mut()
                        .as_mut()
                        .expect("the block was stored")
                        .reserve(1 << 16)
                })
            });
        });
        assert!(
            account.snapshot_for_test().live >= 1 << 16,
            "the grown block stays charged to its account"
        );
        drop(BLOCK.with(|block| block.borrow_mut().take()));
        assert_eq!(account.snapshot_for_test().live, 0);
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn issue_rows_stop_on_memory_and_leave_the_server_healthy() {
        use tower::ServiceExt;
        let ordinary = jbotci_server::router(test_config());
        let policy = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(NonZeroUsize::new(4 * 1024 * 1024).unwrap());
        // Initialize shared grammar caches outside admissions so the 4 MiB
        // probe measures per-request work rather than one-time registration.
        let request = jbotci_web_core::GentufaWebRequest {
            text: "coi".to_owned(),
            options: Default::default(),
        };
        let warm = jbotci_web_core::parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        drop(warm);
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
            let admitted_again = gentufa_response(&app, String::new()).await;
            assert_eq!(
                admitted_again.status(),
                axum::http::StatusCode::OK,
                "headers: {:?}",
                admitted_again.headers()
            );
            drop(admitted_again);
            let response = gentufa_response(&ordinary, "mi klama".to_owned()).await;
            assert_eq!(response.status(), axum::http::StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
                .await
                .unwrap();
            drop(body);
        }
    }
}

#[cfg(all(
    test,
    feature = "memory_probe",
    not(feature = "benchmark_system_allocator")
))]
mod memory_measurement_tests {
    use std::io::Write;
    use std::num::NonZeroUsize;
    use std::path::{Path, PathBuf};

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_server::memory::MemoryUsage;
    use jbotci_server::{FinalSample, MemoryProbe};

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
        tool_status: String,
        error: Option<String>,
    }

    #[invariant(true)]
    struct ProbeResponse {
        usage: Option<MemoryUsage>,
        status: axum::http::StatusCode,
        tool_status: String,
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
    async fn final_usage(probe: &MemoryProbe) -> MemoryUsage {
        let samples = probe.finish(std::time::Duration::from_secs(30)).await;
        match samples.as_slice() {
            [FinalSample::Finished(usage)] => *usage,
            _ => panic!("final memory measurement failed: {samples:?}"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn measure_mcp(
        app: &axum::Router,
        probe: &MemoryProbe,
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
        let status = response.status();
        let error = response
            .headers()
            .get("x-jbotci-error")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let tool_status = if value["result"]["isError"] == true {
            value["result"]["structuredContent"]["error"]["code"]
                .as_str()
                .unwrap_or("tool_error")
                .to_owned()
        } else {
            "success".to_owned()
        };
        drop(body);
        let usage = final_usage(probe).await;
        ProbeResponse {
            usage: Some(usage),
            status,
            tool_status,
            error,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn http_probe(
        app: &axum::Router,
        probe: &MemoryProbe,
        request: axum::http::Request<axum::body::Body>,
    ) -> ProbeResponse {
        use tower::ServiceExt;
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let error = response
            .headers()
            .get("x-jbotci-error")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let tool_status = if status.is_success() {
            "success".to_owned()
        } else {
            error.clone().unwrap_or_else(|| status.to_string())
        };
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024)
            .await
            .unwrap();
        drop(body);
        let usage = final_usage(probe).await;
        ProbeResponse {
            usage: Some(usage),
            status,
            tool_status,
            error,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn measure_rest(
        app: &axum::Router,
        probe: &MemoryProbe,
        text: String,
        dialect: Option<String>,
    ) -> ProbeResponse {
        let request = jbotci_web_core::GentufaWebRequest {
            text,
            options: jbotci_web_core::GentufaWebOptions {
                dialect,
                ..Default::default()
            },
        };
        http_probe(
            app,
            probe,
            axum::http::Request::post("/api/gentufa")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    serde_json::to_vec(&request).unwrap(),
                ))
                .unwrap(),
        )
        .await
    }

    #[requires(true)]
    #[ensures(true)]
    async fn measure_export(
        app: &axum::Router,
        probe: &MemoryProbe,
        text: String,
        dialect: Option<String>,
        format: jbotci_web_core::GentufaExportFormat,
    ) -> ProbeResponse {
        let state = jbotci_web_core::GentufaWebState {
            text,
            dialect,
            ..Default::default()
        };
        let uri = jbotci_web_core::gentufa_export_url(
            "",
            &state,
            format,
            jbotci_web_core::GentufaOrthography::Latin,
        );
        http_probe(
            app,
            probe,
            axum::http::Request::get(uri)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
    }

    #[invariant(true)]
    #[derive(Clone, serde::Deserialize)]
    struct MeasurementSelection {
        path: String,
        dialect_mode: String,
        dialect: Option<String>,
        peak: Option<usize>,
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
        let usage = response
            .usage
            .unwrap_or_else(|| panic!("missing memory measurement for {format} {}", test_case.id));
        let row = MeasurementRow {
            id: test_case.id.clone(),
            path: loaded.path.display().to_string(),
            dialect_mode,
            dialect: (dialect_mode == "fixture")
                .then(|| test_case.dialect.clone())
                .flatten(),
            format,
            utf16_units: text.encode_utf16().count(),
            peak: Some(usage.peak),
            live: Some(usage.live),
            status: response.status.as_u16(),
            tool_status: response.tool_status,
            error: response.error,
        };
        serde_json::to_writer(&mut *output, &row).unwrap();
        output.write_all(b"\n").unwrap();
        // A finished request owns no live bytes (#1335). The row is written
        // first, so the output file shows the failing row.
        if usage.live != 0 {
            output.flush().unwrap();
            panic!(
                "{} live request bytes after the admission for {format} {}",
                usage.live, test_case.id
            );
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn representative_sizing_rows_end_with_no_live_request_bytes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("tests/fixtures");
        let policy = jbotci_server::ServerPolicy::default()
            .with_request_memory_bytes_for_probe(
                NonZeroUsize::new((isize::MAX as usize) - 2 * std::mem::size_of::<usize>())
                    .unwrap(),
            )
            .with_source_total_units_for_probe(usize::MAX)
            .with_deadline_for_probe(std::time::Duration::from_secs(3600));
        let (app, probe) =
            jbotci_server::router_with_policy_for_probe(measurement_config(), policy.clone());
        let mut live = Vec::new();
        // The first row of the real-text sweep, in every MCP format.
        let mcp_path = root.join("adhoc/issues/issue-340-su-lu-boundary.toml");
        let loaded = xtask_common::fixtures::load_fixture_path(&mcp_path).unwrap();
        let text = cut_to_server_units(&loaded.test_case.lojban);
        for format in ["tree", "brackets", "plain", "raw", "json", "svg", "png"] {
            let response = measure_mcp(&app, &probe, text.clone(), None, format).await;
            live.push((format, response.usage.expect("MCP final sample").live));
        }
        // The same text as a Discord publication. The representation text
        // below is too long to publish, so only this row assembles a message
        // and holds the admission in it.
        for (label, diagram) in [
            ("discord-text-published", false),
            ("discord-image-published", true),
        ] {
            let probe = jbotci_server::measure_gentufa_publication_for_probe(
                text.clone(),
                None,
                diagram,
                policy.clone(),
            )
            .await;
            assert!(
                probe.after_encoding.is_some(),
                "{label} assembles a message: {}",
                probe.tool_status
            );
            live.push((label, probe.usage.expect("Discord final sample").live));
        }
        // The first row of the representation sweep, in every other form.
        let representation_path = root.join("cll/chrestomathy/alice01.toml");
        let loaded = xtask_common::fixtures::load_fixture_path(&representation_path).unwrap();
        let text = cut_to_server_units(&loaded.test_case.lojban);
        let response = measure_rest(&app, &probe, text.clone(), None).await;
        live.push(("rest", response.usage.expect("REST final sample").live));
        for (label, format) in [
            ("export-svg", jbotci_web_core::GentufaExportFormat::Svg),
            ("export-png", jbotci_web_core::GentufaExportFormat::Png),
        ] {
            let response = measure_export(&app, &probe, text.clone(), None, format).await;
            live.push((label, response.usage.expect("export final sample").live));
        }
        for (label, diagram) in [("discord-text", false), ("discord-image", true)] {
            let probe = jbotci_server::measure_gentufa_publication_for_probe(
                text.clone(),
                None,
                diagram,
                policy.clone(),
            )
            .await;
            live.push((label, probe.usage.expect("Discord final sample").live));
        }
        live.retain(|(_, bytes)| *bytes != 0);
        assert!(
            live.is_empty(),
            "live request bytes after the admission: {live:?}"
        );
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
        let (app, probe) =
            jbotci_server::router_with_policy_for_probe(measurement_config(), policy);
        let formats = [
            "tree",
            "brackets",
            "plain",
            "mekso/gfm",
            "mekso/mathml",
            "raw",
            "json",
            "svg",
            "png",
        ];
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
                    let response =
                        measure_mcp(&app, &probe, text.clone(), dialect.clone(), format).await;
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

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    #[ignore = "top-200 representation measurement; set INPUT and OUTPUT"]
    async fn measure_top_real_text_representations() {
        use std::io::BufRead;

        let input = std::env::var_os("JBOTCI_MEMORY_MEASUREMENT_INPUT")
            .map(PathBuf::from)
            .expect("the complete MCP measurement JSONL");
        let mut selected =
            std::collections::HashMap::<(String, String), MeasurementSelection>::new();
        for line in std::io::BufReader::new(std::fs::File::open(input).unwrap()).lines() {
            let row: MeasurementSelection = serde_json::from_str(&line.unwrap()).unwrap();
            let key = (row.path.clone(), row.dialect_mode.clone());
            selected
                .entry(key)
                .and_modify(|current| {
                    if row.peak > current.peak {
                        *current = row.clone();
                    }
                })
                .or_insert(row);
        }
        let mut selected = selected.into_values().collect::<Vec<_>>();
        selected.sort_by_key(|row| std::cmp::Reverse(row.peak));
        selected.truncate(200);
        assert_eq!(selected.len(), 200);
        let output_path = std::env::var_os("JBOTCI_MEMORY_MEASUREMENT_OUTPUT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from("/build/jbotci/scratch/issue-1308/representation-memory.jsonl")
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
        let (app, probe) =
            jbotci_server::router_with_policy_for_probe(measurement_config(), policy.clone());
        for selection in selected {
            let loaded =
                xtask_common::fixtures::load_fixture_path(Path::new(&selection.path)).unwrap();
            let text = cut_to_server_units(&loaded.test_case.lojban);
            let dialect_mode = match selection.dialect_mode.as_str() {
                "default" => "default",
                "fixture" => "fixture",
                other => panic!("unknown dialect mode {other}"),
            };
            let response =
                measure_rest(&app, &probe, text.clone(), selection.dialect.clone()).await;
            write_measurement(
                &mut output,
                &loaded,
                dialect_mode,
                "rest",
                text.clone(),
                response,
            );
            for (label, format) in [
                ("export-svg", jbotci_web_core::GentufaExportFormat::Svg),
                ("export-png", jbotci_web_core::GentufaExportFormat::Png),
            ] {
                let response = measure_export(
                    &app,
                    &probe,
                    text.clone(),
                    selection.dialect.clone(),
                    format,
                )
                .await;
                write_measurement(
                    &mut output,
                    &loaded,
                    dialect_mode,
                    label,
                    text.clone(),
                    response,
                );
            }
            for (label, diagram) in [("discord-text", false), ("discord-image", true)] {
                let probe = jbotci_server::measure_gentufa_publication_for_probe(
                    text.clone(),
                    selection.dialect.clone(),
                    diagram,
                    policy.clone(),
                )
                .await;
                let response = ProbeResponse {
                    usage: probe.usage,
                    status: axum::http::StatusCode::OK,
                    tool_status: probe.tool_status,
                    error: None,
                };
                write_measurement(
                    &mut output,
                    &loaded,
                    dialect_mode,
                    label,
                    text.clone(),
                    response,
                );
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
    async fn run_tool(
        app: &axum::Router,
        #[cfg(feature = "memory_probe")] probe: &jbotci_server::MemoryProbe,
        #[cfg(not(feature = "memory_probe"))] _probe: &(),
        text: &str,
    ) -> (Vec<u8>, Option<usize>) {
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
        let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec();
        #[cfg(feature = "memory_probe")]
        let peak = match probe
            .finish(std::time::Duration::from_secs(30))
            .await
            .as_slice()
        {
            [jbotci_server::FinalSample::Finished(usage)] => Some(usage.peak),
            samples => panic!("final memory measurement failed: {samples:?}"),
        };
        #[cfg(not(feature = "memory_probe"))]
        let peak = None;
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
        let config = jbotci_server::ServerConfig::new(
            "127.0.0.1:0".parse().unwrap(),
            "/",
            std::path::PathBuf::from("public"),
        );
        #[cfg(feature = "memory_probe")]
        let (app, probe) = jbotci_server::router_with_policy_for_probe(config, policy);
        #[cfg(not(feature = "memory_probe"))]
        let (app, probe) = (jbotci_server::router_with_policy(config, policy), ());
        for (label, text, iterations) in [
            ("mi-klama", "mi klama".to_owned(), 16),
            ("nested-valid", format!("{}mi klama", "tu'e ".repeat(30)), 3),
            ("nested-error", format!("{}ku", "tu'e ".repeat(20)), 2),
        ] {
            let _ = run_tool(&app, &probe, &text).await;
            let before = resource_usage();
            let mut digest = Sha256::new();
            let mut peak = 0;
            for _ in 0..iterations {
                let (bytes, request_peak) = run_tool(&app, &probe, &text).await;
                digest.update(&bytes);
                peak = peak.max(request_peak.unwrap_or(0));
            }
            let after = resource_usage();
            println!(
                "{{\"allocator\":{:?},\"text\":{:?},\"iterations\":{},\"cpu_ns\":{},\"peak_live\":{},\"peak_rss\":{},\"response_sha256\":{:?}}}",
                if cfg!(feature = "benchmark_system_allocator") {
                    "system"
                } else {
                    "counting"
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
