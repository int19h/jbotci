use std::path::Path;

use super::super::*;
use jbotci_embeddings::SetupProgressPhase;

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn run_setup<WOut: Write>(
    input: SetupInput,
    stdout: &mut WOut,
    progress_policy: CliProgressPolicy,
) -> Result<CliStatus> {
    if !input.embedding {
        bail!("Choose at least one setup task, e.g. `jbotci setup --embedding`.");
    }
    let options = SetupOptions {
        reuse_index_dir: input.reuse_index_dir,
        protected_index_dirs: input.protected_index_dirs,
        adopt_legacy_pack: input.adopt_legacy_pack,
        model_key: input.model,
        force: input.force,
        use_precomputed: input.use_precomputed.into(),
        skip_validation: input.skip_validation,
        index_dir: input.index_dir,
        model_dir: input.model_dir,
        ..SetupOptions::default()
    };
    run_setup_with_options(
        &options,
        input.report_json.as_deref(),
        stdout,
        progress_policy,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_setup_with_options<WOut: Write>(
    options: &SetupOptions,
    report_json: Option<&Path>,
    stdout: &mut WOut,
    progress_policy: CliProgressPolicy,
) -> Result<CliStatus> {
    let mut reporter = CliSetupProgressReporter::new(progress_policy.embedding_setup);
    let mut in_index_download = false;
    let mut progress = |progress: SetupProgress| {
        match progress.phase {
            SetupProgressPhase::DownloadingIndex => in_index_download = true,
            SetupProgressPhase::ValidatingIndex | SetupProgressPhase::Error => {}
            _ => in_index_download = false,
        }
        reporter.update(&progress);
    };
    let report = match setup_embeddings_with_progress(options, &mut progress) {
        Ok(report) => {
            reporter.finish();
            report
        }
        Err(error) => {
            reporter.fail();
            return Err(anyhow!(format_cli_setup_failure(
                &error.to_string(),
                in_index_download
            )));
        }
    };
    if let Some(path) = report_json {
        jbotci_embeddings::write_json_file(path, &report)?;
    }
    writeln!(
        stdout,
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
    )?;
    for counts in &report.row_counts {
        writeln!(
            stdout,
            "{}: reused {} rows, embedded {} rows, resumed {} rows",
            counts.corpus_id, counts.reused, counts.embedded, counts.resumed
        )?;
    }
    Ok(CliStatus::Success)
}

#[requires(!cause.is_empty())]
#[ensures(!ret.is_empty())]
fn format_cli_setup_failure(cause: &str, failed_index_download: bool) -> String {
    if !failed_index_download {
        return cause.to_owned();
    }
    let trimmed = cause.trim_end();
    if trimmed.ends_with('.') {
        format!("{trimmed} To retry, run the same command again.")
    } else {
        format!("{trimmed}. To retry, run the same command again.")
    }
}

#[invariant(true)]
#[derive(Debug)]
struct CliSetupProgressReporter {
    job: Option<std::sync::Arc<clx::progress::ProgressJob>>,
    determinate: bool,
}

impl CliSetupProgressReporter {
    #[requires(true)]
    #[ensures(enabled -> ret.job.is_some() || clx::progress::is_disabled())]
    fn new(enabled: bool) -> Self {
        if !enabled || clx::progress::is_disabled() {
            return Self {
                job: None,
                determinate: false,
            };
        }
        let job = ProgressJobBuilder::new()
            .body("{{ spinner() }} {{ message }} {{ detail | flex }}")
            .prop("message", "Embedding setup")
            .prop("detail", "")
            .start();
        Self {
            job: Some(job),
            determinate: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn update(&mut self, progress: &SetupProgress) {
        let Some(job) = &self.job else {
            return;
        };
        let detail = cli_setup_progress_detail(progress);
        if let (Some(loaded), Some(total)) = (progress.loaded, progress.total) {
            if !self.determinate {
                job.set_body("{{ spinner() }} {{ message }} {{ detail | flex }} {{ progress_bar(flex=true) }}");
                self.determinate = true;
            }
            job.progress_total(usize::try_from(total).unwrap_or(usize::MAX));
            job.progress_current(usize::try_from(loaded).unwrap_or(usize::MAX));
        } else if self.determinate {
            job.set_body("{{ spinner() }} {{ message }} {{ detail | flex }}");
            self.determinate = false;
        }
        job.message(&progress.label);
        job.prop("detail", &detail);
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(&mut self) {
        if let Some(job) = &self.job {
            job.set_status(ProgressStatus::Done);
            clx::progress::stop_clear();
        }
        self.job = None;
    }

    #[requires(true)]
    #[ensures(true)]
    fn fail(&mut self) {
        if let Some(job) = &self.job {
            job.set_status(ProgressStatus::Failed);
            clx::progress::stop_clear();
        }
        self.job = None;
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn cli_setup_progress_detail(progress: &SetupProgress) -> String {
    if let (Some(loaded), Some(total)) = (progress.loaded, progress.total) {
        return match progress.kind.as_str() {
            "download" | "validate" => format!("{} / {}", human_bytes(loaded), human_bytes(total)),
            _ => format!("{loaded}/{total} rows"),
        };
    }
    if progress.detail.is_empty() {
        return progress.label.clone();
    }
    progress.detail.clone()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cli_setup_catalog_503_prints_retry_guidance_with_no_output_or_report() {
        let listener = jbotci_test_helpers::stub_io::bind_loopback(TcpListener::bind)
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
        let report_path = root.path().join("setup-report.json");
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
            use_precomputed: jbotci_embeddings::UsePrecomputed::Auto,
            skip_validation: true,
            index_dir: Some(index_dir),
            model_dir: Some(model_dir),
            precomputed_base_url: format!("http://{address}"),
            ..SetupOptions::default()
        };
        let mut stdout = Vec::new();
        let error = run_setup_with_options(
            &options,
            Some(&report_path),
            &mut stdout,
            CliProgressPolicy::disabled(),
        )
        .expect_err("catalog 503 fails CLI setup")
        .to_string();
        worker.join().expect("503 server thread finishes");

        let expected_cause =
            format!("failed to fetch `http://{address}/catalog.json`: http status: 503");
        assert!(stdout.is_empty(), "{}", String::from_utf8_lossy(&stdout));
        assert!(!report_path.exists());
        assert_eq!(error.matches(&expected_cause).count(), 1, "{error}");
        assert_eq!(
            error
                .matches("To retry, run the same command again.")
                .count(),
            1,
            "{error}"
        );
        assert_eq!(
            format!("jbotci: {error}\n"),
            format!("jbotci: {expected_cause}. To retry, run the same command again.\n")
        );

        let unknown = SetupOptions {
            model_key: "unknown-model".to_owned(),
            ..SetupOptions::default()
        };
        let mut unknown_stdout = Vec::new();
        let unknown_error = run_setup_with_options(
            &unknown,
            None,
            &mut unknown_stdout,
            CliProgressPolicy::disabled(),
        )
        .expect_err("unknown model fails")
        .to_string();
        assert!(unknown_stdout.is_empty());
        assert!(unknown_error.contains("unsupported embedding model"));
        assert!(!unknown_error.contains("To retry, run the same command again."));

        std::fs::write(&model_path, b"x").expect("corrupt model");
        let bad_model = SetupOptions {
            skip_validation: false,
            ..options
        };
        let mut bad_stdout = Vec::new();
        let bad_error = run_setup_with_options(
            &bad_model,
            None,
            &mut bad_stdout,
            CliProgressPolicy::disabled(),
        )
        .expect_err("bad model fails")
        .to_string();
        assert!(bad_stdout.is_empty());
        assert!(!bad_error.contains("To retry, run the same command again."));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cli_setup_remote_miss_and_outdated_manifests_stderr_omit_local_advice() {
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
            let listener = jbotci_test_helpers::stub_io::bind_loopback(TcpListener::bind)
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
            let mut stdout = Vec::new();
            let error =
                run_setup_with_options(&options, None, &mut stdout, CliProgressPolicy::disabled())
                    .expect_err("remote setup fails")
                    .to_string();
            worker.join().expect("server thread finishes");

            assert!(stdout.is_empty(), "{label}");
            let full_stderr = format!("jbotci: {error}\n");
            let expected_stderr =
                format!("jbotci: {expected_cause}. To retry, run the same command again.\n");
            assert_eq!(full_stderr, expected_stderr, "{label}");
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
