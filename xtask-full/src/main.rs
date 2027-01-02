#![recursion_limit = "1024"]

mod r2_publish;
mod r2_skip;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::num::{NonZeroU16, NonZeroUsize};
use std::path::{Component, Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, invariant, new, requires, try_new,
};
use clap::{Args, Parser, Subcommand, ValueEnum};
use clx::progress::{ProgressJobBuilder, ProgressStatus};
use jbotci_cll::{
    CllExample, CllExampleLineKind, CllSectionNumber, CllSite, chrestomathy_section_texts,
    cll_lookup_section, embedded_cll_site,
};
use jbotci_diagnostics::{Diagnostic, DiagnosticSeverity};
use jbotci_dictionary::import::parse_lensisku_json;
use jbotci_hex::{HexAlphabet, HexDecodeError};
use jbotci_morphology::{
    MorphologyError, MorphologyOptions, MorphologyWarning, WordLike,
    segment_words_with_modifiers_recovered_with_options_and_source_id,
    segment_words_with_modifiers_with_options_and_source_id,
    segment_words_with_modifiers_with_options_and_source_id_attempt, word_like_syntax_eq,
};
use jbotci_output::{
    BracketRenderOptions, JsonRenderOptions, LojbanOrthography, TreeRenderOptions,
    compact_generated_model_json_string_with_options, compact_morphology_json_string_with_options,
    pretty_generated_model_brackets_with_options, pretty_generated_model_tree_with_options,
    pretty_morphology_brackets_with_options, pretty_morphology_tree_with_options,
};
use jbotci_semantics::references::{
    FixturePlaceSlot, FixtureReferenceTarget, FixtureSpanKey, ReferenceFixtureProjection,
    analyze_generated_references,
};
use jbotci_source::{IndexedSource, SourceId};
use jbotci_syntax::{
    ParseOptions, SyntaxError, SyntaxWarning,
    parse_syntax_tree_generated_model_with_source_and_options,
    parse_syntax_tree_recovered_with_source_and_options, parse_syntax_tree_with_source_and_options,
};
use jbotci_tree::RecoveryItemState;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;
use xtask_common::fixtures::{
    self, CllFormerExample, CllLojbanDivergence, CllSelector, ExpectationStatus, Expectations,
    Facet, FacetResult, FixtureBackend, FixtureProfile, FixtureSelector, FixtureSelectorData,
    LoadedTestCase, MorphologyExpectation, MuplisForm, MuplisSelector, Provenance, ProvenanceData,
    RunSummary, SyntaxExpectation, TestCase, TextExpectation, fixture_matches_selector,
    fixture_paths, import_export_file, load_fixture_path, load_profile, validate_fixture_tree,
    visit_fixture_tree, write_fixture_file,
};
use xtask_common::service_worker::{
    RELEASE_SERVICE_WORKER_TEMPLATE, render_release_service_worker,
};
use xtask_common::tree_comparison::remove_source_span_fields;
use xtask_common::web_assets::{WEB_ASSET_SYNC_TEMP_DIR_NAME, remove_web_asset_sync_temp_dir};

const DEFAULT_LENSISKU_SOURCE_LANGUAGE: &str = "jbo";
const LENSISKU_TOKEN_ENV: &str = "LENSISKU_TOKEN";
const LENSISKU_USERNAME_ENV: &str = "LENSISKU_USERNAME";
const LENSISKU_PASSWORD_ENV: &str = "LENSISKU_PASSWORD";
const DIOXUS_WEB_PUBLIC_INPUT_DIR: &str = "target/jbotci-web-public";
const SHARED_UI_ASSET_DIR: &str = "crates/jbotci-ui/assets";
const RELEASE_SERVICE_WORKER_FILE_NAME: &str = "service-worker.js";
const WEB_ASSET_SYNC_TEMP_DIR: &str = "target/jbotci-web-public-sync";
// Safari exposes no browser knob for the JS engine stack that also bounds nested wasm calls.
// Issue #913 tightens the previous 192 KiB Node regression budget to the user-accepted 160 KiB.
// This is a proxy budget, not a measurement of physical Safari capacity or a guarantee of iOS
// acceptance. It bounds the host call stack separately from the Wasm linear-memory stack reserve.
const DEFAULT_WASM_STACK_SIZE_KB: usize = 160;
/// Every case the Wasm stack probe knows, kept in step with the `CASES` table in
/// `tests/wasm/gentufa_compute_stack_probe.mjs`. The probe rejects an unknown
/// name, so a drift between the two lists fails the gate rather than silently
/// skipping a case.
const WASM_STACK_TEST_CASES: [&str; 7] = [
    "default-input",
    "simple-valid",
    "recovered-input",
    "natural-stop-recovered-input",
    "issue-913-reported",
    "issue-913-default-settings",
    "nesting-depth-3",
];
const R2_CATALOG_CACHE_CONTROL: &str = "public, max-age=300";
const R2_IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
const F2LLM_VECTOR_PACK_OUT_DIR: &str = ".jbotci-build/r2-web-embeddings-f2llm";
const F2LLM_MODEL_ARTIFACT_ROOT_DIR: &str = ".jbotci-build/f2llm-webgpu-models";
const F2LLM_ONNX_FALLBACK_R2_PREFIX: &str = "models/f2llm-v2-80m-onnx-q4/v1";
const F2LLM_EMBEDDINGS_R2_PREFIX: &str = "embeddings/web/v1";
const F2LLM_REMOTE_CATALOG_URL: &str = "https://assets.jbotci.app/embeddings/web/v1/catalog.json";
const F2LLM_ARTIFACT_ROOT_ENV: &str = "JBOTCI_F2LLM_ARTIFACT_ROOT";
const GGUF_VECTOR_PACK_OUT_DIR: &str = ".jbotci-build/r2-gguf-embeddings";
const GGUF_INDEX_STAGE_DIR: &str = ".jbotci-build/native-gguf-index";
const GGUF_EMBEDDINGS_R2_PREFIX: &str = "embeddings/gguf/v1";
const GGUF_REMOTE_CATALOG_URL: &str = "https://assets.jbotci.app/embeddings/gguf/v1/catalog.json";
const GGUF_80M_MODEL_KEY: &str = "f2llm-v2-80m-q4-k-m-320";
const GGUF_160M_MODEL_KEY: &str = "f2llm-v2-160m-q4-k-m-640";
const GGUF_DEFAULT_MODEL_KEY: &str = "f2llm-v2-330m-q4-k-m-896";
const GGUF_0_6B_MODEL_KEY: &str = "f2llm-v2-0.6b-q4-k-m-1024";
const GGUF_MODEL_KEYS: &[&str] = &[
    GGUF_80M_MODEL_KEY,
    GGUF_160M_MODEL_KEY,
    GGUF_DEFAULT_MODEL_KEY,
    GGUF_0_6B_MODEL_KEY,
];
const F2LLM_VECTOR_SPACE_KEY: &str = "jbotci-browser-f2llm-q4-f16-windowed-512-v3";
const F2LLM_MAX_SEQUENCE_LENGTH: usize = 512;
const R2_UPLOAD_PARALLELISM: usize = 4;
const DEFAULT_WIKI_SOURCE_URL: &str = "https://mw.lojban.org";
const DEFAULT_WIKI_OUTPUT_DIR: &str = "vendor/lojban-wiki";
const DEFAULT_WIKI_BATCH_SIZE: usize = 50;
const DEFAULT_WIKI_DELAY_MS: u64 = 1000;
const DEFAULT_WIKI_TIMEOUT_MS: u64 = 120_000;
const DEFAULT_WIKI_RETRIES: usize = 8;
const DEFAULT_WIKI_MAXLAG: usize = 5;
const WIKI_USER_AGENT: &str = "jbotci-wiki-vendor/0.1 (https://github.com/int19h/jbotci)";
const WIKI_HTTP_BODY_LIMIT_BYTES: u64 = 256 * 1024 * 1024;
const F2LLM_80M_MODEL_KEY: &str = "f2llm-v2-80m-q4-320";
const F2LLM_160M_MODEL_KEY: &str = "f2llm-v2-160m-q4-640";
const F2LLM_330M_MODEL_KEY: &str = "f2llm-v2-330m-q4-896";
const F2LLM_0_6B_MODEL_KEY: &str = "f2llm-v2-0.6b-q4-1024";
const F2LLM_80M_MODEL_ID: &str = "codefuse-ai/F2LLM-v2-80M";
const F2LLM_80M_Q4_ONNX_RELATIVE: &str = "f2llm-v2-80m-q4-hqq32-transformersjs/onnx/model_q4.onnx";
const F2LLM_80M_DIMENSIONS: usize = 320;
const F2LLM_MODEL_SPECS: &[F2LlmAssetSpec] = &[
    F2LlmAssetSpec {
        id: "80m",
        model_key: F2LLM_80M_MODEL_KEY,
        model_id: F2LLM_80M_MODEL_ID,
        model_revision: "f4a16a11c9f5c8c7e22694653de6ce75430f4538",
        q4_onnx_relative: F2LLM_80M_Q4_ONNX_RELATIVE,
        dimensions: F2LLM_80M_DIMENSIONS,
        parameters_millions: 80,
        webgpu_artifact_dir_name: "f2llm-v2-80m-webgpu",
        webgpu_r2_prefix: "models/f2llm-v2-80m-webgpu/v1",
        include_wasm_runtime: true,
    },
    F2LlmAssetSpec {
        id: "160m",
        model_key: F2LLM_160M_MODEL_KEY,
        model_id: "codefuse-ai/F2LLM-v2-160M",
        model_revision: "60229594f9498ae44c553f1f8cebf32559bc8577",
        q4_onnx_relative: "f2llm-v2-160m-q4-640-q4-hqq32-transformersjs/onnx/model_q4.onnx",
        dimensions: 640,
        parameters_millions: 160,
        webgpu_artifact_dir_name: "f2llm-v2-160m-webgpu",
        webgpu_r2_prefix: "models/f2llm-v2-160m-webgpu/v1",
        include_wasm_runtime: false,
    },
    F2LlmAssetSpec {
        id: "330m",
        model_key: F2LLM_330M_MODEL_KEY,
        model_id: "codefuse-ai/F2LLM-v2-330M",
        model_revision: "e76f54804b54782f5bed93c09f63201e38a1a99b",
        q4_onnx_relative: "f2llm-v2-330m-q4-896-q4-hqq32-transformersjs/onnx/model_q4.onnx",
        dimensions: 896,
        parameters_millions: 330,
        webgpu_artifact_dir_name: "f2llm-v2-330m-webgpu",
        webgpu_r2_prefix: "models/f2llm-v2-330m-webgpu/v1",
        include_wasm_runtime: false,
    },
    F2LlmAssetSpec {
        id: "0.6b",
        model_key: F2LLM_0_6B_MODEL_KEY,
        model_id: "codefuse-ai/F2LLM-v2-0.6B",
        model_revision: "2b4159091278275a3b00d2c39095754d59d7d7de",
        q4_onnx_relative: "f2llm-v2-0_6b-q4-1024-q4-hqq32-transformersjs/onnx/model_q4.onnx",
        dimensions: 1024,
        parameters_millions: 600,
        webgpu_artifact_dir_name: "f2llm-v2-0.6b-webgpu",
        webgpu_r2_prefix: "models/f2llm-v2-0.6b-webgpu/v1",
        include_wasm_runtime: false,
    },
];
static WEB_ASSET_COPY_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy)]
#[invariant(true)]
struct F2LlmAssetSpec {
    id: &'static str,
    model_key: &'static str,
    model_id: &'static str,
    model_revision: &'static str,
    q4_onnx_relative: &'static str,
    dimensions: usize,
    /// Model size in millions of parameters. The parallel vector build starts
    /// the largest model first, because it bounds the total time.
    parameters_millions: u32,
    webgpu_artifact_dir_name: &'static str,
    webgpu_r2_prefix: &'static str,
    include_wasm_runtime: bool,
}

#[derive(Debug, Parser)]
#[command(name = "xtask")]
#[command(about = "Workspace automation for jbotci")]
#[invariant(true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
#[invariant(::FixtureCheck => true)]
#[invariant(::FixtureImport(..) => true)]
#[invariant(::FixtureList(..) => true)]
#[invariant(::CllFixtureMetadataAudit(..) => true)]
#[invariant(::FixtureRewrite(..) => true)]
#[invariant(::ExportLongTextFixtures(..) => true)]
#[invariant(::RefsV0Parity(..) => true)]
#[invariant(::FixtureVectorStats(..) => true)]
#[invariant(::FixtureTest(..) => true)]
#[invariant(::SyntaxParserBenchmark(..) => true)]
#[invariant(::VendorDictionary(..) => true)]
#[invariant(::VendorWiki(..) => true)]
#[invariant(::BuildWebRelease(..) => true)]
#[invariant(::ExportWebEmbeddingCorpus(..) => true)]
#[invariant(::BuildWebEmbeddings(..) => true)]
#[invariant(::BuildF2LlmWebgpuModel(..) => true)]
#[invariant(::BuildF2LlmWebgpuVectors(..) => true)]
#[invariant(::BuildF2LlmWebgpuAssets(..) => true)]
#[invariant(::BuildGgufEmbeddings(..) => true)]
#[invariant(::F2LlmExtractionGate(..) => true)]
#[invariant(::F2LlmGoldenGate(..) => true)]
#[invariant(::F2LlmWasmExportGate(..) => true)]
#[invariant(::DistServer(..) => true)]
#[invariant(::VerifyR2Object(..) => true)]
#[invariant(::PublishWebEmbeddingsR2(..) => true)]
#[invariant(::PublishF2LlmWebgpuR2(..) => true)]
#[invariant(::PublishGgufEmbeddingsR2(..) => true)]
#[invariant(::RenderDockerBuild(..) => true)]
#[invariant(::RenderDockerRun(..) => true)]
#[invariant(::WasmStackTest(..) => true)]
enum Command {
    FixtureCheck {
        #[arg(default_value = "tests/fixtures")]
        path: PathBuf,
    },
    FixtureImport(FixtureImportArgs),
    FixtureList(FixtureRunArgs),
    #[command(name = "cll-fixture-metadata-audit")]
    CllFixtureMetadataAudit(CllFixtureMetadataAuditArgs),
    FixtureRewrite(FixtureRewriteArgs),
    #[command(name = "export-long-text-fixtures")]
    ExportLongTextFixtures(ExportLongTextFixturesArgs),
    RefsV0Parity(RefsV0ParityArgs),
    FixtureVectorStats(FixtureVectorStatsArgs),
    FixtureTest(FixtureRunArgs),
    #[command(name = "syntax-parser-benchmark")]
    SyntaxParserBenchmark(SyntaxParserBenchmarkArgs),
    VendorDictionary(VendorDictionaryArgs),
    VendorWiki(VendorWikiArgs),
    BuildWebRelease(BuildWebReleaseArgs),
    ExportWebEmbeddingCorpus(ExportWebEmbeddingCorpusArgs),
    BuildWebEmbeddings(BuildWebEmbeddingsArgs),
    #[command(name = "build-f2llm-webgpu-model")]
    BuildF2LlmWebgpuModel(BuildF2LlmWebgpuModelArgs),
    #[command(name = "build-f2llm-webgpu-vectors")]
    BuildF2LlmWebgpuVectors(BuildF2LlmWebgpuVectorsArgs),
    /// Build every F2LLM model artifact and the merged four-model vector
    /// pack, without publishing anything.
    #[command(name = "build-f2llm-webgpu-assets")]
    BuildF2LlmWebgpuAssets(BuildF2LlmWebgpuAssetsArgs),
    #[command(name = "build-gguf-embeddings")]
    BuildGgufEmbeddings(BuildGgufEmbeddingsArgs),
    #[command(name = "f2llm-extraction-gate")]
    F2LlmExtractionGate(F2LlmExtractionGateArgs),
    #[command(name = "f2llm-golden-gate")]
    F2LlmGoldenGate(F2LlmGoldenGateArgs),
    #[command(name = "f2llm-wasm-export-gate")]
    F2LlmWasmExportGate(F2LlmWasmExportGateArgs),
    DistServer(DistServerArgs),
    /// Compare one live R2 object with local files without changing R2.
    VerifyR2Object(VerifyR2ObjectArgs),
    PublishWebEmbeddingsR2(PublishWebEmbeddingsR2Args),
    #[command(name = "publish-f2llm-webgpu-r2")]
    PublishF2LlmWebgpuR2(PublishF2LlmWebgpuR2Args),
    #[command(name = "publish-gguf-embeddings-r2")]
    PublishGgufEmbeddingsR2(PublishGgufEmbeddingsR2Args),
    RenderDockerBuild(RenderDockerBuildArgs),
    RenderDockerRun(RenderDockerRunArgs),
    WasmStackTest(WasmStackTestArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[invariant(true)]
enum WasmStackProfile {
    Debug,
    Release,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct WasmStackTestArgs {
    #[arg(long, value_enum, default_value = "debug")]
    profile: WasmStackProfile,
    #[arg(long, default_value_t = DEFAULT_WASM_STACK_SIZE_KB, value_name = "KB")]
    stack_size_kb: usize,
    #[arg(long)]
    no_build: bool,
    #[arg(long, value_name = "PATH", requires = "no_build")]
    public_dir: Option<PathBuf>,
    #[arg(long, default_value = "node")]
    node: PathBuf,
    #[arg(long, default_value = "tests/wasm/gentufa_compute_stack_probe.mjs")]
    probe: PathBuf,
    #[arg(long = "case")]
    cases: Vec<String>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct F2LlmExtractionGateArgs {
    #[arg(long)]
    before: PathBuf,
    #[arg(long)]
    after: PathBuf,
    #[arg(long)]
    require_bit_identical_f32: bool,
    #[arg(long)]
    require_exact_token_ids: bool,
    #[arg(long)]
    require_exact_windows: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[invariant(::Native => true)]
enum F2LlmGoldenTarget {
    Native,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct F2LlmGoldenGateArgs {
    #[arg(long)]
    goldens: PathBuf,
    #[arg(long)]
    evidence: PathBuf,
    #[arg(long, value_enum)]
    target: F2LlmGoldenTarget,
    #[arg(long)]
    min_cosine: f32,
    #[arg(long)]
    require_exact_token_ids: bool,
    #[arg(long)]
    require_exact_windows: bool,
    #[arg(long)]
    wasm_evidence: PathBuf,
    #[arg(long)]
    report_wasm_native_cosine: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct F2LlmWasmExportGateArgs {
    #[arg(long = "require", required = true)]
    required: Vec<String>,
}

#[derive(Debug)]
#[invariant(!js.as_os_str().is_empty())]
#[invariant(!wasm.as_os_str().is_empty())]
#[invariant(!ready_js.as_os_str().is_empty())]
struct WasmBundlePaths {
    js: PathBuf,
    wasm: PathBuf,
    ready_js: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct FixtureImportArgs {
    #[arg(long, default_value = ".jbotci-build/v0-fixtures/export.json")]
    input: PathBuf,
    #[arg(long, default_value = "tests/fixtures")]
    output: PathBuf,
    #[arg(long)]
    run_v0: bool,
    #[arg(long, default_value = "../jbotci.v0")]
    v0_root: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct FixtureRunArgs {
    #[arg(long, default_value = "tests/fixtures")]
    root: PathBuf,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long = "facet")]
    facets: Vec<Facet>,
    #[arg(long = "provenance")]
    provenance: Vec<String>,
    #[arg(long = "tag")]
    tags: Vec<String>,
    #[arg(long = "id")]
    ids: Vec<String>,
    #[arg(long = "path-prefix")]
    path_prefixes: Vec<String>,
    #[arg(long = "path")]
    paths: Vec<String>,
    #[arg(long = "cll-chapter")]
    cll_chapter: Option<NonZeroU16>,
    #[arg(long = "cll-appendix")]
    cll_appendix: Option<String>,
    #[arg(long = "cll-section")]
    cll_section: Option<String>,
    #[arg(long = "cll-section-id")]
    cll_section_id: Option<String>,
    #[arg(long = "cll-example")]
    cll_example: Option<String>,
    #[arg(long = "muplis-collection")]
    muplis_collection: Option<String>,
    #[arg(long = "muplis-item")]
    muplis_item: Option<String>,
    #[arg(long = "muplis-form")]
    muplis_form: Option<MuplisForm>,
    #[arg(short = 'j', long, value_name = "N")]
    jobs: Option<usize>,
    #[arg(long, value_name = "N")]
    failure_samples: Option<usize>,
    /// One-based fixture part to run.
    #[arg(long, requires = "parts")]
    part: Option<usize>,
    /// Total number of fixture parts.
    #[arg(long, requires = "part")]
    parts: Option<usize>,
    #[arg(long, hide = true)]
    chunk_worker: bool,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct SyntaxParserBenchmarkArgs {
    #[arg(long, default_value = "tests/fixtures")]
    root: PathBuf,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long = "path-prefix")]
    path_prefixes: Vec<String>,
    #[arg(long = "path")]
    paths: Vec<String>,
    #[arg(long = "id")]
    ids: Vec<String>,
    #[arg(long = "input-file")]
    input_files: Vec<PathBuf>,
    #[arg(long, default_value_t = 1)]
    iterations: usize,
    #[arg(long, hide = true)]
    worker: bool,
    #[arg(long, hide = true, value_enum)]
    parser: Option<SyntaxParserBenchmarkParser>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[invariant(::Generated => true)]
enum SyntaxParserBenchmarkParser {
    Generated,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct CllFixtureMetadataAuditArgs {
    #[arg(long, default_value = "tests/fixtures")]
    root: PathBuf,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long = "provenance")]
    provenance: Vec<String>,
    #[arg(long = "tag")]
    tags: Vec<String>,
    #[arg(long = "id")]
    ids: Vec<String>,
    #[arg(long = "path-prefix")]
    path_prefixes: Vec<String>,
    #[arg(long = "path")]
    paths: Vec<String>,
    #[arg(long = "cll-chapter")]
    cll_chapter: Option<NonZeroU16>,
    #[arg(long = "cll-appendix")]
    cll_appendix: Option<String>,
    #[arg(long = "cll-section")]
    cll_section: Option<String>,
    #[arg(long = "cll-section-id")]
    cll_section_id: Option<String>,
    #[arg(long = "cll-example")]
    cll_example: Option<String>,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct FixtureRewriteArgs {
    #[arg(default_value = "tests/fixtures")]
    roots: Vec<PathBuf>,
    /// Report fixture and facet changes without writing any files.
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    migrate_morphology_diagnostics: bool,
    #[arg(long)]
    rederive_morphology_status: bool,
    #[arg(long)]
    add_semantics_refs: bool,
    #[arg(long, hide = true)]
    syntax_failure_diagnostics_only: bool,
    #[arg(long, hide = true)]
    syntax_only: bool,
    #[arg(long, hide = true)]
    gentufa_output_only: bool,
    #[arg(long, hide = true)]
    only_semantics_refs: bool,
    #[arg(long, hide = true)]
    chunk_worker: bool,
    #[arg(long = "path", hide = true)]
    paths: Vec<PathBuf>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct ExportLongTextFixturesArgs {
    #[arg(long, default_value = "tests/fixtures")]
    root: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct RefsV0ParityArgs {
    #[arg(long)]
    input: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct FixtureVectorStatsArgs {
    #[arg(long, default_value = "tests/fixtures")]
    root: PathBuf,
    #[arg(long, value_name = "N")]
    jobs: Option<usize>,
    #[arg(long, default_value_t = 1, value_name = "N")]
    min_count: usize,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct VendorDictionaryArgs {
    #[arg(long, default_value = "https://lensisku.lojban.org")]
    base_url: String,
    #[arg(long, default_value = "en")]
    language: String,
    /// Language of the words being defined; Lensisku keys exports on it.
    #[arg(long, default_value = DEFAULT_LENSISKU_SOURCE_LANGUAGE)]
    source_language: String,
    #[arg(long, default_value = "json")]
    format: String,
    /// Export only definitions whose vote score is positive.
    ///
    /// Off by default: leaving it on is what kept every word without a
    /// positively scored definition out of the vendored snapshot.
    #[arg(long)]
    positive_scores_only: bool,
    #[arg(long, default_value = "crates/jbotci-dictionary-data/data")]
    output: PathBuf,
    /// Verify the committed snapshot against its metadata. Reads no network.
    #[arg(long, conflicts_with = "check_upstream")]
    check: bool,
    /// Report whether Lensisku now serves an export unlike the committed one.
    ///
    /// Informational: drift is upstream's normal state (the live export moves
    /// with every edit and vote), so it reports rather than fails.
    #[arg(long)]
    check_upstream: bool,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct VendorWikiArgs {
    #[arg(long, default_value = DEFAULT_WIKI_SOURCE_URL)]
    source_url: String,
    #[arg(long)]
    api_url: Option<String>,
    #[arg(long)]
    rest_url: Option<String>,
    #[arg(long, visible_alias = "output-dir", default_value = DEFAULT_WIKI_OUTPUT_DIR)]
    output: PathBuf,
    #[arg(long, default_value_t = DEFAULT_WIKI_BATCH_SIZE, value_name = "N")]
    batch_size: usize,
    #[arg(long, default_value_t = DEFAULT_WIKI_DELAY_MS, value_name = "MS")]
    delay_ms: u64,
    #[arg(long, default_value_t = DEFAULT_WIKI_TIMEOUT_MS, value_name = "MS")]
    timeout_ms: u64,
    #[arg(long, default_value_t = DEFAULT_WIKI_RETRIES, value_name = "N")]
    retries: usize,
    #[arg(long, default_value_t = DEFAULT_WIKI_MAXLAG, value_name = "SECONDS")]
    maxlag: usize,
    #[arg(long, default_value = WIKI_USER_AGENT)]
    user_agent: String,
    #[arg(long)]
    check: bool,
    #[arg(long, hide = true, value_name = "N")]
    limit_pages: Option<usize>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct BuildWebReleaseArgs {
    #[arg(long)]
    base_path: Option<String>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct ExportWebEmbeddingCorpusArgs {
    #[arg(long, default_value = ".jbotci-build/web-embedding-corpus.json")]
    output: PathBuf,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct BuildWebEmbeddingsArgs {
    #[arg(long, default_value = ".jbotci-build/jbotci-web/public")]
    web_dist: PathBuf,
    #[arg(long)]
    corpus: Option<PathBuf>,
    #[arg(long = "dtype", default_values_t = ["q4".to_owned(), "q8".to_owned()])]
    dtypes: Vec<String>,
    #[arg(long, default_value = "transformers")]
    backend: String,
    /// Replace the bundle's embedding packs and the shared model artifacts if
    /// they already exist (refused by default).
    #[arg(long)]
    overwrite: bool,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct BuildF2LlmWebgpuModelArgs {
    #[arg(long)]
    q4_onnx: Option<PathBuf>,
    #[arg(long)]
    f2llm_artifact_root: Option<PathBuf>,
    #[arg(long, default_value = F2LLM_80M_MODEL_KEY)]
    model_key: String,
    #[arg(long, default_value = F2LLM_80M_MODEL_ID)]
    model_id: String,
    #[arg(long)]
    source_revision: Option<String>,
    #[arg(long)]
    model_root: Option<PathBuf>,
    #[arg(
        long,
        default_value = ".jbotci-build/f2llm-webgpu-models/f2llm-v2-80m-webgpu/v1"
    )]
    out_dir: PathBuf,
    #[arg(long)]
    stage: Option<PathBuf>,
    #[arg(long, default_value_t = 4 * 1024 * 1024)]
    shard_size: usize,
    #[arg(long, default_value = "python3")]
    python: String,
    /// Replace the output directory if it already exists (refused by default).
    #[arg(long)]
    overwrite: bool,
}

/// Reuse is opt-in and independent of the output replacement policy.
#[derive(Debug, Default, Args)]
#[invariant(true)]
struct WebVectorReuseCli {
    #[arg(long)]
    adopt_legacy_pack: bool,
    #[arg(long = "new-model")]
    new_models: Vec<String>,
    #[arg(long, default_value = F2LLM_REMOTE_CATALOG_URL)]
    remote_catalog_url: String,
    /// Previous pack directory or manifest URL (single model only).
    #[arg(long, conflicts_with_all = ["reuse_catalog", "reuse_published"])]
    reuse_from: Option<String>,
    /// Catalog path or URL, selected separately for each model and vector space.
    #[arg(long, conflicts_with = "reuse_published")]
    reuse_catalog: Option<String>,
    /// Reuse entries from the current public web catalog.
    #[arg(long)]
    reuse_published: bool,
}

/// Only the CLI boundary holds optional flags. Builder logic uses one source.
#[invariant(::None => true)]
#[invariant(::Pack => true)]
#[invariant(::Catalog => true)]
#[derive(Debug, Default)]
enum WebVectorReuseSource {
    #[default]
    None,
    Pack {
        source: String,
    },
    Catalog {
        source: String,
    },
}

#[invariant(true)]
#[derive(Debug, Default)]
struct WebVectorReuseArgs {
    source: WebVectorReuseSource,
    adopt_legacy_pack: bool,
    new_models: Vec<String>,
}

impl WebVectorReuseCli {
    #[requires(true)]
    #[ensures(true)]
    fn resolve(&self) -> WebVectorReuseArgs {
        let source = match (&self.reuse_from, &self.reuse_catalog, self.reuse_published) {
            (Some(source), None, false) => WebVectorReuseSource::Pack {
                source: source.clone(),
            },
            (None, Some(source), false) => WebVectorReuseSource::Catalog {
                source: source.clone(),
            },
            (None, None, true) => WebVectorReuseSource::Catalog {
                source: self.remote_catalog_url.clone(),
            },
            (None, None, false) => WebVectorReuseSource::None,
            _ => unreachable!("clap refuses conflicting reuse flags"),
        };
        WebVectorReuseArgs {
            source,
            adopt_legacy_pack: self.adopt_legacy_pack,
            new_models: self.new_models.clone(),
        }
    }
}

impl WebVectorReuseArgs {
    #[requires(true)]
    #[ensures(true)]
    fn append_to(&self, command: &mut ProcessCommand) {
        match &self.source {
            WebVectorReuseSource::None => {}
            WebVectorReuseSource::Pack { source } => {
                command.arg("--reuse-from").arg(source);
            }
            WebVectorReuseSource::Catalog { source } => {
                command.arg("--reuse-catalog").arg(source);
            }
        }
        if self.adopt_legacy_pack {
            command.arg("--adopt-legacy-pack");
        }
        for model in &self.new_models {
            command.arg("--new-model").arg(model);
        }
    }
}

#[derive(Debug, Args)]
#[invariant(true)]
struct BuildF2LlmWebgpuVectorsArgs {
    #[command(flatten)]
    reuse: WebVectorReuseCli,
    #[arg(long)]
    q4_onnx: Option<PathBuf>,
    #[arg(long)]
    f2llm_artifact_root: Option<PathBuf>,
    #[arg(long, default_value = F2LLM_80M_MODEL_KEY)]
    model_key: String,
    #[arg(long, default_value = F2LLM_80M_MODEL_ID)]
    model_id: String,
    #[arg(long, default_value_t = F2LLM_80M_DIMENSIONS)]
    dimensions: usize,
    #[arg(long)]
    revision: Option<String>,
    #[arg(long)]
    include_wasm_runtime: bool,
    #[arg(long)]
    tokenizer_dir: Option<PathBuf>,
    #[arg(long, default_value = F2LLM_VECTOR_PACK_OUT_DIR)]
    out_dir: PathBuf,
    #[arg(long)]
    stage: Option<PathBuf>,
    #[arg(long)]
    corpus: Option<PathBuf>,
    #[arg(long, default_value_t = 8)]
    batch_size: usize,
    #[arg(long, default_value = "python3")]
    python: String,
    /// Replace the output directory if it already exists (refused by default).
    #[arg(long)]
    overwrite: bool,
    /// ONNX Runtime threads (default: one per core).
    #[arg(long)]
    threads: Option<NonZeroUsize>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct BuildF2LlmWebgpuAssetsArgs {
    #[command(flatten)]
    reuse: WebVectorReuseCli,
    #[arg(long, default_value = F2LLM_MODEL_ARTIFACT_ROOT_DIR)]
    model_out_root: PathBuf,
    #[arg(long, default_value = F2LLM_VECTOR_PACK_OUT_DIR)]
    vector_out_dir: PathBuf,
    #[arg(long)]
    corpus: Option<PathBuf>,
    #[arg(long)]
    tokenizer_dir: Option<PathBuf>,
    #[arg(long)]
    f2llm_artifact_root: Option<PathBuf>,
    #[arg(long, default_value_t = 8)]
    batch_size: usize,
    #[arg(long, default_value = "python3")]
    python: String,
    /// Replace the model and vector directories if they already exist
    /// (refused by default).
    #[arg(long)]
    overwrite: bool,
    /// How many model vector builds run at once (default 1).
    #[arg(long, default_value_t = NonZeroUsize::MIN)]
    jobs: NonZeroUsize,
    /// ONNX Runtime threads per vector build (default: the cores divided
    /// evenly between the jobs).
    #[arg(long)]
    threads_per_job: Option<NonZeroUsize>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct BuildGgufEmbeddingsArgs {
    /// Previous index root with MODEL/v1/catalog.json for each selected model.
    #[arg(long)]
    reuse_index_dir: Option<PathBuf>,
    #[arg(long)]
    adopt_legacy_pack: bool,
    #[arg(long, default_value = GGUF_VECTOR_PACK_OUT_DIR)]
    out_dir: PathBuf,
    #[arg(long, default_value = GGUF_INDEX_STAGE_DIR)]
    index_dir: PathBuf,
    #[arg(long)]
    model_dir: Option<PathBuf>,
    #[arg(long = "model")]
    models: Vec<String>,
    /// Rebuild the local embedding pack even if a pack already exists.
    #[arg(long)]
    force: bool,
    /// Replace the output directory if it already exists (refused by default).
    #[arg(long)]
    overwrite: bool,
    /// How llama.cpp computes the vectors.
    #[arg(long, value_enum, default_value_t = LlamaBackend::Cpu)]
    llama_backend: LlamaBackend,
}

/// Which llama.cpp build computes native embedding vectors.
///
/// Pack builds embed tens of thousands of inputs, so they can opt into faster
/// builds that are unsuitable for distributed binaries: `metal` runs on the
/// GPU of an Apple-silicon Mac (search rankings change about as much as
/// between two CPU builds), and `native-cpu` compiles for the build machine's
/// own CPU.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LlamaBackend {
    Cpu,
    NativeCpu,
    Metal,
}

impl LlamaBackend {
    /// The `jbotci` cargo feature that selects this build, if any.
    #[requires(true)]
    #[ensures(ret.is_none() == (self == Self::Cpu))]
    fn jbotci_feature(self) -> Option<&'static str> {
        match self {
            Self::Cpu => None,
            Self::NativeCpu => Some("embeddings-native-cpu"),
            Self::Metal => Some("embeddings-metal"),
        }
    }
}

#[derive(Debug, Args)]
#[invariant(true)]
struct DistServerArgs {
    #[arg(long, default_value = ".jbotci-build/jbotci-web")]
    out_dir: PathBuf,
    #[arg(long, default_value = "/")]
    base_path: String,
    #[arg(long)]
    skip_web_bundle: bool,
    #[arg(long)]
    skip_web_embeddings: bool,
    #[arg(long = "embedding-dtype", default_values_t = ["q4".to_owned(), "q8".to_owned()])]
    embedding_dtypes: Vec<String>,
    #[arg(long, default_value = "transformers")]
    embedding_backend: String,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct VerifyR2ObjectArgs {
    #[arg(long)]
    bucket: String,
    #[arg(long)]
    key: String,
    /// Original local file. A valid .br sibling takes precedence, as in publication.
    #[arg(long)]
    file: PathBuf,
    /// Require this exact .br sibling of the original file.
    #[arg(long)]
    brotli_file: Option<PathBuf>,
    /// The prefix of a custom publication, so that PREFIX/catalog.json is its catalog.
    /// The default catalogs of both families need no option.
    #[arg(long, value_parser = normalize_r2_key)]
    catalog_prefix: Option<String>,
}

impl VerifyR2ObjectArgs {
    #[requires(true)]
    #[ensures(true)]
    fn object(&self) -> Result<R2UploadObject> {
        if self.bucket.trim().is_empty() || self.key.trim().is_empty() {
            bail!("R2 bucket and key must not be empty");
        }
        let mut catalog_prefixes = vec![GGUF_EMBEDDINGS_R2_PREFIX, F2LLM_EMBEDDINGS_R2_PREFIX];
        catalog_prefixes.extend(self.catalog_prefix.as_deref());
        let object = r2_upload_object(&self.file, &self.key, &catalog_prefixes)?;
        if let Some(required) = &self.brotli_file
            && (object.content_encoding != Some("br")
                || required.canonicalize()? != object.local_path.canonicalize()?)
        {
            bail!("--brotli-file must name the valid .br sibling of --file");
        }
        Ok(object)
    }
}

#[requires(true)]
#[ensures(true)]
fn verify_r2_object(args: VerifyR2ObjectArgs) -> Result<()> {
    let object = args.object()?;
    // This capability has no upload method. It uses the publisher's read-back proof directly.
    let reader = r2_publish::Verifier::from_env()?;
    reader.verify_existing(&args.bucket, &object, |facts| {
        println!(
            "{}",
            serde_json::json!({"bucket": args.bucket.trim(), "key": object.object_key,
            "file": object.local_path, "content_encoding": object.content_encoding, "facts": facts})
        );
    })
}

#[derive(Debug, Args)]
#[invariant(true)]
struct PublishWebEmbeddingsR2Args {
    #[command(flatten)]
    publication: r2_skip::Options,
    #[arg(long, default_value = "jbotci-web-assets")]
    bucket: String,
    #[arg(long, default_value = "embeddings/web/v1", value_parser = normalize_r2_key)]
    prefix: String,
    #[arg(long, default_value = ".jbotci-build/r2-web-embeddings")]
    out_dir: PathBuf,
    #[arg(long)]
    corpus: Option<PathBuf>,
    #[arg(long = "embedding-dtype", alias = "dtype", default_values_t = ["q4".to_owned(), "q8".to_owned()])]
    embedding_dtypes: Vec<String>,
    #[arg(long, default_value = "transformers")]
    backend: String,
    /// Replace `--out-dir` and the shared model artifacts if they already
    /// exist (refused by default).
    #[arg(long)]
    overwrite: bool,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct PublishF2LlmWebgpuR2Args {
    #[command(flatten)]
    publication: r2_skip::Options,
    #[command(flatten)]
    reuse: WebVectorReuseCli,
    #[arg(long, default_value = "jbotci-web-assets")]
    bucket: String,
    #[arg(long, default_value = F2LLM_EMBEDDINGS_R2_PREFIX, value_parser = normalize_r2_key)]
    embedding_prefix: String,
    #[arg(long, default_value = F2LLM_MODEL_ARTIFACT_ROOT_DIR)]
    model_out_root: PathBuf,
    #[arg(long, default_value = F2LLM_VECTOR_PACK_OUT_DIR)]
    vector_out_dir: PathBuf,
    #[arg(long)]
    corpus: Option<PathBuf>,
    #[arg(long)]
    tokenizer_dir: Option<PathBuf>,
    #[arg(long)]
    f2llm_artifact_root: Option<PathBuf>,
    #[arg(long, default_value_t = 8)]
    batch_size: usize,
    #[arg(long, default_value = "python3")]
    python: String,
    #[arg(long, conflicts_with_all = ["reuse_from", "reuse_catalog", "reuse_published", "adopt_legacy_pack", "new_models"])]
    skip_build: bool,
    /// Replace the staged model and vector directories if they already exist
    /// (refused by default; irrelevant with `--skip-build`).
    #[arg(long)]
    overwrite: bool,
    /// How many model vector builds run at once (default 1).
    #[arg(long, default_value_t = NonZeroUsize::MIN)]
    jobs: NonZeroUsize,
    /// ONNX Runtime threads per vector build (default: the cores divided
    /// evenly between the jobs).
    #[arg(long)]
    threads_per_job: Option<NonZeroUsize>,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct PublishGgufEmbeddingsR2Args {
    #[command(flatten)]
    publication: r2_skip::Options,
    /// Previous index root with MODEL/v1/catalog.json for each selected model.
    #[arg(long)]
    reuse_index_dir: Option<PathBuf>,
    #[arg(long)]
    adopt_legacy_pack: bool,
    #[arg(long, default_value = "jbotci-web-assets")]
    bucket: String,
    #[arg(long, default_value = GGUF_EMBEDDINGS_R2_PREFIX, value_parser = normalize_r2_key)]
    prefix: String,
    #[arg(long, default_value = GGUF_VECTOR_PACK_OUT_DIR)]
    out_dir: PathBuf,
    #[arg(long, default_value = GGUF_INDEX_STAGE_DIR)]
    index_dir: PathBuf,
    #[arg(long)]
    model_dir: Option<PathBuf>,
    #[arg(long = "model")]
    models: Vec<String>,
    #[arg(long, default_value = GGUF_REMOTE_CATALOG_URL)]
    remote_catalog_url: String,
    #[arg(long, conflicts_with_all = ["reuse_index_dir", "adopt_legacy_pack"])]
    skip_build: bool,
    /// Rebuild the local embedding pack even if a pack already exists.
    #[arg(long, conflicts_with = "skip_build")]
    force: bool,
    /// Replace the staged pack directory if it already exists (refused by
    /// default; irrelevant with `--skip-build`).
    #[arg(long)]
    overwrite: bool,
    /// How llama.cpp computes the vectors when building.
    #[arg(long, value_enum, default_value_t = LlamaBackend::Cpu)]
    llama_backend: LlamaBackend,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct RenderDockerBuildArgs {
    #[arg(long, value_enum, default_value = "auto")]
    engine: ContainerEngineArg,
    #[arg(long, default_value = "jbotci-render:local")]
    image: String,
    #[arg(long, default_value = "/")]
    base_path: String,
    #[arg(long, default_value = "https://assets.jbotci.app/embeddings/web/v1")]
    web_embeddings_base_url: String,
    #[arg(long)]
    no_cache: bool,
}

#[derive(Debug, Args)]
#[invariant(true)]
struct RenderDockerRunArgs {
    #[arg(long, value_enum, default_value = "auto")]
    engine: ContainerEngineArg,
    #[arg(long, default_value = "jbotci-render:local")]
    image: String,
    #[arg(long, default_value_t = 8080)]
    host_port: u16,
    #[arg(long, default_value_t = 10000)]
    container_port: u16,
    #[arg(long, default_value = "/")]
    base_path: String,
    #[arg(long, default_value = "https://assets.jbotci.app/embeddings/web/v1")]
    web_embeddings_base_url: String,
    #[arg(long)]
    no_build: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[invariant(::Auto => true)]
#[invariant(::Docker => true)]
#[invariant(::Podman => true)]
enum ContainerEngineArg {
    Auto,
    Docker,
    Podman,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(::Docker => true)]
#[invariant(::Podman => true)]
enum ContainerEngine {
    Docker,
    Podman,
}

/// What an object is in a publication. The role decides its cache policy and the rule for its write.
#[invariant(::Data => true)]
#[invariant(::Manifest => true)]
#[invariant(::Catalog => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum R2ObjectRole {
    Data,
    Manifest,
    /// The one catalog of a family. Only this object changes in place.
    Catalog,
}

impl R2ObjectRole {
    /// Decide the role of a key. The publishers and `verify-r2-object` both use this function.
    /// A file with the name `catalog.json` below a family prefix is data.
    #[requires(true)]
    #[ensures((ret == Self::Catalog) -> key.ends_with("/catalog.json"))]
    #[ensures((ret == Self::Manifest) == key.ends_with("/manifest.json"))]
    fn of(key: &str, catalog_prefixes: &[&str]) -> Self {
        if key.ends_with("/manifest.json") {
            Self::Manifest
        } else if key
            .strip_suffix("/catalog.json")
            .is_some_and(|prefix| catalog_prefixes.contains(&prefix))
        {
            Self::Catalog
        } else {
            Self::Data
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn cache_control(self) -> &'static str {
        match self {
            Self::Data => R2_IMMUTABLE_CACHE_CONTROL,
            Self::Manifest | Self::Catalog => R2_CATALOG_CACHE_CONTROL,
        }
    }
}

#[invariant(
    is_r2_key(object_key),
    "the reader and Wrangler must address the same object"
)]
#[invariant((*role == R2ObjectRole::Manifest) == object_key.ends_with("/manifest.json"))]
#[invariant(*role != R2ObjectRole::Catalog || object_key.ends_with("/catalog.json"))]
#[invariant(content_encoding.is_none() || *content_encoding == Some("br"))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct R2UploadObject {
    local_path: PathBuf,
    object_key: String,
    content_type: &'static str,
    content_encoding: Option<&'static str>,
    role: R2ObjectRole,
}

/// The objects under one prefix of a publication, without the family catalog.
#[invariant(is_r2_key(prefix) && !objects.is_empty())]
#[invariant(objects.iter().all(|object| object.role != R2ObjectRole::Catalog))]
#[derive(Debug)]
struct R2Batch {
    prefix: String,
    objects: Vec<R2UploadObject>,
}

impl ContainerEngineArg {
    #[requires(true)]
    #[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn resolve(self) -> Result<ContainerEngine> {
        match self {
            Self::Docker => Ok(ContainerEngine::Docker),
            Self::Podman => Ok(ContainerEngine::Podman),
            Self::Auto => {
                if container_engine_available(ContainerEngine::Docker.command_name()) {
                    Ok(ContainerEngine::Docker)
                } else if container_engine_available(ContainerEngine::Podman.command_name()) {
                    Ok(ContainerEngine::Podman)
                } else {
                    bail!("could not find `docker` or `podman` in PATH")
                }
            }
        }
    }
}

impl ContainerEngine {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn command_name(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }
}

/// One entry of Lensisku's public language table.
#[derive(Debug, Clone, Deserialize)]
#[invariant(true)]
struct LensiskuLanguage {
    tag: String,
    real_name: String,
}

/// Provenance recorded beside a vendored Lensisku dictionary snapshot.
///
/// `definition_count` counts the rows of the vendored file and `entry_count`
/// the entries that survive
/// [`ImportedDictionary::retain_best_definition_per_word`], which is what
/// `jbotci-dictionary-data` embeds. The two differ whenever the export carries
/// several definitions of one word.
#[invariant(
    entry_count <= definition_count,
    "selection drops definitions, never invents them"
)]
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DictionaryMetadata {
    language_tag: String,
    language_realname: String,
    source_language_tag: String,
    format: String,
    positive_scores_only: bool,
    filename: String,
    metadata_url: String,
    download_url: String,
    lensisku_created_at: String,
    sha256: String,
    definition_count: usize,
    entry_count: usize,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiVendorConfig {
    source_url: String,
    api_url: String,
    rest_url: String,
    output: PathBuf,
    batch_size: usize,
    delay: Duration,
    timeout: Duration,
    retries: usize,
    maxlag: usize,
    user_agent: String,
    check: bool,
    limit_pages: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[invariant(true)]
struct WikiNamespace {
    id: i64,
    name: String,
    canonical: Option<String>,
    content: bool,
    case: Option<String>,
    subpages: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[invariant(true)]
struct WikiRevisionMetadata {
    revid: u64,
    parentid: Option<u64>,
    timestamp: String,
    user: Option<String>,
    userid: Option<u64>,
    comment: String,
    size: Option<u64>,
    sha1: Option<String>,
    contentmodel: String,
    contentformat: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[invariant(true)]
struct WikiPageMetadataFile {
    pageid: u64,
    ns: i64,
    title: String,
    touched: Option<String>,
    lastrevid: Option<u64>,
    length: Option<u64>,
    redirect: bool,
    protection: serde_json::Value,
    revision: Option<WikiRevisionMetadata>,
    source_sha256: String,
    parsoid_html_sha256: String,
    source_path: String,
    parsoid_html_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[invariant(true)]
struct WikiPageRemoteMetadata {
    pageid: u64,
    ns: i64,
    title: String,
    touched: Option<String>,
    lastrevid: Option<u64>,
    length: Option<u64>,
    redirect: bool,
    protection: serde_json::Value,
    revision: Option<WikiRevisionMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[invariant(true)]
struct WikiPageIndexEntry {
    pageid: u64,
    ns: i64,
    title: String,
    redirect: bool,
    revid: Option<u64>,
    timestamp: Option<String>,
    model: String,
    bytes: usize,
    #[serde(default)]
    source_sha256: String,
    #[serde(default)]
    parsoid_html_sha256: String,
    meta: String,
    source: String,
    #[serde(default)]
    parsoid_html: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[invariant(true)]
struct WikiPageFetchError {
    pageid: u64,
    ns: i64,
    title: String,
    lastrevid: Option<u64>,
    error: String,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiFetchedPage {
    pageid: u64,
    ns: i64,
    title: String,
    redirect: bool,
    touched: Option<String>,
    lastrevid: Option<u64>,
    length: Option<u64>,
    protection: serde_json::Value,
    revision: WikiRevisionMetadata,
    source: String,
    parsoid_html: String,
    source_sha256: String,
    parsoid_html_sha256: String,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiFetchedSourceRevision {
    pageid: u64,
    ns: i64,
    title: String,
    touched: Option<String>,
    lastrevid: Option<u64>,
    length: Option<u64>,
    redirect: bool,
    protection: serde_json::Value,
    revision: WikiRevisionMetadata,
    source: String,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiParsoidHtml {
    revid: u64,
    html: String,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiRecentChangesSummary {
    changed_pageids: BTreeSet<u64>,
    needs_full_reconcile: bool,
    change_count: usize,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiVendorReport {
    checked: bool,
    output: PathBuf,
    pages: usize,
    fetched: usize,
    kept: usize,
    failed: usize,
    removed: usize,
    media_files: usize,
    source_bytes: usize,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiPageWriteReport {
    entry: WikiPageIndexEntry,
    source_bytes: usize,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiPagePaths {
    base: PathBuf,
    meta: PathBuf,
    source: PathBuf,
    parsoid_html: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct DirectoryDigestRow {
    digest: String,
    path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct UtcDate {
    year: i64,
    month: u32,
    day: u32,
}

#[derive(Debug, Clone, Copy)]
#[invariant(true)]
struct WikiSnapshotMetadataRenderArgs<'a> {
    config: &'a WikiVendorConfig,
    siteinfo: &'a serde_json::Value,
    started_at: &'a str,
    finished_at: &'a str,
    plan: &'a WikiSnapshotPlan,
    page_count: usize,
    failed_pages: &'a [WikiPageFetchError],
    source_bytes: usize,
    media_manifest: &'a serde_json::Value,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiExistingSnapshot {
    fetched_at: String,
    pages: Vec<WikiPageIndexEntry>,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiSnapshotPlan {
    keep: Vec<WikiPageIndexEntry>,
    fetch: Vec<WikiPageRemoteMetadata>,
    removed: Vec<WikiPageIndexEntry>,
    source: WikiSnapshotPlanSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(::RecentChanges => true)]
#[invariant(::FullReconcile => true)]
enum WikiSnapshotPlanSource {
    RecentChanges,
    FullReconcile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum WikiProgressPhase {
    Siteinfo,
    Check,
    Planning,
    RecentChanges,
    Metadata,
    Pages,
    Media,
    Writing,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct WikiProgressUpdate {
    phase: WikiProgressPhase,
    current: usize,
    total: usize,
    detail: String,
}

#[derive(Debug)]
#[invariant(true)]
struct WikiProgressReporter {
    job: Option<std::sync::Arc<clx::progress::ProgressJob>>,
    determinate: bool,
    last_log: Instant,
}

#[derive(Debug)]
#[invariant(true)]
struct WikiHttpClient {
    agent: ureq::Agent,
    api_url: String,
    rest_url: String,
    delay: Duration,
    retries: usize,
    maxlag: usize,
    next_request_at: Option<Instant>,
    retry_count: usize,
}

#[derive(Debug)]
#[invariant(true)]
struct WikiHttpResponse {
    status: u16,
    retry_after: Option<String>,
    body: String,
}

#[requires(true)]
#[ensures(true)]
fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::FixtureCheck { path } => {
            let summary = validate_fixture_tree(&path)
                .with_context(|| format!("checking fixtures under `{}`", path.display()))?;
            println!(
                "checked {} fixture(s), {} profile(s)",
                summary.fixture_count, summary.profile_count
            );
            Ok(())
        }
        Command::FixtureImport(args) => fixture_import(args),
        Command::FixtureList(args) => fixture_list(args),
        Command::CllFixtureMetadataAudit(args) => cll_fixture_metadata_audit(args),
        Command::FixtureRewrite(args) => fixture_rewrite(args),
        Command::ExportLongTextFixtures(args) => export_long_text_fixtures(args),
        Command::RefsV0Parity(args) => refs_v0_parity(args),
        Command::FixtureVectorStats(args) => fixture_vector_stats(args),
        Command::FixtureTest(args) => fixture_test(args),
        Command::SyntaxParserBenchmark(args) => syntax_parser_benchmark(args),
        Command::VendorDictionary(args) => vendor_dictionary(args),
        Command::VendorWiki(args) => vendor_wiki(args),
        Command::BuildWebRelease(args) => build_web_release(args),
        Command::ExportWebEmbeddingCorpus(args) => export_web_embedding_corpus(args),
        Command::BuildWebEmbeddings(args) => build_web_embeddings(args),
        Command::BuildF2LlmWebgpuModel(args) => build_f2llm_webgpu_model(args),
        Command::BuildF2LlmWebgpuVectors(args) => build_f2llm_webgpu_vectors(args),
        Command::BuildF2LlmWebgpuAssets(args) => build_f2llm_webgpu_assets(args),
        Command::BuildGgufEmbeddings(args) => build_gguf_embeddings(args, None),
        Command::F2LlmExtractionGate(args) => f2llm_extraction_gate(args),
        Command::F2LlmGoldenGate(args) => f2llm_golden_gate(args),
        Command::F2LlmWasmExportGate(args) => f2llm_wasm_export_gate(args),
        Command::DistServer(args) => dist_server(args),
        Command::VerifyR2Object(args) => verify_r2_object(args),
        Command::PublishWebEmbeddingsR2(args) => publish_web_embeddings_r2(args),
        Command::PublishF2LlmWebgpuR2(args) => publish_f2llm_webgpu_r2(args),
        Command::PublishGgufEmbeddingsR2(args) => publish_gguf_embeddings_r2(args),
        Command::RenderDockerBuild(args) => render_docker_build(args),
        Command::RenderDockerRun(args) => render_docker_run(args),
        Command::WasmStackTest(args) => wasm_stack_test(args),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn f2llm_extraction_gate(args: F2LlmExtractionGateArgs) -> Result<()> {
    if !args.require_bit_identical_f32
        || !args.require_exact_token_ids
        || !args.require_exact_windows
    {
        bail!(
            "the N1 extraction gate requires --require-bit-identical-f32, --require-exact-token-ids, and --require-exact-windows"
        );
    }
    let before = read_json_file(&args.before)?;
    let after = read_json_file(&args.after)?;
    if !before.is_object() || !after.is_object() {
        bail!("F2LLM extraction evidence roots must be JSON objects");
    }
    validate_f2llm_extraction_evidence(&before, &args.before)?;
    validate_f2llm_extraction_evidence(&after, &args.after)?;

    for field in [
        "schema",
        "user_agent",
        "adapter_features",
        "artifact_manifest_sha256",
        "tokenizer_sha256",
        "runtime",
        "runtime_version",
        "model_key",
        "dimensions",
        "max_sequence_length",
        "progress_event_count",
    ] {
        require_json_equality(
            &format!("root field `{field}`"),
            &before[field],
            &after[field],
        )?;
    }

    let before_cases = before["cases"]
        .as_array()
        .expect("validated extraction cases");
    let after_cases = after["cases"]
        .as_array()
        .expect("validated extraction cases");
    if before_cases.len() != after_cases.len() {
        bail!(
            "case count changed: before {}, after {}",
            before_cases.len(),
            after_cases.len()
        );
    }
    for (case_index, (before_case, after_case)) in before_cases.iter().zip(after_cases).enumerate()
    {
        let name = before_case["name"].as_str().expect("validated case name");
        require_json_equality(
            &format!("case {case_index} name"),
            &before_case["name"],
            &after_case["name"],
        )?;
        require_json_equality(
            &format!("case `{name}` token IDs"),
            &before_case["token_ids"],
            &after_case["token_ids"],
        )?;
        require_json_equality(
            &format!("case `{name}` windows"),
            &before_case["windows"],
            &after_case["windows"],
        )?;
        require_json_equality(
            &format!("case `{name}` f32 bytes"),
            &before_case["embedding_f32le_hex"],
            &after_case["embedding_f32le_hex"],
        )?;
        require_json_equality(
            &format!("case `{name}` f32 digest"),
            &before_case["embedding_f32le_sha256"],
            &after_case["embedding_f32le_sha256"],
        )?;
    }
    println!(
        "F2LLM extraction gate passed: {} published-artifact WASM WebGPU cases have bit-identical f32 bytes, exact token IDs, and exact windows",
        before_cases.len()
    );
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn f2llm_golden_gate(args: F2LlmGoldenGateArgs) -> Result<()> {
    if args.target != F2LlmGoldenTarget::Native {
        bail!("the N2 golden gate supports only --target native");
    }
    if !(0.0..=1.0).contains(&args.min_cosine) || args.min_cosine == 0.0 {
        bail!("--min-cosine must be finite and in (0, 1]");
    }
    if !args.require_exact_token_ids || !args.require_exact_windows {
        bail!("the N2 golden gate requires --require-exact-token-ids and --require-exact-windows");
    }
    let evidence = read_json_file(&args.evidence)?;
    if evidence["schema"] != "jbotci-f2llm-native-goldens-v1"
        || evidence["target"] != "native"
        || evidence["runtime"] != "jbotci-webgpu-f2llm"
        || evidence["capabilities"] != "embedding-only"
        || evidence["exact_token_ids"] != true
        || evidence["exact_windows"] != true
    {
        bail!(
            "native evidence `{}` does not satisfy the N2 schema and capability contract",
            args.evidence.display()
        );
    }
    validate_native_adapter_evidence(&evidence["adapter"], &args.evidence)?;
    let evidence_models = evidence["models"]
        .as_array()
        .with_context(|| format!("`{}` is missing models", args.evidence.display()))?;
    if evidence_models.is_empty() {
        bail!("native evidence contains no models");
    }

    let golden_files = WalkDir::new(&args.goldens)
        .into_iter()
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("walking golden root `{}`", args.goldens.display()))?
        .into_iter()
        .filter(|entry| entry.file_type().is_file() && entry.file_name() == "goldens.json")
        .map(|entry| entry.into_path())
        .collect::<Vec<_>>();
    let mut goldens_by_model = BTreeMap::new();
    for path in golden_files {
        let golden = read_json_file(&path)?;
        let model_key = golden["model_key"]
            .as_str()
            .with_context(|| format!("golden `{}` has no model_key", path.display()))?
            .to_owned();
        if goldens_by_model
            .insert(model_key.clone(), (path.clone(), golden))
            .is_some()
        {
            bail!("golden root repeats model key `{model_key}`");
        }
    }
    if evidence_models.len() != goldens_by_model.len() {
        bail!(
            "native evidence covers {} models, but golden root contains {}",
            evidence_models.len(),
            goldens_by_model.len()
        );
    }

    let mut seen_models = BTreeSet::new();
    let mut global_min_reference_cosine = 1.0_f32;
    for model in evidence_models {
        let model_key = model["model_key"]
            .as_str()
            .context("native evidence model has no model_key")?;
        if !seen_models.insert(model_key) {
            bail!("native evidence repeats model `{model_key}`");
        }
        let (golden_path, golden) = goldens_by_model.get(model_key).with_context(|| {
            format!("native evidence model `{model_key}` has no vendored golden")
        })?;
        let dimensions = golden["dimensions"]
            .as_u64()
            .with_context(|| format!("golden `{}` has no dimensions", golden_path.display()))?
            as usize;
        if dimensions == 0 || model["dimensions"].as_u64() != Some(dimensions as u64) {
            bail!("native evidence model `{model_key}` has the wrong dimensions");
        }
        let golden_cases = golden["cases"]
            .as_array()
            .with_context(|| format!("golden `{}` has no cases", golden_path.display()))?;
        let native_cases = model["cases"]
            .as_array()
            .with_context(|| format!("native evidence model `{model_key}` has no cases"))?;
        if native_cases.len() != golden_cases.len() {
            bail!(
                "native evidence model `{model_key}` has {} cases, expected {}",
                native_cases.len(),
                golden_cases.len()
            );
        }
        for (golden_case, native_case) in golden_cases.iter().zip(native_cases) {
            let name = golden_case["name"]
                .as_str()
                .context("golden case has no name")?;
            if native_case["name"] != golden_case["name"] {
                bail!("native evidence model `{model_key}` case order changed at `{name}`");
            }
            require_json_equality(
                &format!("native `{model_key}` case `{name}` token IDs"),
                &golden_case["token_ids"],
                &native_case["token_ids"],
            )?;
            let expected_windows = if golden_case["windows"].is_array() {
                golden_case["windows"].clone()
            } else {
                serde_json::json!([golden_case["token_ids"].clone()])
            };
            require_json_equality(
                &format!("native `{model_key}` case `{name}` windows"),
                &expected_windows,
                &native_case["windows"],
            )?;
            let reference = golden_case["embedding"]
                .as_array()
                .with_context(|| format!("golden `{model_key}` case `{name}` has no embedding"))?
                .iter()
                .map(|value| {
                    value
                        .as_f64()
                        .map(|number| number as f32)
                        .filter(|number| number.is_finite())
                        .with_context(|| {
                            format!("golden `{model_key}` case `{name}` has a non-finite embedding")
                        })
                })
                .collect::<Result<Vec<_>>>()?;
            let cosine =
                f2llm_golden_case_cosine(native_case, dimensions, model_key, name, &reference)?;
            global_min_reference_cosine = global_min_reference_cosine.min(cosine);
            if cosine < args.min_cosine {
                bail!(
                    "native `{model_key}` case `{name}` cosine {cosine:.9} is below {:.9}",
                    args.min_cosine
                );
            }
        }
    }
    if seen_models.len() != goldens_by_model.len() {
        bail!("native evidence omitted one or more vendored golden models");
    }

    let wasm = read_json_file(&args.wasm_evidence)?;
    validate_f2llm_extraction_evidence(&wasm, &args.wasm_evidence)?;
    let native_80m = evidence_models
        .iter()
        .find(|model| model["model_key"] == F2LLM_80M_MODEL_KEY)
        .context("native evidence has no 80m model for the D5 comparison")?;
    let native_cases = native_80m["cases"]
        .as_array()
        .context("native 80m evidence has no cases")?;
    let wasm_cases = wasm["cases"]
        .as_array()
        .context("WASM evidence has no cases")?;
    if native_cases.len() != wasm_cases.len() {
        bail!("WASM/native 80m evidence case counts differ");
    }
    let mut comparison_cases = Vec::with_capacity(native_cases.len());
    let mut min_wasm_native_cosine = 1.0_f32;
    for (native_case, wasm_case) in native_cases.iter().zip(wasm_cases) {
        let name = native_case["name"]
            .as_str()
            .context("native comparison case has no name")?;
        if wasm_case["name"] != native_case["name"] {
            bail!("WASM/native case order differs at `{name}`");
        }
        require_json_equality(
            &format!("WASM/native `{name}` token IDs"),
            &native_case["token_ids"],
            &wasm_case["token_ids"],
        )?;
        require_json_equality(
            &format!("WASM/native `{name}` windows"),
            &native_case["windows"],
            &wasm_case["windows"],
        )?;
        let cosine = f2llm_cosine(
            &f2llm_case_values(native_case, F2LLM_80M_DIMENSIONS, "native", name)?,
            &f2llm_case_values(wasm_case, F2LLM_80M_DIMENSIONS, "wasm", name)?,
        )?;
        min_wasm_native_cosine = min_wasm_native_cosine.min(cosine);
        comparison_cases.push(serde_json::json!({
            "name": name,
            "cosine": cosine,
            "native_f32le_sha256": native_case["embedding_f32le_sha256"],
            "wasm_f32le_sha256": wasm_case["embedding_f32le_sha256"],
        }));
    }
    let comparison = serde_json::json!({
        "schema": "jbotci-f2llm-wasm-native-cosine-v1",
        "model_key": F2LLM_80M_MODEL_KEY,
        "threshold_for_investigation": 0.999,
        "minimum_cosine": min_wasm_native_cosine,
        "requires_investigation": min_wasm_native_cosine < 0.999,
        "wasm_implementation": wasm["implementation"],
        "wasm_user_agent": wasm["user_agent"],
        "native_adapter": evidence["adapter"],
        "cases": comparison_cases,
    });
    if let Some(parent) = args.report_wasm_native_cosine.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "creating WASM/native report directory `{}`",
                parent.display()
            )
        })?;
    }
    write_json_file(&args.report_wasm_native_cosine, &comparison)?;
    if min_wasm_native_cosine < 0.999 {
        eprintln!(
            "WARNING: D5 WASM/native minimum cosine {min_wasm_native_cosine:.9} is below 0.999 and requires investigation"
        );
    }
    println!(
        "F2LLM native golden gate passed {} models at min ONNX-reference cosine {:.9}; exact token IDs/windows; D5 WASM/native min cosine {:.9}; report `{}`",
        evidence_models.len(),
        global_min_reference_cosine,
        min_wasm_native_cosine,
        args.report_wasm_native_cosine.display()
    );
    Ok(())
}

#[requires(path.components().next().is_some())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_native_adapter_evidence(adapter: &serde_json::Value, path: &Path) -> Result<()> {
    if !adapter.is_object() {
        bail!("native evidence `{}` has no adapter object", path.display());
    }
    for field in ["name", "backend", "device_type"] {
        if adapter[field]
            .as_str()
            .is_none_or(|value| value.trim().is_empty())
        {
            bail!(
                "native evidence `{}` has no adapter `{field}`",
                path.display()
            );
        }
    }
    if adapter["force_fallback_adapter"].as_bool().is_none() {
        bail!(
            "native evidence `{}` does not record force_fallback_adapter",
            path.display()
        );
    }
    Ok(())
}

#[requires(dimensions > 0)]
#[requires(!implementation.is_empty())]
#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|bytes| bytes.len() == dimensions * 4) || ret.is_err())]
fn f2llm_case_bytes(
    case: &serde_json::Value,
    dimensions: usize,
    implementation: &str,
    name: &str,
) -> Result<Vec<u8>> {
    let encoded = case["embedding_f32le_hex"]
        .as_str()
        .with_context(|| format!("{implementation} case `{name}` has no f32 hex bytes"))?;
    let bytes = decode_lower_hex(encoded)
        .with_context(|| format!("{implementation} case `{name}` has invalid f32 hex bytes"))?;
    if bytes.len() != dimensions * 4 {
        bail!(
            "{implementation} case `{name}` has {} f32 bytes, expected {}",
            bytes.len(),
            dimensions * 4
        );
    }
    let digest = case["embedding_f32le_sha256"]
        .as_str()
        .with_context(|| format!("{implementation} case `{name}` has no f32 digest"))?;
    if sha256_hex(&bytes) != digest {
        bail!("{implementation} case `{name}` f32 digest does not match its bytes");
    }
    Ok(bytes)
}

#[requires(dimensions > 0)]
#[requires(!implementation.is_empty())]
#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|values| {
    values.len() == dimensions && values.iter().all(|value| value.is_finite())
}) || ret.is_err())]
fn f2llm_case_values(
    case: &serde_json::Value,
    dimensions: usize,
    implementation: &str,
    name: &str,
) -> Result<Vec<f32>> {
    decode_f32le_values(&f2llm_case_bytes(case, dimensions, implementation, name)?)
}

#[requires(dimensions > 0)]
#[requires(!implementation.is_empty())]
#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|cosine| cosine.is_finite()) || ret.is_err())]
fn f2llm_golden_case_cosine(
    case: &serde_json::Value,
    dimensions: usize,
    implementation: &str,
    name: &str,
    reference: &[f32],
) -> Result<f32> {
    if reference.len() != dimensions {
        bail!(
            "golden `{implementation}` case `{name}` has {} embedding dimensions, expected {dimensions}",
            reference.len()
        );
    }
    f2llm_cosine(
        &f2llm_case_values(case, dimensions, implementation, name)?,
        reference,
    )
}

#[requires(bytes.len() % 4 == 0)]
#[ensures(ret.as_ref().is_ok_and(|values| values.len() * 4 == bytes.len()) || ret.is_err())]
fn decode_f32le_values(bytes: &[u8]) -> Result<Vec<f32>> {
    bytes
        .chunks_exact(4)
        .map(|chunk| {
            let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if value.is_finite() {
                Ok(value)
            } else {
                bail!("F2LLM evidence contains a non-finite embedding component")
            }
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|cosine| cosine.is_finite()) || ret.is_err())]
fn f2llm_cosine(left: &[f32], right: &[f32]) -> Result<f32> {
    if left.is_empty() || right.is_empty() {
        bail!("cannot compare an empty F2LLM embedding");
    }
    if left.len() != right.len() {
        bail!(
            "cannot compare F2LLM embeddings with different dimensions: {} and {}",
            left.len(),
            right.len()
        );
    }
    if left.iter().chain(right).any(|value| !value.is_finite()) {
        bail!("cannot compare an F2LLM embedding with non-finite components");
    }
    let dot = left
        .iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum::<f32>();
    let left_norm = left.iter().map(|value| value * value).sum::<f32>().sqrt();
    let right_norm = right.iter().map(|value| value * value).sum::<f32>().sqrt();
    if left_norm == 0.0 || right_norm == 0.0 {
        bail!("cannot compare a zero F2LLM embedding");
    }
    if !left_norm.is_finite() || !right_norm.is_finite() {
        bail!("cannot compare an F2LLM embedding with a non-finite norm");
    }
    let cosine = dot / (left_norm * right_norm);
    if !cosine.is_finite() {
        bail!("F2LLM cosine is not finite");
    }
    Ok(cosine)
}

const F2LLM_EXTRACTION_EVIDENCE_SCHEMA: &str = "jbotci-f2llm-extraction-wasm-webgpu-v1";
const F2LLM_EXTRACTION_ARTIFACT_MANIFEST_SHA256: &str =
    "f25482d5612b2f74f5b76739eb33bdb52862866918cc7a5e4fb7dfb3aa06c6c2";
const F2LLM_EXTRACTION_TOKENIZER_SHA256: &str =
    "8e2541c74f028cbcefe6903c7f43f6cb0ee4aa9df9b4bbeb38989c06ed902dd6";
const F2LLM_EXTRACTION_N0_CASES: [&str; 13] = [
    "empty",
    "non-ascii",
    "query-coi-ro-do",
    "query-klama-zarci",
    "document-klama-definition",
    "batch-filler-5",
    "batch-filler-6",
    "batch-last-slot",
    "batch-next-slot",
    "token-length-511",
    "token-length-512",
    "token-length-513",
    "multi-window-1025",
];

#[requires(evidence.is_object())]
#[requires(path.components().next().is_some())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_f2llm_extraction_evidence(evidence: &serde_json::Value, path: &Path) -> Result<()> {
    if evidence["schema"] != F2LLM_EXTRACTION_EVIDENCE_SCHEMA {
        bail!(
            "extraction evidence `{}` has unsupported schema",
            path.display()
        );
    }
    for field in ["implementation", "user_agent"] {
        if evidence[field]
            .as_str()
            .is_none_or(|value| value.trim().is_empty())
        {
            bail!(
                "extraction evidence `{}` has no `{field}` provenance",
                path.display()
            );
        }
    }
    let adapter_features = evidence["adapter_features"]
        .as_array()
        .with_context(|| format!("`{}` is missing adapter_features", path.display()))?;
    if adapter_features.is_empty()
        || adapter_features
            .iter()
            .any(|feature| feature.as_str().is_none_or(str::is_empty))
    {
        bail!(
            "extraction evidence `{}` has no valid WebGPU adapter feature inventory",
            path.display()
        );
    }
    if evidence["artifact_manifest_sha256"] != F2LLM_EXTRACTION_ARTIFACT_MANIFEST_SHA256
        || evidence["tokenizer_sha256"] != F2LLM_EXTRACTION_TOKENIZER_SHA256
    {
        bail!(
            "extraction evidence `{}` is not bound to the N0 published artifact bytes",
            path.display()
        );
    }
    if evidence["runtime"] != "jbotci-webgpu-f2llm"
        || evidence["runtime_version"] != "0.2.0"
        || evidence["model_key"] != "f2llm-v2-80m-q4-320"
        || evidence["dimensions"] != 320
        || evidence["max_sequence_length"] != 512
    {
        bail!(
            "extraction evidence `{}` is not for the N0 80m WASM WebGPU runtime",
            path.display()
        );
    }
    if evidence["progress_event_count"]
        .as_u64()
        .is_none_or(|count| count == 0)
    {
        bail!(
            "extraction evidence `{}` contains no awaited artifact progress events",
            path.display()
        );
    }
    let dimensions = evidence["dimensions"]
        .as_u64()
        .with_context(|| format!("`{}` is missing dimensions", path.display()))?
        as usize;
    if dimensions == 0 {
        bail!("extraction evidence dimensions must be positive");
    }
    let cases = evidence["cases"]
        .as_array()
        .with_context(|| format!("`{}` is missing cases", path.display()))?;
    if cases.is_empty() {
        bail!("extraction evidence `{}` has no cases", path.display());
    }
    if cases.len() != F2LLM_EXTRACTION_N0_CASES.len() {
        bail!(
            "extraction evidence `{}` has {} cases, expected all {} N0 cases",
            path.display(),
            cases.len(),
            F2LLM_EXTRACTION_N0_CASES.len()
        );
    }
    let mut names = BTreeSet::new();
    for (case_index, case) in cases.iter().enumerate() {
        let name = case["name"]
            .as_str()
            .with_context(|| format!("`{}` has a case without a name", path.display()))?;
        if name != F2LLM_EXTRACTION_N0_CASES[case_index] {
            bail!(
                "extraction evidence `{}` case {case_index} is `{name}`, expected `{}`",
                path.display(),
                F2LLM_EXTRACTION_N0_CASES[case_index]
            );
        }
        if !names.insert(name) {
            bail!(
                "extraction evidence `{}` repeats case `{name}`",
                path.display()
            );
        }
        let token_ids = case["token_ids"]
            .as_array()
            .with_context(|| format!("case `{name}` is missing token_ids"))?;
        let windows = case["windows"]
            .as_array()
            .with_context(|| format!("case `{name}` is missing windows"))?;
        let mut flattened = Vec::new();
        for window in windows {
            let window = window
                .as_array()
                .with_context(|| format!("case `{name}` contains a non-array window"))?;
            if window.is_empty() || window.len() > 512 {
                bail!("case `{name}` contains an invalid token window length");
            }
            if window.iter().any(|token_id| token_id.as_u64().is_none()) {
                bail!("case `{name}` contains a non-integer token ID");
            }
            flattened.extend(window);
        }
        if flattened != token_ids.iter().collect::<Vec<_>>() {
            bail!("case `{name}` token IDs do not exactly flatten from its windows");
        }
        let encoded = case["embedding_f32le_hex"]
            .as_str()
            .with_context(|| format!("case `{name}` is missing embedding_f32le_hex"))?;
        let bytes = decode_lower_hex(encoded)
            .with_context(|| format!("case `{name}` has invalid f32 byte encoding"))?;
        if bytes.len() != dimensions * 4 {
            bail!(
                "case `{name}` has {} f32 bytes, expected {}",
                bytes.len(),
                dimensions * 4
            );
        }
        let digest = case["embedding_f32le_sha256"]
            .as_str()
            .with_context(|| format!("case `{name}` is missing embedding_f32le_sha256"))?;
        if sha256_hex(&bytes) != digest {
            bail!("case `{name}` f32 digest does not match its exact encoded bytes");
        }
    }
    Ok(())
}

#[requires(!label.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn require_json_equality(
    label: &str,
    before: &serde_json::Value,
    after: &serde_json::Value,
) -> Result<()> {
    if before == after {
        Ok(())
    } else {
        bail!("F2LLM extraction mismatch in {label}")
    }
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|bytes| bytes.len() * 2 == encoded.len()))]
#[expensive_ensures(ret.is_err() || encoded.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))]
fn decode_lower_hex(encoded: &str) -> Result<Vec<u8>> {
    // Fixture text is lowercase. An uppercase letter is not a second spelling.
    jbotci_hex::decode_hex(encoded.as_bytes(), HexAlphabet::Lower).map_err(|error| match error {
        HexDecodeError::Length => anyhow!("hexadecimal text must contain complete byte pairs"),
        HexDecodeError::Encoding => anyhow!("expected lowercase hexadecimal"),
    })
}

#[requires(!args.required.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn f2llm_wasm_export_gate(args: F2LlmWasmExportGateArgs) -> Result<()> {
    let mut unique = BTreeSet::new();
    for required in &args.required {
        if required.is_empty() {
            bail!("required wasm export names must be non-empty");
        }
        if !unique.insert(required) {
            bail!("required wasm export name `{required}` was repeated");
        }
    }
    build_wasm_stack_test_bundle(WasmStackProfile::Debug)?;
    let paths = wasm_stack_test_bundle_paths(WasmStackProfile::Debug)?;
    let glue = fs::read_to_string(&paths.js)
        .with_context(|| format!("reading wasm-bindgen glue `{}`", paths.js.display()))?;
    let wasm = fs::read(&paths.wasm)
        .with_context(|| format!("reading wasm module `{}`", paths.wasm.display()))?;
    if wasm.len() < 8 || &wasm[..4] != b"\0asm" {
        bail!("`{}` is not a WebAssembly module", paths.wasm.display());
    }
    let wasm_exports = wasm_export_names(&wasm)
        .with_context(|| format!("reading exports from `{}`", paths.wasm.display()))?;
    for required in &args.required {
        if !glue.contains(required) {
            bail!("built wasm-bindgen module is missing required JavaScript ABI name `{required}`");
        }
        let wasm_export = f2llm_wasm_export_for_js_name(required)
            .with_context(|| format!("no pinned wasm export mapping exists for `{required}`"))?;
        if !glue.contains(&format!("wasm.{wasm_export}")) {
            bail!(
                "JavaScript ABI name `{required}` is not bridged to pinned wasm export `{wasm_export}`"
            );
        }
        if !wasm_exports.contains(wasm_export) {
            bail!(
                "WebAssembly export section is missing `{wasm_export}` for JavaScript ABI name `{required}`"
            );
        }
    }
    println!(
        "F2LLM wasm export gate passed for {} ABI names in `{}` backed by real exports in `{}`",
        args.required.len(),
        paths.js.display(),
        paths.wasm.display()
    );
    Ok(())
}

#[requires(!name.is_empty())]
#[ensures(ret.is_some() == matches!(
    name,
    "jbotciF2LlmWebGpuRuntimeLoad"
        | "jbotciF2LlmTokenizerLoad"
        | "embedTexts"
        | "scoreF16Vectors"
))]
fn f2llm_wasm_export_for_js_name(name: &str) -> Option<&'static str> {
    match name {
        "jbotciF2LlmWebGpuRuntimeLoad" => Some("jbotciF2LlmWebGpuRuntimeLoad"),
        "jbotciF2LlmTokenizerLoad" => Some("jbotciF2LlmTokenizerLoad"),
        "embedTexts" => Some("jbotcif2llmwebgpuruntime_embedTexts"),
        "scoreF16Vectors" => Some("jbotcif2llmwebgpuruntime_scoreF16Vectors"),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|exports| !exports.contains("")) || ret.is_err())]
fn wasm_export_names(bytes: &[u8]) -> Result<BTreeSet<String>> {
    const WASM_HEADER: &[u8; 8] = b"\0asm\x01\0\0\0";
    if !bytes.starts_with(WASM_HEADER) {
        bail!("invalid WebAssembly header or version");
    }
    let mut cursor = WASM_HEADER.len();
    let mut exports = None;
    while cursor < bytes.len() {
        let section_id = bytes[cursor];
        cursor += 1;
        let section_len = read_wasm_u32(bytes, &mut cursor, "section length")? as usize;
        let section_end = cursor
            .checked_add(section_len)
            .filter(|end| *end <= bytes.len())
            .context("WebAssembly section extends past the end of the module")?;
        if section_id == 7 {
            if exports.is_some() {
                bail!("WebAssembly module contains more than one export section");
            }
            let mut section_cursor = cursor;
            let export_count = read_wasm_u32(bytes, &mut section_cursor, "export count")? as usize;
            let mut section_exports = BTreeSet::new();
            for _ in 0..export_count {
                let name = read_wasm_name(bytes, &mut section_cursor, section_end)?;
                if section_cursor >= section_end {
                    bail!("WebAssembly export is missing its kind");
                }
                section_cursor += 1;
                read_wasm_u32(bytes, &mut section_cursor, "export index")?;
                if section_cursor > section_end {
                    bail!("WebAssembly export extends past its section");
                }
                if !section_exports.insert(name) {
                    bail!("WebAssembly export section repeats an export name");
                }
            }
            if section_cursor != section_end {
                bail!("WebAssembly export section contains trailing bytes");
            }
            exports = Some(section_exports);
        }
        cursor = section_end;
    }
    Ok(exports.unwrap_or_default())
}

#[requires(*cursor <= bytes.len())]
#[requires(end <= bytes.len())]
#[requires(*cursor <= end)]
#[ensures(ret.as_ref().is_ok_and(|name| !name.is_empty()) || ret.is_err())]
fn read_wasm_name(bytes: &[u8], cursor: &mut usize, end: usize) -> Result<String> {
    let name_len = read_wasm_u32(bytes, cursor, "name length")? as usize;
    let name_end = cursor
        .checked_add(name_len)
        .filter(|name_end| *name_end <= end)
        .context("WebAssembly name extends past its section")?;
    if name_len == 0 {
        bail!("WebAssembly export name must not be empty");
    }
    let name = std::str::from_utf8(&bytes[*cursor..name_end])
        .context("WebAssembly export name is not valid UTF-8")?
        .to_owned();
    *cursor = name_end;
    Ok(name)
}

#[requires(*cursor <= bytes.len())]
#[requires(!label.is_empty())]
#[ensures(ret.is_ok() || ret.is_err())]
fn read_wasm_u32(bytes: &[u8], cursor: &mut usize, label: &str) -> Result<u32> {
    let mut value = 0u32;
    for shift in [0, 7, 14, 21, 28] {
        let byte = *bytes
            .get(*cursor)
            .with_context(|| format!("truncated WebAssembly {label}"))?;
        *cursor += 1;
        if shift == 28 && byte & 0xf0 != 0 {
            bail!("WebAssembly {label} exceeds u32");
        }
        value |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("WebAssembly {label} has an overlong LEB128 encoding")
}

#[requires(args.stack_size_kb > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn wasm_stack_test(args: WasmStackTestArgs) -> Result<()> {
    if args.public_dir.is_some() && !args.no_build {
        bail!("--public-dir requires --no-build");
    }
    if !args.no_build {
        build_wasm_stack_test_bundle(args.profile)?;
    }
    let paths = if let Some(public_dir) = args.public_dir.as_deref() {
        wasm_stack_test_public_dir_paths(public_dir)?
    } else {
        wasm_stack_test_bundle_paths(args.profile)?
    };
    let probe = absolute_path(&args.probe)?;
    verify_wasm_stack_test_cases(&args.node, &probe)?;
    let cases = if args.cases.is_empty() {
        WASM_STACK_TEST_CASES
            .iter()
            .map(|case| (*case).to_owned())
            .collect::<Vec<_>>()
    } else {
        for case in &args.cases {
            if !WASM_STACK_TEST_CASES.contains(&case.as_str()) {
                bail!(
                    "unknown Wasm stack probe case `{case}`; known cases: {}",
                    WASM_STACK_TEST_CASES.join(", ")
                );
            }
        }
        args.cases.clone()
    };
    let mut failures = Vec::new();
    for case in &cases {
        // One fresh process per case. The budget this gate defends is a
        // cold-instance property: an engine's first compilation tier uses larger
        // frames than its optimizing tier, so a case that overflows on a fresh
        // instance can pass on a warmed one. Sharing a process between cases
        // would measure the warm path and stop reflecting a user's first click.
        // It also keeps a case that overflowed from influencing any later case.
        let status = ProcessCommand::new(&args.node)
            .arg(format!("--stack-size={}", args.stack_size_kb))
            .arg(&probe)
            .arg("--js")
            .arg(&paths.js)
            .arg("--wasm")
            .arg(&paths.wasm)
            .arg("--ready-js")
            .arg(&paths.ready_js)
            .arg("--default-text")
            .arg(jbotci_web_core::DEFAULT_GENTUFA_TEXT)
            .arg("--case")
            .arg(case)
            .status()
            .with_context(|| {
                format!(
                    "failed to run Wasm stack probe case `{case}` with `{}`",
                    args.node.display()
                )
            })?;
        if !status.success() {
            failures.push(case.clone());
        }
    }
    if failures.is_empty() {
        return Ok(());
    }
    bail!(
        "Wasm stack probe failed at --stack-size={} for: {}",
        args.stack_size_kb,
        failures.join(", ")
    )
}

/// Fails when the runner's case list and the probe's disagree in either
/// direction. Naming a case the probe does not have would fail on its own, but a
/// case the probe gained and the runner never asks for would otherwise be
/// skipped in silence, which is the failure mode a gate must not have.
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn verify_wasm_stack_test_cases(node: &Path, probe: &Path) -> Result<()> {
    let output = ProcessCommand::new(node)
        .arg(probe)
        .arg("--list-cases")
        .output()
        .with_context(|| {
            format!(
                "failed to list Wasm stack probe cases with `{}`",
                node.display()
            )
        })?;
    check_status(
        output.status,
        "node gentufa_compute_stack_probe.mjs --list-cases",
    )?;
    let listed = String::from_utf8(output.stdout)
        .context("Wasm stack probe case list is not UTF-8")?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect::<BTreeSet<_>>();
    let expected = WASM_STACK_TEST_CASES
        .iter()
        .map(|case| (*case).to_owned())
        .collect::<BTreeSet<_>>();
    if listed == expected {
        return Ok(());
    }
    let missing_from_probe = expected.difference(&listed).cloned().collect::<Vec<_>>();
    let missing_from_runner = listed.difference(&expected).cloned().collect::<Vec<_>>();
    bail!(
        "Wasm stack probe case lists disagree; probe is missing [{}] and the runner is missing [{}]",
        missing_from_probe.join(", "),
        missing_from_runner.join(", ")
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_wasm_stack_test_bundle(profile: WasmStackProfile) -> Result<()> {
    prepare_dioxus_web_public_input()?;
    match profile {
        WasmStackProfile::Debug => {
            let status = ProcessCommand::new("dx")
                // Normal wasm-dev builds keep line tables for browser diagnostics, but
                // DWARF does not affect the stack behavior this probe tests. Omit it here
                // while preserving the wasm-dev optimization and stack settings.
                .env("CARGO_PROFILE_WASM_DEV_DEBUG", "0")
                .args([
                    "build",
                    "--web",
                    "-p",
                    "jbotci-app",
                    "--inject-loading-scripts=false",
                ])
                .status()
                .context(
                    "failed to run `dx build --web -p jbotci-app --inject-loading-scripts=false`",
                )?;
            check_status(
                status,
                "dx build --web -p jbotci-app --inject-loading-scripts=false",
            )
        }
        WasmStackProfile::Release => build_web_release(BuildWebReleaseArgs { base_path: None }),
    }
}

#[requires(true)]
#[ensures(
    ret.as_ref().err().is_some()
        || ret
            .as_ref()
            .is_ok_and(|paths| paths.js.is_absolute() && paths.wasm.is_absolute())
)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn wasm_stack_test_bundle_paths(profile: WasmStackProfile) -> Result<WasmBundlePaths> {
    match profile {
        WasmStackProfile::Debug => {
            let public_dir = dioxus_web_public_dir("debug")?;
            let js = public_dir.join("wasm/jbotci-app.js");
            let wasm = public_dir.join("wasm/jbotci-app_bg.wasm");
            let ready_js = public_dir.join("assets/app-module-ready.js");
            ensure_existing_file(&js)?;
            ensure_existing_file(&wasm)?;
            ensure_existing_file(&ready_js)?;
            Ok(new!(WasmBundlePaths { js, wasm, ready_js }))
        }
        WasmStackProfile::Release => {
            let assets_dir = dioxus_web_public_dir("release")?.join("assets");
            let js = newest_file_with_prefix_suffix(&assets_dir, "jbotci-app-", ".js")?;
            let wasm = newest_file_with_prefix_suffix(&assets_dir, "jbotci-app_bg-", ".wasm")?;
            let ready_js = assets_dir.join("app-module-ready.js");
            ensure_existing_file(&ready_js)?;
            Ok(new!(WasmBundlePaths { js, wasm, ready_js }))
        }
    }
}

#[requires(!public_dir.as_os_str().is_empty())]
#[ensures(
    ret.as_ref().err().is_some()
        || ret.as_ref().is_ok_and(|paths| {
            paths.js.is_absolute() && paths.wasm.is_absolute() && paths.ready_js.is_absolute()
        })
)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn wasm_stack_test_public_dir_paths(public_dir: &Path) -> Result<WasmBundlePaths> {
    let public_dir = absolute_path(public_dir)?;
    if !public_dir.is_dir() {
        bail!(
            "Wasm stack probe public directory `{}` does not exist",
            public_dir.display()
        );
    }
    let index_path = public_dir.join("index.html");
    let index = fs::read_to_string(&index_path)
        .with_context(|| format!("reading staged web index `{}`", index_path.display()))?;
    let js_relative = generated_index_asset_path(&index, "generatedJsPath", ".js")?;
    let wasm_relative = generated_index_asset_path(&index, "generatedWasmPath", ".wasm")?;
    let js = contained_public_file(&public_dir, &js_relative)?;
    let wasm = contained_public_file(&public_dir, &wasm_relative)?;
    let ready_js = contained_public_file(&public_dir, Path::new("assets/app-module-ready.js"))?;
    Ok(new!(WasmBundlePaths { js, wasm, ready_js }))
}

#[requires(!binding.is_empty())]
#[requires(suffix.starts_with('.'))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn generated_index_asset_path(index: &str, binding: &str, suffix: &str) -> Result<PathBuf> {
    let prefix = format!("const {binding} = \"");
    let mut values = index.lines().filter_map(|line| {
        line.trim()
            .strip_prefix(&prefix)
            .and_then(|value| value.strip_suffix("\";"))
    });
    let value = values
        .next()
        .with_context(|| format!("staged web index is missing `{binding}`"))?;
    if values.next().is_some() {
        bail!("staged web index contains multiple `{binding}` assignments");
    }
    let path = PathBuf::from(value);
    if value.is_empty()
        || !value.ends_with(suffix)
        || path
            .components()
            .any(|component| !matches!(component, Component::CurDir | Component::Normal(_)))
    {
        bail!("staged web index has invalid `{binding}` path `{value}`");
    }
    Ok(path)
}

#[requires(public_dir.is_absolute())]
#[requires(public_dir.is_dir())]
#[requires(!relative.as_os_str().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute() && path.is_file()) || ret.is_err())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn contained_public_file(public_dir: &Path, relative: &Path) -> Result<PathBuf> {
    if relative
        .components()
        .any(|component| !matches!(component, Component::CurDir | Component::Normal(_)))
    {
        bail!(
            "staged web asset path `{}` is not relative",
            relative.display()
        );
    }
    let canonical_public_dir = fs::canonicalize(public_dir)
        .with_context(|| format!("resolving public directory `{}`", public_dir.display()))?;
    let path = public_dir.join(relative);
    ensure_existing_file(&path)?;
    let canonical_path = fs::canonicalize(&path)
        .with_context(|| format!("resolving staged web asset `{}`", path.display()))?;
    if !canonical_path.starts_with(&canonical_public_dir) {
        bail!(
            "staged web asset `{}` escapes public directory `{}`",
            relative.display(),
            public_dir.display()
        );
    }
    Ok(canonical_path)
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn ensure_existing_file(path: &Path) -> Result<()> {
    if path.is_file() {
        Ok(())
    } else {
        bail!("expected file `{}` to exist", path.display())
    }
}

#[requires(!dir.as_os_str().is_empty())]
#[requires(!prefix.is_empty())]
#[requires(!suffix.is_empty())]
#[ensures(ret.as_ref().err().is_some() || ret.as_ref().is_ok_and(|path| path.is_absolute()))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn newest_file_with_prefix_suffix(dir: &Path, prefix: &str, suffix: &str) -> Result<PathBuf> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in fs::read_dir(dir).with_context(|| format!("reading `{}`", dir.display()))? {
        let entry = entry.with_context(|| format!("reading entry in `{}`", dir.display()))?;
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        if !file_name.starts_with(prefix) || !file_name.ends_with(suffix) {
            continue;
        }
        let modified = entry
            .metadata()
            .with_context(|| format!("reading metadata for `{}`", path.display()))?
            .modified()
            .with_context(|| format!("reading mtime for `{}`", path.display()))?;
        match &newest {
            Some((newest_modified, _)) if *newest_modified >= modified => {}
            _ => newest = Some((modified, path)),
        }
    }
    newest
        .map(|(_, path)| path)
        .ok_or_else(|| anyhow::anyhow!("no `{prefix}*{suffix}` file found in `{}`", dir.display()))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_web_release(args: BuildWebReleaseArgs) -> Result<()> {
    clean_dioxus_web_release_output()?;
    prepare_dioxus_web_public_input()?;
    let mut command = dx_web_release_command("build");
    if let Some(base_path) = args.base_path {
        set_dioxus_base_path_env(&mut command, &base_path);
        command.arg("--base-path").arg(base_path);
    }
    let status = command.status().context("failed to run `dx build`")?;
    check_status(
        status,
        "dx build --web --release --debug-symbols=false --inject-loading-scripts=false",
    )?;
    write_release_service_worker(&dioxus_web_release_dir()?.join("public"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn export_web_embedding_corpus(args: ExportWebEmbeddingCorpusArgs) -> Result<()> {
    let output = absolute_path(&args.output)?;
    write_web_embedding_corpus(&output)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_web_embeddings(args: BuildWebEmbeddingsArgs) -> Result<()> {
    let web_dist = absolute_path(&args.web_dist)?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    let outputs = new!(WebEmbeddingOutputs {
        model_out_root: Path::new(F2LLM_MODEL_ARTIFACT_ROOT_DIR),
        models: existing_output,
        vectors: existing_output,
    });
    // Checked before the corpus export below, so a refused run changes nothing.
    existing_output.check(&web_embedding_assets_dir(&web_dist))?;
    outputs.check_models()?;
    let corpus = match args.corpus {
        Some(path) => absolute_path(&path)?,
        None => {
            let output = absolute_path(Path::new(".jbotci-build/web-embedding-corpus.json"))?;
            write_web_embedding_corpus(&output)?;
            output
        }
    };
    build_web_embedding_assets(&web_dist, &corpus, &args.dtypes, &args.backend, outputs)
}

#[requires(!args.python.trim().is_empty())]
#[requires(args.shard_size > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_f2llm_webgpu_model(args: BuildF2LlmWebgpuModelArgs) -> Result<()> {
    let q4_onnx = resolve_f2llm_q4_onnx(
        args.q4_onnx.as_deref(),
        args.f2llm_artifact_root.as_deref(),
        &args.model_key,
    )?;
    if !q4_onnx.is_file() {
        bail!("F2LLM q4 ONNX model `{}` does not exist", q4_onnx.display());
    }
    let out_dir = absolute_path(&args.out_dir)?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    existing_output.check(&out_dir)?;
    let mut command = ProcessCommand::new(&args.python);
    command
        .arg("tools/embedding-pack/f2llm/export-webgpu-from-onnx-q4.py")
        .arg("--onnx-model")
        .arg(&q4_onnx)
        .arg("--model-key")
        .arg(&args.model_key)
        .arg("--source-model")
        .arg(&args.model_id)
        .arg("--source-revision")
        .arg(f2llm_source_revision(
            &args.model_key,
            args.source_revision.as_deref(),
        )?)
        .arg("--out")
        .arg(&out_dir)
        .arg("--shard-size")
        .arg(args.shard_size.to_string());
    if let Some(model_root) = args.model_root {
        command.arg("--model-root").arg(absolute_path(&model_root)?);
    }
    if existing_output == ExistingOutput::Replace {
        command.arg("--overwrite");
    }
    if let Some(stage) = args.stage {
        command.arg("--stage").arg(absolute_path(&stage)?);
    }
    let status = command.status().with_context(|| {
        format!(
            "failed to build F2LLM WebGPU artifact at `{}`",
            out_dir.display()
        )
    })?;
    check_status(
        status,
        &format!(
            "{} tools/embedding-pack/f2llm/export-webgpu-from-onnx-q4.py",
            args.python
        ),
    )
}

#[requires(!args.python.trim().is_empty())]
#[requires(args.batch_size > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_f2llm_webgpu_vectors(args: BuildF2LlmWebgpuVectorsArgs) -> Result<()> {
    let q4_onnx = resolve_f2llm_q4_onnx(
        args.q4_onnx.as_deref(),
        args.f2llm_artifact_root.as_deref(),
        &args.model_key,
    )?;
    let out_dir = absolute_path(&args.out_dir)?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    existing_output.check(&out_dir)?;
    let corpus = ensure_web_embedding_corpus(args.corpus.as_deref())?;
    run_f2llm_vector_builder(
        &args.python,
        &q4_onnx,
        args.tokenizer_dir.as_deref(),
        &out_dir,
        args.stage.as_deref(),
        &corpus,
        args.batch_size,
        &args.model_key,
        &args.model_id,
        args.revision.as_deref(),
        args.dimensions,
        args.include_wasm_runtime,
        existing_output,
        VectorWorkRetention::UntilPackPromotion,
        args.threads,
        &args.reuse.resolve(),
    )?;
    run_f2llm_vector_validator(
        &args.python,
        &q4_onnx,
        args.tokenizer_dir.as_deref(),
        &out_dir,
        &corpus,
        &args.model_key,
        args.dimensions,
        args.include_wasm_runtime,
        args.threads,
    )
}

/// Build exactly what `publish-f2llm-webgpu-r2` builds, into local
/// directories, so the four packs can be inspected and validated before a
/// separate `--skip-build` publish.
#[requires(!args.python.trim().is_empty())]
#[requires(args.batch_size > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_f2llm_webgpu_assets(args: BuildF2LlmWebgpuAssetsArgs) -> Result<()> {
    let model_out_root = absolute_path(&args.model_out_root)?;
    let vector_out_dir = absolute_path(&args.vector_out_dir)?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    // Checked before the corpus export below, so a refused run changes
    // nothing. The ONNX fallback is built under `model_out_root` too.
    existing_output.check(&model_out_root)?;
    existing_output.check(&vector_out_dir)?;
    let corpus = ensure_web_embedding_corpus(args.corpus.as_deref())?;
    build_all_f2llm_webgpu_assets(
        &args.python,
        &model_out_root,
        &vector_out_dir,
        &corpus,
        args.tokenizer_dir.as_deref(),
        args.f2llm_artifact_root.as_deref(),
        args.batch_size,
        existing_output,
        existing_output,
        VectorBuildParallelism {
            jobs: args.jobs,
            threads_per_job: args.threads_per_job,
        },
        &args.reuse.resolve(),
    )?;
    build_f2llm_onnx_fallback_asset(
        &model_out_root,
        args.f2llm_artifact_root.as_deref(),
        existing_output,
    )
}

#[requires(!args.bucket.trim().is_empty())]
#[requires(!args.embedding_prefix.trim().is_empty())]
#[requires(!args.python.trim().is_empty())]
#[requires(args.batch_size > 0)]
#[requires(!args.reuse.remote_catalog_url.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn publish_f2llm_webgpu_r2(args: PublishF2LlmWebgpuR2Args) -> Result<()> {
    let mut publisher = r2_skip::Session::from_env(args.publication)?;
    let model_out_root = absolute_path(&args.model_out_root)?;
    let vector_out_dir = absolute_path(&args.vector_out_dir)?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    if !args.skip_build {
        // Checked before the corpus export below, so a refused run changes
        // nothing. The ONNX fallback is also built under `model_out_root`, so
        // checking the root covers it along with every model artifact.
        existing_output.check(&model_out_root)?;
        existing_output.check(&vector_out_dir)?;
    }
    let corpus = ensure_web_embedding_corpus(args.corpus.as_deref())?;
    if !args.skip_build {
        build_all_f2llm_webgpu_assets(
            &args.python,
            &model_out_root,
            &vector_out_dir,
            &corpus,
            args.tokenizer_dir.as_deref(),
            args.f2llm_artifact_root.as_deref(),
            args.batch_size,
            existing_output,
            existing_output,
            VectorBuildParallelism {
                jobs: args.jobs,
                threads_per_job: args.threads_per_job,
            },
            &args.reuse.resolve(),
        )?;
        build_f2llm_onnx_fallback_asset(
            &model_out_root,
            args.f2llm_artifact_root.as_deref(),
            existing_output,
        )?;
    } else {
        validate_all_f2llm_vector_packs(
            &args.python,
            &vector_out_dir,
            &corpus,
            args.tokenizer_dir.as_deref(),
            args.f2llm_artifact_root.as_deref(),
        )?;
    }

    // Plan every batch before the first request, so that a file that cannot be published stops the run.
    for batch in
        f2llm_publication_batches(&model_out_root, &vector_out_dir, &args.embedding_prefix)?
    {
        publisher.batch(&args.bucket, &batch)?;
    }

    let merged_catalog_dir = absolute_path(Path::new(".jbotci-build/r2-f2llm-merged-catalog"))?;
    fs::create_dir_all(&merged_catalog_dir)
        .with_context(|| format!("creating `{}`", merged_catalog_dir.display()))?;
    let remote_catalog = serde_json::from_str::<serde_json::Value>(
        &fetch_text(&args.reuse.remote_catalog_url).with_context(|| {
            format!(
                "fetching remote catalog from `{}`",
                args.reuse.remote_catalog_url
            )
        })?,
    )
    .with_context(|| {
        format!(
            "parsing remote catalog from `{}`",
            args.reuse.remote_catalog_url
        )
    })?;
    let local_catalog = read_json_file(&vector_out_dir.join("catalog.json"))?;
    let f2llm_model_keys = F2LLM_MODEL_SPECS
        .iter()
        .map(|spec| spec.model_key.to_owned())
        .collect::<BTreeSet<_>>();
    let merged_catalog =
        merge_embedding_catalog_models(remote_catalog, local_catalog, &f2llm_model_keys)?;
    let catalog_path = merged_catalog_dir.join("catalog.json");
    write_json_file(&catalog_path, &merged_catalog)?;
    let catalog_object =
        r2_upload_object_for_key(&merged_catalog_dir, &args.embedding_prefix, "catalog.json")?;
    publisher.finish(&args.bucket, &catalog_object)
}

#[requires(is_r2_key(embedding_prefix))]
#[ensures(ret.as_ref().is_ok_and(|batches| batches.len() == F2LLM_MODEL_SPECS.len() + 2) || ret.is_err())]
fn f2llm_publication_batches(
    model_out_root: &Path,
    vector_out_dir: &Path,
    embedding_prefix: &str,
) -> Result<Vec<R2Batch>> {
    let mut batches = F2LLM_MODEL_SPECS
        .iter()
        .map(|spec| {
            r2_batch(
                spec.webgpu_r2_prefix,
                r2_upload_tree_objects(
                    &f2llm_model_artifact_out_dir(model_out_root, spec),
                    spec.webgpu_r2_prefix,
                )?,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    batches.push(r2_batch(
        F2LLM_ONNX_FALLBACK_R2_PREFIX,
        r2_upload_tree_objects(
            &f2llm_onnx_fallback_out_dir(model_out_root),
            F2LLM_ONNX_FALLBACK_R2_PREFIX,
        )?,
    )?);
    batches.push(r2_batch(
        embedding_prefix,
        r2_upload_objects_without_catalog(vector_out_dir, embedding_prefix)?,
    )?);
    Ok(batches)
}

#[requires(is_r2_key(prefix))]
#[ensures(ret.as_ref().is_ok_and(|batch| batch.prefix == prefix) || ret.is_err())]
fn r2_batch(prefix: &str, objects: Vec<R2UploadObject>) -> Result<R2Batch> {
    try_new!(R2Batch {
        prefix: prefix.to_owned(),
        objects: objects,
    })
    .with_context(|| format!("planning the objects under `{prefix}`"))
}

#[requires(true)]
#[ensures(true)]
fn previous_directory(path: &Path) -> Result<PathBuf> {
    let mut name = path
        .file_name()
        .context("output directory has no filename")?
        .to_owned();
    name.push(".previous");
    Ok(path.with_file_name(name))
}

#[invariant(output.is_absolute() && staging.is_absolute() && previous.is_absolute())]
struct GgufExportPaths {
    output: PathBuf,
    staging: PathBuf,
    previous: PathBuf,
}

impl GgufExportPaths {
    #[requires(output.is_absolute())]
    #[ensures(true)]
    fn new(output: PathBuf) -> Result<Self> {
        let mut name = output
            .file_name()
            .context("output directory has no filename")?
            .to_owned();
        name.push(".staging");
        let staging = output.with_file_name(name);
        let previous = previous_directory(&output)?;
        Ok(new!(Self {
            output,
            staging,
            previous
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn recover(&self) -> Result<()> {
        if self.previous.exists() {
            if self.output.exists() {
                remove_path_if_exists(&self.previous)?;
            } else {
                fs::rename(&self.previous, &self.output)
                    .with_context(|| format!("restoring export `{}`", self.output.display()))?;
            }
        }
        Ok(())
    }
}

#[requires(true)]
#[ensures(true)]
fn copy_latest_native_pack(
    index: &Path,
    output: &Path,
    model: &str,
) -> Result<jbotci_embeddings::EmbeddingCatalogModel> {
    let spec = jbotci_embeddings::model_spec(model).context("unknown native model")?;
    Ok(jbotci_embeddings::copy_native_pack_for_export(
        index, output, &spec,
    )?)
}

#[requires(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_gguf_embeddings(
    args: BuildGgufEmbeddingsArgs,
    merged_catalog: Option<&Path>,
) -> Result<()> {
    build_gguf_embeddings_with_setup_and_catalog(args, merged_catalog, |command| {
        let status = command
            .status()
            .context("failed to run native embedding setup")?;
        check_status(status, "native embedding setup")
    })
}

#[cfg(test)]
#[requires(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_gguf_embeddings_with_setup(
    args: BuildGgufEmbeddingsArgs,
    setup: impl FnMut(&mut ProcessCommand) -> Result<()>,
) -> Result<()> {
    build_gguf_embeddings_with_setup_and_catalog(args, None, setup)
}

#[requires(parent.is_absolute())]
#[ensures(true)]
fn gguf_index_roots(parent: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    std::iter::once(parent.to_owned())
        .chain(GGUF_MODEL_KEYS.iter().map(move |key| parent.join(key)))
}

#[requires(merged_catalog.is_none_or(Path::is_absolute))]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_gguf_embeddings_with_setup_and_catalog(
    args: BuildGgufEmbeddingsArgs,
    merged_catalog: Option<&Path>,
    mut setup: impl FnMut(&mut ProcessCommand) -> Result<()>,
) -> Result<()> {
    let export = GgufExportPaths::new(absolute_path(&args.out_dir)?)?;
    let index_dir = absolute_path(&args.index_dir)?;
    let model_dir = args.model_dir.as_deref().map(absolute_path).transpose()?;
    let model_cache = match &model_dir {
        Some(path) => path.clone(),
        None => absolute_path(&jbotci_embeddings::default_model_root()?)?,
    };
    let models = selected_gguf_model_keys(&args.models)?;
    let reuse_root = args
        .reuse_index_dir
        .as_deref()
        .map(absolute_path)
        .transpose()?;
    let destination_roots = gguf_index_roots(&index_dir).collect::<Vec<_>>();
    let reuse_roots = reuse_root
        .as_deref()
        .into_iter()
        .flat_map(gguf_index_roots)
        .collect::<Vec<_>>();
    let index_roots = destination_roots.iter().chain(&reuse_roots);

    let mut reuse_inputs = jbotci_embeddings::PackFileInventory::default();
    for root in &reuse_roots {
        reuse_inputs.protect(root)?;
    }
    reuse_inputs.protect_setup_indexes(None, &reuse_roots)?;
    reuse_inputs.refuse_overlap(&index_dir)?;

    // Check the outer writes against every selection. Only a pack plan can exclude its destination.
    let mut protected = reuse_inputs.clone();
    for index in &destination_roots {
        protected.protect(index)?;
        protected.protect(&index.join(jbotci_embeddings::INDEX_BASE_VERSION))?;
    }
    protected.protect_setup_indexes(None, &destination_roots)?;
    protected.protect(&model_cache)?;
    protected.protect_models(&model_cache)?;
    let mut export_inputs = reuse_inputs;
    if let Some(path) = merged_catalog {
        protected.refuse_catalog_write(path)?;
        protected.protect_catalog_write(path)?;
        export_inputs.protect_catalog_write(path)?;
    }
    for path in [&export.output, &export.staging, &export.previous] {
        protected.refuse_overlap(path)?;
        export_inputs.protect(path)?;
    }

    let mut validated_sources = BTreeMap::new();
    if let Some(source) = &reuse_root {
        for model in &models {
            let spec = jbotci_embeddings::model_spec(model).context("unknown native model")?;
            let previous = jbotci_embeddings::validate_native_reuse_source_with_adoption(
                &source.join(model),
                &spec,
                args.adopt_legacy_pack,
            )?;
            jbotci_embeddings::refuse_pack_copy_links(&previous.pack_dir)?;
            validated_sources.insert(model.clone(), previous);
        }
    }
    let mut projected = jbotci_embeddings::PackFileInventory::default();
    for model in &models {
        let spec = jbotci_embeddings::model_spec(model).context("unknown native model")?;
        let mut external = export_inputs.clone();
        let model_index_dir = index_dir.join(model);
        external.protect_setup_indexes(Some(&model_index_dir), index_roots.clone())?;
        external.extend(&projected);
        let target = jbotci_embeddings::preflight_native_export_setup(
            &model_index_dir,
            &model_cache,
            &spec,
            validated_sources.get(model),
            args.force,
            args.adopt_legacy_pack,
            &external,
        )?;
        projected.protect(&target)?;
    }
    export.recover()?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    existing_output.check(&export.output)?;
    let out_dir = &export.staging;
    remove_path_if_exists(out_dir)?;
    fs::create_dir_all(out_dir.join("models"))
        .with_context(|| format!("creating `{}`", out_dir.join("models").display()))?;
    let mut catalog_models = Vec::new();
    for model in &models {
        let model_index_dir = index_dir.join(model);
        // Setup checks checkpoint identity and shard hashes before resuming.
        fs::create_dir_all(&model_index_dir)
            .with_context(|| format!("creating `{}`", model_index_dir.display()))?;
        if let Some(source) = validated_sources.remove(model) {
            let spec = jbotci_embeddings::model_spec(model).context("unknown native model")?;
            let mut external = export_inputs.clone();
            external.protect_setup_indexes(Some(&model_index_dir), index_roots.clone())?;
            external.protect_models(&model_cache)?;
            jbotci_embeddings::seed_native_reuse_index_with_inventory(
                &source,
                &model_index_dir,
                &spec,
                args.force,
                args.adopt_legacy_pack,
                external,
            )?;
        }
        let report_path = model_index_dir.join("setup-report.json");
        match fs::remove_file(&report_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("removing old setup report `{}`", report_path.display())
                });
            }
        }
        let mut command = ProcessCommand::new("cargo");
        command
            .arg("run")
            .arg("--release")
            .arg("-j")
            .arg("8")
            .arg("-p")
            .arg("jbotci");
        if let Some(feature) = args.llama_backend.jbotci_feature() {
            command.arg("--features").arg(feature);
        }
        command
            .arg("--")
            .arg("setup")
            .arg("--embedding")
            .arg("--use-precomputed")
            .arg("never")
            .arg("--model")
            .arg(model)
            .arg("--index-dir")
            .arg(&model_index_dir)
            .arg("--report-json")
            .arg(&report_path);
        if args.force {
            command.arg("--force");
        }
        if let Some(model_dir) = &model_dir {
            command.arg("--model-dir").arg(model_dir);
        }
        for root in index_roots.clone() {
            command.arg("--protect-index-dir").arg(root);
        }
        if reuse_root.is_some() {
            command.arg("--reuse-index-dir").arg(&model_index_dir);
        }
        if args.adopt_legacy_pack {
            command.arg("--adopt-legacy-pack");
        }
        setup(&mut command)?;
        let index_version_dir = model_index_dir.join("v1");
        if !index_version_dir.is_dir() {
            bail!(
                "native embedding setup did not create `{}`",
                index_version_dir.display()
            );
        }
        if reuse_root.is_some() {
            let report: jbotci_embeddings::SetupReport =
                jbotci_embeddings::read_json_file(&report_path)?;
            if report
                .row_counts
                .iter()
                .map(|counts| counts.reused + counts.resumed)
                .sum::<usize>()
                == 0
            {
                bail!("reuse requested for {model}, but setup reused no rows");
            }
        }
        catalog_models.push(copy_latest_native_pack(&model_index_dir, out_dir, model)?);
    }
    let catalog = jbotci_embeddings::EmbeddingCatalog {
        schema_version: jbotci_embeddings::INDEX_SCHEMA_VERSION,
        models: catalog_models,
    };
    jbotci_embeddings::validate_native_export(out_dir, &catalog)?;
    jbotci_embeddings::write_native_export_catalog(out_dir, &catalog)?;
    promote_staged_directory(out_dir, &export.output, &export.previous, existing_output)
}

#[requires(out_dir.is_absolute() && merged_catalog_dir.is_absolute())]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn preflight_gguf_publication_upload(
    model_dir: Option<&Path>,
    out_dir: &Path,
    merged_catalog_dir: &Path,
) -> Result<()> {
    let mut inputs = jbotci_embeddings::PackFileInventory::default();
    inputs.protect(out_dir)?;
    let model_cache = match model_dir {
        Some(path) => absolute_path(path)?,
        None => absolute_path(&jbotci_embeddings::default_model_root()?)?,
    };
    inputs.protect(&model_cache)?;
    inputs.protect_models(&model_cache)?;
    if !out_dir.is_dir() {
        bail!(
            "native GGUF export directory `{}` is missing",
            out_dir.display()
        );
    }
    inputs.protect(&out_dir.join("catalog.json"))?;
    for relative_key in native_catalog_referenced_r2_object_keys(out_dir)? {
        let path = object_key_local_path(out_dir, &relative_key)?;
        inputs.protect(&path)?;
        inputs.protect(&brotli_sidecar_path(&path)?)?;
    }
    inputs.refuse_catalog_write(&merged_catalog_dir.join("catalog.json"))?;
    Ok(())
}

#[requires(!args.bucket.trim().is_empty())]
#[requires(!args.prefix.trim().is_empty())]
#[requires(!args.remote_catalog_url.trim().is_empty())]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn publish_gguf_embeddings_r2(args: PublishGgufEmbeddingsR2Args) -> Result<()> {
    let mut publisher = r2_skip::Session::from_env(args.publication)?;
    let out_dir = absolute_path(&args.out_dir)?;
    let selected_models = selected_gguf_model_keys(&args.models)?;
    let merged_catalog_dir = absolute_path(Path::new(".jbotci-build/r2-gguf-merged-catalog"))?;
    if !args.skip_build {
        build_gguf_embeddings(
            BuildGgufEmbeddingsArgs {
                out_dir: args.out_dir.clone(),
                index_dir: args.index_dir,
                reuse_index_dir: args.reuse_index_dir,
                adopt_legacy_pack: args.adopt_legacy_pack,
                model_dir: args.model_dir,
                models: selected_models.to_vec(),
                force: args.force,
                overwrite: args.overwrite,
                llama_backend: args.llama_backend,
            },
            Some(&merged_catalog_dir.join("catalog.json")),
        )?;
    } else {
        preflight_gguf_publication_upload(
            args.model_dir.as_deref(),
            &out_dir,
            &merged_catalog_dir,
        )?;
        validate_native_gguf_r2_tree(&out_dir)?;
    }
    let pack_objects = r2_upload_native_objects_without_catalog(&out_dir, &args.prefix)?;
    publisher.batch(&args.bucket, &r2_batch(&args.prefix, pack_objects)?)?;

    let remote_catalog =
        fetch_optional_json_catalog(&args.remote_catalog_url).with_context(|| {
            format!(
                "fetching remote native embedding catalog from `{}`",
                args.remote_catalog_url
            )
        })?;
    let local_catalog = read_json_file(&out_dir.join("catalog.json"))?;
    let local_model_keys = embedding_catalog_model_keys(&local_catalog)?;
    let replacement_keys = if args.models.is_empty() {
        local_model_keys
    } else {
        selected_models.into_iter().collect()
    };
    let merged_catalog =
        merge_embedding_catalog_models(remote_catalog, local_catalog, &replacement_keys)?;
    jbotci_embeddings::write_native_export_catalog(&merged_catalog_dir, &merged_catalog)?;
    let catalog_object =
        r2_upload_object_for_key(&merged_catalog_dir, &args.prefix, "catalog.json")?;
    publisher.finish(&args.bucket, &catalog_object)
}

#[requires(!args.bucket.trim().is_empty())]
#[requires(!args.prefix.trim().is_empty())]
#[requires(!args.embedding_dtypes.is_empty())]
#[requires(!args.backend.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn publish_web_embeddings_r2(args: PublishWebEmbeddingsR2Args) -> Result<()> {
    let mut publisher = r2_skip::Session::from_env(args.publication)?;
    let output = absolute_path(&args.out_dir)?;
    let existing_output = ExistingOutput::from_overwrite_flag(args.overwrite);
    let outputs = new!(WebEmbeddingOutputs {
        model_out_root: Path::new(F2LLM_MODEL_ARTIFACT_ROOT_DIR),
        models: existing_output,
        vectors: existing_output,
    });
    // Checked before the corpus export below, so a refused run changes nothing.
    existing_output.check(&output)?;
    outputs.check_models()?;
    let corpus = match args.corpus {
        Some(path) => absolute_path(&path)?,
        None => {
            let output = absolute_path(Path::new(".jbotci-build/web-embedding-corpus.json"))?;
            write_web_embedding_corpus(&output)?;
            output
        }
    };
    build_web_embedding_assets_to(
        &output,
        &corpus,
        &args.embedding_dtypes,
        &args.backend,
        outputs,
    )?;
    let objects = r2_upload_objects_without_catalog(&output, &args.prefix)?;
    publisher.batch(&args.bucket, &r2_batch(&args.prefix, objects)?)?;
    let catalog_object = r2_upload_object_for_key(&output, &args.prefix, "catalog.json")?;
    publisher.finish(&args.bucket, &catalog_object)
}

#[requires(matches!(subcommand, "build" | "bundle"))]
#[ensures(true)]
fn dx_web_release_command(subcommand: &str) -> ProcessCommand {
    let mut command = ProcessCommand::new("dx");
    command
        .arg(subcommand)
        .arg("--web")
        .arg("--release")
        .arg("-p")
        .arg("jbotci-app")
        // dx 0.7.10 retains the DWARF pipeline that can make wasm-opt abort.
        // Its hotpatch fix (#5720) does not address this failure.
        .arg("--debug-symbols=false")
        // Our index.html starts the app. dx 0.7.10 still injects a second loader by default.
        .arg("--inject-loading-scripts=false");
    command
}

#[requires(true)]
#[ensures(true)]
fn set_dioxus_base_path_env(command: &mut ProcessCommand, base_path: &str) {
    if let Some(asset_root) = dioxus_asset_root(base_path) {
        command.env("DIOXUS_ASSET_ROOT", asset_root);
    } else {
        command.env_remove("DIOXUS_ASSET_ROOT");
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|root| root.starts_with('/') && root.len() > 1))]
#[ensures(ret.as_ref().is_none_or(|root| !root.ends_with('/')))]
fn dioxus_asset_root(base_path: &str) -> Option<String> {
    let trimmed = base_path.trim().trim_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(format!("/{trimmed}"))
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn clean_dioxus_web_release_output() -> Result<()> {
    // dx 0.7.10 does not remove obsolete output assets. Start each release bundle clean.
    let release_dir = dioxus_web_release_dir()?;
    if release_dir.exists() {
        fs::remove_dir_all(&release_dir).with_context(|| {
            format!(
                "removing old Dioxus release web output `{}`",
                release_dir.display()
            )
        })?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn dioxus_web_release_dir() -> Result<PathBuf> {
    dioxus_web_profile_dir("release")
}

#[requires(!profile.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn dioxus_web_public_dir(profile: &str) -> Result<PathBuf> {
    Ok(dioxus_web_profile_dir(profile)?.join("public"))
}

#[requires(!profile.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn dioxus_web_profile_dir(profile: &str) -> Result<PathBuf> {
    Ok(cargo_target_dir()?
        .join("dx")
        .join("jbotci-app")
        .join(profile)
        .join("web"))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn cargo_target_dir() -> Result<PathBuf> {
    if let Some(value) = std::env::var_os("CARGO_TARGET_DIR") {
        let path = PathBuf::from(value);
        if path.as_os_str().is_empty() {
            bail!("CARGO_TARGET_DIR is set to an empty path");
        }
        return absolute_path(&path);
    }
    cargo_metadata_target_dir()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn cargo_metadata_target_dir() -> Result<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| std::ffi::OsString::from("cargo"));
    let output = ProcessCommand::new(&cargo)
        .args(["metadata", "--format-version=1", "--no-deps"])
        .output()
        .with_context(|| format!("failed to run `{}` metadata", Path::new(&cargo).display()))?;
    check_status(output.status, "cargo metadata --format-version=1 --no-deps")?;
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parsing Cargo metadata JSON")?;
    let target_dir = metadata
        .get("target_directory")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("Cargo metadata JSON is missing `target_directory`"))?;
    absolute_path(Path::new(target_dir))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn prepare_dioxus_web_public_input() -> Result<()> {
    remove_obsolete_web_public_assets(&dioxus_web_public_input_dir())?;
    copy_stable_web_assets_to_public(&dioxus_web_public_input_dir())
}

#[requires(true)]
#[ensures(!ret.as_os_str().is_empty())]
fn dioxus_web_public_input_dir() -> PathBuf {
    PathBuf::from(DIOXUS_WEB_PUBLIC_INPUT_DIR)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn remove_obsolete_web_public_assets(public_dir: &Path) -> Result<()> {
    remove_obsolete_web_public_dir(public_dir, Path::new(WEB_ASSET_SYNC_TEMP_DIR_NAME))?;
    remove_web_asset_sync_temp_dir(Path::new(WEB_ASSET_SYNC_TEMP_DIR));
    remove_obsolete_web_public_dir(public_dir, Path::new("assets/generated"))?;
    remove_obsolete_web_public_file(public_dir, Path::new("manifest.webmanifest"))?;
    remove_obsolete_web_public_file(public_dir, Path::new("assets/manifest.webmanifest"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn remove_obsolete_web_public_dir(public_dir: &Path, relative: &Path) -> Result<()> {
    let path = public_dir.join(relative);
    match fs::remove_dir_all(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| {
            format!(
                "removing obsolete web public asset directory `{}`",
                path.display()
            )
        }),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn remove_obsolete_web_public_file(public_dir: &Path, relative: &Path) -> Result<()> {
    let path = public_dir.join(relative);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| {
            format!(
                "removing obsolete web public asset file `{}`",
                path.display()
            )
        }),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_stable_web_assets_to_public(public_dir: &Path) -> Result<()> {
    copy_stable_web_asset_file(
        public_dir,
        Path::new("manifest.webmanifest"),
        Path::new("assets/manifest.webmanifest"),
    )?;
    copy_stable_web_asset_dir(public_dir, Path::new("icons"), Path::new("assets/icons"))?;
    copy_stable_web_asset_dir(
        public_dir,
        Path::new("cll/media"),
        Path::new("assets/cll/media"),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_stable_web_asset_file(
    public_dir: &Path,
    source_relative: &Path,
    target_relative: &Path,
) -> Result<()> {
    let source = Path::new(SHARED_UI_ASSET_DIR).join(source_relative);
    let target = public_dir.join(target_relative);
    copy_web_asset_file_atomically(&source, &target, "stable web asset")
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_stable_web_asset_dir(
    public_dir: &Path,
    source_relative: &Path,
    target_relative: &Path,
) -> Result<()> {
    let source_dir = Path::new(SHARED_UI_ASSET_DIR).join(source_relative);
    let target_dir = public_dir.join(target_relative);
    copy_flat_web_asset_dir(&source_dir, &target_dir, "stable web asset")
}

#[requires(source_dir.is_dir())]
#[requires(!description.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_flat_web_asset_dir(source_dir: &Path, target_dir: &Path, description: &str) -> Result<()> {
    fs::create_dir_all(target_dir).with_context(|| {
        format!(
            "creating {description} directory `{}`",
            target_dir.display()
        )
    })?;
    let mut source_file_names = BTreeSet::new();
    for entry in fs::read_dir(source_dir)
        .with_context(|| format!("reading {description}s from `{}`", source_dir.display()))?
    {
        let entry = entry
            .with_context(|| format!("reading {description} under `{}`", source_dir.display()))?;
        if !entry
            .file_type()
            .with_context(|| format!("reading file type for `{}`", entry.path().display()))?
            .is_file()
        {
            continue;
        }
        let file_name = entry.file_name();
        source_file_names.insert(file_name.clone());
        let target = target_dir.join(file_name);
        copy_web_asset_file_atomically(&entry.path(), &target, description)?;
    }
    remove_obsolete_flat_web_asset_files(target_dir, &source_file_names, description)
}

#[requires(source.is_file())]
#[requires(!description.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_web_asset_file_atomically(source: &Path, target: &Path, description: &str) -> Result<()> {
    let parent = target
        .parent()
        .with_context(|| format!("{description} target `{}` has no parent", target.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("creating {description} directory `{}`", parent.display()))?;
    let temp_dir = web_asset_sync_temp_dir(target);
    fs::create_dir_all(&temp_dir).with_context(|| {
        format!(
            "creating temporary {description} directory `{}`",
            temp_dir.display()
        )
    })?;
    let file_name = target.file_name().with_context(|| {
        format!(
            "{description} target `{}` has no file name",
            target.display()
        )
    })?;
    let temp_path = temp_dir.join(format!(
        "{}-{}-{}.tmp",
        std::process::id(),
        WEB_ASSET_COPY_COUNTER.fetch_add(1, Ordering::Relaxed),
        file_name.to_string_lossy()
    ));
    fs::copy(source, &temp_path).with_context(|| {
        format!(
            "copying {description} `{}` to temporary file `{}`",
            source.display(),
            temp_path.display()
        )
    })?;
    let result = match fs::rename(&temp_path, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            fs::remove_file(target).with_context(|| {
                format!(
                    "removing old {description} `{}` before replace",
                    target.display()
                )
            })?;
            fs::rename(&temp_path, target).with_context(|| {
                format!(
                    "moving temporary {description} `{}` to `{}`",
                    temp_path.display(),
                    target.display()
                )
            })
        }
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            Err(error).with_context(|| {
                format!(
                    "moving temporary {description} `{}` to `{}`",
                    temp_path.display(),
                    target.display()
                )
            })
        }
    };
    if result.is_ok() {
        remove_web_asset_sync_temp_dir(&temp_dir);
    }
    result
}

#[requires(!contents.is_empty())]
#[requires(!description.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_web_asset_text_atomically(target: &Path, contents: &str, description: &str) -> Result<()> {
    let parent = target
        .parent()
        .with_context(|| format!("{description} target `{}` has no parent", target.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("creating {description} directory `{}`", parent.display()))?;
    let temp_dir = web_asset_sync_temp_dir(target);
    fs::create_dir_all(&temp_dir).with_context(|| {
        format!(
            "creating temporary {description} directory `{}`",
            temp_dir.display()
        )
    })?;
    let file_name = target.file_name().with_context(|| {
        format!(
            "{description} target `{}` has no file name",
            target.display()
        )
    })?;
    let temp_path = temp_dir.join(format!(
        "{}-{}-{}.tmp",
        std::process::id(),
        WEB_ASSET_COPY_COUNTER.fetch_add(1, Ordering::Relaxed),
        file_name.to_string_lossy()
    ));
    fs::write(&temp_path, contents).with_context(|| {
        format!(
            "writing {description} temporary file `{}`",
            temp_path.display()
        )
    })?;
    let result = match fs::rename(&temp_path, target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            fs::remove_file(target).with_context(|| {
                format!(
                    "removing old {description} `{}` before replace",
                    target.display()
                )
            })?;
            fs::rename(&temp_path, target).with_context(|| {
                format!(
                    "moving temporary {description} `{}` to `{}`",
                    temp_path.display(),
                    target.display()
                )
            })
        }
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            Err(error).with_context(|| {
                format!(
                    "moving temporary {description} `{}` to `{}`",
                    temp_path.display(),
                    target.display()
                )
            })
        }
    };
    if result.is_ok() {
        remove_web_asset_sync_temp_dir(&temp_dir);
    }
    result
}

#[requires(true)]
#[ensures(!ret.as_os_str().is_empty())]
fn web_asset_sync_temp_dir(target: &Path) -> PathBuf {
    let public_input_dir = dioxus_web_public_input_dir();
    if target.starts_with(&public_input_dir) {
        return PathBuf::from(WEB_ASSET_SYNC_TEMP_DIR);
    }
    target
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(WEB_ASSET_SYNC_TEMP_DIR_NAME)
}

#[requires(!description.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn remove_obsolete_flat_web_asset_files(
    target_dir: &Path,
    source_file_names: &BTreeSet<std::ffi::OsString>,
    description: &str,
) -> Result<()> {
    let entries = match fs::read_dir(target_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| {
                format!(
                    "reading {description} target directory `{}`",
                    target_dir.display()
                )
            });
        }
    };
    for entry in entries {
        let entry = entry
            .with_context(|| format!("reading {description} under `{}`", target_dir.display()))?;
        if entry.file_name() == WEB_ASSET_SYNC_TEMP_DIR_NAME {
            match fs::remove_dir_all(entry.path()) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "removing temporary {description} directory `{}`",
                            entry.path().display()
                        )
                    });
                }
            }
            continue;
        }
        if source_file_names.contains(&entry.file_name()) {
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("reading file type for `{}`", entry.path().display())
                });
            }
        };
        if file_type.is_file() || file_type.is_symlink() {
            match fs::remove_file(entry.path()) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "removing obsolete {description} `{}`",
                            entry.path().display()
                        )
                    });
                }
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn dist_server(args: DistServerArgs) -> Result<()> {
    let out_dir = absolute_path(&args.out_dir)?;
    if !args.skip_web_bundle {
        if out_dir.exists() {
            fs::remove_dir_all(&out_dir)
                .with_context(|| format!("removing old web bundle `{}`", out_dir.display()))?;
        }
        run_dx_bundle(&out_dir, &args.base_path)?;
    }
    let web_dist = web_dist_dir(&out_dir)?;
    if !args.skip_web_embeddings {
        let corpus = absolute_path(Path::new(".jbotci-build/web-embedding-corpus.json"))?;
        write_web_embedding_corpus(&corpus)?;
        // The bundle is this command's own output, regenerated on every run,
        // so its packs are replaced. The models it exports on the way go to a
        // directory reserved for the bundle rather than the shared default
        // model root, which standalone builds and publishing use.
        let model_out_root = out_dir.with_file_name(format!(
            "{}.f2llm-models",
            out_dir
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("jbotci-web")
        ));
        build_web_embedding_assets(
            &web_dist,
            &corpus,
            &args.embedding_dtypes,
            &args.embedding_backend,
            new!(WebEmbeddingOutputs {
                model_out_root: &model_out_root,
                models: ExistingOutput::Replace,
                vectors: ExistingOutput::Replace,
            }),
        )?;
    }
    server_bundle_path(&out_dir).map(|_| ())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn run_dx_bundle(out_dir: &Path, base_path: &str) -> Result<()> {
    clean_dioxus_web_release_output()?;
    prepare_dioxus_web_public_input()?;
    let mut command = ProcessCommand::new("dx");
    set_dioxus_base_path_env(&mut command, base_path);
    command
        .arg("bundle")
        .arg("--out-dir")
        .arg(out_dir)
        .arg("@client")
        .arg("--web")
        .arg("-p")
        .arg("jbotci-app")
        .arg("--release")
        .arg("--debug-symbols=false")
        // Our index.html starts the app. dx 0.7.10 still injects a second loader by default.
        .arg("--inject-loading-scripts=false")
        .arg("--base-path")
        .arg(base_path)
        .arg("@server")
        .arg("--server")
        .arg("-p")
        .arg("jbotci-server")
        .arg("--release");
    let status = command.status().context("failed to run `dx bundle`")?;
    check_status(
        status,
        "dx bundle @client --web -p jbotci-app --release --debug-symbols=false --inject-loading-scripts=false @server --server -p jbotci-server --release",
    )?;
    let web_dist = web_dist_dir(out_dir)?;
    write_release_service_worker(&web_dist)?;
    server_bundle_path(out_dir)?;
    Ok(())
}

#[requires(out_dir.is_absolute())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_dir()) || ret.is_err())]
fn web_dist_dir(out_dir: &Path) -> Result<PathBuf> {
    let candidates = [out_dir.join("public"), out_dir.to_path_buf()];
    candidates
        .into_iter()
        .find(|candidate| candidate.join("index.html").is_file())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "could not find Dioxus web `index.html` under `{}`",
                out_dir.display()
            )
        })
}

#[requires(out_dir.is_absolute())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_file()) || ret.is_err())]
fn server_bundle_path(out_dir: &Path) -> Result<PathBuf> {
    let server = out_dir.join("server");
    if server.is_file() {
        Ok(server)
    } else {
        bail!(
            "could not find Dioxus server bundle executable at `{}`",
            server.display()
        )
    }
}

#[requires(!args.image.trim().is_empty())]
#[requires(!args.web_embeddings_base_url.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn render_docker_build(args: RenderDockerBuildArgs) -> Result<()> {
    let engine = args.engine.resolve()?;
    let engine_command = engine.command_name();
    let git_commit = current_git_commit()?;
    let mut command = ProcessCommand::new(engine_command);
    command.arg("build");
    if args.no_cache {
        command.arg("--no-cache");
    }
    command
        .arg("-f")
        .arg("deploy/render/Dockerfile")
        .arg("-t")
        .arg(&args.image)
        .arg("--build-arg")
        .arg(format!("BASE_PATH={}", args.base_path))
        .arg("--build-arg")
        .arg(format!(
            "WEB_EMBEDDINGS_BASE_URL={}",
            args.web_embeddings_base_url
        ))
        .arg("--build-arg")
        .arg(format!("RENDER_GIT_COMMIT={git_commit}"))
        .arg(".");
    let status = command
        .status()
        .context("failed to run Render Docker build")?;
    check_status(
        status,
        &format!("{engine_command} build -f deploy/render/Dockerfile"),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|commit| is_git_commit_hash(commit)) || ret.is_err())]
fn current_git_commit() -> Result<String> {
    let output = ProcessCommand::new("git")
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .context("failed to run `git rev-parse HEAD` for Render Docker build")?;
    if !output.status.success() {
        bail!("`git rev-parse HEAD` failed while preparing Render Docker build");
    }
    let commit = String::from_utf8(output.stdout)
        .context("`git rev-parse HEAD` did not return UTF-8 output")?
        .trim()
        .to_owned();
    if !is_git_commit_hash(&commit) {
        bail!(
            "`git rev-parse HEAD` returned `{commit}`, expected a 40-character hexadecimal Git commit hash"
        );
    }
    Ok(commit)
}

#[requires(true)]
#[ensures(true)]
fn is_git_commit_hash(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|character| character.is_ascii_hexdigit())
}

#[requires(!args.image.trim().is_empty())]
#[requires(!args.web_embeddings_base_url.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn render_docker_run(args: RenderDockerRunArgs) -> Result<()> {
    if !args.no_build {
        render_docker_build(RenderDockerBuildArgs {
            engine: args.engine,
            image: args.image.clone(),
            base_path: args.base_path.clone(),
            web_embeddings_base_url: args.web_embeddings_base_url.clone(),
            no_cache: false,
        })?;
    }
    let engine = args.engine.resolve()?;
    let engine_command = engine.command_name();
    let host_url = format!("http://127.0.0.1:{}", args.host_port);
    println!("running {} on {}", args.image, host_url);
    let status = ProcessCommand::new(engine_command)
        .arg("run")
        .arg("--rm")
        .arg("-p")
        .arg(format!(
            "127.0.0.1:{}:{}",
            args.host_port, args.container_port
        ))
        .arg("-e")
        .arg("IP=0.0.0.0")
        .arg("-e")
        .arg(format!("PORT={}", args.container_port))
        .arg("-e")
        .arg(format!(
            "DIOXUS_ASSET_ROOT={}",
            dioxus_runtime_asset_root(&args.base_path)
        ))
        .arg("-e")
        .arg("DIOXUS_PUBLIC_PATH=/opt/jbotci/public")
        .arg("-e")
        .arg(format!(
            "JBOTCI_WEB_EMBEDDINGS_BASE_URL={}",
            args.web_embeddings_base_url
        ))
        .arg(&args.image)
        .status()
        .context("failed to run Render Docker image")?;
    check_status(status, &format!("{engine_command} run jbotci-render"))
}

#[requires(!command_name.trim().is_empty())]
#[ensures(true)]
fn container_engine_available(command_name: &str) -> bool {
    ProcessCommand::new(command_name)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[requires(true)]
#[ensures(ret.starts_with('/'))]
fn dioxus_runtime_asset_root(base_path: &str) -> String {
    let trimmed = base_path.trim().trim_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        format!("/{trimmed}")
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_release_service_worker(public_dir: &Path) -> Result<()> {
    let precache_paths = release_service_worker_precache_paths(public_dir)?;
    let cache_version = release_service_worker_cache_version(public_dir, &precache_paths)?;
    let contents = render_release_service_worker(&cache_version, &precache_paths)?;
    write_web_asset_text_atomically(
        &public_dir.join(RELEASE_SERVICE_WORKER_FILE_NAME),
        &contents,
        "release service worker",
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|paths| paths.iter().all(|path| !path.starts_with('/'))) || ret.is_err())]
#[ensures(ret.as_ref().is_ok_and(|paths| paths.windows(2).all(|pair| pair[0] <= pair[1])) || ret.is_err())]
fn release_service_worker_precache_paths(public_dir: &Path) -> Result<Vec<String>> {
    if !public_dir.is_dir() {
        bail!(
            "release web public directory `{}` does not exist",
            public_dir.display()
        );
    }
    let mut paths = Vec::new();
    for entry in WalkDir::new(public_dir) {
        let entry = entry
            .with_context(|| format!("walking release web output `{}`", public_dir.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = web_relative_asset_path(public_dir, entry.path())?;
        if release_service_worker_should_precache(&relative) {
            paths.push(relative);
        }
    }
    paths.sort();
    Ok(paths)
}

#[requires(root.is_dir())]
#[requires(path.is_file())]
#[ensures(ret.as_ref().is_ok_and(|path| !path.is_empty() && !path.starts_with('/')) || ret.is_err())]
fn web_relative_asset_path(root: &Path, path: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).with_context(|| {
        format!(
            "making `{}` relative to `{}`",
            path.display(),
            root.display()
        )
    })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(part) => {
                let text = part.to_str().with_context(|| {
                    format!("release web asset path `{}` is not utf-8", path.display())
                })?;
                parts.push(text);
            }
            _ => bail!(
                "release web asset path `{}` is not normalized",
                path.display()
            ),
        }
    }
    if parts.is_empty() {
        bail!(
            "release web asset path `{}` has no relative components",
            path.display()
        );
    }
    Ok(parts.join("/"))
}

#[requires(!path.is_empty())]
#[ensures(true)]
fn release_service_worker_should_precache(path: &str) -> bool {
    path != RELEASE_SERVICE_WORKER_FILE_NAME
        && !path.ends_with(".br")
        && !path.ends_with(".gz")
        && !path.ends_with(".map")
        && !path.starts_with("assets/embeddings/")
}

#[requires(public_dir.is_dir())]
#[requires(paths.iter().all(|path| !path.is_empty() && !path.starts_with('/')))]
#[ensures(ret.as_ref().is_ok_and(|version| !version.is_empty()) || ret.is_err())]
fn release_service_worker_cache_version(public_dir: &Path, paths: &[String]) -> Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(RELEASE_SERVICE_WORKER_TEMPLATE.as_bytes());
    hasher.update([0]);
    for path in paths {
        let bytes = fs::read(public_dir.join(path))
            .with_context(|| format!("reading release web asset `{path}` for cache version"))?;
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(&bytes);
        hasher.update([0xff]);
    }
    let hash = base16ct::lower::encode_string(&hasher.finalize());
    Ok(hash[..16].to_owned())
}

#[requires(web_dist.is_dir())]
#[requires(corpus.is_file())]
#[requires(!dtypes.is_empty())]
#[requires(!backend.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_web_embedding_assets(
    web_dist: &Path,
    corpus: &Path,
    dtypes: &[String],
    backend: &str,
    outputs: WebEmbeddingOutputs<'_>,
) -> Result<()> {
    build_web_embedding_assets_to(
        &web_embedding_assets_dir(web_dist),
        corpus,
        dtypes,
        backend,
        outputs,
    )
}

/// Where a web bundle keeps its embedding packs.
#[requires(true)]
#[ensures(ret.starts_with(web_dist))]
fn web_embedding_assets_dir(web_dist: &Path) -> PathBuf {
    web_dist
        .join("assets")
        .join("embeddings")
        .join("web")
        .join("v1")
}

/// Where the web embedding build writes the WebGPU model artifacts it exports
/// on the way, and what it may do with existing model and vector outputs.
#[invariant(
    model_out_root.components().next().is_some(),
    "model artifact directories are derived from a non-empty root"
)]
#[derive(Debug, Clone, Copy)]
struct WebEmbeddingOutputs<'a> {
    model_out_root: &'a Path,
    models: ExistingOutput,
    vectors: ExistingOutput,
}

impl WebEmbeddingOutputs<'_> {
    /// Check every model artifact directory against the model policy, so a
    /// command can refuse before its corpus export.
    #[requires(true)]
    #[ensures(self.models == ExistingOutput::Replace -> ret.is_ok())]
    fn check_models(&self) -> Result<()> {
        for spec in F2LLM_MODEL_SPECS {
            self.models
                .check(&f2llm_model_artifact_out_dir(self.model_out_root, spec))?;
        }
        Ok(())
    }
}

#[requires(corpus.is_file())]
#[requires(!dtypes.is_empty())]
#[requires(!backend.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_web_embedding_assets_to(
    output: &Path,
    corpus: &Path,
    dtypes: &[String],
    backend: &str,
    outputs: WebEmbeddingOutputs<'_>,
) -> Result<()> {
    let _ = (dtypes, backend);
    build_all_f2llm_webgpu_assets(
        "python3",
        outputs.model_out_root,
        output,
        corpus,
        None,
        None,
        8,
        outputs.models,
        outputs.vectors,
        VectorBuildParallelism::SEQUENTIAL,
        &WebVectorReuseArgs::default(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_file()) || ret.is_err())]
fn ensure_web_embedding_corpus(corpus: Option<&Path>) -> Result<PathBuf> {
    match corpus {
        Some(path) => {
            let path = absolute_path(path)?;
            if !path.is_file() {
                bail!("web embedding corpus `{}` does not exist", path.display());
            }
            Ok(path)
        }
        None => {
            let output = absolute_path(Path::new(".jbotci-build/web-embedding-corpus.json"))?;
            write_web_embedding_corpus(&output)?;
            Ok(output)
        }
    }
}

#[requires(root.components().next().is_some())]
#[requires(!spec.webgpu_artifact_dir_name.is_empty())]
#[ensures(ret.ends_with("v1"))]
fn f2llm_model_artifact_out_dir(root: &Path, spec: &F2LlmAssetSpec) -> PathBuf {
    root.join(spec.webgpu_artifact_dir_name).join("v1")
}

#[requires(root.components().next().is_some())]
#[ensures(ret.ends_with("v1"))]
fn f2llm_onnx_fallback_out_dir(root: &Path) -> PathBuf {
    root.join("f2llm-v2-80m-onnx-q4").join("v1")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn resolve_f2llm_artifact_root(root: Option<&Path>) -> Result<PathBuf> {
    match root {
        Some(path) => absolute_path(path),
        None => {
            let value = std::env::var_os(F2LLM_ARTIFACT_ROOT_ENV).with_context(|| {
                format!(
                    "F2LLM artifact root is required; pass `--f2llm-artifact-root` or set `{F2LLM_ARTIFACT_ROOT_ENV}`"
                )
            })?;
            absolute_path(Path::new(&value))
        }
    }
}

#[requires(!spec.q4_onnx_relative.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn resolve_f2llm_spec_q4_onnx(
    spec: &F2LlmAssetSpec,
    artifact_root: Option<&Path>,
) -> Result<PathBuf> {
    let root = resolve_f2llm_artifact_root(artifact_root)?;
    Ok(root.join(spec.q4_onnx_relative))
}

#[requires(!model_key.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|revision| !revision.is_empty()) || ret.is_err())]
fn f2llm_source_revision<'a>(model_key: &str, explicit: Option<&'a str>) -> Result<&'a str> {
    if let Some(revision) = explicit {
        if revision.trim().is_empty() {
            bail!("source revision must not be empty");
        }
        return Ok(revision);
    }
    F2LLM_MODEL_SPECS
        .iter()
        .find(|spec| spec.model_key == model_key)
        .map(|spec| spec.model_revision)
        .with_context(|| {
            format!(
                "no pinned source revision for F2LLM model `{model_key}`; pass an explicit revision"
            )
        })
}

#[requires(!model_key.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn resolve_f2llm_q4_onnx(
    q4_onnx: Option<&Path>,
    artifact_root: Option<&Path>,
    model_key: &str,
) -> Result<PathBuf> {
    if let Some(q4_onnx) = q4_onnx {
        return absolute_path(q4_onnx);
    }
    let spec = F2LLM_MODEL_SPECS
        .iter()
        .find(|spec| spec.model_key == model_key)
        .with_context(|| {
            format!("no built-in F2LLM artifact path for model key `{model_key}`; pass `--q4-onnx`")
        })?;
    resolve_f2llm_spec_q4_onnx(spec, artifact_root)
}

/// Sets the shared failure flag when dropped during unwinding (normal exit
/// forgets it), so a panicking vector-build worker stops the queue.
#[invariant(true)]
struct StopQueueOnUnwind<'a> {
    failed: &'a std::sync::atomic::AtomicBool,
}

impl Drop for StopQueueOnUnwind<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.failed.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// How many model vector builds run at once, and how many ONNX Runtime
/// threads each gets.
///
/// Per-process throughput stops improving at a few threads (measured on an M1
/// Ultra: 7.4 docs/s at 2 threads, 12.6 at 4, 19.0 at 8, 19.9 at 16), so
/// several models each limited to a few threads finish far sooner than one
/// model at a time with every core.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct VectorBuildParallelism {
    jobs: NonZeroUsize,
    threads_per_job: Option<NonZeroUsize>,
}

impl VectorBuildParallelism {
    /// One model at a time, ONNX Runtime's default threading.
    const SEQUENTIAL: Self = Self {
        jobs: NonZeroUsize::MIN,
        threads_per_job: None,
    };
}

#[requires(!python.trim().is_empty())]
#[requires(batch_size > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[allow(clippy::too_many_arguments)]
fn build_all_f2llm_webgpu_assets(
    python: &str,
    model_out_root: &Path,
    vector_out_dir: &Path,
    corpus: &Path,
    tokenizer_dir: Option<&Path>,
    artifact_root: Option<&Path>,
    batch_size: usize,
    models: ExistingOutput,
    vectors: ExistingOutput,
    parallelism: VectorBuildParallelism,
    reuse: &WebVectorReuseArgs,
) -> Result<()> {
    if matches!(reuse.source, WebVectorReuseSource::Pack { .. }) {
        bail!(
            "--reuse-from names one pack. Use --reuse-catalog or --reuse-published for all models"
        );
    }
    for model in &reuse.new_models {
        if !F2LLM_MODEL_SPECS.iter().any(|spec| spec.model_key == model) {
            bail!("unknown model named by --new-model: {model}");
        }
    }
    // Check every output up front, before hours of model export and
    // embedding work, rather than failing on the last model.
    vectors.check(vector_out_dir)?;
    for spec in F2LLM_MODEL_SPECS {
        models.check(&f2llm_model_artifact_out_dir(model_out_root, spec))?;
    }
    let vector_parts_root = vector_out_dir.with_file_name(format!(
        "{}.parts",
        vector_out_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("r2-web-embeddings-f2llm")
    ));
    // Keep partial chunks across failed runs. Each builder validates its own
    // checkpoint against the current model, corpus and chunk layout.
    fs::create_dir_all(&vector_parts_root)
        .with_context(|| format!("creating `{}`", vector_parts_root.display()))?;

    // Export into scratch so failed vector builds do not leave model outputs
    // that trigger the final-output refusal on retry.
    let model_stage = vector_parts_root.join("model-artifacts");
    // Model export is quick, so it runs first and in order; the vector builds
    // are the long part and run up to `parallelism.jobs` at a time.
    let mut jobs = Vec::new();
    for spec in F2LLM_MODEL_SPECS {
        let q4_onnx = resolve_f2llm_spec_q4_onnx(spec, artifact_root)?;
        build_f2llm_webgpu_model(BuildF2LlmWebgpuModelArgs {
            q4_onnx: Some(q4_onnx.clone()),
            f2llm_artifact_root: None,
            model_key: spec.model_key.to_owned(),
            model_id: spec.model_id.to_owned(),
            source_revision: Some(spec.model_revision.to_owned()),
            model_root: None,
            out_dir: f2llm_model_artifact_out_dir(&model_stage, spec),
            stage: None,
            shard_size: 4 * 1024 * 1024,
            python: python.to_owned(),
            overwrite: true,
        })?;
        jobs.push((spec, q4_onnx, vector_parts_root.join(spec.id)));
    }

    // Largest model first: the 0.6b build is about half the work, so it bounds
    // the total time and must not start last.
    let mut queue = jobs.iter().collect::<Vec<_>>();
    queue.sort_by_key(|(spec, _, _)| std::cmp::Reverse(spec.parameters_millions));
    let workers = parallelism.jobs.get().min(queue.len()).max(1);
    // Without an explicit count, the workers actually started split the cores
    // evenly (at least one thread each), so `--jobs` alone never
    // oversubscribes them and never leaves cores idle.
    let threads_per_job = parallelism.threads_per_job.or_else(|| {
        (workers > 1)
            .then(|| std::thread::available_parallelism().ok())
            .flatten()
            .map(|cores| NonZeroUsize::new(cores.get() / workers).unwrap_or(NonZeroUsize::MIN))
    });
    let build_part = |(spec, q4_onnx, part_dir): &(&F2LlmAssetSpec, PathBuf, PathBuf)| {
        run_f2llm_vector_builder(
            python,
            q4_onnx,
            tokenizer_dir,
            part_dir,
            None,
            corpus,
            batch_size,
            spec.model_key,
            spec.model_id,
            Some(spec.model_revision),
            spec.dimensions,
            spec.include_wasm_runtime,
            // Completed intermediate parts can coexist with unfinished models.
            // Rebuild them through the same identity checks as unfinished parts.
            ExistingOutput::Replace,
            VectorWorkRetention::UntilAggregatePromotion,
            threads_per_job,
            reuse,
        )
        .and_then(|()| {
            run_f2llm_vector_validator(
                python,
                q4_onnx,
                tokenizer_dir,
                part_dir,
                corpus,
                spec.model_key,
                spec.dimensions,
                spec.include_wasm_runtime,
                threads_per_job,
            )
        })
        .with_context(|| format!("building the {} vector pack", spec.model_key))
    };
    // A shared queue: each worker takes the next model until none remain or
    // some build has failed (or panicked), so a failure stops new builds from
    // starting while the running ones finish.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::atomic::AtomicBool::new(false);
    let errors = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                // Marks the queue failed if this worker unwinds, so a panic
                // stops new builds just as an error does.
                let guard = StopQueueOnUnwind { failed: &failed };
                while !failed.load(std::sync::atomic::Ordering::SeqCst) {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(job) = queue.get(index) else {
                        break;
                    };
                    if let Err(error) = build_part(job) {
                        failed.store(true, std::sync::atomic::Ordering::SeqCst);
                        errors
                            .lock()
                            .expect("no worker panics while holding the lock")
                            .push(error);
                    }
                }
                std::mem::forget(guard);
            });
        }
    });
    let mut errors = errors
        .into_inner()
        .expect("no worker panicked while holding the lock")
        .into_iter();
    if let Some(first) = errors.next() {
        // Report every failed model, side by side rather than as a chain of
        // causes, not only the first to finish.
        let rest = errors.collect::<Vec<_>>();
        if rest.is_empty() {
            return Err(first);
        }
        let mut message = format!("{} vector builds failed:\n- {first:#}", rest.len() + 1);
        for error in rest {
            message.push_str(&format!("\n- {error:#}"));
        }
        bail!(message);
    }
    let part_dirs = jobs
        .into_iter()
        .map(|(_, _, part_dir)| part_dir)
        .collect::<Vec<_>>();
    merge_f2llm_vector_pack_parts(&part_dirs, vector_out_dir, vectors)?;
    for spec in F2LLM_MODEL_SPECS {
        let target = f2llm_model_artifact_out_dir(model_out_root, spec);
        fs::create_dir_all(target.parent().context("model output has no parent")?)?;
        promote_directory(
            &f2llm_model_artifact_out_dir(&model_stage, spec),
            &target,
            models,
        )?;
    }
    // The merged output now holds a copy of every part. A failed run keeps
    // its parts and checkpoints for the next invocation.
    fs::remove_dir_all(&vector_parts_root)
        .with_context(|| format!("removing `{}`", vector_parts_root.display()))
}

#[requires(!python.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_all_f2llm_vector_packs(
    python: &str,
    vector_out_dir: &Path,
    corpus: &Path,
    tokenizer_dir: Option<&Path>,
    artifact_root: Option<&Path>,
) -> Result<()> {
    for spec in F2LLM_MODEL_SPECS {
        let q4_onnx = resolve_f2llm_spec_q4_onnx(spec, artifact_root)?;
        run_f2llm_vector_validator(
            python,
            &q4_onnx,
            tokenizer_dir,
            vector_out_dir,
            corpus,
            spec.model_key,
            spec.dimensions,
            spec.include_wasm_runtime,
            None,
        )?;
    }
    Ok(())
}

#[requires(!part_dirs.is_empty())]
#[requires(part_dirs.iter().all(|path| path.is_dir()))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn merge_f2llm_vector_pack_parts(
    part_dirs: &[PathBuf],
    out_dir: &Path,
    existing_output: ExistingOutput,
) -> Result<()> {
    let stage = out_dir.with_file_name(format!(
        "{}.staging",
        out_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("r2-web-embeddings-f2llm")
    ));
    fs::remove_dir_all(&stage).ok();
    fs::create_dir_all(stage.join("models"))
        .with_context(|| format!("creating `{}`", stage.display()))?;
    let mut models = Vec::new();
    for part_dir in part_dirs {
        let catalog = read_json_file(&part_dir.join("catalog.json"))?;
        let part_models = catalog
            .get("models")
            .and_then(serde_json::Value::as_array)
            .context("F2LLM vector part catalog `models` must be an array")?;
        for model in part_models {
            let model_key = json_string_field(model, "model_key")?;
            copy_dir_recursive(
                &part_dir.join("models").join(model_key),
                &stage.join("models").join(model_key),
                "F2LLM vector pack model",
            )?;
            models.push(model.clone());
        }
    }
    write_json_file(
        &stage.join("catalog.json"),
        &serde_json::json!({
            "schema_version": 1,
            "models": models,
        }),
    )?;
    promote_directory(&stage, out_dir, existing_output)
}

#[requires(source.is_dir())]
#[requires(!description.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_dir_recursive(source: &Path, target: &Path, description: &str) -> Result<()> {
    remove_path_if_exists(target)?;
    for entry in WalkDir::new(source) {
        let entry = entry.with_context(|| format!("walking `{}`", source.display()))?;
        let relative = entry.path().strip_prefix(source).with_context(|| {
            format!(
                "making `{}` relative to `{}`",
                entry.path().display(),
                source.display()
            )
        })?;
        let target_path = target.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target_path).with_context(|| {
                format!(
                    "creating {description} directory `{}`",
                    target_path.display()
                )
            })?;
        } else if entry.file_type().is_file() {
            let parent = target_path
                .parent()
                .with_context(|| format!("target `{}` has no parent", target_path.display()))?;
            fs::create_dir_all(parent).with_context(|| {
                format!("creating {description} directory `{}`", parent.display())
            })?;
            fs::copy(entry.path(), &target_path).with_context(|| {
                format!(
                    "copying {description} `{}` to `{}`",
                    entry.path().display(),
                    target_path.display()
                )
            })?;
        }
    }
    Ok(())
}

#[requires(stage.is_dir())]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn promote_directory(stage: &Path, output: &Path, existing_output: ExistingOutput) -> Result<()> {
    let backup = previous_directory(output)?;
    promote_staged_directory(stage, output, &backup, existing_output)
}

#[requires(stage.is_dir())]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn promote_staged_directory(
    stage: &Path,
    output: &Path,
    backup: &Path,
    existing_output: ExistingOutput,
) -> Result<()> {
    existing_output.check(output)?;
    fs::remove_dir_all(backup).ok();
    if output.exists() {
        fs::rename(output, backup).with_context(|| {
            format!(
                "moving previous output `{}` to `{}`",
                output.display(),
                backup.display()
            )
        })?;
    }
    fs::rename(stage, output)
        .with_context(|| format!("promoting `{}` to `{}`", stage.display(), output.display()))?;
    fs::remove_dir_all(backup).ok();
    Ok(())
}

#[requires(root.components().next().is_some())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn build_f2llm_onnx_fallback_asset(
    root: &Path,
    artifact_root: Option<&Path>,
    existing_output: ExistingOutput,
) -> Result<()> {
    let spec = F2LLM_MODEL_SPECS
        .iter()
        .find(|spec| spec.include_wasm_runtime)
        .context("F2LLM model table must contain a WASM fallback model")?;
    let source = resolve_f2llm_spec_q4_onnx(spec, artifact_root)?;
    let output = f2llm_onnx_fallback_out_dir(root);
    existing_output.check(&output)?;
    // The staging directory is this function's own scratch, never an output.
    let stage = output.with_file_name("v1.staging");
    fs::remove_dir_all(&stage).ok();
    fs::create_dir_all(&stage).with_context(|| format!("creating `{}`", stage.display()))?;
    let model_target = stage.join("model_q4.onnx");
    fs::copy(&source, &model_target).with_context(|| {
        format!(
            "copying F2LLM ONNX fallback `{}` to `{}`",
            source.display(),
            model_target.display()
        )
    })?;
    let bytes =
        fs::read(&model_target).with_context(|| format!("reading `{}`", model_target.display()))?;
    write_json_file(
        &stage.join("manifest.json"),
        &serde_json::json!({
            "schema_version": 1,
            "runtime": "jbotci-onnxruntime-web-f2llm",
            "artifact_version": "0.4.0",
            "model_key": spec.model_key,
            "source_model": spec.model_id,
            "source_revision": spec.model_revision,
            "model_url": "model_q4.onnx",
            "model_byte_length": bytes.len(),
            "model_sha256": sha256_hex(&bytes),
            "max_sequence_length": F2LLM_MAX_SEQUENCE_LENGTH,
            "dimensions": spec.dimensions,
        }),
    )?;
    promote_directory(&stage, &output, existing_output)
}

/// Intermediate model packs retain chunks until the combined output is promoted.
#[invariant(true)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum VectorWorkRetention {
    UntilPackPromotion,
    UntilAggregatePromotion,
}

#[requires(!python.trim().is_empty())]
#[requires(batch_size > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[allow(clippy::too_many_arguments)]
fn run_f2llm_vector_builder(
    python: &str,
    q4_onnx: &Path,
    tokenizer_dir: Option<&Path>,
    out_dir: &Path,
    stage: Option<&Path>,
    corpus: &Path,
    batch_size: usize,
    model_key: &str,
    model_id: &str,
    revision: Option<&str>,
    dimensions: usize,
    include_wasm_runtime: bool,
    existing_output: ExistingOutput,
    work_retention: VectorWorkRetention,
    threads: Option<NonZeroUsize>,
    reuse: &WebVectorReuseArgs,
) -> Result<()> {
    if !q4_onnx.is_file() {
        bail!("F2LLM q4 ONNX model `{}` does not exist", q4_onnx.display());
    }
    if !corpus.is_file() {
        bail!("web embedding corpus `{}` does not exist", corpus.display());
    }
    let mut command = ProcessCommand::new(python);
    command
        .arg("tools/embedding-pack/f2llm/build-vector-pack.py")
        .arg("--input")
        .arg(corpus)
        .arg("--out")
        .arg(out_dir)
        .arg("--q4-onnx")
        .arg(q4_onnx)
        .arg("--model-key")
        .arg(model_key)
        .arg("--model-id")
        .arg(model_id)
        .arg("--revision")
        .arg(f2llm_source_revision(model_key, revision)?)
        .arg("--dimensions")
        .arg(dimensions.to_string())
        .arg("--vector-space-key")
        .arg(F2LLM_VECTOR_SPACE_KEY)
        .arg("--max-sequence-length")
        .arg(F2LLM_MAX_SEQUENCE_LENGTH.to_string())
        .arg("--batch-size")
        .arg(batch_size.to_string());
    if work_retention == VectorWorkRetention::UntilAggregatePromotion {
        command.arg("--keep-work");
    }
    reuse.append_to(&mut command);
    if include_wasm_runtime {
        command.arg("--include-wasm-runtime");
    }
    if existing_output == ExistingOutput::Replace {
        command.arg("--overwrite");
    }
    if let Some(threads) = threads {
        command.arg("--threads").arg(threads.to_string());
    }
    if let Some(tokenizer_dir) = tokenizer_dir {
        command
            .arg("--tokenizer-dir")
            .arg(absolute_path(tokenizer_dir)?);
    }
    if let Some(stage) = stage {
        command.arg("--stage").arg(absolute_path(stage)?);
    }
    let status = command.status().with_context(|| {
        format!(
            "failed to build F2LLM vector pack at `{}`",
            out_dir.display()
        )
    })?;
    check_status(
        status,
        &format!("{python} tools/embedding-pack/f2llm/build-vector-pack.py"),
    )
}

#[requires(!python.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[allow(clippy::too_many_arguments)]
fn run_f2llm_vector_validator(
    python: &str,
    q4_onnx: &Path,
    tokenizer_dir: Option<&Path>,
    out_dir: &Path,
    corpus: &Path,
    model_key: &str,
    dimensions: usize,
    include_wasm_runtime: bool,
    threads: Option<NonZeroUsize>,
) -> Result<()> {
    if !q4_onnx.is_file() {
        bail!("F2LLM q4 ONNX model `{}` does not exist", q4_onnx.display());
    }
    if !out_dir.is_dir() {
        bail!("F2LLM vector pack `{}` does not exist", out_dir.display());
    }
    if !corpus.is_file() {
        bail!("web embedding corpus `{}` does not exist", corpus.display());
    }
    let mut command = ProcessCommand::new(python);
    command
        .arg("tools/embedding-pack/f2llm/validate-vector-pack.py")
        .arg("--pack")
        .arg(out_dir)
        .arg("--corpus")
        .arg(corpus)
        .arg("--q4-onnx")
        .arg(q4_onnx)
        .arg("--model-key")
        .arg(model_key)
        .arg("--dimensions")
        .arg(dimensions.to_string())
        .arg("--vector-space-key")
        .arg(F2LLM_VECTOR_SPACE_KEY)
        .arg("--max-sequence-length")
        .arg(F2LLM_MAX_SEQUENCE_LENGTH.to_string());
    if include_wasm_runtime {
        command.arg("--include-wasm-runtime");
    }
    if let Some(threads) = threads {
        command.arg("--threads").arg(threads.to_string());
    }
    if let Some(tokenizer_dir) = tokenizer_dir {
        command
            .arg("--tokenizer-dir")
            .arg(absolute_path(tokenizer_dir)?);
    }
    let status = command.status().with_context(|| {
        format!(
            "failed to validate F2LLM vector pack at `{}`",
            out_dir.display()
        )
    })?;
    check_status(
        status,
        &format!("{python} tools/embedding-pack/f2llm/validate-vector-pack.py"),
    )
}

#[requires(build_root.is_dir())]
#[requires(!prefix.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|objects| !objects.iter().any(|object| object.object_key.ends_with("/catalog.json"))) || ret.is_err())]
fn r2_upload_objects_without_catalog(
    build_root: &Path,
    prefix: &str,
) -> Result<Vec<R2UploadObject>> {
    let prefix = normalize_r2_key(prefix)?;
    catalog_referenced_r2_object_keys(build_root)?
        .into_iter()
        .map(|relative_key| r2_upload_object_for_key(build_root, &prefix, &relative_key))
        .collect()
}

#[requires(build_root.is_dir())]
#[requires(!prefix.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|objects| !objects.iter().any(|object| object.object_key.ends_with("/catalog.json"))) || ret.is_err())]
fn r2_upload_native_objects_without_catalog(
    build_root: &Path,
    prefix: &str,
) -> Result<Vec<R2UploadObject>> {
    let prefix = normalize_r2_key(prefix)?;
    native_catalog_referenced_r2_object_keys(build_root)?
        .into_iter()
        .map(|relative_key| r2_upload_object_for_key(build_root, &prefix, &relative_key))
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|keys| !keys.is_empty()) || ret.is_err())]
fn selected_gguf_model_keys(models: &[String]) -> Result<Vec<String>> {
    let allowed = GGUF_MODEL_KEYS.iter().copied().collect::<BTreeSet<_>>();
    let selected = if models.is_empty() {
        GGUF_MODEL_KEYS
            .iter()
            .map(|model| (*model).to_owned())
            .collect::<Vec<_>>()
    } else {
        let mut seen = BTreeSet::new();
        let mut selected = Vec::new();
        for model in models {
            if !allowed.contains(model.as_str()) {
                bail!(
                    "unsupported native GGUF embedding model `{}`; supported models are: {}",
                    model,
                    GGUF_MODEL_KEYS.join(", ")
                );
            }
            if seen.insert(model.as_str()) {
                selected.push(model.clone());
            }
        }
        selected
    };
    Ok(selected)
}

#[requires(catalog.get("models").is_some())]
#[ensures(ret.as_ref().is_ok_and(|keys| !keys.is_empty()) || ret.is_err())]
fn embedding_catalog_model_keys(catalog: &serde_json::Value) -> Result<BTreeSet<String>> {
    let models = catalog
        .get("models")
        .and_then(serde_json::Value::as_array)
        .context("embedding catalog `models` must be an array")?;
    let mut keys = BTreeSet::new();
    for model in models {
        keys.insert(json_string_field(model, "model_key")?.to_owned());
    }
    if keys.is_empty() {
        bail!("embedding catalog must contain at least one model");
    }
    Ok(keys)
}

#[requires(build_root.is_dir())]
#[requires(!prefix.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|objects| objects.iter().all(|object| object.object_key.starts_with(prefix.trim().trim_matches('/')))) || ret.is_err())]
fn r2_upload_tree_objects(build_root: &Path, prefix: &str) -> Result<Vec<R2UploadObject>> {
    let prefix = normalize_r2_key(prefix)?;
    let mut objects = Vec::new();
    for entry in WalkDir::new(build_root) {
        let entry = entry.with_context(|| format!("walking `{}`", build_root.display()))?;
        if !entry.file_type().is_file() || path_has_extension(entry.path(), "br") {
            continue;
        }
        let relative = entry.path().strip_prefix(build_root).with_context(|| {
            format!(
                "making upload path `{}` relative to `{}`",
                entry.path().display(),
                build_root.display()
            )
        })?;
        let relative_key = relative_path_to_object_key(relative)?;
        objects.push(r2_upload_object_for_key(
            build_root,
            &prefix,
            &relative_key,
        )?);
    }
    objects.sort_by(|left, right| {
        let left_manifest = left.role == R2ObjectRole::Manifest;
        let right_manifest = right.role == R2ObjectRole::Manifest;
        left_manifest
            .cmp(&right_manifest)
            .then_with(|| left.object_key.cmp(&right.object_key))
    });
    Ok(objects)
}

#[requires(build_root.is_dir())]
#[ensures(ret.as_ref().is_ok_and(|keys| !keys.is_empty() && !keys.contains(&"catalog.json".to_owned())) || ret.is_err())]
fn catalog_referenced_r2_object_keys(build_root: &Path) -> Result<Vec<String>> {
    let catalog = read_json_file(&build_root.join("catalog.json"))?;
    let mut keys = BTreeSet::new();
    let models = catalog
        .get("models")
        .and_then(serde_json::Value::as_array)
        .context("web embedding catalog `models` must be an array")?;
    for model in models {
        let vector_spaces = model
            .get("vector_spaces")
            .and_then(serde_json::Value::as_array)
            .context("web embedding catalog `vector_spaces` must be an array")?;
        for vector_space in vector_spaces {
            let manifest_key = json_string_field(vector_space, "manifest_url")?;
            let manifest_dir_key = manifest_key
                .strip_suffix("/manifest.json")
                .context("web embedding manifest_url must end with `/manifest.json`")?;
            keys.insert(manifest_key.to_owned());
            let manifest = read_json_file(&object_key_local_path(build_root, manifest_key)?)?;
            let corpora = manifest
                .get("corpora")
                .and_then(serde_json::Value::as_array)
                .context("web embedding manifest `corpora` must be an array")?;
            for corpus in corpora {
                let items_key = join_relative_object_key(
                    manifest_dir_key,
                    json_string_field(corpus, "items_url")?,
                )?;
                let vector_key = join_relative_object_key(
                    manifest_dir_key,
                    json_string_field(corpus, "vector_url")?,
                )?;
                keys.insert(items_key);
                keys.insert(vector_key);
            }
        }
    }
    Ok(keys.into_iter().collect())
}

#[requires(build_root.is_dir())]
#[ensures(ret.as_ref().is_ok_and(|keys| !keys.is_empty() && !keys.contains(&"catalog.json".to_owned())) || ret.is_err())]
fn native_catalog_referenced_r2_object_keys(build_root: &Path) -> Result<Vec<String>> {
    let catalog = read_json_file(&build_root.join("catalog.json"))?;
    let mut keys = BTreeSet::new();
    let models = catalog
        .get("models")
        .and_then(serde_json::Value::as_array)
        .context("native embedding catalog `models` must be an array")?;
    for model in models {
        let manifest_key = json_string_field(model, "manifest_url")?;
        let manifest_dir_key = manifest_key
            .strip_suffix("/manifest.json")
            .context("native embedding manifest_url must end with `/manifest.json`")?;
        keys.insert(manifest_key.to_owned());
        let manifest = read_json_file(&object_key_local_path(build_root, manifest_key)?)?;
        let corpora = manifest
            .get("corpora")
            .and_then(serde_json::Value::as_array)
            .context("native embedding manifest `corpora` must be an array")?;
        for corpus in corpora {
            let items_key = join_relative_object_key(
                manifest_dir_key,
                json_string_field(corpus, "items_url")?,
            )?;
            keys.insert(items_key);
            let shards = corpus
                .get("shards")
                .and_then(serde_json::Value::as_array)
                .context("native embedding corpus `shards` must be an array")?;
            for shard in shards {
                let shard_key =
                    join_relative_object_key(manifest_dir_key, json_string_field(shard, "url")?)?;
                keys.insert(shard_key);
            }
        }
    }
    Ok(keys.into_iter().collect())
}

#[requires(build_root.is_dir())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_native_gguf_r2_tree(build_root: &Path) -> Result<()> {
    let keys = native_catalog_referenced_r2_object_keys(build_root)?;
    for key in keys {
        let path = object_key_local_path(build_root, &key)?;
        if !path.is_file() {
            bail!(
                "native GGUF embedding object `{}` is missing under `{}`",
                key,
                build_root.display()
            );
        }
    }
    Ok(())
}

#[requires(path.components().next().is_some())]
#[ensures(ret.as_ref().is_ok_and(|value| value.is_object() || value.is_array() || value.is_null() || value.is_boolean() || value.is_number() || value.is_string()) || ret.is_err())]
fn read_json_file(path: &Path) -> Result<serde_json::Value> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("reading JSON file `{}`", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing JSON file `{}`", path.display()))
}

#[requires(path.components().next().is_some())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_json_file(path: &Path, value: &serde_json::Value) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value)
        .with_context(|| format!("rendering JSON for `{}`", path.display()))?;
    text.push('\n');
    fs::write(path, text).with_context(|| format!("writing JSON file `{}`", path.display()))
}

#[requires(!model_keys.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|value| value.get("models").and_then(serde_json::Value::as_array).is_some()) || ret.is_err())]
fn merge_embedding_catalog_models(
    remote_catalog: serde_json::Value,
    replacement_catalog: serde_json::Value,
    model_keys: &BTreeSet<String>,
) -> Result<serde_json::Value> {
    if remote_catalog
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(1)
    {
        bail!("remote embedding catalog schema_version must be 1");
    }
    if replacement_catalog
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(1)
    {
        bail!("replacement embedding catalog schema_version must be 1");
    }
    let remote_models = remote_catalog
        .get("models")
        .and_then(serde_json::Value::as_array)
        .context("remote embedding catalog `models` must be an array")?;
    let replacement_models = replacement_catalog
        .get("models")
        .and_then(serde_json::Value::as_array)
        .context("replacement embedding catalog `models` must be an array")?;
    let mut replacements = BTreeMap::new();
    for model in replacement_models {
        let Some(model_key) = model.get("model_key").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if !model_keys.contains(model_key) {
            continue;
        }
        if replacements
            .insert(model_key.to_owned(), model.clone())
            .is_some()
        {
            bail!("replacement embedding catalog contains multiple `{model_key}` entries");
        }
    }
    for model_key in model_keys {
        if !replacements.contains_key(model_key) {
            bail!("replacement embedding catalog does not contain `{model_key}`");
        }
    }
    let mut merged = Vec::new();
    let mut inserted = BTreeSet::new();
    for model in remote_models {
        if let Some(model_key) = model.get("model_key").and_then(serde_json::Value::as_str)
            && model_keys.contains(model_key)
        {
            if inserted.insert(model_key.to_owned()) {
                merged.push(replacements[model_key].clone());
            }
            continue;
        }
        merged.push(model.clone());
    }
    for model_key in model_keys {
        if !inserted.contains(model_key) {
            merged.push(replacements[model_key].clone());
        }
    }
    Ok(serde_json::json!({
        "schema_version": 1,
        "models": merged,
    }))
}

#[requires(!url.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|value| value.get("models").and_then(serde_json::Value::as_array).is_some()) || ret.is_err())]
fn fetch_optional_json_catalog(url: &str) -> Result<serde_json::Value> {
    match ureq::get(url).call() {
        Ok(mut response) => {
            let text = response
                .body_mut()
                .with_config()
                .limit(64 * 1024 * 1024)
                .read_to_string()
                .with_context(|| format!("reading response body from `{url}`"))?;
            let value: serde_json::Value = serde_json::from_str(&text)
                .with_context(|| format!("parsing JSON from `{url}`"))?;
            if value
                .get("models")
                .and_then(serde_json::Value::as_array)
                .is_none()
            {
                bail!("remote catalog from `{url}` must contain a `models` array");
            }
            Ok(value)
        }
        Err(ureq::Error::StatusCode(404)) => Ok(serde_json::json!({
            "schema_version": 1,
            "models": [],
        })),
        Err(error) => Err(error).with_context(|| format!("GET `{url}`")),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|value| !value.is_empty()) || ret.is_err())]
fn json_string_field<'a>(value: &'a serde_json::Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .with_context(|| format!("web embedding JSON field `{field}` must be a non-empty string"))
}

#[requires(!base.trim().is_empty())]
#[requires(!relative.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|key| !key.starts_with('/')) || ret.is_err())]
fn join_relative_object_key(base: &str, relative: &str) -> Result<String> {
    let base = normalize_r2_key(base)?;
    let relative = normalize_r2_key(relative)?;
    Ok(format!("{base}/{relative}"))
}

/// Return whether the reader and Wrangler address the same object with this key.
///
/// The reader encodes each part of a key. Wrangler puts the raw key into a URL, where `#`, `?`, `%`
/// or `\` changes the object that the upload reaches. A key of the characters below needs no
/// encoding, so both address the same object.
#[requires(true)]
#[ensures(ret -> !key.is_empty())]
fn is_r2_key(key: &str) -> bool {
    key.split('/').all(|part| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    })
}

/// Accept a key or a prefix that a publisher can write. One slash at each end is optional.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|key| is_r2_key(key)) || ret.is_err())]
fn normalize_r2_key(key: &str) -> Result<String> {
    let normalized = key.strip_prefix('/').unwrap_or(key);
    let normalized = normalized.strip_suffix('/').unwrap_or(normalized);
    if !is_r2_key(normalized) {
        bail!(
            "R2 key or prefix `{key}` is not valid. Use parts of the characters `A-Z a-z 0-9 . _ -` \
             with single slashes between them. No part can be empty, `.` or `..`"
        );
    }
    Ok(normalized.to_owned())
}

#[requires(build_root.is_dir())]
#[requires(!relative_key.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|path| path.starts_with(build_root)) || ret.is_err())]
fn object_key_local_path(build_root: &Path, relative_key: &str) -> Result<PathBuf> {
    let mut path = build_root.to_path_buf();
    for component in normalize_r2_key(relative_key)?.split('/') {
        path.push(component);
    }
    Ok(path)
}

#[requires(build_root.is_dir())]
#[requires(!prefix.trim().is_empty())]
#[requires(!relative_key.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|object| object.object_key.starts_with(prefix)) || ret.is_err())]
fn r2_upload_object_for_key(
    build_root: &Path,
    prefix: &str,
    relative_key: &str,
) -> Result<R2UploadObject> {
    let relative_key = normalize_r2_key(relative_key)?;
    r2_upload_object(
        &object_key_local_path(build_root, &relative_key)?,
        &format!("{prefix}/{relative_key}"),
        &[prefix],
    )
}

/// Plan the upload of one local file. Its valid `.br` sibling takes precedence.
#[requires(true)]
#[ensures(true)]
fn r2_upload_object(
    original: &Path,
    key: &str,
    catalog_prefixes: &[&str],
) -> Result<R2UploadObject> {
    let key = normalize_r2_key(key)?;
    let data!(R2LocalFile {
        local_path,
        content_encoding
    }) = select_r2_local_file(original)?.into_data();
    Ok(new!(R2UploadObject {
        local_path: local_path,
        content_type: r2_content_type(&key),
        content_encoding: content_encoding,
        role: R2ObjectRole::of(&key, catalog_prefixes),
        object_key: key,
    }))
}

#[invariant(content_encoding.is_none() || *content_encoding == Some("br"))]
struct R2LocalFile {
    local_path: PathBuf,
    content_encoding: Option<&'static str>,
}

#[requires(true)]
#[ensures(ret.as_ref().map_or(true, |selected| selected.content_encoding.is_some() || selected.local_path == original))]
fn select_r2_local_file(original: &Path) -> Result<R2LocalFile> {
    if !original.is_file() {
        bail!(
            "local R2 source file `{}` does not exist",
            original.display()
        );
    }
    let brotli = brotli_sidecar_path(original)?;
    let (local_path, content_encoding) = if brotli.is_file() {
        jbotci_embeddings::validate_brotli_sibling(original)?;
        (brotli, Some("br"))
    } else {
        (original.to_path_buf(), None)
    };
    Ok(new!(R2LocalFile {
        local_path: local_path,
        content_encoding: content_encoding
    }))
}

#[requires(path.components().next().is_some())]
#[ensures(ret.as_ref().is_ok_and(|key| !key.starts_with('/')) || ret.is_err())]
fn relative_path_to_object_key(path: &Path) -> Result<String> {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(name) => {
                let Some(name) = name.to_str() else {
                    bail!("R2 object path `{}` is not valid UTF-8", path.display())
                };
                components.push(name.to_owned());
            }
            _ => bail!(
                "R2 object path `{}` must be relative and contain only normal components",
                path.display()
            ),
        }
    }
    if components.is_empty() {
        bail!("R2 object path must not be empty")
    }
    Ok(components.join("/"))
}

#[requires(path.file_name().is_some())]
#[ensures(ret.as_ref().is_ok_and(|path| path.file_name().is_some_and(|name| name.to_string_lossy().ends_with(".br"))) || ret.is_err())]
fn brotli_sidecar_path(path: &Path) -> Result<PathBuf> {
    let Some(file_name) = path.file_name() else {
        bail!("path `{}` has no file name", path.display())
    };
    let mut sidecar_file_name = file_name.to_os_string();
    sidecar_file_name.push(".br");
    Ok(path.with_file_name(sidecar_file_name))
}

#[requires(!path.trim().is_empty())]
#[ensures(!ret.is_empty())]
fn r2_content_type(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
    {
        Some("json") => "application/json; charset=utf-8",
        Some("f32") => "application/octet-stream",
        Some("f16") => "application/octet-stream",
        _ => "application/octet-stream",
    }
}

#[requires(path.components().next().is_some())]
#[requires(!extension.is_empty())]
#[ensures(true)]
fn path_has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|actual| actual.to_str())
        .is_some_and(|actual| actual == extension)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_web_embedding_corpus(output: &Path) -> Result<()> {
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating `{}`", parent.display()))?;
    }
    let corpus_json = jbotci_embedding_inputs::embedding_input_corpus_json()
        .context("building web embedding corpus JSON")?;
    fs::write(output, corpus_json)
        .with_context(|| format!("writing web embedding corpus `{}`", output.display()))
}

#[requires(true)]
#[ensures(true)]
fn fixture_import(args: FixtureImportArgs) -> Result<()> {
    let input = absolute_path(&args.input)?;
    if args.run_v0 {
        run_v0_exporter(&args.v0_root, &input)?;
    }
    let summary = import_export_file(&input, &args.output).with_context(|| {
        format!(
            "importing `{}` into `{}`",
            input.display(),
            args.output.display()
        )
    })?;
    println!("imported {} fixture(s)", summary.written);
    Ok(())
}

/// Vendor a Lensisku dictionary export into `crates/jbotci-dictionary-data/data`.
///
/// The export comes from the authenticated `/api/export/dictionary` route
/// rather than the anonymous `/api/export/cached` one. The cached route cannot
/// serve what jbotci needs: the nightly job pre-warms only the
/// `positive_scores_only=true` variant, and any definition edit or vote drops
/// every cached row for the language pair, so English is essentially never
/// cached at all.
#[requires(true)]
#[ensures(true)]
fn vendor_dictionary(args: VendorDictionaryArgs) -> Result<()> {
    let output = absolute_path(&args.output)?;
    let paths = DictionarySnapshotPaths::for_language(&output, &args.language);

    if args.check {
        let report = check_vendored_dictionary(&paths)?;
        println!(
            "validated committed snapshot `{}`: {} definition(s), {} embedded entr(ies), sha256 {}",
            paths.dictionary.display(),
            report.definition_count,
            report.entry_count,
            report.sha256
        );
        return Ok(());
    }

    let base_url = args.base_url.trim_end_matches('/').to_owned();
    let languages_url = format!("{base_url}/api/language/languages");
    let languages_text = fetch_text(&languages_url)
        .with_context(|| format!("fetching Lensisku languages from `{languages_url}`"))?;
    let languages = serde_json::from_str::<Vec<LensiskuLanguage>>(&languages_text)
        .with_context(|| format!("parsing Lensisku languages from `{languages_url}`"))?;
    let language = lensisku_language(&languages, &args.language)?;
    // Resolved only to fail early on a typo; the export identifies it by tag.
    lensisku_language(&languages, &args.source_language)?;

    let download_url = format!(
        "{base_url}/api/export/dictionary/{}?format={}&source_lang={}&positive_scores_only={}",
        args.language, args.format, args.source_language, args.positive_scores_only
    );
    let token = lensisku_bearer_token(&base_url)?;
    let dictionary_text = fetch_text_with_bearer(&download_url, &token)
        .with_context(|| format!("fetching Lensisku dictionary from `{download_url}`"))?;
    let retrieved_at = rfc3339_now()?;
    let pretty_json = pretty_json(&dictionary_text)
        .with_context(|| format!("pretty-printing Lensisku dictionary from `{download_url}`"))?;
    let counts = dictionary_snapshot_counts(&pretty_json)
        .with_context(|| format!("validating Lensisku dictionary from `{download_url}`"))?;
    if counts.definition_count == 0 {
        bail!("Lensisku dictionary export from `{download_url}` contained no entries");
    }
    let sha256 = sha256_hex(pretty_json.as_bytes());

    if args.check_upstream {
        let committed = load_dictionary_metadata(&paths.metadata)?;
        if committed.sha256 == sha256 {
            println!(
                "committed snapshot `{}` matches the export now served by `{download_url}`",
                paths.dictionary.display()
            );
        } else {
            println!(
                "committed snapshot `{}` is out of date: it holds {} definition(s) \
                 ({} embedded entr(ies)) created at {}, while `{download_url}` now serves \
                 {} definition(s) ({} embedded entr(ies))",
                paths.dictionary.display(),
                committed.definition_count,
                committed.entry_count,
                committed.lensisku_created_at,
                counts.definition_count,
                counts.entry_count
            );
        }
        return Ok(());
    }

    let metadata = new!(DictionaryMetadata {
        language_tag: args.language.clone(),
        language_realname: language.real_name.clone(),
        source_language_tag: args.source_language.clone(),
        format: args.format.clone(),
        positive_scores_only: args.positive_scores_only,
        filename: paths.filename.clone(),
        metadata_url: languages_url,
        download_url: download_url,
        // The route generates the export on request, so the moment Lensisku
        // built it is the moment we asked for it.
        lensisku_created_at: retrieved_at,
        sha256: sha256,
        definition_count: counts.definition_count,
        entry_count: counts.entry_count,
    });
    let metadata_text =
        toml::to_string_pretty(&metadata).context("rendering dictionary metadata")?;

    fs::create_dir_all(&output).with_context(|| format!("creating `{}`", output.display()))?;
    fs::write(&paths.dictionary, pretty_json)
        .with_context(|| format!("writing `{}`", paths.dictionary.display()))?;
    fs::write(&paths.metadata, metadata_text)
        .with_context(|| format!("writing `{}`", paths.metadata.display()))?;
    println!(
        "vendored {} Lensisku definition(s) into `{}`; {} entr(ies) survive, dropping {} \
         non-word, {} undefined and {} duplicate definition(s)",
        counts.definition_count,
        paths.dictionary.display(),
        counts.entry_count,
        counts.non_word_count,
        counts.undefined_count,
        counts.definition_count
            - counts.non_word_count
            - counts.undefined_count
            - counts.entry_count
    );
    Ok(())
}

/// Where a vendored snapshot and its metadata live.
#[invariant(
    filename.ends_with(".json"),
    "the vendored snapshot is the export's JSON"
)]
#[derive(Debug, Clone)]
struct DictionarySnapshotPaths {
    filename: String,
    dictionary: PathBuf,
    metadata: PathBuf,
}

impl DictionarySnapshotPaths {
    #[requires(!language_tag.is_empty())]
    #[ensures(ret.dictionary.starts_with(output) && ret.metadata.starts_with(output))]
    fn for_language(output: &Path, language_tag: &str) -> Self {
        let filename = format!("dictionary-{language_tag}.json");
        let dictionary = output.join(&filename);
        let metadata = output.join(format!("dictionary-{language_tag}.metadata.toml"));
        new!(DictionarySnapshotPaths {
            filename: filename,
            dictionary: dictionary,
            metadata: metadata,
        })
    }
}

/// How many definitions a snapshot holds, and how many entries it embeds.
#[invariant(
    entry_count + non_word_count + undefined_count <= *definition_count,
    "the non-word, undefined-row and selection discards drop rows, never invent them"
)]
#[derive(Debug, Clone, Copy)]
struct DictionarySnapshotCounts {
    definition_count: usize,
    /// Rows that are not dictionary words at all, such as Lensisku `wiki`
    /// articles.
    non_word_count: usize,
    /// Rows discarded for having no definition text at all.
    undefined_count: usize,
    entry_count: usize,
}

/// Count the definitions and embedded entries of a snapshot's JSON text.
///
/// The reduction has to stay in step with `jbotci-dictionary-data`'s
/// `build.rs`, so both call the same two `ImportedDictionary` operations in the
/// same order.
#[requires(true)]
#[ensures(true)]
fn dictionary_snapshot_counts(dictionary_text: &str) -> Result<DictionarySnapshotCounts> {
    let mut imported = parse_lensisku_json(dictionary_text)?;
    let definition_count = imported.row_count();
    let non_word_count = imported.non_word_row_count;
    let undefined_count = imported.retain_defined_entries();
    imported.retain_best_definition_per_word();
    Ok(new!(DictionarySnapshotCounts {
        definition_count: definition_count,
        non_word_count: non_word_count,
        undefined_count: undefined_count,
        entry_count: imported.entries.len(),
    }))
}

/// What `--check` established about the committed snapshot.
#[invariant(sha256.len() == 64, "a SHA-256 digest is 64 hex characters")]
#[derive(Debug, Clone)]
struct VendoredDictionaryReport {
    definition_count: usize,
    entry_count: usize,
    sha256: String,
}

/// Verify the committed snapshot against its recorded metadata.
///
/// This reads only the working tree. Asking Lensisku whether a newer export
/// exists is a different question, and `--check-upstream` asks it (jbotci
/// issue #684).
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn check_vendored_dictionary(paths: &DictionarySnapshotPaths) -> Result<VendoredDictionaryReport> {
    let metadata = load_dictionary_metadata(&paths.metadata)?;
    if metadata.filename != paths.filename {
        bail!(
            "`{}` records filename `{}`, but the snapshot beside it is `{}`",
            paths.metadata.display(),
            metadata.filename,
            paths.filename
        );
    }
    let dictionary_text = fs::read_to_string(&paths.dictionary)
        .with_context(|| format!("reading `{}`", paths.dictionary.display()))?;
    let sha256 = sha256_hex(dictionary_text.as_bytes());
    if sha256 != metadata.sha256 {
        bail!(
            "`{}` hashes to {sha256}, but `{}` records {}",
            paths.dictionary.display(),
            paths.metadata.display(),
            metadata.sha256
        );
    }
    let counts = dictionary_snapshot_counts(&dictionary_text)
        .with_context(|| format!("parsing `{}`", paths.dictionary.display()))?;
    if counts.definition_count != metadata.definition_count {
        bail!(
            "`{}` holds {} definition(s), but `{}` records {}",
            paths.dictionary.display(),
            counts.definition_count,
            paths.metadata.display(),
            metadata.definition_count
        );
    }
    if counts.entry_count != metadata.entry_count {
        bail!(
            "`{}` embeds {} entr(ies), but `{}` records {}",
            paths.dictionary.display(),
            counts.entry_count,
            paths.metadata.display(),
            metadata.entry_count
        );
    }
    Ok(new!(VendoredDictionaryReport {
        definition_count: counts.definition_count,
        entry_count: counts.entry_count,
        sha256: sha256,
    }))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn load_dictionary_metadata(path: &Path) -> Result<DictionaryMetadata> {
    let text = fs::read_to_string(path).with_context(|| format!("reading `{}`", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing `{}`", path.display()))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|language| language.tag == tag) || ret.is_err())]
fn lensisku_language<'a>(
    languages: &'a [LensiskuLanguage],
    tag: &str,
) -> Result<&'a LensiskuLanguage> {
    languages
        .iter()
        .find(|language| language.tag == tag)
        .with_context(|| format!("finding Lensisku language `{tag}`"))
}

/// Obtain a bearer token for Lensisku's authenticated export route.
///
/// `LENSISKU_TOKEN` is used verbatim when set. Otherwise `LENSISKU_USERNAME`
/// and `LENSISKU_PASSWORD` are exchanged for one. Credentials are never
/// command-line arguments, so they stay out of process listings and shell
/// history.
#[requires(!base_url.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|token| !token.is_empty()) || ret.is_err())]
fn lensisku_bearer_token(base_url: &str) -> Result<String> {
    if let Some(token) = env::var_os(LENSISKU_TOKEN_ENV) {
        let token = token
            .into_string()
            .map_err(|_| anyhow!("`{LENSISKU_TOKEN_ENV}` is not valid UTF-8"))?;
        let token = token.trim().to_owned();
        if token.is_empty() {
            bail!("`{LENSISKU_TOKEN_ENV}` is empty");
        }
        return Ok(token);
    }

    let username = lensisku_credential(LENSISKU_USERNAME_ENV)?;
    let password = lensisku_credential(LENSISKU_PASSWORD_ENV)?;
    let login_url = format!("{base_url}/api/auth/login");
    // Serialized here rather than through `send_json`, which the workspace's
    // `ureq` does not enable.
    let login_body = serde_json::to_string(&serde_json::json!({
        "username_or_email": username,
        "password": password,
    }))
    .context("rendering the Lensisku login request")?;
    let response = ureq::post(&login_url)
        .header("Content-Type", "application/json")
        .send(login_body.as_bytes())
        .with_context(|| format!("POST `{login_url}`"))?
        .body_mut()
        .read_to_string()
        .with_context(|| format!("reading response body from `{login_url}`"))?;
    let token = serde_json::from_str::<LensiskuAuthResponse>(&response)
        .with_context(|| format!("parsing the login response from `{login_url}`"))?
        .access_token;
    if token.is_empty() {
        bail!("`{login_url}` returned an empty access token");
    }
    Ok(token)
}

#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|value| !value.is_empty()) || ret.is_err())]
fn lensisku_credential(name: &str) -> Result<String> {
    let value = env::var(name).with_context(|| {
        format!(
            "reading `{name}`; set `{LENSISKU_TOKEN_ENV}`, or \
             `{LENSISKU_USERNAME_ENV}` and `{LENSISKU_PASSWORD_ENV}`, to reach \
             Lensisku's authenticated export route"
        )
    })?;
    if value.trim().is_empty() {
        bail!("`{name}` is empty");
    }
    Ok(value)
}

/// Lensisku's `/api/auth/login` response.
#[derive(Debug, Deserialize)]
#[invariant(true)]
struct LensiskuAuthResponse {
    access_token: String,
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn vendor_wiki(args: VendorWikiArgs) -> Result<()> {
    let mut progress = WikiProgressReporter::new(true);
    let result = vendor_wiki_inner(args, &mut progress);
    match result {
        Ok(report) => {
            progress.finish();
            if report.checked {
                return Ok(());
            }
            println!(
                "vendored {} wiki page(s) into `{}` ({} fetched, {} kept, {} failed, {} removed, {}, {} media records)",
                report.pages,
                report.output.display(),
                report.fetched,
                report.kept,
                report.failed,
                report.removed,
                human_bytes(report.source_bytes as u64),
                report.media_files
            );
            Ok(())
        }
        Err(error) => {
            progress.fail();
            Err(error)
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn vendor_wiki_inner(
    args: VendorWikiArgs,
    progress: &mut WikiProgressReporter,
) -> Result<WikiVendorReport> {
    let config = wiki_vendor_config(args)?;
    let output = absolute_path(&config.output)?;
    let mut client = WikiHttpClient::new(&config);

    progress.update(&WikiProgressUpdate {
        phase: WikiProgressPhase::Siteinfo,
        current: 0,
        total: 0,
        detail: format!("GET {}", config.api_url),
    });
    let siteinfo = fetch_wiki_siteinfo(&mut client).context("fetching wiki siteinfo")?;
    let namespaces = wiki_namespaces_from_siteinfo(&siteinfo).context("parsing wiki namespaces")?;

    if config.check {
        progress.update(&WikiProgressUpdate {
            phase: WikiProgressPhase::Check,
            current: 0,
            total: 0,
            detail: format!("validating {}", output.display()),
        });
        let existing = validate_existing_wiki_snapshot(&output)?;
        println!(
            "validated wiki snapshot at `{}` with {} page(s); remote {} is reachable",
            output.display(),
            existing.pages.len(),
            config.api_url
        );
        return Ok(WikiVendorReport {
            checked: true,
            output,
            pages: existing.pages.len(),
            fetched: 0,
            kept: existing.pages.len(),
            failed: 0,
            removed: 0,
            media_files: 0,
            source_bytes: existing.pages.iter().map(|page| page.bytes).sum(),
        });
    }

    let started_at = rfc3339_now()?;
    let existing = load_existing_wiki_snapshot(&output)?;
    let plan = build_wiki_snapshot_plan(
        &mut client,
        &config,
        &namespaces,
        existing.as_ref(),
        &output,
        progress,
    )?;

    progress.update(&WikiProgressUpdate {
        phase: WikiProgressPhase::Writing,
        current: 0,
        total: 0,
        detail: "preparing temporary snapshot directory".to_owned(),
    });
    let stage = wiki_stage_dir(&output)?;
    let backup = wiki_backup_dir(&output)?;
    remove_path_if_exists(&stage)?;
    remove_path_if_exists(&backup)?;
    fs::create_dir_all(&stage).with_context(|| format!("creating `{}`", stage.display()))?;
    fs::create_dir_all(stage.join("pages"))
        .with_context(|| format!("creating `{}`", stage.join("pages").display()))?;
    fs::create_dir_all(stage.join("media"))
        .with_context(|| format!("creating `{}`", stage.join("media").display()))?;

    write_json_file(&stage.join("siteinfo.json"), &siteinfo)?;
    write_json_file(
        &stage.join("namespaces.json"),
        &serde_json::to_value(&namespaces).context("serializing wiki namespaces")?,
    )?;

    let mut page_entries = Vec::new();
    let mut source_bytes = 0usize;
    let page_total = plan.keep.len() + plan.fetch.len();
    for (index, entry) in plan.keep.iter().enumerate() {
        copy_wiki_page_entry(&output, &stage, entry)?;
        source_bytes += entry.bytes;
        page_entries.push(entry.clone());
        progress.update(&WikiProgressUpdate {
            phase: WikiProgressPhase::Pages,
            current: index + 1,
            total: page_total,
            detail: wiki_page_progress_detail(
                plan.keep.len(),
                0,
                0,
                plan.removed.len(),
                client.retry_count,
                &entry.title,
            ),
        });
    }

    let mut fetched = 0usize;
    let mut failed_pages = Vec::new();
    for (offset, metadata) in plan.fetch.iter().enumerate() {
        match fetch_wiki_page(&mut client, metadata).with_context(|| {
            format!(
                "fetching Parsoid HTML and source for page `{}` ({})",
                metadata.title, metadata.pageid
            )
        }) {
            Ok(fetched_page) => {
                let report = write_wiki_page(&stage, &fetched_page)?;
                source_bytes += report.source_bytes;
                page_entries.push(report.entry);
                fetched += 1;
            }
            Err(error) => {
                eprintln!(
                    "[wiki] skipped page {} `{}` because the wiki did not return a source/Parsoid pair: {error:#}",
                    metadata.pageid, metadata.title
                );
                failed_pages.push(wiki_page_fetch_error(metadata, &error));
            }
        }
        progress.update(&WikiProgressUpdate {
            phase: WikiProgressPhase::Pages,
            current: plan.keep.len() + offset + 1,
            total: page_total,
            detail: wiki_page_progress_detail(
                plan.keep.len(),
                fetched,
                failed_pages.len(),
                plan.removed.len(),
                client.retry_count,
                &metadata.title,
            ),
        });
    }
    page_entries.sort_by(compare_wiki_page_index_entries);
    write_json_file(
        &stage.join("pages").join("index.json"),
        &serde_json::to_value(&page_entries).context("serializing wiki page index")?,
    )?;
    write_json_file(
        &stage.join("pages").join("errors.json"),
        &serde_json::to_value(&failed_pages).context("serializing wiki page fetch errors")?,
    )?;

    progress.update(&WikiProgressUpdate {
        phase: WikiProgressPhase::Media,
        current: 0,
        total: 0,
        detail: "fetching upload metadata".to_owned(),
    });
    let media_manifest = fetch_wiki_media_manifest(&mut client, progress)?;
    write_json_file(&stage.join("media").join("manifest.json"), &media_manifest)?;

    let finished_at = rfc3339_now()?;
    let media_files = media_manifest
        .get("files")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    let snapshot = render_wiki_snapshot_metadata(&WikiSnapshotMetadataRenderArgs {
        config: &config,
        siteinfo: &siteinfo,
        started_at: &started_at,
        finished_at: &finished_at,
        plan: &plan,
        page_count: page_entries.len(),
        failed_pages: &failed_pages,
        source_bytes,
        media_manifest: &media_manifest,
    });
    write_json_file(&stage.join("snapshot.json"), &snapshot)?;
    fs::write(
        stage.join("README.md"),
        render_wiki_snapshot_readme(
            &config,
            page_entries.len(),
            failed_pages.len(),
            source_bytes,
            &media_manifest,
        ),
    )
    .with_context(|| format!("writing `{}`", stage.join("README.md").display()))?;

    progress.update(&WikiProgressUpdate {
        phase: WikiProgressPhase::Writing,
        current: 0,
        total: 0,
        detail: "computing digests".to_owned(),
    });
    let digest_rows = directory_digest_rows(&stage)?;
    fs::write(
        stage.join("DIGESTS.sha256"),
        render_directory_digests(&digest_rows),
    )
    .with_context(|| format!("writing `{}`", stage.join("DIGESTS.sha256").display()))?;
    replace_wiki_snapshot_directory(&output, &stage, &backup)?;

    Ok(WikiVendorReport {
        checked: false,
        output,
        pages: page_entries.len(),
        fetched,
        kept: plan.keep.len(),
        failed: failed_pages.len(),
        removed: plan.removed.len(),
        media_files,
        source_bytes,
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|config| !config.source_url.is_empty()) || ret.is_err())]
fn wiki_vendor_config(args: VendorWikiArgs) -> Result<WikiVendorConfig> {
    if args.batch_size == 0 || args.batch_size > 500 {
        bail!("--batch-size must be in the range 1..=500");
    }
    if args.delay_ms < 250 {
        bail!("--delay-ms must be at least 250");
    }
    if args.timeout_ms == 0 {
        bail!("--timeout-ms must be positive");
    }
    if args.retries == 0 {
        bail!("--retries must be positive");
    }
    let source_url = normalize_wiki_base_url(&args.source_url)?;
    let api_url = args
        .api_url
        .map(|url| normalize_wiki_base_url(&url))
        .transpose()?
        .unwrap_or_else(|| format!("{source_url}/api.php"));
    let rest_url = args
        .rest_url
        .map(|url| normalize_wiki_base_url(&url))
        .transpose()?
        .unwrap_or_else(|| format!("{source_url}/rest.php/v1"));
    Ok(WikiVendorConfig {
        source_url,
        api_url,
        rest_url,
        output: args.output,
        batch_size: args.batch_size,
        delay: Duration::from_millis(args.delay_ms),
        timeout: Duration::from_millis(args.timeout_ms),
        retries: args.retries,
        maxlag: args.maxlag,
        user_agent: args.user_agent,
        check: args.check,
        limit_pages: args.limit_pages,
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|url| !url.ends_with('/')) || ret.is_err())]
fn normalize_wiki_base_url(url: &str) -> Result<String> {
    let trimmed = url.trim().trim_end_matches('/').to_owned();
    if trimmed.is_empty() {
        bail!("wiki URL must not be empty");
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        bail!("wiki URL `{trimmed}` must start with http:// or https://");
    }
    Ok(trimmed)
}

impl WikiProgressReporter {
    #[requires(true)]
    #[ensures(enabled -> ret.job.is_some() || clx::progress::is_disabled())]
    fn new(enabled: bool) -> Self {
        if !enabled || clx::progress::is_disabled() {
            return Self {
                job: None,
                determinate: false,
                last_log: Instant::now(),
            };
        }
        let job = ProgressJobBuilder::new()
            .body("{{ spinner() }} {{ message }} {{ detail | flex }}")
            .prop("message", "Wiki snapshot")
            .prop("detail", "")
            .start();
        Self {
            job: Some(job),
            determinate: false,
            last_log: Instant::now(),
        }
    }

    #[requires(update.total == 0 || update.current <= update.total)]
    #[ensures(true)]
    fn update(&mut self, update: &WikiProgressUpdate) {
        if let Some(job) = &self.job {
            if update.total > 0 {
                if !self.determinate {
                    job.set_body("{{ spinner() }} {{ message }} {{ detail | flex }} {{ progress_bar(width=20) }}");
                    self.determinate = true;
                }
                job.progress_total(update.total);
                job.progress_current(update.current);
            } else if self.determinate {
                job.set_body("{{ spinner() }} {{ message }} {{ detail | flex }}");
                self.determinate = false;
            }
            job.message(wiki_progress_phase_label(update.phase));
            job.prop("detail", &update.detail);
            return;
        }

        let now = Instant::now();
        if update.total == 0
            || update.current == update.total
            || now.duration_since(self.last_log) >= Duration::from_secs(30)
        {
            eprintln!(
                "[wiki] {}: {}",
                wiki_progress_phase_label(update.phase),
                update.detail
            );
            self.last_log = now;
        }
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
fn wiki_progress_phase_label(phase: WikiProgressPhase) -> &'static str {
    match phase {
        WikiProgressPhase::Siteinfo => "Wiki siteinfo",
        WikiProgressPhase::Check => "Wiki check",
        WikiProgressPhase::Planning => "Wiki planning",
        WikiProgressPhase::RecentChanges => "Wiki recentchanges",
        WikiProgressPhase::Metadata => "Wiki metadata",
        WikiProgressPhase::Pages => "Wiki pages",
        WikiProgressPhase::Media => "Wiki media",
        WikiProgressPhase::Writing => "Wiki writing",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn wiki_page_progress_detail(
    kept: usize,
    fetched: usize,
    failed: usize,
    removed: usize,
    retries: usize,
    current_title: &str,
) -> String {
    let title = truncate_progress_text(current_title, 80);
    format!(
        "kept {kept}, fetched {fetched}, failed {failed}, removed {removed}, retries {retries}, {title}"
    )
}

#[requires(max_chars > 0)]
#[ensures(ret.chars().count() <= max_chars)]
fn truncate_progress_text(text: &str, max_chars: usize) -> String {
    let mut result = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index + 1 >= max_chars {
            result.push('~');
            return result;
        }
        result.push(ch);
    }
    result
}

impl WikiHttpClient {
    #[requires(!config.api_url.trim().is_empty())]
    #[requires(!config.rest_url.trim().is_empty())]
    #[ensures(ret.retries == config.retries)]
    fn new(config: &WikiVendorConfig) -> Self {
        let agent_config = ureq::Agent::config_builder()
            .timeout_global(Some(config.timeout))
            .http_status_as_error(false)
            .user_agent(config.user_agent.clone())
            .build();
        Self {
            agent: ureq::Agent::new_with_config(agent_config),
            api_url: config.api_url.clone(),
            rest_url: config.rest_url.clone(),
            delay: config.delay,
            retries: config.retries,
            maxlag: config.maxlag,
            next_request_at: None,
            retry_count: 0,
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|value| value.is_object()) || ret.is_err())]
    fn api_json(&mut self, params: &[(&str, String)]) -> Result<serde_json::Value> {
        let mut full_params = Vec::with_capacity(params.len() + 4);
        full_params.push(("format", "json".to_owned()));
        full_params.push(("formatversion", "2".to_owned()));
        full_params.push(("utf8", "1".to_owned()));
        if self.maxlag > 0 {
            full_params.push(("maxlag", self.maxlag.to_string()));
        }
        full_params.extend(params.iter().map(|(key, value)| (*key, value.clone())));

        for attempt in 1..=self.retries {
            let response = self.get_with_query(&self.api_url.clone(), &full_params);
            let response = match response {
                Ok(response) => response,
                Err(error) if attempt < self.retries => {
                    self.backoff(attempt, None);
                    self.retry_count += 1;
                    eprintln!("[wiki] API request failed: {error}; retrying");
                    continue;
                }
                Err(error) => return Err(error),
            };
            if !is_success_status(response.status) {
                if attempt < self.retries && is_transient_status(response.status) {
                    self.backoff(attempt, response.retry_after.as_deref());
                    self.retry_count += 1;
                    continue;
                }
                bail!(
                    "HTTP {} from MediaWiki API: {}",
                    response.status,
                    truncate_progress_text(&response.body, 500)
                );
            }
            let value = serde_json::from_str::<serde_json::Value>(&response.body)
                .context("parsing MediaWiki API JSON response")?;
            if let Some(error) = value.get("error") {
                let code = error
                    .get("code")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("unknown");
                let info = error
                    .get("info")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("MediaWiki API error");
                if attempt < self.retries && is_transient_mediawiki_error(code) {
                    let retry_after = error
                        .get("lag")
                        .and_then(serde_json::Value::as_f64)
                        .map(|lag| lag.max(1.0));
                    self.backoff_seconds(attempt, retry_after);
                    self.retry_count += 1;
                    continue;
                }
                bail!("MediaWiki API error {code}: {info}");
            }
            return Ok(value);
        }
        bail!("MediaWiki API retry loop exhausted")
    }

    #[requires(!path.trim().is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
    fn rest_text(&mut self, path: &str) -> Result<String> {
        let url = format!("{}/{}", self.rest_url, path.trim_start_matches('/'));
        for attempt in 1..=self.retries {
            let response = self.get_with_query(&url, &[]);
            let response = match response {
                Ok(response) => response,
                Err(error) if attempt < self.retries => {
                    self.backoff(attempt, None);
                    self.retry_count += 1;
                    eprintln!("[wiki] REST request failed: {error}; retrying");
                    continue;
                }
                Err(error) => return Err(error),
            };
            if is_success_status(response.status) {
                return Ok(response.body);
            }
            if attempt < self.retries && is_transient_rest_status(response.status) {
                self.backoff(attempt, response.retry_after.as_deref());
                self.retry_count += 1;
                continue;
            }
            bail!(
                "HTTP {} from MediaWiki REST endpoint `{url}`: {}",
                response.status,
                truncate_progress_text(&response.body, 500)
            );
        }
        bail!("MediaWiki REST retry loop exhausted")
    }

    #[requires(!url.trim().is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|response| response.status > 0) || ret.is_err())]
    fn get_with_query(&mut self, url: &str, params: &[(&str, String)]) -> Result<WikiHttpResponse> {
        self.wait_for_rate_limit();
        let mut request = self.agent.get(url);
        for (key, value) in params {
            request = request.query(*key, value);
        }
        let mut response = request.call().with_context(|| format!("GET `{url}`"))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned);
        let body = response
            .body_mut()
            .with_config()
            .limit(WIKI_HTTP_BODY_LIMIT_BYTES)
            .read_to_string()
            .with_context(|| format!("reading response body from `{url}`"))?;
        Ok(WikiHttpResponse {
            status,
            retry_after,
            body,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn wait_for_rate_limit(&mut self) {
        if let Some(next_request_at) = self.next_request_at {
            let now = Instant::now();
            if next_request_at > now {
                thread::sleep(next_request_at.duration_since(now));
            }
        }
        self.next_request_at = Some(Instant::now() + self.delay);
    }

    #[requires(attempt > 0)]
    #[ensures(true)]
    fn backoff(&self, attempt: usize, retry_after: Option<&str>) {
        let retry_after = retry_after
            .and_then(retry_after_header_duration)
            .unwrap_or(Duration::ZERO);
        thread::sleep(retry_after.max(exponential_backoff_duration(attempt)));
    }

    #[requires(attempt > 0)]
    #[ensures(true)]
    fn backoff_seconds(&self, attempt: usize, retry_after_seconds: Option<f64>) {
        let retry_after = retry_after_seconds
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(Duration::from_secs_f64)
            .unwrap_or(Duration::ZERO);
        thread::sleep(retry_after.max(exponential_backoff_duration(attempt)));
    }
}

#[requires(status > 0)]
#[ensures(true)]
fn is_success_status(status: u16) -> bool {
    (200..300).contains(&status)
}

#[requires(status > 0)]
#[ensures(true)]
fn is_transient_status(status: u16) -> bool {
    matches!(
        status,
        408 | 425 | 429 | 500 | 502 | 503 | 504 | 520 | 521 | 522 | 523 | 524
    )
}

#[requires(status > 0)]
#[ensures(true)]
fn is_transient_rest_status(status: u16) -> bool {
    matches!(
        status,
        408 | 425 | 429 | 502 | 503 | 504 | 520 | 521 | 522 | 523 | 524
    )
}

#[requires(true)]
#[ensures(true)]
fn is_transient_mediawiki_error(code: &str) -> bool {
    matches!(
        code,
        "maxlag" | "readonly" | "internal_api_error_DBQueryError" | "ratelimited"
    )
}

#[requires(attempt > 0)]
#[ensures(ret >= Duration::from_secs(1))]
fn exponential_backoff_duration(attempt: usize) -> Duration {
    let seconds = attempt.saturating_mul(attempt).min(120) as u64;
    Duration::from_secs(seconds.max(1))
}

#[requires(true)]
#[ensures(ret.is_none_or(|duration| duration >= Duration::ZERO))]
fn retry_after_header_duration(value: &str) -> Option<Duration> {
    value.trim().parse::<u64>().ok().map(Duration::from_secs)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|value| value.get("query").is_some()) || ret.is_err())]
fn fetch_wiki_siteinfo(client: &mut WikiHttpClient) -> Result<serde_json::Value> {
    client.api_json(&[
        ("action", "query".to_owned()),
        ("meta", "siteinfo".to_owned()),
        (
            "siprop",
            "general|namespaces|namespacealiases|statistics|extensions|libraries|extensiontags|functionhooks|variables|magicwords"
                .to_owned(),
        ),
    ])
}

#[requires(siteinfo.get("query").is_some())]
#[ensures(ret.as_ref().is_ok_and(|namespaces| namespaces.windows(2).all(|pair| pair[0].id <= pair[1].id)) || ret.is_err())]
fn wiki_namespaces_from_siteinfo(siteinfo: &serde_json::Value) -> Result<Vec<WikiNamespace>> {
    let namespaces = siteinfo
        .get("query")
        .and_then(|query| query.get("namespaces"))
        .and_then(serde_json::Value::as_object)
        .context("siteinfo query.namespaces must be an object")?;
    let mut result = namespaces
        .values()
        .map(wiki_namespace_from_value)
        .collect::<Result<Vec<_>>>()?;
    result.sort_by_key(|namespace| namespace.id);
    Ok(result)
}

#[requires(value.is_object())]
#[ensures(ret.as_ref().is_ok_and(|namespace| namespace.id >= -2) || ret.is_err())]
fn wiki_namespace_from_value(value: &serde_json::Value) -> Result<WikiNamespace> {
    let id = wiki_json_i64(value, "id")?;
    Ok(WikiNamespace {
        id,
        name: wiki_json_optional_string(value, "name").unwrap_or_default(),
        canonical: wiki_json_optional_string(value, "canonical"),
        content: value
            .get("content")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        case: wiki_json_optional_string(value, "case"),
        subpages: value
            .get("subpages")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    })
}

#[requires(config.batch_size > 0)]
#[ensures(ret.as_ref().is_ok_and(|pages| pages.windows(2).all(|pair| compare_wiki_remote_metadata(&pair[0], &pair[1]) != std::cmp::Ordering::Greater)) || ret.is_err())]
fn fetch_all_wiki_page_metadata(
    client: &mut WikiHttpClient,
    config: &WikiVendorConfig,
    namespaces: &[WikiNamespace],
    progress: &mut WikiProgressReporter,
) -> Result<Vec<WikiPageRemoteMetadata>> {
    let mut pages = Vec::new();
    let content_namespaces = namespaces
        .iter()
        .filter(|namespace| namespace.id >= 0)
        .collect::<Vec<_>>();
    for namespace in content_namespaces {
        fetch_namespace_wiki_page_metadata(client, config, namespace, &mut pages, progress)?;
        if config
            .limit_pages
            .is_some_and(|limit_pages| pages.len() >= limit_pages)
        {
            pages.truncate(config.limit_pages.unwrap_or(pages.len()));
            break;
        }
    }
    pages.sort_by(compare_wiki_remote_metadata);
    Ok(pages)
}

#[requires(config.batch_size > 0)]
#[requires(namespace.id >= 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn fetch_namespace_wiki_page_metadata(
    client: &mut WikiHttpClient,
    config: &WikiVendorConfig,
    namespace: &WikiNamespace,
    pages: &mut Vec<WikiPageRemoteMetadata>,
    progress: &mut WikiProgressReporter,
) -> Result<()> {
    let start_count = pages.len();
    let mut api_continue = BTreeMap::<String, String>::new();
    loop {
        let mut params = vec![
            ("action", "query".to_owned()),
            ("generator", "allpages".to_owned()),
            ("gapnamespace", namespace.id.to_string()),
            ("gaplimit", config.batch_size.to_string()),
            ("gapfilterredir", "all".to_owned()),
            ("prop", "revisions|info".to_owned()),
            (
                "rvprop",
                "ids|timestamp|user|userid|comment|size|sha1|contentmodel".to_owned(),
            ),
            ("rvslots", "main".to_owned()),
            ("inprop", "protection".to_owned()),
        ];
        params.extend(
            api_continue
                .iter()
                .map(|(key, value)| (key.as_str(), value.clone())),
        );
        let payload = client.api_json(&params).with_context(|| {
            format!(
                "fetching metadata for namespace {} `{}`",
                namespace.id, namespace.name
            )
        })?;
        pages.extend(parse_wiki_api_pages(&payload)?);
        progress.update(&WikiProgressUpdate {
            phase: WikiProgressPhase::Metadata,
            current: pages.len(),
            total: 0,
            detail: format!(
                "namespace {} `{}`: {} page metadata records",
                namespace.id,
                namespace.name,
                pages.len() - start_count
            ),
        });
        if config
            .limit_pages
            .is_some_and(|limit_pages| pages.len() >= limit_pages)
        {
            break;
        }
        api_continue = wiki_continue_map(&payload)?;
        if api_continue.is_empty() {
            break;
        }
    }
    Ok(())
}

#[requires(!pageids.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|pages| pages.len() <= pageids.len()) || ret.is_err())]
fn fetch_wiki_page_metadata_by_pageids(
    client: &mut WikiHttpClient,
    pageids: &BTreeSet<u64>,
) -> Result<Vec<WikiPageRemoteMetadata>> {
    let pageids = pageids.iter().copied().collect::<Vec<_>>();
    let mut pages = Vec::new();
    for chunk in pageids.chunks(50) {
        let pageids_text = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("|");
        let payload = client.api_json(&[
            ("action", "query".to_owned()),
            ("pageids", pageids_text),
            ("prop", "revisions|info".to_owned()),
            (
                "rvprop",
                "ids|timestamp|user|userid|comment|size|sha1|contentmodel".to_owned(),
            ),
            ("rvslots", "main".to_owned()),
            ("inprop", "protection".to_owned()),
        ])?;
        pages.extend(parse_wiki_api_pages(&payload)?);
    }
    pages.sort_by(compare_wiki_remote_metadata);
    Ok(pages)
}

#[requires(value.is_object())]
#[ensures(ret.as_ref().is_ok_and(|pages| pages.iter().all(|page| page.pageid > 0)) || ret.is_err())]
fn parse_wiki_api_pages(value: &serde_json::Value) -> Result<Vec<WikiPageRemoteMetadata>> {
    let Some(query) = value.get("query") else {
        return Ok(Vec::new());
    };
    let Some(pages) = query.get("pages") else {
        return Ok(Vec::new());
    };
    let pages = pages
        .as_array()
        .context("MediaWiki query.pages must be an array")?;
    pages
        .iter()
        .filter(|page| page.get("missing").is_none())
        .map(wiki_page_remote_metadata_from_value)
        .collect()
}

#[requires(value.is_object())]
#[ensures(ret.as_ref().is_ok_and(|page| page.pageid > 0) || ret.is_err())]
fn wiki_page_remote_metadata_from_value(
    value: &serde_json::Value,
) -> Result<WikiPageRemoteMetadata> {
    let revision = value
        .get("revisions")
        .and_then(serde_json::Value::as_array)
        .and_then(|revisions| revisions.first())
        .map(wiki_revision_metadata_from_value)
        .transpose()?;
    Ok(WikiPageRemoteMetadata {
        pageid: wiki_json_u64(value, "pageid")?,
        ns: wiki_json_i64(value, "ns")?,
        title: wiki_json_string(value, "title")?.to_owned(),
        touched: wiki_json_optional_string(value, "touched"),
        lastrevid: wiki_json_optional_u64(value, "lastrevid"),
        length: wiki_json_optional_u64(value, "length"),
        redirect: value.get("redirect").is_some(),
        protection: value
            .get("protection")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::Array(Vec::new())),
        revision,
    })
}

#[requires(metadata.pageid > 0)]
#[ensures(ret.pageid == metadata.pageid)]
fn wiki_page_fetch_error(
    metadata: &WikiPageRemoteMetadata,
    error: &anyhow::Error,
) -> WikiPageFetchError {
    WikiPageFetchError {
        pageid: metadata.pageid,
        ns: metadata.ns,
        title: metadata.title.clone(),
        lastrevid: metadata.lastrevid,
        error: truncate_progress_text(&format!("{error:#}"), 2000),
    }
}

#[requires(value.is_object())]
#[ensures(ret.as_ref().is_ok_and(|revision| revision.revid > 0) || ret.is_err())]
fn wiki_revision_metadata_from_value(value: &serde_json::Value) -> Result<WikiRevisionMetadata> {
    let slot = value
        .get("slots")
        .and_then(|slots| slots.get("main"))
        .unwrap_or(value);
    Ok(WikiRevisionMetadata {
        revid: wiki_json_u64(value, "revid")?,
        parentid: wiki_json_optional_u64(value, "parentid"),
        timestamp: wiki_json_string(value, "timestamp")?.to_owned(),
        user: wiki_json_optional_string(value, "user"),
        userid: wiki_json_optional_u64(value, "userid"),
        comment: wiki_json_optional_string(value, "comment").unwrap_or_default(),
        size: wiki_json_optional_u64(value, "size"),
        sha1: wiki_json_optional_string(value, "sha1"),
        contentmodel: wiki_json_optional_string(slot, "contentmodel")
            .or_else(|| wiki_json_optional_string(value, "contentmodel"))
            .unwrap_or_else(|| "unknown".to_owned()),
        contentformat: wiki_json_optional_string(slot, "contentformat"),
    })
}

#[requires(!metadata.title.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|page| page.revision.revid > 0) || ret.is_err())]
fn fetch_wiki_page(
    client: &mut WikiHttpClient,
    metadata: &WikiPageRemoteMetadata,
) -> Result<WikiFetchedPage> {
    let parsoid = fetch_wiki_parsoid_html(client, &metadata.title)?;
    let source = fetch_wiki_source_revision(client, parsoid.revid)?;
    if !wiki_parsoid_source_pair_is_valid(&parsoid, &source) {
        bail!(
            "source revision {} is not a valid pair for Parsoid revision {} on `{}`",
            source.revision.revid,
            parsoid.revid,
            metadata.title
        );
    }
    let source_sha256 = sha256_hex(source.source.as_bytes());
    let parsoid_html_sha256 = sha256_hex(parsoid.html.as_bytes());
    Ok(WikiFetchedPage {
        pageid: source.pageid,
        ns: source.ns,
        title: source.title,
        redirect: source.redirect,
        touched: source.touched,
        lastrevid: source.lastrevid,
        length: source.length,
        protection: source.protection,
        revision: source.revision,
        source: source.source,
        parsoid_html: parsoid.html,
        source_sha256,
        parsoid_html_sha256,
    })
}

#[requires(!title.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|parsoid| parsoid.revid > 0 && !parsoid.html.is_empty()) || ret.is_err())]
fn fetch_wiki_parsoid_html(client: &mut WikiHttpClient, title: &str) -> Result<WikiParsoidHtml> {
    let path = format!("page/{}/with_html", wiki_rest_title_segment(title));
    let text = client.rest_text(&path)?;
    let value = serde_json::from_str::<serde_json::Value>(&text)
        .with_context(|| format!("parsing Parsoid with_html response for `{title}`"))?;
    let revid = value
        .get("latest")
        .and_then(|latest| latest.get("id"))
        .and_then(serde_json::Value::as_u64)
        .or_else(|| value.get("id").and_then(serde_json::Value::as_u64))
        .with_context(|| format!("Parsoid with_html response for `{title}` has no latest.id"))?;
    let html = wiki_json_string(&value, "html")?.to_owned();
    Ok(WikiParsoidHtml { revid, html })
}

#[requires(revid > 0)]
#[ensures(ret.as_ref().is_ok_and(|source| source.revision.revid == revid) || ret.is_err())]
fn fetch_wiki_source_revision(
    client: &mut WikiHttpClient,
    revid: u64,
) -> Result<WikiFetchedSourceRevision> {
    let payload = client.api_json(&[
        ("action", "query".to_owned()),
        ("revids", revid.to_string()),
        ("prop", "revisions|info".to_owned()),
        (
            "rvprop",
            "ids|timestamp|user|userid|comment|size|sha1|content|contentmodel".to_owned(),
        ),
        ("rvslots", "main".to_owned()),
        ("inprop", "protection".to_owned()),
    ])?;
    let page = payload
        .get("query")
        .and_then(|query| query.get("pages"))
        .and_then(serde_json::Value::as_array)
        .and_then(|pages| pages.first())
        .context("source revision query returned no page")?;
    let mut metadata = wiki_page_remote_metadata_from_value(page)?;
    let revision_value = page
        .get("revisions")
        .and_then(serde_json::Value::as_array)
        .and_then(|revisions| revisions.first())
        .context("source revision query returned no revision")?;
    let source = wiki_revision_source_text(revision_value)?;
    let revision = metadata
        .revision
        .take()
        .context("source revision query returned no revision metadata")?;
    if revision.revid != revid {
        bail!(
            "source revision query requested {revid} but returned {}",
            revision.revid
        );
    }
    Ok(WikiFetchedSourceRevision {
        pageid: metadata.pageid,
        ns: metadata.ns,
        title: metadata.title,
        touched: metadata.touched,
        lastrevid: metadata.lastrevid,
        length: metadata.length,
        redirect: metadata.redirect,
        protection: metadata.protection,
        revision,
        source,
    })
}

#[requires(value.is_object())]
#[ensures(ret.as_ref().is_ok() || ret.is_err())]
fn wiki_revision_source_text(value: &serde_json::Value) -> Result<String> {
    let slot = value
        .get("slots")
        .and_then(|slots| slots.get("main"))
        .unwrap_or(value);
    slot.get("content")
        .or_else(|| slot.get("*"))
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .context("revision source content is missing")
}

#[requires(true)]
#[ensures(true)]
fn has_parsoid_html_metadata(html: &str) -> bool {
    html.contains("mw:htmlVersion") || html.contains("mw:html:version")
}

#[requires(parsoid.revid > 0)]
#[requires(source.revision.revid > 0)]
#[ensures(true)]
fn wiki_parsoid_source_pair_is_valid(
    parsoid: &WikiParsoidHtml,
    source: &WikiFetchedSourceRevision,
) -> bool {
    source.revision.revid == parsoid.revid && has_parsoid_html_metadata(&parsoid.html)
}

#[requires(!title.is_empty())]
#[ensures(!ret.is_empty())]
fn wiki_rest_title_segment(title: &str) -> String {
    percent_encode_path_segment(&title.replace(' ', "_"))
}

#[requires(true)]
#[ensures(!ret.contains('/'))]
fn percent_encode_path_segment(value: &str) -> String {
    let mut output = String::new();
    for byte in value.as_bytes() {
        if path_segment_byte_is_unreserved(*byte) {
            output.push(char::from(*byte));
        } else {
            output.push('%');
            output.push(hex_digit(byte >> 4));
            output.push(hex_digit(byte & 0x0f));
        }
    }
    output
}

#[requires(true)]
#[ensures(true)]
fn path_segment_byte_is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

#[requires(value < 16)]
#[ensures(ret.is_ascii_hexdigit())]
fn hex_digit(value: u8) -> char {
    match value {
        0..=9 => char::from(b'0' + value),
        10..=15 => char::from(b'A' + (value - 10)),
        _ => unreachable!("hex digit contract requires value < 16"),
    }
}

#[requires(value.is_object())]
#[requires(!field.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
fn wiki_json_string<'a>(value: &'a serde_json::Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .with_context(|| format!("MediaWiki JSON field `{field}` must be a non-empty string"))
}

#[requires(value.is_object())]
#[requires(!field.is_empty())]
#[ensures(true)]
fn wiki_json_optional_string(value: &serde_json::Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
}

#[requires(value.is_object())]
#[requires(!field.is_empty())]
#[ensures(ret.as_ref().is_ok() || ret.is_err())]
fn wiki_json_u64(value: &serde_json::Value, field: &str) -> Result<u64> {
    value
        .get(field)
        .and_then(serde_json::Value::as_u64)
        .with_context(|| format!("MediaWiki JSON field `{field}` must be an unsigned integer"))
}

#[requires(value.is_object())]
#[requires(!field.is_empty())]
#[ensures(true)]
fn wiki_json_optional_u64(value: &serde_json::Value, field: &str) -> Option<u64> {
    value.get(field).and_then(serde_json::Value::as_u64)
}

#[requires(value.is_object())]
#[requires(!field.is_empty())]
#[ensures(ret.as_ref().is_ok() || ret.is_err())]
fn wiki_json_i64(value: &serde_json::Value, field: &str) -> Result<i64> {
    value
        .get(field)
        .and_then(serde_json::Value::as_i64)
        .with_context(|| format!("MediaWiki JSON field `{field}` must be an integer"))
}

#[requires(value.is_object())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn wiki_continue_map(value: &serde_json::Value) -> Result<BTreeMap<String, String>> {
    let Some(continue_value) = value.get("continue") else {
        return Ok(BTreeMap::new());
    };
    let object = continue_value
        .as_object()
        .context("MediaWiki continue value must be an object")?;
    let mut result = BTreeMap::new();
    for (key, value) in object {
        if let Some(value) = value.as_str() {
            result.insert(key.clone(), value.to_owned());
        } else if let Some(value) = value.as_i64() {
            result.insert(key.clone(), value.to_string());
        }
    }
    Ok(result)
}

#[requires(true)]
#[ensures(true)]
fn compare_wiki_remote_metadata(
    left: &WikiPageRemoteMetadata,
    right: &WikiPageRemoteMetadata,
) -> std::cmp::Ordering {
    left.ns
        .cmp(&right.ns)
        .then_with(|| left.title.cmp(&right.title))
        .then_with(|| left.pageid.cmp(&right.pageid))
}

#[requires(true)]
#[ensures(true)]
fn compare_wiki_page_index_entries(
    left: &WikiPageIndexEntry,
    right: &WikiPageIndexEntry,
) -> std::cmp::Ordering {
    left.ns
        .cmp(&right.ns)
        .then_with(|| left.title.cmp(&right.title))
        .then_with(|| left.pageid.cmp(&right.pageid))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|manifest| manifest.get("files").and_then(serde_json::Value::as_array).is_some()) || ret.is_err())]
fn fetch_wiki_media_manifest(
    client: &mut WikiHttpClient,
    progress: &mut WikiProgressReporter,
) -> Result<serde_json::Value> {
    let mut files = Vec::new();
    let mut api_continue = BTreeMap::<String, String>::new();
    loop {
        let mut params = vec![
            ("action", "query".to_owned()),
            ("list", "allimages".to_owned()),
            ("ailimit", "500".to_owned()),
            (
                "aiprop",
                "timestamp|user|userid|url|size|sha1|mime|mediatype|metadata|commonmetadata|extmetadata"
                    .to_owned(),
            ),
        ];
        params.extend(
            api_continue
                .iter()
                .map(|(key, value)| (key.as_str(), value.clone())),
        );
        let payload = client
            .api_json(&params)
            .context("fetching upload metadata")?;
        let batch = payload
            .get("query")
            .and_then(|query| query.get("allimages"))
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        files.extend(batch);
        progress.update(&WikiProgressUpdate {
            phase: WikiProgressPhase::Media,
            current: files.len(),
            total: 0,
            detail: format!("{} upload metadata records", files.len()),
        });
        api_continue = wiki_continue_map(&payload)?;
        if api_continue.is_empty() {
            break;
        }
    }
    files.sort_by(compare_wiki_media_files);
    let summary = summarize_wiki_media_files(&files);
    Ok(serde_json::json!({
        "fetchedAt": rfc3339_now()?,
        "note": "Upload binaries are not vendored here; this manifest preserves MediaWiki file metadata and canonical URLs.",
        "summary": summary,
        "files": files,
    }))
}

#[requires(true)]
#[ensures(true)]
fn compare_wiki_media_files(
    left: &serde_json::Value,
    right: &serde_json::Value,
) -> std::cmp::Ordering {
    let left_name = left
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let right_name = right
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    left_name.cmp(right_name)
}

#[requires(true)]
#[ensures(ret.is_object())]
fn summarize_wiki_media_files(files: &[serde_json::Value]) -> serde_json::Value {
    let total_bytes = files.iter().map(wiki_media_file_size).sum::<u64>();
    let image_files = files
        .iter()
        .filter(|file| {
            file.get("mime")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|mime| mime.starts_with("image/"))
        })
        .collect::<Vec<_>>();
    let image_bytes = image_files
        .iter()
        .map(|file| wiki_media_file_size(file))
        .sum::<u64>();
    serde_json::json!({
        "count": files.len(),
        "totalBytes": total_bytes,
        "imageCount": image_files.len(),
        "imageBytes": image_bytes,
        "byMime": summarize_wiki_media_by(files, "mime"),
        "byMediaType": summarize_wiki_media_by(files, "mediatype"),
    })
}

#[requires(true)]
#[ensures(true)]
fn wiki_media_file_size(file: &serde_json::Value) -> u64 {
    file.get("size")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

#[requires(!field.is_empty())]
#[ensures(ret.is_array())]
fn summarize_wiki_media_by(files: &[serde_json::Value], field: &str) -> serde_json::Value {
    let mut rows = BTreeMap::<String, (usize, u64)>::new();
    for file in files {
        let key = file
            .get(field)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        let entry = rows.entry(key).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += wiki_media_file_size(file);
    }
    let mut rows = rows
        .into_iter()
        .map(|(key, (count, bytes))| {
            serde_json::json!({
                "key": key,
                "count": count,
                "bytes": bytes,
            })
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        let left_bytes = left
            .get("bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let right_bytes = right
            .get("bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        right_bytes.cmp(&left_bytes).then_with(|| {
            left.get("key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .cmp(
                    right
                        .get("key")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(""),
                )
        })
    });
    serde_json::Value::Array(rows)
}

#[requires(config.batch_size > 0)]
#[ensures(ret.as_ref().is_ok_and(|plan| plan.keep.iter().all(|page| page.pageid > 0) && plan.fetch.iter().all(|page| page.pageid > 0)) || ret.is_err())]
fn build_wiki_snapshot_plan(
    client: &mut WikiHttpClient,
    config: &WikiVendorConfig,
    namespaces: &[WikiNamespace],
    existing: Option<&WikiExistingSnapshot>,
    output: &Path,
    progress: &mut WikiProgressReporter,
) -> Result<WikiSnapshotPlan> {
    progress.update(&WikiProgressUpdate {
        phase: WikiProgressPhase::Planning,
        current: 0,
        total: 0,
        detail: "choosing update strategy".to_owned(),
    });

    if let Some(existing) = existing
        && config.limit_pages.is_none()
        && existing_wiki_snapshot_supports_parsoid(output, existing)
        && let Some(oldest_recentchange) = fetch_oldest_recentchange_timestamp(client)?
        && recentchanges_covers_snapshot(&existing.fetched_at, &oldest_recentchange)
    {
        progress.update(&WikiProgressUpdate {
            phase: WikiProgressPhase::RecentChanges,
            current: 0,
            total: 0,
            detail: format!("fetching changes since {}", existing.fetched_at),
        });
        let recentchanges = fetch_wiki_recentchanges_since(client, &existing.fetched_at)?;
        if !recentchanges.needs_full_reconcile {
            let changed_metadata = if recentchanges.changed_pageids.is_empty() {
                Vec::new()
            } else {
                fetch_wiki_page_metadata_by_pageids(client, &recentchanges.changed_pageids)?
            };
            if changed_metadata.len() == recentchanges.changed_pageids.len() {
                return Ok(build_recentchanges_wiki_snapshot_plan(
                    existing,
                    &changed_metadata,
                    recentchanges.change_count,
                ));
            }
        }
    }

    progress.update(&WikiProgressUpdate {
        phase: WikiProgressPhase::Metadata,
        current: 0,
        total: 0,
        detail: "running full page metadata reconciliation".to_owned(),
    });
    let remote_pages = fetch_all_wiki_page_metadata(client, config, namespaces, progress)?;
    Ok(build_full_wiki_snapshot_plan(
        existing,
        output,
        &remote_pages,
        config.limit_pages.is_some(),
    ))
}

#[requires(true)]
#[ensures(true)]
fn existing_wiki_snapshot_supports_parsoid(output: &Path, existing: &WikiExistingSnapshot) -> bool {
    existing_wiki_snapshot_has_no_page_errors(output)
        && existing.pages.iter().all(|entry| {
            !entry.parsoid_html.is_empty()
                && !entry.source_sha256.is_empty()
                && !entry.parsoid_html_sha256.is_empty()
                && output.join(&entry.meta).is_file()
                && output.join(&entry.source).is_file()
                && output.join(&entry.parsoid_html).is_file()
        })
}

#[requires(true)]
#[ensures(true)]
fn existing_wiki_snapshot_has_no_page_errors(output: &Path) -> bool {
    let errors_path = output.join("pages").join("errors.json");
    if !errors_path.exists() {
        return true;
    }
    fs::read_to_string(&errors_path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.as_array().map(Vec::is_empty))
        .unwrap_or(false)
}

#[requires(true)]
#[ensures(true)]
fn recentchanges_covers_snapshot(snapshot_fetched_at: &str, oldest_recentchange_at: &str) -> bool {
    !snapshot_fetched_at.trim().is_empty()
        && !oldest_recentchange_at.trim().is_empty()
        && snapshot_fetched_at >= oldest_recentchange_at
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn fetch_oldest_recentchange_timestamp(client: &mut WikiHttpClient) -> Result<Option<String>> {
    let payload = client.api_json(&[
        ("action", "query".to_owned()),
        ("list", "recentchanges".to_owned()),
        ("rcdir", "newer".to_owned()),
        ("rclimit", "1".to_owned()),
        ("rcprop", "timestamp".to_owned()),
    ])?;
    Ok(payload
        .get("query")
        .and_then(|query| query.get("recentchanges"))
        .and_then(serde_json::Value::as_array)
        .and_then(|changes| changes.first())
        .and_then(|change| change.get("timestamp"))
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned))
}

#[requires(!since.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn fetch_wiki_recentchanges_since(
    client: &mut WikiHttpClient,
    since: &str,
) -> Result<WikiRecentChangesSummary> {
    let mut changed_pageids = BTreeSet::new();
    let mut needs_full_reconcile = false;
    let mut change_count = 0usize;
    let mut api_continue = BTreeMap::<String, String>::new();
    loop {
        let mut params = vec![
            ("action", "query".to_owned()),
            ("list", "recentchanges".to_owned()),
            ("rcstart", since.to_owned()),
            ("rcdir", "newer".to_owned()),
            ("rclimit", "500".to_owned()),
            (
                "rcprop",
                "title|ids|timestamp|type|loginfo|flags|sizes|sha1".to_owned(),
            ),
        ];
        params.extend(
            api_continue
                .iter()
                .map(|(key, value)| (key.as_str(), value.clone())),
        );
        let payload = client
            .api_json(&params)
            .context("fetching MediaWiki recentchanges")?;
        let changes = payload
            .get("query")
            .and_then(|query| query.get("recentchanges"))
            .and_then(serde_json::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for change in changes {
            change_count += 1;
            if wiki_recentchange_requires_full_reconcile(change) {
                needs_full_reconcile = true;
            }
            if let Some(pageid) = change.get("pageid").and_then(serde_json::Value::as_u64) {
                if pageid > 0 {
                    changed_pageids.insert(pageid);
                }
            } else if !wiki_recentchange_is_media_only(change) {
                needs_full_reconcile = true;
            }
        }
        api_continue = wiki_continue_map(&payload)?;
        if api_continue.is_empty() {
            break;
        }
    }
    Ok(WikiRecentChangesSummary {
        changed_pageids,
        needs_full_reconcile,
        change_count,
    })
}

#[requires(change.is_object())]
#[ensures(true)]
fn wiki_recentchange_requires_full_reconcile(change: &serde_json::Value) -> bool {
    let change_type = change
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if change_type != "log" {
        return false;
    }
    let log_type = change
        .get("logtype")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    matches!(log_type, "delete" | "move" | "import" | "merge")
}

#[requires(change.is_object())]
#[ensures(true)]
fn wiki_recentchange_is_media_only(change: &serde_json::Value) -> bool {
    change
        .get("logtype")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|log_type| matches!(log_type, "upload"))
}

#[requires(true)]
#[ensures(ret.source == WikiSnapshotPlanSource::RecentChanges)]
fn build_recentchanges_wiki_snapshot_plan(
    existing: &WikiExistingSnapshot,
    changed_metadata: &[WikiPageRemoteMetadata],
    change_count: usize,
) -> WikiSnapshotPlan {
    let changed = changed_metadata
        .iter()
        .map(|metadata| (metadata.pageid, metadata))
        .collect::<BTreeMap<_, _>>();
    let mut keep = Vec::new();
    let mut fetch = Vec::new();
    for entry in &existing.pages {
        if let Some(metadata) = changed.get(&entry.pageid) {
            if wiki_page_entry_matches_remote_metadata(entry, metadata) {
                keep.push(entry.clone());
            } else {
                fetch.push((*metadata).clone());
            }
        } else {
            keep.push(entry.clone());
        }
    }
    let existing_pageids = existing
        .pages
        .iter()
        .map(|entry| entry.pageid)
        .collect::<BTreeSet<_>>();
    for metadata in changed_metadata {
        if !existing_pageids.contains(&metadata.pageid) {
            fetch.push(metadata.clone());
        }
    }
    eprintln!(
        "[wiki] recentchanges fast path: {change_count} change(s), {} page(s) to fetch",
        fetch.len()
    );
    WikiSnapshotPlan {
        keep,
        fetch,
        removed: Vec::new(),
        source: WikiSnapshotPlanSource::RecentChanges,
    }
}

#[requires(true)]
#[ensures(ret.source == WikiSnapshotPlanSource::FullReconcile)]
fn build_full_wiki_snapshot_plan(
    existing: Option<&WikiExistingSnapshot>,
    output: &Path,
    remote_pages: &[WikiPageRemoteMetadata],
    limited: bool,
) -> WikiSnapshotPlan {
    let existing_by_pageid = existing
        .map(|snapshot| {
            snapshot
                .pages
                .iter()
                .map(|entry| (entry.pageid, entry))
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();
    let remote_pageids = remote_pages
        .iter()
        .map(|metadata| metadata.pageid)
        .collect::<BTreeSet<_>>();
    let mut keep = Vec::new();
    let mut fetch = Vec::new();
    for metadata in remote_pages {
        if let Some(entry) = existing_by_pageid.get(&metadata.pageid)
            && wiki_existing_entry_complete(output, entry)
            && wiki_page_entry_matches_remote_metadata(entry, metadata)
        {
            keep.push((*entry).clone());
            continue;
        }
        fetch.push(metadata.clone());
    }
    let removed = if limited {
        Vec::new()
    } else {
        existing
            .map(|snapshot| {
                snapshot
                    .pages
                    .iter()
                    .filter(|entry| !remote_pageids.contains(&entry.pageid))
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    WikiSnapshotPlan {
        keep,
        fetch,
        removed,
        source: WikiSnapshotPlanSource::FullReconcile,
    }
}

#[requires(entry.pageid > 0)]
#[ensures(true)]
fn wiki_existing_entry_complete(output: &Path, entry: &WikiPageIndexEntry) -> bool {
    !entry.parsoid_html.is_empty()
        && !entry.source_sha256.is_empty()
        && !entry.parsoid_html_sha256.is_empty()
        && output.join(&entry.meta).is_file()
        && output.join(&entry.source).is_file()
        && output.join(&entry.parsoid_html).is_file()
}

#[requires(entry.pageid > 0)]
#[requires(metadata.pageid > 0)]
#[ensures(true)]
fn wiki_page_entry_matches_remote_metadata(
    entry: &WikiPageIndexEntry,
    metadata: &WikiPageRemoteMetadata,
) -> bool {
    entry.pageid == metadata.pageid
        && entry.ns == metadata.ns
        && entry.title == metadata.title
        && entry.redirect == metadata.redirect
        && entry.revid == metadata.revision.as_ref().map(|revision| revision.revid)
        && entry.timestamp
            == metadata
                .revision
                .as_ref()
                .map(|revision| revision.timestamp.clone())
        && entry.model == wiki_remote_metadata_model(metadata)
        && entry.bytes == wiki_remote_metadata_bytes(metadata)
}

#[requires(metadata.pageid > 0)]
#[ensures(!ret.is_empty())]
fn wiki_remote_metadata_model(metadata: &WikiPageRemoteMetadata) -> String {
    metadata
        .revision
        .as_ref()
        .map(|revision| revision.contentmodel.clone())
        .unwrap_or_else(|| "unknown".to_owned())
}

#[requires(metadata.pageid > 0)]
#[ensures(true)]
fn wiki_remote_metadata_bytes(metadata: &WikiPageRemoteMetadata) -> usize {
    metadata
        .revision
        .as_ref()
        .and_then(|revision| revision.size)
        .or(metadata.length)
        .and_then(|bytes| usize::try_from(bytes).ok())
        .unwrap_or(0)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn load_existing_wiki_snapshot(output: &Path) -> Result<Option<WikiExistingSnapshot>> {
    if !output.exists() {
        return Ok(None);
    }
    if !output.is_dir() {
        bail!(
            "wiki output `{}` exists but is not a directory",
            output.display()
        );
    }
    Ok(Some(read_existing_wiki_snapshot(output)?))
}

#[requires(output.is_dir())]
#[ensures(ret.as_ref().is_ok_and(|snapshot| !snapshot.fetched_at.is_empty()) || ret.is_err())]
fn read_existing_wiki_snapshot(output: &Path) -> Result<WikiExistingSnapshot> {
    let snapshot_value = read_json_file(&output.join("snapshot.json"))
        .with_context(|| format!("reading wiki snapshot metadata from `{}`", output.display()))?;
    let fetched_at = snapshot_value
        .get("fetchedAt")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .context("wiki snapshot.json must contain fetchedAt")?;
    let index_value = read_json_file(&output.join("pages").join("index.json"))
        .with_context(|| format!("reading wiki page index from `{}`", output.display()))?;
    let pages = serde_json::from_value::<Vec<WikiPageIndexEntry>>(index_value)
        .context("parsing wiki page index")?;
    Ok(WikiExistingSnapshot { fetched_at, pages })
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|snapshot| !snapshot.fetched_at.is_empty()) || ret.is_err())]
fn validate_existing_wiki_snapshot(output: &Path) -> Result<WikiExistingSnapshot> {
    if !output.is_dir() {
        bail!(
            "wiki snapshot directory `{}` does not exist",
            output.display()
        );
    }
    let snapshot = read_existing_wiki_snapshot(output)?;
    for entry in &snapshot.pages {
        if !wiki_existing_entry_complete(output, entry) {
            bail!(
                "wiki page {} `{}` is missing required source, Parsoid HTML, metadata, or digest fields",
                entry.pageid,
                entry.title
            );
        }
    }
    validate_directory_digests(output)?;
    Ok(snapshot)
}

#[requires(stage.is_dir())]
#[requires(page.pageid > 0)]
#[ensures(ret.as_ref().is_ok_and(|report| report.entry.pageid == page.pageid) || ret.is_err())]
fn write_wiki_page(stage: &Path, page: &WikiFetchedPage) -> Result<WikiPageWriteReport> {
    let paths = wiki_page_paths(page.pageid);
    let absolute_base = stage.join(&paths.base);
    fs::create_dir_all(&absolute_base)
        .with_context(|| format!("creating `{}`", absolute_base.display()))?;
    let source_path = stage.join(&paths.source);
    let html_path = stage.join(&paths.parsoid_html);
    let meta_path = stage.join(&paths.meta);
    fs::write(&source_path, &page.source)
        .with_context(|| format!("writing `{}`", source_path.display()))?;
    fs::write(&html_path, &page.parsoid_html)
        .with_context(|| format!("writing `{}`", html_path.display()))?;
    let source_relative = relative_path_string(&paths.source);
    let html_relative = relative_path_string(&paths.parsoid_html);
    let meta = WikiPageMetadataFile {
        pageid: page.pageid,
        ns: page.ns,
        title: page.title.clone(),
        touched: page.touched.clone(),
        lastrevid: page.lastrevid,
        length: page.length,
        redirect: page.redirect,
        protection: page.protection.clone(),
        revision: Some(page.revision.clone()),
        source_sha256: page.source_sha256.clone(),
        parsoid_html_sha256: page.parsoid_html_sha256.clone(),
        source_path: source_relative.clone(),
        parsoid_html_path: html_relative.clone(),
    };
    write_json_file(
        &meta_path,
        &serde_json::to_value(&meta).context("serializing wiki page metadata")?,
    )?;
    let source_bytes = page.source.len();
    let entry = WikiPageIndexEntry {
        pageid: page.pageid,
        ns: page.ns,
        title: page.title.clone(),
        redirect: page.redirect,
        revid: Some(page.revision.revid),
        timestamp: Some(page.revision.timestamp.clone()),
        model: page.revision.contentmodel.clone(),
        bytes: source_bytes,
        source_sha256: page.source_sha256.clone(),
        parsoid_html_sha256: page.parsoid_html_sha256.clone(),
        meta: relative_path_string(&paths.meta),
        source: source_relative,
        parsoid_html: html_relative,
    };
    Ok(WikiPageWriteReport {
        entry,
        source_bytes,
    })
}

#[requires(source_root.is_dir())]
#[requires(entry.pageid > 0)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_wiki_page_entry(
    source_root: &Path,
    target_root: &Path,
    entry: &WikiPageIndexEntry,
) -> Result<()> {
    copy_wiki_snapshot_file(source_root, target_root, &entry.meta)?;
    copy_wiki_snapshot_file(source_root, target_root, &entry.source)?;
    copy_wiki_snapshot_file(source_root, target_root, &entry.parsoid_html)
}

#[requires(source_root.is_dir())]
#[requires(!relative.trim().is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn copy_wiki_snapshot_file(source_root: &Path, target_root: &Path, relative: &str) -> Result<()> {
    let source = source_root.join(relative);
    let target = target_root.join(relative);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating `{}`", parent.display()))?;
    }
    fs::copy(&source, &target)
        .with_context(|| format!("copying `{}` to `{}`", source.display(), target.display()))?;
    Ok(())
}

#[requires(pageid > 0)]
#[ensures(!ret.base.as_os_str().is_empty())]
fn wiki_page_paths(pageid: u64) -> WikiPagePaths {
    let base = PathBuf::from(format!("pages/by-id/{pageid:08}"));
    WikiPagePaths {
        meta: base.join("meta.json"),
        source: base.join("source.wiki"),
        parsoid_html: base.join("parsoid.html"),
        base,
    }
}

#[requires(path.components().next().is_some())]
#[ensures(!ret.contains('\\'))]
fn relative_path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.parent().is_some()) || ret.is_err())]
fn wiki_stage_dir(output: &Path) -> Result<PathBuf> {
    Ok(wiki_sibling_work_dir(output, "tmp")?)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.parent().is_some()) || ret.is_err())]
fn wiki_backup_dir(output: &Path) -> Result<PathBuf> {
    Ok(wiki_sibling_work_dir(output, "previous")?)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.parent().is_some()) || ret.is_err())]
fn wiki_sibling_work_dir(output: &Path, suffix: &str) -> Result<PathBuf> {
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let name = output
        .file_name()
        .and_then(|name| name.to_str())
        .context("wiki output path must have a final path component")?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before Unix epoch")?
        .as_nanos();
    Ok(parent.join(format!(".{name}.{suffix}-{}-{nonce}", std::process::id())))
}

/// What a build command may do with an output directory that already exists.
///
/// Build outputs take hours of compute, and a command that silently replaced
/// its output once discarded three finished embedding packs when several runs
/// shared one output directory. So replacing is opt-in through `--overwrite`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum ExistingOutput {
    Refuse,
    Replace,
}

impl ExistingOutput {
    #[requires(true)]
    #[ensures((ret == Self::Replace) == overwrite)]
    fn from_overwrite_flag(overwrite: bool) -> Self {
        if overwrite {
            Self::Replace
        } else {
            Self::Refuse
        }
    }

    /// Fail if `path` exists and replacing is not allowed.
    ///
    /// Commands call this before any work starts, and promotion calls it again
    /// just before moving a finished build into place, so an output that
    /// appeared during a long run (say, from an overlapping run) is not
    /// replaced either. `symlink_metadata` treats a dangling symlink as
    /// present, and any error other than "not found" fails rather than being
    /// read as absence.
    #[requires(true)]
    #[ensures(self == Self::Replace -> ret.is_ok())]
    fn check(self, path: &Path) -> Result<()> {
        if self == Self::Replace {
            return Ok(());
        }
        match fs::symlink_metadata(path) {
            Ok(_) => bail!(
                "`{}` already exists; pass --overwrite to replace it or choose another output directory",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => {
                Err(error).with_context(|| format!("checking whether `{}` exists", path.display()))
            }
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn remove_path_if_exists(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing `{}`", path.display())),
    }
}

#[requires(stage.is_dir())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn replace_wiki_snapshot_directory(output: &Path, stage: &Path, backup: &Path) -> Result<()> {
    remove_path_if_exists(backup)?;
    if output.exists() {
        fs::rename(output, backup).with_context(|| {
            format!(
                "moving previous wiki snapshot `{}` to `{}`",
                output.display(),
                backup.display()
            )
        })?;
    }
    match fs::rename(stage, output) {
        Ok(()) => {
            remove_path_if_exists(backup)?;
            Ok(())
        }
        Err(error) => {
            if backup.exists() {
                let _ = fs::rename(backup, output);
            }
            Err(error).with_context(|| {
                format!(
                    "promoting wiki snapshot `{}` to `{}`",
                    stage.display(),
                    output.display()
                )
            })
        }
    }
}

#[requires(root.is_dir())]
#[ensures(ret.as_ref().is_ok_and(|rows| rows.windows(2).all(|pair| pair[0].path <= pair[1].path)) || ret.is_err())]
fn directory_digest_rows(root: &Path) -> Result<Vec<DirectoryDigestRow>> {
    let mut rows = Vec::new();
    for entry in WalkDir::new(root).sort_by_file_name() {
        let entry = entry.with_context(|| format!("walking `{}`", root.display()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(root)
            .with_context(|| format!("computing relative path under `{}`", root.display()))?;
        let path = relative_path_string(relative);
        if path == "DIGESTS.sha256" {
            continue;
        }
        let bytes = fs::read(entry.path())
            .with_context(|| format!("reading `{}` for digest", entry.path().display()))?;
        rows.push(DirectoryDigestRow {
            digest: sha256_hex(&bytes),
            path,
        });
    }
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(rows)
}

#[requires(true)]
#[ensures(ret.ends_with('\n'))]
fn render_directory_digests(rows: &[DirectoryDigestRow]) -> String {
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.digest);
        text.push_str("  ");
        text.push_str(&row.path);
        text.push('\n');
    }
    text
}

#[requires(root.is_dir())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_directory_digests(root: &Path) -> Result<()> {
    let digest_path = root.join("DIGESTS.sha256");
    let expected = fs::read_to_string(&digest_path)
        .with_context(|| format!("reading `{}`", digest_path.display()))?;
    let actual = render_directory_digests(&directory_digest_rows(root)?);
    if expected != actual {
        bail!(
            "wiki snapshot digest manifest `{}` is stale",
            digest_path.display()
        );
    }
    Ok(())
}

#[requires(!args.started_at.trim().is_empty())]
#[requires(!args.finished_at.trim().is_empty())]
#[ensures(ret.is_object())]
fn render_wiki_snapshot_metadata(args: &WikiSnapshotMetadataRenderArgs<'_>) -> serde_json::Value {
    serde_json::json!({
        "sourceUrl": args.config.source_url,
        "apiUrl": args.config.api_url,
        "restUrl": args.config.rest_url,
        "startedAt": args.started_at,
        "fetchedAt": args.finished_at,
        "mediaWikiGenerator": args.siteinfo
            .get("query")
            .and_then(|query| query.get("general"))
            .and_then(|general| general.get("generator"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown"),
        "requestPolicy": {
            "batchSize": args.config.batch_size,
            "delayMs": args.config.delay.as_millis(),
            "timeoutMs": args.config.timeout.as_millis(),
            "retries": args.config.retries,
            "maxlag": args.config.maxlag,
            "limitPages": args.config.limit_pages,
        },
        "incremental": {
            "source": match args.plan.source {
                WikiSnapshotPlanSource::RecentChanges => "recentchanges",
                WikiSnapshotPlanSource::FullReconcile => "full-reconcile",
            },
            "kept": args.plan.keep.len(),
            "fetched": args.plan.fetch.len(),
            "removed": args.plan.removed.len(),
        },
        "pages": {
            "count": args.page_count,
            "failed": args.failed_pages.len(),
            "currentRevisionContentBytes": args.source_bytes,
        },
        "failedPages": args.failed_pages,
        "media": args.media_manifest.get("summary").cloned().unwrap_or(serde_json::Value::Null),
    })
}

#[requires(true)]
#[ensures(ret.ends_with('\n'))]
fn render_wiki_snapshot_readme(
    config: &WikiVendorConfig,
    page_count: usize,
    failed_page_count: usize,
    source_bytes: usize,
    media_manifest: &serde_json::Value,
) -> String {
    let media_summary = media_manifest
        .get("summary")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let media_count = media_summary
        .get("count")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let media_bytes = media_summary
        .get("totalBytes")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    format!(
        "# Lojban Wiki Snapshot\n\n\
This directory is a vendored current-revision Parsoid/source snapshot of {}.\n\n\
The snapshot is generated by `cargo xtask vendor-wiki`. Uploaded media binaries are not included.\n\n\
## Contents\n\n\
- `siteinfo.json`: MediaWiki site metadata.\n\
- `namespaces.json`: normalized namespace metadata.\n\
- `pages/index.json`: page manifest with stable page-id paths.\n\
- `pages/errors.json`: pages that the wiki listed but could not return as a source/Parsoid pair.\n\
- `pages/by-id/*/source.wiki`: exact raw source for the stored revision.\n\
- `pages/by-id/*/parsoid.html`: annotated Parsoid HTML for the same revision.\n\
- `pages/by-id/*/meta.json`: page and revision metadata.\n\
- `media/manifest.json`: upload metadata and canonical URLs, without binaries.\n\
- `DIGESTS.sha256`: SHA-256 manifest for all other snapshot files.\n\n\
The current snapshot contains {} stored page(s), {} page fetch failure(s), {}, and {} media record(s) totaling {}.\n",
        config.source_url,
        page_count,
        failed_page_count,
        human_bytes(source_bytes as u64),
        media_count,
        human_bytes(media_bytes)
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.ends_with('Z')) || ret.is_err())]
fn rfc3339_now() -> Result<String> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before Unix epoch")?
        .as_secs();
    Ok(unix_seconds_to_rfc3339(seconds))
}

#[requires(true)]
#[ensures(ret.ends_with('Z'))]
fn unix_seconds_to_rfc3339(seconds: u64) -> String {
    let days = seconds / 86_400;
    let second_of_day = seconds % 86_400;
    let date = civil_from_days(days as i64);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!(
        "{:04}-{:02}-{:02}T{hour:02}:{minute:02}:{second:02}Z",
        date.year, date.month, date.day
    )
}

#[requires(true)]
#[ensures((1..=12).contains(&ret.month))]
#[ensures((1..=31).contains(&ret.day))]
fn civil_from_days(days_since_unix_epoch: i64) -> UtcDate {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    UtcDate {
        year,
        month: month as u32,
        day: day as u32,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn human_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

#[requires(!url.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
fn fetch_text(url: &str) -> Result<String> {
    let text = ureq::get(url)
        .call()
        .with_context(|| format!("GET `{url}`"))?
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .with_context(|| format!("reading response body from `{url}`"))?;
    Ok(text)
}

#[requires(!token.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn fetch_text_with_bearer(url: &str, token: &str) -> Result<String> {
    let text = ureq::get(url)
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .with_context(|| format!("GET `{url}`"))?
        .body_mut()
        .with_config()
        .limit(256 * 1024 * 1024)
        .read_to_string()
        .with_context(|| format!("reading response body from `{url}`"))?;
    Ok(text)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.ends_with('\n')) || ret.is_err())]
fn pretty_json(input: &str) -> Result<String> {
    let value = serde_json::from_str::<serde_json::Value>(input)?;
    let mut text = serde_json::to_string_pretty(&value)?;
    text.push('\n');
    Ok(text)
}

#[requires(true)]
#[ensures(ret.len() == 64)]
fn sha256_hex(bytes: &[u8]) -> String {
    base16ct::lower::encode_string(&Sha256::digest(bytes))
}

#[requires(true)]
#[ensures(true)]
fn fixture_list(args: FixtureRunArgs) -> Result<()> {
    let profile = merged_profile(&args)?;
    visit_fixture_tree(&args.root, |fixture| {
        if fixture_matches_selector(&args.root, &fixture, &profile.selector) {
            if profile.facets.is_empty() {
                println!("{}\t{}", fixture.test_case.id, fixture.path.display());
            } else {
                for facet in &profile.facets {
                    println!(
                        "{}\t{}\t{}",
                        fixture.test_case.id,
                        facet,
                        fixture.path.display()
                    );
                }
            }
        }
        Ok(())
    })
    .with_context(|| format!("loading fixtures under `{}`", args.root.display()))?;
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn export_long_text_fixtures(args: ExportLongTextFixturesArgs) -> Result<()> {
    let site = embedded_cll_site().context("loading embedded CLL site")?;
    let fixture_dir = args.root.join("cll/chrestomathy");
    let text_dir = fixture_dir.join("texts");
    fs::create_dir_all(&text_dir).with_context(|| format!("creating `{}`", text_dir.display()))?;
    for section in chrestomathy_section_texts(site) {
        let section = section.into_data();
        // The chrestomathy is an appendix: it is designated by title, so its
        // fixtures record the appendix's stable division id and no number.
        let appendix = cll_lookup_section(site, &section.section_id)
            .map(|section| section.chapter_id.clone())
            .with_context(|| {
                format!(
                    "resolving the division of chrestomathy section `{}`",
                    section.section_id
                )
            })?;
        let slug = long_text_section_slug(&section.section_id);
        let source_filename = PathBuf::from("texts").join(format!("{slug}.lojban"));
        let source_path = fixture_dir.join(&source_filename);
        fs::write(&source_path, &section.text)
            .with_context(|| format!("writing `{}`", source_path.display()))?;
        let fixture = TestCase {
            id: format!("cll.chrestomathy.{slug}"),
            lojban: section.text,
            lojban_filename: Some(source_filename),
            dialect: None,
            translation_en: None,
            gloss_en: None,
            tags: vec!["long-text".to_owned(), "regression-baseline".to_owned()],
            provenance: vec![new!(Provenance::Cll {
                chapter: None,
                appendix: Some(appendix),
                section_number: None,
                section_id: section.section_id,
                example_number: None,
                example_id: None,
                source_path: Some(format!("vendor/cll/chapters/{}", section.source_path)),
                lojban_divergence: None,
                former_cll_example: None,
            })],
            expectations: Expectations {
                morphology: Some(MorphologyExpectation {
                    status: ExpectationStatus::Success,
                    raw: None,
                    diagnostics: None,
                    recovered: None,
                }),
                syntax: Some(SyntaxExpectation {
                    status: ExpectationStatus::Success,
                    raw: None,
                    diagnostics: None,
                    recovered: None,
                    xfail: None,
                }),
                ..Expectations::default()
            },
        };
        let fixture_path = fixture_dir.join(format!("{slug}.toml"));
        write_fixture_file(&fixture_path, &fixture)
            .with_context(|| format!("writing `{}`", fixture_path.display()))?;
    }
    Ok(())
}

#[requires(!section_id.is_empty())]
#[ensures(!ret.is_empty())]
fn long_text_section_slug(section_id: &str) -> String {
    section_id
        .strip_prefix("section-")
        .unwrap_or(section_id)
        .replace(
            |character: char| !character.is_ascii_alphanumeric() && character != '-',
            "-",
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[invariant(true)]
enum CllFixtureMetadataAuditStatus {
    Ok,
    MissingFixtureValue,
    MissingCllValue,
    Mismatch,
    MissingCllExample,
    MissingCllSection,
    ProvenanceMismatch,
    /// The fixture keeps its `lojban` text on purpose, and the book prints
    /// the form that the fixture's divergence record names.
    KnownDivergence,
    /// The fixture comes from an example that the current book no longer
    /// has, and neither the former id nor the fixture's text is in the book.
    FormerCllExample,
}

impl CllFixtureMetadataAuditStatus {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::MissingFixtureValue => "missing_fixture_value",
            Self::MissingCllValue => "missing_cll_value",
            Self::Mismatch => "mismatch",
            Self::MissingCllExample => "missing_cll_example",
            Self::MissingCllSection => "missing_cll_section",
            Self::ProvenanceMismatch => "provenance_mismatch",
            Self::KnownDivergence => "known_divergence",
            Self::FormerCllExample => "former_cll_example",
        }
    }
}

impl fmt::Display for CllFixtureMetadataAuditStatus {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[invariant(true)]
enum CllFixtureMetadataAuditSeverity {
    Info,
    Warning,
    Error,
}

impl CllFixtureMetadataAuditSeverity {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for CllFixtureMetadataAuditSeverity {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum CllFixtureMetadataField {
    Lojban,
    TranslationEn,
    GlossEn,
}

impl CllFixtureMetadataField {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn name(self) -> &'static str {
        match self {
            Self::Lojban => "lojban",
            Self::TranslationEn => "translation-en",
            Self::GlossEn => "gloss-en",
        }
    }

    #[requires(fixture.test_case.is_valid_fixture_metadata())]
    #[ensures(true)]
    fn fixture_value(self, fixture: &LoadedTestCase) -> Option<&str> {
        match self {
            Self::Lojban => Some(&fixture.test_case.lojban),
            Self::TranslationEn => fixture.test_case.translation_en.as_deref(),
            Self::GlossEn => fixture.test_case.gloss_en.as_deref(),
        }
    }
}

const CLL_FIXTURE_METADATA_FIELDS: &[CllFixtureMetadataField] = &[
    CllFixtureMetadataField::Lojban,
    CllFixtureMetadataField::TranslationEn,
    CllFixtureMetadataField::GlossEn,
];

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct CllFixtureMetadataAuditRow {
    fixture_path: String,
    fixture_id: String,
    chapter: String,
    appendix: String,
    section_number: String,
    example_number: String,
    example_id: String,
    field: String,
    status: String,
    severity: String,
    fixture_value: String,
    cll_values_json: String,
    note: String,
}

#[derive(Debug, Default)]
#[invariant(true)]
struct CllFixtureMetadataAuditSummary {
    selected_fixture_count: usize,
    cll_provenance_count: usize,
    row_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct CllFixtureMetadataTextComparison {
    status: CllFixtureMetadataAuditStatus,
    severity: CllFixtureMetadataAuditSeverity,
    note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum CllExampleResolutionMethod {
    ExampleId,
    ExampleNumber,
}

#[derive(Debug, Clone, Copy)]
#[invariant(true)]
struct ResolvedCllFixtureExample<'a> {
    example: &'a CllExample,
    method: CllExampleResolutionMethod,
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn cll_fixture_metadata_audit(args: CllFixtureMetadataAuditArgs) -> Result<()> {
    let site = embedded_cll_site().context("loading embedded CLL site")?;
    let selector = merged_cll_fixture_metadata_audit_selector(&args)?;
    let paths = fixture_paths(&args.root)
        .with_context(|| format!("listing fixtures under `{}`", args.root.display()))?;
    let mut rows = Vec::new();
    let mut summary = CllFixtureMetadataAuditSummary::default();

    for path in paths {
        if !path_matches_selector(&args.root, &path, &selector) {
            continue;
        }
        let fixture = load_fixture_path(&path)
            .with_context(|| format!("loading fixture `{}`", path.display()))?;
        if !fixture_matches_selector(&args.root, &fixture, &selector) {
            continue;
        }
        let cll_provenance_count = fixture
            .test_case
            .provenance
            .iter()
            .filter(|provenance| provenance.is_cll())
            .count();
        if cll_provenance_count == 0 {
            continue;
        }
        summary.selected_fixture_count += 1;
        summary.cll_provenance_count += cll_provenance_count;
        for provenance in &fixture.test_case.provenance {
            if !provenance.is_cll() {
                continue;
            }
            audit_cll_fixture_provenance(site, &fixture, provenance, &mut rows)?;
        }
    }

    summary.row_count = rows.len();
    write_cll_fixture_metadata_audit_csv(&args.output, &rows)?;
    print_cll_fixture_metadata_audit_summary(&summary, &rows);
    println!("output={}", args.output.display());
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn merged_cll_fixture_metadata_audit_selector(
    args: &CllFixtureMetadataAuditArgs,
) -> Result<FixtureSelector> {
    let profile = match &args.profile {
        Some(name) => load_profile(&args.root, name)
            .with_context(|| format!("loading fixture profile `{name}`"))?,
        None => FixtureProfile::default(),
    };
    Ok(merge_cll_fixture_metadata_audit_selector(
        profile.selector.clone(),
        args,
    ))
}

#[requires(true)]
#[ensures(true)]
fn merge_cll_fixture_metadata_audit_selector(
    selector: FixtureSelector,
    args: &CllFixtureMetadataAuditArgs,
) -> FixtureSelector {
    let mut selector = selector.into_data();
    selector.provenance.extend(args.provenance.clone());
    selector.tags.extend(args.tags.clone());
    selector.ids.extend(args.ids.clone());
    selector.path_prefixes.extend(args.path_prefixes.clone());
    selector.paths.extend(args.paths.clone());
    if args.cll_chapter.is_some()
        || args.cll_appendix.is_some()
        || args.cll_section.is_some()
        || args.cll_section_id.is_some()
        || args.cll_example.is_some()
    {
        let mut cll = selector.cll.take().unwrap_or_default();
        if let Some(chapter) = args.cll_chapter {
            cll.chapter = Some(chapter);
        }
        if let Some(appendix) = &args.cll_appendix {
            cll.appendix = Some(appendix.clone());
        }
        if let Some(section) = &args.cll_section {
            cll.section_number = Some(section.clone());
        }
        if let Some(section) = &args.cll_section_id {
            cll.section_id = Some(section.clone());
        }
        if let Some(example) = &args.cll_example {
            if example.starts_with('c') {
                cll.example_id = Some(example.clone());
            } else {
                cll.example_number = Some(example.clone());
            }
        }
        selector.cll = Some(cll);
    }
    FixtureSelector::from_data(selector)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn audit_cll_fixture_provenance(
    site: &CllSite,
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    rows: &mut Vec<CllFixtureMetadataAuditRow>,
) -> Result<()> {
    // Long-text fixtures cite a whole CLL section rather than a worked example.
    // Their division and section fields are still auditable, and are the only
    // place the appendix designation shows up today, so audit them directly
    // instead of reporting the missing example as drift.
    if !cll_provenance_references_example(provenance) {
        return audit_cll_fixture_section_provenance(site, fixture, provenance, rows);
    }
    let Some(resolved) = resolve_cll_fixture_example(site, provenance) else {
        rows.push(cll_fixture_metadata_audit_row(
            fixture,
            provenance,
            "example",
            CllFixtureMetadataAuditStatus::MissingCllExample,
            CllFixtureMetadataAuditSeverity::Error,
            &format_cll_fixture_provenance_key(provenance),
            &[],
            "fixture CLL provenance does not resolve to an embedded CLL example",
        )?);
        return Ok(());
    };

    push_cll_fixture_provenance_audit_rows(site, fixture, provenance, &resolved, rows)?;
    let data!(Provenance::Cll {
        lojban_divergence,
        ..
    }) = provenance.as_data()
    else {
        bail!("expected CLL provenance")
    };
    for field in CLL_FIXTURE_METADATA_FIELDS {
        let fixture_value = field.fixture_value(fixture);
        let cll_values = cll_fixture_metadata_field_values(resolved.example, *field);
        let comparison = match (field, lojban_divergence) {
            (CllFixtureMetadataField::Lojban, Some(divergence)) => {
                compare_cll_fixture_lojban_divergence(fixture_value, divergence, &cll_values)
            }
            _ => compare_cll_fixture_metadata_text(fixture_value, &cll_values),
        };
        rows.push(cll_fixture_metadata_audit_row(
            fixture,
            provenance,
            field.name(),
            comparison.status,
            comparison.severity,
            fixture_value.unwrap_or_default(),
            &cll_values,
            &comparison.note,
        )?);
    }
    Ok(())
}

/// How the embedded CLL designates the division a section belongs to, in the
/// same shape a fixture's provenance records it: a numbered chapter carries the
/// chapter number, and an appendix carries its stable division id because the
/// book gives appendices neither a number nor a letter.
#[invariant(chapter.is_some() != appendix.is_some(), "a division is either numbered or an appendix")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct CllDivisionDesignation {
    chapter: Option<String>,
    appendix: Option<String>,
}

#[requires(!section_id.is_empty())]
#[ensures(ret.is_some() == site.sections_by_id.contains_key(section_id))]
fn cll_division_designation(site: &CllSite, section_id: &str) -> Option<CllDivisionDesignation> {
    let section = site.sections_by_id.get(section_id)?;
    Some(match section.division.chapter_number() {
        Some(number) => new!(CllDivisionDesignation {
            chapter: Some(number.to_string()),
            appendix: None,
        }),
        None => new!(CllDivisionDesignation {
            chapter: None,
            appendix: Some(section.chapter_id.clone()),
        }),
    })
}

#[requires(provenance.is_cll())]
#[ensures(true)]
fn cll_provenance_references_example(provenance: &Provenance) -> bool {
    matches!(
        provenance.as_data(),
        data!(Provenance::Cll {
            example_number,
            example_id,
            ..
        }) if example_number.is_some() || example_id.is_some()
    )
}

/// Audit a fixture whose CLL provenance cites a whole section rather than a
/// worked example. Only the division and section fields can be checked: there
/// is no single example whose Lojban, gloss, or translation the fixture text
/// should reproduce.
#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[requires(!cll_provenance_references_example(provenance))]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn audit_cll_fixture_section_provenance(
    site: &CllSite,
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    rows: &mut Vec<CllFixtureMetadataAuditRow>,
) -> Result<()> {
    let data!(Provenance::Cll {
        section_id,
        source_path,
        former_cll_example,
        ..
    }) = provenance.as_data()
    else {
        return Ok(());
    };
    if let Some(former) = former_cll_example {
        let comparison =
            compare_cll_fixture_former_example(site, former, &fixture.test_case.lojban);
        rows.push(cll_fixture_metadata_audit_row(
            fixture,
            provenance,
            "provenance.former-cll-example",
            comparison.status,
            comparison.severity,
            &former.id,
            &[],
            &comparison.note,
        )?);
    }
    let Some(section) = site.sections_by_id.get(section_id) else {
        rows.push(cll_fixture_metadata_audit_row(
            fixture,
            provenance,
            "section",
            CllFixtureMetadataAuditStatus::MissingCllSection,
            CllFixtureMetadataAuditSeverity::Error,
            &format_cll_fixture_provenance_key(provenance),
            &[],
            "fixture CLL provenance does not resolve to an embedded CLL section",
        )?);
        return Ok(());
    };
    let resolution_note = "resolved by section-id";
    push_cll_fixture_division_audit_rows(
        site,
        fixture,
        provenance,
        rows,
        section_id,
        section.number,
        resolution_note,
    )?;
    push_cll_fixture_provenance_field_row(
        fixture,
        provenance,
        rows,
        "provenance.source-path",
        source_path.as_deref().unwrap_or_default(),
        std::slice::from_ref(&section.source_path),
        resolution_note,
    )?;
    Ok(())
}

/// Compare the division a fixture claims against the division the embedded CLL
/// actually puts the resolved section in, plus the section number the book
/// prints for it.
///
/// This is the audit's site-relative staleness check. Fixture load can only
/// reject provenance that is malformed in itself; a fixture that still records
/// `chapter = 22` / `section-number = "22.1"` for a chrestomathy section is
/// perfectly well shaped - it just names a division the book no longer puts
/// that section in, and in the vendored edition that chapter number belongs
/// to a real chapter. Only a site-aware check can see that, so it reports here.
#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[requires(!section_id.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn push_cll_fixture_division_audit_rows(
    site: &CllSite,
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    rows: &mut Vec<CllFixtureMetadataAuditRow>,
    section_id: &str,
    section_number: Option<CllSectionNumber>,
    resolution_note: &str,
) -> Result<()> {
    let data!(Provenance::Cll {
        chapter,
        appendix,
        section_number: fixture_section_number,
        ..
    }) = provenance.as_data()
    else {
        return Ok(());
    };
    let designation = cll_division_designation(site, section_id);
    let cll_chapter = designation
        .as_ref()
        .and_then(|designation| designation.chapter.clone());
    let cll_appendix = designation
        .as_ref()
        .and_then(|designation| designation.appendix.clone());
    push_cll_fixture_division_field_row(
        fixture,
        provenance,
        rows,
        "provenance.chapter",
        chapter.map(|chapter| chapter.to_string()).as_deref(),
        cll_chapter.as_deref(),
        resolution_note,
    )?;
    push_cll_fixture_division_field_row(
        fixture,
        provenance,
        rows,
        "provenance.appendix",
        appendix.as_deref(),
        cll_appendix.as_deref(),
        resolution_note,
    )?;
    push_cll_fixture_division_field_row(
        fixture,
        provenance,
        rows,
        "provenance.section-number",
        fixture_section_number.as_deref(),
        section_number.map(|number| number.to_string()).as_deref(),
        resolution_note,
    )?;
    Ok(())
}

/// Emit one division-field row.
///
/// Unlike free-text metadata, a division field is never benignly absent on one
/// side: the fixture and the embedded CLL either name the same division and
/// section number or the fixture is stale, so any disagreement - including one
/// side present and the other absent - is a `provenance_mismatch` error rather
/// than a missing-value warning.
#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[requires(!field.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn push_cll_fixture_division_field_row(
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    rows: &mut Vec<CllFixtureMetadataAuditRow>,
    field: &str,
    fixture_value: Option<&str>,
    cll_value: Option<&str>,
    resolution_note: &str,
) -> Result<()> {
    let cll_values = cll_value
        .map(|value| vec![value.to_owned()])
        .unwrap_or_default();
    let (status, severity, note) = if fixture_value == cll_value {
        (
            CllFixtureMetadataAuditStatus::Ok,
            CllFixtureMetadataAuditSeverity::Info,
            format!("{resolution_note}; fixture and embedded CLL name the same division"),
        )
    } else {
        (
            CllFixtureMetadataAuditStatus::ProvenanceMismatch,
            CllFixtureMetadataAuditSeverity::Error,
            format!(
                "{resolution_note}; fixture records `{}` but the embedded CLL section has `{}`",
                fixture_value.unwrap_or("<absent>"),
                cll_value.unwrap_or("<absent>"),
            ),
        )
    };
    rows.push(cll_fixture_metadata_audit_row(
        fixture,
        provenance,
        field,
        status,
        severity,
        fixture_value.unwrap_or_default(),
        &cll_values,
        &note,
    )?);
    Ok(())
}

#[requires(provenance.is_cll())]
#[ensures(true)]
fn resolve_cll_fixture_example<'a>(
    site: &'a CllSite,
    provenance: &Provenance,
) -> Option<ResolvedCllFixtureExample<'a>> {
    let data!(Provenance::Cll {
        chapter,
        appendix,
        section_number,
        example_number,
        example_id,
        ..
    }) = provenance.as_data()
    else {
        return None;
    };
    if let Some(example_id) = example_id
        && let Some(example) = site.examples_by_id.get(example_id)
    {
        return Some(ResolvedCllFixtureExample {
            example,
            method: CllExampleResolutionMethod::ExampleId,
        });
    }
    let example_number = example_number.as_deref()?;
    let provenance_designation = new!(CllDivisionDesignation {
        chapter: chapter.map(|chapter| chapter.to_string()),
        appendix: appendix.clone(),
    });
    site.examples_by_id
        .values()
        .find(|example| {
            cll_division_designation(site, &example.reference.section_id)
                .is_some_and(|designation| designation == provenance_designation)
                && example
                    .reference
                    .section_number
                    .map(|number| number.to_string())
                    == *section_number
                && example.reference.example_number.as_deref() == Some(example_number)
        })
        .map(|example| ResolvedCllFixtureExample {
            example,
            method: CllExampleResolutionMethod::ExampleNumber,
        })
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn push_cll_fixture_provenance_audit_rows(
    site: &CllSite,
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    resolved: &ResolvedCllFixtureExample<'_>,
    rows: &mut Vec<CllFixtureMetadataAuditRow>,
) -> Result<()> {
    let data!(Provenance::Cll {
        example_number,
        example_id,
        source_path,
        ..
    }) = provenance.as_data()
    else {
        return Ok(());
    };
    let reference = &resolved.example.reference;
    let resolution_note = match resolved.method {
        CllExampleResolutionMethod::ExampleId => "resolved by example-id",
        CllExampleResolutionMethod::ExampleNumber => "resolved by example-number",
    };
    push_cll_fixture_division_audit_rows(
        site,
        fixture,
        provenance,
        rows,
        &reference.section_id,
        reference.section_number,
        resolution_note,
    )?;
    push_cll_fixture_provenance_field_row(
        fixture,
        provenance,
        rows,
        "provenance.example-number",
        example_number.as_deref().unwrap_or_default(),
        option_string_slice(reference.example_number.as_ref()),
        resolution_note,
    )?;
    push_cll_fixture_provenance_field_row(
        fixture,
        provenance,
        rows,
        "provenance.example-id",
        example_id.as_deref().unwrap_or_default(),
        option_string_slice(reference.example_id.as_ref()),
        resolution_note,
    )?;
    push_cll_fixture_provenance_field_row(
        fixture,
        provenance,
        rows,
        "provenance.source-path",
        source_path.as_deref().unwrap_or_default(),
        std::slice::from_ref(&reference.source_path),
        resolution_note,
    )?;
    Ok(())
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[requires(!field.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn push_cll_fixture_provenance_field_row(
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    rows: &mut Vec<CllFixtureMetadataAuditRow>,
    field: &str,
    fixture_value: &str,
    cll_values: &[String],
    resolution_note: &str,
) -> Result<()> {
    let mut comparison = if field == "provenance.source-path" {
        compare_cll_fixture_source_path_text(Some(fixture_value), cll_values)
    } else {
        compare_cll_fixture_metadata_text(Some(fixture_value), cll_values)
    };
    if comparison.status == CllFixtureMetadataAuditStatus::Mismatch {
        comparison.status = CllFixtureMetadataAuditStatus::ProvenanceMismatch;
        comparison.note =
            format!("{resolution_note}; fixture provenance differs from resolved CLL reference");
    } else if comparison.status == CllFixtureMetadataAuditStatus::Ok {
        comparison.note = format!("{resolution_note}; {}", comparison.note);
    }
    rows.push(cll_fixture_metadata_audit_row(
        fixture,
        provenance,
        field,
        comparison.status,
        comparison.severity,
        fixture_value,
        cll_values,
        &comparison.note,
    )?);
    Ok(())
}

#[requires(true)]
#[ensures(ret.len() <= 1)]
fn option_string_slice<'a>(value: Option<&'a String>) -> &'a [String] {
    match value {
        Some(value) => std::slice::from_ref(value),
        None => &[],
    }
}

#[requires(true)]
#[ensures(true)]
fn cll_fixture_metadata_field_values(
    example: &CllExample,
    field: CllFixtureMetadataField,
) -> Vec<String> {
    let mut values = Vec::new();
    match field {
        CllFixtureMetadataField::Lojban => {
            extend_unique_cll_fixture_metadata_values(
                &mut values,
                example
                    .lines
                    .iter()
                    .filter(|line| line.kind.is_lojban())
                    .map(|line| line.text.as_str()),
            );
            if !example.lojban.trim().is_empty() {
                push_unique_cll_fixture_metadata_value(&mut values, &example.lojban);
            }
        }
        CllFixtureMetadataField::TranslationEn => {
            extend_unique_cll_fixture_metadata_values(
                &mut values,
                example
                    .lines
                    .iter()
                    .filter(|line| line.kind == CllExampleLineKind::Natlang)
                    .map(|line| line.display_text()),
            );
            if let Some(value) = &example.translation_en {
                push_unique_cll_fixture_metadata_value(&mut values, value);
            }
        }
        CllFixtureMetadataField::GlossEn => {
            extend_unique_cll_fixture_metadata_values(
                &mut values,
                example
                    .lines
                    .iter()
                    .filter(|line| line.kind == CllExampleLineKind::Gloss)
                    .map(|line| line.display_text()),
            );
            if let Some(value) = &example.gloss_en {
                push_unique_cll_fixture_metadata_value(&mut values, value);
            }
        }
    }
    values
}

#[requires(true)]
#[ensures(true)]
fn extend_unique_cll_fixture_metadata_values<S: AsRef<str>>(
    values: &mut Vec<String>,
    new_values: impl Iterator<Item = S>,
) {
    let mut joined = Vec::new();
    for value in new_values {
        push_unique_cll_fixture_metadata_value(values, value.as_ref());
        joined.push(value);
    }
    if joined.len() > 1 {
        let joined = joined
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<&str>>()
            .join("\n");
        push_unique_cll_fixture_metadata_value(values, &joined);
    }
}

#[requires(true)]
#[ensures(true)]
fn push_unique_cll_fixture_metadata_value(values: &mut Vec<String>, value: &str) {
    if normalized_nonempty_cll_fixture_metadata_text(value).is_none() {
        return;
    }
    if !values.iter().any(|existing| existing == value) {
        values.push(value.to_owned());
    }
}

#[requires(true)]
#[ensures(true)]
fn normalize_cll_fixture_metadata_text(text: &str) -> String {
    let mut normalized = String::new();
    let mut pending_space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            pending_space = !normalized.is_empty();
            continue;
        }
        if pending_space {
            normalized.push(' ');
            pending_space = false;
        }
        normalized.push(ch);
    }
    normalized
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
fn normalized_nonempty_cll_fixture_metadata_text(text: &str) -> Option<String> {
    let normalized = normalize_cll_fixture_metadata_text(text);
    (!normalized.is_empty()).then_some(normalized)
}

#[requires(true)]
#[ensures(true)]
fn compare_cll_fixture_metadata_text(
    fixture_value: Option<&str>,
    cll_values: &[String],
) -> CllFixtureMetadataTextComparison {
    let fixture_normalized = fixture_value.and_then(normalized_nonempty_cll_fixture_metadata_text);
    let cll_normalized = cll_values
        .iter()
        .filter_map(|value| normalized_nonempty_cll_fixture_metadata_text(value))
        .collect::<BTreeSet<_>>();

    match (fixture_normalized, cll_normalized.is_empty()) {
        (None, true) => CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::Ok,
            severity: CllFixtureMetadataAuditSeverity::Info,
            note: "fixture and embedded CLL both omit this value".to_owned(),
        },
        (None, false) => CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::MissingFixtureValue,
            severity: CllFixtureMetadataAuditSeverity::Warning,
            note: "fixture is missing a value present in embedded CLL".to_owned(),
        },
        (Some(fixture_normalized), true) => CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::MissingCllValue,
            severity: CllFixtureMetadataAuditSeverity::Warning,
            note: format!(
                "fixture has `{}` but embedded CLL has no candidate value",
                truncate_for_mismatch(&fixture_normalized)
            ),
        },
        (Some(fixture_normalized), false) => {
            if cll_normalized.contains(&fixture_normalized) {
                CllFixtureMetadataTextComparison {
                    status: CllFixtureMetadataAuditStatus::Ok,
                    severity: CllFixtureMetadataAuditSeverity::Info,
                    note: "fixture matches an embedded CLL candidate after safe whitespace normalization"
                        .to_owned(),
                }
            } else {
                CllFixtureMetadataTextComparison {
                    status: CllFixtureMetadataAuditStatus::Mismatch,
                    severity: CllFixtureMetadataAuditSeverity::Error,
                    note: format!(
                        "fixture value `{}` does not match any embedded CLL candidate",
                        truncate_for_mismatch(&fixture_normalized)
                    ),
                }
            }
        }
    }
}

/// Compares a fixture's `lojban` text that has a divergence record with the
/// book. The record holds only when the book prints its `book-text` and the
/// fixture's own text is not in the book; the fixture loader has already
/// checked that the two texts differ as the record's reason says. A record
/// that does not hold is a mismatch, so a stale record cannot hide a change.
#[requires(true)]
#[ensures(ret.status == CllFixtureMetadataAuditStatus::KnownDivergence || ret.status == CllFixtureMetadataAuditStatus::Mismatch)]
fn compare_cll_fixture_lojban_divergence(
    fixture_value: Option<&str>,
    divergence: &CllLojbanDivergence,
    cll_values: &[String],
) -> CllFixtureMetadataTextComparison {
    let book = cll_values
        .iter()
        .filter_map(|value| normalized_nonempty_cll_fixture_metadata_text(value))
        .collect::<BTreeSet<_>>();
    let fixture_in_book = fixture_value
        .and_then(normalized_nonempty_cll_fixture_metadata_text)
        .is_some_and(|value| book.contains(&value));
    let book_text_in_book = normalized_nonempty_cll_fixture_metadata_text(&divergence.book_text)
        .is_some_and(|value| book.contains(&value));
    let reason = divergence.reason.as_str();
    if fixture_in_book {
        CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::Mismatch,
            severity: CllFixtureMetadataAuditSeverity::Error,
            note: format!(
                "fixture records a {reason} divergence, but the book prints the fixture's own text"
            ),
        }
    } else if book_text_in_book {
        CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::KnownDivergence,
            severity: CllFixtureMetadataAuditSeverity::Info,
            note: format!(
                "fixture keeps its text on purpose; the book prints `{}` ({reason})",
                divergence.book_text
            ),
        }
    } else {
        CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::Mismatch,
            severity: CllFixtureMetadataAuditSeverity::Error,
            note: format!(
                "fixture records that the book prints `{}` ({reason}), but no embedded CLL candidate matches it",
                divergence.book_text
            ),
        }
    }
}

/// Checks a fixture's record of a former CLL example against the book. The
/// record holds while the book has no example with the former id and no
/// example whose Lojban matches the fixture's text. Otherwise the fixture
/// must point at that example, so the record is a provenance mismatch.
#[requires(true)]
#[ensures(ret.status == CllFixtureMetadataAuditStatus::FormerCllExample || ret.status == CllFixtureMetadataAuditStatus::ProvenanceMismatch)]
#[ensures((ret.status == CllFixtureMetadataAuditStatus::FormerCllExample) == (ret.severity == CllFixtureMetadataAuditSeverity::Info))]
fn compare_cll_fixture_former_example(
    site: &CllSite,
    former: &CllFormerExample,
    fixture_lojban: &str,
) -> CllFixtureMetadataTextComparison {
    if site.examples_by_id.contains_key(&former.id) {
        return CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::ProvenanceMismatch,
            severity: CllFixtureMetadataAuditSeverity::Error,
            note: format!(
                "the book has example `{}` again; point the fixture at it",
                former.id
            ),
        };
    }
    let fixture_text = normalized_nonempty_cll_fixture_metadata_text(fixture_lojban);
    let matching_ids = site
        .examples_by_id
        .iter()
        .filter(|(_, example)| {
            fixture_text.as_ref().is_some_and(|fixture_text| {
                cll_fixture_metadata_field_values(example, CllFixtureMetadataField::Lojban)
                    .iter()
                    .any(|value| {
                        normalized_nonempty_cll_fixture_metadata_text(value).as_ref()
                            == Some(fixture_text)
                    })
            })
        })
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    if matching_ids.is_empty() {
        CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::FormerCllExample,
            severity: CllFixtureMetadataAuditSeverity::Info,
            note: format!(
                "fixture comes from example `{}` of an earlier edition, which the book no longer has",
                former.id
            ),
        }
    } else {
        CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::ProvenanceMismatch,
            severity: CllFixtureMetadataAuditSeverity::Error,
            note: format!(
                "the book prints the fixture's text in example {}; point the fixture at it",
                matching_ids.join(", ")
            ),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn compare_cll_fixture_source_path_text(
    fixture_value: Option<&str>,
    cll_values: &[String],
) -> CllFixtureMetadataTextComparison {
    let comparison = compare_cll_fixture_metadata_text(fixture_value, cll_values);
    if comparison.status != CllFixtureMetadataAuditStatus::Mismatch {
        return comparison;
    }
    let Some(fixture_value) = fixture_value
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return comparison;
    };
    if cll_values
        .iter()
        .any(|cll_value| source_paths_have_same_file_name(fixture_value, cll_value))
    {
        return CllFixtureMetadataTextComparison {
            status: CllFixtureMetadataAuditStatus::Ok,
            severity: CllFixtureMetadataAuditSeverity::Info,
            note: "fixture source path and embedded CLL source path name the same file".to_owned(),
        };
    }
    comparison
}

#[requires(true)]
#[ensures(true)]
fn source_paths_have_same_file_name(left: &str, right: &str) -> bool {
    let Some(left_file_name) = Path::new(left).file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(right_file_name) = Path::new(right).file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    left_file_name == right_file_name
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[requires(provenance.is_cll())]
#[requires(!field.is_empty())]
#[requires(!status.as_str().is_empty())]
#[requires(!severity.as_str().is_empty())]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|row| row.field == field))]
fn cll_fixture_metadata_audit_row(
    fixture: &LoadedTestCase,
    provenance: &Provenance,
    field: &str,
    status: CllFixtureMetadataAuditStatus,
    severity: CllFixtureMetadataAuditSeverity,
    fixture_value: &str,
    cll_values: &[String],
    note: &str,
) -> Result<CllFixtureMetadataAuditRow> {
    let data!(Provenance::Cll {
        chapter,
        appendix,
        section_number,
        example_number,
        example_id,
        ..
    }) = provenance.as_data()
    else {
        bail!("expected CLL provenance")
    };
    Ok(CllFixtureMetadataAuditRow {
        fixture_path: fixture.path.display().to_string(),
        fixture_id: fixture.test_case.id.clone(),
        chapter: chapter
            .map(|chapter| chapter.to_string())
            .unwrap_or_default(),
        appendix: appendix.clone().unwrap_or_default(),
        section_number: section_number.clone().unwrap_or_default(),
        example_number: example_number.clone().unwrap_or_default(),
        example_id: example_id.clone().unwrap_or_default(),
        field: field.to_owned(),
        status: status.as_str().to_owned(),
        severity: severity.as_str().to_owned(),
        fixture_value: fixture_value.to_owned(),
        cll_values_json: serde_json::to_string(cll_values).context("serializing CLL values")?,
        note: note.to_owned(),
    })
}

#[requires(provenance.is_cll())]
#[ensures(!ret.is_empty())]
fn format_cll_fixture_provenance_key(provenance: &Provenance) -> String {
    let data!(Provenance::Cll {
        chapter,
        appendix,
        section_number,
        example_number,
        example_id,
        ..
    }) = provenance.as_data()
    else {
        return String::new();
    };
    let example = example_id
        .as_deref()
        .or(example_number.as_deref())
        .unwrap_or("<missing-example>");
    let division = match (chapter, appendix) {
        (Some(chapter), _) => format!("chapter={chapter}"),
        (None, Some(appendix)) => format!("appendix={appendix}"),
        (None, None) => "division=<missing>".to_owned(),
    };
    let section = section_number.as_deref().unwrap_or("<unnumbered>");
    format!("{division}, section={section}, example={example}")
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_cll_fixture_metadata_audit_csv(
    output: &Path,
    rows: &[CllFixtureMetadataAuditRow],
) -> Result<()> {
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating output directory `{}`", parent.display()))?;
    }
    let mut text = String::new();
    append_cll_fixture_metadata_audit_csv_record(
        &mut text,
        &[
            "fixture_path",
            "fixture_id",
            "chapter",
            "appendix",
            "section_number",
            "example_number",
            "example_id",
            "field",
            "status",
            "severity",
            "fixture_value",
            "cll_values_json",
            "note",
        ],
    );
    for row in rows {
        append_cll_fixture_metadata_audit_csv_record(
            &mut text,
            &[
                &row.fixture_path,
                &row.fixture_id,
                &row.chapter,
                &row.appendix,
                &row.section_number,
                &row.example_number,
                &row.example_id,
                &row.field,
                &row.status,
                &row.severity,
                &row.fixture_value,
                &row.cll_values_json,
                &row.note,
            ],
        );
    }
    fs::write(output, text).with_context(|| format!("writing `{}`", output.display()))
}

#[requires(true)]
#[ensures(output.ends_with('\n'))]
fn append_cll_fixture_metadata_audit_csv_record(output: &mut String, fields: &[&str]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        append_cll_fixture_metadata_audit_csv_field(output, field);
    }
    output.push('\n');
}

#[requires(true)]
#[ensures(true)]
fn append_cll_fixture_metadata_audit_csv_field(output: &mut String, field: &str) {
    if !field.contains(',')
        && !field.contains('"')
        && !field.contains('\n')
        && !field.contains('\r')
    {
        output.push_str(field);
        return;
    }
    output.push('"');
    for ch in field.chars() {
        if ch == '"' {
            output.push('"');
        }
        output.push(ch);
    }
    output.push('"');
}

#[requires(summary.row_count == rows.len())]
#[ensures(true)]
fn print_cll_fixture_metadata_audit_summary(
    summary: &CllFixtureMetadataAuditSummary,
    rows: &[CllFixtureMetadataAuditRow],
) {
    println!(
        "fixtures={}, cll_provenances={}, rows={}",
        summary.selected_fixture_count, summary.cll_provenance_count, summary.row_count
    );
    let mut by_status = BTreeMap::<&str, usize>::new();
    let mut by_severity = BTreeMap::<&str, usize>::new();
    for row in rows {
        *by_status.entry(&row.status).or_default() += 1;
        *by_severity.entry(&row.severity).or_default() += 1;
    }
    println!("status counts:");
    for (status, count) in by_status {
        println!("  {status}={count}");
    }
    println!("severity counts:");
    for (severity, count) in by_severity {
        println!("  {severity}={count}");
    }
}

#[requires(true)]
#[ensures(true)]
fn refs_v0_parity(args: RefsV0ParityArgs) -> Result<()> {
    let text = fs::read_to_string(&args.input)
        .with_context(|| format!("reading `{}`", args.input.display()))?;
    let export = serde_json::from_str::<V0RefsExport>(&text)
        .with_context(|| format!("parsing `{}`", args.input.display()))?;
    let mut failures = ParityFailures::default();
    let mut checked = 0usize;
    let mut skipped = 0usize;
    for case in &export.cases {
        let Some(refs) = &case.syntax_refs else {
            skipped += 1;
            continue;
        };
        if !refs.has_facts() {
            skipped += 1;
            continue;
        }
        if v0_refs_case_is_outside_syntax_ref_gate(case) {
            skipped += 1;
            continue;
        }
        checked += 1;
        if checked == 1 || checked.is_multiple_of(100) {
            eprintln!(
                "refs-v0-parity: checked {checked} case(s), current {}",
                case.id
            );
        }
        match v1_reference_projection_for_v0_case(case) {
            Ok(projection) => {
                compare_v0_reference_facts(case, refs, &projection, &mut failures);
            }
            Err(error) => failures.push(format!("{}: {error}", case.id)),
        }
        trim_fixture_worker_heap();
    }
    println!(
        "v0 refs parity: schema={}, checked={}, skipped={}, failures={}",
        export.schema_version, checked, skipped, failures.count
    );
    if failures.count > 0 {
        let sample = failures.samples.join("\n");
        bail!("v0 refs parity failed:\n{sample}");
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn v0_refs_case_is_outside_syntax_ref_gate(case: &V0RefsCase) -> bool {
    // The disposable gate is intentionally limited to curated CLL examples.
    // The free-form corpus and muplis chapter-18 corpus include parser
    // divergences and v0 higher-order Lean-semantic facts that are outside the
    // SyntaxRef-style syntax-tree reference overlay validated here.
    !case.id.starts_with("cll.")
}

const V0_PARITY_FAILURE_SAMPLE_LIMIT: usize = 50;

#[derive(Debug, Default)]
#[invariant(true)]
struct ParityFailures {
    count: usize,
    samples: Vec<String>,
}

impl ParityFailures {
    #[requires(!message.is_empty())]
    #[ensures(self.count == old(self.count) + 1)]
    fn push(&mut self, message: String) {
        self.count += 1;
        if self.samples.len() < V0_PARITY_FAILURE_SAMPLE_LIMIT {
            self.samples.push(message);
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
struct V0RefsExport {
    #[serde(rename = "schema-version")]
    schema_version: u16,
    cases: Vec<V0RefsCase>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
struct V0RefsCase {
    id: String,
    lojban: String,

    #[serde(default)]
    #[serde(rename = "provenance")]
    _provenance: Vec<serde_json::Value>,
    #[serde(default)]
    dialect: Option<String>,
    #[serde(default, rename = "syntax-refs")]
    syntax_refs: Option<V0SyntaxRefs>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
struct V0SyntaxRefs {
    #[serde(default, rename = "argument-assignments")]
    sumti_assignments: Vec<V0SumtiAssignmentFact>,
    #[serde(default, rename = "relation-places")]
    selbri_places: Vec<V0SelbriPlaceFact>,
    #[serde(default, rename = "pro-argument-targets")]
    pro_argument_targets: Vec<V0LabelledSpan>,
    #[serde(default, rename = "pro-argument-sources")]
    pro_argument_sources: Vec<V0LabelledSpan>,
    #[serde(default, rename = "pro-predicate-targets")]
    pro_predicate_targets: Vec<V0LabelledSpan>,
    #[serde(default, rename = "pro-predicate-sources")]
    pro_predicate_sources: Vec<V0LabelledSpan>,
    #[serde(default, rename = "pro-relation-targets")]
    pro_relation_targets: Vec<V0LabelledSpan>,
    #[serde(default, rename = "pro-relation-sources")]
    pro_relation_sources: Vec<V0LabelledSpan>,
    #[serde(default, rename = "pro-utterance-targets")]
    pro_utterance_targets: Vec<V0LabelledSpan>,
}

impl V0SyntaxRefs {
    #[requires(true)]
    #[ensures(true)]
    fn has_facts(&self) -> bool {
        !self.sumti_assignments.is_empty()
            || !self.selbri_places.is_empty()
            || !self.pro_argument_targets.is_empty()
            || !self.pro_argument_sources.is_empty()
            || !self.pro_predicate_targets.is_empty()
            || !self.pro_predicate_sources.is_empty()
            || !self.pro_relation_targets.is_empty()
            || !self.pro_relation_sources.is_empty()
            || !self.pro_utterance_targets.is_empty()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
struct V0SumtiAssignmentFact {
    argument: FixtureSpanKey,
    relation: Option<FixtureSpanKey>,
    #[serde(rename = "place-index")]
    place_index: Option<u8>,

    #[serde(rename = "label")]
    _label: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
struct V0SelbriPlaceFact {
    relation: FixtureSpanKey,
    place: u8,
    argument: FixtureSpanKey,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
struct V0LabelledSpan {
    node: FixtureSpanKey,
    label: String,
}

#[requires(!case.lojban.is_empty())]
#[ensures(true)]
fn v1_reference_projection_for_v0_case(case: &V0RefsCase) -> Result<ReferenceFixtureProjection> {
    let dialect = match &case.dialect {
        Some(formula) => jbotci_dialect::parse_dialect_definition(formula)
            .map_err(|error| anyhow::anyhow!("invalid dialect `{formula}`: {}", error.message()))?,
        None => jbotci_dialect::DialectDefinition::baseline(),
    };
    let morphology_options = fixtures::fixture_morphology_options(&case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(
        &case.lojban,
        &morphology_options,
        Some(SourceId("<v0-refs>".to_owned())),
    )
    .with_context(|| format!("{}: morphology failed", case.id))?;
    let parsed = parse_syntax_tree_with_source_and_options(&words, &case.lojban, &syntax_options)
        .with_context(|| format!("{}: syntax failed", case.id))?;
    let analysis = analyze_generated_references(
        &parsed.parse_tree,
        parsed.features,
        &jbotci_interrupt::CancellationToken::never(),
    )
    .with_context(|| format!("{}: reference analysis failed", case.id))?;
    Ok(analysis.fixture_projection())
}

#[requires(true)]
#[ensures(true)]
fn compare_v0_reference_facts(
    case: &V0RefsCase,
    refs: &V0SyntaxRefs,
    projection: &ReferenceFixtureProjection,
    failures: &mut ParityFailures,
) {
    for assignment in &refs.sumti_assignments {
        if !projection_contains_v0_assignment(projection, assignment) {
            failures.push(format!(
                "{}: missing argument assignment argument={:?} relation={:?} place={:?}",
                case.id, assignment.argument, assignment.relation, assignment.place_index
            ));
        }
    }
    for relation_place in &refs.selbri_places {
        if !projection_contains_v0_relation_place(projection, relation_place) {
            failures.push(format!(
                "{}: missing relation place relation={:?} place={} argument={:?}",
                case.id, relation_place.relation, relation_place.place, relation_place.argument
            ));
        }
    }
    compare_labelled_reference_pairs(
        case,
        "pro-argument",
        &refs.pro_argument_sources,
        &combined_argument_targets(refs),
        projection,
        failures,
    );
    compare_labelled_reference_pairs(
        case,
        "pro-predicate",
        &refs.pro_predicate_sources,
        &refs.pro_predicate_targets,
        projection,
        failures,
    );
    compare_labelled_reference_pairs(
        case,
        "pro-relation",
        &refs.pro_relation_sources,
        &refs.pro_relation_targets,
        projection,
        failures,
    );
}

#[requires(true)]
#[ensures(true)]
fn combined_argument_targets(refs: &V0SyntaxRefs) -> Vec<V0LabelledSpan> {
    let mut targets = refs.pro_argument_targets.clone();
    targets.extend(refs.pro_utterance_targets.clone());
    targets
}

#[requires(true)]
#[ensures(true)]
fn projection_contains_v0_assignment(
    projection: &ReferenceFixtureProjection,
    expected: &V0SumtiAssignmentFact,
) -> bool {
    projection.assignments.iter().any(|actual| {
        (actual.sumti == expected.argument
            || assignment_argument_references(projection, actual, &expected.argument))
            && expected
                .relation
                .as_ref()
                .is_none_or(|relation| assignment_matches_relation(actual, relation))
            && expected
                .place_index
                .is_none_or(|place| assignment_reaches_numbered_place(projection, actual, place))
    })
}

#[requires(true)]
#[ensures(true)]
fn assignment_argument_references(
    projection: &ReferenceFixtureProjection,
    assignment: &jbotci_semantics::references::FixtureSumtiAssignment,
    expected_argument: &FixtureSpanKey,
) -> bool {
    projection.references.iter().any(|edge| {
        edge.source == assignment.sumti
            && reference_target_contains(&edge.target, expected_argument)
    })
}

#[requires(true)]
#[ensures(true)]
fn projection_contains_v0_relation_place(
    projection: &ReferenceFixtureProjection,
    expected: &V0SelbriPlaceFact,
) -> bool {
    projection.assignments.iter().any(|actual| {
        actual.sumti == expected.argument
            && assignment_matches_relation(actual, &expected.relation)
            && assignment_reaches_numbered_place(projection, actual, expected.place)
    })
}

#[requires(true)]
#[ensures(true)]
fn assignment_matches_relation(
    assignment: &jbotci_semantics::references::FixtureSumtiAssignment,
    relation: &FixtureSpanKey,
) -> bool {
    assignment.selbri.as_ref() == Some(relation)
        || assignment.tanru_unit.as_ref() == Some(relation)
        || assignment.frame_node == *relation
        || assignment
            .selbri
            .as_ref()
            .is_some_and(|actual| span_is_suffix_of(actual, relation))
        || assignment
            .tanru_unit
            .as_ref()
            .is_some_and(|actual| span_is_suffix_of(actual, relation))
        || span_is_suffix_of(&assignment.frame_node, relation)
}

#[requires(true)]
#[ensures(true)]
fn span_is_suffix_of(actual: &FixtureSpanKey, expected: &FixtureSpanKey) -> bool {
    actual.offset >= expected.offset
        && actual.offset + actual.length == expected.offset + expected.length
        && actual.length < expected.length
}

#[requires(true)]
#[ensures(true)]
fn assignment_reaches_numbered_place(
    projection: &ReferenceFixtureProjection,
    assignment: &jbotci_semantics::references::FixtureSumtiAssignment,
    place: u8,
) -> bool {
    let mut visited = Vec::new();
    slot_reaches_numbered_place(
        projection,
        assignment.frame,
        &assignment.slot,
        place,
        &mut visited,
    )
}

#[requires(true)]
#[ensures(true)]
fn slot_reaches_numbered_place(
    projection: &ReferenceFixtureProjection,
    frame: usize,
    slot: &FixturePlaceSlot,
    place: u8,
    visited: &mut Vec<(usize, FixturePlaceSlot)>,
) -> bool {
    if *slot == (FixturePlaceSlot::Numbered { place }) {
        return true;
    }
    let visit_key = (frame, slot.clone());
    if visited.contains(&visit_key) {
        return false;
    }
    visited.push(visit_key);
    let Some(frame_data) = projection
        .frames
        .iter()
        .find(|candidate| candidate.index == frame)
    else {
        return false;
    };
    match &frame_data.propagation {
        jbotci_semantics::references::FixturePlaceFramePropagation::None => false,
        jbotci_semantics::references::FixturePlaceFramePropagation::Forward { inner } => {
            slot_reaches_numbered_place(projection, *inner, slot, place, visited)
        }
        jbotci_semantics::references::FixturePlaceFramePropagation::Conversion {
            inner,
            converted_place,
        } => {
            let converted = convert_fixture_slot(slot.clone(), *converted_place);
            slot_reaches_numbered_place(projection, *inner, &converted, place, visited)
        }
        jbotci_semantics::references::FixturePlaceFramePropagation::Jai { inner } => match slot {
            FixturePlaceSlot::Fai => slot_reaches_numbered_place(
                projection,
                *inner,
                &FixturePlaceSlot::Numbered { place: 1 },
                place,
                visited,
            ),
            FixturePlaceSlot::Numbered { place: slot_place } if *slot_place > 1 => {
                slot_reaches_numbered_place(projection, *inner, slot, place, visited)
            }
            FixturePlaceSlot::Numbered { .. }
            | FixturePlaceSlot::Modal { .. }
            | FixturePlaceSlot::PlaceQuestion => false,
        },
        jbotci_semantics::references::FixturePlaceFramePropagation::ConnectiveBranches {
            branches,
        } => branches
            .iter()
            .any(|branch| slot_reaches_numbered_place(projection, *branch, slot, place, visited)),
        jbotci_semantics::references::FixturePlaceFramePropagation::Compound {
            head,
            modifiers,
        } => {
            slot_reaches_numbered_place(projection, *head, slot, place, visited)
                || (matches!(slot, FixturePlaceSlot::Numbered { place: 1 })
                    && modifiers.iter().any(|modifier| {
                        slot_reaches_numbered_place(projection, *modifier, slot, place, visited)
                    }))
        }
        jbotci_semantics::references::FixturePlaceFramePropagation::Co { leading, trailing } => {
            slot_reaches_numbered_place(projection, *trailing, slot, place, visited)
                || (matches!(slot, FixturePlaceSlot::Numbered { place: 1 })
                    && slot_reaches_numbered_place(projection, *leading, slot, place, visited))
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn convert_fixture_slot(slot: FixturePlaceSlot, converted_place: u8) -> FixturePlaceSlot {
    match slot {
        FixturePlaceSlot::Numbered { place: 1 } => FixturePlaceSlot::Numbered {
            place: converted_place,
        },
        FixturePlaceSlot::Numbered { place } if place == converted_place => {
            FixturePlaceSlot::Numbered { place: 1 }
        }
        other => other,
    }
}

#[requires(!label.is_empty())]
#[ensures(true)]
fn compare_labelled_reference_pairs(
    case: &V0RefsCase,
    label: &str,
    sources: &[V0LabelledSpan],
    targets: &[V0LabelledSpan],
    projection: &ReferenceFixtureProjection,
    failures: &mut ParityFailures,
) {
    let targets_by_label = targets_by_label(targets);
    for source in sources {
        let Some(targets) = targets_by_label.get(&source.label) else {
            failures.push(format!(
                "{}: v0 {label} source {:?} label `{}` has no exported target",
                case.id, source.node, source.label
            ));
            continue;
        };
        if !targets.iter().any(|target| {
            projection_contains_reference_edge(projection, &source.node, &target.node)
        }) {
            failures.push(format!(
                "{}: missing {label} reference source={:?} label=`{}` targets={:?}",
                case.id, source.node, source.label, targets
            ));
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn targets_by_label(targets: &[V0LabelledSpan]) -> BTreeMap<String, Vec<V0LabelledSpan>> {
    let mut grouped = BTreeMap::new();
    for target in targets {
        grouped
            .entry(target.label.clone())
            .or_insert_with(Vec::new)
            .push(target.clone());
    }
    grouped
}

#[requires(true)]
#[ensures(true)]
fn projection_contains_reference_edge(
    projection: &ReferenceFixtureProjection,
    source: &FixtureSpanKey,
    target: &FixtureSpanKey,
) -> bool {
    projection
        .references
        .iter()
        .any(|edge| edge.source == *source && reference_target_contains(&edge.target, target))
}

#[requires(true)]
#[ensures(true)]
fn reference_target_contains(target: &FixtureReferenceTarget, expected: &FixtureSpanKey) -> bool {
    match target {
        FixtureReferenceTarget::ResolvedNode { node } => node == expected,
        FixtureReferenceTarget::ResolvedFrame { frame_node, .. } => frame_node == expected,
        FixtureReferenceTarget::AmbiguousNodes { nodes } => {
            nodes.iter().any(|node| node == expected)
        }
        FixtureReferenceTarget::Unresolved { .. } | FixtureReferenceTarget::Vague { .. } => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn fixture_rewrite(args: FixtureRewriteArgs) -> Result<()> {
    fixture_rewrite_inner(args)
}

#[requires(true)]
#[ensures(true)]
fn fixture_rewrite_inner(args: FixtureRewriteArgs) -> Result<()> {
    if args.syntax_failure_diagnostics_only
        && (args.migrate_morphology_diagnostics
            || args.rederive_morphology_status
            || args.add_semantics_refs
            || args.syntax_only
            || args.gentufa_output_only
            || args.only_semantics_refs)
    {
        bail!(
            "`--syntax-failure-diagnostics-only` cannot be combined with other fixture rewrite modes"
        );
    }
    if args.syntax_only
        && (args.migrate_morphology_diagnostics
            || args.rederive_morphology_status
            || args.add_semantics_refs
            || args.gentufa_output_only
            || args.only_semantics_refs)
    {
        bail!("`--syntax-only` cannot be combined with other fixture rewrite modes");
    }
    if args.gentufa_output_only
        && (args.migrate_morphology_diagnostics
            || args.rederive_morphology_status
            || args.add_semantics_refs
            || args.only_semantics_refs)
    {
        bail!("`--gentufa-output-only` cannot be combined with other fixture rewrite modes");
    }
    if args.rederive_morphology_status
        && (args.migrate_morphology_diagnostics
            || args.add_semantics_refs
            || args.only_semantics_refs)
    {
        bail!("`--rederive-morphology-status` cannot be combined with other fixture rewrite modes");
    }
    if args.rederive_morphology_status && !args.chunk_worker {
        ensure_clean_git_tree_for_fixture_rederive()?;
    }
    if args.chunk_worker {
        let summary = fixture_rewrite_paths(
            args.paths,
            false,
            args.dry_run,
            args.migrate_morphology_diagnostics,
            args.rederive_morphology_status,
            args.add_semantics_refs,
            args.syntax_failure_diagnostics_only,
            args.syntax_only,
            args.gentufa_output_only,
            args.only_semantics_refs,
        )?;
        print_fixture_rewrite_summary(&summary);
        return Ok(());
    }
    if !args.paths.is_empty() {
        let summary = fixture_rewrite_paths(
            args.paths,
            true,
            args.dry_run,
            args.migrate_morphology_diagnostics,
            args.rederive_morphology_status,
            args.add_semantics_refs,
            args.syntax_failure_diagnostics_only,
            args.syntax_only,
            args.gentufa_output_only,
            args.only_semantics_refs,
        )?;
        print_fixture_rewrite_report(&summary, args.dry_run);
        ensure_fixture_rewrite_supported(&summary)?;
        return Ok(());
    }
    fixture_rewrite_subprocess_chunks(
        args.roots,
        args.dry_run,
        args.migrate_morphology_diagnostics,
        args.rederive_morphology_status,
        args.add_semantics_refs,
        args.syntax_failure_diagnostics_only,
        args.syntax_only,
        args.gentufa_output_only,
        args.only_semantics_refs,
    )
}

#[requires(true)]
#[ensures(true)]
fn ensure_clean_git_tree_for_fixture_rederive() -> Result<()> {
    let output = ProcessCommand::new("git")
        .arg("status")
        .arg("--porcelain")
        .output()
        .context("checking git worktree status before rederiving morphology status")?;
    if !output.status.success() {
        bail!(
            "could not check git worktree status before rederiving morphology status: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let status = String::from_utf8_lossy(&output.stdout);
    if !status.trim().is_empty() {
        bail!(
            "`fixture-rewrite --rederive-morphology-status` requires a clean git tree; dirty entries:\n{}",
            status.trim_end()
        );
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn fixture_rewrite_subprocess_chunks(
    roots: Vec<PathBuf>,
    dry_run: bool,
    migrate_morphology_diagnostics: bool,
    rederive_morphology_status: bool,
    add_semantics_refs: bool,
    syntax_failure_diagnostics_only: bool,
    syntax_only: bool,
    gentufa_output_only: bool,
    only_semantics_refs: bool,
) -> Result<()> {
    let mut paths = Vec::new();
    for root in &roots {
        paths.extend(
            fixture_paths(root)
                .with_context(|| format!("listing fixtures under `{}`", root.display()))?,
        );
    }
    let total = paths.len();
    let exe = std::env::current_exe().context("resolving xtask executable")?;
    let mut summary = RewriteSummary::default();
    for chunk in paths.chunks(FIXTURE_REWRITE_SUBPROCESS_CHUNK_SIZE) {
        let output = fixture_rewrite_chunk_output(
            &exe,
            chunk,
            dry_run,
            migrate_morphology_diagnostics,
            rederive_morphology_status,
            add_semantics_refs,
            syntax_failure_diagnostics_only,
            syntax_only,
            gentufa_output_only,
            only_semantics_refs,
        )?;
        if !output.stderr.is_empty() {
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            bail!(
                "fixture-rewrite worker failed with status {}; stdout: {}",
                output.status,
                stdout.trim()
            );
        }
        let chunk_summary = parse_fixture_rewrite_summary(&stdout)?;
        summary.merge(chunk_summary);
        if total > 0 && should_report_fixture_rewrite_progress(summary.processed, total) {
            eprintln!(
                "fixture-rewrite: {}/{} processed, {} changed",
                summary.processed, total, summary.rewritten
            );
        }
    }
    print_fixture_rewrite_report(&summary, dry_run);
    ensure_fixture_rewrite_supported(&summary)?;
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|output| !output.stdout.is_empty() || !output.status.success()))]
fn fixture_rewrite_chunk_output(
    exe: &Path,
    chunk: &[PathBuf],
    dry_run: bool,
    migrate_morphology_diagnostics: bool,
    rederive_morphology_status: bool,
    add_semantics_refs: bool,
    syntax_failure_diagnostics_only: bool,
    syntax_only: bool,
    gentufa_output_only: bool,
    only_semantics_refs: bool,
) -> Result<std::process::Output> {
    let mut command = ProcessCommand::new(exe);
    command.arg("fixture-rewrite").arg("--chunk-worker");
    if dry_run {
        command.arg("--dry-run");
    }
    if migrate_morphology_diagnostics {
        command.arg("--migrate-morphology-diagnostics");
    }
    if rederive_morphology_status {
        command.arg("--rederive-morphology-status");
    }
    if add_semantics_refs {
        command.arg("--add-semantics-refs");
    }
    if syntax_failure_diagnostics_only {
        command.arg("--syntax-failure-diagnostics-only");
    }
    if syntax_only {
        command.arg("--syntax-only");
    }
    if gentufa_output_only {
        command.arg("--gentufa-output-only");
    }
    if only_semantics_refs {
        command.arg("--only-semantics-refs");
    }
    for path in chunk {
        command.arg("--path").arg(path);
    }
    command.output().context("running fixture-rewrite worker")
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|summary| summary.processed >= summary.rewritten))]
fn parse_fixture_rewrite_summary(stdout: &str) -> Result<RewriteSummary> {
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .ok_or_else(|| anyhow::anyhow!("fixture-rewrite worker did not print a summary"))?;
    let summary: FixtureRewriteSummaryLine =
        serde_json::from_str(line).context("parsing fixture-rewrite worker JSON summary")?;
    if summary.fixtures < summary.rewritten {
        bail!(
            "fixture-rewrite worker JSON summary has rewritten={} greater than fixtures={}",
            summary.rewritten,
            summary.fixtures
        );
    }
    Ok(summary.into_summary())
}

#[invariant(true)]
#[derive(Debug, Default, Clone)]
struct RewriteSummary {
    processed: usize,
    rewritten: usize,
    facet_coverage: BTreeMap<Facet, FacetRewriteCoverage>,
}

impl RewriteSummary {
    #[requires(other.processed >= other.rewritten)]
    #[ensures(self.processed >= self.rewritten)]
    fn merge(&mut self, other: Self) {
        self.processed += other.processed;
        self.rewritten += other.rewritten;
        for (facet, coverage) in other.facet_coverage {
            self.facet_coverage
                .entry(facet)
                .or_default()
                .merge(coverage);
        }
    }
}

#[invariant(true)]
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FacetRewriteCoverage {
    present: usize,
    absent: usize,
    verified: usize,
    rewritten: usize,
    xfailed: usize,
    skipped: usize,
    unsupported: usize,
}

impl FacetRewriteCoverage {
    #[requires(true)]
    #[ensures(self.present == self.verified + self.rewritten + self.xfailed + self.skipped + self.unsupported)]
    fn merge(&mut self, other: Self) {
        self.present += other.present;
        self.absent += other.absent;
        self.verified += other.verified;
        self.rewritten += other.rewritten;
        self.xfailed += other.xfailed;
        self.skipped += other.skipped;
        self.unsupported += other.unsupported;
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureRewriteSummaryLine {
    fixtures: usize,
    rewritten: usize,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    facet_coverage: BTreeMap<Facet, FacetRewriteCoverage>,
}

impl FixtureRewriteSummaryLine {
    #[requires(summary.processed >= summary.rewritten)]
    #[ensures(ret.fixtures == summary.processed)]
    fn from_summary(summary: &RewriteSummary) -> Self {
        Self {
            fixtures: summary.processed,
            rewritten: summary.rewritten,
            facet_coverage: summary.facet_coverage.clone(),
        }
    }

    #[requires(true)]
    #[ensures(ret.processed == self.fixtures)]
    fn into_summary(self) -> RewriteSummary {
        RewriteSummary {
            processed: self.fixtures,
            rewritten: self.rewritten,
            facet_coverage: self.facet_coverage,
        }
    }
}

#[requires(summary.processed >= summary.rewritten)]
#[ensures(true)]
fn print_fixture_rewrite_summary(summary: &RewriteSummary) {
    let line = FixtureRewriteSummaryLine::from_summary(summary);
    println!(
        "{}",
        serde_json::to_string(&line).expect("serializing fixture-rewrite summary cannot fail")
    );
}

#[requires(summary.processed >= summary.rewritten)]
#[ensures(true)]
fn print_fixture_rewrite_report(summary: &RewriteSummary, dry_run: bool) {
    let action = if dry_run { "would rewrite" } else { "rewrote" };
    println!("{action} {} fixture(s)", summary.rewritten);
    if summary.facet_coverage.is_empty() {
        println!("facet coverage: not collected for this specialized rewrite mode");
        return;
    }
    println!("facet coverage:");
    for facet in Facet::all() {
        let coverage = summary
            .facet_coverage
            .get(facet)
            .copied()
            .unwrap_or_default();
        println!(
            "  {facet}: present={} absent={} verified={} rewritten={} xfailed={} skipped={} unsupported={}",
            coverage.present,
            coverage.absent,
            coverage.verified,
            coverage.rewritten,
            coverage.xfailed,
            coverage.skipped,
            coverage.unsupported,
        );
    }
}

#[requires(summary.processed >= summary.rewritten)]
#[ensures(ret.is_ok() == summary.facet_coverage.values().all(|coverage| coverage.unsupported == 0))]
fn ensure_fixture_rewrite_supported(summary: &RewriteSummary) -> Result<()> {
    let unsupported = summary
        .facet_coverage
        .values()
        .map(|coverage| coverage.unsupported)
        .sum::<usize>();
    if unsupported > 0 {
        bail!("fixture regeneration left {unsupported} unsupported facet(s)");
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|summary| summary.processed >= summary.rewritten))]
fn fixture_rewrite_paths(
    paths: Vec<PathBuf>,
    report_progress: bool,
    dry_run: bool,
    migrate_morphology_diagnostics: bool,
    rederive_morphology_status: bool,
    add_semantics_refs: bool,
    syntax_failure_diagnostics_only: bool,
    syntax_only: bool,
    gentufa_output_only: bool,
    only_semantics_refs: bool,
) -> Result<RewriteSummary> {
    let mut summary = RewriteSummary::default();
    let total = paths.len();
    for (index, path) in paths.into_iter().enumerate() {
        let processed = index + 1;
        if report_progress && total > 0 && should_report_fixture_rewrite_progress(processed, total)
        {
            eprintln!(
                "fixture-rewrite: {processed}/{total} processed, {} changed",
                summary.rewritten
            );
        }
        let before = fs::read_to_string(&path)
            .with_context(|| format!("reading fixture `{}`", path.display()))?;
        let mut fixture = load_fixture_path(&path)
            .with_context(|| format!("loading fixture `{}`", path.display()))?;
        if syntax_failure_diagnostics_only {
            if let Some(after) = refresh_syntax_failure_diagnostics_text(&fixture, &before)
                .with_context(|| {
                    format!(
                        "refreshing syntax diagnostics in fixture `{}`",
                        path.display()
                    )
                })?
            {
                if !dry_run {
                    fs::write(&path, after)
                        .with_context(|| format!("rewriting fixture `{}`", path.display()))?;
                }
                summary.rewritten += 1;
            }
            continue;
        } else if gentufa_output_only {
            if let Some(after) = refresh_gentufa_output_expectations_text(&fixture, &before)
                .with_context(|| {
                    format!("refreshing gentufa output fixture `{}`", path.display())
                })?
            {
                if !dry_run {
                    fs::write(&path, after)
                        .with_context(|| format!("rewriting fixture `{}`", path.display()))?;
                }
                summary.rewritten += 1;
            }
            continue;
        } else if syntax_only {
            let original_test_case = fixture.test_case.clone();
            refresh_syntax_expectations_only(&mut fixture)
                .with_context(|| format!("refreshing syntax fixture `{}`", path.display()))?;
            if fixture.test_case == original_test_case {
                continue;
            }
        } else if migrate_morphology_diagnostics {
            let original_test_case = fixture.test_case.clone();
            migrate_legacy_morphology_diagnostics(&mut fixture).with_context(|| {
                format!(
                    "migrating morphology diagnostics in fixture `{}`",
                    path.display()
                )
            })?;
            if fixture.test_case == original_test_case {
                continue;
            }
        } else if rederive_morphology_status {
            let original_test_case = fixture.test_case.clone();
            rederive_morphology_status_expectation(&mut fixture, &path).with_context(|| {
                format!(
                    "rederiving morphology status in fixture `{}`",
                    path.display()
                )
            })?;
            if fixture.test_case == original_test_case {
                continue;
            }
        } else if add_semantics_refs || only_semantics_refs {
            let original_test_case = fixture.test_case.clone();
            refresh_fixture_expectations(&mut fixture, add_semantics_refs, only_semantics_refs)
                .with_context(|| format!("refreshing fixture `{}`", path.display()))?;
            if fixture.test_case == original_test_case {
                continue;
            }
        } else {
            let changed = refresh_available_fixture_facets(&mut fixture, &mut summary)
                .with_context(|| format!("refreshing fixture `{}`", path.display()))?;
            if !changed {
                continue;
            }
        }
        if dry_run {
            eprintln!("fixture-rewrite: would rewrite {}", path.display());
        } else {
            write_fixture_file(&path, &fixture.test_case)
                .with_context(|| format!("rewriting fixture `{}`", path.display()))?;
        }
        summary.rewritten += 1;
    }
    summary.processed = total;
    Ok(summary)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_err() || summary.facet_coverage.values().all(|coverage| coverage.present == coverage.verified + coverage.rewritten + coverage.xfailed + coverage.skipped + coverage.unsupported))]
fn refresh_available_fixture_facets(
    fixture: &mut LoadedTestCase,
    summary: &mut RewriteSummary,
) -> Result<bool> {
    let available = fixture.test_case.available_facets();
    let backend = RuntimeFixtureBackend;
    let mut changed = false;
    for facet in Facet::all() {
        if !available.contains(facet) {
            summary.facet_coverage.entry(*facet).or_default().absent += 1;
            continue;
        }

        let initial = backend.run(fixture, *facet);
        match initial.status {
            fixtures::FacetStatus::Passed => {
                let coverage = summary.facet_coverage.entry(*facet).or_default();
                coverage.present += 1;
                coverage.verified += 1;
            }
            fixtures::FacetStatus::Xfailed => {
                let coverage = summary.facet_coverage.entry(*facet).or_default();
                coverage.present += 1;
                coverage.xfailed += 1;
            }
            fixtures::FacetStatus::Skipped => {
                let coverage = summary.facet_coverage.entry(*facet).or_default();
                coverage.present += 1;
                coverage.skipped += 1;
            }
            fixtures::FacetStatus::Failed => {
                // The fixture-test backend is the authority on both facet selection and runtime
                // behavior. A regeneration adapter may propose a replacement, but the tool only
                // accepts it after this exact backend verifies the replacement.
                let original_test_case = fixture.test_case.clone();
                let refresh_result = regenerate_fixture_facet(fixture, *facet);
                let regenerated = refresh_result.is_ok()
                    && matches!(
                        backend.run(fixture, *facet).status,
                        fixtures::FacetStatus::Passed | fixtures::FacetStatus::Xfailed
                    );
                let coverage = summary.facet_coverage.entry(*facet).or_default();
                coverage.present += 1;
                if regenerated {
                    coverage.rewritten += 1;
                    changed = true;
                } else {
                    fixture.test_case = original_test_case;
                    coverage.unsupported += 1;
                    let reason = refresh_result.err().unwrap_or_else(|| {
                        "regenerated value still fails the fixture-test path".to_owned()
                    });
                    eprintln!(
                        "fixture-rewrite: unsupported facet {} for {}: {}; fixture-test failure: {}",
                        facet,
                        fixture.path.display(),
                        reason,
                        initial.message.as_deref().unwrap_or("unknown failure"),
                    );
                }
            }
        }
    }
    Ok(changed)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn regenerate_fixture_facet(
    fixture: &mut LoadedTestCase,
    facet: Facet,
) -> std::result::Result<(), String> {
    match facet {
        Facet::Morphology => regenerate_morphology_fixture(fixture),
        Facet::Jvozba => regenerate_jvozba_fixture(fixture),
        Facet::Syntax => regenerate_syntax_fixture(fixture),
        Facet::SemanticsRefs => {
            let result = semantics_refs_fixture_result(fixture);
            record_semantics_refs_expectation(&mut fixture.test_case.expectations, result);
            Ok(())
        }
        Facet::VlaseiBrackets => {
            regenerate_vlasei_brackets_fixture(fixture, LojbanOrthography::Latin)
        }
        Facet::VlaseiBracketsCyrillic => {
            regenerate_vlasei_brackets_fixture(fixture, LojbanOrthography::Cyrillic)
        }
        Facet::VlaseiBracketsZbalermorna => {
            regenerate_vlasei_brackets_fixture(fixture, LojbanOrthography::Zbalermorna)
        }
        Facet::VlaseiTree => {
            let actual = render_vlasei_tree_fixture(fixture)?;
            let expectation = fixture
                .test_case
                .expectations
                .output
                .as_mut()
                .and_then(|output| output.vlasei.as_mut())
                .and_then(|output| output.tree.as_mut())
                .ok_or_else(|| "fixture has no vlasei tree expectation".to_owned())?;
            refresh_existing_text_expectation(expectation, actual);
            Ok(())
        }
        Facet::VlaseiJson => {
            let actual = render_vlasei_json_fixture(fixture)?;
            let expectation = fixture
                .test_case
                .expectations
                .output
                .as_mut()
                .and_then(|output| output.vlasei.as_mut())
                .and_then(|output| output.json.as_mut())
                .ok_or_else(|| "fixture has no vlasei JSON expectation".to_owned())?;
            refresh_existing_text_expectation(expectation, actual);
            Ok(())
        }
        Facet::GentufaBrackets => {
            let actual = render_gentufa_brackets_fixture(fixture, false)?;
            regenerate_gentufa_text_fixture(fixture, facet, actual)
        }
        Facet::GentufaTree => {
            let actual = render_gentufa_tree_fixture(fixture, false)?;
            regenerate_gentufa_text_fixture(fixture, facet, actual)
        }
        Facet::GentufaJson => {
            let actual = render_gentufa_json_fixture(fixture, false)?;
            regenerate_gentufa_text_fixture(fixture, facet, actual)
        }
        Facet::GentufaBracketsShowElided => {
            let actual = render_gentufa_brackets_fixture(fixture, true)?;
            regenerate_gentufa_text_fixture(fixture, facet, actual)
        }
        Facet::GentufaTreeShowElided => {
            let actual = render_gentufa_tree_fixture(fixture, true)?;
            regenerate_gentufa_text_fixture(fixture, facet, actual)
        }
        Facet::GentufaJsonShowElided => {
            let actual = render_gentufa_json_fixture(fixture, true)?;
            regenerate_gentufa_text_fixture(fixture, facet, actual)
        }
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn regenerate_morphology_fixture(fixture: &mut LoadedTestCase) -> std::result::Result<(), String> {
    let dialect = fixture
        .test_case
        .dialect_definition()
        .map_err(|error| format!("dialect error: {error}"))?;
    let options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
        .map_err(|error| error.to_string())?;
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .into_data();
    let had_raw = fixture
        .test_case
        .expectations
        .morphology
        .as_ref()
        .and_then(|expectation| expectation.raw.as_ref())
        .is_some();
    let checks_diagnostics = fixture
        .test_case
        .expectations
        .morphology
        .as_ref()
        .is_some_and(|expectation| expectation.diagnostics.is_some());
    let recovered_configuration = fixture
        .test_case
        .expectations
        .morphology
        .as_ref()
        .and_then(|expectation| expectation.recovered.as_ref())
        .map(|recovered| {
            (
                recovered.max_errors,
                recovered.raw.clone(),
                recovered.tree.clone(),
            )
        });
    let (status, raw, diagnostics) = match attempt.result {
        Ok(words) => {
            let raw = (had_raw || !checks_diagnostics).then(|| format_debug_value(&words));
            let diagnostics = checks_diagnostics.then(|| {
                morphology_warning_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &attempt.warnings,
                )
            });
            (ExpectationStatus::Success, raw, diagnostics)
        }
        Err(error) => {
            let diagnostics = checks_diagnostics.then(|| {
                morphology_error_diagnostic_expectation_items(&fixture.test_case.lojban, &error)
            });
            (ExpectationStatus::Failure, None, diagnostics)
        }
    };
    let expectation = fixture
        .test_case
        .expectations
        .morphology
        .as_mut()
        .ok_or_else(|| "fixture has no morphology expectation".to_owned())?;
    expectation.status = status;
    expectation.raw = raw.map(|raw| refreshed_text_expectation(expectation.raw.as_ref(), raw));
    if let Some(diagnostics) = diagnostics {
        expectation.diagnostics = Some(diagnostics);
    }

    if let Some((max_errors, previous_raw, tree)) = recovered_configuration {
        let recovered = segment_words_with_modifiers_recovered_with_options_and_source_id(
            &fixture.test_case.lojban,
            &options,
            Some(SourceId("<fixture>".to_owned())),
        );
        let status = if recovered.errors.is_empty() {
            ExpectationStatus::Success
        } else {
            ExpectationStatus::Failure
        };
        let diagnostics = recovered_morphology_diagnostic_expectation_items(
            &fixture.test_case.lojban,
            &recovered,
        );
        let raw = previous_raw.map(|previous| {
            refreshed_text_expectation(Some(&previous), format_debug_value(&recovered.words))
        });
        expectation.recovered = Some(new!(struct fixtures::RecoveredExpectation {
            status,
            max_errors,
            raw,
            diagnostics,
            tree,
        }));
    }
    Ok(())
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn regenerate_jvozba_fixture(fixture: &mut LoadedTestCase) -> std::result::Result<(), String> {
    let expectation = fixture
        .test_case
        .expectations
        .jvozba
        .as_mut()
        .ok_or_else(|| "fixture has no jvozba expectation".to_owned())?;
    let inputs = expectation
        .inputs
        .iter()
        .map(jvozba_input_from_fixture)
        .collect::<Vec<_>>();
    match jbotci_jvozba::build_best_jvozba_detailed(
        jvozba_mode_from_fixture(expectation.mode),
        jbotci_dictionary_data::english(),
        &inputs,
        &jbotci_interrupt::CancellationToken::never(),
    ) {
        Ok(actual) => {
            let actual = actual.into_data();
            expectation.status = ExpectationStatus::Success;
            expectation.output = Some(fixtures::JvozbaOutputExpectation {
                word: actual.word,
                segments: actual
                    .segments
                    .into_iter()
                    .map(|segment| {
                        let segment = segment.into_data();
                        fixtures::JvozbaSegmentExpectation {
                            kind: jvozba_segment_kind_to_fixture(segment.kind),
                            text: segment.text,
                        }
                    })
                    .collect(),
            });
            expectation.error = None;
        }
        Err(error) => {
            expectation.status = ExpectationStatus::Failure;
            expectation.output = None;
            if expectation.error.is_some() {
                expectation.error = Some(refreshed_text_expectation(
                    expectation.error.as_ref(),
                    error.to_string(),
                ));
            }
        }
    }
    Ok(())
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn regenerate_syntax_fixture(fixture: &mut LoadedTestCase) -> std::result::Result<(), String> {
    let expectation = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .ok_or_else(|| "fixture has no syntax expectation".to_owned())?;
    if expectation.xfail.is_some() {
        return Err("syntax xfail expectations require manual review".to_owned());
    }
    let had_raw = expectation.raw.is_some();
    let checks_diagnostics = expectation.diagnostics.is_some();
    let recovered_configuration = expectation.recovered.as_ref().map(|recovered| {
        (
            recovered.max_errors,
            recovered.raw.clone(),
            recovered.tree.is_some(),
        )
    });

    let dialect = fixture
        .test_case
        .dialect_definition()
        .map_err(|error| format!("dialect error: {error}"))?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
        .map_err(|error| error.to_string())?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .into_data();
    let morphology_warnings = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );
    let words = match attempt.result {
        Ok(words) => words,
        Err(error) => {
            if recovered_configuration.is_some() {
                return Err("recovered syntax is blocked by morphology failure".to_owned());
            }
            let diagnostics = checks_diagnostics.then(|| {
                let mut diagnostics = morphology_warnings;
                diagnostics.extend(morphology_error_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &error,
                ));
                diagnostics
            });
            let expectation = fixture
                .test_case
                .expectations
                .syntax
                .as_mut()
                .expect("syntax expectation was checked");
            expectation.status = ExpectationStatus::Failure;
            expectation.raw = None;
            if let Some(diagnostics) = diagnostics {
                expectation.diagnostics = Some(diagnostics);
            }
            return Ok(());
        }
    };

    let (status, raw, diagnostics) = match parse_syntax_tree_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => {
            let raw =
                (had_raw || !checks_diagnostics).then(|| format_debug_value(&parsed.parse_tree));
            let diagnostics = checks_diagnostics.then(|| {
                let mut diagnostics = morphology_warnings.clone();
                diagnostics.extend(syntax_warning_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &parsed.warnings,
                ));
                diagnostics
            });
            (ExpectationStatus::Success, raw, diagnostics)
        }
        Err(error) => {
            let diagnostics = checks_diagnostics.then(|| {
                let mut diagnostics = morphology_warnings.clone();
                diagnostics.extend(syntax_error_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &error,
                ));
                diagnostics
            });
            (ExpectationStatus::Failure, None, diagnostics)
        }
    };
    let expectation = fixture
        .test_case
        .expectations
        .syntax
        .as_mut()
        .expect("syntax expectation was checked");
    expectation.status = status;
    expectation.raw = raw.map(|raw| refreshed_text_expectation(expectation.raw.as_ref(), raw));
    if let Some(diagnostics) = diagnostics {
        expectation.diagnostics = Some(diagnostics);
    }

    if let Some((max_errors, previous_raw, has_tree)) = recovered_configuration {
        let mut recovered_options = ParseOptions::default().with_dialect_definition(&dialect);
        if let Some(max_errors) = max_errors {
            recovered_options = recovered_options.with_max_recovery_errors(max_errors);
        }
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &recovered_options,
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let status = if recovered.errors.is_empty() {
            ExpectationStatus::Success
        } else {
            ExpectationStatus::Failure
        };
        let mut diagnostics = morphology_warnings;
        diagnostics.extend(recovered_syntax_diagnostic_expectation_items(
            &fixture.test_case.lojban,
            &recovered,
        ));
        diagnostics.sort_by_key(|diagnostic| {
            (
                diagnostic.byte_span[0],
                diagnostic.byte_span[1],
                diagnostic.code.clone(),
            )
        });
        let raw = previous_raw.map(|previous| {
            refreshed_text_expectation(
                Some(&previous),
                format_debug_value(recovered.parse_tree.as_ref()),
            )
        });
        let tree = has_tree.then(|| recovered_syntax_tree_expectation(&recovered));
        expectation.recovered = Some(new!(struct fixtures::RecoveredExpectation {
            status,
            max_errors,
            raw,
            diagnostics,
            tree,
        }));
    }
    Ok(())
}

#[requires(true)]
#[ensures(expectation.sha256.is_some() == old(expectation.sha256.is_some()))]
fn refresh_existing_text_expectation(expectation: &mut TextExpectation, actual: String) {
    *expectation = refreshed_text_expectation(Some(expectation), actual);
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_words_fixture(
    fixture: &LoadedTestCase,
) -> std::result::Result<Vec<WordLike>, String> {
    let dialect = fixture
        .test_case
        .dialect_definition()
        .map_err(|error| format!("dialect error: {error}"))?;
    let options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
        .map_err(|error| error.to_string())?;
    segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .map_err(|error| format!("morphology error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_brackets_fixture(
    fixture: &LoadedTestCase,
    orthography: LojbanOrthography,
) -> std::result::Result<String, String> {
    let words = render_vlasei_words_fixture(fixture)?;
    render_vlasei_brackets_words_fixture(fixture, &words, orthography)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_brackets_words_fixture(
    fixture: &LoadedTestCase,
    words: &[WordLike],
    orthography: LojbanOrthography,
) -> std::result::Result<String, String> {
    pretty_morphology_brackets_with_options(
        words,
        &fixture.test_case.lojban,
        BracketRenderOptions {
            color: false,
            orthography,
            ..BracketRenderOptions::default()
        },
    )
    .map_err(|error| format!("vlasei brackets render error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn regenerate_vlasei_brackets_fixture(
    fixture: &mut LoadedTestCase,
    orthography: LojbanOrthography,
) -> std::result::Result<(), String> {
    let actual = render_vlasei_brackets_fixture(fixture, orthography)?;
    let expectation = fixture
        .test_case
        .expectations
        .output
        .as_mut()
        .and_then(|output| output.vlasei.as_mut())
        .and_then(|output| output.brackets.as_mut())
        .and_then(|brackets| brackets.expectation_for_orthography_mut(orthography))
        .ok_or_else(|| format!("fixture has no vlasei brackets expectation for {orthography:?}"))?;
    refresh_existing_text_expectation(expectation, actual);
    Ok(())
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_tree_fixture(fixture: &LoadedTestCase) -> std::result::Result<String, String> {
    let words = render_vlasei_words_fixture(fixture)?;
    render_vlasei_tree_words_fixture(fixture, &words)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_tree_words_fixture(
    fixture: &LoadedTestCase,
    words: &[WordLike],
) -> std::result::Result<String, String> {
    pretty_morphology_tree_with_options(
        words,
        &fixture.test_case.lojban,
        TreeRenderOptions {
            color: false,
            indent: jbotci_output::Indentation::default(),
            show_spans: true,
            ..TreeRenderOptions::default()
        },
    )
    .map_err(|error| format!("vlasei tree render error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_json_fixture(fixture: &LoadedTestCase) -> std::result::Result<String, String> {
    let words = render_vlasei_words_fixture(fixture)?;
    render_vlasei_json_words_fixture(&words)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_vlasei_json_words_fixture(words: &[WordLike]) -> std::result::Result<String, String> {
    compact_morphology_json_string_with_options(
        words,
        JsonRenderOptions {
            indent: jbotci_output::Indentation::compact(),
            ..JsonRenderOptions::default()
        },
    )
    .map_err(|error| format!("vlasei JSON render error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_gentufa_brackets_fixture(
    fixture: &LoadedTestCase,
    show_elided: bool,
) -> std::result::Result<String, String> {
    let parsed = parse_gentufa_fixture_tree(fixture)?;
    pretty_generated_fixture_brackets(fixture, &parsed, show_elided)
        .map_err(|error| format!("gentufa brackets render error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_gentufa_tree_fixture(
    fixture: &LoadedTestCase,
    show_elided: bool,
) -> std::result::Result<String, String> {
    let parsed = parse_gentufa_fixture_tree(fixture)?;
    pretty_generated_fixture_tree(fixture, &parsed, show_elided)
        .map_err(|error| format!("gentufa tree render error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn render_gentufa_json_fixture(
    fixture: &LoadedTestCase,
    show_elided: bool,
) -> std::result::Result<String, String> {
    let parsed = parse_gentufa_fixture_tree(fixture)?;
    compact_generated_fixture_json(&parsed, show_elided)
        .map_err(|error| format!("gentufa JSON render error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn regenerate_gentufa_text_fixture(
    fixture: &mut LoadedTestCase,
    facet: Facet,
    actual: String,
) -> std::result::Result<(), String> {
    let gentufa = fixture
        .test_case
        .expectations
        .output
        .as_mut()
        .and_then(|output| output.gentufa.as_mut())
        .ok_or_else(|| "fixture has no gentufa output expectation".to_owned())?;
    let expectation = match facet {
        Facet::GentufaBrackets => gentufa.brackets.as_mut(),
        Facet::GentufaTree => gentufa.tree.as_mut(),
        Facet::GentufaJson => gentufa.json.as_mut(),
        Facet::GentufaBracketsShowElided => gentufa
            .show_elided
            .as_mut()
            .and_then(|output| output.brackets.as_mut()),
        Facet::GentufaTreeShowElided => gentufa
            .show_elided
            .as_mut()
            .and_then(|output| output.tree.as_mut()),
        Facet::GentufaJsonShowElided => gentufa
            .show_elided
            .as_mut()
            .and_then(|output| output.json.as_mut()),
        _ => None,
    }
    .ok_or_else(|| format!("fixture has no {facet} expectation"))?;
    refresh_existing_text_expectation(expectation, actual);
    Ok(())
}

#[requires(total > 0)]
#[ensures(processed == total -> ret)]
fn should_report_fixture_rewrite_progress(processed: usize, total: usize) -> bool {
    processed == 1 || processed == total || processed.is_multiple_of(100)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn migrate_legacy_morphology_diagnostics(fixture: &mut LoadedTestCase) -> Result<()> {
    let migrate_morphology = fixture
        .test_case
        .expectations
        .morphology
        .as_ref()
        .is_some_and(expectation_has_legacy_morphology_placeholder);
    let migrate_syntax = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(expectation_has_legacy_morphology_placeholder);
    let should_migrate = migrate_morphology || migrate_syntax;
    if !should_migrate {
        return Ok(());
    }

    let dialect = fixture.test_case.dialect_definition()?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    );
    let attempt = attempt.into_data();
    let morphology_warning_diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );

    match attempt.result {
        Err(error) => {
            let mut diagnostics = morphology_warning_diagnostics;
            diagnostics.extend(morphology_error_diagnostic_expectation_items(
                &fixture.test_case.lojban,
                &error,
            ));
            if migrate_morphology {
                fixture
                    .test_case
                    .expectations
                    .morphology
                    .as_mut()
                    .expect("morphology expectation was checked")
                    .status = ExpectationStatus::Failure;
                let morphology = fixture
                    .test_case
                    .expectations
                    .morphology
                    .as_mut()
                    .expect("morphology expectation was checked");
                morphology.raw = None;
                morphology.diagnostics = Some(diagnostics.clone());
                clear_vlasei_output(&mut fixture.test_case.expectations);
            }
            if migrate_syntax {
                fixture
                    .test_case
                    .expectations
                    .syntax
                    .as_mut()
                    .expect("syntax expectation was checked")
                    .status = ExpectationStatus::Failure;
                let syntax = fixture
                    .test_case
                    .expectations
                    .syntax
                    .as_mut()
                    .expect("syntax expectation was checked");
                syntax.raw = None;
                syntax.diagnostics = Some(diagnostics);
            }
        }
        Ok(words) => {
            if migrate_morphology {
                refresh_morphology_success_expectations(
                    fixture,
                    &words,
                    &morphology_warning_diagnostics,
                )?;
            }
            if migrate_syntax {
                refresh_syntax_after_morphology_success(
                    fixture,
                    &words,
                    &syntax_options,
                    &morphology_warning_diagnostics,
                )?;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn rederive_morphology_status_expectation(fixture: &mut LoadedTestCase, path: &Path) -> Result<()> {
    let Some(old_status) = fixture
        .test_case
        .expectations
        .morphology
        .as_ref()
        .map(|morphology| morphology.status)
    else {
        return Ok(());
    };

    let dialect = fixture.test_case.dialect_definition()?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    );
    let attempt = attempt.into_data();
    let morphology_warning_diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );

    let new_status = match attempt.result {
        Ok(words) => {
            refresh_morphology_success_expectations(
                fixture,
                &words,
                &morphology_warning_diagnostics,
            )?;
            ExpectationStatus::Success
        }
        Err(error) => {
            let mut diagnostics = morphology_warning_diagnostics;
            diagnostics.extend(morphology_error_diagnostic_expectation_items(
                &fixture.test_case.lojban,
                &error,
            ));
            let morphology = fixture
                .test_case
                .expectations
                .morphology
                .as_mut()
                .expect("morphology expectation was checked");
            morphology.status = ExpectationStatus::Failure;
            morphology.raw = None;
            morphology.diagnostics = Some(diagnostics);
            clear_vlasei_output(&mut fixture.test_case.expectations);
            ExpectationStatus::Failure
        }
    };
    eprintln!(
        "morphology-status\t{}\t{}\t{} -> {}",
        path.display(),
        fixture.test_case.id,
        expectation_status_name(old_status),
        expectation_status_name(new_status)
    );
    Ok(())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn expectation_status_name(status: ExpectationStatus) -> &'static str {
    match status {
        ExpectationStatus::Success => "success",
        ExpectationStatus::Failure => "failure",
        ExpectationStatus::Pending => "pending",
        ExpectationStatus::NotApplicable => "not-applicable",
    }
}

#[requires(true)]
#[ensures(true)]
fn refresh_morphology_success_expectations(
    fixture: &mut LoadedTestCase,
    words: &[jbotci_morphology::WordLike],
    diagnostics: &[fixtures::DiagnosticExpectation],
) -> Result<()> {
    let morphology = fixture
        .test_case
        .expectations
        .morphology
        .as_mut()
        .expect("morphology expectation was checked");
    morphology.status = ExpectationStatus::Success;
    morphology.raw = Some(text_expectation(format_debug_value(words)));
    morphology.diagnostics = Some(diagnostics.to_vec());
    let vlasei = ensure_vlasei_output(&mut fixture.test_case.expectations);
    vlasei.json = Some(text_expectation(
        compact_morphology_json_string_with_options(
            words,
            JsonRenderOptions {
                indent: jbotci_output::Indentation::compact(),
                ..JsonRenderOptions::default()
            },
        )?,
    ));
    vlasei.brackets = Some(fixtures::BracketExpectations::latin(text_expectation(
        pretty_morphology_brackets_with_options(
            words,
            &fixture.test_case.lojban,
            BracketRenderOptions {
                color: false,
                ..BracketRenderOptions::default()
            },
        )?,
    )));
    vlasei.tree = Some(text_expectation(pretty_morphology_tree_with_options(
        words,
        &fixture.test_case.lojban,
        TreeRenderOptions {
            color: false,
            indent: jbotci_output::Indentation::default(),
            show_spans: true,
            ..TreeRenderOptions::default()
        },
    )?));
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn refresh_syntax_after_morphology_success(
    fixture: &mut LoadedTestCase,
    words: &[jbotci_morphology::WordLike],
    syntax_options: &ParseOptions,
    morphology_diagnostics: &[fixtures::DiagnosticExpectation],
) -> Result<()> {
    let source = fixture.test_case.lojban.clone();
    let syntax = fixture
        .test_case
        .expectations
        .syntax
        .as_mut()
        .expect("syntax expectation was checked");
    match parse_syntax_tree_with_source_and_options(words, &source, syntax_options) {
        Ok(parsed) => {
            syntax.status = ExpectationStatus::Success;
            syntax.raw = Some(text_expectation(format_debug_value(&parsed.parse_tree)));
            let mut diagnostics = morphology_diagnostics.to_vec();
            diagnostics.extend(syntax_warning_diagnostic_expectation_items(
                &source,
                &parsed.warnings,
            ));
            syntax.diagnostics = Some(diagnostics);
        }
        Err(error) => {
            syntax.status = ExpectationStatus::Failure;
            syntax.raw = None;
            let mut diagnostics = morphology_diagnostics.to_vec();
            diagnostics.extend(syntax_error_diagnostic_expectation_items(&source, &error));
            syntax.diagnostics = Some(diagnostics);
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(expectations.output.as_ref().and_then(|output| output.vlasei.as_ref()).is_none())]
fn clear_vlasei_output(expectations: &mut fixtures::Expectations) {
    let Some(output) = &mut expectations.output else {
        return;
    };
    output.vlasei = None;
    if output.gentufa.is_none() {
        expectations.output = None;
    }
}

#[requires(true)]
#[ensures(true)]
fn expectation_has_legacy_morphology_placeholder<T>(expectation: &T) -> bool
where
    T: HasDiagnosticExpectations,
{
    expectation.status() == ExpectationStatus::Failure
        && is_legacy_morphology_placeholder(expectation.diagnostics())
}

#[contract_trait]
trait HasDiagnosticExpectations {
    #[requires(true)]
    #[ensures(matches!(ret, ExpectationStatus::Success | ExpectationStatus::Failure | ExpectationStatus::Pending | ExpectationStatus::NotApplicable))]
    fn status(&self) -> ExpectationStatus;

    #[requires(true)]
    #[ensures(true)]
    fn diagnostics(&self) -> &[fixtures::DiagnosticExpectation];
}

#[contract_trait]
impl HasDiagnosticExpectations for fixtures::MorphologyExpectation {
    fn status(&self) -> ExpectationStatus {
        self.status
    }

    fn diagnostics(&self) -> &[fixtures::DiagnosticExpectation] {
        self.diagnostics.as_deref().unwrap_or_default()
    }
}

#[contract_trait]
impl HasDiagnosticExpectations for fixtures::SyntaxExpectation {
    fn status(&self) -> ExpectationStatus {
        self.status
    }

    fn diagnostics(&self) -> &[fixtures::DiagnosticExpectation] {
        self.diagnostics.as_deref().unwrap_or_default()
    }
}

#[requires(true)]
#[ensures(true)]
fn is_legacy_morphology_placeholder(diagnostics: &[fixtures::DiagnosticExpectation]) -> bool {
    matches!(
        diagnostics,
        [diagnostic]
            if diagnostic.severity == DiagnosticSeverity::Error
                && diagnostic.code == "morphology.invalid"
                && diagnostic.byte_span == [0, 0]
                && diagnostic.source_text.is_empty()
                && diagnostic.message.as_deref() == Some("invalid morphology")
                && diagnostic.word_index.is_none()
    )
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn refresh_syntax_expectations_only(fixture: &mut LoadedTestCase) -> Result<()> {
    let dialect = fixture.test_case.dialect_definition()?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .into_data();
    let morphology_warning_diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );
    let refresh_syntax = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(syntax_accepts_success_tree_refresh);
    let refresh_syntax_failure = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(|syntax| syntax.status == ExpectationStatus::Failure);
    let refresh_tree = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .is_some_and(|output| output.tree.is_some());
    let refresh_brackets = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .is_some_and(|output| output.brackets.is_some());
    if !(refresh_syntax || refresh_syntax_failure || refresh_tree || refresh_brackets) {
        return Ok(());
    }

    let syntax_words = match attempt.result {
        Ok(words) => words,
        Err(error) => {
            if refresh_syntax_failure
                && let Some(syntax) = &mut fixture.test_case.expectations.syntax
            {
                let mut diagnostics = morphology_warning_diagnostics;
                diagnostics.extend(morphology_error_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &error,
                ));
                syntax.diagnostics = Some(diagnostics);
            }
            return Ok(());
        }
    };

    match parse_syntax_tree_with_source_and_options(
        &syntax_words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => {
            let generated_model = if refresh_syntax || refresh_tree || refresh_brackets {
                Some(
                    parse_syntax_tree_generated_model_with_source_and_options(
                        &syntax_words,
                        &fixture.test_case.lojban,
                        &syntax_options,
                    )
                    .context("parsing generated syntax model for gentufa expectations")?,
                )
            } else {
                None
            };
            if refresh_syntax {
                if let Some(syntax) = &mut fixture.test_case.expectations.syntax {
                    syntax.raw = Some(text_expectation(format_debug_value(&parsed.parse_tree)));
                    if syntax.diagnostics.is_some() {
                        let mut diagnostics = morphology_warning_diagnostics.clone();
                        diagnostics.extend(syntax_warning_diagnostic_expectation_items(
                            &fixture.test_case.lojban,
                            &parsed.warnings,
                        ));
                        syntax.diagnostics = Some(diagnostics);
                    }
                }
                let gentufa = ensure_gentufa_output(&mut fixture.test_case.expectations);
                let generated_model = generated_model
                    .as_ref()
                    .expect("generated model parsed when refreshing gentufa expectations");
                gentufa.json = Some(text_expectation(
                    compact_generated_model_json_string_with_options(
                        generated_model,
                        JsonRenderOptions {
                            indent: jbotci_output::Indentation::compact(),
                            ..JsonRenderOptions::default()
                        },
                    )?,
                ));
                gentufa.tree = Some(text_expectation(pretty_generated_model_tree_with_options(
                    generated_model,
                    &fixture.test_case.lojban,
                    TreeRenderOptions {
                        color: false,
                        indent: jbotci_output::Indentation::default(),
                        show_spans: true,
                        ..TreeRenderOptions::default()
                    },
                )?));
            }
            if refresh_tree
                && let Some(output) = &mut fixture.test_case.expectations.output
                && let Some(gentufa) = &mut output.gentufa
                && let Some(tree) = &mut gentufa.tree
            {
                let generated_model = generated_model
                    .as_ref()
                    .expect("generated model parsed when refreshing gentufa tree");
                tree.text = pretty_generated_model_tree_with_options(
                    generated_model,
                    &fixture.test_case.lojban,
                    TreeRenderOptions {
                        color: false,
                        indent: jbotci_output::Indentation::default(),
                        show_spans: true,
                        ..TreeRenderOptions::default()
                    },
                )?;
            }
            if refresh_brackets
                && let Some(output) = &mut fixture.test_case.expectations.output
                && let Some(gentufa) = &mut output.gentufa
                && let Some(brackets) = &mut gentufa.brackets
            {
                let generated_model = generated_model
                    .as_ref()
                    .expect("generated model parsed when refreshing gentufa brackets");
                brackets.text = pretty_generated_model_brackets_with_options(
                    generated_model,
                    &fixture.test_case.lojban,
                    BracketRenderOptions {
                        color: false,
                        ..BracketRenderOptions::default()
                    },
                )?;
            }
        }
        Err(error) => {
            if refresh_syntax_failure
                && let Some(syntax) = &mut fixture.test_case.expectations.syntax
            {
                let diagnostic = error.to_diagnostic(
                    Some(SourceId("<fixture>".to_owned())),
                    &fixture.test_case.lojban,
                );
                let mut diagnostics = morphology_warning_diagnostics;
                diagnostics.extend(diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    std::slice::from_ref(&diagnostic),
                ));
                syntax.diagnostics = Some(diagnostics);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
#[invariant(true)]
struct GentufaOutputSectionReplacements {
    brackets: Option<String>,
    tree: Option<String>,
    json: Option<String>,
}

impl GentufaOutputSectionReplacements {
    #[requires(true)]
    #[ensures(ret == (self.brackets.is_some() || self.tree.is_some() || self.json.is_some()))]
    fn has_any(&self) -> bool {
        self.brackets.is_some() || self.tree.is_some() || self.json.is_some()
    }
}

#[derive(Debug, Default)]
#[invariant(true)]
struct GentufaOutputReplacements {
    normal: GentufaOutputSectionReplacements,
    show_elided: GentufaOutputSectionReplacements,
}

impl GentufaOutputReplacements {
    #[requires(true)]
    #[ensures(ret == (self.normal.has_any() || self.show_elided.has_any()))]
    fn has_any(&self) -> bool {
        self.normal.has_any() || self.show_elided.has_any()
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn refresh_gentufa_output_expectations_text(
    fixture: &LoadedTestCase,
    contents: &str,
) -> Result<Option<String>> {
    let Some(replacements) = gentufa_output_replacements(fixture)? else {
        return Ok(None);
    };
    let updated = replace_gentufa_output_sections(contents, &replacements)?;
    Ok((updated != contents).then_some(updated))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn gentufa_output_replacements(
    fixture: &LoadedTestCase,
) -> Result<Option<GentufaOutputReplacements>> {
    let Some(gentufa) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
    else {
        return Ok(None);
    };
    let mut replacements = GentufaOutputReplacements::default();
    if !gentufa.brackets.is_some()
        && !gentufa.tree.is_some()
        && !gentufa.json.is_some()
        && !gentufa.show_elided.as_ref().is_some_and(|show_elided| {
            show_elided.brackets.is_some()
                || show_elided.tree.is_some()
                || show_elided.json.is_some()
        })
    {
        return Ok(None);
    }
    let generated_model = parse_generated_fixture_for_output(fixture)?;
    if gentufa.brackets.is_some() {
        replacements.normal.brackets = Some(format_fixture_text_expectation_value(
            pretty_generated_fixture_brackets(fixture, &generated_model, false)?,
        )?);
    }
    if gentufa.tree.is_some() {
        replacements.normal.tree = Some(format_fixture_text_expectation_value(
            pretty_generated_fixture_tree(fixture, &generated_model, false)?,
        )?);
    }
    if gentufa.json.is_some() {
        replacements.normal.json = Some(format_fixture_text_expectation_value(
            compact_generated_fixture_json(&generated_model, false)?,
        )?);
    }
    if let Some(show_elided) = &gentufa.show_elided {
        if show_elided.brackets.is_some() {
            replacements.show_elided.brackets = Some(format_fixture_text_expectation_value(
                pretty_generated_fixture_brackets(fixture, &generated_model, true)?,
            )?);
        }
        if show_elided.tree.is_some() {
            replacements.show_elided.tree = Some(format_fixture_text_expectation_value(
                pretty_generated_fixture_tree(fixture, &generated_model, true)?,
            )?);
        }
        if show_elided.json.is_some() {
            replacements.show_elided.json = Some(format_fixture_text_expectation_value(
                compact_generated_fixture_json(&generated_model, true)?,
            )?);
        }
    }
    Ok(replacements.has_any().then_some(replacements))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn parse_generated_fixture_for_output(
    fixture: &LoadedTestCase,
) -> Result<Box<jbotci_syntax::generated_model::TextSyntax>> {
    let dialect = fixture.test_case.dialect_definition()?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .context("segmenting fixture input for gentufa output refresh")?;
    parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    )
    .context("parsing generated syntax model for gentufa output refresh")
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn pretty_generated_fixture_brackets(
    fixture: &LoadedTestCase,
    generated_model: &jbotci_syntax::generated_model::TextSyntax,
    show_elided: bool,
) -> Result<String> {
    pretty_generated_model_brackets_with_options(
        generated_model,
        &fixture.test_case.lojban,
        BracketRenderOptions {
            color: false,
            show_elided,
            ..BracketRenderOptions::default()
        },
    )
    .context("rendering generated gentufa brackets")
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn pretty_generated_fixture_tree(
    fixture: &LoadedTestCase,
    generated_model: &jbotci_syntax::generated_model::TextSyntax,
    show_elided: bool,
) -> Result<String> {
    pretty_generated_model_tree_with_options(
        generated_model,
        &fixture.test_case.lojban,
        TreeRenderOptions {
            color: false,
            indent: jbotci_output::Indentation::default(),
            show_spans: true,
            show_elided,
            ..TreeRenderOptions::default()
        },
    )
    .context("rendering generated gentufa tree")
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn compact_generated_fixture_json(
    generated_model: &jbotci_syntax::generated_model::TextSyntax,
    show_elided: bool,
) -> Result<String> {
    compact_generated_model_json_string_with_options(
        generated_model,
        JsonRenderOptions {
            indent: jbotci_output::Indentation::compact(),
            show_elided,
            ..JsonRenderOptions::default()
        },
    )
    .context("rendering generated gentufa JSON")
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn format_fixture_text_expectation_value(text: String) -> Result<String> {
    format_fixture_toml_value(&text_expectation(text))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn replace_gentufa_output_sections(
    contents: &str,
    replacements: &GentufaOutputReplacements,
) -> Result<String> {
    let mut document = parse_fixture_toml_document(contents)?;
    let mut replaced_any = false;
    replaced_any |= replace_gentufa_output_section(
        &mut document,
        &["expectations", "output", "gentufa"],
        &replacements.normal,
    )?;
    replaced_any |= replace_gentufa_output_section(
        &mut document,
        &["expectations", "output", "gentufa", "show-elided"],
        &replacements.show_elided,
    )?;
    if !replaced_any && replacements.has_any() {
        bail!("fixture has gentufa output expectations but no replaceable gentufa fields");
    }
    Ok(document.to_string())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn replace_gentufa_output_section(
    document: &mut toml_edit::DocumentMut,
    table_path: &[&str],
    replacements: &GentufaOutputSectionReplacements,
) -> Result<bool> {
    let mut replaced_any = false;
    if let Some(value) = &replacements.brackets {
        replace_existing_toml_key(document, table_path, "brackets", value)?;
        replaced_any = true;
    }
    if let Some(value) = &replacements.tree {
        replace_existing_toml_key(document, table_path, "tree", value)?;
        replaced_any = true;
    }
    if let Some(value) = &replacements.json {
        replace_existing_toml_key(document, table_path, "json", value)?;
        replaced_any = true;
    }
    Ok(replaced_any)
}

#[requires(!key.is_empty())]
#[requires(!value.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn replace_existing_toml_key(
    document: &mut toml_edit::DocumentMut,
    table_path: &[&str],
    key: &str,
    value: &str,
) -> Result<()> {
    let replacement = toml_assignment_item(key, value)?;
    let table = toml_table_mut_at_path(document, table_path)?;
    if !table.contains_key(key) {
        bail!(
            "fixture TOML table {} has no `{key}` key",
            toml_table_path_label(table_path)
        );
    }
    table.insert(key, replacement);
    Ok(())
}

#[requires(!key.is_empty())]
#[requires(!value.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn toml_assignment_item(key: &str, value: &str) -> Result<toml_edit::Item> {
    let document = format!("{key} = {value}\n")
        .parse::<toml_edit::DocumentMut>()
        .with_context(|| format!("parsing replacement TOML value for `{key}`"))?;
    document
        .as_table()
        .get(key)
        .cloned()
        .with_context(|| format!("replacement TOML value for `{key}` did not parse as an item"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn parse_fixture_toml_document(contents: &str) -> Result<toml_edit::DocumentMut> {
    contents
        .parse::<toml_edit::DocumentMut>()
        .context("parsing fixture TOML for structural rewrite")
}

#[requires(!table_path.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn toml_table_mut_at_path<'a>(
    document: &'a mut toml_edit::DocumentMut,
    table_path: &[&str],
) -> Result<&'a mut toml_edit::Table> {
    let mut current = document.as_item_mut();
    for segment in table_path {
        current = current.get_mut(*segment).with_context(|| {
            format!(
                "fixture TOML has no {} table",
                toml_table_path_label(table_path)
            )
        })?;
    }
    current.as_table_mut().with_context(|| {
        format!(
            "fixture TOML {} is not a table",
            toml_table_path_label(table_path)
        )
    })
}

#[requires(!table_path.is_empty())]
#[ensures(!ret.is_empty())]
fn toml_table_path_label(table_path: &[&str]) -> String {
    format!("[{}]", table_path.join("."))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn refresh_syntax_failure_diagnostics_text(
    fixture: &LoadedTestCase,
    contents: &str,
) -> Result<Option<String>> {
    let should_refresh = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(|syntax| {
            syntax.status == ExpectationStatus::Failure
                && syntax
                    .xfail
                    .as_ref()
                    .is_none_or(|xfail| xfail.accepted_status == ExpectationStatus::Failure)
        });
    if !should_refresh {
        return Ok(None);
    }
    let diagnostics = current_syntax_failure_diagnostics(fixture)?;
    let diagnostics_value = format_fixture_toml_value(&diagnostics)
        .context("formatting syntax diagnostics TOML value")?;
    let updated = replace_syntax_diagnostics_value(contents, &diagnostics_value)?;
    Ok((updated != contents).then_some(updated))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn current_syntax_failure_diagnostics(
    fixture: &LoadedTestCase,
) -> Result<Vec<fixtures::DiagnosticExpectation>> {
    let dialect = fixture.test_case.dialect_definition()?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .into_data();
    let morphology_warning_diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );
    let diagnostics = match attempt.result {
        Err(error) => {
            let mut diagnostics = morphology_warning_diagnostics;
            diagnostics.extend(morphology_error_diagnostic_expectation_items(
                &fixture.test_case.lojban,
                &error,
            ));
            diagnostics
        }
        Ok(words) => match parse_syntax_tree_with_source_and_options(
            &words,
            &fixture.test_case.lojban,
            &syntax_options,
        ) {
            Ok(_) => {
                bail!(
                    "syntax expectation for fixture `{}` is failure, but generated parser succeeded",
                    fixture.test_case.id
                );
            }
            Err(error) => {
                let diagnostic = error.to_diagnostic(
                    Some(SourceId("<fixture>".to_owned())),
                    &fixture.test_case.lojban,
                );
                let mut diagnostics = morphology_warning_diagnostics;
                diagnostics.extend(diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    std::slice::from_ref(&diagnostic),
                ));
                diagnostics
            }
        },
    };
    Ok(diagnostics)
}

#[requires(!diagnostics_value.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn replace_syntax_diagnostics_value(contents: &str, diagnostics_value: &str) -> Result<String> {
    let mut document = parse_fixture_toml_document(contents)?;
    replace_existing_toml_key(
        &mut document,
        &["expectations", "syntax"],
        "diagnostics",
        diagnostics_value,
    )?;
    Ok(document.to_string())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn format_fixture_toml_value<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    let mut output = String::new();
    value
        .serialize(toml::ser::ValueSerializer::new(&mut output))
        .context("serializing fixture TOML value")?;
    Ok(output)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn refresh_fixture_expectations(
    fixture: &mut LoadedTestCase,
    add_semantics_refs: bool,
    only_semantics_refs: bool,
) -> Result<()> {
    let dialect = fixture.test_case.dialect_definition()?;
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .into_data();
    let morphology_warning_diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );
    let words = attempt.result;
    if !only_semantics_refs && let Some(morphology) = &mut fixture.test_case.expectations.morphology
    {
        if morphology.status == ExpectationStatus::Failure
            && let Err(error) = &words
        {
            let mut diagnostics = morphology_warning_diagnostics.clone();
            diagnostics.extend(morphology_error_diagnostic_expectation_items(
                &fixture.test_case.lojban,
                error,
            ));
            morphology.diagnostics = Some(diagnostics);
        } else if morphology.status == ExpectationStatus::Success {
            let morphology_words = words.clone()?;
            morphology.raw = Some(text_expectation(format_debug_value(&morphology_words)));
            let vlasei = ensure_vlasei_output(&mut fixture.test_case.expectations);
            vlasei.json = Some(text_expectation(
                compact_morphology_json_string_with_options(
                    &morphology_words,
                    JsonRenderOptions {
                        indent: jbotci_output::Indentation::compact(),
                        ..JsonRenderOptions::default()
                    },
                )?,
            ));
            vlasei.brackets = Some(fixtures::BracketExpectations::latin(text_expectation(
                pretty_morphology_brackets_with_options(
                    &morphology_words,
                    &fixture.test_case.lojban,
                    BracketRenderOptions {
                        color: false,
                        ..BracketRenderOptions::default()
                    },
                )?,
            )));
            vlasei.tree = Some(text_expectation(pretty_morphology_tree_with_options(
                &morphology_words,
                &fixture.test_case.lojban,
                TreeRenderOptions {
                    color: false,
                    indent: jbotci_output::Indentation::default(),
                    show_spans: true,
                    ..TreeRenderOptions::default()
                },
            )?));
        }
    }
    let refresh_syntax = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(syntax_accepts_success_tree_refresh)
        && !only_semantics_refs;
    let refresh_syntax_failure = fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .is_some_and(|syntax| syntax.status == ExpectationStatus::Failure)
        && !only_semantics_refs;
    let refresh_tree = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .is_some_and(|output| output.tree.is_some())
        && !only_semantics_refs;
    let refresh_brackets = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .is_some_and(|output| output.brackets.is_some())
        && !only_semantics_refs;
    let existing_semantics_refs_success = fixture
        .test_case
        .expectations
        .semantics
        .as_ref()
        .and_then(|semantics| semantics.refs.as_ref())
        .is_some_and(|refs| refs.status == ExpectationStatus::Success);
    let add_semantics_refs_for_fixture = add_semantics_refs
        && fixture
            .test_case
            .expectations
            .syntax
            .as_ref()
            .is_some_and(|syntax| syntax.status == ExpectationStatus::Success);
    let refresh_semantics_refs = existing_semantics_refs_success || add_semantics_refs_for_fixture;
    if refresh_syntax
        || refresh_syntax_failure
        || refresh_tree
        || refresh_brackets
        || refresh_semantics_refs
    {
        let syntax_words = match &words {
            Ok(words) => words.clone(),
            Err(error) => {
                if refresh_syntax_failure
                    && let Some(syntax) = &mut fixture.test_case.expectations.syntax
                {
                    let mut diagnostics = morphology_warning_diagnostics.clone();
                    diagnostics.extend(morphology_error_diagnostic_expectation_items(
                        &fixture.test_case.lojban,
                        error,
                    ));
                    syntax.diagnostics = Some(diagnostics);
                }
                if existing_semantics_refs_success {
                    bail!("semantics refs blocked by morphology error: {error}");
                }
                if add_semantics_refs_for_fixture {
                    record_semantics_refs_expectation(
                        &mut fixture.test_case.expectations,
                        Err(format!("morphology error: {error}")),
                    );
                }
                return Ok(());
            }
        };
        match parse_syntax_tree_with_source_and_options(
            &syntax_words,
            &fixture.test_case.lojban,
            &syntax_options,
        ) {
            Ok(parsed) => {
                let generated_model = if refresh_syntax || refresh_tree || refresh_brackets {
                    Some(
                        parse_syntax_tree_generated_model_with_source_and_options(
                            &syntax_words,
                            &fixture.test_case.lojban,
                            &syntax_options,
                        )
                        .context("parsing generated syntax model for gentufa expectations")?,
                    )
                } else {
                    None
                };
                if refresh_syntax {
                    if let Some(syntax) = &mut fixture.test_case.expectations.syntax {
                        syntax.raw = Some(text_expectation(format_debug_value(&parsed.parse_tree)));
                        if syntax.diagnostics.is_some() {
                            let mut diagnostics = morphology_warning_diagnostics.clone();
                            diagnostics.extend(syntax_warning_diagnostic_expectation_items(
                                &fixture.test_case.lojban,
                                &parsed.warnings,
                            ));
                            syntax.diagnostics = Some(diagnostics);
                        }
                    }
                    let gentufa = ensure_gentufa_output(&mut fixture.test_case.expectations);
                    let generated_model = generated_model
                        .as_ref()
                        .expect("generated model parsed when refreshing gentufa expectations");
                    gentufa.json = Some(text_expectation(
                        compact_generated_model_json_string_with_options(
                            generated_model,
                            JsonRenderOptions {
                                indent: jbotci_output::Indentation::compact(),
                                ..JsonRenderOptions::default()
                            },
                        )?,
                    ));
                    gentufa.tree =
                        Some(text_expectation(pretty_generated_model_tree_with_options(
                            generated_model,
                            &fixture.test_case.lojban,
                            TreeRenderOptions {
                                color: false,
                                indent: jbotci_output::Indentation::default(),
                                show_spans: true,
                                ..TreeRenderOptions::default()
                            },
                        )?));
                }
                if refresh_tree
                    && let Some(output) = &mut fixture.test_case.expectations.output
                    && let Some(gentufa) = &mut output.gentufa
                    && let Some(tree) = &mut gentufa.tree
                {
                    let generated_model = generated_model
                        .as_ref()
                        .expect("generated model parsed when refreshing gentufa tree");
                    tree.text = pretty_generated_model_tree_with_options(
                        generated_model,
                        &fixture.test_case.lojban,
                        TreeRenderOptions {
                            color: false,
                            indent: jbotci_output::Indentation::default(),
                            show_spans: true,
                            ..TreeRenderOptions::default()
                        },
                    )?;
                }
                if refresh_brackets
                    && let Some(output) = &mut fixture.test_case.expectations.output
                    && let Some(gentufa) = &mut output.gentufa
                    && let Some(brackets) = &mut gentufa.brackets
                {
                    let generated_model = generated_model
                        .as_ref()
                        .expect("generated model parsed when refreshing gentufa brackets");
                    brackets.text = pretty_generated_model_brackets_with_options(
                        generated_model,
                        &fixture.test_case.lojban,
                        BracketRenderOptions {
                            color: false,
                            ..BracketRenderOptions::default()
                        },
                    )?;
                }
                if refresh_semantics_refs {
                    let result = analyze_generated_references(
                        &parsed.parse_tree,
                        parsed.features,
                        &jbotci_interrupt::CancellationToken::never(),
                    )
                    .map_err(|error| format!("semantic refs error: {error}"))
                    .and_then(|refs| {
                        refs.fixture_projection_json()
                            .map_err(|error| format!("semantic refs render error: {error}"))
                    });
                    if existing_semantics_refs_success && let Err(error) = &result {
                        bail!("{error}");
                    }
                    record_semantics_refs_expectation(&mut fixture.test_case.expectations, result);
                }
            }
            Err(error) => {
                if refresh_syntax_failure
                    && let Some(syntax) = &mut fixture.test_case.expectations.syntax
                {
                    let diagnostic = error.to_diagnostic(
                        Some(SourceId("<fixture>".to_owned())),
                        &fixture.test_case.lojban,
                    );
                    let mut diagnostics = morphology_warning_diagnostics.clone();
                    diagnostics.extend(diagnostic_expectation_items(
                        &fixture.test_case.lojban,
                        std::slice::from_ref(&diagnostic),
                    ));
                    syntax.diagnostics = Some(diagnostics);
                }
                if existing_semantics_refs_success {
                    bail!("semantics refs blocked by syntax error: {error}");
                }
                if add_semantics_refs_for_fixture {
                    record_semantics_refs_expectation(
                        &mut fixture.test_case.expectations,
                        Err(format!("syntax error: {error}")),
                    );
                }
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn ensure_vlasei_output(
    expectations: &mut fixtures::Expectations,
) -> &mut fixtures::VlaseiOutputExpectation {
    expectations
        .output
        .get_or_insert_with(Default::default)
        .vlasei
        .get_or_insert_with(Default::default)
}

#[requires(true)]
#[ensures(true)]
fn ensure_gentufa_output(
    expectations: &mut fixtures::Expectations,
) -> &mut fixtures::GentufaOutputExpectation {
    expectations
        .output
        .get_or_insert_with(Default::default)
        .gentufa
        .get_or_insert_with(Default::default)
}

#[requires(true)]
#[ensures(true)]
fn ensure_semantics_refs(
    expectations: &mut fixtures::Expectations,
) -> &mut fixtures::ReferenceExpectation {
    expectations
        .semantics
        .get_or_insert_with(Default::default)
        .refs
        .get_or_insert(fixtures::ReferenceExpectation {
            status: ExpectationStatus::Success,
            raw: None,
            error: None,
        })
}

#[requires(true)]
#[ensures(true)]
fn record_semantics_refs_expectation(
    expectations: &mut fixtures::Expectations,
    result: std::result::Result<String, String>,
) {
    let refs = ensure_semantics_refs(expectations);
    match result {
        Ok(raw) => {
            refs.status = ExpectationStatus::Success;
            refs.raw = Some(refreshed_text_expectation(refs.raw.as_ref(), raw));
            refs.error = None;
        }
        Err(error) => {
            refs.status = ExpectationStatus::Failure;
            refs.raw = None;
            refs.error = Some(refreshed_text_expectation(refs.error.as_ref(), error));
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn text_expectation(text: String) -> fixtures::TextExpectation {
    fixtures::TextExpectation { text, sha256: None }
}

#[requires(true)]
#[ensures(ret.sha256.is_some())]
fn hashed_text_expectation(text: &str) -> fixtures::TextExpectation {
    fixtures::TextExpectation {
        text: String::new(),
        sha256: Some(sha256_hex(text.as_bytes())),
    }
}

#[requires(true)]
#[ensures(true)]
fn refreshed_text_expectation(
    previous: Option<&fixtures::TextExpectation>,
    text: String,
) -> fixtures::TextExpectation {
    if previous
        .is_some_and(|expectation| expectation.sha256.is_some() && expectation.text.is_empty())
    {
        hashed_text_expectation(&text)
    } else {
        text_expectation(text)
    }
}

#[requires(true)]
#[ensures(true)]
fn text_expectation_matches(expectation: &fixtures::TextExpectation, actual: &str) -> bool {
    if expectation.sha256.is_none() {
        return actual == expectation.text;
    }
    (expectation.text.is_empty() || actual == expectation.text)
        && expectation
            .sha256
            .as_deref()
            .is_none_or(|expected| sha256_hex(actual.as_bytes()) == expected)
}

#[requires(true)]
#[ensures(true)]
fn debug_value_matches_expectation<T: std::fmt::Debug>(
    value: &T,
    expectation: &fixtures::TextExpectation,
) -> bool {
    if expectation.sha256.is_none() {
        return debug_value_matches(value, &expectation.text);
    }
    text_expectation_matches(expectation, &format_debug_value(value))
}

#[requires(true)]
#[ensures(ret.len() == diagnostics.len())]
fn diagnostic_expectation_items(
    source: &str,
    diagnostics: &[Diagnostic],
) -> Vec<fixtures::DiagnosticExpectation> {
    diagnostics
        .iter()
        .map(|diagnostic| fixtures::DiagnosticExpectation::from_diagnostic(source, diagnostic))
        .collect()
}

#[requires(true)]
#[ensures(ret.len() == warnings.len())]
fn syntax_warning_diagnostic_expectation_items(
    source: &str,
    warnings: &[SyntaxWarning],
) -> Vec<fixtures::DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(source);
    warnings
        .iter()
        .map(|warning| {
            let diagnostic = warning
                .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source);
            fixtures::DiagnosticExpectation::from_diagnostic(source, &diagnostic)
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.len() == 1)]
fn syntax_error_diagnostic_expectation_items(
    source: &str,
    error: &SyntaxError,
) -> Vec<fixtures::DiagnosticExpectation> {
    let diagnostic = error.to_diagnostic(Some(SourceId("<fixture>".to_owned())), source);
    diagnostic_expectation_items(source, std::slice::from_ref(&diagnostic))
}

#[requires(true)]
#[ensures(ret.len() == 1)]
fn morphology_error_diagnostic_expectation_items(
    source: &str,
    error: &MorphologyError,
) -> Vec<fixtures::DiagnosticExpectation> {
    let diagnostic = error
        .to_diagnostic(Some(SourceId("<fixture>".to_owned())), source)
        .expect("morphology error offsets belong to the fixture source");
    diagnostic_expectation_items(source, std::slice::from_ref(&diagnostic))
}

#[requires(true)]
#[ensures(ret.len() == warnings.len())]
fn morphology_warning_diagnostic_expectation_items(
    source: &str,
    warnings: &[MorphologyWarning],
) -> Vec<fixtures::DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(source);
    warnings
        .iter()
        .map(|warning| {
            let diagnostic = warning
                .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                .expect("morphology warning offsets belong to the fixture source");
            fixtures::DiagnosticExpectation::from_diagnostic(source, &diagnostic)
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn format_debug_value<T: std::fmt::Debug + ?Sized>(value: &T) -> String {
    format!("{value:?}")
}

#[requires(true)]
#[ensures(true)]
fn debug_value_matches<T: std::fmt::Debug>(value: &T, expected: &str) -> bool {
    let mut writer = DebugMatchWriter {
        expected,
        offset: 0,
    };
    if fmt::write(&mut writer, format_args!("{value:?}")).is_err() {
        return false;
    }
    writer.offset == expected.len()
}

#[derive(Debug)]
#[invariant(true)]
struct DebugMatchWriter<'expected> {
    expected: &'expected str,
    offset: usize,
}

impl fmt::Write for DebugMatchWriter<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.offset.saturating_add(text.len());
        if self.expected.get(self.offset..end) == Some(text) {
            self.offset = end;
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn format_debug_prefix<T: std::fmt::Debug>(value: &T) -> String {
    let mut writer = DebugPrefixWriter {
        output: String::new(),
        truncated: false,
    };
    let _ = fmt::write(&mut writer, format_args!("{value:?}"));
    if writer.truncated {
        writer.output.push_str("...");
    }
    writer.output
}

#[derive(Debug, Default)]
#[invariant(true)]
struct DebugPrefixWriter {
    output: String,
    truncated: bool,
}

impl fmt::Write for DebugPrefixWriter {
    #[requires(true)]
    #[ensures(true)]
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.truncated {
            return Err(fmt::Error);
        }
        let remaining = DEBUG_MISMATCH_LIMIT.saturating_sub(self.output.chars().count());
        let mut chars = text.chars();
        self.output.extend(chars.by_ref().take(remaining));
        if chars.next().is_some() {
            self.truncated = true;
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn syntax_accepts_success_tree_refresh(syntax: &fixtures::SyntaxExpectation) -> bool {
    match syntax.status {
        ExpectationStatus::Success => syntax
            .xfail
            .as_ref()
            .is_none_or(|xfail| xfail.accepted_status == ExpectationStatus::Success),
        ExpectationStatus::Failure => syntax
            .xfail
            .as_ref()
            .is_some_and(|xfail| xfail.accepted_status == ExpectationStatus::Success),
        ExpectationStatus::Pending | ExpectationStatus::NotApplicable => false,
    }
}

#[requires(true)]
#[ensures(ret.is_err() || !paths.is_empty())]
fn partition_fixture_paths(paths: &mut Vec<PathBuf>, part: usize, parts: usize) -> Result<()> {
    if parts == 0 || part == 0 || part > parts {
        bail!("fixture part must be between 1 and the number of parts");
    }
    paths.sort();
    let mut index = 0usize;
    paths.retain(|_| {
        let selected = index % parts == part - 1;
        index += 1;
        selected
    });
    if paths.is_empty() {
        bail!("fixture part selected no paths");
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn fixture_test(args: FixtureRunArgs) -> Result<()> {
    let profile = merged_profile(&args)?;
    let backend = RuntimeFixtureBackend;
    let mut paths = fixture_paths(&args.root)
        .with_context(|| format!("listing fixtures under `{}`", args.root.display()))?;
    let jobs = args.jobs.unwrap_or_else(default_fixture_jobs);
    paths.retain(|path| path_matches_selector(&args.root, path, &profile.selector));
    if let (Some(part), Some(parts)) = (args.part, args.parts) {
        partition_fixture_paths(&mut paths, part, parts)?;
    }
    warn_if_large_debug_fixture_test(&args, &profile, paths.len());
    if !args.chunk_worker && should_spawn_fixture_test_chunks(&profile) {
        return fixture_test_subprocess_chunks(&args, &profile, &paths, jobs);
    }
    let failure_counter = AtomicUsize::new(0);
    let mut summary = RunSummary::default();
    for chunk in paths.chunks(FIXTURE_TEST_CHUNK_SIZE) {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(jobs)
            .build()
            .context("creating fixture-test thread pool")?;
        let chunk_summary = pool
            .install(|| {
                run_fixture_test_jobs(
                    &args.root,
                    &profile,
                    &backend,
                    chunk,
                    args.failure_samples,
                    &failure_counter,
                )
            })
            .with_context(|| format!("loading fixtures under `{}`", args.root.display()))?;
        summary.merge(chunk_summary);
        drop(pool);
        trim_fixture_worker_heap();
    }
    summary.selected_facets = profile.facets.len();
    print_fixture_test_summary(&summary);
    if args.part.is_some() && summary.selected_fixtures == 0 {
        bail!("fixture part selected no fixtures");
    }
    if summary.failed > 0 && !args.chunk_worker {
        bail!("fixture-test failed {} facet(s)", summary.failed);
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn syntax_parser_benchmark(args: SyntaxParserBenchmarkArgs) -> Result<()> {
    if args.iterations == 0 {
        bail!("--iterations must be positive");
    }
    if args.worker {
        return syntax_parser_benchmark_worker(args);
    }

    let exe = std::env::current_exe().context("resolving xtask executable")?;
    let mut all_results = Vec::new();
    let parsers = args.parser.map_or_else(
        || vec![SyntaxParserBenchmarkParser::Generated],
        |parser| vec![parser],
    );
    for parser in parsers {
        let mut parser_results = Vec::new();
        let fixture_chunks = if args.input_files.is_empty() {
            syntax_parser_benchmark_path_chunks(&args)?
        } else {
            Vec::new()
        };
        let input_file_chunks = if args.input_files.is_empty() {
            Vec::new()
        } else {
            syntax_parser_benchmark_input_file_chunks(&args)?
        };
        for iteration in 0..args.iterations {
            let mut chunk_results = Vec::new();
            for (chunk_index, chunk) in fixture_chunks.iter().enumerate() {
                let output =
                    syntax_parser_benchmark_fixture_worker_output(&exe, &args, parser, chunk)
                        .with_context(|| {
                            format!(
                                "running {} parser benchmark iteration {} chunk {}",
                                parser.as_str(),
                                iteration + 1,
                                chunk_index + 1
                            )
                        })?;
                let stdout = String::from_utf8_lossy(&output.stdout);
                if !output.status.success() {
                    bail!(
                        "{} parser benchmark worker failed with status {}; stdout: {}",
                        parser.as_str(),
                        output.status,
                        stdout.trim()
                    );
                }
                chunk_results.push(parse_syntax_parser_benchmark_summary(&stdout)?);
            }
            for (chunk_index, chunk) in input_file_chunks.iter().enumerate() {
                let output =
                    syntax_parser_benchmark_input_file_worker_output(&exe, &args, parser, chunk)
                        .with_context(|| {
                            format!(
                                "running {} parser benchmark iteration {} input chunk {}",
                                parser.as_str(),
                                iteration + 1,
                                chunk_index + 1
                            )
                        })?;
                let stdout = String::from_utf8_lossy(&output.stdout);
                if !output.status.success() {
                    bail!(
                        "{} parser benchmark worker failed with status {}; stdout: {}",
                        parser.as_str(),
                        output.status,
                        stdout.trim()
                    );
                }
                chunk_results.push(parse_syntax_parser_benchmark_summary(&stdout)?);
            }
            parser_results.push(SyntaxParserBenchmarkSummary::combine(
                parser,
                &chunk_results,
            ));
        }
        all_results.push((parser, parser_results));
    }

    print_syntax_parser_benchmark_report(&args, &all_results);
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|chunks| !chunks.is_empty()) || ret.is_err())]
fn syntax_parser_benchmark_path_chunks(
    args: &SyntaxParserBenchmarkArgs,
) -> Result<Vec<Vec<String>>> {
    let profile = syntax_parser_benchmark_profile(args)?;
    let mut paths = fixture_paths(&args.root)
        .with_context(|| format!("listing fixtures under `{}`", args.root.display()))?;
    paths.retain(|path| path_matches_selector(&args.root, path, &profile.selector));
    let selected = paths
        .into_iter()
        .map(|path| {
            path.strip_prefix(&args.root)
                .unwrap_or(&path)
                .to_string_lossy()
                .to_string()
        })
        .collect::<Vec<_>>();
    if selected.is_empty() {
        bail!("syntax parser benchmark selector matched no fixture files");
    }
    Ok(selected
        .chunks(SYNTAX_PARSER_BENCHMARK_CHUNK_SIZE)
        .map(|chunk| chunk.to_vec())
        .collect())
}

#[requires(!args.input_files.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|chunks| !chunks.is_empty()) || ret.is_err())]
fn syntax_parser_benchmark_input_file_chunks(
    args: &SyntaxParserBenchmarkArgs,
) -> Result<Vec<Vec<PathBuf>>> {
    if args.profile.is_some()
        || !args.path_prefixes.is_empty()
        || !args.paths.is_empty()
        || !args.ids.is_empty()
    {
        bail!(
            "--input-file cannot be combined with --profile, --path-prefix, --path, or --id selectors"
        );
    }
    for input_file in &args.input_files {
        if !input_file.is_file() {
            bail!(
                "syntax parser benchmark input file `{}` does not exist",
                input_file.display()
            );
        }
    }
    Ok(args
        .input_files
        .chunks(SYNTAX_PARSER_BENCHMARK_CHUNK_SIZE)
        .map(|chunk| chunk.to_vec())
        .collect())
}

#[requires(args.worker)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn syntax_parser_benchmark_worker(args: SyntaxParserBenchmarkArgs) -> Result<()> {
    let parser = args
        .parser
        .ok_or_else(|| anyhow::anyhow!("internal --worker mode requires --parser"))?;
    if !args.input_files.is_empty() {
        return syntax_parser_benchmark_worker_input_files(args, parser);
    }
    let profile = syntax_parser_benchmark_profile(&args)?;
    let mut paths = fixture_paths(&args.root)
        .with_context(|| format!("listing fixtures under `{}`", args.root.display()))?;
    paths.retain(|path| path_matches_selector(&args.root, path, &profile.selector));

    let resource_start = sample_benchmark_resource_usage();
    let started_at = Instant::now();
    let mut selected = 0usize;
    let mut benchmarked = 0usize;
    let mut parsed = 0usize;
    let mut skipped = 0usize;
    let mut morphology_errors = 0usize;
    let mut syntax_errors = 0usize;
    for path in paths {
        let fixture =
            load_fixture_path(&path).with_context(|| format!("loading `{}`", path.display()))?;
        if !fixture_matches_selector(&args.root, &fixture, &profile.selector) {
            continue;
        }
        selected += 1;
        let Some(expectation) = &fixture.test_case.expectations.syntax else {
            skipped += 1;
            continue;
        };
        if !syntax_accepts_success_tree_refresh(expectation) {
            skipped += 1;
            continue;
        }
        benchmarked += 1;
        let dialect = fixture
            .test_case
            .dialect_definition()
            .with_context(|| format!("resolving dialect for `{}`", fixture.test_case.id))?;
        let morphology_options =
            fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
        let words = match segment_words_with_modifiers_with_options_and_source_id(
            &fixture.test_case.lojban,
            &morphology_options,
            Some(SourceId("<fixture>".to_owned())),
        ) {
            Ok(words) => words,
            Err(_) => {
                morphology_errors += 1;
                continue;
            }
        };
        let syntax_options =
            syntax_parser_benchmark_parse_options(parser).with_dialect_definition(&dialect);
        let parsed_tree = run_syntax_parser_benchmark_parse(
            parser,
            &words,
            &fixture.test_case.lojban,
            &syntax_options,
        );
        match parsed_tree {
            Ok(()) => {
                parsed += 1;
            }
            Err(_) => {
                syntax_errors += 1;
            }
        }
        trim_fixture_worker_heap();
    }
    let wall_time = started_at.elapsed();
    let resources =
        BenchmarkResourceDelta::between(resource_start, sample_benchmark_resource_usage());
    let summary = SyntaxParserBenchmarkSummary {
        parser,
        selected,
        benchmarked,
        parsed,
        skipped,
        morphology_errors,
        syntax_errors,
        wall_time,
        resources,
    };
    println!("{}", summary.worker_line());
    if morphology_errors > 0 || syntax_errors > 0 {
        bail!(
            "{} parser benchmark saw morphology_errors={} syntax_errors={}",
            parser.as_str(),
            morphology_errors,
            syntax_errors
        );
    }
    Ok(())
}

#[requires(args.worker)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn syntax_parser_benchmark_worker_input_files(
    args: SyntaxParserBenchmarkArgs,
    parser: SyntaxParserBenchmarkParser,
) -> Result<()> {
    let resource_start = sample_benchmark_resource_usage();
    let started_at = Instant::now();
    let mut selected = 0usize;
    let mut benchmarked = 0usize;
    let mut parsed = 0usize;
    let skipped = 0usize;
    let mut morphology_errors = 0usize;
    let mut syntax_errors = 0usize;
    for path in args.input_files {
        selected += 1;
        benchmarked += 1;
        let source = fs::read_to_string(&path).with_context(|| {
            format!("reading syntax parser benchmark input `{}`", path.display())
        })?;
        let morphology_options = MorphologyOptions::default();
        let words = match segment_words_with_modifiers_with_options_and_source_id(
            &source,
            &morphology_options,
            Some(SourceId(path.display().to_string())),
        ) {
            Ok(words) => words,
            Err(_) => {
                morphology_errors += 1;
                continue;
            }
        };
        let syntax_options = syntax_parser_benchmark_parse_options(parser);
        match run_syntax_parser_benchmark_parse(parser, &words, &source, &syntax_options) {
            Ok(()) => parsed += 1,
            Err(_) => syntax_errors += 1,
        }
        trim_fixture_worker_heap();
    }
    let wall_time = started_at.elapsed();
    let resources =
        BenchmarkResourceDelta::between(resource_start, sample_benchmark_resource_usage());
    let summary = SyntaxParserBenchmarkSummary {
        parser,
        selected,
        benchmarked,
        parsed,
        skipped,
        morphology_errors,
        syntax_errors,
        wall_time,
        resources,
    };
    println!("{}", summary.worker_line());
    if morphology_errors > 0 || syntax_errors > 0 {
        bail!(
            "{} parser benchmark saw morphology_errors={} syntax_errors={}",
            parser.as_str(),
            morphology_errors,
            syntax_errors
        );
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn syntax_parser_benchmark_parse_options(_parser: SyntaxParserBenchmarkParser) -> ParseOptions {
    ParseOptions::default()
}

#[requires(true)]
#[ensures(true)]
fn run_syntax_parser_benchmark_parse(
    parser: SyntaxParserBenchmarkParser,
    words: &[WordLike],
    source: &str,
    syntax_options: &ParseOptions,
) -> Result<(), SyntaxError> {
    match parser {
        SyntaxParserBenchmarkParser::Generated => {
            parse_syntax_tree_generated_model_with_source_and_options(words, source, syntax_options)
                .map(drop)
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn syntax_parser_benchmark_profile(args: &SyntaxParserBenchmarkArgs) -> Result<FixtureProfile> {
    let run_args = FixtureRunArgs {
        root: args.root.clone(),
        profile: args.profile.clone(),
        facets: vec![Facet::Syntax],
        provenance: Vec::new(),
        tags: Vec::new(),
        ids: args.ids.clone(),
        path_prefixes: args.path_prefixes.clone(),
        paths: args.paths.clone(),
        cll_chapter: None,
        cll_appendix: None,
        cll_section: None,
        cll_section_id: None,
        cll_example: None,
        muplis_collection: None,
        muplis_item: None,
        muplis_form: None,
        jobs: None,
        failure_samples: None,
        part: None,
        parts: None,
        chunk_worker: false,
    };
    merged_profile(&run_args)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn syntax_parser_benchmark_fixture_worker_output(
    exe: &Path,
    args: &SyntaxParserBenchmarkArgs,
    parser: SyntaxParserBenchmarkParser,
    chunk_paths: &[String],
) -> Result<std::process::Output> {
    let mut command = ProcessCommand::new(exe);
    command
        .arg("syntax-parser-benchmark")
        .arg("--root")
        .arg(&args.root)
        .arg("--iterations")
        .arg("1")
        .arg("--worker")
        .arg("--parser")
        .arg(parser.as_str());
    if let Some(profile) = &args.profile {
        command.arg("--profile").arg(profile);
    }
    for id in &args.ids {
        command.arg("--id").arg(id);
    }
    for path in chunk_paths {
        command.arg("--path").arg(path);
    }
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .context("running syntax parser benchmark worker")
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn syntax_parser_benchmark_input_file_worker_output(
    exe: &Path,
    args: &SyntaxParserBenchmarkArgs,
    parser: SyntaxParserBenchmarkParser,
    input_files: &[PathBuf],
) -> Result<std::process::Output> {
    let mut command = ProcessCommand::new(exe);
    command
        .arg("syntax-parser-benchmark")
        .arg("--root")
        .arg(&args.root)
        .arg("--iterations")
        .arg("1")
        .arg("--worker")
        .arg("--parser")
        .arg(parser.as_str());
    for input_file in input_files {
        command.arg("--input-file").arg(input_file);
    }
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .context("running syntax parser benchmark worker")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|summary| !summary.parser.as_str().is_empty()) || ret.is_err())]
fn parse_syntax_parser_benchmark_summary(stdout: &str) -> Result<SyntaxParserBenchmarkSummary> {
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with(SYNTAX_PARSER_BENCHMARK_WORKER_PREFIX))
        .ok_or_else(|| anyhow::anyhow!("syntax parser benchmark worker did not print a summary"))?;
    let mut parser = None;
    let mut selected = None;
    let mut benchmarked = None;
    let mut parsed = None;
    let mut skipped = None;
    let mut morphology_errors = None;
    let mut syntax_errors = None;
    let mut wall_ns = None;
    let mut user_cpu_ns = None;
    let mut system_cpu_ns = None;
    let mut peak_rss_bytes = None;
    for part in line[SYNTAX_PARSER_BENCHMARK_WORKER_PREFIX.len()..].split_ascii_whitespace() {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        match key {
            "parser" => parser = Some(parse_syntax_parser_benchmark_parser(value)?),
            "selected" => selected = Some(parse_usize_field(key, value)?),
            "benchmarked" => benchmarked = Some(parse_usize_field(key, value)?),
            "parsed" => parsed = Some(parse_usize_field(key, value)?),
            "skipped" => skipped = Some(parse_usize_field(key, value)?),
            "morphology_errors" => morphology_errors = Some(parse_usize_field(key, value)?),
            "syntax_errors" => syntax_errors = Some(parse_usize_field(key, value)?),
            "wall_ns" => wall_ns = Some(parse_u128_field(key, value)?),
            "user_cpu_ns" => user_cpu_ns = parse_optional_u128_field(key, value)?,
            "system_cpu_ns" => system_cpu_ns = parse_optional_u128_field(key, value)?,
            "peak_rss_bytes" => peak_rss_bytes = parse_optional_u64_field(key, value)?,
            _ => {}
        }
    }
    Ok(SyntaxParserBenchmarkSummary {
        parser: parser.ok_or_else(|| anyhow::anyhow!("missing parser in benchmark summary"))?,
        selected: selected.ok_or_else(|| anyhow::anyhow!("missing selected count"))?,
        benchmarked: benchmarked.ok_or_else(|| anyhow::anyhow!("missing benchmarked count"))?,
        parsed: parsed.ok_or_else(|| anyhow::anyhow!("missing parsed count"))?,
        skipped: skipped.ok_or_else(|| anyhow::anyhow!("missing skipped count"))?,
        morphology_errors: morphology_errors
            .ok_or_else(|| anyhow::anyhow!("missing morphology error count"))?,
        syntax_errors: syntax_errors
            .ok_or_else(|| anyhow::anyhow!("missing syntax error count"))?,
        wall_time: duration_from_nanos_saturating(
            wall_ns.ok_or_else(|| anyhow::anyhow!("missing wall time"))?,
        ),
        resources: BenchmarkResourceDelta {
            user_cpu: user_cpu_ns.map(duration_from_nanos_saturating),
            system_cpu: system_cpu_ns.map(duration_from_nanos_saturating),
            peak_rss_bytes,
        },
    })
}

#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|_| true) || ret.is_err())]
fn parse_usize_field(name: &str, value: &str) -> Result<usize> {
    value
        .parse()
        .with_context(|| format!("parsing {name} value `{value}`"))
}

#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|_| true) || ret.is_err())]
fn parse_u128_field(name: &str, value: &str) -> Result<u128> {
    value
        .parse()
        .with_context(|| format!("parsing {name} value `{value}`"))
}

#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|_| true) || ret.is_err())]
fn parse_optional_u128_field(name: &str, value: &str) -> Result<Option<u128>> {
    if value == "none" {
        return Ok(None);
    }
    parse_u128_field(name, value).map(Some)
}

#[requires(!name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|_| true) || ret.is_err())]
fn parse_optional_u64_field(name: &str, value: &str) -> Result<Option<u64>> {
    if value == "none" {
        return Ok(None);
    }
    value
        .parse()
        .map(Some)
        .with_context(|| format!("parsing {name} value `{value}`"))
}

#[requires(!value.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|parser| parser.as_str() == value) || ret.is_err())]
fn parse_syntax_parser_benchmark_parser(value: &str) -> Result<SyntaxParserBenchmarkParser> {
    match value {
        "generated" => Ok(SyntaxParserBenchmarkParser::Generated),
        _ => bail!("unknown syntax parser benchmark parser `{value}`"),
    }
}

#[requires(true)]
#[ensures(true)]
fn print_syntax_parser_benchmark_report(
    args: &SyntaxParserBenchmarkArgs,
    results: &[(
        SyntaxParserBenchmarkParser,
        Vec<SyntaxParserBenchmarkSummary>,
    )],
) {
    println!("syntax parser benchmark:");
    println!("  root: {}", args.root.display());
    println!(
        "  profile: {}",
        args.profile.as_deref().unwrap_or("<default>")
    );
    if !args.path_prefixes.is_empty() {
        println!("  path-prefixes: {}", args.path_prefixes.join(", "));
    }
    if !args.paths.is_empty() {
        println!("  paths: {}", args.paths.join(", "));
    }
    if !args.ids.is_empty() {
        println!("  ids: {}", args.ids.join(", "));
    }
    if !args.input_files.is_empty() {
        let files = args
            .input_files
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>();
        println!("  input-files: {}", files.join(", "));
    }
    println!("  iterations: {}", args.iterations);
    for (parser, summaries) in results {
        print_syntax_parser_benchmark_parser_report(*parser, summaries);
    }
}

#[requires(!summaries.is_empty())]
#[ensures(true)]
fn print_syntax_parser_benchmark_parser_report(
    parser: SyntaxParserBenchmarkParser,
    summaries: &[SyntaxParserBenchmarkSummary],
) {
    let first = &summaries[0];
    println!("  {}:", parser.as_str());
    println!(
        "    items: selected={} benchmarked={} parsed={} skipped={} morphology-errors={} syntax-errors={}",
        first.selected,
        first.benchmarked,
        first.parsed,
        first.skipped,
        first.morphology_errors,
        first.syntax_errors
    );
    for (index, summary) in summaries.iter().enumerate() {
        println!(
            "    iteration {}: wall={} throughput={} cpu={} peak-rss={}",
            index + 1,
            format_benchmark_duration(summary.wall_time),
            format_benchmark_throughput(summary.parsed, summary.wall_time),
            format_benchmark_cpu(&summary.resources),
            format_optional_bytes(summary.resources.peak_rss_bytes)
        );
    }
    println!(
        "    mean: wall={} throughput={}",
        format_benchmark_duration(mean_duration(
            summaries.iter().map(|summary| summary.wall_time)
        )),
        format_benchmark_throughput(
            first.parsed,
            mean_duration(summaries.iter().map(|summary| summary.wall_time))
        )
    );
}

#[requires(true)]
#[ensures(true)]
fn mean_duration<I>(durations: I) -> Duration
where
    I: IntoIterator<Item = Duration>,
{
    let mut total = 0u128;
    let mut count = 0u128;
    for duration in durations {
        total = total.saturating_add(duration.as_nanos());
        count += 1;
    }
    if count == 0 {
        return Duration::ZERO;
    }
    duration_from_nanos_saturating(total / count)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn format_benchmark_duration(duration: Duration) -> String {
    format!("{:.3} ms", duration.as_secs_f64() * 1000.0)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn format_benchmark_throughput(count: usize, duration: Duration) -> String {
    if duration == Duration::ZERO {
        return "unavailable".to_owned();
    }
    format!("{:.1} items/s", count as f64 / duration.as_secs_f64())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn format_benchmark_cpu(resources: &BenchmarkResourceDelta) -> String {
    let Some(user_cpu) = resources.user_cpu else {
        return "unavailable".to_owned();
    };
    let Some(system_cpu) = resources.system_cpu else {
        return "unavailable".to_owned();
    };
    format!(
        "total={} user={} system={}",
        format_benchmark_duration(user_cpu.saturating_add(system_cpu)),
        format_benchmark_duration(user_cpu),
        format_benchmark_duration(system_cpu)
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn format_optional_bytes(bytes: Option<u64>) -> String {
    bytes
        .map(|bytes| format!("{:.1} MiB", bytes as f64 / 1_048_576.0))
        .unwrap_or_else(|| "unavailable".to_owned())
}

const SYNTAX_PARSER_BENCHMARK_WORKER_PREFIX: &str = "syntax-parser-benchmark-worker ";

#[derive(Debug, Clone)]
#[invariant(true)]
struct SyntaxParserBenchmarkSummary {
    parser: SyntaxParserBenchmarkParser,
    selected: usize,
    benchmarked: usize,
    parsed: usize,
    skipped: usize,
    morphology_errors: usize,
    syntax_errors: usize,
    wall_time: Duration,
    resources: BenchmarkResourceDelta,
}

impl SyntaxParserBenchmarkSummary {
    #[requires(!chunks.is_empty())]
    #[ensures(ret.parser == parser)]
    fn combine(parser: SyntaxParserBenchmarkParser, chunks: &[Self]) -> Self {
        let mut summary = Self {
            parser,
            selected: 0,
            benchmarked: 0,
            parsed: 0,
            skipped: 0,
            morphology_errors: 0,
            syntax_errors: 0,
            wall_time: Duration::ZERO,
            resources: BenchmarkResourceDelta::default(),
        };
        for chunk in chunks {
            summary.selected += chunk.selected;
            summary.benchmarked += chunk.benchmarked;
            summary.parsed += chunk.parsed;
            summary.skipped += chunk.skipped;
            summary.morphology_errors += chunk.morphology_errors;
            summary.syntax_errors += chunk.syntax_errors;
            summary.wall_time = summary.wall_time.saturating_add(chunk.wall_time);
            summary.resources = summary.resources.combine_sequential(chunk.resources);
        }
        summary
    }

    #[requires(true)]
    #[ensures(ret.starts_with(SYNTAX_PARSER_BENCHMARK_WORKER_PREFIX))]
    fn worker_line(&self) -> String {
        format!(
            "{SYNTAX_PARSER_BENCHMARK_WORKER_PREFIX}parser={} selected={} benchmarked={} parsed={} skipped={} morphology_errors={} syntax_errors={} wall_ns={} user_cpu_ns={} system_cpu_ns={} peak_rss_bytes={}",
            self.parser.as_str(),
            self.selected,
            self.benchmarked,
            self.parsed,
            self.skipped,
            self.morphology_errors,
            self.syntax_errors,
            self.wall_time.as_nanos(),
            format_optional_nanos(self.resources.user_cpu),
            format_optional_nanos(self.resources.system_cpu),
            self.resources
                .peak_rss_bytes
                .map(|bytes| bytes.to_string())
                .unwrap_or_else(|| "none".to_owned())
        )
    }
}

impl SyntaxParserBenchmarkParser {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn as_str(self) -> &'static str {
        match self {
            Self::Generated => "generated",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
#[invariant(true)]
struct BenchmarkResourceUsage {
    user_cpu: Option<Duration>,
    system_cpu: Option<Duration>,
    peak_rss_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default)]
#[invariant(true)]
struct BenchmarkResourceDelta {
    user_cpu: Option<Duration>,
    system_cpu: Option<Duration>,
    peak_rss_bytes: Option<u64>,
}

impl BenchmarkResourceDelta {
    #[requires(true)]
    #[ensures(true)]
    fn between(start: BenchmarkResourceUsage, end: BenchmarkResourceUsage) -> Self {
        Self {
            user_cpu: benchmark_duration_delta(start.user_cpu, end.user_cpu),
            system_cpu: benchmark_duration_delta(start.system_cpu, end.system_cpu),
            peak_rss_bytes: end.peak_rss_bytes,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn combine_sequential(self, other: Self) -> Self {
        Self {
            user_cpu: combine_optional_duration(self.user_cpu, other.user_cpu),
            system_cpu: combine_optional_duration(self.system_cpu, other.system_cpu),
            peak_rss_bytes: combine_optional_max(self.peak_rss_bytes, other.peak_rss_bytes),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn combine_optional_duration(left: Option<Duration>, right: Option<Duration>) -> Option<Duration> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.saturating_add(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn combine_optional_max(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn benchmark_duration_delta(start: Option<Duration>, end: Option<Duration>) -> Option<Duration> {
    Some(end?.saturating_sub(start?))
}

#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn sample_benchmark_resource_usage() -> BenchmarkResourceUsage {
    use std::mem::MaybeUninit;

    let mut usage = MaybeUninit::<libc::rusage>::uninit();
    // getrusage initializes the rusage buffer when it returns 0.
    let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if status != 0 {
        return BenchmarkResourceUsage::default();
    }
    let usage = unsafe { usage.assume_init() };
    BenchmarkResourceUsage {
        user_cpu: duration_from_timeval(usage.ru_utime),
        system_cpu: duration_from_timeval(usage.ru_stime),
        peak_rss_bytes: peak_rss_bytes_from_ru_maxrss(usage.ru_maxrss),
    }
}

#[cfg(not(unix))]
#[requires(true)]
#[ensures(true)]
fn sample_benchmark_resource_usage() -> BenchmarkResourceUsage {
    BenchmarkResourceUsage::default()
}

#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn duration_from_timeval(value: libc::timeval) -> Option<Duration> {
    let seconds = u64::try_from(value.tv_sec).ok()?;
    let microseconds = u32::try_from(value.tv_usec).ok()?;
    if microseconds >= 1_000_000 {
        return None;
    }
    Some(Duration::new(seconds, microseconds * 1_000))
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[requires(true)]
#[ensures(true)]
fn peak_rss_bytes_from_ru_maxrss(value: libc::c_long) -> Option<u64> {
    u64::try_from(value).ok()
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
#[requires(true)]
#[ensures(true)]
fn peak_rss_bytes_from_ru_maxrss(value: libc::c_long) -> Option<u64> {
    u64::try_from(value)
        .ok()
        .and_then(|kib| kib.checked_mul(1024))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn format_optional_nanos(duration: Option<Duration>) -> String {
    duration
        .map(|duration| duration.as_nanos().to_string())
        .unwrap_or_else(|| "none".to_owned())
}

#[requires(true)]
#[ensures(true)]
fn duration_from_nanos_saturating(nanos: u128) -> Duration {
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

#[requires(true)]
#[ensures(true)]
fn warn_if_large_debug_fixture_test(
    args: &FixtureRunArgs,
    profile: &FixtureProfile,
    selected_path_count: usize,
) {
    if !cfg!(debug_assertions) || args.chunk_worker {
        return;
    }
    let test_count = selected_path_count.saturating_mul(profile.facets.len());
    if test_count > DEBUG_LARGE_FIXTURE_TEST_WARNING_THRESHOLD {
        eprintln!(
            "warning: running {test_count} fixture facet test(s) in a debug xtask build is very slow; use `cargo run -r -p xtask-full -- fixture-test ...` for large runs, and reserve debug fixture tests for targeted debugging."
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn print_fixture_test_summary(summary: &RunSummary) {
    let line = FixtureTestSummaryLine::from_summary(summary);
    println!(
        "{}",
        serde_json::to_string(&line).expect("serializing fixture-test summary cannot fail")
    );
}

#[requires(true)]
#[ensures(true)]
fn should_spawn_fixture_test_chunks(profile: &FixtureProfile) -> bool {
    profile.facets.iter().any(|facet| {
        matches!(
            facet,
            Facet::Syntax
                | Facet::SemanticsRefs
                | Facet::VlaseiTree
                | Facet::GentufaTree
                | Facet::GentufaTreeShowElided
        )
    })
}

#[requires(true)]
#[ensures(true)]
fn fixture_test_subprocess_chunks(
    args: &FixtureRunArgs,
    profile: &FixtureProfile,
    paths: &[PathBuf],
    jobs: usize,
) -> Result<()> {
    let exe = std::env::current_exe().context("resolving xtask executable")?;
    let selected_paths = paths
        .iter()
        .filter(|path| path_matches_selector(&args.root, path, &profile.selector))
        .collect::<Vec<_>>();
    let mut summary = RunSummary::default();
    let mut remaining_failure_samples = args.failure_samples;
    for chunk in selected_paths.chunks(FIXTURE_TEST_SUBPROCESS_CHUNK_SIZE) {
        let output =
            fixture_test_chunk_output(&exe, args, profile, chunk, jobs, remaining_failure_samples)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            bail!(
                "fixture-test worker failed with status {}; stdout: {}",
                output.status,
                stdout.trim()
            );
        }
        let chunk_summary = parse_fixture_test_summary(&stdout)?;
        if let Some(remaining) = &mut remaining_failure_samples {
            *remaining = remaining.saturating_sub(chunk_summary.failed);
        }
        summary.merge(chunk_summary);
    }
    summary.selected_facets = profile.facets.len();
    print_fixture_test_summary(&summary);
    if args.part.is_some() && summary.selected_fixtures == 0 {
        bail!("fixture part selected no fixtures");
    }
    if summary.failed > 0 {
        bail!("fixture-test failed {} facet(s)", summary.failed);
    }
    Ok(())
}

#[requires(jobs > 0)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|output| !output.stdout.is_empty() || !output.status.success()))]
fn fixture_test_chunk_output(
    exe: &Path,
    args: &FixtureRunArgs,
    profile: &FixtureProfile,
    chunk: &[&PathBuf],
    jobs: usize,
    failure_samples: Option<usize>,
) -> Result<std::process::Output> {
    let mut command = ProcessCommand::new(exe);
    command
        .arg("fixture-test")
        .arg("--root")
        .arg(&args.root)
        .arg("--jobs")
        .arg(jobs.to_string())
        .arg("--chunk-worker");
    if let Some(failure_samples) = failure_samples {
        command
            .arg("--failure-samples")
            .arg(failure_samples.to_string());
    }
    for facet in &profile.facets {
        command.arg("--facet").arg(facet.to_string());
    }
    append_selector_args(&mut command, &profile.selector);
    for path in chunk {
        let path = *path;
        let relative = path.strip_prefix(&args.root).unwrap_or(path);
        command
            .arg("--path")
            .arg(relative.to_string_lossy().to_string());
    }
    let stdout_path = std::env::temp_dir().join(format!(
        "jbotci-fixture-test-worker-stdout-{}-{}.txt",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let stdout_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stdout_path)
        .with_context(|| {
            format!(
                "creating fixture-test worker stdout file `{}`",
                stdout_path.display()
            )
        })?;
    // Some fixture paths can leave inherited descriptors alive after the worker exits; a
    // file avoids waiting for pipe EOF while preserving the captured summary text.
    let status = match command
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::inherit())
        .status()
    {
        Ok(status) => status,
        Err(error) => {
            let _ = fs::remove_file(&stdout_path);
            return Err(error).context("running fixture-test worker");
        }
    };
    let stdout = fs::read(&stdout_path).with_context(|| {
        format!(
            "reading fixture-test worker stdout file `{}`",
            stdout_path.display()
        )
    })?;
    fs::remove_file(&stdout_path).with_context(|| {
        format!(
            "removing fixture-test worker stdout file `{}`",
            stdout_path.display()
        )
    })?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

/// Rebuild a selector as command-line arguments for a chunk worker.
///
/// Every field is destructured by name rather than read through `selector.x`,
/// with no `..` rest pattern anywhere: a worker that silently drops a
/// constraint runs the wrong fixtures and still reports success, and the full
/// unfiltered gate cannot see it. Adding a selector field therefore has to
/// fail to compile here until it is forwarded.
#[requires(true)]
#[ensures(true)]
fn append_selector_args(command: &mut ProcessCommand, selector: &FixtureSelector) {
    let data!(FixtureSelector {
        provenance,
        tags,
        ids,
        path_prefixes,
        paths,
        cll,
        muplis,
    }) = selector.as_data();
    for value in provenance {
        command.arg("--provenance").arg(value);
    }
    for value in tags {
        command.arg("--tag").arg(value);
    }
    for value in ids {
        command.arg("--id").arg(value);
    }
    for value in paths {
        command.arg("--path").arg(value);
    }
    for value in path_prefixes {
        command.arg("--path-prefix").arg(value);
    }
    if let Some(CllSelector {
        chapter,
        appendix,
        section_number,
        section_id,
        example_number,
        example_id,
    }) = cll
    {
        if let Some(chapter) = chapter {
            command.arg("--cll-chapter").arg(chapter.to_string());
        }
        if let Some(appendix) = appendix {
            command.arg("--cll-appendix").arg(appendix);
        }
        if let Some(section) = section_number {
            command.arg("--cll-section").arg(section);
        }
        if let Some(section) = section_id {
            command.arg("--cll-section-id").arg(section);
        }
        if let Some(example) = example_id {
            command.arg("--cll-example").arg(example);
        } else if let Some(example) = example_number {
            command.arg("--cll-example").arg(example);
        }
    }
    if let Some(MuplisSelector {
        collection_id,
        item_id,
        form,
    }) = muplis
    {
        if let Some(collection) = collection_id {
            command.arg("--muplis-collection").arg(collection);
        }
        if let Some(item) = item_id {
            command.arg("--muplis-item").arg(item);
        }
        if let Some(form) = form {
            command.arg("--muplis-form").arg(form.to_string());
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|summary| summary.total_results() == summary.passed + summary.failed + summary.skipped + summary.xfailed) || ret.is_err())]
fn parse_fixture_test_summary(stdout: &str) -> Result<RunSummary> {
    let line = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .ok_or_else(|| anyhow::anyhow!("fixture-test worker did not print a summary"))?;
    let summary: FixtureTestSummaryLine =
        serde_json::from_str(line).context("parsing fixture-test worker JSON summary")?;
    Ok(summary.into_summary())
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureTestSummaryLine {
    fixtures: usize,
    facets: usize,
    passed: usize,
    xfailed: usize,
    failed: usize,
    skipped: usize,
}

impl FixtureTestSummaryLine {
    #[requires(true)]
    #[ensures(ret.fixtures == summary.selected_fixtures)]
    fn from_summary(summary: &RunSummary) -> Self {
        Self {
            fixtures: summary.selected_fixtures,
            facets: summary.selected_facets,
            passed: summary.passed,
            xfailed: summary.xfailed,
            failed: summary.failed,
            skipped: summary.skipped,
        }
    }

    #[requires(true)]
    #[ensures(ret.selected_fixtures == self.fixtures)]
    fn into_summary(self) -> RunSummary {
        RunSummary {
            selected_fixtures: self.fixtures,
            selected_facets: self.facets,
            passed: self.passed,
            failed: self.failed,
            skipped: self.skipped,
            xfailed: self.xfailed,
        }
    }
}

#[derive(Debug, Default)]
#[invariant(true)]
struct VectorStats {
    selected: usize,
    parsed: usize,
    failed: usize,
    fields: BTreeMap<String, FieldLengths>,
}

#[derive(Debug, Default)]
#[invariant(true)]
struct FieldLengths {
    lengths: Vec<usize>,
}

impl VectorStats {
    #[requires(true)]
    #[ensures(self.selected >= old(self.selected))]
    fn merge(&mut self, other: VectorStats) {
        self.selected += other.selected;
        self.parsed += other.parsed;
        self.failed += other.failed;
        for (field, mut lengths) in other.fields {
            self.fields
                .entry(field)
                .or_default()
                .lengths
                .append(&mut lengths.lengths);
        }
    }

    #[requires(!field.is_empty())]
    #[ensures(self.fields.contains_key(field))]
    fn record_field_length(&mut self, field: &str, length: usize) {
        self.fields
            .entry(field.to_owned())
            .or_default()
            .lengths
            .push(length);
    }
}

#[requires(true)]
#[ensures(true)]
fn fixture_vector_stats(args: FixtureVectorStatsArgs) -> Result<()> {
    let paths = fixture_paths(&args.root)
        .with_context(|| format!("listing fixtures under `{}`", args.root.display()))?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(args.jobs.unwrap_or_else(default_fixture_jobs))
        .build()
        .context("creating fixture-vector-stats thread pool")?;
    let stats = pool
        .install(|| {
            paths
                .par_iter()
                .map(|path| fixture_vector_stats_for_path(path))
                .try_reduce(VectorStats::default, |mut left, right| {
                    left.merge(right);
                    Ok(left)
                })
        })
        .with_context(|| format!("loading fixtures under `{}`", args.root.display()))?;
    print_vector_stats(&stats, args.min_count);
    Ok(())
}

#[requires(path.components().next().is_some())]
#[ensures(true)]
fn fixture_vector_stats_for_path(path: &Path) -> Result<VectorStats> {
    let fixture = load_fixture_path(path)?;
    let mut stats = VectorStats {
        selected: 1,
        ..VectorStats::default()
    };
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(_) => {
            stats.failed = 1;
            return Ok(stats);
        }
    };
    let morphology_options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = match segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    ) {
        Ok(words) => words,
        Err(_) => {
            stats.failed = 1;
            return Ok(stats);
        }
    };
    let parsed = match parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => parsed,
        Err(_) => {
            stats.failed = 1;
            return Ok(stats);
        }
    };
    let value = serde_json::to_value(&parsed).context("serializing parse tree")?;
    stats.parsed = 1;
    record_json_array_lengths(&value, &mut Vec::new(), &mut stats);
    Ok(stats)
}

#[requires(true)]
#[ensures(true)]
fn record_json_array_lengths(
    value: &serde_json::Value,
    path: &mut Vec<String>,
    stats: &mut VectorStats,
) {
    match value {
        serde_json::Value::Array(items) => {
            if let Some(field) = vector_field_path(path) {
                stats.record_field_length(&field, items.len());
            }
            path.push("[]".to_owned());
            for item in items {
                record_json_array_lengths(item, path, stats);
            }
            path.pop();
        }
        serde_json::Value::Object(object) => {
            for (key, item) in object {
                path.push(key.clone());
                record_json_array_lengths(item, path, stats);
                path.pop();
            }
        }
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn vector_field_path(path: &[String]) -> Option<String> {
    let last = path.last()?;
    if last == "span" || last == "source_span" {
        return None;
    }
    Some(path.join("."))
}

#[requires(true)]
#[ensures(true)]
fn print_vector_stats(stats: &VectorStats, min_count: usize) {
    println!(
        "fixtures={}, parsed={}, failed={}",
        stats.selected, stats.parsed, stats.failed
    );
    println!("field\tcount\tmin\tp50\tp90\tp95\tp99\tmax\tavg");
    for (field, lengths) in &stats.fields {
        if lengths.lengths.len() < min_count {
            continue;
        }
        let summary = summarize_lengths(&lengths.lengths);
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.2}",
            field,
            summary.count,
            summary.min,
            summary.p50,
            summary.p90,
            summary.p95,
            summary.p99,
            summary.max,
            summary.average
        );
    }
}

#[derive(Debug)]
#[invariant(true)]
struct LengthSummary {
    count: usize,
    min: usize,
    p50: usize,
    p90: usize,
    p95: usize,
    p99: usize,
    max: usize,
    average: f64,
}

#[requires(!lengths.is_empty())]
#[ensures(ret.count == lengths.len())]
fn summarize_lengths(lengths: &[usize]) -> LengthSummary {
    let mut sorted = lengths.to_vec();
    sorted.sort_unstable();
    let sum = sorted.iter().sum::<usize>();
    LengthSummary {
        count: sorted.len(),
        min: sorted[0],
        p50: percentile(&sorted, 50),
        p90: percentile(&sorted, 90),
        p95: percentile(&sorted, 95),
        p99: percentile(&sorted, 99),
        max: *sorted
            .last()
            .expect("precondition guarantees non-empty lengths"),
        average: sum as f64 / sorted.len() as f64,
    }
}

#[requires(!sorted.is_empty())]
#[requires(percentile <= 100)]
#[ensures(ret >= sorted[0])]
fn percentile(sorted: &[usize], percentile: usize) -> usize {
    let index = ((sorted.len() - 1) * percentile).div_ceil(100);
    sorted[index]
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|summary| summary.total_results() == summary.selected_fixtures * profile.facets.len()))]
fn run_fixture_test_jobs<B: FixtureBackend + Sync>(
    root: &Path,
    profile: &FixtureProfile,
    backend: &B,
    paths: &[PathBuf],
    failure_samples: Option<usize>,
    failure_counter: &AtomicUsize,
) -> Result<RunSummary, fixtures::FixtureError> {
    paths
        .par_iter()
        .map(|path| {
            if !path_matches_selector(root, path, &profile.selector) {
                return Ok(RunSummary::default());
            }
            let fixture = load_fixture_path(path)?;
            let mut summary = RunSummary::default();
            if fixture_matches_selector(root, &fixture, &profile.selector) {
                summary.selected_fixtures = 1;
                for facet in &profile.facets {
                    let result = backend.run(&fixture, *facet);
                    if result.status == fixtures::FacetStatus::Failed {
                        let sample_index = failure_counter.fetch_add(1, Ordering::Relaxed);
                        if should_print_fixture_failure(failure_samples, sample_index) {
                            eprintln!(
                                "{}\t{}\t{}\t{}",
                                fixture.test_case.id,
                                facet,
                                fixture.path.display(),
                                result.message.as_deref().unwrap_or("failed")
                            );
                        }
                    }
                    summary.record_result(&result);
                }
            }
            trim_fixture_worker_heap();
            Ok(summary)
        })
        .try_reduce(RunSummary::default, |mut left, right| {
            left.merge(right);
            Ok(left)
        })
}

#[requires(true)]
#[ensures(true)]
fn should_print_fixture_failure(failure_samples: Option<usize>, sample_index: usize) -> bool {
    failure_samples.is_none_or(|limit| sample_index < limit)
}

#[requires(true)]
#[ensures(true)]
fn path_matches_selector(root: &Path, path: &Path, selector: &FixtureSelector) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let relative_text = relative.to_string_lossy();
    (selector.path_prefixes.is_empty()
        || selector
            .path_prefixes
            .iter()
            .any(|prefix| relative_text.starts_with(prefix)))
        && (selector.paths.is_empty() || selector.paths.iter().any(|path| path == &relative_text))
}

#[requires(true)]
#[ensures(true)]
fn trim_fixture_worker_heap() {
    // Raw/tree fixture facets create very large transient strings. glibc often
    // keeps those freed arenas mapped, so long corpus sweeps can hit the
    // process memory limit even when no Rust values are retained.
    #[cfg(target_os = "linux")]
    unsafe {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        let _ = malloc_trim(0);
    }
}

#[requires(true)]
#[ensures(ret > 0)]
fn default_fixture_jobs() -> usize {
    DEFAULT_TEST_JOBS
}

const FIXTURE_TEST_CHUNK_SIZE: usize = 8;
const FIXTURE_TEST_SUBPROCESS_CHUNK_SIZE: usize = 64;
const FIXTURE_REWRITE_SUBPROCESS_CHUNK_SIZE: usize = 64;
const SYNTAX_PARSER_BENCHMARK_CHUNK_SIZE: usize = 256;
const DEBUG_LARGE_FIXTURE_TEST_WARNING_THRESHOLD: usize = 100;
const DEFAULT_TEST_JOBS: usize = 16;

#[requires(true)]
#[ensures(true)]
fn merged_profile(args: &FixtureRunArgs) -> Result<FixtureProfile> {
    let profile = match &args.profile {
        Some(name) => load_profile(&args.root, name)
            .with_context(|| format!("loading fixture profile `{name}`"))?,
        None => FixtureProfile::default(),
    };
    let mut profile = profile.into_data();
    profile.selector = merge_cli_selector(profile.selector, args);
    if !args.facets.is_empty() {
        profile.facets = args.facets.clone();
    }
    Ok(FixtureProfile::from_data(profile))
}

#[requires(true)]
#[ensures(true)]
fn merge_cli_selector(selector: FixtureSelector, args: &FixtureRunArgs) -> FixtureSelector {
    let mut selector = selector.into_data();
    selector.provenance.extend(args.provenance.clone());
    selector.tags.extend(args.tags.clone());
    selector.ids.extend(args.ids.clone());
    selector.path_prefixes.extend(args.path_prefixes.clone());
    selector.paths.extend(args.paths.clone());
    if args.cll_chapter.is_some()
        || args.cll_appendix.is_some()
        || args.cll_section.is_some()
        || args.cll_section_id.is_some()
        || args.cll_example.is_some()
    {
        let mut cll = selector.cll.take().unwrap_or_default();
        if let Some(chapter) = args.cll_chapter {
            cll.chapter = Some(chapter);
        }
        if let Some(appendix) = &args.cll_appendix {
            cll.appendix = Some(appendix.clone());
        }
        if let Some(section) = &args.cll_section {
            cll.section_number = Some(section.clone());
        }
        if let Some(section) = &args.cll_section_id {
            cll.section_id = Some(section.clone());
        }
        if let Some(example) = &args.cll_example {
            if example.starts_with('c') {
                cll.example_id = Some(example.clone());
            } else {
                cll.example_number = Some(example.clone());
            }
        }
        selector.cll = Some(cll);
    }
    if args.muplis_collection.is_some() || args.muplis_item.is_some() || args.muplis_form.is_some()
    {
        let mut muplis = selector.muplis.take().unwrap_or_default();
        if let Some(collection) = &args.muplis_collection {
            muplis.collection_id = Some(collection.clone());
        }
        if let Some(item) = &args.muplis_item {
            muplis.item_id = Some(item.clone());
        }
        if let Some(form) = args.muplis_form {
            muplis.form = Some(form);
        }
        selector.muplis = Some(muplis);
    }
    FixtureSelector::from_data(selector)
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|path| path.is_absolute()))]
fn absolute_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .context("resolving current directory")?
            .join(path))
    }
}

#[requires(v0_root.is_absolute() || v0_root.components().next().is_some())]
#[requires(output.is_absolute() || output.components().next().is_some())]
#[ensures(true)]
fn run_v0_exporter(v0_root: &Path, output: &Path) -> Result<()> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating `{}`", parent.display()))?;
    }
    let status = ProcessCommand::new("cabal")
        .args([
            "--project-file=cabal.host.project",
            "run",
            "exe:v1-fixture-export",
            "--",
            "--output",
        ])
        .arg(output)
        .current_dir(v0_root)
        .status()
        .with_context(|| format!("failed to run v0 exporter in `{}`", v0_root.display()))?;
    check_status(status, "cabal run exe:v1-fixture-export")
}

#[requires(!command.is_empty(), "checked command name must not be empty")]
#[ensures(true)]
fn check_status(status: ExitStatus, command: &str) -> Result<()> {
    if status.success() {
        Ok(())
    } else {
        bail!("`{command}` failed with status {status}")
    }
}

#[invariant(true)]
struct RuntimeFixtureBackend;

#[contract_trait]
impl FixtureBackend for RuntimeFixtureBackend {
    #[requires(true)]
    #[ensures(true)]
    fn run(&self, fixture: &LoadedTestCase, facet: Facet) -> FacetResult {
        let Some(status) = expectation_status(fixture, facet) else {
            return FacetResult::skipped(format!("fixture has no {facet} expectation"));
        };
        if matches!(
            status,
            ExpectationStatus::Pending | ExpectationStatus::NotApplicable
        ) {
            return FacetResult::skipped(format!("{facet} expectation is {status:?}"));
        }
        match facet {
            Facet::Morphology => run_morphology_fixture(fixture),
            Facet::Jvozba => run_jvozba_fixture(fixture),
            Facet::Syntax => run_syntax_fixture(fixture),
            Facet::SemanticsRefs => run_semantics_refs_fixture(fixture),
            Facet::VlaseiBrackets => {
                run_vlasei_brackets_fixture(fixture, LojbanOrthography::Latin, "vlasei brackets")
            }
            Facet::VlaseiBracketsCyrillic => run_vlasei_brackets_fixture(
                fixture,
                LojbanOrthography::Cyrillic,
                "vlasei brackets cyrillic",
            ),
            Facet::VlaseiBracketsZbalermorna => run_vlasei_brackets_fixture(
                fixture,
                LojbanOrthography::Zbalermorna,
                "vlasei brackets zbalermorna",
            ),
            Facet::VlaseiTree => run_vlasei_tree_fixture(fixture),
            Facet::VlaseiJson => run_vlasei_json_fixture(fixture),
            Facet::GentufaBrackets => run_gentufa_brackets_fixture(fixture),
            Facet::GentufaTree => run_gentufa_tree_fixture(fixture),
            Facet::GentufaJson => run_gentufa_json_fixture(fixture),
            Facet::GentufaBracketsShowElided => run_gentufa_brackets_show_elided_fixture(fixture),
            Facet::GentufaTreeShowElided => run_gentufa_tree_show_elided_fixture(fixture),
            Facet::GentufaJsonShowElided => run_gentufa_json_show_elided_fixture(fixture),
        }
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_vlasei_brackets_fixture(
    fixture: &LoadedTestCase,
    orthography: LojbanOrthography,
    label: &str,
) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.vlasei.as_ref())
        .and_then(|output| output.brackets.as_ref())
        .and_then(|brackets| brackets.expectation_for_orthography(orthography))
    else {
        return FacetResult::skipped(format!("fixture has no {label} expectation"));
    };
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
    };
    let options = match fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect) {
        Ok(options) => options,
        Err(error) => return FacetResult::failed(error.to_string()),
    };
    let words = match segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    ) {
        Ok(words) => words,
        Err(error) => return FacetResult::failed(format!("morphology error: {error}")),
    };
    match render_vlasei_brackets_words_fixture(fixture, &words, orthography) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => {
            run_vlasei_brackets_round_trip(fixture, &options, &words, &actual)
        }
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            label,
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!("{label} render error: {error}")),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_vlasei_brackets_round_trip(
    fixture: &LoadedTestCase,
    options: &MorphologyOptions,
    expected_words: &[jbotci_morphology::WordLike],
    rendered: &str,
) -> FacetResult {
    let actual_words = match segment_words_with_modifiers_with_options_and_source_id(
        rendered,
        options,
        Some(SourceId("<fixture-round-trip>".to_owned())),
    ) {
        Ok(words) => words,
        Err(error) => {
            return FacetResult::failed(format!(
                "vlasei brackets round-trip morphology error: {error}"
            ));
        }
    };
    if actual_words.len() != expected_words.len() {
        return FacetResult::failed(format!(
            "vlasei brackets round-trip word count mismatch for {}: expected {}, got {}",
            fixture.test_case.id,
            expected_words.len(),
            actual_words.len()
        ));
    }
    for (index, (expected, actual)) in expected_words.iter().zip(actual_words.iter()).enumerate() {
        if !word_like_syntax_eq(expected, actual) {
            return FacetResult::failed(format!(
                "vlasei brackets round-trip word mismatch for {} at index {index}: expected {expected:?}, got {actual:?}",
                fixture.test_case.id
            ));
        }
    }
    FacetResult::passed()
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_vlasei_tree_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.vlasei.as_ref())
        .and_then(|output| output.tree.as_ref())
    else {
        return FacetResult::skipped("fixture has no vlasei tree expectation");
    };
    let words = match render_vlasei_words_fixture(fixture) {
        Ok(words) => words,
        Err(error) => return FacetResult::failed(error),
    };
    match render_vlasei_tree_words_fixture(fixture, &words) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "vlasei tree",
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!("vlasei tree render error: {error}")),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_vlasei_json_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.vlasei.as_ref())
        .and_then(|output| output.json.as_ref())
    else {
        return FacetResult::skipped("fixture has no vlasei JSON expectation");
    };
    let words = match render_vlasei_words_fixture(fixture) {
        Ok(words) => words,
        Err(error) => return FacetResult::failed(error),
    };
    match render_vlasei_json_words_fixture(&words) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "vlasei JSON",
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!("vlasei JSON render error: {error}")),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_brackets_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .and_then(|output| output.brackets.as_ref())
    else {
        return FacetResult::skipped("fixture has no gentufa brackets expectation");
    };
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
    };
    let options = match fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect) {
        Ok(options) => options,
        Err(error) => return FacetResult::failed(error.to_string()),
    };
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = match segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    ) {
        Ok(words) => words,
        Err(error) => return FacetResult::failed(format!("morphology error: {error}")),
    };
    let parsed = match parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => parsed,
        Err(error) => return FacetResult::failed(format!("syntax error: {error}")),
    };
    match pretty_generated_fixture_brackets(fixture, &parsed, false) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => {
            run_gentufa_brackets_round_trip(fixture, &options, &syntax_options, &parsed, &actual)
        }
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "brackets",
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!("brackets render error: {error}")),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_brackets_round_trip(
    fixture: &LoadedTestCase,
    morphology_options: &MorphologyOptions,
    syntax_options: &ParseOptions,
    expected: &jbotci_syntax::generated_model::TextSyntax,
    rendered: &str,
) -> FacetResult {
    let words = match segment_words_with_modifiers_with_options_and_source_id(
        rendered,
        morphology_options,
        Some(SourceId("<fixture-round-trip>".to_owned())),
    ) {
        Ok(words) => words,
        Err(error) => {
            return FacetResult::failed(format!(
                "gentufa brackets round-trip morphology error: {error}"
            ));
        }
    };
    let actual = match parse_syntax_tree_generated_model_with_source_and_options(
        words.as_ref(),
        rendered,
        syntax_options,
    ) {
        Ok(parsed) => parsed,
        Err(error) => {
            return FacetResult::failed(format!(
                "gentufa brackets round-trip syntax error: {error}"
            ));
        }
    };
    match generated_syntax_tree_eq_ignoring_spans(expected, &actual) {
        Ok(true) => FacetResult::passed(),
        Ok(false) => FacetResult::failed(format!(
            "gentufa brackets round-trip syntax tree mismatch for {}",
            fixture.test_case.id
        )),
        Err(error) => FacetResult::failed(format!(
            "gentufa brackets round-trip syntax tree serialization error for {}: {error}",
            fixture.test_case.id
        )),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn generated_syntax_tree_eq_ignoring_spans(
    left: &jbotci_syntax::generated_model::TextSyntax,
    right: &jbotci_syntax::generated_model::TextSyntax,
) -> Result<bool> {
    let mut left =
        serde_json::to_value(left).context("serializing expected generated syntax tree")?;
    let mut right =
        serde_json::to_value(right).context("serializing actual generated syntax tree")?;
    remove_source_span_fields(&mut left);
    remove_source_span_fields(&mut right);
    Ok(left == right)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_tree_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .and_then(|output| output.tree.as_ref())
    else {
        return FacetResult::skipped("fixture has no gentufa tree expectation");
    };
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
    };
    let options = match fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect) {
        Ok(options) => options,
        Err(error) => return FacetResult::failed(error.to_string()),
    };
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = match segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    ) {
        Ok(words) => words,
        Err(error) => return FacetResult::failed(format!("morphology error: {error}")),
    };
    let parsed = match parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => parsed,
        Err(error) => return FacetResult::failed(format!("syntax error: {error}")),
    };
    match pretty_generated_fixture_tree(fixture, &parsed, false) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "gentufa tree",
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!("tree render error: {error}")),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_json_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .and_then(|output| output.json.as_ref())
    else {
        return FacetResult::skipped("fixture has no gentufa JSON expectation");
    };
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
    };
    let options = match fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect) {
        Ok(options) => options,
        Err(error) => return FacetResult::failed(error.to_string()),
    };
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = match segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    ) {
        Ok(words) => words,
        Err(error) => return FacetResult::failed(format!("morphology error: {error}")),
    };
    let parsed = match parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => parsed,
        Err(error) => return FacetResult::failed(format!("syntax error: {error}")),
    };
    match compact_generated_fixture_json(&parsed, false) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "gentufa JSON",
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!("gentufa JSON render error: {error}")),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_brackets_show_elided_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .and_then(|output| output.show_elided.as_ref())
        .and_then(|output| output.brackets.as_ref())
    else {
        return FacetResult::skipped("fixture has no gentufa brackets show-elided expectation");
    };
    let parsed = match parse_gentufa_fixture_tree(fixture) {
        Ok(parsed) => parsed,
        Err(error) => return FacetResult::failed(error),
    };
    match pretty_generated_fixture_brackets(fixture, &parsed, true) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "gentufa brackets show-elided",
            expectation,
            &actual,
        )),
        Err(error) => FacetResult::failed(format!(
            "gentufa brackets show-elided render error: {error}"
        )),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_tree_show_elided_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .and_then(|output| output.show_elided.as_ref())
        .and_then(|output| output.tree.as_ref())
    else {
        return FacetResult::skipped("fixture has no gentufa tree show-elided expectation");
    };
    let parsed = match parse_gentufa_fixture_tree(fixture) {
        Ok(parsed) => parsed,
        Err(error) => return FacetResult::failed(error),
    };
    match pretty_generated_fixture_tree(fixture, &parsed, true) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "gentufa tree show-elided",
            expectation,
            &actual,
        )),
        Err(error) => {
            FacetResult::failed(format!("gentufa tree show-elided render error: {error}"))
        }
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_gentufa_json_show_elided_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .output
        .as_ref()
        .and_then(|output| output.gentufa.as_ref())
        .and_then(|output| output.show_elided.as_ref())
        .and_then(|output| output.json.as_ref())
    else {
        return FacetResult::skipped("fixture has no gentufa JSON show-elided expectation");
    };
    let parsed = match parse_gentufa_fixture_tree(fixture) {
        Ok(parsed) => parsed,
        Err(error) => return FacetResult::failed(error),
    };
    match compact_generated_fixture_json(&parsed, true) {
        Ok(actual) if text_expectation_matches(expectation, &actual) => FacetResult::passed(),
        Ok(actual) => FacetResult::failed(format_text_expectation_mismatch(
            "gentufa JSON show-elided",
            expectation,
            &actual,
        )),
        Err(error) => {
            FacetResult::failed(format!("gentufa JSON show-elided render error: {error}"))
        }
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn parse_gentufa_fixture_tree(
    fixture: &LoadedTestCase,
) -> std::result::Result<Box<jbotci_syntax::generated_model::TextSyntax>, String> {
    let dialect = fixture
        .test_case
        .dialect_definition()
        .map_err(|error| format!("dialect error: {error}"))?;
    let options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
        .map_err(|error| error.to_string())?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .map_err(|error| format!("morphology error: {error}"))?;
    parse_syntax_tree_generated_model_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    )
    .map_err(|error| format!("syntax error: {error}"))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_semantics_refs_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = fixture
        .test_case
        .expectations
        .semantics
        .as_ref()
        .and_then(|semantics| semantics.refs.as_ref())
    else {
        return FacetResult::skipped("fixture has no semantic refs expectation");
    };
    if matches!(
        expectation.status,
        ExpectationStatus::Pending | ExpectationStatus::NotApplicable
    ) {
        return FacetResult::skipped(format!(
            "semantic refs expectation is {:?}",
            expectation.status
        ));
    }
    let actual = semantics_refs_fixture_result(fixture);
    match actual {
        Ok(actual) if expectation.status == ExpectationStatus::Success => {
            let Some(expected_raw) = &expectation.raw else {
                return FacetResult::failed("semantic refs success expectation has no raw value");
            };
            if text_expectation_matches(expected_raw, &actual) {
                FacetResult::passed()
            } else {
                FacetResult::failed(format_text_expectation_mismatch(
                    "semantic refs",
                    expected_raw,
                    &actual,
                ))
            }
        }
        Ok(actual) if expectation.status == ExpectationStatus::Failure => {
            FacetResult::failed(format!(
                "semantic refs unexpectedly succeeded with `{}`",
                truncate_for_mismatch(&actual)
            ))
        }
        Err(error) if expectation.status == ExpectationStatus::Failure => {
            let Some(expected_error) = &expectation.error else {
                return FacetResult::failed("semantic refs failure expectation has no error");
            };
            if text_expectation_matches(expected_error, &error) {
                FacetResult::passed()
            } else {
                FacetResult::failed(format_text_expectation_mismatch(
                    "semantic refs error",
                    expected_error,
                    &error,
                ))
            }
        }
        Err(error) => FacetResult::failed(error),
        Ok(_) => FacetResult::failed(format!(
            "semantic refs expectation has unsupported status {:?}",
            expectation.status
        )),
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
fn semantics_refs_fixture_result(fixture: &LoadedTestCase) -> std::result::Result<String, String> {
    let dialect = fixture
        .test_case
        .dialect_definition()
        .map_err(|error| format!("dialect error: {error}"))?;
    let options = fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
        .map_err(|error| error.to_string())?;
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let words = segment_words_with_modifiers_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    )
    .map_err(|error| format!("morphology error: {error}"))?;
    let parsed = parse_syntax_tree_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    )
    .map_err(|error| format!("syntax error: {error}"))?;
    analyze_generated_references(
        &parsed.parse_tree,
        parsed.features,
        &jbotci_interrupt::CancellationToken::never(),
    )
    .map_err(|error| format!("semantic refs error: {error}"))
    .and_then(|analysis| {
        analysis
            .fixture_projection_json()
            .map_err(|error| format!("semantic refs render error: {error}"))
    })
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_jvozba_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = &fixture.test_case.expectations.jvozba else {
        return FacetResult::skipped("fixture has no jvozba expectation");
    };
    let inputs = expectation
        .inputs
        .iter()
        .map(jvozba_input_from_fixture)
        .collect::<Vec<_>>();
    let result = jbotci_jvozba::build_best_jvozba_detailed(
        jvozba_mode_from_fixture(expectation.mode),
        jbotci_dictionary_data::english(),
        &inputs,
        &jbotci_interrupt::CancellationToken::never(),
    );
    match expectation.status {
        ExpectationStatus::Success => {
            let actual = match result {
                Ok(actual) => actual,
                Err(error) => {
                    return FacetResult::failed(format!(
                        "jvozba should succeed, got error: {error}"
                    ));
                }
            };
            let Some(expected) = expectation.output.as_ref() else {
                return FacetResult::failed("jvozba success expectation has no output");
            };
            if actual.word != expected.word {
                return FacetResult::failed(format_text_mismatch(
                    "jvozba word",
                    &expected.word,
                    &actual.word,
                ));
            }
            if let Some(message) = jvozba_segments_mismatch(&actual.segments, &expected.segments) {
                return FacetResult::failed(message);
            }
            if let Some(message) = jvozba_parse_back_mismatch(expectation.mode, expected) {
                return FacetResult::failed(message);
            }
            FacetResult::passed()
        }
        ExpectationStatus::Failure => match result {
            Ok(actual) => FacetResult::failed(format!(
                "expected jvozba failure, got `{}`",
                truncate_for_mismatch(&actual.word)
            )),
            Err(error) => {
                if let Some(expected) = expectation.error.as_ref() {
                    let actual = error.to_string();
                    if text_expectation_matches(expected, &actual) {
                        FacetResult::passed()
                    } else {
                        FacetResult::failed(format_text_expectation_mismatch(
                            "jvozba error",
                            expected,
                            &actual,
                        ))
                    }
                } else {
                    FacetResult::passed()
                }
            }
        },
        ExpectationStatus::Pending | ExpectationStatus::NotApplicable => {
            FacetResult::skipped(format!("jvozba expectation is {:?}", expectation.status))
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn jvozba_mode_from_fixture(mode: fixtures::JvozbaFixtureMode) -> jbotci_jvozba::JvozbaMode {
    match mode {
        fixtures::JvozbaFixtureMode::Lujvo => jbotci_jvozba::JvozbaMode::Lujvo,
        fixtures::JvozbaFixtureMode::Cmevla => jbotci_jvozba::JvozbaMode::Cmevla,
    }
}

#[requires(true)]
#[ensures(true)]
fn jvozba_input_from_fixture(input: &fixtures::JvozbaFixtureInput) -> jbotci_jvozba::JvozbaInput {
    match input {
        fixtures::JvozbaFixtureInput::Word { text } => {
            jbotci_jvozba::JvozbaInput::Word(text.clone())
        }
        fixtures::JvozbaFixtureInput::FixedRafsi { text } => {
            jbotci_jvozba::JvozbaInput::FixedRafsi(text.clone())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn jvozba_segments_mismatch(
    actual: &[jbotci_jvozba::JvozbaSegment],
    expected: &[fixtures::JvozbaSegmentExpectation],
) -> Option<String> {
    if actual.len() != expected.len() {
        return Some(format!(
            "jvozba segment count mismatch: expected {}, got {}",
            expected.len(),
            actual.len()
        ));
    }
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        let actual_kind = jvozba_segment_kind_to_fixture(actual.kind);
        if actual_kind != expected.kind {
            return Some(format!(
                "jvozba segment {index} kind mismatch for `{}`: expected {:?}, got {:?}",
                expected.text, expected.kind, actual_kind
            ));
        }
        if actual.text != expected.text {
            return Some(format!(
                "jvozba segment {index} text mismatch: expected `{}`, got `{}`",
                truncate_for_mismatch(&expected.text),
                truncate_for_mismatch(&actual.text)
            ));
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn jvozba_segment_kind_to_fixture(
    kind: jbotci_jvozba::JvozbaSegmentKind,
) -> fixtures::JvozbaSegmentKindExpectation {
    match kind {
        jbotci_jvozba::JvozbaSegmentKind::Rafsi => fixtures::JvozbaSegmentKindExpectation::Rafsi,
        jbotci_jvozba::JvozbaSegmentKind::Hyphen => fixtures::JvozbaSegmentKindExpectation::Hyphen,
    }
}

#[requires(true)]
#[ensures(true)]
fn jvozba_parse_back_mismatch(
    mode: fixtures::JvozbaFixtureMode,
    expected: &fixtures::JvozbaOutputExpectation,
) -> Option<String> {
    let words = match jbotci_morphology::segment_words_with_modifiers(&expected.word) {
        Ok(words) => words,
        Err(error) => return Some(format!("jvozba output did not parse back: {error}")),
    };
    let [word_like] = words.as_slice() else {
        return Some(format!(
            "jvozba output parsed back as {} word(s), expected one",
            words.len()
        ));
    };
    let Some(word) = word_like.bare_word() else {
        return Some("jvozba output parsed back as a non-bare word".to_owned());
    };
    match mode {
        fixtures::JvozbaFixtureMode::Lujvo => {
            if word.kind() != jbotci_morphology::WordKind::Lujvo {
                return Some(format!(
                    "jvozba output parsed back as {}, expected lujvo",
                    word.kind()
                ));
            }
            let Some(parts) = word.lujvo_parts() else {
                return Some("jvozba output parsed back without lujvo parts".to_owned());
            };
            if parts.len() != expected.segments.len() {
                return Some(format!(
                    "jvozba parse-back part count mismatch: expected {}, got {}",
                    expected.segments.len(),
                    parts.len()
                ));
            }
            for (index, (part, segment)) in parts.iter().zip(&expected.segments).enumerate() {
                if !jbotci_morphology::canonical_text_eq(part.phonemes().as_str(), &segment.text) {
                    return Some(format!(
                        "jvozba parse-back part {index} mismatch: expected `{}`, got `{}`",
                        truncate_for_mismatch(&segment.text),
                        truncate_for_mismatch(part.phonemes().as_str())
                    ));
                }
            }
            None
        }
        fixtures::JvozbaFixtureMode::Cmevla => {
            if word.kind() == jbotci_morphology::WordKind::Cmevla {
                None
            } else {
                Some(format!(
                    "jvozba output parsed back as {}, expected cmevla",
                    word.kind()
                ))
            }
        }
    }
}

#[requires(!label.is_empty())]
#[ensures(!ret.is_empty())]
fn format_text_mismatch(label: &str, expected: &str, actual: &str) -> String {
    format!(
        "{label} mismatch: expected `{}`, got `{}`",
        truncate_for_mismatch(expected),
        truncate_for_mismatch(actual)
    )
}

#[requires(!label.is_empty())]
#[ensures(!ret.is_empty())]
fn format_text_expectation_mismatch(
    label: &str,
    expected: &fixtures::TextExpectation,
    actual: &str,
) -> String {
    let expected_description = match (&expected.sha256, expected.text.is_empty()) {
        (Some(sha256), true) => format!("sha256:{sha256}"),
        _ => truncate_for_mismatch(&expected.text),
    };
    let actual_description = if expected.sha256.is_some() {
        format!(
            "{} (sha256:{})",
            truncate_for_mismatch(actual),
            sha256_hex(actual.as_bytes())
        )
    } else {
        truncate_for_mismatch(actual)
    };
    format!("{label} mismatch: expected `{expected_description}`, got `{actual_description}`")
}

#[requires(true)]
#[ensures(ret.len() <= text.len() + 3)]
fn truncate_for_mismatch(text: &str) -> String {
    let mut output = text.chars().take(DEBUG_MISMATCH_LIMIT).collect::<String>();
    if output.len() < text.len() {
        output.push_str("...");
    }
    output
}

const DEBUG_MISMATCH_LIMIT: usize = 512;

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_syntax_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = &fixture.test_case.expectations.syntax else {
        return FacetResult::skipped("fixture has no syntax expectation");
    };
    let diagnostics_for = |status| {
        expectation.diagnostics.as_ref().filter(|_| {
            expectation.status == status
                || expectation
                    .xfail
                    .as_ref()
                    .is_some_and(|xfail| xfail.accepted_status == status)
        })
    };
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
    };
    let options = match fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect) {
        Ok(options) => options,
        Err(error) => return FacetResult::failed(error.to_string()),
    };
    let syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    );
    let attempt = attempt.into_data();
    let morphology_warning_diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );
    let words = match attempt.result {
        Ok(words) => words,
        Err(error) => {
            if let Some(expected_diagnostics) = diagnostics_for(ExpectationStatus::Failure) {
                let mut actual = morphology_warning_diagnostics.clone();
                actual.extend(morphology_error_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &error,
                ));
                if *expected_diagnostics != actual {
                    return FacetResult::failed(format!(
                        "syntax-blocking morphology diagnostics mismatch: expected {:?}, got {actual:?}",
                        expected_diagnostics
                    ));
                }
            }
            return finish_syntax_fixture(
                fixture,
                match expectation.status {
                    ExpectationStatus::Failure => {
                        syntax_xfail_result(expectation, ExpectationStatus::Failure, true)
                            .unwrap_or_else(FacetResult::passed)
                    }
                    ExpectationStatus::Success => {
                        syntax_xfail_result(expectation, ExpectationStatus::Failure, true)
                            .unwrap_or_else(|| {
                                FacetResult::failed(format!(
                                    "syntax blocked by morphology error: {error}"
                                ))
                            })
                    }
                    ExpectationStatus::Pending | ExpectationStatus::NotApplicable => {
                        FacetResult::skipped(format!(
                            "syntax expectation is {:?}",
                            expectation.status
                        ))
                    }
                },
            );
        }
    };

    let strict_result = match parse_syntax_tree_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    ) {
        Ok(parsed) => {
            if let Some(expected_diagnostics) = diagnostics_for(ExpectationStatus::Success) {
                let mut actual = morphology_warning_diagnostics.clone();
                actual.extend(syntax_warning_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &parsed.warnings,
                ));
                if *expected_diagnostics != actual {
                    return FacetResult::failed(format!(
                        "syntax diagnostics mismatch: expected {:?}, got {actual:?}",
                        expected_diagnostics
                    ));
                }
            }
            match expectation.status {
                ExpectationStatus::Success => {
                    if expectation.raw.is_none() && expectation.diagnostics.is_some() {
                        syntax_xfail_result(expectation, ExpectationStatus::Success, true)
                            .unwrap_or_else(FacetResult::passed)
                    } else {
                        let Some(expected_raw) = &expectation.raw else {
                            return FacetResult::failed(
                                "syntax success expectation has no raw tree",
                            );
                        };
                        if debug_value_matches_expectation(&parsed.parse_tree, expected_raw) {
                            syntax_xfail_result(expectation, ExpectationStatus::Success, true)
                                .unwrap_or_else(FacetResult::passed)
                        } else if expectation.xfail.is_some()
                            && expectation.xfail.as_ref().is_some_and(|xfail| {
                                xfail.accepted_status == ExpectationStatus::Success
                            })
                        {
                            FacetResult::failed(
                                "syntax xfail accepted success, but raw tree did not match",
                            )
                        } else {
                            FacetResult::failed(format_text_expectation_mismatch(
                                "syntax raw",
                                expected_raw,
                                &format_debug_prefix(&parsed.parse_tree),
                            ))
                        }
                    }
                }
                ExpectationStatus::Failure => {
                    if expectation
                        .xfail
                        .as_ref()
                        .is_some_and(|xfail| xfail.accepted_status == ExpectationStatus::Success)
                    {
                        let Some(expected_raw) = &expectation.raw else {
                            return FacetResult::failed("syntax success xfail has no raw tree");
                        };
                        if debug_value_matches_expectation(&parsed.parse_tree, expected_raw) {
                            syntax_xfail_result(expectation, ExpectationStatus::Success, true)
                            .unwrap_or_else(|| {
                                FacetResult::failed(
                                    "syntax xfail unexpectedly missing accepted success metadata",
                                )
                            })
                        } else {
                            FacetResult::failed(format!(
                                "syntax xfail accepted success, but {}",
                                format_text_expectation_mismatch(
                                    "syntax raw",
                                    expected_raw,
                                    &format_debug_prefix(&parsed.parse_tree),
                                )
                            ))
                        }
                    } else {
                        FacetResult::failed("expected syntax failure, got success")
                    }
                }
                ExpectationStatus::Pending | ExpectationStatus::NotApplicable => {
                    FacetResult::skipped(format!("syntax expectation is {:?}", expectation.status))
                }
            }
        }
        Err(SyntaxError::InvalidPreparedTokenOrder(error)) => {
            FacetResult::failed(error.to_string())
        }
        Err(SyntaxError::NotImplemented) => {
            FacetResult::failed("syntax parser returned NotImplemented")
        }
        Err(SyntaxError::Interrupted) => FacetResult::failed("syntax parser was interrupted"),
        Err(error @ SyntaxError::Parse { .. }) => {
            if let Some(expected_diagnostics) = diagnostics_for(ExpectationStatus::Failure) {
                let mut actual = morphology_warning_diagnostics.clone();
                actual.extend(syntax_error_diagnostic_expectation_items(
                    &fixture.test_case.lojban,
                    &error,
                ));
                if *expected_diagnostics != actual {
                    return FacetResult::failed(format!(
                        "syntax diagnostics mismatch: expected {:?}, got {actual:?}",
                        expected_diagnostics
                    ));
                }
            }
            match expectation.status {
                ExpectationStatus::Success => {
                    syntax_xfail_result(expectation, ExpectationStatus::Failure, true)
                        .unwrap_or_else(|| {
                            FacetResult::failed(format!("syntax parse error: {error}"))
                        })
                }
                ExpectationStatus::Failure => {
                    syntax_xfail_result(expectation, ExpectationStatus::Failure, true)
                        .unwrap_or_else(FacetResult::passed)
                }
                ExpectationStatus::Pending | ExpectationStatus::NotApplicable => {
                    FacetResult::skipped(format!("syntax expectation is {:?}", expectation.status))
                }
            }
        }
    };
    finish_syntax_fixture(fixture, strict_result)
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn finish_syntax_fixture(fixture: &LoadedTestCase, strict_result: FacetResult) -> FacetResult {
    if matches!(
        strict_result.status,
        fixtures::FacetStatus::Passed | fixtures::FacetStatus::Xfailed
    ) && let Some(recovered) = &fixture
        .test_case
        .expectations
        .syntax
        .as_ref()
        .unwrap()
        .recovered
    {
        let result = run_recovered_syntax_fixture(fixture, recovered);
        if result.status != fixtures::FacetStatus::Passed {
            return result;
        }
    }
    strict_result
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_recovered_syntax_fixture(
    fixture: &LoadedTestCase,
    expectation: &fixtures::RecoveredExpectation,
) -> FacetResult {
    let dialect = match fixture.test_case.dialect_definition() {
        Ok(dialect) => dialect,
        Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
    };
    let morphology_options =
        match fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect) {
            Ok(options) => options,
            Err(error) => return FacetResult::failed(error.to_string()),
        };
    let mut syntax_options = ParseOptions::default().with_dialect_definition(&dialect);
    if let Some(max_errors) = expectation.max_errors {
        syntax_options = syntax_options.with_max_recovery_errors(max_errors);
    }
    let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
        &fixture.test_case.lojban,
        &morphology_options,
        Some(SourceId("<fixture>".to_owned())),
    );
    let attempt = attempt.into_data();
    let words = match attempt.result {
        Ok(words) => words,
        Err(error) => {
            return FacetResult::failed(format!(
                "recovered syntax blocked by morphology error: {error}"
            ));
        }
    };
    let recovered = parse_syntax_tree_recovered_with_source_and_options(
        &words,
        &fixture.test_case.lojban,
        &syntax_options,
    )
    .expect("an uninterrupted recovered parse returns a tree");
    let actual_status = if recovered.errors.is_empty() {
        ExpectationStatus::Success
    } else {
        ExpectationStatus::Failure
    };
    if expectation.status != actual_status {
        return FacetResult::failed(format!(
            "recovered syntax status mismatch: expected {:?}, got {:?}",
            expectation.status, actual_status
        ));
    }
    let mut diagnostics = morphology_warning_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &attempt.warnings,
    );
    diagnostics.extend(recovered_syntax_diagnostic_expectation_items(
        &fixture.test_case.lojban,
        &recovered,
    ));
    diagnostics.sort_by_key(|diagnostic| {
        (
            diagnostic.byte_span[0],
            diagnostic.byte_span[1],
            diagnostic.code.clone(),
        )
    });
    if expectation.diagnostics != diagnostics {
        return FacetResult::failed(format!(
            "recovered syntax diagnostics mismatch: expected {:?}, got {diagnostics:?}",
            expectation.diagnostics
        ));
    }
    if let Some(expected_raw) = &expectation.raw
        && !debug_value_matches_expectation(recovered.parse_tree.as_ref(), expected_raw)
    {
        return FacetResult::failed(format_text_expectation_mismatch(
            "recovered syntax raw",
            expected_raw,
            &format_debug_prefix(recovered.parse_tree.as_ref()),
        ));
    }
    if let Some(expected_tree) = &expectation.tree {
        let actual_tree = recovered_syntax_tree_expectation(&recovered);
        if *expected_tree != actual_tree {
            return FacetResult::failed(format!(
                "recovered syntax tree mismatch: expected {expected_tree:?}, got {actual_tree:?}",
            ));
        }
    }
    FacetResult::passed()
}

#[requires(true)]
#[ensures(true)]
fn recovered_syntax_tree_expectation(
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
) -> fixtures::RecoveredTreeExpectation {
    let mut visitor = RecoveredSyntaxTreeExpectationVisitor::default();
    jbotci_syntax::generated_model::recovered::TreeNode::visit_in_order(
        recovered.parse_tree.as_ref(),
        &mut visitor,
    );
    new!(struct fixtures::RecoveredTreeExpectation {
        valid_tokens: visitor.valid_tokens,
        recovery_items: visitor.recovery_items,
    })
}

#[derive(Default)]
#[invariant(true)]
struct RecoveredSyntaxTreeExpectationVisitor {
    valid_tokens: Vec<String>,
    recovery_items: Vec<fixtures::RecoveredTreeRecoveryItemExpectation>,
    recovery_projection: jbotci_tree::RecoveryProjection,
}

impl<'tree> jbotci_tree::TreeVisitor<'tree> for RecoveredSyntaxTreeExpectationVisitor {
    type Node = jbotci_syntax::generated_model::recovered::NodeRef<'tree>;
    type Atom = jbotci_syntax::generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let jbotci_syntax::generated_model::recovered::AtomRef::Token(token) = atom;
        self.recovery_projection.separate();
        let token = token.core_word().to_string();
        let token = token
            .split_once(':')
            .map_or(token.as_str(), |(_kind, text)| text)
            .to_owned();
        self.valid_tokens.push(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        if !self.recovery_projection.include(item) {
            return;
        }
        let mut byte_spans = Vec::new();
        item.visit_source_spans(&mut |span| {
            byte_spans.push([span.byte_start, span.byte_end]);
        });
        self.recovery_items
            .push(new!(struct fixtures::RecoveredTreeRecoveryItemExpectation {
                kind: recovered_tree_item_kind(item.recovery_item_kind()),
                error_index: item.recovery_error_index(),
                byte_spans,
            }));
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_tree_item_kind(
    kind: jbotci_tree::RecoveryItemKind,
) -> fixtures::RecoveredTreeRecoveryItemKindExpectation {
    match kind {
        jbotci_tree::RecoveryItemKind::Invalid => {
            fixtures::RecoveredTreeRecoveryItemKindExpectation::Invalid
        }
        jbotci_tree::RecoveryItemKind::Missing => {
            fixtures::RecoveredTreeRecoveryItemKindExpectation::Missing
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_syntax_diagnostic_expectation_items(
    source: &str,
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
) -> Vec<fixtures::DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(source);
    recovered
        .warnings
        .iter()
        .map(|warning| {
            let diagnostic = warning
                .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source);
            fixtures::DiagnosticExpectation::from_diagnostic(source, &diagnostic)
        })
        .chain(recovered.errors.iter().map(|error| {
            let diagnostic = error
                .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source);
            fixtures::DiagnosticExpectation::from_diagnostic(source, &diagnostic)
        }))
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(FacetResult::is_valid))]
fn syntax_xfail_result(
    expectation: &fixtures::SyntaxExpectation,
    actual_status: ExpectationStatus,
    actual_matches_status_payload: bool,
) -> Option<FacetResult> {
    let xfail = expectation.xfail.as_ref()?;
    if actual_status == expectation.status && actual_matches_status_payload {
        return Some(FacetResult::failed(format!(
            "syntax xfail unexpectedly passed; remove xfail metadata. Reason was: {}",
            xfail.reason
        )));
    }
    if actual_status == xfail.accepted_status && actual_matches_status_payload {
        return Some(FacetResult::xfailed(format!(
            "{}: {}",
            xfail.source, xfail.reason
        )));
    }
    Some(FacetResult::failed(format!(
        "syntax xfail expected {:?}, got {:?}",
        xfail.accepted_status, actual_status
    )))
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_morphology_fixture(fixture: &LoadedTestCase) -> FacetResult {
    let Some(expectation) = &fixture.test_case.expectations.morphology else {
        return FacetResult::skipped("fixture has no morphology expectation");
    };
    let strict_result = match expectation.status {
        ExpectationStatus::Success => {
            let options = match fixture.test_case.dialect_definition().and_then(|dialect| {
                fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
            }) {
                Ok(options) => options,
                Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
            };
            let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
                &fixture.test_case.lojban,
                &options,
                Some(SourceId("<fixture>".to_owned())),
            );
            let attempt = attempt.into_data();
            match attempt.result {
                Ok(actual) => {
                    if let Some(expected_diagnostics) = &expectation.diagnostics {
                        let diagnostics = morphology_warning_diagnostic_expectation_items(
                            &fixture.test_case.lojban,
                            &attempt.warnings,
                        );
                        if *expected_diagnostics != diagnostics {
                            return FacetResult::failed(format!(
                                "morphology diagnostics mismatch: expected {:?}, got {diagnostics:?}",
                                expected_diagnostics
                            ));
                        }
                    }
                    if expectation.raw.is_none() && expectation.diagnostics.is_some() {
                        FacetResult::passed()
                    } else if expectation
                        .raw
                        .as_ref()
                        .is_some_and(|raw| debug_value_matches_expectation(&actual, raw))
                    {
                        FacetResult::passed()
                    } else {
                        let Some(expected_raw) = expectation.raw.as_ref() else {
                            return FacetResult::failed(
                                "morphology success expectation has no raw",
                            );
                        };
                        FacetResult::failed(format_text_expectation_mismatch(
                            "morphology raw",
                            expected_raw,
                            &format_debug_prefix(&actual),
                        ))
                    }
                }
                Err(error) => FacetResult::failed(format!("morphology error: {error}")),
            }
        }
        ExpectationStatus::Failure => {
            let options = match fixture.test_case.dialect_definition().and_then(|dialect| {
                fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
            }) {
                Ok(options) => options,
                Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
            };
            match segment_words_with_modifiers_with_options_and_source_id(
                &fixture.test_case.lojban,
                &options,
                Some(SourceId("<fixture>".to_owned())),
            ) {
                Ok(actual) => FacetResult::failed(format!(
                    "expected morphology failure, got {} word(s)",
                    actual.len()
                )),
                Err(error) => {
                    if let Some(expected_diagnostics) = &expectation.diagnostics {
                        let actual = morphology_error_diagnostic_expectation_items(
                            &fixture.test_case.lojban,
                            &error,
                        );
                        if *expected_diagnostics == actual {
                            FacetResult::passed()
                        } else {
                            FacetResult::failed(format!(
                                "morphology diagnostics mismatch: expected {:?}, got {actual:?}",
                                expected_diagnostics
                            ))
                        }
                    } else {
                        FacetResult::passed()
                    }
                }
            }
        }
        ExpectationStatus::Pending | ExpectationStatus::NotApplicable => FacetResult::skipped(
            format!("morphology expectation is {:?}", expectation.status),
        ),
    };
    if strict_result.status != fixtures::FacetStatus::Passed {
        return strict_result;
    }
    if let Some(recovered) = &expectation.recovered {
        run_recovered_morphology_fixture(fixture, recovered)
    } else {
        strict_result
    }
}

#[requires(fixture.test_case.is_valid_fixture_metadata())]
#[ensures(ret.is_valid())]
fn run_recovered_morphology_fixture(
    fixture: &LoadedTestCase,
    expectation: &fixtures::RecoveredExpectation,
) -> FacetResult {
    let options =
        match fixture.test_case.dialect_definition().and_then(|dialect| {
            fixtures::fixture_morphology_options(&fixture.test_case.id, &dialect)
        }) {
            Ok(options) => options,
            Err(error) => return FacetResult::failed(format!("dialect error: {error}")),
        };
    let recovered = segment_words_with_modifiers_recovered_with_options_and_source_id(
        &fixture.test_case.lojban,
        &options,
        Some(SourceId("<fixture>".to_owned())),
    );
    let actual_status = if recovered.errors.is_empty() {
        ExpectationStatus::Success
    } else {
        ExpectationStatus::Failure
    };
    if expectation.status != actual_status {
        return FacetResult::failed(format!(
            "recovered morphology status mismatch: expected {:?}, got {:?}",
            expectation.status, actual_status
        ));
    }
    let diagnostics =
        recovered_morphology_diagnostic_expectation_items(&fixture.test_case.lojban, &recovered);
    if expectation.diagnostics != diagnostics {
        return FacetResult::failed(format!(
            "recovered morphology diagnostics mismatch: expected {:?}, got {diagnostics:?}",
            expectation.diagnostics
        ));
    }
    if let Some(expected_raw) = &expectation.raw
        && !debug_value_matches_expectation(&recovered.words, expected_raw)
    {
        return FacetResult::failed(format_text_expectation_mismatch(
            "recovered morphology raw",
            expected_raw,
            &format_debug_prefix(&recovered.words),
        ));
    }
    FacetResult::passed()
}

#[requires(true)]
#[ensures(true)]
fn recovered_morphology_diagnostic_expectation_items(
    source: &str,
    recovered: &jbotci_morphology::RecoveredMorphologySegmentation,
) -> Vec<fixtures::DiagnosticExpectation> {
    let indexed_source = IndexedSource::borrowed(source);
    let mut diagnostics = recovered
        .warnings
        .iter()
        .map(|warning| {
            let diagnostic = warning
                .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                .expect("morphology warning offsets belong to the fixture source");
            fixtures::DiagnosticExpectation::from_diagnostic(source, &diagnostic)
        })
        .chain(recovered.errors.iter().map(|error| {
            let diagnostic = error
                .to_indexed_diagnostic(Some(SourceId("<fixture>".to_owned())), &indexed_source)
                .expect("morphology error offsets belong to the fixture source");
            fixtures::DiagnosticExpectation::from_diagnostic(source, &diagnostic)
        }))
        .collect::<Vec<_>>();
    diagnostics.sort_by_key(|diagnostic| {
        (
            diagnostic.byte_span[0],
            diagnostic.byte_span[1],
            diagnostic.code.clone(),
        )
    });
    diagnostics
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|status| matches!(status, ExpectationStatus::Success | ExpectationStatus::Failure | ExpectationStatus::Pending | ExpectationStatus::NotApplicable)))]
fn expectation_status(fixture: &LoadedTestCase, facet: Facet) -> Option<ExpectationStatus> {
    let expectations = &fixture.test_case.expectations;
    match facet {
        Facet::Morphology => expectations.morphology.as_ref().map(|value| value.status),
        Facet::Jvozba => expectations.jvozba.as_ref().map(|value| value.status),
        Facet::Syntax => expectations.syntax.as_ref().map(|value| value.status),
        Facet::SemanticsRefs => expectations
            .semantics
            .as_ref()
            .and_then(|semantics| semantics.refs.as_ref())
            .map(|value| value.status),
        Facet::VlaseiBrackets => expectations
            .output
            .as_ref()
            .and_then(|output| output.vlasei.as_ref())
            .and_then(|output| output.brackets.as_ref())
            .and_then(|brackets| brackets.expectation_for_orthography(LojbanOrthography::Latin))
            .map(|_| ExpectationStatus::Success),
        Facet::VlaseiBracketsCyrillic => expectations
            .output
            .as_ref()
            .and_then(|output| output.vlasei.as_ref())
            .and_then(|output| output.brackets.as_ref())
            .and_then(|brackets| brackets.expectation_for_orthography(LojbanOrthography::Cyrillic))
            .map(|_| ExpectationStatus::Success),
        Facet::VlaseiBracketsZbalermorna => expectations
            .output
            .as_ref()
            .and_then(|output| output.vlasei.as_ref())
            .and_then(|output| output.brackets.as_ref())
            .and_then(|brackets| {
                brackets.expectation_for_orthography(LojbanOrthography::Zbalermorna)
            })
            .map(|_| ExpectationStatus::Success),
        Facet::VlaseiTree => expectations
            .output
            .as_ref()
            .and_then(|output| output.vlasei.as_ref())
            .and_then(|output| output.tree.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::VlaseiJson => expectations
            .output
            .as_ref()
            .and_then(|output| output.vlasei.as_ref())
            .and_then(|output| output.json.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::GentufaBrackets => expectations
            .output
            .as_ref()
            .and_then(|output| output.gentufa.as_ref())
            .and_then(|output| output.brackets.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::GentufaTree => expectations
            .output
            .as_ref()
            .and_then(|output| output.gentufa.as_ref())
            .and_then(|output| output.tree.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::GentufaJson => expectations
            .output
            .as_ref()
            .and_then(|output| output.gentufa.as_ref())
            .and_then(|output| output.json.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::GentufaBracketsShowElided => expectations
            .output
            .as_ref()
            .and_then(|output| output.gentufa.as_ref())
            .and_then(|output| output.show_elided.as_ref())
            .and_then(|output| output.brackets.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::GentufaTreeShowElided => expectations
            .output
            .as_ref()
            .and_then(|output| output.gentufa.as_ref())
            .and_then(|output| output.show_elided.as_ref())
            .and_then(|output| output.tree.as_ref())
            .map(|_| ExpectationStatus::Success),
        Facet::GentufaJsonShowElided => expectations
            .output
            .as_ref()
            .and_then(|output| output.gentufa.as_ref())
            .and_then(|output| output.show_elided.as_ref())
            .and_then(|output| output.json.as_ref())
            .map(|_| ExpectationStatus::Success),
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn xfail_recovery_message_is_checked() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let mut fixture =
            load_fixture_path(root.join("muplis/collection-18/1148-front.toml")).unwrap();
        let recovered: fixtures::RecoveredExpectation = toml::from_str(r#"
            status = "failure"
            diagnostics = [{ severity = "error", code = "syntax.unexpected-brivla", byte-span = [11, 16], source-text = "morji", message = "unexpected brivla" }]
        "#).unwrap();
        fixture
            .test_case
            .expectations
            .syntax
            .as_mut()
            .unwrap()
            .recovered = Some(recovered);
        assert_eq!(
            run_syntax_fixture(&fixture).status,
            fixtures::FacetStatus::Xfailed
        );
        let wrong: fixtures::RecoveredExpectation = toml::from_str(r#"
            status = "failure"
            diagnostics = [{ severity = "error", code = "syntax.unexpected-brivla", byte-span = [11, 16], source-text = "morji", message = "wrong" }]
        "#).unwrap();
        fixture
            .test_case
            .expectations
            .syntax
            .as_mut()
            .unwrap()
            .recovered = Some(wrong);
        assert_eq!(
            run_syntax_fixture(&fixture).status,
            fixtures::FacetStatus::Failed
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_blocked_syntax_checks_recovery() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let mut fixture =
            load_fixture_path(root.join("cll/chapter-03/section-3.8/c3e8d7.toml")).unwrap();
        let recovered: fixtures::RecoveredExpectation =
            toml::from_str("status = 'success'").unwrap();
        fixture
            .test_case
            .expectations
            .syntax
            .as_mut()
            .unwrap()
            .recovered = Some(recovered);
        let result = run_syntax_fixture(&fixture);
        assert_eq!(result.status, fixtures::FacetStatus::Failed);
        assert!(
            result
                .message
                .unwrap()
                .contains("recovered syntax blocked by morphology")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_success_rejects_error_with_matching_diagnostics() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let mut fixture =
            load_fixture_path(root.join("cll/chapter-03/section-3.8/c3e8d7.toml")).unwrap();
        let diagnostics = fixture
            .test_case
            .expectations
            .syntax
            .as_ref()
            .unwrap()
            .diagnostics
            .clone();
        fixture.test_case.expectations.morphology = Some(fixtures::MorphologyExpectation {
            status: ExpectationStatus::Success,
            raw: None,
            diagnostics,
            recovered: None,
        });
        assert_eq!(
            run_morphology_fixture(&fixture).status,
            fixtures::FacetStatus::Failed
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_xfail_compares_diagnostics_for_success_and_morphology_failure() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        for relative in [
            "corpus/camxes/5921.toml",
            "cll/chapter-03/section-3.8/c3e8d7.toml",
        ] {
            let mut fixture = load_fixture_path(root.join(relative)).expect("load fixture");
            assert_eq!(
                run_syntax_fixture(&fixture).status,
                fixtures::FacetStatus::Xfailed
            );
            let diagnostics = fixture
                .test_case
                .expectations
                .syntax
                .as_mut()
                .unwrap()
                .diagnostics
                .as_mut()
                .unwrap();
            diagnostics[0].message = Some("deliberately incorrect diagnostic".to_owned());
            let result = run_syntax_fixture(&fixture);
            assert_eq!(result.status, fixtures::FacetStatus::Failed, "{relative}");
            assert!(
                result
                    .message
                    .as_deref()
                    .is_some_and(|message| message.contains("diagnostics mismatch")),
                "{relative}: {result:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_parts_cover_each_path_once_and_reject_empty_parts() {
        let paths = fixture_paths(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures"))
            .expect("fixture paths");
        assert!(!paths.is_empty());
        let mut combined = Vec::new();
        for part in 1..=4 {
            let mut selected = paths.clone();
            partition_fixture_paths(&mut selected, part, 4).expect("nonempty part");
            combined.extend(selected);
        }
        combined.sort();
        let mut expected = paths.clone();
        expected.sort();
        assert_eq!(combined, expected);
        let mut single = vec![PathBuf::from("only")];
        assert!(partition_fixture_paths(&mut single, 2, 2).is_err());
        assert!(partition_fixture_paths(&mut paths.clone(), 0, 4).is_err());
        assert!(partition_fixture_paths(&mut paths.clone(), 5, 4).is_err());
        assert!(partition_fixture_paths(&mut paths.clone(), 1, 0).is_err());
    }

    #[invariant(true)]
    struct SeedTestBackend {
        dimensions: usize,
        calls: usize,
        fail_after: Option<usize>,
    }

    #[bityzba::contract_trait]
    impl jbotci_embeddings::EmbeddingBackend for SeedTestBackend {
        #[requires(true)]
        #[ensures(true)]
        fn dimensions(&self) -> Result<usize, jbotci_embeddings::EmbeddingError> {
            Ok(self.dimensions)
        }

        #[requires(!input.is_empty())]
        #[ensures(true)]
        fn embed(
            &mut self,
            input: &str,
        ) -> Result<jbotci_embeddings::QueryEmbedding, jbotci_embeddings::EmbeddingError> {
            if self.fail_after == Some(self.calls) {
                return Err(jbotci_embeddings::EmbeddingError::Backend {
                    message: "injected failure".to_owned(),
                });
            }
            self.calls += 1;
            let mut values = vec![0.0; self.dimensions];
            values[usize::from(sha256_hex(input.as_bytes()).as_bytes()[0]) % self.dimensions] = 1.0;
            Ok(jbotci_embeddings::QueryEmbedding { values })
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r2_read_only_command_parses_and_rejects_upload_flags() {
        let cli = Cli::try_parse_from([
            "xtask-full",
            "verify-r2-object",
            "--bucket",
            "assets",
            "--key",
            "packs/items.json",
            "--file",
            "items.json",
            "--brotli-file",
            "items.json.br",
        ])
        .unwrap();
        let Command::VerifyR2Object(args) = cli.command else {
            panic!("wrong command")
        };
        assert_eq!(args.file, PathBuf::from("items.json"));
        assert_eq!(args.brotli_file, Some(PathBuf::from("items.json.br")));
        for flag in ["--force", "--remote", "--skip-unchanged", "--overwrite"] {
            assert!(
                Cli::try_parse_from([
                    "xtask-full",
                    "verify-r2-object",
                    "--bucket",
                    "assets",
                    "--key",
                    "x",
                    "--file",
                    "x",
                    flag
                ])
                .is_err()
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn source_revisions_are_explicit_for_registered_and_custom_models() {
        for spec in F2LLM_MODEL_SPECS {
            assert_eq!(
                f2llm_source_revision(spec.model_key, None).unwrap(),
                spec.model_revision
            );
            assert_eq!(spec.model_revision.len(), 40);
        }
        assert!(f2llm_source_revision("custom-model", None).is_err());
        assert_eq!(
            f2llm_source_revision("custom-model", Some("custom-revision")).unwrap(),
            "custom-revision"
        );
        assert!(f2llm_source_revision("custom-model", Some(" ")).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_xtask_keeps_setup_checkpoint_and_promotes_only_success() {
        let root = std::env::temp_dir().join(format!("native-xtask-resume-{}", std::process::id()));
        remove_path_if_exists(&root).unwrap();
        fs::create_dir_all(&root).unwrap();
        let output = root.join("output");
        let index = root.join("index");
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let spec = jbotci_embeddings::model_spec(model).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let site = jbotci_cll::embedded_cll_site().unwrap();
        let chunks = &site.search_chunks[..263];
        let mut saved_checkpoint = None;
        for attempt in 0..2 {
            let mut arguments = vec![
                "xtask-full",
                "build-gguf-embeddings",
                "--model",
                model,
                "--index-dir",
                index.to_str().unwrap(),
                "--out-dir",
                output.to_str().unwrap(),
            ];
            if attempt == 1 {
                arguments.push("--force");
            }
            let cli = Cli::try_parse_from(arguments).unwrap();
            let Command::BuildGgufEmbeddings(args) = cli.command else {
                unreachable!()
            };
            let result = build_gguf_embeddings_with_setup(args, |command| {
                let argv = command.get_args().collect::<Vec<_>>();
                let force = argv.iter().any(|arg| *arg == "--force");
                assert_eq!(force, attempt == 1);
                let position = argv.iter().position(|arg| *arg == "--index-dir").unwrap();
                let model_index = Path::new(argv[position + 1]);
                assert_eq!(model_index, index.join(model));
                if let Some(path) = &saved_checkpoint {
                    assert!(Path::new(path).is_file());
                }
                let mut backend = SeedTestBackend {
                    dimensions: spec.dimensions,
                    calls: 0,
                    fail_after: if attempt == 0 { Some(257) } else { None },
                };
                let report = jbotci_embeddings::build_embedding_pack_with_reuse(
                    &mut backend,
                    &dictionary,
                    chunks,
                    model_index,
                    &spec,
                    force,
                    None,
                    &mut |_| {},
                )?;
                let report_position = argv.iter().position(|arg| *arg == "--report-json").unwrap();
                jbotci_embeddings::write_json_file(Path::new(argv[report_position + 1]), &report)?;
                assert_eq!(backend.calls, 7);
                assert_eq!(
                    report.row_counts.iter().map(|c| c.resumed).sum::<usize>(),
                    256
                );
                Ok(())
            });
            if attempt == 0 {
                assert!(result.is_err());
                assert!(!output.exists());
                let checkpoint = walkdir::WalkDir::new(&index)
                    .into_iter()
                    .filter_map(Result::ok)
                    .find(|entry| entry.file_name() == "native-local-build.json")
                    .unwrap()
                    .into_path();
                saved_checkpoint = Some(checkpoint);
            } else {
                result.unwrap();
                assert!(output.join("catalog.json").is_file());
                assert!(!saved_checkpoint.as_ref().unwrap().exists());
                assert!(!PathBuf::from(format!("{}.staging", output.display())).exists());
            }
        }
        let cli = Cli::try_parse_from([
            "xtask-full",
            "build-gguf-embeddings",
            "--model",
            model,
            "--index-dir",
            index.to_str().unwrap(),
            "--out-dir",
            output.to_str().unwrap(),
        ])
        .unwrap();
        let Command::BuildGgufEmbeddings(args) = cli.command else {
            unreachable!()
        };
        assert!(
            build_gguf_embeddings_with_setup(args, |_| panic!(
                "existing output must refuse before setup"
            ))
            .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_xtask_reads_fresh_counts_outside_the_published_pack() {
        let root = std::env::temp_dir().join(format!("native-xtask-report-{}", std::process::id()));
        remove_path_if_exists(&root).unwrap();
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let spec = jbotci_embeddings::model_spec(model).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let source = root.join("source");
        jbotci_embeddings::build_embedding_pack(
            &mut SeedTestBackend {
                dimensions: spec.dimensions,
                calls: 0,
                fail_after: None,
            },
            &dictionary,
            chunks,
            &source.join(model),
            &spec,
            false,
        )
        .unwrap();
        let changed = vec![
            chunks[0].clone(),
            chunks[1]
                .clone()
                .with_data(data! { text: "changed report test input".to_owned() }),
        ];
        for mode in ["fresh", "missing", "zero"] {
            let index = root.join(mode).join("index");
            let output = root.join(mode).join("output");
            let report_path = index.join(model).join("setup-report.json");
            // This old report must disappear before setup starts.
            jbotci_embeddings::write_json_file(&report_path, &serde_json::json!({"stale": true}))
                .unwrap();
            let cli = Cli::try_parse_from([
                "xtask-full",
                "build-gguf-embeddings",
                "--model",
                model,
                "--reuse-index-dir",
                source.to_str().unwrap(),
                "--index-dir",
                index.to_str().unwrap(),
                "--out-dir",
                output.to_str().unwrap(),
            ])
            .unwrap();
            let Command::BuildGgufEmbeddings(args) = cli.command else {
                unreachable!()
            };
            let result = build_gguf_embeddings_with_setup(args, |command| {
                let argv = command.get_args().collect::<Vec<_>>();
                let at = argv.iter().position(|arg| *arg == "--index-dir").unwrap();
                let destination = Path::new(argv[at + 1]);
                let at = argv.iter().position(|arg| *arg == "--report-json").unwrap();
                let report_file = Path::new(argv[at + 1]);
                assert_eq!(report_file, report_path);
                assert!(!report_file.exists());
                let reuse = jbotci_embeddings::validate_native_reuse_source(destination, &spec)?;
                let mut backend = SeedTestBackend {
                    dimensions: spec.dimensions,
                    calls: 0,
                    fail_after: None,
                };
                let mut report = jbotci_embeddings::build_embedding_pack_with_reuse(
                    &mut backend,
                    &dictionary,
                    &changed,
                    destination,
                    &spec,
                    true,
                    Some(reuse),
                    &mut |_| {},
                )?;
                assert_eq!(backend.calls, 1);
                assert_eq!(report.row_counts[1].reused, 1);
                if mode == "zero" {
                    report.row_counts.clear();
                }
                if mode != "missing" {
                    jbotci_embeddings::write_json_file(report_file, &report)?;
                }
                Ok(())
            });
            if mode == "fresh" {
                result.unwrap();
                let catalog: jbotci_embeddings::EmbeddingCatalog =
                    jbotci_embeddings::read_json_file(&output.join("catalog.json")).unwrap();
                let manifest: serde_json::Value = jbotci_embeddings::read_json_file(
                    &output.join(&catalog.models[0].manifest_url),
                )
                .unwrap();
                assert!(manifest.get("row_counts").is_none());
                assert!(!output.join("setup-report.json").exists());
            } else {
                assert!(result.is_err(), "{mode}");
                assert!(!output.exists());
            }
        }
        remove_path_if_exists(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_xtask_retains_each_models_work_until_aggregate_promotion() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("web-xtask-resume-{}", std::process::id()));
        remove_path_if_exists(&root).unwrap();
        fs::create_dir_all(&root).unwrap();
        let python = root.join("stub-python");
        let stub = r#"#!/usr/bin/env python3
import json, sys
from pathlib import Path
root = Path(__file__).parent
args = sys.argv[1:]
def value(flag): return args[args.index(flag) + 1]
if 'export-webgpu-from-onnx-q4.py' in args[0]:
    assert len(value('--source-revision')) == 40
    Path(value('--out')).mkdir(parents=True, exist_ok=True)
elif 'build-vector-pack.py' in args[0]:
    assert len(value('--revision')) == 40
    assert '--keep-work' in args
    out = Path(value('--out'))
    work = Path(str(out) + '.partial')
    marker = work / 'finished-chunk'
    record = root / ('seen-' + value('--model-key'))
    if record.exists():
        assert marker.read_text() == 'finished'
    else:
        work.mkdir(parents=True, exist_ok=True)
        marker.write_text('finished')
        record.write_text('seen')
    count = root / 'count'
    n = int(count.read_text()) + 1 if count.exists() else 1
    count.write_text(str(n))
    if n == 2:
        sys.exit(1)
    out.mkdir(parents=True, exist_ok=True)
    key = value('--model-key')
    (out / 'models' / key).mkdir(parents=True, exist_ok=True)
    (out / 'catalog.json').write_text(json.dumps({'models': [{'model_key': key, 'vector_spaces': []}]}))
"#;
        // Write in a separate process so this multithreaded test process never
        // holds the executable open while another test starts a child.
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg("import pathlib, sys; pathlib.Path(sys.argv[1]).write_text(sys.argv[2])")
            .arg(&python)
            .arg(stub)
            .status()
            .unwrap();
        assert!(status.success(), "stub writer failed: {status}");
        fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        let artifacts = root.join("artifacts");
        for spec in F2LLM_MODEL_SPECS {
            let model = artifacts.join(spec.q4_onnx_relative);
            fs::create_dir_all(model.parent().unwrap()).unwrap();
            fs::write(model, b"stub-model").unwrap();
        }
        let corpus = root.join("corpus.json");
        fs::write(&corpus, "{}").unwrap();
        let models = root.join("models");
        let vectors = root.join("vectors");
        for attempt in 0..2 {
            let result = build_all_f2llm_webgpu_assets(
                python.to_str().unwrap(),
                &models,
                &vectors,
                &corpus,
                None,
                Some(&artifacts),
                8,
                ExistingOutput::Refuse,
                ExistingOutput::Refuse,
                VectorBuildParallelism::SEQUENTIAL,
                &WebVectorReuseArgs::default(),
            );
            if attempt == 0 {
                assert!(result.is_err());
                assert_eq!(fs::read_to_string(root.join("count")).unwrap().trim(), "2");
                assert!(!models.exists());
                assert!(!vectors.exists());
                assert!(root.join("vectors.parts").is_dir());
            } else {
                result.unwrap();
                assert!(vectors.join("catalog.json").is_file());
                assert!(models.is_dir());
                assert!(!root.join("vectors.parts").exists());
            }
        }
        assert!(
            build_all_f2llm_webgpu_assets(
                python.to_str().unwrap(),
                &models,
                &vectors,
                &corpus,
                None,
                Some(&artifacts),
                8,
                ExistingOutput::Refuse,
                ExistingOutput::Refuse,
                VectorBuildParallelism::SEQUENTIAL,
                &WebVectorReuseArgs::default(),
            )
            .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reuse_flags_conflict_with_skip_build() {
        for flags in [
            vec!["--reuse-from", "previous"],
            vec!["--reuse-catalog", "previous"],
            vec!["--reuse-published"],
            vec!["--adopt-legacy-pack"],
            vec!["--new-model", "new"],
        ] {
            let mut args = vec!["xtask-full", "publish-f2llm-webgpu-r2", "--skip-build"];
            args.extend(flags);
            assert!(Cli::try_parse_from(args).is_err());
        }
        assert!(
            Cli::try_parse_from([
                "xtask-full",
                "publish-gguf-embeddings-r2",
                "--skip-build",
                "--reuse-index-dir",
                "previous"
            ])
            .is_err()
        );
        for command in ["build-gguf-embeddings", "publish-gguf-embeddings-r2"] {
            assert!(Cli::try_parse_from(["xtask-full", command, "--skip-validation"]).is_err());
        }
        for command in [
            "build-f2llm-webgpu-vectors",
            "build-f2llm-webgpu-assets",
            "publish-f2llm-webgpu-r2",
        ] {
            let parsed = Cli::try_parse_from([
                "xtask-full",
                command,
                "--reuse-published",
                "--remote-catalog-url",
                "https://example.test/custom/catalog.json",
                "--adopt-legacy-pack",
                "--new-model",
                "new",
            ])
            .unwrap();
            let reuse = match parsed.command {
                Command::BuildF2LlmWebgpuVectors(args) => args.reuse,
                Command::BuildF2LlmWebgpuAssets(args) => args.reuse,
                Command::PublishF2LlmWebgpuR2(args) => args.reuse,
                _ => unreachable!(),
            };
            let mut process = ProcessCommand::new("python");
            reuse.resolve().append_to(&mut process);
            assert_eq!(
                process.get_args().collect::<Vec<_>>(),
                [
                    "--reuse-catalog",
                    "https://example.test/custom/catalog.json",
                    "--adopt-legacy-pack",
                    "--new-model",
                    "new"
                ]
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedding_reuse_flags_reach_each_builder_and_publisher() {
        for command in [
            "build-f2llm-webgpu-vectors",
            "build-f2llm-webgpu-assets",
            "publish-f2llm-webgpu-r2",
        ] {
            for flag in ["--reuse-from", "--reuse-catalog", "--reuse-published"] {
                let mut argv = vec!["xtask-full", command, flag];
                if flag != "--reuse-published" {
                    argv.push("previous-source");
                }
                let cli = Cli::try_parse_from(argv).expect("reuse flags parse");
                let reuse = match cli.command {
                    Command::BuildF2LlmWebgpuVectors(args) => args.reuse,
                    Command::BuildF2LlmWebgpuAssets(args) => args.reuse,
                    Command::PublishF2LlmWebgpuR2(args) => args.reuse,
                    _ => panic!("unexpected command"),
                };
                let mut process = ProcessCommand::new("python3");
                reuse.resolve().append_to(&mut process);
                let args = process.get_args().collect::<Vec<_>>();
                assert_eq!(
                    args[0],
                    if flag == "--reuse-published" {
                        "--reuse-catalog"
                    } else {
                        flag
                    }
                );
                if flag == "--reuse-published" {
                    assert_eq!(args[1], F2LLM_REMOTE_CATALOG_URL);
                }
                if flag != "--reuse-published" {
                    assert_eq!(args[1], "previous-source");
                }
            }
            assert!(
                Cli::try_parse_from([
                    "xtask-full",
                    command,
                    "--reuse-from",
                    "previous",
                    "--reuse-published"
                ])
                .is_err()
            );
        }
        for command in ["build-gguf-embeddings", "publish-gguf-embeddings-r2"] {
            let cli =
                Cli::try_parse_from(["xtask-full", command, "--reuse-index-dir", "previous-index"])
                    .expect("native reuse flag");
            let source = match cli.command {
                Command::BuildGgufEmbeddings(args) => args.reuse_index_dir,
                Command::PublishGgufEmbeddingsR2(args) => args.reuse_index_dir,
                _ => panic!("unexpected command"),
            };
            assert_eq!(source, Some(PathBuf::from("previous-index")));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_native_source_seeds_an_independent_validated_index() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-native-reuse-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = root.join("source");
        let destination = root.join("destination");
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let spec = jbotci_embeddings::model_spec(model).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let mut backend = SeedTestBackend {
            dimensions: spec.dimensions,
            calls: 0,
            fail_after: None,
        };
        let report = jbotci_embeddings::build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            &source,
            &spec,
            false,
        )
        .unwrap();
        assert_eq!(backend.calls, 2);
        let pack_id = report.pack_id.as_str();
        let manifest_url = format!("models/{model}/packs/{pack_id}/manifest.json");
        let (pack_dir, mut manifest) =
            jbotci_embeddings::read_latest_pack_manifest(&source, model).unwrap();
        let current = serde_json::to_value(&manifest).unwrap();
        manifest.model_sha256 = None;
        manifest.build_provenance = None;
        write_json_file(
            &pack_dir.join("manifest.json"),
            &serde_json::to_value(manifest).unwrap(),
        )
        .unwrap();
        assert!(jbotci_embeddings::validate_pack_dir(&pack_dir).is_err());
        jbotci_embeddings::write_brotli_sibling(&pack_dir.join("manifest.json")).unwrap();
        let validated =
            jbotci_embeddings::validate_native_reuse_source_with_adoption(&source, &spec, true)
                .unwrap();
        let target = jbotci_embeddings::pack_root(&destination, model, pack_id);
        copy_dir_recursive(&pack_dir, &target, "test destination").unwrap();
        write_primary_pack_catalog_fixture(&destination, model, pack_id);
        let target_manifest = target.join("manifest.json");
        let sentinel = target.join("sentinel");
        fs::write(&sentinel, b"keep destination bytes").unwrap();
        for field in ["model_key", "pack_id"] {
            let mut rejected = serde_json::to_value(&validated.manifest).unwrap();
            rejected.as_object_mut().unwrap().remove("vector_space");
            rejected[field] = serde_json::json!("different");
            let bytes = serde_json::to_vec(&rejected).unwrap();
            fs::write(&target_manifest, &bytes).unwrap();
            let before = snapshot_embedding_files(&destination);
            let error = jbotci_embeddings::seed_native_reuse_index(
                &validated,
                &destination,
                &spec,
                false,
                true,
            )
            .unwrap_err();
            assert!(error.to_string().contains("identity differ"), "{error}");
            assert_eq!(snapshot_embedding_files(&destination), before, "{field}");
        }
        for (field, value, diagnostic) in [
            ("vector_space", serde_json::json!("other"), "vector space"),
            ("schema_version", serde_json::json!(2), "schema version"),
            (
                "model_sha256",
                serde_json::json!("a".repeat(64)),
                "GGUF SHA-256",
            ),
            ("pooling", serde_json::json!("mean"), "pooling differs"),
            ("normalized", serde_json::json!(false), "normalized f32le"),
            ("dimensions", serde_json::json!(0), "dimension mismatch"),
            ("corpora", serde_json::json!([]), "two distinct corpora"),
        ] {
            let mut rejected = current.clone();
            if field == "pooling" {
                rejected["vector_parameters"][field] = value;
            } else {
                rejected[field] = value;
            }
            write_json_file(&target_manifest, &rejected).unwrap();
            let before = snapshot_embedding_files(&destination);
            let error = jbotci_embeddings::seed_native_reuse_index(
                &validated,
                &destination,
                &spec,
                false,
                true,
            )
            .unwrap_err();
            assert!(error.to_string().contains(diagnostic), "{field}: {error}");
            assert_eq!(snapshot_embedding_files(&destination), before, "{field}");
        }
        write_json_file(&target_manifest, &current).unwrap();
        let catalog = jbotci_embeddings::catalog_path(&destination).unwrap();
        let mut bad_catalog = read_json_file(&catalog).unwrap();
        bad_catalog["models"][0]["latest_pack_id"] = serde_json::json!("other");
        write_json_file(&catalog, &bad_catalog).unwrap();
        let before = snapshot_embedding_files(&destination);
        let error = jbotci_embeddings::seed_native_reuse_index(
            &validated,
            &destination,
            &spec,
            false,
            true,
        )
        .unwrap_err();
        assert!(error.to_string().contains("identity differ"), "{error}");
        assert_eq!(snapshot_embedding_files(&destination), before);
        write_primary_pack_catalog_fixture(&destination, model, pack_id);
        fs::remove_file(&target_manifest).unwrap();
        jbotci_embeddings::seed_native_reuse_index(&validated, &destination, &spec, false, true)
            .expect("seed");
        fs::remove_dir_all(&source).unwrap();
        let reuse = jbotci_embeddings::validate_native_reuse_source_with_adoption(
            &destination,
            &spec,
            true,
        )
        .expect("seed survives source removal");
        assert_eq!(reuse.manifest.pack_id, pack_id);
        let obsolete = destination
            .join("v1/models")
            .join(model)
            .join("packs/obsolete");
        fs::create_dir_all(&obsolete).unwrap();
        fs::write(obsolete.join("old-input"), b"obsolete pack").unwrap();
        let output = root.join("output");
        copy_latest_native_pack(&destination, &output, model).expect("copy selected pack only");
        assert!(output.join(&manifest_url).is_file());
        assert!(
            !output
                .join("models")
                .join(model)
                .join("packs/obsolete")
                .exists()
        );
        let new_chunks = vec![
            chunks[0].clone(),
            chunks[1]
                .clone()
                .with_data(data! { text: "changed test input".to_owned() }),
        ];
        backend.calls = 0;
        let report = jbotci_embeddings::build_embedding_pack_with_reuse(
            &mut backend,
            &dictionary,
            &new_chunks,
            &destination,
            &spec,
            true,
            Some(reuse),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(backend.calls, 1);
        assert_eq!(report.row_counts[1].reused, 1);
        assert_eq!(report.row_counts[1].embedded, 1);
        let (_, manifest) =
            jbotci_embeddings::read_latest_pack_manifest(&destination, model).unwrap();
        assert!(manifest.legacy_adoption.is_some());
        #[cfg(unix)]
        {
            let alias = root.join("source-alias");
            std::os::unix::fs::symlink(output.join(&manifest_url), &alias).unwrap();
            let mut inventory = jbotci_embeddings::PackFileInventory::default();
            inventory.protect(&alias).unwrap();
            let error = inventory
                .refuse_overlap(&output)
                .expect_err("source file aliases output");
            assert!(error.to_string().contains("must not overlap"));
            assert!(output.join(&manifest_url).is_file());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[requires(!model.is_empty() && !pack_id.is_empty())]
    #[ensures(true)]
    fn write_primary_pack_catalog_fixture(index: &Path, model: &str, pack_id: &str) {
        let catalog = jbotci_embeddings::EmbeddingCatalog {
            schema_version: jbotci_embeddings::INDEX_SCHEMA_VERSION,
            models: vec![jbotci_embeddings::EmbeddingCatalogModel {
                model_key: model.to_owned(),
                latest_pack_id: pack_id.to_owned(),
                manifest_url: format!("models/{model}/packs/{pack_id}/manifest.json"),
            }],
        };
        jbotci_embeddings::write_native_export_catalog(
            &index.join(jbotci_embeddings::INDEX_BASE_VERSION),
            &catalog,
        )
        .unwrap();
    }

    #[requires(root.is_dir())]
    #[ensures(true)]
    fn snapshot_embedding_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        WalkDir::new(root)
            .into_iter()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                let path = entry.path();
                (
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_export_refuses_overlap_before_cleanup() {
        let root =
            std::env::temp_dir().join(format!("native-export-overlap-{}", std::process::id()));
        let fixture = root.join("fixture");
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let spec = jbotci_embeddings::model_spec(model).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        jbotci_embeddings::build_embedding_pack(
            &mut SeedTestBackend {
                dimensions: spec.dimensions,
                calls: 0,
                fail_after: None,
            },
            &dictionary,
            chunks,
            &fixture.join(model),
            &spec,
            false,
        )
        .unwrap();
        let (pack, _) =
            jbotci_embeddings::read_latest_pack_manifest(&fixture.join(model), model).unwrap();
        let manifest = pack.join("manifest.json");
        let mut incompatible = read_json_file(&manifest).unwrap();
        incompatible["vector_space"] = serde_json::json!("other");
        write_json_file(&manifest, &incompatible).unwrap();
        for role in ["index", "model-cache", "reuse"] {
            for suffix in ["", ".staging", ".previous"] {
                for relation in ["equal", "ancestor", "descendant"] {
                    let case = root.join(role).join(format!("export{suffix}-{relation}"));
                    let output = case.join("export-root/export");
                    let export_path = output.with_file_name(format!("export{suffix}"));
                    let protected = match relation {
                        "ancestor" => export_path.parent().unwrap().to_owned(),
                        "descendant" => export_path.join("nested"),
                        _ => export_path,
                    };
                    copy_dir_recursive(&fixture, &protected, "test protected cache").unwrap();
                    let index = if role == "index" {
                        protected.clone()
                    } else {
                        case.join("index")
                    };
                    let model_dir = (role == "model-cache").then(|| protected.clone());
                    let reuse_index_dir = (role == "reuse").then_some(protected);
                    let before = snapshot_embedding_files(&case);
                    let error = build_gguf_embeddings_with_setup(
                        BuildGgufEmbeddingsArgs {
                            out_dir: output,
                            index_dir: index,
                            model_dir,
                            reuse_index_dir,
                            models: vec![model.to_owned()],
                            adopt_legacy_pack: false,
                            force: false,
                            overwrite: true,
                            llama_backend: LlamaBackend::Cpu,
                        },
                        |_| panic!("overlap must refuse before setup"),
                    )
                    .unwrap_err();
                    assert!(error.to_string().contains("must not overlap"), "{error}");
                    assert_eq!(
                        snapshot_embedding_files(&case),
                        before,
                        "{role} {suffix} {relation}"
                    );
                }
            }
        }
        #[cfg(unix)]
        {
            let case = root.join("alias");
            let actual = case.join("actual");
            let output_parent = case.join("output-link");
            let rollback = actual.join("export.previous");
            copy_dir_recursive(&fixture, &rollback, "test protected cache").unwrap();
            std::os::unix::fs::symlink(&actual, &output_parent).unwrap();
            let before = snapshot_embedding_files(&case);
            let before_links = snapshot_embedding_links(&case);
            let error = build_gguf_embeddings_with_setup(
                BuildGgufEmbeddingsArgs {
                    out_dir: output_parent.join("export"),
                    index_dir: rollback,
                    model_dir: None,
                    reuse_index_dir: Some(fixture),
                    models: vec![model.to_owned()],
                    adopt_legacy_pack: false,
                    force: true,
                    overwrite: true,
                    llama_backend: LlamaBackend::Cpu,
                },
                |_| panic!("overlap must refuse before setup"),
            )
            .unwrap_err();
            assert!(error.to_string().contains("must not overlap"), "{error}");
            assert_eq!(snapshot_embedding_files(&case), before);
            assert_eq!(snapshot_embedding_links(&case), before_links);
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_export_protects_models_without_catalog_entries() {
        let root = std::env::temp_dir().join(format!(
            "native-export-unlisted-model-{}",
            std::process::id()
        ));
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let unlisted = jbotci_embeddings::model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();

        for state in ["missing", "empty", "only-other-model"] {
            for target in [
                "output",
                "staging",
                "rollback",
                "report",
                "report-br",
                "report-temp",
                "merged",
                "merged-temp",
                "merged-br",
                "merged-br-temp",
                "merged-skip-build",
            ] {
                let case = root.join(state).join(target);
                let index = case.join("index");
                let model_cache = case.join("model-cache");
                let output = case.join("export");
                let merged = case.join("merged");
                let index_for_model = index.join(model);
                let actual = match target {
                    "output" => output.join("model.gguf"),
                    "staging" => output.with_file_name("export.staging").join("model.gguf"),
                    "rollback" => output.with_file_name("export.previous").join("model.gguf"),
                    "report" => index_for_model.join("setup-report.json"),
                    "report-br" => index_for_model.join("setup-report.json.br"),
                    "report-temp" => index_for_model.join("setup-report.json.br.tmp"),
                    "merged-temp" => merged.join("catalog.json.tmp"),
                    "merged-br" => merged.join("catalog.json.br"),
                    "merged-br-temp" => merged.join("catalog.json.br.tmp"),
                    "merged" | "merged-skip-build" => merged.join("catalog.json"),
                    _ => unreachable!(),
                };
                fs::create_dir_all(actual.parent().unwrap()).unwrap();
                fs::write(&actual, b"preserve unlisted GGUF bytes").unwrap();
                let link = jbotci_embeddings::model_file_path(&model_cache, &unlisted);
                fs::create_dir_all(link.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(&actual, &link).unwrap();

                let empty = jbotci_embeddings::EmbeddingCatalog {
                    schema_version: jbotci_embeddings::INDEX_SCHEMA_VERSION,
                    models: vec![],
                };
                match state {
                    "empty" => {
                        jbotci_embeddings::write_native_export_catalog(
                            &index_for_model.join(jbotci_embeddings::INDEX_BASE_VERSION),
                            &empty,
                        )
                        .unwrap();
                    }
                    "only-other-model" => {
                        write_primary_pack_catalog_fixture(&index_for_model, model, "selected")
                    }
                    _ => {}
                }
                if target == "merged-skip-build" {
                    let mut catalog = empty;
                    catalog
                        .models
                        .push(jbotci_embeddings::EmbeddingCatalogModel {
                            model_key: model.to_owned(),
                            latest_pack_id: "exported".to_owned(),
                            manifest_url: "exported/manifest.json".to_owned(),
                        });
                    jbotci_embeddings::write_native_export_catalog(&output, &catalog).unwrap();
                    let pack = output.join("exported");
                    fs::create_dir_all(&pack).unwrap();
                    write_json_file(
                        &pack.join("manifest.json"),
                        &serde_json::json!({"corpora": []}),
                    )
                    .unwrap();
                }
                let before = snapshot_embedding_files(&case);
                let before_links = snapshot_embedding_links(&case);
                let error = if target == "merged-skip-build" {
                    preflight_gguf_publication_upload(Some(&model_cache), &output, &merged)
                        .unwrap_err()
                } else {
                    let merged_catalog = target
                        .starts_with("merged")
                        .then(|| merged.join("catalog.json"));
                    build_gguf_embeddings_with_setup_and_catalog(
                        BuildGgufEmbeddingsArgs {
                            out_dir: output,
                            index_dir: index,
                            model_dir: Some(model_cache),
                            reuse_index_dir: None,
                            models: vec![model.to_owned()],
                            adopt_legacy_pack: false,
                            force: false,
                            overwrite: true,
                            llama_backend: LlamaBackend::Cpu,
                        },
                        merged_catalog.as_deref(),
                        |_| panic!("overlap must refuse before setup"),
                    )
                    .unwrap_err()
                };
                assert!(
                    error.to_string().contains("must not overlap"),
                    "{state} {target}: {error}"
                );
                assert_eq!(snapshot_embedding_files(&case), before, "{state} {target}");
                assert_eq!(
                    snapshot_embedding_links(&case),
                    before_links,
                    "{state} {target}"
                );
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_export_protects_catalogs_under_every_named_root() {
        use jbotci_embeddings as embeddings;
        use std::os::unix::fs::symlink;

        let root =
            std::env::temp_dir().join(format!("native-export-named-root-{}", std::process::id()));
        let fixture = root.join("fixture");
        let model = GGUF_80M_MODEL_KEY;
        let other = GGUF_160M_MODEL_KEY;
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        for key in [model, other] {
            let spec = embeddings::model_spec(key).unwrap();
            embeddings::build_embedding_pack(
                &mut SeedTestBackend {
                    dimensions: spec.dimensions,
                    calls: 0,
                    fail_after: Some(0),
                },
                &dictionary,
                &[],
                &fixture.join(key),
                &spec,
                false,
            )
            .unwrap();
        }

        let mut misses = Vec::new();
        for group in ["destination", "reuse"] {
            for placement in ["parent", "model"] {
                for target in [
                    "output",
                    "staging",
                    "rollback",
                    "catalog.json",
                    "catalog.json.tmp",
                    "catalog.json.br",
                    "catalog.json.br.tmp",
                ] {
                    let case = root.join(group).join(placement).join(target);
                    let index = case.join("index");
                    let reuse = case.join("reuse");
                    let output = case.join("export");
                    let merged = case.join("merged");
                    let model_dir = case.join("model-cache");
                    let parent = if group == "reuse" { &reuse } else { &index };
                    let other_index = if placement == "model" {
                        parent.join(model).join(other)
                    } else {
                        parent.join(other)
                    };
                    copy_dir_recursive(&fixture.join(model), &index.join(model), "model index")
                        .unwrap();
                    if group == "reuse" {
                        copy_dir_recursive(&fixture.join(model), &reuse.join(model), "reuse index")
                            .unwrap();
                    }
                    copy_dir_recursive(&fixture.join(other), &other_index, "other index").unwrap();
                    let (pack, manifest) =
                        embeddings::read_latest_pack_manifest(&other_index, other).unwrap();
                    let mut links = Vec::new();
                    for (corpus_index, corpus) in manifest.corpora.iter().enumerate() {
                        let path = pack.join(&corpus.items_url);
                        let bytes = fs::read(&path).unwrap();
                        let file_name = format!("items-{corpus_index}.json");
                        let selected_file = match target {
                            "output" => output.join(file_name),
                            "staging" => output.with_file_name("export.staging").join(file_name),
                            "rollback" => output.with_file_name("export.previous").join(file_name),
                            _ => merged.join(target),
                        };
                        fs::create_dir_all(selected_file.parent().unwrap()).unwrap();
                        fs::write(&selected_file, &bytes).unwrap();
                        fs::remove_file(&path).unwrap();
                        symlink(&selected_file, &path).unwrap();
                        links.push((path, bytes));
                    }
                    let before = snapshot_embedding_files(&case);
                    let before_links = snapshot_embedding_links(&case);
                    let mut setup_called = false;
                    let merged_catalog = target
                        .starts_with("catalog")
                        .then(|| merged.join("catalog.json"));
                    let result = build_gguf_embeddings_with_setup_and_catalog(
                        BuildGgufEmbeddingsArgs {
                            out_dir: output,
                            index_dir: index,
                            model_dir: Some(model_dir),
                            reuse_index_dir: (group == "reuse").then_some(reuse),
                            models: vec![model.to_owned()],
                            adopt_legacy_pack: false,
                            force: false,
                            overwrite: true,
                            llama_backend: LlamaBackend::Cpu,
                        },
                        merged_catalog.as_deref(),
                        |_| {
                            setup_called = true;
                            bail!("setup was called")
                        },
                    );
                    let label = format!("{group}/{placement}/{target}");
                    if setup_called
                        || !result
                            .as_ref()
                            .is_err_and(|error| error.to_string().contains("must not overlap"))
                        || snapshot_embedding_files(&case) != before
                        || snapshot_embedding_links(&case) != before_links
                        || links
                            .iter()
                            .any(|(path, bytes)| fs::read(path).as_ref().ok() != Some(bytes))
                    {
                        misses.push(format!("{label}: {result:?}, setup called: {setup_called}"));
                    }
                }
            }
        }
        fs::remove_dir_all(&root).unwrap();
        assert!(misses.is_empty(), "{}", misses.join("\n"));
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_publication_protects_the_files_its_upload_reader_selects() {
        let root = std::env::temp_dir().join(format!(
            "native-publication-key-alias-{}",
            std::process::id()
        ));
        let output = root.join("export");
        let pack = output.join("pack");
        let merged = root.join("merged");
        let catalog = jbotci_embeddings::EmbeddingCatalog {
            schema_version: jbotci_embeddings::INDEX_SCHEMA_VERSION,
            models: vec![jbotci_embeddings::EmbeddingCatalogModel {
                model_key: jbotci_embeddings::DEFAULT_MODEL_KEY.to_owned(),
                latest_pack_id: "pack".to_owned(),
                manifest_url: "pack/manifest.json".to_owned(),
            }],
        };
        jbotci_embeddings::write_native_export_catalog(&output, &catalog).unwrap();
        fs::create_dir_all(&pack).unwrap();
        write_json_file(
            &pack.join("manifest.json"),
            &serde_json::json!({
                "corpora": [{"items_url": "items.json", "shards": []}]
            }),
        )
        .unwrap();
        fs::create_dir_all(&merged).unwrap();
        let catalog_target = merged.join("catalog.json");
        fs::write(&catalog_target, b"[]").unwrap();
        std::os::unix::fs::symlink(&catalog_target, pack.join("items.json")).unwrap();

        let before = snapshot_embedding_files(&root);
        let links = snapshot_embedding_links(&root);
        let error =
            preflight_gguf_publication_upload(Some(&root.join("model-cache")), &output, &merged)
                .unwrap_err();
        assert!(error.to_string().contains("must not overlap"), "{error}");
        assert_eq!(snapshot_embedding_files(&root), before);
        assert_eq!(snapshot_embedding_links(&root), links);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_export_refuses_pack_aliases_and_linked_copy_sources() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("native-export-links-{}", std::process::id()));
        let fixture = root.join("fixture");
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let spec = jbotci_embeddings::model_spec(model).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let report = jbotci_embeddings::build_embedding_pack(
            &mut SeedTestBackend {
                dimensions: spec.dimensions,
                calls: 0,
                fail_after: None,
            },
            &dictionary,
            chunks,
            &fixture.join(model),
            &spec,
            false,
        )
        .unwrap();
        for case in ["below-v1", "seed-alias", "linked-items", "linked-manifest"] {
            let case_root = root.join(case);
            let index = case_root.join("index");
            let output = case_root.join("export");
            let source = case_root.join("source");
            let stage = output.with_file_name("export.staging");
            let version = index.join(model).join("v1");
            copy_dir_recursive(&fixture, &source, "test source").unwrap();
            let (source_pack, manifest) =
                jbotci_embeddings::read_latest_pack_manifest(&source.join(model), model).unwrap();
            match case {
                "below-v1" => {
                    let packs = version.join("models").join(model).join("packs");
                    fs::create_dir_all(packs.parent().unwrap()).unwrap();
                    let staged_pack = stage.join(&report.pack_id);
                    copy_dir_recursive(&source_pack, &staged_pack, "test selected pack").unwrap();
                    let mut conflicting = serde_json::to_value(&manifest).unwrap();
                    conflicting["vector_space"] = serde_json::json!("other");
                    write_json_file(&staged_pack.join("manifest.json"), &conflicting).unwrap();
                    symlink(&stage, &packs).unwrap();
                    write_primary_pack_catalog_fixture(&index.join(model), model, &report.pack_id);
                }
                "seed-alias" => {
                    fs::create_dir_all(version.parent().unwrap()).unwrap();
                    symlink(source.join(model).join("v1"), &version).unwrap();
                }
                "linked-items" | "linked-manifest" => {
                    copy_dir_recursive(&fixture, &index, "test destination").unwrap();
                    let source_path = if case == "linked-items" {
                        source_pack.join(&manifest.corpora[0].items_url)
                    } else {
                        source_pack.join("manifest.json")
                    };
                    let link_target = case_root.join("shared-file");
                    fs::rename(&source_path, &link_target).unwrap();
                    symlink(&link_target, &source_path).unwrap();
                }
                _ => unreachable!(),
            }
            fs::create_dir_all(&stage).unwrap();
            fs::write(stage.join("sentinel"), b"keep staging").unwrap();
            let before = snapshot_embedding_files(&case_root);
            let before_links = snapshot_embedding_links(&case_root);
            let error = build_gguf_embeddings_with_setup(
                BuildGgufEmbeddingsArgs {
                    out_dir: output,
                    index_dir: index,
                    model_dir: None,
                    reuse_index_dir: (case != "below-v1").then_some(source),
                    models: vec![model.to_owned()],
                    adopt_legacy_pack: false,
                    force: false,
                    overwrite: false,
                    llama_backend: LlamaBackend::Cpu,
                },
                |_| panic!("refusal must precede setup"),
            )
            .unwrap_err();
            if case.starts_with("linked") {
                assert!(
                    matches!(
                        error.downcast_ref::<jbotci_embeddings::EmbeddingError>(),
                        Some(jbotci_embeddings::EmbeddingError::SymlinkCopySource { .. })
                    ),
                    "{case}: {error}"
                );
            } else {
                assert!(
                    error.to_string().contains("must not overlap"),
                    "{case}: {error}"
                );
            }
            assert_eq!(snapshot_embedding_files(&case_root), before, "{case}");
            assert_eq!(snapshot_embedding_links(&case_root), before_links, "{case}");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[requires(root.is_dir())]
    #[ensures(true)]
    fn snapshot_embedding_links(root: &Path) -> BTreeMap<PathBuf, PathBuf> {
        WalkDir::new(root)
            .into_iter()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_type().is_symlink())
            .map(|entry| {
                let path = entry.path();
                (
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read_link(path).unwrap(),
                )
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_export_and_setup_preserve_another_catalogs_opposite_slot() {
        use jbotci_embeddings as embeddings;
        use std::os::unix::fs::symlink;

        let root =
            std::env::temp_dir().join(format!("native-export-next-slot-{}", std::process::id()));
        let model = "f2llm-v2-80m-q4-k-m-320";
        let other = "f2llm-v2-160m-q4-k-m-640";
        let spec = embeddings::model_spec(model).unwrap();
        let other_spec = embeddings::model_spec(other).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);

        for alternate in [false, true] {
            let case = root.join(if alternate { "alternate" } else { "primary" });
            let indexes = case.join("indexes");
            let destination = indexes.join(model);
            let sibling = indexes.join(other);
            let sources = case.join("sources");
            let source = sources.join(model);
            for (index, spec) in [(&source, &spec), (&sibling, &other_spec)] {
                embeddings::build_embedding_pack(
                    &mut SeedTestBackend {
                        dimensions: spec.dimensions,
                        calls: 0,
                        fail_after: Some(0),
                    },
                    &dictionary,
                    &[],
                    index,
                    spec,
                    false,
                )
                .unwrap();
            }
            let (seed_pack, seed_manifest) =
                embeddings::read_latest_pack_manifest(&source, model).unwrap();
            let primary = embeddings::pack_root(&destination, model, &seed_manifest.pack_id);
            let alt = primary.with_file_name(format!("{}.alt", seed_manifest.pack_id));
            let (placed, opposite) = if alternate {
                (&alt, &primary)
            } else {
                (&primary, &alt)
            };
            copy_dir_recursive(&seed_pack, opposite, "opposite slot fixture").unwrap();
            let (other_pack, other_manifest) =
                embeddings::read_latest_pack_manifest(&sibling, other).unwrap();
            let other_pack_relative = other_pack.strip_prefix(&sibling).unwrap();
            for (corpus, seed_corpus) in other_manifest.corpora.iter().zip(&seed_manifest.corpora) {
                let items = other_pack.join(&corpus.items_url);
                fs::remove_file(&items).unwrap();
                symlink(opposite.join(&seed_corpus.items_url), &items).unwrap();
            }

            if alternate {
                // The current selection uses the primary slot's items. The seed must use .alt.
                let previous = embeddings::pack_root(&destination, model, "previous");
                copy_dir_recursive(&seed_pack, &previous, "previous pack fixture").unwrap();
                let mut manifest = seed_manifest.clone();
                manifest.pack_id = "previous".to_owned();
                embeddings::write_json_file(&previous.join("manifest.json"), &manifest).unwrap();
                for corpus in &manifest.corpora {
                    let items = previous.join(&corpus.items_url);
                    fs::remove_file(&items).unwrap();
                    symlink(opposite.join(&corpus.items_url), &items).unwrap();
                }
                write_primary_pack_catalog_fixture(&destination, model, "previous");
            } else {
                embeddings::write_native_export_catalog(
                    &destination.join("v1"),
                    &embeddings::EmbeddingCatalog {
                        schema_version: embeddings::INDEX_SCHEMA_VERSION,
                        models: vec![],
                    },
                )
                .unwrap();
            }
            let before = snapshot_embedding_files(&case);
            let links = snapshot_embedding_links(&case);
            let error = build_gguf_embeddings_with_setup(
                BuildGgufEmbeddingsArgs {
                    out_dir: case.join("out"),
                    index_dir: indexes.clone(),
                    model_dir: Some(case.join("models")),
                    reuse_index_dir: Some(sources),
                    models: vec![model.to_owned()],
                    adopt_legacy_pack: false,
                    force: false,
                    overwrite: true,
                    llama_backend: LlamaBackend::Cpu,
                },
                |_| panic!("refuse before seeding or launching setup"),
            )
            .unwrap_err();
            assert!(error.to_string().contains("must not overlap"), "{error}");
            assert_eq!(snapshot_embedding_files(&case), before);
            assert_eq!(snapshot_embedding_links(&case), links);
            assert!(!placed.exists());
            assert!(!case.join("out.staging").exists());

            // Start from the catalog state that the seed would have published.
            let reuse = embeddings::validate_native_reuse_source(&source, &spec).unwrap();
            embeddings::seed_native_reuse_index(&reuse, &destination, &spec, false, false).unwrap();
            let (selected, _) = embeddings::read_latest_pack_manifest(&destination, model).unwrap();
            assert_eq!(&selected, placed);
            let mut options = embeddings::SetupOptions {
                index_dir: Some(destination.clone()),
                reuse_index_dir: Some(destination.clone()),
                protected_index_dirs: vec![indexes],
                model_key: model.to_owned(),
                use_precomputed: embeddings::UsePrecomputed::Never,
                ..embeddings::SetupOptions::default()
            };
            for placement in ["extra", "destination", "reuse"] {
                match placement {
                    "destination" => {
                        let retired_model = "retired-model";
                        let retired_index = destination.join(retired_model);
                        fs::rename(&sibling, &retired_index).unwrap();
                        let mut manifest = other_manifest.clone();
                        manifest.model_key = retired_model.to_owned();
                        embeddings::write_json_file(
                            &retired_index
                                .join(other_pack_relative)
                                .join("manifest.json"),
                            &manifest,
                        )
                        .unwrap();
                        embeddings::write_native_export_catalog(
                            &retired_index.join("v1"),
                            &embeddings::EmbeddingCatalog {
                                schema_version: embeddings::INDEX_SCHEMA_VERSION,
                                models: vec![embeddings::EmbeddingCatalogModel {
                                    model_key: retired_model.to_owned(),
                                    latest_pack_id: manifest.pack_id.clone(),
                                    manifest_url: format!(
                                        "models/{other}/packs/{}/manifest.json",
                                        manifest.pack_id
                                    ),
                                }],
                            },
                        )
                        .unwrap();
                        options.protected_index_dirs.clear();
                    }
                    "reuse" => {
                        fs::rename(
                            destination.join("retired-model"),
                            source.join("retired-model"),
                        )
                        .unwrap();
                        options.reuse_index_dir = Some(source.clone());
                    }
                    _ => {}
                }
                let before = snapshot_embedding_files(&case);
                let links = snapshot_embedding_links(&case);
                let error = embeddings::setup_embeddings_with_backend(
                    &mut SeedTestBackend {
                        dimensions: spec.dimensions,
                        calls: 0,
                        fail_after: Some(0),
                    },
                    &options,
                )
                .unwrap_err();
                assert!(error.to_string().contains("must not overlap"), "{error}");
                assert_eq!(snapshot_embedding_files(&case), before);
                assert_eq!(snapshot_embedding_links(&case), links);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_export_seed_keeps_items_of_an_ancestor_manifest() {
        let root =
            std::env::temp_dir().join(format!("native-export-ancestor-{}", std::process::id()));
        remove_path_if_exists(&root).unwrap();
        let source = root.join("source");
        let model = jbotci_embeddings::DEFAULT_MODEL_KEY;
        let spec = jbotci_embeddings::model_spec(model).unwrap();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let mut backend = SeedTestBackend {
            dimensions: spec.dimensions,
            calls: 0,
            fail_after: None,
        };
        jbotci_embeddings::build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            &source.join(model),
            &spec,
            false,
        )
        .unwrap();
        let (source_pack, source_manifest) =
            jbotci_embeddings::read_latest_pack_manifest(&source.join(model), model).unwrap();
        let source_files = snapshot_embedding_files(&source);
        let pack_id = &source_manifest.pack_id;
        for damaged in [false, true] {
            let case = root.join(if damaged { "damaged" } else { "valid" });
            let index = case.join("index");
            let output = case.join("export");
            let stash = index.join(model).join("v1/models").join(model);
            let mut old = source_manifest.clone();
            for corpus in &mut old.corpora {
                let saved = format!("packs/{pack_id}/old-{}.json", corpus.corpus_id);
                let target = stash.join(&saved);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::copy(source_pack.join(&corpus.items_url), &target).unwrap();
                if damaged {
                    fs::write(&target, b"broken hash").unwrap();
                }
                corpus.items_url = saved;
                for shard in &mut corpus.shards {
                    let saved = format!("packs/{pack_id}/{}", shard.url);
                    let target = stash.join(&saved);
                    fs::create_dir_all(target.parent().unwrap()).unwrap();
                    fs::copy(source_pack.join(&shard.url), target).unwrap();
                    shard.url = saved;
                }
            }
            jbotci_embeddings::write_json_file(&stash.join("manifest.json"), &old).unwrap();
            let catalog_path = jbotci_embeddings::catalog_path(&index.join(model)).unwrap();
            jbotci_embeddings::write_json_file(
                &catalog_path,
                &serde_json::json!({
                    "schema_version": jbotci_embeddings::INDEX_SCHEMA_VERSION,
                    "models": [{
                        "model_key": model,
                        "latest_pack_id": pack_id,
                        "manifest_url": format!("models/{model}/manifest.json"),
                    }]
                }),
            )
            .unwrap();
            let before = snapshot_embedding_files(&case);
            let selected_files = snapshot_embedding_files(&stash);
            let result = build_gguf_embeddings_with_setup(
                BuildGgufEmbeddingsArgs {
                    out_dir: output,
                    index_dir: index.clone(),
                    model_dir: None,
                    reuse_index_dir: Some(source.clone()),
                    models: vec![model.to_owned()],
                    adopt_legacy_pack: false,
                    force: false,
                    overwrite: false,
                    llama_backend: LlamaBackend::Cpu,
                },
                |command| {
                    assert!(!damaged);
                    let (seeded, manifest) =
                        jbotci_embeddings::read_latest_pack_manifest(&index.join(model), model)?;
                    assert!(seeded.ends_with(format!("{pack_id}.alt")));
                    assert_eq!(manifest, source_manifest);
                    let actual = snapshot_embedding_files(&stash);
                    for (path, bytes) in &selected_files {
                        assert_eq!(&actual[path], bytes, "{}", path.display());
                    }
                    let report = jbotci_embeddings::build_embedding_pack(
                        &mut backend,
                        &dictionary,
                        chunks,
                        &index.join(model),
                        &spec,
                        false,
                    )?;
                    let argv = command.get_args().collect::<Vec<_>>();
                    let at = argv.iter().position(|arg| *arg == "--report-json").unwrap();
                    jbotci_embeddings::write_json_file(Path::new(argv[at + 1]), &report)?;
                    Ok(())
                },
            );
            if damaged {
                let error = result.unwrap_err();
                assert!(error.to_string().contains("SHA-256"), "{error}");
                assert_eq!(snapshot_embedding_files(&case), before);
            } else {
                result.unwrap();
            }
            assert_eq!(snapshot_embedding_files(&source), source_files);
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn export_recovers_an_interrupted_promotion() {
        let root =
            std::env::temp_dir().join(format!("native-export-recover-{}", std::process::id()));
        for both in [false, true] {
            let output = root.join(if both { "both" } else { "previous-only" });
            let paths = GgufExportPaths::new(output).unwrap();
            fs::create_dir_all(&paths.previous).unwrap();
            fs::write(paths.previous.join("catalog.json"), b"old catalog").unwrap();
            fs::write(paths.previous.join("pack"), b"old pack").unwrap();
            if both {
                fs::create_dir_all(&paths.output).unwrap();
                fs::write(paths.output.join("catalog.json"), b"new catalog").unwrap();
                fs::write(paths.output.join("pack"), b"new pack").unwrap();
            }
            let before =
                snapshot_embedding_files(if both { &paths.output } else { &paths.previous });
            paths.recover().unwrap();
            assert_eq!(snapshot_embedding_files(&paths.output), before);
            assert!(!paths.previous.exists());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn export_writes_canonical_paths_from_an_alternate_slot() {
        let root =
            std::env::temp_dir().join(format!("native-export-alternate-{}", std::process::id()));
        let index = root.join("index");
        let output = root.join("output");
        let spec = jbotci_embeddings::EmbeddingModelSpec::default_f2llm();
        let dictionary =
            jbotci_dictionary::Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let mut backend = SeedTestBackend {
            dimensions: spec.dimensions,
            calls: 0,
            fail_after: None,
        };
        for force in [false, true] {
            jbotci_embeddings::build_embedding_pack(
                &mut backend,
                &dictionary,
                chunks,
                &index,
                &spec,
                force,
            )
            .unwrap();
        }
        let (root_selected, manifest) =
            jbotci_embeddings::read_latest_pack_manifest(&index, &spec.model_key).unwrap();
        assert!(root_selected.ends_with(format!("{}.alt", manifest.pack_id)));
        let model = copy_latest_native_pack(&index, &output, &spec.model_key).unwrap();
        let catalog = jbotci_embeddings::EmbeddingCatalog {
            schema_version: jbotci_embeddings::INDEX_SCHEMA_VERSION,
            models: vec![model],
        };
        jbotci_embeddings::validate_native_export(&output, &catalog).unwrap();
        jbotci_embeddings::write_native_export_catalog(&output, &catalog).unwrap();
        let keys = native_catalog_referenced_r2_object_keys(&output).unwrap();
        assert!(keys.iter().all(|key| !key.contains(".alt/")));
        assert!(keys.contains(&format!(
            "models/{}/packs/{}/manifest.json",
            spec.model_key, manifest.pack_id
        )));
        fs::remove_dir_all(&root).unwrap();
    }

    use bityzba::requires;
    use jbotci_cll::{
        CllChapter, CllDivision, CllExampleLine, CllInline, CllMetadata, CllReference, CllSection,
    };

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn golden_comparison_rejects_digest_consistent_zero_and_non_finite_evidence() {
        let reference = [1.0_f32, 0.0];
        let zero = f2llm_test_evidence_case(&[0.0, -0.0]);
        assert!(
            f2llm_case_bytes(&zero, 2, "regression", "zero").is_ok(),
            "zero regression evidence must have bytes consistent with its digest"
        );
        let zero_error = f2llm_golden_case_cosine(&zero, 2, "regression", "zero", &reference)
            .expect_err("the actual golden comparison must reject an all-zero embedding");
        assert!(zero_error.to_string().contains("zero F2LLM embedding"));

        let non_finite = f2llm_test_evidence_case(&[1.0, f32::NAN]);
        assert!(
            f2llm_case_bytes(&non_finite, 2, "regression", "non-finite").is_ok(),
            "non-finite regression evidence must have bytes consistent with its digest"
        );
        let non_finite_error =
            f2llm_golden_case_cosine(&non_finite, 2, "regression", "non-finite", &reference)
                .expect_err("the actual golden comparison must reject a non-finite embedding");
        assert!(
            non_finite_error
                .to_string()
                .contains("non-finite embedding component")
        );
    }

    #[requires(!values.is_empty())]
    #[ensures(ret.is_object())]
    fn f2llm_test_evidence_case(values: &[f32]) -> serde_json::Value {
        let bytes = values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>();
        let encoded = base16ct::lower::encode_string(&bytes);
        serde_json::json!({
            "embedding_f32le_hex": encoded,
            "embedding_f32le_sha256": sha256_hex(&bytes),
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decode_lower_hex_accepts_only_lowercase_byte_pairs() {
        assert_eq!(decode_lower_hex("00ff").unwrap(), vec![0x00, 0xff]);
        assert_eq!(decode_lower_hex("0a").unwrap(), vec![0x0a]);
        assert_eq!(decode_lower_hex("").unwrap(), Vec::<u8>::new());
        for text in ["a", "abc", "aa\n", "\u{0660}0"] {
            assert_eq!(text.len() % 2, 1, "{text:?}");
            let error = decode_lower_hex(text).unwrap_err().to_string();
            assert!(error.contains("complete byte pairs"), "{text:?} -> {error}");
        }
        for text in [
            "+a",
            "-a",
            "g0",
            " a",
            "a ",
            "\t0",
            "0A",
            "AB",
            "\u{0660}",
            "\u{FF10}\u{FF10}",
            "0\u{FF10}",
        ] {
            assert_eq!(text.len() % 2, 0, "{text:?}");
            let error = decode_lower_hex(text).unwrap_err().to_string();
            assert!(error.contains("lowercase"), "{text:?} -> {error}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wasm_export_reader_parses_the_real_export_section_shape() {
        let module = b"\0asm\x01\0\0\0\x07\x07\x01\x03run\x00\x00";
        assert_eq!(
            wasm_export_names(module).unwrap(),
            BTreeSet::from(["run".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wasm_export_reader_rejects_truncated_sections() {
        let truncated = b"\0asm\x01\0\0\0\x07\x07\x01\x03ru";
        assert!(wasm_export_names(truncated).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn staged_wasm_bundle_paths_follow_index_instead_of_other_matching_assets() {
        let public = staged_wasm_bundle_test_dir(
            r#"const generatedJsPath = "assets/jbotci-app-current.js";
const generatedWasmPath = "assets/jbotci-app_bg-current.wasm";"#,
        );
        for relative in [
            "assets/jbotci-app-current.js",
            "assets/jbotci-app_bg-current.wasm",
            "assets/jbotci-app-stale.js",
            "assets/jbotci-app_bg-stale.wasm",
        ] {
            fs::write(public.join(relative), relative).unwrap();
        }

        let paths = wasm_stack_test_public_dir_paths(&public).unwrap();

        assert_eq!(
            paths.js,
            fs::canonicalize(public.join("assets/jbotci-app-current.js")).unwrap()
        );
        assert_eq!(
            paths.wasm,
            fs::canonicalize(public.join("assets/jbotci-app_bg-current.wasm")).unwrap()
        );
        fs::remove_dir_all(public).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn staged_wasm_bundle_paths_reject_missing_and_duplicate_index_bindings() {
        assert!(generated_index_asset_path("", "generatedJsPath", ".js").is_err());
        let duplicate = r#"const generatedJsPath = "assets/first.js";
const generatedJsPath = "assets/second.js";"#;
        assert!(generated_index_asset_path(duplicate, "generatedJsPath", ".js").is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn staged_wasm_bundle_paths_reject_escaping_and_absolute_assets() {
        for value in ["../outside.js", "/outside.js"] {
            let index = format!("const generatedJsPath = \"{value}\";");
            assert!(generated_index_asset_path(&index, "generatedJsPath", ".js").is_err());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wasm_stack_test_cli_requires_no_build_with_public_dir() {
        assert!(
            Cli::try_parse_from([
                "xtask-full",
                "wasm-stack-test",
                "--public-dir",
                "staged-public",
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from([
            "xtask-full",
            "wasm-stack-test",
            "--no-build",
            "--public-dir",
            "staged-public",
        ])
        .unwrap();
        let Command::WasmStackTest(args) = cli.command else {
            panic!("expected wasm-stack-test command");
        };
        assert!(args.no_build);
        assert_eq!(args.public_dir, Some(PathBuf::from("staged-public")));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn staged_wasm_bundle_paths_require_every_referenced_asset() {
        let public = staged_wasm_bundle_test_dir(
            r#"const generatedJsPath = "assets/missing.js";
const generatedWasmPath = "assets/missing.wasm";"#,
        );

        assert!(wasm_stack_test_public_dir_paths(&public).is_err());
        fs::remove_dir_all(public).unwrap();
    }

    #[requires(true)]
    #[ensures(ret.is_dir())]
    fn staged_wasm_bundle_test_dir(index: &str) -> PathBuf {
        let public = std::env::temp_dir().join(format!(
            "jbotci-xtask-staged-wasm-bundle-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(public.join("assets")).unwrap();
        fs::write(public.join("index.html"), index).unwrap();
        fs::write(public.join("assets/app-module-ready.js"), "ready").unwrap();
        public
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dioxus_asset_root_is_only_set_for_non_root_base_paths() {
        assert_eq!(dioxus_asset_root("/"), None);
        assert_eq!(dioxus_asset_root(""), None);
        assert_eq!(dioxus_asset_root(" / "), None);
        assert_eq!(dioxus_asset_root("/jbotci"), Some("/jbotci".to_owned()));
        assert_eq!(dioxus_asset_root("jbotci/"), Some("/jbotci".to_owned()));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dioxus_runtime_asset_root_keeps_root_explicit_for_render() {
        assert_eq!(dioxus_runtime_asset_root("/"), "/");
        assert_eq!(dioxus_runtime_asset_root(""), "/");
        assert_eq!(dioxus_runtime_asset_root("/jbotci"), "/jbotci");
        assert_eq!(dioxus_runtime_asset_root("jbotci/"), "/jbotci");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_rest_title_encoding_uses_single_path_segment() {
        assert_eq!(
            wiki_rest_title_segment("The Complete Lojban Language"),
            "The_Complete_Lojban_Language"
        );
        assert_eq!(
            wiki_rest_title_segment("\"Sixteen Rules\" issue"),
            "%22Sixteen_Rules%22_issue"
        );
        assert_eq!(
            wiki_rest_title_segment("¡Bienvenido!/Español"),
            "%C2%A1Bienvenido%21%2FEspa%C3%B1ol"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_page_metadata_parser_accepts_empty_generator_response() {
        let pages = parse_wiki_api_pages(&serde_json::json!({
            "batchcomplete": true
        }))
        .unwrap();

        assert!(pages.is_empty());
    }

    /// A recorded Lojban divergence is a known divergence only while the
    /// book prints the recorded form and not the fixture's own form.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_lojban_divergence_is_known_only_while_it_holds() {
        let divergence = new!(CllLojbanDivergence {
            book_text: "cid,jr,spageti".to_owned(),
            reason: xtask_common::fixtures::CllLojbanDivergenceReason::CommaPlacement,
        });
        let book = ["cid,jr,spageti".to_owned(), "spageti".to_owned()];
        let known =
            compare_cll_fixture_lojban_divergence(Some("cidj,r,spageti"), &divergence, &book);
        assert_eq!(known.status, CllFixtureMetadataAuditStatus::KnownDivergence);
        assert_eq!(known.severity, CllFixtureMetadataAuditSeverity::Info);

        let stale = compare_cll_fixture_lojban_divergence(
            Some("cidj,r,spageti"),
            &divergence,
            &["cidj,r,spageti".to_owned()],
        );
        assert_eq!(stale.status, CllFixtureMetadataAuditStatus::Mismatch);

        let moved = compare_cll_fixture_lojban_divergence(
            Some("cidj,r,spageti"),
            &divergence,
            &["ci,djr,spageti".to_owned()],
        );
        assert_eq!(moved.status, CllFixtureMetadataAuditStatus::Mismatch);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_former_example_holds_only_while_it_is_gone() {
        let site = jbotci_cll::embedded_cll_site().expect("embedded CLL should load");
        let former = |id: &str| {
            new!(CllFormerExample {
                id: id.to_owned(),
                edition: xtask_common::fixtures::CllEdition::V1_1,
            })
        };
        let gone = compare_cll_fixture_former_example(site, &former("c6e2d2"), "le zarci cu barda");
        assert_eq!(gone.status, CllFixtureMetadataAuditStatus::FormerCllExample);
        assert_eq!(gone.severity, CllFixtureMetadataAuditSeverity::Info);

        let id_is_back =
            compare_cll_fixture_former_example(site, &former("c6e4d5"), "le zarci cu barda");
        assert_eq!(
            id_is_back.status,
            CllFixtureMetadataAuditStatus::ProvenanceMismatch
        );

        let text_is_back =
            compare_cll_fixture_former_example(site, &former("c6e4d1"), "lo ratcu cu bunre");
        assert_eq!(
            text_is_back.status,
            CllFixtureMetadataAuditStatus::ProvenanceMismatch
        );
        assert!(
            text_is_back.note.contains("c6e4d5"),
            "{}",
            text_is_back.note
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_compare_accepts_exact_match() {
        let comparison = compare_cll_fixture_metadata_text(
            Some("Some cat is a dog."),
            &["Some cat is a dog.".to_owned()],
        );

        assert_eq!(comparison.status, CllFixtureMetadataAuditStatus::Ok);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_compare_accepts_whitespace_only_difference() {
        let comparison = compare_cll_fixture_metadata_text(
            Some(" Some\n\ncat   is a dog. "),
            &["Some cat is a dog.".to_owned()],
        );

        assert_eq!(comparison.status, CllFixtureMetadataAuditStatus::Ok);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_compare_accepts_any_cll_candidate() {
        let comparison = compare_cll_fixture_metadata_text(
            Some("Second translation."),
            &[
                "First translation.".to_owned(),
                "Second translation.".to_owned(),
            ],
        );

        assert_eq!(comparison.status, CllFixtureMetadataAuditStatus::Ok);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_compare_reports_missing_fixture_value() {
        let comparison =
            compare_cll_fixture_metadata_text(Some(""), &["Some cat is a dog.".to_owned()]);

        assert_eq!(
            comparison.status,
            CllFixtureMetadataAuditStatus::MissingFixtureValue
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_compare_reports_missing_cll_value() {
        let comparison = compare_cll_fixture_metadata_text(Some("Fixture value."), &[]);

        assert_eq!(
            comparison.status,
            CllFixtureMetadataAuditStatus::MissingCllValue
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_metadata_compare_reports_mismatch() {
        let comparison = compare_cll_fixture_metadata_text(
            Some("Fixture value."),
            &["Different CLL value.".to_owned()],
        );

        assert_eq!(comparison.status, CllFixtureMetadataAuditStatus::Mismatch);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_source_path_compare_accepts_same_file_name() {
        let comparison = compare_cll_fixture_source_path_text(
            Some("vendor/cll/chapters/06.xml"),
            &["06.xml".to_owned()],
        );

        assert_eq!(comparison.status, CllFixtureMetadataAuditStatus::Ok);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_fixture_example_resolution_reports_unresolved_provenance() {
        let site = test_cll_site(Vec::new());
        let provenance = test_cll_provenance(Some("c6e2d5"), Some("2.5"));

        assert!(resolve_cll_fixture_example(&site, &provenance).is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_fixture_example_resolution_prefers_example_id() {
        let id_example =
            test_cll_example("c6e2d5", "2.5", 6, "6.2", "section-6.2", "chapter-6.xml");
        let number_example =
            test_cll_example("c6e2d6", "2.5", 6, "6.2", "section-6.2", "chapter-6.xml");
        let site = test_cll_site(vec![id_example, number_example]);
        let provenance = test_cll_provenance(Some("c6e2d5"), Some("2.5"));
        let resolved = resolve_cll_fixture_example(&site, &provenance).unwrap();

        assert_eq!(
            resolved.example.reference.example_id.as_deref(),
            Some("c6e2d5")
        );
        assert_eq!(resolved.method, CllExampleResolutionMethod::ExampleId);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_fixture_metadata_values_include_all_lines_and_joined_candidate() {
        let example = new!(CllExample {
            reference: test_cll_reference(
                "c6e2d5",
                "2.5",
                6,
                "6.2",
                "section-6.2",
                "chapter-6.xml",
            ),
            label: "Example 6.2.5".to_owned(),
            anchor_id: "c6e2d5".to_owned(),
            title: None,
            parse_href: None,
            blocks: Vec::new(),
            lojban: "lo mlatu\ncu gerku".to_owned(),
            gloss_en: Some("joined gloss".to_owned()),
            translation_en: Some("joined translation".to_owned()),
            lines: vec![
                new!(CllExampleLine {
                    kind: CllExampleLineKind::Natlang,
                    text: "First translation.".to_owned(),
                    comment: None,
                }),
                new!(CllExampleLine {
                    kind: CllExampleLineKind::Natlang,
                    text: "Second translation.".to_owned(),
                    comment: None,
                }),
            ],
            plain_text: String::new(),
        });

        let values =
            cll_fixture_metadata_field_values(&example, CllFixtureMetadataField::TranslationEn);

        assert!(values.contains(&"First translation.".to_owned()));
        assert!(values.contains(&"Second translation.".to_owned()));
        assert!(values.contains(&"First translation.\nSecond translation.".to_owned()));
        assert!(values.contains(&"joined translation".to_owned()));
    }

    /// A site holding a single appendix section, matching how the vendored
    /// edition files the chrestomathy.
    #[requires(!section_id.is_empty())]
    #[ensures(ret.sections_by_id.contains_key(section_id))]
    fn test_appendix_site(chapter_id: &str, section_id: &str) -> CllSite {
        let section = new!(CllSection {
            section_id: section_id.to_owned(),
            chapter_id: chapter_id.to_owned(),
            division: CllDivision::Appendix,
            number: None,
            title: "The North Wind and the Sun".to_owned(),
            title_inlines: vec![CllInline::Text("The North Wind and the Sun".to_owned())],
            parent_section_id: None,
            child_section_ids: Vec::new(),
            blocks: Vec::new(),
            source_path: "a01.xml".to_owned(),
            plain_text: String::new(),
        });
        new!(CllSite {
            metadata: CllMetadata {
                edition: jbotci_cll::cll_edition().clone(),
                chapter_count: 1,
            },
            chapters: vec![new!(CllChapter {
                chapter_id: chapter_id.to_owned(),
                division: CllDivision::Appendix,
                chapter_title: "Chrestomathy".to_owned(),
                root_section_ids: vec![section_id.to_owned()],
                prelude_blocks: Vec::new(),
            })],
            sections_by_id: BTreeMap::from([(section_id.to_owned(), section)]),
            section_order: vec![section_id.to_owned()],
            section_ids_by_normalized_reference: BTreeMap::new(),
            examples_by_id: BTreeMap::new(),
            example_ids_by_normalized_reference: BTreeMap::new(),
            anchors_by_id: BTreeMap::new(),
            index_entries: Vec::new(),
            search_chunks: Vec::new(),
        })
    }

    #[requires(!id.is_empty())]
    #[ensures(ret.test_case.provenance.len() == 1)]
    fn test_loaded_case(id: &str, provenance: Provenance) -> LoadedTestCase {
        LoadedTestCase {
            path: PathBuf::from(format!("tests/fixtures/cll/chrestomathy/{id}.toml")),
            test_case: TestCase {
                id: format!("cll.chrestomathy.{id}"),
                lojban: "coi".to_owned(),
                lojban_filename: None,
                dialect: None,
                translation_en: None,
                gloss_en: None,
                tags: Vec::new(),
                provenance: vec![provenance],
                expectations: Expectations::default(),
            },
        }
    }

    /// The audit owns site-relative staleness: the old chrestomathy shape is
    /// perfectly well formed on its own - so fixture load cannot and must not
    /// reject it - but it names chapter 22, which the vendored edition gives to
    /// a real chapter, for a section the book files under an appendix.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn audit_reports_stale_chrestomathy_division_as_an_error() {
        let site = test_appendix_site("volume-chrestomathy", "section-north-wind");
        let stale = new!(Provenance::Cll {
            chapter: Some(NonZeroU16::new(22).expect("22 is non-zero")),
            appendix: None,
            section_number: Some("22.1".parse().expect("22.1 is a section number")),
            section_id: "section-north-wind".to_owned(),
            example_number: None,
            example_id: None,
            source_path: Some("vendor/cll/chapters/a01.xml".to_owned()),
            lojban_divergence: None,
            former_cll_example: None,
        });
        // The stale shape passes structural validation; only the site sees it.
        assert!(!cll_provenance_references_example(&stale));

        let fixture = test_loaded_case("north-wind", stale.clone());
        let mut rows = Vec::new();
        audit_cll_fixture_provenance(&site, &fixture, &stale, &mut rows)
            .expect("auditing the stale fixture should not fail");

        let division_rows = rows
            .iter()
            .filter(|row| {
                [
                    "provenance.chapter",
                    "provenance.appendix",
                    "provenance.section-number",
                ]
                .contains(&row.field.as_str())
            })
            .collect::<Vec<_>>();
        assert_eq!(division_rows.len(), 3);
        for row in &division_rows {
            assert_eq!(
                row.status,
                CllFixtureMetadataAuditStatus::ProvenanceMismatch.as_str(),
                "{} should report a provenance mismatch",
                row.field
            );
            assert_eq!(
                row.severity,
                CllFixtureMetadataAuditSeverity::Error.as_str(),
                "{} should report at error severity",
                row.field
            );
        }

        // The migrated shape is clean on every division row.
        let migrated = new!(Provenance::Cll {
            chapter: None,
            appendix: Some("volume-chrestomathy".to_owned()),
            section_number: None,
            section_id: "section-north-wind".to_owned(),
            example_number: None,
            example_id: None,
            source_path: Some("vendor/cll/chapters/a01.xml".to_owned()),
            lojban_divergence: None,
            former_cll_example: None,
        });
        let fixture = test_loaded_case("north-wind", migrated.clone());
        let mut rows = Vec::new();
        audit_cll_fixture_provenance(&site, &fixture, &migrated, &mut rows)
            .expect("auditing the migrated fixture should not fail");
        assert!(
            rows.iter()
                .all(|row| row.severity == CllFixtureMetadataAuditSeverity::Info.as_str()),
            "migrated chrestomathy provenance should audit clean: {rows:?}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn test_cll_site(examples: Vec<CllExample>) -> CllSite {
        let mut divisions_by_id: BTreeMap<String, (CllDivision, Vec<String>)> = BTreeMap::new();
        let mut sections_by_id = BTreeMap::new();
        let mut section_order = Vec::new();

        for example in &examples {
            let reference = &example.reference;
            let chapter_id = test_cll_division_id(reference.division);
            divisions_by_id
                .entry(chapter_id.clone())
                .or_insert_with(|| (reference.division, Vec::new()));

            if !sections_by_id.contains_key(&reference.section_id) {
                section_order.push(reference.section_id.clone());
                let title = match &reference.section_number {
                    Some(section_number) => format!("Section {section_number}"),
                    None => reference.section_id.clone(),
                };
                sections_by_id.insert(
                    reference.section_id.clone(),
                    new!(CllSection {
                        section_id: reference.section_id.clone(),
                        chapter_id: chapter_id.clone(),
                        division: reference.division,
                        number: reference.section_number.clone(),
                        title: title.clone(),
                        title_inlines: vec![CllInline::Text(title)],
                        parent_section_id: None,
                        child_section_ids: Vec::new(),
                        blocks: Vec::new(),
                        source_path: reference.source_path.clone(),
                        plain_text: String::new(),
                    }),
                );
                divisions_by_id
                    .get_mut(&chapter_id)
                    .expect("division was inserted above")
                    .1
                    .push(reference.section_id.clone());
            }
        }

        let chapters = divisions_by_id
            .into_iter()
            .map(|(chapter_id, (division, root_section_ids))| {
                new!(CllChapter {
                    chapter_id: chapter_id.clone(),
                    division: division,
                    chapter_title: division.xref_label(&chapter_id),
                    root_section_ids: root_section_ids,
                    prelude_blocks: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        let chapter_count = chapters.len();
        let examples_by_id = examples
            .into_iter()
            .map(|example| {
                (
                    example
                        .reference
                        .example_id
                        .clone()
                        .expect("test example has ID"),
                    example,
                )
            })
            .collect();
        new!(CllSite {
            metadata: CllMetadata {
                edition: jbotci_cll::cll_edition().clone(),
                chapter_count: chapter_count,
            },
            chapters: chapters,
            sections_by_id: sections_by_id,
            section_order: section_order,
            section_ids_by_normalized_reference: BTreeMap::new(),
            examples_by_id: examples_by_id,
            example_ids_by_normalized_reference: BTreeMap::new(),
            anchors_by_id: BTreeMap::new(),
            index_entries: Vec::new(),
            search_chunks: Vec::new(),
        })
    }

    /// Every selector constraint has to survive the trip to a chunk worker.
    ///
    /// Heavy profiles fan `fixture-test` out to subprocesses, and a dropped
    /// constraint makes the worker run the wrong fixtures while still
    /// reporting success - which the full unfiltered gate can never catch,
    /// because it applies no constraints in the first place.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chunk_workers_receive_every_selector_constraint() {
        let selector = FixtureSelector::from_data(FixtureSelectorData {
            provenance: vec!["cll".to_owned()],
            tags: vec!["long-text".to_owned()],
            ids: vec!["cll.chrestomathy.north-wind".to_owned()],
            path_prefixes: vec!["cll/chrestomathy".to_owned()],
            paths: vec!["cll/chrestomathy/north-wind.toml".to_owned()],
            cll: Some(CllSelector {
                chapter: Some(NonZeroU16::new(6).expect("6 is non-zero")),
                appendix: Some("volume-chrestomathy".to_owned()),
                section_number: Some("6.3".to_owned()),
                section_id: Some("section-north-wind".to_owned()),
                example_number: Some("6.34".to_owned()),
                example_id: Some("c6e6d5".to_owned()),
            }),
            muplis: Some(MuplisSelector {
                collection_id: Some("18".to_owned()),
                item_id: Some("1".to_owned()),
                form: Some(MuplisForm::Front),
            }),
        });

        let mut command = ProcessCommand::new("xtask-full");
        append_selector_args(&mut command, &selector);
        let args = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        // `example_id` deliberately wins over `example_number` on the single
        // `--cll-example` flag, so that pair contributes one argument.
        for expected in [
            ["--provenance", "cll"],
            ["--tag", "long-text"],
            ["--id", "cll.chrestomathy.north-wind"],
            ["--path", "cll/chrestomathy/north-wind.toml"],
            ["--path-prefix", "cll/chrestomathy"],
            ["--cll-chapter", "6"],
            ["--cll-appendix", "volume-chrestomathy"],
            ["--cll-section", "6.3"],
            ["--cll-section-id", "section-north-wind"],
            ["--cll-example", "c6e6d5"],
            ["--muplis-collection", "18"],
            ["--muplis-item", "1"],
            ["--muplis-form", "front"],
        ] {
            let position = args
                .windows(2)
                .position(|window| window == expected)
                .unwrap_or_else(|| {
                    panic!("chunk workers must receive `{expected:?}`; got {args:?}")
                });
            assert!(position < args.len());
        }
        assert_eq!(
            args.len(),
            26,
            "one flag and one value per constraint: {args:?}"
        );
    }

    /// The stable division id a synthetic test site uses for a division.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn test_cll_division_id(division: CllDivision) -> String {
        match division.chapter_number() {
            Some(number) => format!("chapter-{number}"),
            None => "test-appendix".to_owned(),
        }
    }

    #[requires(!example_id.is_empty())]
    #[requires(!example_number.is_empty())]
    #[requires(!section_number.is_empty())]
    #[requires(!section_id.is_empty())]
    #[requires(!source_path.is_empty())]
    #[ensures(ret.reference.example_id.as_deref() == Some(example_id))]
    fn test_cll_example(
        example_id: &str,
        example_number: &str,
        chapter: u16,
        section_number: &str,
        section_id: &str,
        source_path: &str,
    ) -> CllExample {
        new!(CllExample {
            reference: test_cll_reference(
                example_id,
                example_number,
                chapter,
                section_number,
                section_id,
                source_path,
            ),
            label: format!("Example {chapter}.{example_number}"),
            anchor_id: example_id.to_owned(),
            title: None,
            parse_href: None,
            blocks: Vec::new(),
            lojban: "lo mlatu cu gerku".to_owned(),
            gloss_en: Some("That-which-really-is a-cat - is-a-dog.".to_owned()),
            translation_en: Some("Some cat is a dog.".to_owned()),
            lines: Vec::new(),
            plain_text: String::new(),
        })
    }

    #[requires(!example_id.is_empty())]
    #[requires(!example_number.is_empty())]
    #[requires(!section_number.is_empty())]
    #[requires(!section_id.is_empty())]
    #[requires(!source_path.is_empty())]
    #[ensures(ret.example_id.as_deref() == Some(example_id))]
    fn test_cll_reference(
        example_id: &str,
        example_number: &str,
        chapter: u16,
        section_number: &str,
        section_id: &str,
        source_path: &str,
    ) -> CllReference {
        new!(CllReference {
            division: CllDivision::Chapter {
                number: NonZeroU16::new(chapter).expect("test chapter number is non-zero"),
            },
            section_number: Some(
                section_number
                    .parse()
                    .expect("test section numbers are well formed"),
            ),
            section_id: section_id.to_owned(),
            example_number: Some(example_number.to_owned()),
            example_id: Some(example_id.to_owned()),
            source_path: source_path.to_owned(),
        })
    }

    #[requires(true)]
    #[ensures(ret.is_cll())]
    fn test_cll_provenance(example_id: Option<&str>, example_number: Option<&str>) -> Provenance {
        new!(Provenance::Cll {
            chapter: Some(NonZeroU16::new(6).expect("test chapter number is non-zero")),
            appendix: None,
            section_number: Some("6.2".to_owned()),
            section_id: "section-6.2".to_owned(),
            example_number: example_number.map(str::to_owned),
            example_id: example_id.map(str::to_owned),
            source_path: Some("chapter-6.xml".to_owned()),
            lojban_divergence: None,
            former_cll_example: None,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_recentchanges_window_is_safe_only_when_snapshot_is_retained() {
        assert!(recentchanges_covers_snapshot(
            "2026-06-07T12:00:00Z",
            "2025-11-17T15:08:48Z"
        ));
        assert!(recentchanges_covers_snapshot(
            "2026-06-07T12:00:00Z",
            "2026-06-07T12:00:00Z"
        ));
        assert!(!recentchanges_covers_snapshot(
            "2025-01-01T00:00:00Z",
            "2025-11-17T15:08:48Z"
        ));
        assert!(!recentchanges_covers_snapshot("", "2025-11-17T15:08:48Z"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_full_reconcile_plan_keeps_fetches_and_removes_by_metadata() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-wiki-plan-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let kept = test_wiki_page_entry(1, 10, "Kept");
        let changed = test_wiki_page_entry(2, 20, "Changed");
        let removed = test_wiki_page_entry(3, 30, "Removed");
        write_test_wiki_entry_files(&root, &kept);
        write_test_wiki_entry_files(&root, &changed);
        write_test_wiki_entry_files(&root, &removed);
        let existing = WikiExistingSnapshot {
            fetched_at: "2026-06-07T12:00:00Z".to_owned(),
            pages: vec![kept.clone(), changed.clone(), removed.clone()],
        };
        let remote = vec![
            test_wiki_remote_metadata(1, 10, "Kept"),
            test_wiki_remote_metadata(2, 21, "Changed"),
            test_wiki_remote_metadata(4, 40, "New"),
        ];

        let plan = build_full_wiki_snapshot_plan(Some(&existing), &root, &remote, false);

        assert_eq!(plan.source, WikiSnapshotPlanSource::FullReconcile);
        assert_eq!(
            plan.keep
                .iter()
                .map(|entry| entry.pageid)
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(
            plan.fetch
                .iter()
                .map(|metadata| metadata.pageid)
                .collect::<Vec<_>>(),
            vec![2, 4]
        );
        assert_eq!(
            plan.removed
                .iter()
                .map(|entry| entry.pageid)
                .collect::<Vec<_>>(),
            vec![3]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_parsoid_pair_validation_requires_matching_revision_and_metadata() {
        let source = test_wiki_source_revision(122741);
        let valid = WikiParsoidHtml {
            revid: 122741,
            html: r#"<html about="x" mw:htmlVersion="2.4.0"></html>"#.to_owned(),
        };
        let wrong_revision = WikiParsoidHtml {
            revid: 122742,
            html: valid.html.clone(),
        };
        let missing_metadata = WikiParsoidHtml {
            revid: 122741,
            html: "<html></html>".to_owned(),
        };

        assert!(wiki_parsoid_source_pair_is_valid(&valid, &source));
        assert!(!wiki_parsoid_source_pair_is_valid(&wrong_revision, &source));
        assert!(!wiki_parsoid_source_pair_is_valid(
            &missing_metadata,
            &source
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_progress_detail_reports_counts_retries_and_current_title() {
        let detail = wiki_page_progress_detail(12, 3, 1, 1, 2, "The Complete Lojban Language");
        assert!(detail.contains("kept 12"));
        assert!(detail.contains("fetched 3"));
        assert!(detail.contains("failed 1"));
        assert!(detail.contains("removed 1"));
        assert!(detail.contains("retries 2"));
        assert!(detail.contains("The Complete Lojban Language"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_page_fetch_error_records_metadata_and_message() {
        let metadata = test_wiki_remote_metadata(104, 74046, "cipra/jbo");
        let error = anyhow::anyhow!("missing content for page ID 104");

        let record = wiki_page_fetch_error(&metadata, &error);

        assert_eq!(record.pageid, 104);
        assert_eq!(record.ns, 0);
        assert_eq!(record.title, "cipra/jbo");
        assert_eq!(record.lastrevid, Some(74046));
        assert!(record.error.contains("missing content"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wiki_rest_retry_policy_does_not_retry_page_render_500() {
        assert!(is_transient_status(500));
        assert!(!is_transient_rest_status(500));
        assert!(is_transient_rest_status(503));
        assert!(is_transient_rest_status(429));
    }

    #[requires(pageid > 0)]
    #[requires(revid > 0)]
    #[requires(!title.is_empty())]
    #[ensures(ret.pageid == pageid)]
    fn test_wiki_page_entry(pageid: u64, revid: u64, title: &str) -> WikiPageIndexEntry {
        let paths = wiki_page_paths(pageid);
        WikiPageIndexEntry {
            pageid,
            ns: 0,
            title: title.to_owned(),
            redirect: false,
            revid: Some(revid),
            timestamp: Some("2026-06-07T12:00:00Z".to_owned()),
            model: "wikitext".to_owned(),
            bytes: 42,
            source_sha256: "a".repeat(64),
            parsoid_html_sha256: "b".repeat(64),
            meta: relative_path_string(&paths.meta),
            source: relative_path_string(&paths.source),
            parsoid_html: relative_path_string(&paths.parsoid_html),
        }
    }

    #[requires(pageid > 0)]
    #[requires(revid > 0)]
    #[requires(!title.is_empty())]
    #[ensures(ret.pageid == pageid)]
    fn test_wiki_remote_metadata(pageid: u64, revid: u64, title: &str) -> WikiPageRemoteMetadata {
        WikiPageRemoteMetadata {
            pageid,
            ns: 0,
            title: title.to_owned(),
            touched: Some("2026-06-07T12:00:00Z".to_owned()),
            lastrevid: Some(revid),
            length: Some(42),
            redirect: false,
            protection: serde_json::Value::Array(Vec::new()),
            revision: Some(test_wiki_revision(revid)),
        }
    }

    #[requires(revid > 0)]
    #[ensures(ret.revid == revid)]
    fn test_wiki_revision(revid: u64) -> WikiRevisionMetadata {
        WikiRevisionMetadata {
            revid,
            parentid: Some(revid - 1),
            timestamp: "2026-06-07T12:00:00Z".to_owned(),
            user: Some("Test".to_owned()),
            userid: Some(1),
            comment: "test".to_owned(),
            size: Some(42),
            sha1: Some("sha1".to_owned()),
            contentmodel: "wikitext".to_owned(),
            contentformat: Some("text/x-wiki".to_owned()),
        }
    }

    #[requires(revid > 0)]
    #[ensures(ret.revision.revid == revid)]
    fn test_wiki_source_revision(revid: u64) -> WikiFetchedSourceRevision {
        WikiFetchedSourceRevision {
            pageid: 1,
            ns: 0,
            title: "Test".to_owned(),
            touched: Some("2026-06-07T12:00:00Z".to_owned()),
            lastrevid: Some(revid),
            length: Some(42),
            redirect: false,
            protection: serde_json::Value::Array(Vec::new()),
            revision: test_wiki_revision(revid),
            source: "test source".to_owned(),
        }
    }

    #[requires(root.components().next().is_some())]
    #[requires(entry.pageid > 0)]
    #[ensures(true)]
    fn write_test_wiki_entry_files(root: &Path, entry: &WikiPageIndexEntry) {
        for relative in [&entry.meta, &entry.source, &entry.parsoid_html] {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "test").unwrap();
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_container_engine_args_resolve_without_path_probe() {
        assert_eq!(
            ContainerEngineArg::Docker.resolve().expect("docker engine"),
            ContainerEngine::Docker
        );
        assert_eq!(
            ContainerEngineArg::Podman.resolve().expect("podman engine"),
            ContainerEngine::Podman
        );
        assert_eq!(ContainerEngine::Docker.command_name(), "docker");
        assert_eq!(ContainerEngine::Podman.command_name(), "podman");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r2_keys_need_no_encoding_and_have_no_empty_or_relative_part() {
        for key in [
            "test/v1",
            "embeddings/web/v1",
            "embeddings/gguf/v1",
            "models/f2llm-v2-0.6b-webgpu/v1/tensors/A_b.part0001.0123456789abcdef.bin",
        ] {
            assert_eq!(normalize_r2_key(key).unwrap(), key);
            assert_eq!(normalize_r2_key(&format!("/{key}/")).unwrap(), key);
        }
        for key in REFUSED_R2_KEYS {
            let error = normalize_r2_key(key).unwrap_err().to_string();
            assert!(error.contains(&format!("`{key}`")), "{error}");
        }
    }

    const REFUSED_R2_KEYS: [&str; 15] = [
        "test/run-#1500",
        "test/release%20candidate",
        "test/run?1500",
        r"test\v1",
        "test/release candidate",
        "test/v1 ",
        "test/é",
        "test/v1\n",
        "test//v1",
        "test/v1//",
        "test/../v1",
        "test/./v1",
        "..",
        "/",
        "",
    ];

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn publish_commands_refuse_a_prefix_that_wrangler_reads_in_another_way() {
        // The parser refuses the prefix, so no session, build or request can start.
        // Do not run a parsed command here, because it can publish.
        for (command, option) in [
            ("publish-web-embeddings-r2", "--prefix"),
            ("publish-gguf-embeddings-r2", "--prefix"),
            ("publish-f2llm-webgpu-r2", "--embedding-prefix"),
        ] {
            let parse = |prefix: &str| Cli::try_parse_from(["xtask-full", command, option, prefix]);
            for prefix in ["test/v1", "/embeddings/web/v1/"] {
                let expected = prefix.trim_matches('/');
                let parsed = match parse(prefix).unwrap().command {
                    Command::PublishWebEmbeddingsR2(args) => args.prefix,
                    Command::PublishGgufEmbeddingsR2(args) => args.prefix,
                    Command::PublishF2LlmWebgpuR2(args) => args.embedding_prefix,
                    _ => panic!("wrong command"),
                };
                assert_eq!(parsed, expected, "{command}");
            }
            for prefix in REFUSED_R2_KEYS {
                let error = parse(prefix).unwrap_err().to_string();
                assert!(error.contains(option), "{command}: {error}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_combined_publication_plans_every_batch_before_the_first_request() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-f2llm-batches-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let models = root.join("models");
        let vectors = root.join("vectors");
        let fallback = f2llm_onnx_fallback_out_dir(&models);
        for tree in F2LLM_MODEL_SPECS
            .iter()
            .map(|spec| f2llm_model_artifact_out_dir(&models, spec))
            .chain([fallback.clone()])
        {
            fs::create_dir_all(&tree).unwrap();
            fs::write(tree.join("manifest.json"), "{}").unwrap();
        }
        let pack = vectors.join("models/model/packs/pack");
        fs::create_dir_all(&pack).unwrap();
        fs::write(pack.join("vectors.f16"), "vectors").unwrap();
        fs::write(pack.join("items.json"), "[]").unwrap();
        let write_manifest = |vector_url: &str| {
            let manifest = serde_json::json!({"corpora": [
                {"items_url": "items.json", "vector_url": vector_url}]});
            write_json_file(&pack.join("manifest.json"), &manifest).unwrap();
        };
        write_manifest("vectors.f16");
        let catalog = serde_json::json!({"models": [{"vector_spaces": [
            {"manifest_url": "models/model/packs/pack/manifest.json"}]}]});
        write_json_file(&vectors.join("catalog.json"), &catalog).unwrap();

        let plan = || f2llm_publication_batches(&models, &vectors, "test/v1");
        let prefixes = plan().unwrap();
        assert_eq!(
            prefixes
                .iter()
                .map(|batch| batch.prefix.as_str())
                .collect::<Vec<_>>(),
            [
                "models/f2llm-v2-80m-webgpu/v1",
                "models/f2llm-v2-160m-webgpu/v1",
                "models/f2llm-v2-330m-webgpu/v1",
                "models/f2llm-v2-0.6b-webgpu/v1",
                F2LLM_ONNX_FALLBACK_R2_PREFIX,
                "test/v1",
            ]
        );
        // A model file in the fifth batch.
        let unusual = fallback.join("model #1.onnx");
        fs::write(&unusual, "model").unwrap();
        let error = format!("{:#}", plan().unwrap_err());
        assert!(error.contains("model #1.onnx"), "{error}");
        fs::remove_file(&unusual).unwrap();
        // A data file that the manifest in the last batch names.
        fs::write(pack.join("vectors%201.f16"), "vectors").unwrap();
        write_manifest("vectors%201.f16");
        let error = format!("{:#}", plan().unwrap_err());
        assert!(error.contains("vectors%201.f16"), "{error}");

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r2_upload_plan_writes_only_prefixed_objects_and_catalog_last() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-r2-plan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pack =
            root.join("models/model/spaces/transformers-js-q4/packs/pack/corpora/dictionary");
        fs::create_dir_all(&pack).unwrap();
        fs::write(
            root.join("catalog.json"),
            r#"{
  "schema_version": 1,
  "models": [
    {
      "model_key": "model",
      "vector_spaces": [
        {
          "vector_space_key": "transformers-js-q4",
          "latest_pack_id": "pack",
          "manifest_url": "models/model/spaces/transformers-js-q4/packs/pack/manifest.json",
          "compatible_query_runtimes": []
        }
      ]
    }
  ]
}
"#,
        )
        .unwrap();
        jbotci_embeddings::write_brotli_sibling(&root.join("catalog.json")).unwrap();
        fs::write(
            root.join("models/model/spaces/transformers-js-q4/packs/pack/manifest.json"),
            r#"{
  "schema_version": 1,
  "corpora": [
    {
      "corpus_id": "dictionary",
      "items_url": "corpora/dictionary/items.json",
      "vector_url": "corpora/dictionary/vectors.f32"
    }
  ]
}
"#,
        )
        .unwrap();
        jbotci_embeddings::write_brotli_sibling(
            &root.join("models/model/spaces/transformers-js-q4/packs/pack/manifest.json"),
        )
        .unwrap();
        fs::write(pack.join("items.json"), "[]").unwrap();
        jbotci_embeddings::write_brotli_sibling(&pack.join("items.json")).unwrap();
        fs::write(pack.join("vectors.f32"), [0_u8, 1, 2, 3]).unwrap();
        jbotci_embeddings::write_brotli_sibling(&pack.join("vectors.f32")).unwrap();
        fs::write(root.join("stale.json"), "{}").unwrap();
        fs::write(root.join("stale.json.br"), "compressed stale").unwrap();

        let objects = r2_upload_objects_without_catalog(&root, "/embeddings/web/v1/").unwrap();
        let keys = objects
            .iter()
            .map(|object| object.object_key.as_str())
            .collect::<Vec<_>>();

        assert!(keys.iter().all(|key| key.starts_with("embeddings/web/v1/")));
        assert!(!keys.iter().any(|key| key.ends_with(".br")));
        assert!(!keys.iter().any(|key| key.ends_with("stale.json")));
        assert!(!keys.iter().any(|key| key.ends_with("catalog.json")));
        assert!(keys.iter().any(|key| key.ends_with("/manifest.json")));
        assert!(keys.iter().any(|key| key.ends_with("/items.json")));
        assert!(keys.iter().any(|key| key.ends_with("/vectors.f32")));

        let catalog = r2_upload_object_for_key(&root, "embeddings/web/v1", "catalog.json").unwrap();
        assert_eq!(catalog.object_key, "embeddings/web/v1/catalog.json");
        assert_eq!(catalog.content_type, "application/json; charset=utf-8");
        assert_eq!(catalog.content_encoding, Some("br"));
        assert_eq!(catalog.role.cache_control(), R2_CATALOG_CACHE_CONTROL);
        assert!(catalog.local_path.ends_with("catalog.json.br"));

        let vectors = objects
            .iter()
            .find(|object| object.object_key.ends_with("/vectors.f32"))
            .unwrap();
        assert_eq!(vectors.content_type, "application/octet-stream");
        assert_eq!(vectors.content_encoding, Some("br"));
        assert_eq!(vectors.role.cache_control(), R2_IMMUTABLE_CACHE_CONTROL);
        assert!(vectors.local_path.ends_with("vectors.f32.br"));

        fs::write(pack.join("vectors.f32.br"), b"truncated").unwrap();
        assert!(r2_upload_objects_without_catalog(&root, "/embeddings/web/v1/").is_err());
        fs::write(pack.join("vectors.f32"), b"wrong").unwrap();
        jbotci_embeddings::write_brotli_sibling(&pack.join("vectors.f32")).unwrap();
        fs::write(pack.join("vectors.f32"), [0_u8, 1, 2, 3]).unwrap();
        assert!(r2_upload_objects_without_catalog(&root, "/embeddings/web/v1/").is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_r2_upload_plan_follows_manifest_items_and_shards() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-native-r2-plan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pack = root.join("models/model/packs/pack/corpora/vlacku-en");
        fs::create_dir_all(&pack).unwrap();
        fs::write(
            root.join("catalog.json"),
            r#"{
  "schema_version": 1,
  "models": [
    {
      "model_key": "model",
      "latest_pack_id": "pack",
      "manifest_url": "models/model/packs/pack/manifest.json"
    }
  ]
}
"#,
        )
        .unwrap();
        fs::write(
            root.join("models/model/packs/pack/manifest.json"),
            r#"{
  "schema_version": 1,
  "corpora": [
    {
      "corpus_id": "vlacku-en",
      "items_url": "corpora/vlacku-en/items.json",
      "shards": [
        {
          "url": "corpora/vlacku-en/vectors-0000.f32",
          "byte_len": 4,
          "sha256": "unused"
        }
      ]
    }
  ]
}
"#,
        )
        .unwrap();
        fs::write(pack.join("items.json"), "[]").unwrap();
        jbotci_embeddings::write_brotli_sibling(&pack.join("items.json")).unwrap();
        fs::write(pack.join("vectors-0000.f32"), [0_u8, 1, 2, 3]).unwrap();
        jbotci_embeddings::write_brotli_sibling(&pack.join("vectors-0000.f32")).unwrap();
        fs::write(root.join("stale.json"), "{}").unwrap();

        let objects = r2_upload_native_objects_without_catalog(&root, GGUF_EMBEDDINGS_R2_PREFIX)
            .expect("native R2 plan");
        let keys = objects
            .iter()
            .map(|object| object.object_key.as_str())
            .collect::<Vec<_>>();

        assert!(
            keys.iter()
                .all(|key| key.starts_with("embeddings/gguf/v1/"))
        );
        assert!(!keys.iter().any(|key| key.ends_with("catalog.json")));
        assert!(!keys.iter().any(|key| key.ends_with("stale.json")));
        assert!(keys.iter().any(|key| key.ends_with("/manifest.json")));
        assert!(keys.iter().any(|key| key.ends_with("/items.json")));
        assert!(keys.iter().any(|key| key.ends_with("/vectors-0000.f32")));

        let vectors = objects
            .iter()
            .find(|object| object.object_key.ends_with("/vectors-0000.f32"))
            .unwrap();
        assert_eq!(vectors.content_type, "application/octet-stream");
        assert_eq!(vectors.content_encoding, Some("br"));
        assert_eq!(vectors.role.cache_control(), R2_IMMUTABLE_CACHE_CONTROL);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r2_upload_policy_uses_short_catalog_cache_and_immutable_pack_cache() {
        assert_eq!(
            r2_content_type("catalog.json"),
            "application/json; charset=utf-8"
        );
        assert_eq!(
            r2_content_type("models/model/spaces/q4/packs/pack/corpora/dictionary/vectors.f32"),
            "application/octet-stream"
        );
        assert_eq!(
            r2_content_type("models/model/spaces/q4/packs/pack/corpora/dictionary/vectors.f16"),
            "application/octet-stream"
        );
        for (key, role, cache_control) in [
            (
                "packs/v1/catalog.json",
                R2ObjectRole::Catalog,
                R2_CATALOG_CACHE_CONTROL,
            ),
            (
                "packs/v1/models/model/spaces/q4/packs/pack/manifest.json",
                R2ObjectRole::Manifest,
                R2_CATALOG_CACHE_CONTROL,
            ),
            (
                "packs/v1/models/model/spaces/q4/packs/pack/corpora/dictionary/vectors.f16",
                R2ObjectRole::Data,
                R2_IMMUTABLE_CACHE_CONTROL,
            ),
            (
                "packs/v1/models/model/catalog.json",
                R2ObjectRole::Data,
                R2_IMMUTABLE_CACHE_CONTROL,
            ),
            (
                "packs/v2/catalog.json",
                R2ObjectRole::Data,
                R2_IMMUTABLE_CACHE_CONTROL,
            ),
        ] {
            assert_eq!(R2ObjectRole::of(key, &["packs/v1"]), role, "{key}");
            assert_eq!(role.cache_control(), cache_control, "{key}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedding_catalog_merge_preserves_gemma_and_replaces_f2llm() {
        let remote = serde_json::json!({
            "schema_version": 1,
            "models": [
                {
                    "model_key": "embedding-gemma-300m-q4-768",
                    "vector_spaces": [{"vector_space_key": "gemma-q4"}]
                },
                {
                    "model_key": F2LLM_80M_MODEL_KEY,
                    "vector_spaces": [{"vector_space_key": "old"}]
                }
            ]
        });
        let replacement = serde_json::json!({
            "schema_version": 1,
            "models": [
                {
                    "model_key": F2LLM_80M_MODEL_KEY,
                    "vector_spaces": [{"vector_space_key": "new"}]
                }
            ]
        });

        let merged = merge_embedding_catalog_models(
            remote,
            replacement,
            &BTreeSet::from([F2LLM_80M_MODEL_KEY.to_owned()]),
        )
        .unwrap();
        let models = merged["models"].as_array().unwrap();

        assert_eq!(models.len(), 2);
        assert_eq!(models[0]["model_key"], "embedding-gemma-300m-q4-768");
        assert_eq!(models[1]["model_key"], F2LLM_80M_MODEL_KEY);
        assert_eq!(models[1]["vector_spaces"][0]["vector_space_key"], "new");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedding_catalog_merge_replaces_all_f2llm_models() {
        let remote = serde_json::json!({
            "schema_version": 1,
            "models": [
                {"model_key": "embedding-gemma-300m-q4-768"},
                {"model_key": F2LLM_80M_MODEL_KEY, "vector_spaces": [{"vector_space_key": "old-80m"}]},
                {"model_key": F2LLM_330M_MODEL_KEY, "vector_spaces": [{"vector_space_key": "old-330m"}]}
            ]
        });
        let replacement = serde_json::json!({
            "schema_version": 1,
            "models": [
                {"model_key": F2LLM_80M_MODEL_KEY, "vector_spaces": [{"vector_space_key": "new-80m"}]},
                {"model_key": F2LLM_160M_MODEL_KEY, "vector_spaces": [{"vector_space_key": "new-160m"}]},
                {"model_key": F2LLM_330M_MODEL_KEY, "vector_spaces": [{"vector_space_key": "new-330m"}]},
                {"model_key": F2LLM_0_6B_MODEL_KEY, "vector_spaces": [{"vector_space_key": "new-0.6b"}]}
            ]
        });
        let model_keys = F2LLM_MODEL_SPECS
            .iter()
            .map(|spec| spec.model_key.to_owned())
            .collect::<BTreeSet<_>>();

        let merged = merge_embedding_catalog_models(remote, replacement, &model_keys).unwrap();
        let models = merged["models"].as_array().unwrap();
        let merged_keys = models
            .iter()
            .map(|model| model["model_key"].as_str().unwrap())
            .collect::<Vec<_>>();

        assert_eq!(merged_keys[0], "embedding-gemma-300m-q4-768");
        assert_eq!(merged_keys[1], F2LLM_80M_MODEL_KEY);
        assert_eq!(merged_keys[2], F2LLM_330M_MODEL_KEY);
        assert!(merged_keys.contains(&F2LLM_160M_MODEL_KEY));
        assert!(merged_keys.contains(&F2LLM_0_6B_MODEL_KEY));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn f2llm_model_upload_plan_uploads_manifest_last() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-f2llm-model-r2-plan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("tensors/layer")).unwrap();
        fs::write(root.join("manifest.json"), "{}").unwrap();
        jbotci_embeddings::write_brotli_sibling(&root.join("manifest.json")).unwrap();
        fs::write(root.join("tokenizer.abc.compact.json"), "{}").unwrap();
        fs::write(root.join("tensors/layer/data.abc.bin"), [1_u8, 2, 3]).unwrap();

        let objects = r2_upload_tree_objects(&root, F2LLM_MODEL_SPECS[0].webgpu_r2_prefix).unwrap();
        let keys = objects
            .iter()
            .map(|object| object.object_key.as_str())
            .collect::<Vec<_>>();

        assert!(
            keys.iter()
                .all(|key| key.starts_with(F2LLM_MODEL_SPECS[0].webgpu_r2_prefix))
        );
        assert_eq!(
            keys.last().copied(),
            Some("models/f2llm-v2-80m-webgpu/v1/manifest.json")
        );
        let manifest = objects.last().unwrap();
        assert_eq!(manifest.content_encoding, Some("br"));
        assert_eq!(manifest.role.cache_control(), R2_CATALOG_CACHE_CONTROL);
        let tensor = objects
            .iter()
            .find(|object| object.object_key.ends_with("data.abc.bin"))
            .unwrap();
        assert_eq!(tensor.role.cache_control(), R2_IMMUTABLE_CACHE_CONTROL);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn f2llm_q4_onnx_resolves_relative_to_artifact_root() {
        let root = absolute_path(Path::new(".jbotci-build/test-f2llm-artifacts")).unwrap();

        let resolved = resolve_f2llm_spec_q4_onnx(&F2LLM_MODEL_SPECS[1], Some(&root)).unwrap();

        assert_eq!(
            resolved,
            root.join("f2llm-v2-160m-q4-640-q4-hqq32-transformersjs/onnx/model_q4.onnx")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn f2llm_q4_onnx_override_does_not_require_known_model_key() {
        let override_path = absolute_path(Path::new(".jbotci-build/custom/model_q4.onnx")).unwrap();

        let resolved = resolve_f2llm_q4_onnx(Some(&override_path), None, "custom-model").unwrap();

        assert_eq!(resolved, override_path);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_test_summary_json_rejects_unknown_fields() {
        let summary = parse_fixture_test_summary(
            r#"{"fixtures":2,"facets":1,"passed":1,"xfailed":0,"failed":1,"skipped":0}"#,
        )
        .unwrap();

        assert_eq!(summary.selected_fixtures, 2);
        assert!(
            parse_fixture_test_summary(
                r#"{"fixtures":2,"facets":1,"passed":1,"xfailed":0,"failed":1,"skipped":0,"typo":9}"#
            )
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_expectation_matches_sha256_only_expectations() {
        let expectation = fixtures::TextExpectation {
            text: String::new(),
            sha256: Some(sha256_hex(b"large generated baseline")),
        };

        assert!(text_expectation_matches(
            &expectation,
            "large generated baseline"
        ));
        assert!(!text_expectation_matches(
            &expectation,
            "different baseline"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_regeneration_preserves_sha256_only_representation() {
        let mut expectation = fixtures::TextExpectation {
            text: String::new(),
            sha256: Some(sha256_hex(b"old generated baseline")),
        };

        refresh_existing_text_expectation(&mut expectation, "new generated baseline".to_owned());

        assert!(expectation.text.is_empty());
        assert_eq!(
            expectation.sha256.as_deref(),
            Some(sha256_hex(b"new generated baseline").as_str())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_rewrite_summary_json_rejects_unknown_fields() {
        let summary = parse_fixture_rewrite_summary(r#"{"fixtures":3,"rewritten":2}"#).unwrap();

        assert_eq!(summary.processed, 3);
        assert_eq!(summary.rewritten, 2);
        assert!(parse_fixture_rewrite_summary(r#"{"fixtures":3,"rewritten":2,"typo":1}"#).is_err());
    }

    /// The chrestomathy long texts are the only fixtures whose input is lifted
    /// wholesale out of the book, and nothing re-checked them once
    /// `export-long-text-fixtures` had written them. A vendored edition that
    /// reprints a text - which is exactly what colojban 1.3.4 did to three of
    /// them - would otherwise leave the fixture quietly parsing last edition's
    /// words while its provenance still named the section.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_fixture_texts_still_match_the_vendored_book() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask-full sits in the workspace");
        let fixture_dir = workspace.join("tests/fixtures/cll/chrestomathy");

        // The chapter the book calls the chrestomathy, taken from the same
        // vendored file the importer reads. Walking the chapter's own sections
        // rather than the hand-maintained parse metadata is the point: a text
        // the book adds and nobody records in that metadata would otherwise
        // never be looked for at all.
        let import_metadata = fs::read_to_string(workspace.join("vendor/cll-import-metadata.toml"))
            .expect("the vendored import metadata is readable");
        let chapter_id = import_metadata
            .lines()
            .find_map(|line| line.strip_prefix("chrestomathy_chapter_id = "))
            .map(|value| value.trim().trim_matches('"').to_owned())
            .expect("the import metadata names the chrestomathy chapter");
        let chapter = site
            .chapters
            .iter()
            .find(|chapter| chapter.chapter_id == chapter_id)
            .unwrap_or_else(|| panic!("the book still has a `{chapter_id}` chapter"));

        let texts = chrestomathy_section_texts(site)
            .into_iter()
            .map(|section| {
                let section = section.into_data();
                (section.section_id, section.text)
            })
            .collect::<BTreeMap<_, _>>();

        for section_id in &chapter.root_section_ids {
            let text = texts.get(section_id).unwrap_or_else(|| {
                panic!(
                    "the book prints `{section_id}` in the chrestomathy but it yields no long \
                     text; add it to vendor/cll-chrestomathy.toml and export its fixture"
                )
            });
            let path = fixture_dir.join(format!(
                "texts/{}.lojban",
                long_text_section_slug(section_id)
            ));
            let stored = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert_eq!(
                stored,
                *text,
                "`{}` no longer matches the vendored book; re-run export-long-text-fixtures and \
                 regenerate the expectations",
                path.display()
            );
        }

        // And no fixture is left behind for a text the book has dropped.
        let stored_texts = fs::read_dir(fixture_dir.join("texts"))
            .expect("the chrestomathy texts directory exists")
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|value| value == "lojban")
            })
            .count();
        assert_eq!(
            stored_texts,
            chapter.root_section_ids.len(),
            "every stored chrestomathy text belongs to a section the book still prints"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn default_fixture_rewrite_does_not_synthesize_missing_facets() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join(
            "tests/fixtures/adhoc/morphology/camxes-compatible/cgv-warning-accepts-atkuila.toml",
        );
        let root = std::env::temp_dir().join(format!(
            "jbotci-fixture-rewrite-missing-facets-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let target = root.join("fixture.toml");
        fs::copy(&source, &target).unwrap();
        let before = fs::read(&target).unwrap();

        let summary = fixture_rewrite_paths(
            vec![target.clone()],
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        )
        .unwrap();

        assert_eq!(summary.rewritten, 0);
        assert_eq!(fs::read(&target).unwrap(), before);
        assert_eq!(
            summary
                .facet_coverage
                .get(&Facet::VlaseiBrackets)
                .map(|coverage| coverage.absent),
            Some(1)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_diagnostics_rewrite_preserves_multiline_raw_text() {
        let source = r#"
id = "adhoc.syntax"
lojban = "coi"

[expectations.syntax]
status = "failure"
raw = '''
diagnostics = "not a real key"
'''
diagnostics = []
"#;

        let updated = replace_syntax_diagnostics_value(
            source,
            r#"[{ severity = "error", code = "syntax.parse" }]"#,
        )
        .unwrap();
        let value: toml::Value = toml::from_str(&updated).unwrap();

        assert_eq!(
            value["expectations"]["syntax"]["raw"].as_str(),
            Some("diagnostics = \"not a real key\"\n")
        );
        assert_eq!(
            value["expectations"]["syntax"]["diagnostics"][0]["code"].as_str(),
            Some("syntax.parse")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_output_rewrite_preserves_multiline_sibling_text() {
        let source = r#"
id = "adhoc.gentufa"
lojban = "coi"

[expectations.output.gentufa]
brackets = "old"
tree = '''
brackets = "not a real key"
'''
"#;
        let replacements = GentufaOutputReplacements {
            normal: GentufaOutputSectionReplacements {
                brackets: Some(format_fixture_text_expectation_value("new".to_owned()).unwrap()),
                ..GentufaOutputSectionReplacements::default()
            },
            ..GentufaOutputReplacements::default()
        };

        let updated = replace_gentufa_output_sections(source, &replacements).unwrap();
        let value: toml::Value = toml::from_str(&updated).unwrap();

        assert_eq!(
            value["expectations"]["output"]["gentufa"]["brackets"].as_str(),
            Some("new")
        );
        assert_eq!(
            value["expectations"]["output"]["gentufa"]["tree"].as_str(),
            Some("brackets = \"not a real key\"\n")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn flat_web_asset_copy_prunes_obsolete_files_without_replacing_target_directory() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-flat-assets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let source = root.join("source");
        let target = root.join("target");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(source.join("current.txt"), "current").unwrap();
        fs::write(target.join("current.txt"), "old").unwrap();
        fs::write(target.join("obsolete.txt"), "obsolete").unwrap();
        fs::create_dir(target.join("nested")).unwrap();
        fs::create_dir(target.join(WEB_ASSET_SYNC_TEMP_DIR_NAME)).unwrap();

        copy_flat_web_asset_dir(&source, &target, "test asset").unwrap();

        assert_eq!(
            fs::read_to_string(target.join("current.txt")).unwrap(),
            "current"
        );
        assert!(!target.join("obsolete.txt").exists());
        assert!(!target.join(WEB_ASSET_SYNC_TEMP_DIR_NAME).exists());
        assert!(target.join("nested").is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn release_service_worker_precache_excludes_sidecars_and_embeddings() {
        let root = std::env::temp_dir().join(format!(
            "jbotci-xtask-sw-assets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let public = root.join("public");
        fs::create_dir_all(public.join("assets/embeddings/web/v1")).unwrap();
        fs::create_dir_all(public.join("assets/icons")).unwrap();
        fs::write(public.join("index.html"), "<!doctype html>").unwrap();
        fs::write(public.join("assets/manifest.webmanifest"), "{}").unwrap();
        fs::write(public.join("service-worker.js"), "old").unwrap();
        fs::write(public.join("assets/app.js"), "app").unwrap();
        fs::write(public.join("assets/app.js.br"), "compressed").unwrap();
        fs::write(public.join("assets/app.js.map"), "sourcemap").unwrap();
        fs::write(public.join("assets/icons/jbotci-icon-512.png"), "icon").unwrap();
        fs::write(
            public.join("assets/embeddings/web/v1/catalog.json"),
            "embedding",
        )
        .unwrap();

        let paths = release_service_worker_precache_paths(&public).unwrap();

        assert_eq!(
            paths,
            vec![
                "assets/app.js".to_owned(),
                "assets/icons/jbotci-icon-512.png".to_owned(),
                "assets/manifest.webmanifest".to_owned(),
                "index.html".to_owned(),
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn release_service_worker_script_uses_network_first() {
        let paths = vec![
            "assets/app-module-ready.js".to_owned(),
            "assets/manifest.webmanifest".to_owned(),
            "index.html".to_owned(),
        ];
        let script = render_release_service_worker("abc123", &paths).unwrap();

        assert!(script.contains("const CACHE_VERSION = \"abc123\";"));
        assert!(script.contains("networkFirst(request, RUNTIME_CACHE_NAME, APP_SHELL_URL)"));
        assert!(script.contains("\"assets/app-module-ready.js\""));
        assert!(script.contains("shouldBypassHttpCache(path) ? \"reload\" : \"default\""));
        assert!(script.contains("PRECACHE_PATHS_SET.has(relativePath)"));
        assert!(script.contains("new Request(request, { cache: \"reload\" })"));
        assert!(script.contains("ignoreSearch: true"));
        assert!(script.contains("isWasmBindgenStableModuleAsset"));
        assert!(script.contains("\"assets/manifest.webmanifest\""));
    }
}
