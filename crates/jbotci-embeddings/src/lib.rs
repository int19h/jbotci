//! Native and web embedding model, vector-pack, and semantic search support.

mod client_corpus;
mod pack_install;
mod pack_inventory;

use pack_install::{
    InstallPackReader, PackWork, ProjectedSeed, catalog_selecting_pack, place_staged_pack,
    plan_install, plan_install_after_seed, plan_install_with_reader, plan_seed_install,
    retire_pack_slot, switch_pack_catalog,
};
pub use pack_install::{
    copy_native_pack_for_export, refuse_pack_copy_links, seed_native_reuse_index,
    seed_native_reuse_index_with_inventory, validate_native_export,
};
pub use pack_inventory::PackFileInventory;
#[cfg(all(test, feature = "native-llama"))]
mod setup_tests;

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, expensive_requires,
    invariant, new, requires,
};
use directories::ProjectDirs;
use jbotci_cll::{
    CllSearchChunk, CllSearchMatch, CuktaSearchMode, CuktaSearchOutput, CuktaSearchWindow,
    CuktaTargetFilter, cll_search_all_chunks,
};
use jbotci_dictionary::Dictionary;
pub use jbotci_embedding_inputs::{
    CUKTA_CORPUS_ID, DEFAULT_INPUT_FORMAT_VERSION, DEFAULT_MODEL_DIMENSIONS, DEFAULT_MODEL_KEY,
    DEFAULT_MODEL_REVISION, RETRIEVAL_DOCUMENT_PREFIX, RETRIEVAL_QUERY_PREFIX, VLACKU_CORPUS_ID,
    build_retrieval_document_input, build_retrieval_query_input, cll_embedding_input,
    cll_fingerprint, dictionary_embedding_input, dictionary_embedding_kind, dictionary_fingerprint,
    sha256_hex_bytes,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[cfg(feature = "native-llama")]
pub mod native;

pub const EMBEDDING_INDEX_DIR_ENV: &str = "JBOTCI_EMBEDDING_INDEX_DIR";
pub const EMBEDDING_MODEL_DIR_ENV: &str = "JBOTCI_EMBEDDING_MODEL_DIR";
pub const HF_ENDPOINT_ENV: &str = "HF_ENDPOINT";
pub const HF_TOKEN_ENV: &str = "HF_TOKEN";
pub const F2LLM_NATIVE_VECTOR_SPACE_KEY: &str = "jbotci-native-f2llm-q4-k-m-windowed-2048-v3";
pub const INDEX_SCHEMA_VERSION: u32 = 1;
pub const INDEX_BASE_VERSION: &str = "v1";
pub const DEFAULT_VECTOR_SHARD_TARGET_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_GGUF_EMBEDDINGS_BASE_URL: &str = "https://assets.jbotci.app/embeddings/gguf/v1";

const NATIVE_PARTIAL_BUILD_SCHEMA_VERSION: u32 = 3;
const NATIVE_MAX_WINDOW_TOKENS: u32 = 2048;
const NATIVE_PARTIAL_BUILD_SOURCE: &str = "native-partial";
const NATIVE_PARTIAL_BUILD_FILE: &str = "native-local-build.json";
const NATIVE_VECTOR_CHUNK_ROWS: usize = 256;
const DOWNLOAD_CHUNK_BYTES: usize = 1024 * 1024;
const DEFAULT_HF_ENDPOINT: &str = "https://huggingface.co";
const INVALID_MODEL_REMEDY: &str = "Remove the invalid model file and retry.";
const DOWNLOAD_BUSY_MESSAGE: &str = "another download of this model is running";

// Tests on this thread read this endpoint.
// Other tests keep the process value of HF_ENDPOINT.
#[cfg(test)]
thread_local! {
    static TEST_MODEL_ENDPOINT: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}
const DEFAULT_WEB_DTYPE: &str = "q4";
const LLAMA_CPP_4_RUNTIME_VERSION: &str = "0.3.0";
// Upstream version of the vendored source, recorded in llama-cpp-sys-4/README.md.
const LLAMA_CPP_SOURCE_VERSION: &str = "b8533";

#[derive(Debug, Clone, Copy)]
#[invariant(true)]
struct NativeF2LlmModel {
    model_key: &'static str,
    model_revision: &'static str,
    input_format_version: &'static str,
    native_hf_repo: &'static str,
    native_hf_revision: &'static str,
    native_hf_file: &'static str,
    native_size_bytes: u64,
    native_sha256: &'static str,
    web_model: &'static str,
    dimensions: usize,
}

const NATIVE_F2LLM_MODELS: &[NativeF2LlmModel] = &[
    NativeF2LlmModel {
        model_key: "f2llm-v2-80m-q4-k-m-320",
        model_revision: "f4a16a11c9f5c8c7e22694653de6ce75430f4538",
        input_format_version: "f2llm-v2-80m-q4-k-m-v0",
        native_hf_repo: "mradermacher/F2LLM-v2-80M-GGUF",
        native_hf_revision: "f39be191bbbd6d6f13894d53d63c8291d7b31182",
        native_hf_file: "F2LLM-v2-80M.Q4_K_M.gguf",
        native_size_bytes: 79_111_968,
        native_sha256: "46e6279206856868adf680ce25f23f6d4846610d0f54f6c527647ab48478a813",
        web_model: "codefuse-ai/F2LLM-v2-80M",
        dimensions: 320,
    },
    NativeF2LlmModel {
        model_key: "f2llm-v2-160m-q4-k-m-640",
        model_revision: "60229594f9498ae44c553f1f8cebf32559bc8577",
        input_format_version: "f2llm-v2-160m-q4-k-m-v0",
        native_hf_repo: "mradermacher/F2LLM-v2-160M-GGUF",
        native_hf_revision: "a1f45469b2b9b3a2d0df7150fad56f65a37b8937",
        native_hf_file: "F2LLM-v2-160M.Q4_K_M.gguf",
        native_size_bytes: 151_808_704,
        native_sha256: "19db6aebaacc6d4f496cfa6226c31fca84e8f72935ee6444a3e25dc1dcc90645",
        web_model: "codefuse-ai/F2LLM-v2-160M",
        dimensions: 640,
    },
    NativeF2LlmModel {
        model_key: DEFAULT_MODEL_KEY,
        model_revision: DEFAULT_MODEL_REVISION,
        input_format_version: DEFAULT_INPUT_FORMAT_VERSION,
        native_hf_repo: "mradermacher/F2LLM-v2-330M-GGUF",
        native_hf_revision: "03158c3a78ea1c7a7eea2d6829c49e3f1d63f85f",
        native_hf_file: "F2LLM-v2-330M.Q4_K_M.gguf",
        native_size_bytes: 286_198_400,
        native_sha256: "7f3c03769de1436ad1f9014cb2872d2f7b5d8aa5f2322796c5070867c84dc254",
        web_model: "codefuse-ai/F2LLM-v2-330M",
        dimensions: DEFAULT_MODEL_DIMENSIONS,
    },
    NativeF2LlmModel {
        model_key: "f2llm-v2-0.6b-q4-k-m-1024",
        model_revision: "2b4159091278275a3b00d2c39095754d59d7d7de",
        input_format_version: "f2llm-v2-0.6b-q4-k-m-v0",
        native_hf_repo: "mradermacher/F2LLM-v2-0.6B-GGUF",
        native_hf_revision: "641cb8859b59035469cb7d93fbd96f61cd5be4a7",
        native_hf_file: "F2LLM-v2-0.6B.Q4_K_M.gguf",
        native_size_bytes: 396_706_560,
        native_sha256: "6f106cf54671f2aadf32c5f0da600c5a7ac430404b6ccda097cb7c7a45021f4b",
        web_model: "codefuse-ai/F2LLM-v2-0.6B",
        dimensions: 1024,
    },
];

static DICTIONARY_CORPUS_CACHE: jbotci_process_table::ProcessTable<
    Mutex<HashMap<LoadedCorpusCacheKey, Arc<LoadedCorpus<DictionaryEmbeddingItem>>>>,
> = jbotci_process_table::ProcessTable::new(|| Mutex::new(HashMap::new()));
static CLL_CORPUS_CACHE: jbotci_process_table::ProcessTable<
    Mutex<HashMap<LoadedCorpusCacheKey, Arc<LoadedCorpus<CllEmbeddingItem>>>>,
> = jbotci_process_table::ProcessTable::new(|| Mutex::new(HashMap::new()));

/// Why a local search index is unavailable.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchIndexFailure {
    Stale,
    Missing,
    Damaged,
}

#[derive(Debug, Error)]
#[invariant(::Environment { .. } => true)]
#[invariant(::Io { .. } => true)]
#[invariant(::Json { .. } => true)]
#[invariant(::Http { .. } => true)]
#[invariant(::InvalidModel { .. } => true)]
#[invariant(::InvalidIndex { .. } => true)]
#[invariant(::MissingIndexFile { .. } => true)]
#[invariant(::SearchIndex { .. } => true)]
#[invariant(::UnsupportedModel { .. } => true)]
#[invariant(::SkipValidationRequiresPrecomputed => true)]
#[invariant(::SymlinkCopySource { .. } => true)]
#[invariant(::MissingCompatiblePack { .. } => true)]
#[invariant(::DimensionMismatch { .. } => true)]
#[invariant(::Backend { .. } => true)]
pub enum EmbeddingError {
    #[error("{message}")]
    Environment { message: String },
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{context}: {source}")]
    Json {
        context: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("{message}")]
    Http { message: String },
    #[error("{message}")]
    InvalidModel { message: String },
    #[error("{source}")]
    SearchIndex {
        kind: SearchIndexFailure,
        #[source]
        source: Box<EmbeddingError>,
    },
    #[error("{message}")]
    InvalidIndex { message: String },
    #[error("{description} `{}` is missing", path.display())]
    MissingIndexFile { path: PathBuf, description: String },
    #[error("unsupported embedding model `{model_key}`")]
    UnsupportedModel { model_key: String },
    #[error("--skip-validation requires precomputed setup without --reuse-index-dir")]
    SkipValidationRequiresPrecomputed,
    #[error("pack copy source contains a symbolic link at `{path}`")]
    SymlinkCopySource { path: PathBuf },
    #[error(
        "no compatible embedding vector pack found for `{model_key}`; run `jbotci setup --embedding`"
    )]
    MissingCompatiblePack { model_key: String },
    #[error("embedding dimension mismatch: expected {expected}, got {actual}")]
    DimensionMismatch { expected: usize, actual: usize },
    #[error("{message}")]
    Backend { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingModelSpec {
    pub model_key: String,
    pub model_revision: String,
    pub input_format_version: String,
    pub native_hf_repo: String,
    pub native_hf_revision: String,
    pub native_hf_file: String,
    pub native_size_bytes: u64,
    pub native_sha256: String,
    pub web_model: String,
    pub web_dtype: String,
    pub dimensions: usize,
}

impl EmbeddingModelSpec {
    #[requires(true)]
    #[ensures(ret.model_key == DEFAULT_MODEL_KEY)]
    pub fn default_f2llm() -> Self {
        native_f2llm_model_spec(
            NATIVE_F2LLM_MODELS
                .iter()
                .find(|model| model.model_key == DEFAULT_MODEL_KEY)
                .expect("native F2LLM model table includes the default model"),
        )
    }
}

#[requires(!model.model_key.is_empty())]
#[ensures(ret.model_key == model.model_key)]
fn native_f2llm_model_spec(model: &NativeF2LlmModel) -> EmbeddingModelSpec {
    EmbeddingModelSpec {
        model_key: model.model_key.to_owned(),
        model_revision: model.model_revision.to_owned(),
        input_format_version: model.input_format_version.to_owned(),
        native_hf_repo: model.native_hf_repo.to_owned(),
        native_hf_revision: model.native_hf_revision.to_owned(),
        native_hf_file: model.native_hf_file.to_owned(),
        native_size_bytes: model.native_size_bytes,
        native_sha256: model.native_sha256.to_owned(),
        web_model: model.web_model.to_owned(),
        web_dtype: DEFAULT_WEB_DTYPE.to_owned(),
        dimensions: model.dimensions,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_some_and(|spec| spec.model_key == model_key) || ret.is_none())]
pub fn model_spec(model_key: &str) -> Option<EmbeddingModelSpec> {
    NATIVE_F2LLM_MODELS
        .iter()
        .find(|model| model.model_key == model_key)
        .map(native_f2llm_model_spec)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingCatalogModel {
    pub model_key: String,
    pub latest_pack_id: String,
    pub manifest_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingCatalog {
    pub schema_version: u32,
    pub models: Vec<EmbeddingCatalogModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingRuntime {
    pub runtime: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct VectorShardManifest {
    pub url: String,
    pub byte_len: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct CorpusManifest {
    pub corpus_id: String,
    pub input_format_version: String,
    pub fingerprint: String,
    pub row_count: usize,
    pub dimensions: usize,
    pub items_url: String,
    pub items_sha256: String,
    pub shards: Vec<VectorShardManifest>,
}

/// This identity names the native processing rules independently of corpus text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[invariant(true)]
pub struct NativeVectorSpaceKey(String);

#[requires(true)]
#[ensures(ret.0 == F2LLM_NATIVE_VECTOR_SPACE_KEY)]
fn native_vector_space_key() -> NativeVectorSpaceKey {
    NativeVectorSpaceKey(F2LLM_NATIVE_VECTOR_SPACE_KEY.to_owned())
}

#[requires(true)]
#[ensures(ret.is_ok() == (key.0 == F2LLM_NATIVE_VECTOR_SPACE_KEY))]
fn validate_native_vector_space(key: &NativeVectorSpaceKey) -> Result<(), EmbeddingError> {
    validate_native_vector_space_with_advice(key, true)
}

#[requires(true)]
#[ensures(ret.is_ok() == (key.0 == F2LLM_NATIVE_VECTOR_SPACE_KEY))]
fn validate_native_vector_space_with_advice(
    key: &NativeVectorSpaceKey,
    include_local_advice: bool,
) -> Result<(), EmbeddingError> {
    if key.0 != F2LLM_NATIVE_VECTOR_SPACE_KEY {
        let message = if include_local_advice {
            format!(
                "native vector space `{}` differs from `{F2LLM_NATIVE_VECTOR_SPACE_KEY}`. Rebuild with --force",
                key.0
            )
        } else {
            format!(
                "native vector space `{}` differs from `{F2LLM_NATIVE_VECTOR_SPACE_KEY}`",
                key.0
            )
        };
        return Err(EmbeddingError::InvalidIndex { message });
    }
    Ok(())
}

/// GGUF bytes also contain the effective tokenizer. These parameters complete
/// the vector function together with the manifest's model and vector format.
/// Backend versions and execution providers remain provenance only.
#[invariant(*window_size > 0)]
#[invariant(!window_scheme.is_empty() && !pooling.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeVectorParameters {
    pub window_size: u32,
    pub window_scheme: String,
    pub pooling: String,
}

#[requires(true)]
#[ensures(ret.window_size == NATIVE_MAX_WINDOW_TOKENS)]
fn native_vector_parameters() -> NativeVectorParameters {
    new!(NativeVectorParameters {
        window_size: NATIVE_MAX_WINDOW_TOKENS,
        window_scheme: "nfc-content-windows-with-eos-single-sequence-v3".to_owned(),
        pooling: "token_weighted_mean_normalized_windows".to_owned(),
    })
}

/// Build environment facts do not determine vector reuse compatibility.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeBuildProvenance {
    pub llama_backend: String,
    pub llama_cpp_version: String,
    pub bindings_version: String,
}

#[invariant(!source.is_empty())]
#[invariant(compatibility == "owner-attested-unrecorded-identity")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyPackAdoption {
    pub source: String,
    pub compatibility: String,
}

#[invariant(true)]
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorpusRowCounts {
    pub corpus_id: String,
    pub reused: usize,
    pub embedded: usize,
    pub resumed: usize,
}

// A new mandatory field requires a new historical format in the cached reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct EmbeddingPackManifest {
    pub vector_space: NativeVectorSpaceKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_provenance: Option<NativeBuildProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_adoption: Option<LegacyPackAdoption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector_parameters: Option<NativeVectorParameters>,
    pub schema_version: u32,
    pub model_key: String,
    pub model_revision: String,
    pub pack_id: String,
    pub input_format_version: String,
    pub built_by: EmbeddingRuntime,
    pub dimensions: usize,
    pub element_type: String,
    pub normalized: bool,
    pub distance: String,
    pub compatible_query_runtimes: Vec<EmbeddingRuntime>,
    pub corpora: Vec<CorpusManifest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct DictionaryEmbeddingItem {
    pub entry_index: usize,
    pub word: String,
    pub definition_id: u64,
    pub input_hash: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct CllEmbeddingItem {
    pub chunk_index: usize,
    pub input_hash: String,
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct EmbeddingBuildRow<T> {
    item: T,
    input: String,
    input_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
struct NativePartialBuildCheckpoint {
    vector_space: NativeVectorSpaceKey,
    schema_version: u32,
    source: String,
    pack_id: String,
    model_key: String,
    model_revision: String,
    native_sha256: String,
    model_sha256: Option<String>,
    input_format_version: String,
    built_by: EmbeddingRuntime,
    vector_parameters: NativeVectorParameters,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_adoption: Option<LegacyPackAdoption>,
    dimensions: usize,
    element_type: String,
    normalized: bool,
    distance: String,
    chunk_rows: usize,
    dictionary_fingerprint: String,
    dictionary_rows: usize,
    cll_fingerprint: String,
    cll_rows: usize,
    corpora: Vec<NativePartialCorpus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
struct NativePartialCorpus {
    corpus_id: String,
    input_format_version: String,
    fingerprint: String,
    row_count: usize,
    dimensions: usize,
    items_url: String,
    items_sha256: String,
    shards: Vec<NativePartialShard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
struct NativePartialShard {
    url: String,
    byte_len: u64,
    sha256: String,
    row_start: usize,
    row_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[invariant(true)]
struct LoadedCorpusCacheKey {
    pack_dir: PathBuf,
    model_key: String,
    pack_id: String,
    corpus_id: String,
    items_sha256: String,
    vector_shards_hash: String,
    row_count: usize,
    dimensions: usize,
}

#[invariant(items.len() == *row_count)]
#[invariant(*dimensions > 0)]
#[invariant(row_count
    .checked_mul(*dimensions)
    .is_some_and(|expected| values.len() == expected))]
#[expensive_invariant(values.chunks_exact(*dimensions).all(|row| validate_vector(row, *dimensions).is_ok()))]
#[derive(Debug, Clone)]
struct LoadedCorpus<T> {
    items: Vec<T>,
    values: Vec<f32>,
    row_count: usize,
    dimensions: usize,
}

#[invariant(score.is_finite())]
#[derive(Debug, Clone, PartialEq)]
pub struct VectorHit {
    pub row_index: usize,
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub struct DictionarySemanticHit {
    pub entry_index: usize,
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub struct QueryEmbedding {
    pub values: Vec<f32>,
}

#[contract_trait]
pub trait EmbeddingBackend {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|dimensions| *dimensions > 0) || ret.is_err())]
    fn dimensions(&self) -> Result<usize, EmbeddingError>;

    #[requires(!input.is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|embedding| !embedding.values.is_empty()) || ret.is_err())]
    fn embed(&mut self, input: &str) -> Result<QueryEmbedding, EmbeddingError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct SetupOptions {
    pub reuse_index_dir: Option<PathBuf>,
    pub protected_index_dirs: Vec<PathBuf>,
    pub adopt_legacy_pack: bool,
    pub model_key: String,
    pub force: bool,
    pub use_precomputed: UsePrecomputed,
    /// Skip the GGUF hash comparison when setup installs or reuses a precomputed pack.
    pub skip_validation: bool,
    pub index_dir: Option<PathBuf>,
    pub model_dir: Option<PathBuf>,
    pub precomputed_base_url: String,
}

impl Default for SetupOptions {
    #[requires(true)]
    #[ensures(ret.model_key == DEFAULT_MODEL_KEY)]
    fn default() -> Self {
        Self {
            reuse_index_dir: None,
            protected_index_dirs: Vec::new(),
            adopt_legacy_pack: false,
            model_key: DEFAULT_MODEL_KEY.to_owned(),
            force: false,
            use_precomputed: UsePrecomputed::Auto,
            skip_validation: false,
            index_dir: None,
            model_dir: None,
            precomputed_base_url: DEFAULT_GGUF_EMBEDDINGS_BASE_URL.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(::Auto => true)]
#[invariant(::Always => true)]
#[invariant(::Never => true)]
pub enum UsePrecomputed {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(::Reused => true)]
#[invariant(::DownloadedPrecomputed => true)]
#[invariant(::BuiltLocal => true)]
pub enum SetupIndexSource {
    Reused,
    DownloadedPrecomputed,
    BuiltLocal,
}

impl SetupIndexSource {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reused => "reused",
            Self::DownloadedPrecomputed => "downloaded-precomputed",
            Self::BuiltLocal => "built-local",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct SetupReport {
    pub row_counts: Vec<CorpusRowCounts>,
    pub index_root: PathBuf,
    pub model_path: Option<PathBuf>,
    pub pack_id: String,
    pub dictionary_rows: usize,
    pub cll_rows: usize,
    pub index_source: SetupIndexSource,
}

#[requires(true)]
#[ensures(ret.len() == 2 && ret[0].reused == dictionary_rows && ret[1].reused == cll_rows)]
fn reused_corpus_counts(dictionary_rows: usize, cll_rows: usize) -> Vec<CorpusRowCounts> {
    vec![
        CorpusRowCounts {
            corpus_id: VLACKU_CORPUS_ID.to_owned(),
            reused: dictionary_rows,
            ..Default::default()
        },
        CorpusRowCounts {
            corpus_id: CUKTA_CORPUS_ID.to_owned(),
            reused: cll_rows,
            ..Default::default()
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(::ResolvingPaths => true)]
#[invariant(::DownloadingModel => true)]
#[invariant(::DownloadingIndex => true)]
#[invariant(::ValidatingModel => true)]
#[invariant(::ValidatingIndex => true)]
#[invariant(::LoadingModel => true)]
#[invariant(::Indexing => true)]
#[invariant(::WritingIndex => true)]
#[invariant(::ReusingIndex => true)]
#[invariant(::Complete => true)]
#[invariant(::Error => true)]
pub enum SetupProgressPhase {
    ResolvingPaths,
    DownloadingModel,
    DownloadingIndex,
    ValidatingModel,
    ValidatingIndex,
    LoadingModel,
    Indexing,
    WritingIndex,
    ReusingIndex,
    Complete,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct SetupProgress {
    pub phase: SetupProgressPhase,
    pub kind: String,
    pub label: String,
    pub detail: String,
    pub loaded: Option<u64>,
    pub total: Option<u64>,
    pub percent: Option<u8>,
}

impl SetupProgress {
    #[requires(!kind.is_empty())]
    #[requires(!label.is_empty())]
    #[requires(!detail.is_empty())]
    #[ensures(ret.kind == kind)]
    pub fn indeterminate(phase: SetupProgressPhase, kind: &str, label: &str, detail: &str) -> Self {
        Self {
            phase,
            kind: kind.to_owned(),
            label: label.to_owned(),
            detail: detail.to_owned(),
            loaded: None,
            total: None,
            percent: None,
        }
    }

    #[requires(!kind.is_empty())]
    #[requires(!label.is_empty())]
    #[requires(!detail.is_empty())]
    #[requires(loaded <= total)]
    #[ensures(ret.loaded == Some(loaded))]
    #[ensures(ret.total == Some(total))]
    pub fn determinate(
        phase: SetupProgressPhase,
        kind: &str,
        label: &str,
        detail: &str,
        loaded: u64,
        total: u64,
    ) -> Self {
        Self {
            phase,
            kind: kind.to_owned(),
            label: label.to_owned(),
            detail: detail.to_owned(),
            loaded: Some(loaded),
            total: Some(total),
            percent: progress_percent(loaded, total),
        }
    }
}

#[requires(loaded <= total)]
#[ensures(ret.is_none_or(|percent| percent <= 100))]
pub fn progress_percent(loaded: u64, total: u64) -> Option<u8> {
    if total == 0 {
        return None;
    }
    Some(((loaded.saturating_mul(100)) / total).min(100) as u8)
}

pub type SetupProgressCallback<'a> = dyn FnMut(SetupProgress) + 'a;

#[derive(Debug, Clone, Default)]
#[invariant(true)]
struct ReusableVectorRows {
    rows_by_input_hash: HashMap<String, Vec<f32>>,
}

impl ReusableVectorRows {
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|row| row.len() == dimensions))]
    fn row(&self, input_hash: &str, dimensions: usize) -> Option<&[f32]> {
        self.rows_by_input_hash
            .get(input_hash)
            .filter(|row| row.len() == dimensions)
            .map(Vec::as_slice)
    }
}

#[derive(Debug, Clone, Default)]
#[invariant(true)]
struct ReusablePackRows {
    dictionary: ReusableVectorRows,
    cll: ReusableVectorRows,
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| !path.as_os_str().is_empty()) || ret.is_err())]
pub fn default_model_root() -> Result<PathBuf, EmbeddingError> {
    if let Some(value) = non_empty_env_path(EMBEDDING_MODEL_DIR_ENV) {
        return Ok(value);
    }
    let project = project_dirs()?;
    Ok(project.cache_dir().join("embeddings").join("models"))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| !path.as_os_str().is_empty()) || ret.is_err())]
pub fn default_index_root() -> Result<PathBuf, EmbeddingError> {
    if let Some(value) = non_empty_env_path(EMBEDDING_INDEX_DIR_ENV) {
        return Ok(value);
    }
    let project = project_dirs()?;
    Ok(project.data_dir().join("embeddings").join("indexes"))
}

#[requires(true)]
#[ensures(true)]
fn project_dirs() -> Result<ProjectDirs, EmbeddingError> {
    ProjectDirs::from("org", "int19h", "jbotci").ok_or_else(|| EmbeddingError::Environment {
        message: format!(
            "Unable to resolve app directories: set {EMBEDDING_MODEL_DIR_ENV} or {EMBEDDING_INDEX_DIR_ENV}."
        ),
    })
}

#[requires(true)]
#[ensures(true)]
fn non_empty_env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|value| !value.as_os_str().is_empty())
}

#[requires(!spec.model_key.is_empty())]
#[ensures(!ret.as_os_str().is_empty())]
pub fn model_file_path(root: &Path, spec: &EmbeddingModelSpec) -> PathBuf {
    root.join(&spec.model_key).join(&spec.native_hf_file)
}

/// Remove the installed model and its partial download.
#[requires(!spec.model_key.is_empty() && !spec.native_hf_file.is_empty())]
#[ensures(true)]
pub fn remove_cached_embedding_model(
    root: &Path,
    spec: &EmbeddingModelSpec,
) -> Result<(), EmbeddingError> {
    let model = model_file_path(root, spec);
    let partial = sibling_path_with_suffix(&model, FileSuffix::Download)?;
    let mut protected = PackFileInventory::default();
    protected.protect_other_models(root, spec)?;
    protected.refuse_overlap(&model)?;
    protected.refuse_overlap(&partial)?;
    remove_file_if_exists(&model)?;
    remove_file_if_exists(&partial)
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
fn remove_file_if_exists(path: &Path) -> Result<(), EmbeddingError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(EmbeddingError::Io {
            context: format!("failed to remove `{}`", path.display()),
            source,
        }),
    }
}

#[requires(!model_key.is_empty())]
#[ensures(!ret.as_os_str().is_empty())]
pub fn pack_root(index_root: &Path, model_key: &str, pack_id: &str) -> PathBuf {
    index_root
        .join(INDEX_BASE_VERSION)
        .join("models")
        .join(model_key)
        .join("packs")
        .join(pack_id)
}

#[requires(!model_key.is_empty())]
#[ensures(!ret.as_os_str().is_empty())]
pub fn model_packs_root(index_root: &Path, model_key: &str) -> PathBuf {
    index_root
        .join(INDEX_BASE_VERSION)
        .join("models")
        .join(model_key)
        .join("packs")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.ends_with("catalog.json")) || ret.is_err())]
pub fn catalog_path(index_root: &Path) -> Result<PathBuf, EmbeddingError> {
    Ok(index_root.join(INDEX_BASE_VERSION).join("catalog.json"))
}

#[requires(!spec.native_hf_repo.is_empty())]
#[requires(!spec.native_hf_revision.is_empty())]
#[requires(!spec.native_hf_file.is_empty())]
#[ensures(ret.contains(&spec.native_hf_repo))]
pub fn model_download_url(spec: &EmbeddingModelSpec) -> String {
    let endpoint = huggingface_endpoint();
    format!(
        "{}/{}/resolve/{}/{}",
        endpoint.trim_end_matches('/'),
        spec.native_hf_repo,
        spec.native_hf_revision,
        spec.native_hf_file
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn huggingface_endpoint() -> String {
    #[cfg(test)]
    if let Some(endpoint) = TEST_MODEL_ENDPOINT.with(|slot| slot.borrow().clone()) {
        return endpoint;
    }
    env::var(HF_ENDPOINT_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HF_ENDPOINT.to_owned())
}

#[cfg(test)]
#[requires(endpoint.as_ref().is_none_or(|value| !value.trim().is_empty()))]
#[ensures(TEST_MODEL_ENDPOINT.with(|slot| slot.borrow().as_deref() == endpoint.as_deref()))]
fn set_test_model_endpoint(endpoint: Option<String>) {
    // The postcondition reads `endpoint` after this call.
    let stored = endpoint.clone();
    TEST_MODEL_ENDPOINT.with(|slot| *slot.borrow_mut() = stored);
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|value| value.len() == 64) || ret.is_err())]
pub fn sha256_hex_file(path: &Path) -> Result<String, EmbeddingError> {
    let mut progress = |_| {};
    sha256_hex_file_with_progress(
        path,
        SetupProgressPhase::ValidatingModel,
        "validate",
        "Validating file",
        "Checking file SHA-256.",
        None,
        &mut progress,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(!path.as_os_str().is_empty())]
#[requires(!kind.is_empty())]
#[requires(!label.is_empty())]
#[requires(!detail.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|value| value.len() == 64) || ret.is_err())]
fn sha256_hex_file_with_progress(
    path: &Path,
    phase: SetupProgressPhase,
    kind: &str,
    label: &str,
    detail: &str,
    total: Option<u64>,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<String, EmbeddingError> {
    let mut file = File::open(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to open `{}`", path.display()),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut loaded = 0u64;
    if let Some(total) = total {
        progress(SetupProgress::determinate(
            phase, kind, label, detail, 0, total,
        ));
    }
    loop {
        let read = file.read(&mut buf).map_err(|source| EmbeddingError::Io {
            context: format!("failed to read `{}`", path.display()),
            source,
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        if let Some(total) = total {
            loaded = loaded.saturating_add(read as u64);
            progress(SetupProgress::determinate(
                phase,
                kind,
                label,
                detail,
                loaded.min(total),
                total,
            ));
        }
    }
    Ok(base16ct::lower::encode_string(&hasher.finalize()))
}

/// Return the norm only for a finite, nonzero vector of the expected dimension.
#[requires(dimensions > 0)]
#[ensures(ret.as_ref().is_ok_and(|norm| norm.is_finite() && *norm > 0.0) || ret.is_err())]
pub fn validate_vector(values: &[f32], dimensions: usize) -> Result<f64, EmbeddingError> {
    if values.len() != dimensions {
        return Err(EmbeddingError::DimensionMismatch {
            expected: dimensions,
            actual: values.len(),
        });
    }
    let mut squared_norm = 0.0_f64;
    for &value in values {
        if !value.is_finite() {
            return Err(EmbeddingError::Backend {
                message: "embedding contains a non-finite component".to_owned(),
            });
        }
        squared_norm += f64::from(value) * f64::from(value);
    }
    let norm = squared_norm.sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return Err(EmbeddingError::Backend {
            message: "embedding norm must be finite and positive".to_owned(),
        });
    }
    Ok(norm)
}

#[requires(dimensions > 0)]
#[ensures(ret.is_err() || values.len() == dimensions)]
pub fn normalize_vector(values: &mut [f32], dimensions: usize) -> Result<(), EmbeddingError> {
    let norm = validate_vector(values, dimensions)?;
    for value in values.iter_mut() {
        *value = (f64::from(*value) / norm) as f32;
    }
    Ok(())
}

/// Native tokenization follows the pinned tokenizer's NFC rule.
#[cfg(any(test, feature = "native-llama"))]
#[requires(true)]
#[ensures(true)]
fn tokenize_native_input<T>(
    input: &str,
    tokenize: impl FnOnce(&str) -> Result<T, EmbeddingError>,
) -> Result<T, EmbeddingError> {
    use unicode_normalization::{UnicodeNormalization, is_nfc};
    if is_nfc(input) {
        tokenize(input)
    } else {
        tokenize(&input.nfc().collect::<String>())
    }
}

#[requires(left.len() == right.len())]
#[ensures(true)]
pub fn dot_product(left: &[f32], right: &[f32]) -> f32 {
    left.iter()
        .zip(right.iter())
        .map(|(left, right)| left * right)
        .sum()
}

#[requires(dimensions > 0)]
#[requires(values.len() % dimensions == 0)]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= row_count) || ret.is_err())]
pub fn top_vector_hits(
    values: &[f32],
    dimensions: usize,
    query: &[f32],
    row_count: usize,
    limit: usize,
) -> Result<Vec<VectorHit>, EmbeddingError> {
    for row in values.chunks_exact(dimensions) {
        validate_vector(row, dimensions)?;
    }
    top_vector_hits_by_row(values, dimensions, query, row_count, limit, |_| true)
}

#[requires(dimensions > 0)]
#[requires(values.len() % dimensions == 0)]
#[expensive_requires(values.chunks_exact(dimensions).all(|row| validate_vector(row, dimensions).is_ok()))]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= row_count) || ret.is_err())]
fn top_vector_hits_by_row<F>(
    values: &[f32],
    dimensions: usize,
    query: &[f32],
    row_count: usize,
    limit: usize,
    mut row_allowed: F,
) -> Result<Vec<VectorHit>, EmbeddingError>
where
    F: FnMut(usize) -> bool,
{
    validate_vector(query, dimensions)?;
    let effective_row_count = row_count.min(values.len() / dimensions);
    let mut hits = Vec::with_capacity(limit.min(effective_row_count));
    for (row_index, vector) in values
        .chunks_exact(dimensions)
        .take(effective_row_count)
        .enumerate()
    {
        if !row_allowed(row_index) || limit == 0 {
            continue;
        }
        let score = dot_product(vector, query);
        if !score.is_finite() {
            return Err(EmbeddingError::Backend {
                message: "embedding similarity is not finite".to_owned(),
            });
        }
        let candidate = new!(VectorHit { row_index, score });
        if hits.len() < limit {
            hits.push(candidate);
            continue;
        }
        if let Some(worst_index) = worst_vector_hit_index(&hits)
            && compare_vector_hits_best_first(&candidate, &hits[worst_index]) == Ordering::Less
        {
            hits[worst_index] = candidate;
        }
    }
    hits.sort_by(compare_vector_hits_best_first);
    Ok(hits)
}

#[requires(true)]
#[ensures(true)]
fn compare_vector_hits_best_first(left: &VectorHit, right: &VectorHit) -> Ordering {
    right
        .score
        .partial_cmp(&left.score)
        .expect("VectorHit requires finite scores")
        .then_with(|| left.row_index.cmp(&right.row_index))
}

#[requires(true)]
#[ensures(ret.is_none_or(|index| index < hits.len()))]
fn worst_vector_hit_index(hits: &[VectorHit]) -> Option<usize> {
    hits.iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| compare_vector_hits_best_first(left, right))
        .map(|(index, _)| index)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|_| path.is_file()) || ret.is_err())]
pub fn write_json_file<T: Serialize>(path: &Path, value: &T) -> Result<(), EmbeddingError> {
    ensure_parent_dir(path)?;
    let file = File::create(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create `{}`", path.display()),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value).map_err(|source| EmbeddingError::Json {
        context: format!("failed to serialize `{}`", path.display()),
        source,
    })?;
    writer
        .write_all(b"\n")
        .map_err(|source| EmbeddingError::Io {
            context: format!("failed to write `{}`", path.display()),
            source,
        })?;
    writer.flush().map_err(|source| EmbeddingError::Io {
        context: format!("failed to flush `{}`", path.display()),
        source,
    })?;
    write_brotli_sibling(path)?;
    Ok(())
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
fn write_json_file_atomically<T: Serialize>(path: &Path, value: &T) -> Result<(), EmbeddingError> {
    ensure_parent_dir(path)?;
    let temp_path = sibling_path_with_suffix(path, FileSuffix::Temporary)?;
    let file = create_temporary_file(&temp_path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value).map_err(|source| EmbeddingError::Json {
        context: format!("failed to serialize `{}`", temp_path.display()),
        source,
    })?;
    writer
        .write_all(b"\n")
        .map_err(|source| EmbeddingError::Io {
            context: format!("failed to write `{}`", temp_path.display()),
            source,
        })?;
    writer.flush().map_err(|source| EmbeddingError::Io {
        context: format!("failed to flush `{}`", temp_path.display()),
        source,
    })?;
    sync_file(writer.get_ref(), &temp_path)?;
    drop(writer);
    rename_file_durably(&temp_path, path)?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn sync_file(file: &File, path: &Path) -> Result<(), EmbeddingError> {
    file.sync_all().map_err(|source| EmbeddingError::Io {
        context: format!("failed to sync `{}`", path.display()),
        source,
    })
}

// The model download syncs this handle before the caller closes it.
// Windows rejects `sync_all` on a handle opened only for reading.
#[contract_trait]
trait StagedWriter: Write {
    #[requires(!path.as_os_str().is_empty())]
    #[ensures(true)]
    fn sync_staged(&self, path: &Path) -> Result<(), EmbeddingError>;
}

#[contract_trait]
impl StagedWriter for BufWriter<File> {
    #[requires(!path.as_os_str().is_empty())]
    #[ensures(true)]
    fn sync_staged(&self, path: &Path) -> Result<(), EmbeddingError> {
        sync_file(self.get_ref(), path)
    }
}

#[requires(!destination.as_os_str().is_empty())]
#[requires(source != destination)]
#[requires(source.parent() == destination.parent())]
#[ensures(ret.is_err() || (destination.is_file() && !source.exists()))]
fn rename_file_durably(source: &Path, destination: &Path) -> Result<(), EmbeddingError> {
    #[cfg(not(windows))]
    {
        rename_replacing(source, destination)?;
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = File::open(parent).map_err(|source| EmbeddingError::Io {
            context: format!("failed to open directory `{}`", parent.display()),
            source,
        })?;
        sync_file(&directory, parent)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        // The canonical parent retains Windows extended-length path syntax.
        // Keep both file names intact so the rename does not follow a leaf link.
        let source_name = source.file_name().ok_or_else(|| EmbeddingError::Io {
            context: format!("source `{}` has no file name", source.display()),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "source has no file name",
            ),
        })?;
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let file_name = destination.file_name().ok_or_else(|| EmbeddingError::Io {
            context: format!("destination `{}` has no file name", destination.display()),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "destination has no file name",
            ),
        })?;
        let parent = fs::canonicalize(parent).map_err(|error| EmbeddingError::Io {
            context: format!("failed to resolve `{}`", parent.display()),
            source: error,
        })?;
        let source = parent.join(source_name);
        let destination = parent.join(file_name);
        let source_wide = source
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let destination_wide = destination
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        // Windows provides a write-through rename instead of directory fsync.
        // Both terminated path buffers remain live for the whole system call.
        let succeeded = unsafe {
            MoveFileExW(
                source_wide.as_ptr(),
                destination_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if succeeded == 0 {
            return Err(EmbeddingError::Io {
                context: format!(
                    "failed to move `{}` to `{}` durably",
                    source.display(),
                    destination.display()
                ),
                source: std::io::Error::last_os_error(),
            });
        }
        Ok(())
    }
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
pub fn read_json_file<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, EmbeddingError> {
    let file = File::open(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to open `{}`", path.display()),
        source,
    })?;
    serde_json::from_reader(BufReader::new(file)).map_err(|source| EmbeddingError::Json {
        context: format!("failed to parse `{}`", path.display()),
        source,
    })
}

#[requires(path.is_file())]
#[ensures(true)]
pub fn write_brotli_sibling(path: &Path) -> Result<(), EmbeddingError> {
    let br_path = sibling_path_with_suffix(path, FileSuffix::Brotli)?;
    let temp_path = sibling_path_with_suffix(&br_path, FileSuffix::Temporary)?;
    let mut input = BufReader::new(File::open(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to open `{}`", path.display()),
        source,
    })?);
    let mut output = BufWriter::new(create_temporary_file(&temp_path)?);
    let parameters = brotli::enc::BrotliEncoderParams {
        quality: 5,
        lgwin: 22,
        ..Default::default()
    };
    // Finish compression through a fallible call before the file sync.
    brotli::BrotliCompress(&mut input, &mut output, &parameters).map_err(|source| {
        EmbeddingError::Io {
            context: format!("failed to compress `{}`", path.display()),
            source,
        }
    })?;
    output.flush().map_err(|source| EmbeddingError::Io {
        context: format!("failed to flush `{}`", temp_path.display()),
        source,
    })?;
    sync_file(output.get_ref(), &temp_path)?;
    drop(output);
    rename_file_durably(&temp_path, &br_path)
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
fn create_temporary_file(path: &Path) -> Result<File, EmbeddingError> {
    remove_file_if_exists(path)?;
    File::create_new(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create `{}`", path.display()),
        source,
    })
}

/// Compare a compressed sibling with its original before selecting it for export.
#[requires(path.is_file())]
#[ensures(true)]
pub fn validate_brotli_sibling(path: &Path) -> Result<(), EmbeddingError> {
    let br_path = sibling_path_with_suffix(path, FileSuffix::Brotli)?;
    if !br_path.is_file() {
        return Ok(());
    }
    let compare = || -> std::io::Result<bool> {
        let mut original = BufReader::new(File::open(path)?);
        let mut decoded = brotli::Decompressor::new(BufReader::new(File::open(&br_path)?), 4096);
        let mut expected = [0_u8; 8192];
        let mut actual = [0_u8; 8192];
        loop {
            let count = original.read(&mut expected)?;
            if count == 0 {
                return Ok(decoded.read(&mut actual[..1])? == 0);
            }
            decoded.read_exact(&mut actual[..count])?;
            if actual[..count] != expected[..count] {
                return Ok(false);
            }
        }
    };
    match compare() {
        Ok(true) => Ok(()),
        Ok(false) => Err(EmbeddingError::InvalidIndex {
            message: format!(
                "compressed sibling `{}` differs from `{}`",
                br_path.display(),
                path.display()
            ),
        }),
        Err(source) => Err(EmbeddingError::Io {
            context: format!(
                "failed to compare compressed sibling `{}` with `{}`",
                br_path.display(),
                path.display()
            ),
            source,
        }),
    }
}

#[requires(dimensions > 0)]
#[requires(values.len() % dimensions == 0)]
#[ensures(ret.as_ref().is_ok_and(|shards| !shards.is_empty() || values.is_empty()) || ret.is_err())]
pub fn write_vector_shards(
    corpus_dir: &Path,
    url_prefix: &str,
    values: &[f32],
    dimensions: usize,
    shard_target_bytes: NonZeroUsize,
) -> Result<Vec<VectorShardManifest>, EmbeddingError> {
    for row in values.chunks_exact(dimensions) {
        validate_vector(row, dimensions)?;
    }
    fs::create_dir_all(corpus_dir).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create `{}`", corpus_dir.display()),
        source,
    })?;
    let row_bytes = dimensions * std::mem::size_of::<f32>();
    let rows_per_shard = (shard_target_bytes.get() / row_bytes).max(1);
    let mut output = Vec::new();
    for (shard_index, shard_rows) in values.chunks(rows_per_shard * dimensions).enumerate() {
        let file_name = format!("vectors-{shard_index:04}.f32");
        let path = corpus_dir.join(&file_name);
        let mut file =
            BufWriter::new(File::create(&path).map_err(|source| EmbeddingError::Io {
                context: format!("failed to create `{}`", path.display()),
                source,
            })?);
        for value in shard_rows {
            file.write_all(&value.to_le_bytes())
                .map_err(|source| EmbeddingError::Io {
                    context: format!("failed to write `{}`", path.display()),
                    source,
                })?;
        }
        file.flush().map_err(|source| EmbeddingError::Io {
            context: format!("failed to flush `{}`", path.display()),
            source,
        })?;
        let byte_len = fs::metadata(&path)
            .map_err(|source| EmbeddingError::Io {
                context: format!("failed to inspect `{}`", path.display()),
                source,
            })?
            .len();
        let sha256 = sha256_hex_file(&path)?;
        write_brotli_sibling(&path)?;
        output.push(VectorShardManifest {
            url: format!("{}/{}", url_prefix.trim_end_matches('/'), file_name),
            byte_len,
            sha256,
        });
    }
    Ok(output)
}

#[requires(dimensions > 0)]
#[requires(values.len() % dimensions == 0)]
#[requires(!file_name.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|shard| shard.byte_len > 0 || values.is_empty()) || ret.is_err())]
fn write_vector_chunk_file(
    corpus_dir: &Path,
    url_prefix: &str,
    file_name: &str,
    values: &[f32],
    dimensions: usize,
) -> Result<VectorShardManifest, EmbeddingError> {
    for row in values.chunks_exact(dimensions) {
        validate_vector(row, dimensions)?;
    }
    fs::create_dir_all(corpus_dir).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create `{}`", corpus_dir.display()),
        source,
    })?;
    let path = corpus_dir.join(file_name);
    let temp_path = corpus_dir.join(format!("{file_name}.tmp"));
    let mut file =
        BufWriter::new(
            File::create(&temp_path).map_err(|source| EmbeddingError::Io {
                context: format!("failed to create `{}`", temp_path.display()),
                source,
            })?,
        );
    for value in values {
        file.write_all(&value.to_le_bytes())
            .map_err(|source| EmbeddingError::Io {
                context: format!("failed to write `{}`", temp_path.display()),
                source,
            })?;
    }
    file.flush().map_err(|source| EmbeddingError::Io {
        context: format!("failed to flush `{}`", temp_path.display()),
        source,
    })?;
    sync_file(file.get_ref(), &temp_path)?;
    drop(file);
    rename_file_durably(&temp_path, &path)?;
    let byte_len = fs::metadata(&path)
        .map_err(|source| EmbeddingError::Io {
            context: format!("failed to inspect `{}`", path.display()),
            source,
        })?
        .len();
    let expected_byte_len = values.len() * std::mem::size_of::<f32>();
    if byte_len != expected_byte_len as u64 {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "vector shard `{}` is {} bytes, expected {}",
                path.display(),
                byte_len,
                expected_byte_len
            ),
        });
    }
    let sha256 = sha256_hex_file(&path)?;
    write_brotli_sibling(&path)?;
    Ok(VectorShardManifest {
        url: format!("{}/{}", url_prefix.trim_end_matches('/'), file_name),
        byte_len,
        sha256,
    })
}

#[requires(dimensions > 0)]
#[ensures(true)]
pub fn read_vector_shards(
    pack_dir: &Path,
    corpus: &CorpusManifest,
    dimensions: usize,
) -> Result<Vec<f32>, EmbeddingError> {
    if corpus.dimensions != dimensions {
        return Err(EmbeddingError::DimensionMismatch {
            expected: dimensions,
            actual: corpus.dimensions,
        });
    }
    let mut bytes = Vec::new();
    for shard in &corpus.shards {
        let path = pack_dir.join(shard.url.trim_start_matches('/'));
        let shard_bytes = fs::read(&path).map_err(|source| EmbeddingError::Io {
            context: format!("failed to read `{}`", path.display()),
            source,
        })?;
        if shard_bytes.len() as u64 != shard.byte_len {
            return Err(EmbeddingError::InvalidIndex {
                message: format!("vector shard `{}` size mismatch", path.display()),
            });
        }
        if sha256_hex_bytes(&shard_bytes) != shard.sha256 {
            return Err(EmbeddingError::InvalidIndex {
                message: format!("vector shard `{}` SHA-256 mismatch", path.display()),
            });
        }
        bytes.extend_from_slice(&shard_bytes);
    }
    if bytes.len() % std::mem::size_of::<f32>() != 0 {
        return Err(EmbeddingError::InvalidIndex {
            message: "vector bytes are not aligned to f32".to_owned(),
        });
    }
    let values = bytes
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .collect::<Vec<_>>();
    let expected_len =
        corpus
            .row_count
            .checked_mul(dimensions)
            .ok_or_else(|| EmbeddingError::InvalidIndex {
                message: format!("vector matrix for `{}` is too large", corpus.corpus_id),
            })?;
    if values.len() != expected_len {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "vector matrix for `{}` has {} f32 values, expected {}",
                corpus.corpus_id,
                values.len(),
                expected_len
            ),
        });
    }
    for row in values.chunks_exact(dimensions) {
        validate_vector(row, dimensions)?;
    }
    Ok(values)
}

#[requires(dimensions > 0)]
#[ensures(ret.as_ref().is_ok_and(|values| values.len() == shard.row_count * dimensions) || ret.is_err())]
fn read_native_partial_vector_shard(
    pack_dir: &Path,
    shard: &NativePartialShard,
    dimensions: usize,
) -> Result<Vec<f32>, EmbeddingError> {
    let path = pack_dir.join(shard.url.trim_start_matches('/'));
    let shard_bytes = fs::read(&path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to read `{}`", path.display()),
        source,
    })?;
    if shard_bytes.len() as u64 != shard.byte_len {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("vector shard `{}` size mismatch", path.display()),
        });
    }
    if sha256_hex_bytes(&shard_bytes) != shard.sha256 {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("vector shard `{}` SHA-256 mismatch", path.display()),
        });
    }
    if shard_bytes.len() % std::mem::size_of::<f32>() != 0 {
        return Err(EmbeddingError::InvalidIndex {
            message: "partial vector bytes are not aligned to f32".to_owned(),
        });
    }
    let values = shard_bytes
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .collect::<Vec<_>>();
    if values.len() != shard.row_count * dimensions {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "partial vector shard `{}` has {} f32 values, expected {}",
                path.display(),
                values.len(),
                shard.row_count * dimensions
            ),
        });
    }
    for row in values.chunks_exact(dimensions) {
        validate_vector(row, dimensions)?;
    }
    Ok(values)
}

#[requires(!path.as_os_str().is_empty())]
#[requires(!description.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|_| path.is_file()) || ret.is_err())]
fn require_index_file(path: &Path, description: &str) -> Result<(), EmbeddingError> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(EmbeddingError::MissingIndexFile {
                path: path.to_owned(),
                description: description.to_owned(),
            })
        }
        _ => Err(EmbeddingError::InvalidIndex {
            message: format!("{description} `{}` is missing", path.display()),
        }),
    }
}

#[requires(true)]
#[ensures(true)]
fn search_index_failure_kind(error: &EmbeddingError) -> SearchIndexFailure {
    match error {
        EmbeddingError::MissingIndexFile { .. } | EmbeddingError::MissingCompatiblePack { .. } => {
            SearchIndexFailure::Missing
        }
        EmbeddingError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            SearchIndexFailure::Missing
        }
        _ => SearchIndexFailure::Damaged,
    }
}

#[requires(true)]
#[ensures(true)]
fn ensure_parent_dir(path: &Path) -> Result<(), EmbeddingError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| EmbeddingError::Io {
            context: format!("failed to create `{}`", parent.display()),
            source,
        })?;
    }
    Ok(())
}

#[requires(!source.as_os_str().is_empty())]
#[requires(!destination.as_os_str().is_empty())]
#[requires(source != destination)]
#[ensures(ret.is_err() || (destination.exists() && !source.exists()))]
fn rename_replacing(source: &Path, destination: &Path) -> Result<(), EmbeddingError> {
    match fs::rename(source, destination) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            fs::remove_file(destination).map_err(|error| EmbeddingError::Io {
                context: format!("failed to remove `{}`", destination.display()),
                source: error,
            })?;
            fs::rename(source, destination).map_err(|error| EmbeddingError::Io {
                context: format!(
                    "failed to move `{}` to `{}`",
                    source.display(),
                    destination.display()
                ),
                source: error,
            })
        }
        Err(error) => Err(EmbeddingError::Io {
            context: format!(
                "failed to move `{}` to `{}`",
                source.display(),
                destination.display()
            ),
            source: error,
        }),
    }
}

#[invariant(::Temporary => true)]
#[invariant(::Brotli => true)]
#[invariant(::Download => true)]
#[invariant(::Lock => true)]
enum FileSuffix {
    Temporary,
    Brotli,
    Download,
    Lock,
}

#[requires(!path.as_os_str().is_empty())]
#[expensive_ensures(ret.as_ref().is_ok_and(|sibling| sibling.parent() == path.parent() && sibling.as_path() != path) || ret.is_err())]
fn sibling_path_with_suffix(path: &Path, suffix: FileSuffix) -> Result<PathBuf, EmbeddingError> {
    let file_name = path.file_name().ok_or_else(|| EmbeddingError::Io {
        context: format!("failed to create sibling path for `{}`", path.display()),
        source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no file name"),
    })?;
    let mut sibling_name = file_name.to_os_string();
    sibling_name.push(match suffix {
        FileSuffix::Temporary => ".tmp",
        FileSuffix::Brotli => ".br",
        FileSuffix::Download => ".downloadInProgress",
        FileSuffix::Lock => ".downloadLock",
    });
    Ok(path.with_file_name(sibling_name))
}

#[requires(!input_format_version.is_empty())]
#[ensures(!ret.is_empty())]
pub fn deterministic_pack_id(
    input_format_version: &str,
    model_revision: &str,
    model_sha256: &str,
    dictionary_fingerprint: &str,
    cll_fingerprint: &str,
) -> String {
    let parameters = native_vector_parameters();
    let identity = sha256_hex_bytes(
        format!(
            "{F2LLM_NATIVE_VECTOR_SPACE_KEY}:{model_sha256}:{}:{}:{}",
            parameters.window_size, parameters.window_scheme, parameters.pooling
        )
        .as_bytes(),
    );
    format!(
        "{}-{}-{}-{}-{}",
        input_format_version,
        identity,
        short_fingerprint(model_revision),
        short_fingerprint(dictionary_fingerprint),
        short_fingerprint(cll_fingerprint)
    )
}

#[requires(!value.is_empty())]
#[ensures(ret.len() <= 12)]
fn short_fingerprint(value: &str) -> String {
    value.chars().take(12).collect()
}

#[requires(true)]
#[ensures(ret.runtime == "llama-cpp-4")]
fn native_embedding_runtime() -> EmbeddingRuntime {
    EmbeddingRuntime {
        runtime: "llama-cpp-4".to_owned(),
        version: LLAMA_CPP_4_RUNTIME_VERSION.to_owned(),
    }
}

#[requires(true)]
#[ensures(!ret.as_os_str().is_empty())]
fn native_work_pack_root(work_root: &Path) -> PathBuf {
    work_root.join("pack")
}

#[requires(true)]
#[ensures(!ret.as_os_str().is_empty())]
fn native_partial_checkpoint_path(work_root: &Path) -> PathBuf {
    work_root.join(NATIVE_PARTIAL_BUILD_FILE)
}

#[requires(true)]
#[ensures(true)]
fn remove_dir_all_if_exists(path: &Path) -> Result<(), EmbeddingError> {
    if !path.exists() {
        return Ok(());
    }
    fs::remove_dir_all(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to remove `{}`", path.display()),
        source,
    })
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn native_vector_chunk_file_name(chunk_index: usize) -> String {
    format!("vectors-{chunk_index:04}.f32")
}

#[requires(!corpus_id.is_empty())]
#[ensures(!ret.is_empty())]
fn native_vector_chunk_url(corpus_id: &str, chunk_index: usize) -> String {
    format!(
        "corpora/{corpus_id}/{}",
        native_vector_chunk_file_name(chunk_index)
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(dimensions > 0)]
#[ensures(ret.schema_version == NATIVE_PARTIAL_BUILD_SCHEMA_VERSION)]
fn initial_native_partial_checkpoint(
    spec: &EmbeddingModelSpec,
    model_sha256: Option<&str>,
    pack_id: &str,
    dimensions: usize,
    dictionary_fingerprint: &str,
    dictionary_rows: usize,
    cll_fingerprint: &str,
    cll_rows: usize,
) -> NativePartialBuildCheckpoint {
    NativePartialBuildCheckpoint {
        vector_space: native_vector_space_key(),
        schema_version: NATIVE_PARTIAL_BUILD_SCHEMA_VERSION,
        source: NATIVE_PARTIAL_BUILD_SOURCE.to_owned(),
        pack_id: pack_id.to_owned(),
        model_key: spec.model_key.clone(),
        model_revision: spec.model_revision.clone(),
        native_sha256: spec.native_sha256.clone(),
        model_sha256: model_sha256.map(str::to_owned),
        input_format_version: spec.input_format_version.clone(),
        built_by: native_embedding_runtime(),
        vector_parameters: native_vector_parameters(),
        legacy_adoption: None,
        dimensions,
        element_type: "f32le".to_owned(),
        normalized: true,
        distance: "dot".to_owned(),
        chunk_rows: NATIVE_VECTOR_CHUNK_ROWS,
        dictionary_fingerprint: dictionary_fingerprint.to_owned(),
        dictionary_rows,
        cll_fingerprint: cll_fingerprint.to_owned(),
        cll_rows,
        corpora: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
#[requires(dimensions > 0)]
#[ensures(true)]
fn load_compatible_native_partial_checkpoint(
    work_root: &Path,
    pack_root: &Path,
    spec: &EmbeddingModelSpec,
    model_sha256: Option<&str>,
    pack_id: &str,
    dimensions: usize,
    dictionary_fingerprint: &str,
    dictionary_rows: usize,
    cll_fingerprint: &str,
    cll_rows: usize,
) -> Option<NativePartialBuildCheckpoint> {
    let path = native_partial_checkpoint_path(work_root);
    if !path.is_file() {
        return None;
    }
    let mut checkpoint: NativePartialBuildCheckpoint = read_json_file(&path).ok()?;
    if !native_partial_header_matches(
        &checkpoint,
        spec,
        model_sha256,
        pack_id,
        dimensions,
        dictionary_fingerprint,
        dictionary_rows,
        cll_fingerprint,
        cll_rows,
    ) {
        return None;
    }
    let mut seen_corpora = HashMap::new();
    for corpus in &checkpoint.corpora {
        if seen_corpora.insert(corpus.corpus_id.clone(), ()).is_some()
            || !native_partial_corpus_is_compatible(pack_root, &checkpoint, corpus, dimensions)
        {
            return None;
        }
    }
    // A durable checkpoint can survive a missing or damaged shard. Keep every
    // other finished chunk and recompute only the missing rows.
    for corpus in &mut checkpoint.corpora {
        let mut shards = std::mem::take(&mut corpus.shards);
        shards.retain(|shard| {
            native_partial_shard_is_compatible(pack_root, corpus, shard, dimensions)
        });
        corpus.shards = shards;
    }
    Some(checkpoint)
}

#[allow(clippy::too_many_arguments)]
#[requires(dimensions > 0)]
#[ensures(true)]
fn native_partial_header_matches(
    checkpoint: &NativePartialBuildCheckpoint,
    spec: &EmbeddingModelSpec,
    model_sha256: Option<&str>,
    pack_id: &str,
    dimensions: usize,
    dictionary_fingerprint: &str,
    dictionary_rows: usize,
    cll_fingerprint: &str,
    cll_rows: usize,
) -> bool {
    validate_native_vector_space(&checkpoint.vector_space).is_ok()
        && checkpoint.schema_version == NATIVE_PARTIAL_BUILD_SCHEMA_VERSION
        && checkpoint.source == NATIVE_PARTIAL_BUILD_SOURCE
        && checkpoint.pack_id == pack_id
        && checkpoint.model_key == spec.model_key
        && checkpoint.model_revision == spec.model_revision
        && checkpoint.native_sha256 == spec.native_sha256
        && model_sha256.is_some()
        && checkpoint.model_sha256.as_deref() == model_sha256
        && checkpoint.input_format_version == spec.input_format_version
        && checkpoint.vector_parameters == native_vector_parameters()
        && checkpoint.dimensions == dimensions
        && checkpoint.element_type == "f32le"
        && checkpoint.normalized
        && checkpoint.distance == "dot"
        && checkpoint.chunk_rows == NATIVE_VECTOR_CHUNK_ROWS
        && checkpoint.dictionary_fingerprint == dictionary_fingerprint
        && checkpoint.dictionary_rows == dictionary_rows
        && checkpoint.cll_fingerprint == cll_fingerprint
        && checkpoint.cll_rows == cll_rows
}

#[requires(dimensions > 0)]
#[ensures(true)]
fn native_partial_corpus_is_compatible(
    pack_root: &Path,
    checkpoint: &NativePartialBuildCheckpoint,
    corpus: &NativePartialCorpus,
    dimensions: usize,
) -> bool {
    let (expected_fingerprint, expected_rows) = match corpus.corpus_id.as_str() {
        VLACKU_CORPUS_ID => (
            checkpoint.dictionary_fingerprint.as_str(),
            checkpoint.dictionary_rows,
        ),
        CUKTA_CORPUS_ID => (checkpoint.cll_fingerprint.as_str(), checkpoint.cll_rows),
        _ => return false,
    };
    if corpus.input_format_version != checkpoint.input_format_version
        || corpus.fingerprint != expected_fingerprint
        || corpus.dimensions != dimensions
        || corpus.items_url != format!("corpora/{}/items.json", corpus.corpus_id)
        || corpus.row_count != expected_rows
    {
        return false;
    }
    let items_path = pack_root.join(&corpus.items_url);
    if !items_path.is_file() {
        return false;
    }
    if sha256_hex_file(&items_path)
        .ok()
        .is_none_or(|sha256| sha256 != corpus.items_sha256)
    {
        return false;
    }
    let mut seen_starts = HashMap::new();
    for shard in &corpus.shards {
        if seen_starts.insert(shard.row_start, ()).is_some() {
            return false;
        }
    }
    true
}

#[requires(dimensions > 0)]
#[ensures(true)]
fn native_partial_shard_is_compatible(
    pack_root: &Path,
    corpus: &NativePartialCorpus,
    shard: &NativePartialShard,
    dimensions: usize,
) -> bool {
    if shard.row_count == 0
        || shard.row_start >= corpus.row_count
        || shard.row_start % NATIVE_VECTOR_CHUNK_ROWS != 0
    {
        return false;
    }
    let chunk_index = shard.row_start / NATIVE_VECTOR_CHUNK_ROWS;
    let expected_row_count =
        NATIVE_VECTOR_CHUNK_ROWS.min(corpus.row_count.saturating_sub(shard.row_start));
    let expected_byte_len = expected_row_count * dimensions * std::mem::size_of::<f32>();
    shard.row_count == expected_row_count
        && shard.byte_len == expected_byte_len as u64
        && shard.url == native_vector_chunk_url(&corpus.corpus_id, chunk_index)
        && read_native_partial_vector_shard(pack_root, shard, dimensions).is_ok()
}

#[requires(!checkpoint_path.as_os_str().is_empty())]
#[ensures(true)]
fn write_native_partial_checkpoint(
    checkpoint_path: &Path,
    checkpoint: &NativePartialBuildCheckpoint,
) -> Result<(), EmbeddingError> {
    write_json_file_atomically(checkpoint_path, checkpoint)
}

#[requires(!corpus_id.is_empty())]
#[ensures(true)]
fn native_partial_shards_by_row_start(
    checkpoint: &NativePartialBuildCheckpoint,
    corpus_id: &str,
) -> HashMap<usize, NativePartialShard> {
    checkpoint
        .corpora
        .iter()
        .find(|corpus| corpus.corpus_id == corpus_id)
        .map(|corpus| {
            corpus
                .shards
                .iter()
                .map(|shard| (shard.row_start, shard.clone()))
                .collect()
        })
        .unwrap_or_default()
}

#[requires(!corpus_id.is_empty())]
#[ensures(ret.corpus_id == corpus_id)]
fn native_partial_corpus_from_shards(
    corpus_id: &str,
    input_format_version: &str,
    fingerprint: &str,
    row_count: usize,
    dimensions: usize,
    items_url: &str,
    items_sha256: &str,
    shards_by_start: &HashMap<usize, NativePartialShard>,
) -> NativePartialCorpus {
    let mut shards = shards_by_start.values().cloned().collect::<Vec<_>>();
    shards.sort_by_key(|shard| shard.row_start);
    NativePartialCorpus {
        corpus_id: corpus_id.to_owned(),
        input_format_version: input_format_version.to_owned(),
        fingerprint: fingerprint.to_owned(),
        row_count,
        dimensions,
        items_url: items_url.to_owned(),
        items_sha256: items_sha256.to_owned(),
        shards,
    }
}

#[requires(!corpus.corpus_id.is_empty())]
#[ensures(true)]
fn upsert_native_partial_corpus(
    checkpoint: &mut NativePartialBuildCheckpoint,
    corpus: NativePartialCorpus,
) {
    if let Some(existing) = checkpoint
        .corpora
        .iter_mut()
        .find(|existing| existing.corpus_id == corpus.corpus_id)
    {
        *existing = corpus;
    } else {
        checkpoint.corpora.push(corpus);
    }
    checkpoint
        .corpora
        .sort_by(|left, right| left.corpus_id.cmp(&right.corpus_id));
}

#[requires(true)]
#[ensures(ret.url == shard.url)]
fn vector_shard_from_native_partial(shard: &NativePartialShard) -> VectorShardManifest {
    VectorShardManifest {
        url: shard.url.clone(),
        byte_len: shard.byte_len,
        sha256: shard.sha256.clone(),
    }
}

#[requires(true)]
#[ensures(ret.url == shard.url)]
fn native_partial_shard_from_vector_shard(
    shard: &VectorShardManifest,
    row_start: usize,
    row_count: usize,
) -> NativePartialShard {
    NativePartialShard {
        url: shard.url.clone(),
        byte_len: shard.byte_len,
        sha256: shard.sha256.clone(),
        row_start,
        row_count,
    }
}

#[requires(matches!(&error, EmbeddingError::InvalidModel { .. }))]
#[ensures(matches!(&ret, EmbeddingError::InvalidModel { message } if message.ends_with(INVALID_MODEL_REMEDY)))]
fn with_invalid_model_remedy(error: EmbeddingError) -> EmbeddingError {
    match error {
        EmbeddingError::InvalidModel { message } => EmbeddingError::InvalidModel {
            message: format!("{message} {INVALID_MODEL_REMEDY}"),
        },
        other => other,
    }
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
pub fn ensure_model_file(
    spec: &EmbeddingModelSpec,
    path: &Path,
    force: bool,
) -> Result<(), EmbeddingError> {
    let mut progress = |_| {};
    ensure_model_file_with_progress(spec, path, force, false, &mut progress)
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
pub fn ensure_model_file_with_progress(
    spec: &EmbeddingModelSpec,
    path: &Path,
    force: bool,
    skip_hash_validation: bool,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<(), EmbeddingError> {
    if path.is_file() && !force {
        return match validate_model_file_with_progress(spec, path, skip_hash_validation, progress) {
            Ok(()) => Ok(()),
            Err(error @ EmbeddingError::InvalidModel { .. }) => {
                Err(with_invalid_model_remedy(error))
            }
            Err(error) => Err(error),
        };
    }
    download_validated_model(spec, path, skip_hash_validation, progress)
}

// The loaded backend owns the successful file-identity verdict. Queries use
// that backend without reopening or hashing the model file.
#[cfg(any(test, feature = "native-llama"))]
#[requires(path.is_file())]
#[ensures(true)]
fn load_validated_search_backend<B>(
    spec: &EmbeddingModelSpec,
    path: &Path,
    load: impl FnOnce(&EmbeddingModelSpec, &Path) -> Result<B, EmbeddingError>,
) -> Result<B, EmbeddingError> {
    validate_model_file(spec, path)?;
    load(spec, path)
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
pub fn validate_model_file(spec: &EmbeddingModelSpec, path: &Path) -> Result<(), EmbeddingError> {
    let mut progress = |_| {};
    validate_model_file_with_progress(spec, path, false, &mut progress)
}

// The caller cannot keep this path. A missing file is an ordinary I/O error.
#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
pub fn validate_model_file_with_progress(
    spec: &EmbeddingModelSpec,
    path: &Path,
    skip_hash_validation: bool,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<(), EmbeddingError> {
    let metadata = fs::metadata(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to inspect `{}`", path.display()),
        source,
    })?;
    if metadata.len() != spec.native_size_bytes {
        return Err(EmbeddingError::InvalidModel {
            message: format!(
                "model `{}` is {} bytes, expected {}",
                path.display(),
                metadata.len(),
                spec.native_size_bytes
            ),
        });
    }
    if skip_hash_validation {
        progress(SetupProgress::determinate(
            SetupProgressPhase::ValidatingModel,
            "validate",
            "Validating model",
            "Checked embedding model file size; SHA-256 validation was skipped.",
            metadata.len(),
            metadata.len(),
        ));
        return Ok(());
    }
    let sha256 = sha256_hex_file_with_progress(
        path,
        SetupProgressPhase::ValidatingModel,
        "validate",
        "Validating model",
        "Checking embedding model SHA-256.",
        Some(metadata.len()),
        progress,
    )?;
    if sha256 != spec.native_sha256 {
        return Err(EmbeddingError::InvalidModel {
            message: format!(
                "model `{}` SHA-256 mismatch: got {sha256}, expected {}",
                path.display(),
                spec.native_sha256
            ),
        });
    }
    Ok(())
}

#[requires(!spec.native_hf_repo.is_empty())]
// Another program can delete the file after a successful download.
#[ensures(true)]
pub fn download_model_file(spec: &EmbeddingModelSpec, path: &Path) -> Result<(), EmbeddingError> {
    let mut progress = |_| {};
    download_model_file_with_progress(spec, path, &mut progress)
}

#[allow(clippy::too_many_arguments)]
#[requires(!source.is_empty())]
#[requires(!partial_path.as_os_str().is_empty())]
#[requires(!destination.as_os_str().is_empty())]
#[requires(partial_path != destination)]
#[requires(!label.is_empty())]
#[requires(!detail.is_empty())]
#[requires(buffer.len() == DOWNLOAD_CHUNK_BYTES)]
#[ensures(ret.as_ref().is_ok_and(|_| destination.is_file() && !partial_path.exists()) || ret.is_err())]
fn stream_reader_to_file_with_progress<R: Read>(
    reader: &mut R,
    source: &str,
    partial_path: &Path,
    destination: &Path,
    total: Option<u64>,
    phase: SetupProgressPhase,
    label: &str,
    detail: &str,
    buffer: &mut [u8],
    progress: &mut SetupProgressCallback<'_>,
) -> Result<u64, EmbeddingError> {
    let loaded = copy_reader_to_file_with_progress(
        reader,
        source,
        partial_path,
        total,
        phase,
        label,
        detail,
        buffer,
        progress,
        false,
    )?;
    rename_replacing(partial_path, destination)?;
    Ok(loaded)
}

#[allow(clippy::too_many_arguments)]
#[requires(!source.is_empty())]
#[requires(!partial_path.as_os_str().is_empty())]
#[requires(!label.is_empty())]
#[requires(!detail.is_empty())]
#[requires(buffer.len() == DOWNLOAD_CHUNK_BYTES)]
// The open writer accepted the bytes. Another program can unlink the path first.
#[ensures(true)]
fn copy_reader_to_file_with_progress<R: Read>(
    reader: &mut R,
    source: &str,
    partial_path: &Path,
    total: Option<u64>,
    phase: SetupProgressPhase,
    label: &str,
    detail: &str,
    buffer: &mut [u8],
    progress: &mut SetupProgressCallback<'_>,
    sync_output: bool,
) -> Result<u64, EmbeddingError> {
    let mut writer =
        BufWriter::new(
            File::create(partial_path).map_err(|source| EmbeddingError::Io {
                context: format!("failed to create `{}`", partial_path.display()),
                source,
            })?,
        );
    write_reader_to_staged(
        reader,
        &mut writer,
        source,
        partial_path,
        total,
        phase,
        label,
        detail,
        buffer,
        progress,
        sync_output,
    )
}

// Index copies leave `sync_output` false. The model copy sets it.
// The sync uses the open writable handle, before this function returns it.
#[allow(clippy::too_many_arguments)]
#[requires(!source.is_empty())]
#[requires(!partial_path.as_os_str().is_empty())]
#[requires(!label.is_empty())]
#[requires(!detail.is_empty())]
#[requires(buffer.len() == DOWNLOAD_CHUNK_BYTES)]
#[ensures(true)]
fn write_reader_to_staged<R: Read, W: StagedWriter>(
    reader: &mut R,
    writer: &mut W,
    source: &str,
    partial_path: &Path,
    total: Option<u64>,
    phase: SetupProgressPhase,
    label: &str,
    detail: &str,
    buffer: &mut [u8],
    progress: &mut SetupProgressCallback<'_>,
    sync_output: bool,
) -> Result<u64, EmbeddingError> {
    let mut loaded = 0u64;
    if let Some(total) = total {
        progress(SetupProgress::determinate(
            phase, "download", label, detail, 0, total,
        ));
    }
    loop {
        let read = match jbotci_interrupt::read_retrying_interrupt(reader, buffer) {
            Ok(count) => count,
            Err(error) => {
                return Err(EmbeddingError::Io {
                    context: format!("failed to read `{source}`"),
                    source: error,
                });
            }
        };
        if read == 0 {
            break;
        }
        writer
            .write_all(&buffer[..read])
            .map_err(|source| EmbeddingError::Io {
                context: format!("failed to write `{}`", partial_path.display()),
                source,
            })?;
        loaded = loaded.saturating_add(read as u64);
        if let Some(total) = total {
            progress(SetupProgress::determinate(
                phase,
                "download",
                label,
                detail,
                loaded.min(total),
                total,
            ));
        }
    }
    writer.flush().map_err(|source| EmbeddingError::Io {
        context: format!("failed to flush `{}`", partial_path.display()),
        source,
    })?;
    if sync_output {
        writer.sync_staged(partial_path)?;
    }
    Ok(loaded)
}

// The lock file stays in place. Closing this handle releases the lock.
// Removing the file would give the next download a different inode.
#[requires(!model_path.as_os_str().is_empty())]
#[ensures(
    ret.is_ok()
        || matches!(ret.as_ref(), Err(EmbeddingError::Environment { message }) if message == DOWNLOAD_BUSY_MESSAGE)
        || matches!(ret.as_ref(), Err(EmbeddingError::Io { .. }))
)]
fn acquire_model_download_lock(model_path: &Path) -> Result<File, EmbeddingError> {
    let lock_path = sibling_path_with_suffix(model_path, FileSuffix::Lock)?;
    ensure_parent_dir(&lock_path)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|source| EmbeddingError::Io {
            context: format!("failed to open `{}`", lock_path.display()),
            source,
        })?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(EmbeddingError::Environment {
            message: DOWNLOAD_BUSY_MESSAGE.to_owned(),
        }),
        Err(std::fs::TryLockError::Error(source)) => Err(EmbeddingError::Io {
            context: format!("failed to lock `{}`", lock_path.display()),
            source,
        }),
    }
}

// One rename. Deleting the destination first removes a good model when the next rename fails.
#[requires(!staging.as_os_str().is_empty())]
#[requires(!destination.as_os_str().is_empty())]
#[requires(staging != destination)]
// Another program can replace either name after the rename returns.
#[ensures(true)]
fn publish_staged_model(staging: &Path, destination: &Path) -> Result<(), EmbeddingError> {
    fs::rename(staging, destination).map_err(|error| EmbeddingError::Io {
        context: format!(
            "failed to move `{}` to `{}`",
            staging.display(),
            destination.display()
        ),
        source: error,
    })
}

#[requires(!spec.native_hf_repo.is_empty())]
// Another program can delete the file after a successful download.
#[ensures(true)]
pub fn download_model_file_with_progress(
    spec: &EmbeddingModelSpec,
    path: &Path,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<(), EmbeddingError> {
    download_validated_model(spec, path, false, progress)
}

#[requires(!spec.native_hf_repo.is_empty())]
#[ensures(true)]
fn download_validated_model(
    spec: &EmbeddingModelSpec,
    path: &Path,
    skip_hash_validation: bool,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<(), EmbeddingError> {
    ensure_parent_dir(path)?;
    let _download_lock = acquire_model_download_lock(path)?;
    let url = model_download_url(spec);
    progress(SetupProgress::indeterminate(
        SetupProgressPhase::DownloadingModel,
        "download",
        "Downloading model",
        "Downloading embedding model.",
    ));
    let partial_path = sibling_path_with_suffix(path, FileSuffix::Download)?;
    let mut request = ureq::get(&url);
    if let Ok(token) = env::var(HF_TOKEN_ENV)
        && !token.trim().is_empty()
    {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let response = request.call().map_err(|source| EmbeddingError::Http {
        message: format!("failed to download `{url}`: {source}"),
    })?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let mut reader = response.into_body().into_reader();
    let mut writer =
        BufWriter::new(
            File::create(&partial_path).map_err(|source| EmbeddingError::Io {
                context: format!("failed to create `{}`", partial_path.display()),
                source,
            })?,
        );
    publish_model_from_reader(
        spec,
        &mut reader,
        &mut writer,
        &url,
        &partial_path,
        path,
        total,
        skip_hash_validation,
        progress,
    )
}

// The model path chooses the sync. Callers pass the open writer and do not.
#[allow(clippy::too_many_arguments)]
#[requires(!spec.native_hf_repo.is_empty())]
#[requires(!source.is_empty())]
#[requires(!partial_path.as_os_str().is_empty())]
#[requires(!destination.as_os_str().is_empty())]
#[requires(partial_path != destination)]
#[ensures(true)]
fn publish_model_from_reader<R: Read, W: StagedWriter>(
    spec: &EmbeddingModelSpec,
    reader: &mut R,
    writer: &mut W,
    source: &str,
    partial_path: &Path,
    destination: &Path,
    total: Option<u64>,
    skip_hash_validation: bool,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<(), EmbeddingError> {
    let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
    write_reader_to_staged(
        reader,
        writer,
        source,
        partial_path,
        total,
        SetupProgressPhase::DownloadingModel,
        "Downloading model",
        "Downloading embedding model.",
        &mut buffer,
        progress,
        true,
    )?;
    validate_model_file_with_progress(spec, partial_path, skip_hash_validation, progress)?;
    publish_staged_model(partial_path, destination)
}

#[requires(true)]
#[ensures(true)]
pub fn build_embedding_pack<B: EmbeddingBackend>(
    backend: &mut B,
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
) -> Result<SetupReport, EmbeddingError> {
    let mut progress = |_| {};
    build_embedding_pack_with_progress(
        backend,
        dictionary,
        cll_chunks,
        index_root,
        spec,
        force,
        &mut progress,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn build_embedding_pack_with_progress<B: EmbeddingBackend>(
    backend: &mut B,
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<SetupReport, EmbeddingError> {
    let source = match load_reusable_native_source(index_root, spec) {
        Err(_) if force => None,
        result => result?,
    };
    build_embedding_pack_with_reuse(
        backend, dictionary, cll_chunks, index_root, spec, force, source, progress,
    )
}

/// Build with a source that already passed all reuse checks.
/// Model bytes and vector format define identity. Backend versions and hardware
/// remain provenance. The identity records model bytes and processing rules.
#[requires(spec.dimensions > 0)]
#[expensive_requires(reusable_source.as_ref().is_none_or(|source| source.manifest.model_key == spec.model_key && source.manifest.model_revision == spec.model_revision && source.manifest.dimensions == spec.dimensions))]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
pub fn build_embedding_pack_with_reuse<B: EmbeddingBackend>(
    backend: &mut B,
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
    reusable_source: Option<NativeReuseSource>,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<SetupReport, EmbeddingError> {
    build_native_pack(
        backend,
        dictionary,
        cll_chunks,
        index_root,
        spec,
        force,
        reusable_source,
        false,
        PackFileInventory::default(),
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(spec.dimensions > 0)]
#[expensive_requires(reusable_source.as_ref().is_none_or(|source| source.manifest.model_key == spec.model_key && source.manifest.model_revision == spec.model_revision && source.manifest.dimensions == spec.dimensions))]
#[ensures(true)]
fn build_native_pack<B: EmbeddingBackend>(
    backend: &mut B,
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
    reusable_source: Option<NativeReuseSource>,
    rebuild: bool,
    mut inputs: PackFileInventory,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<SetupReport, EmbeddingError> {
    if let Some(source) = &reusable_source {
        let manifest = &source.manifest;
        let dictionary = manifest_corpus(manifest, VLACKU_CORPUS_ID)?;
        let cll = manifest_corpus(manifest, CUKTA_CORPUS_ID)?;
        let purpose = native_reuse_validation(manifest, true)?;
        validate_native_pack_manifest(
            manifest,
            spec,
            &manifest.pack_id,
            &dictionary.fingerprint,
            dictionary.row_count,
            &cll.fingerprint,
            cll.row_count,
            purpose,
        )?;
    }
    let dimensions = backend.dimensions()?;
    if dimensions != spec.dimensions {
        return Err(EmbeddingError::DimensionMismatch {
            expected: spec.dimensions,
            actual: dimensions,
        });
    }
    let identity = native_corpus_identity(dictionary, cll_chunks);
    let dictionary_fingerprint = &identity.dictionary_fingerprint;
    let cll_fingerprint = &identity.cll_fingerprint;
    let pack_id = native_pack_id(spec, &identity);
    let dictionary_rows = identity.dictionary_rows;
    let cll_rows = identity.cll_rows;
    let total_rows = (dictionary_rows + cll_rows) as u64;
    if let Some(source) = &reusable_source {
        source.protect_if_separate(index_root, &mut inputs)?;
    }
    let workspace = if rebuild {
        PackWork::Rebuild
    } else {
        PackWork::Build
    };
    let reader = InstallPackReader::Current {
        identity: Some(&identity),
        row_source: reusable_source.as_ref(),
    };
    let destination = plan_install_with_reader(
        index_root, spec, &pack_id, force, workspace, &inputs, reader,
    )?
    .into_data();
    retire_pack_slot(destination.stale.as_deref())?;
    if !rebuild && let Some(root) = destination.reusable {
        progress(SetupProgress::determinate(
            SetupProgressPhase::ReusingIndex,
            "index",
            "Reusing embedding index",
            "Using an existing compatible embedding vector pack.",
            total_rows,
            total_rows,
        ));
        switch_pack_catalog(index_root, destination.catalog, spec, &pack_id, &root)?;
        progress(SetupProgress::determinate(
            SetupProgressPhase::Complete,
            "complete",
            "Embedding setup complete",
            "Native embeddings are ready for semantic search.",
            total_rows,
            total_rows,
        ));
        return Ok(SetupReport {
            row_counts: reused_corpus_counts(dictionary_rows, cll_rows),
            index_root: index_root.to_owned(),
            model_path: None,
            pack_id,
            dictionary_rows,
            cll_rows,
            index_source: SetupIndexSource::Reused,
        });
    }
    let work_root = destination.work;
    let work_pack_root = native_work_pack_root(&work_root);
    let checkpoint_path = native_partial_checkpoint_path(&work_root);
    let mut checkpoint = load_compatible_native_partial_checkpoint(
        &work_root,
        &work_pack_root,
        spec,
        Some(&spec.native_sha256),
        &pack_id,
        dimensions,
        dictionary_fingerprint,
        dictionary_rows,
        cll_fingerprint,
        cll_rows,
    );
    if checkpoint.is_none() {
        remove_dir_all_if_exists(&work_root)?;
        checkpoint = Some(initial_native_partial_checkpoint(
            spec,
            Some(&spec.native_sha256),
            &pack_id,
            dimensions,
            dictionary_fingerprint,
            dictionary_rows,
            cll_fingerprint,
            cll_rows,
        ));
    }
    fs::create_dir_all(&work_pack_root).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create `{}`", work_pack_root.display()),
        source,
    })?;
    let mut checkpoint = checkpoint.expect("checkpoint was initialized");
    let source_adoption = reusable_source.as_ref().and_then(|source| {
        if let Some(adoption) = &source.manifest.legacy_adoption {
            // Reused vectors retain their original owner attestation.
            Some(adoption.clone())
        } else if source.manifest.model_sha256.is_none()
            || source.manifest.vector_parameters.is_none()
        {
            Some(new!(LegacyPackAdoption {
                source: source.pack_dir.display().to_string(),
                compatibility: "owner-attested-unrecorded-identity".to_owned(),
            }))
        } else {
            None
        }
    });
    if checkpoint.legacy_adoption.is_none() {
        checkpoint.legacy_adoption = source_adoption;
    }
    let legacy_adoption = checkpoint.legacy_adoption.clone();
    write_native_partial_checkpoint(&checkpoint_path, &checkpoint)?;
    let reusable_rows = reusable_source.as_ref().map(|source| &source.rows);
    let mut dictionary_counts = CorpusRowCounts {
        corpus_id: VLACKU_CORPUS_ID.to_owned(),
        ..Default::default()
    };
    let mut cll_counts = CorpusRowCounts {
        corpus_id: CUKTA_CORPUS_ID.to_owned(),
        ..Default::default()
    };
    let mut completed_rows = 0u64;
    emit_indexing_progress("Indexing dictionary", completed_rows, total_rows, progress);

    let dictionary_corpus = write_dictionary_corpus(
        backend,
        dictionary,
        &work_pack_root,
        &checkpoint_path,
        &mut checkpoint,
        &pack_id,
        dimensions,
        dictionary_fingerprint,
        reusable_rows.map(|rows| &rows.dictionary),
        &mut dictionary_counts,
        &mut completed_rows,
        total_rows,
        progress,
    )?;
    emit_indexing_progress("Indexing CLL", completed_rows, total_rows, progress);
    let cll_corpus = write_cll_corpus(
        backend,
        cll_chunks,
        &work_pack_root,
        &checkpoint_path,
        &mut checkpoint,
        &pack_id,
        dimensions,
        cll_fingerprint,
        reusable_rows.map(|rows| &rows.cll),
        &mut cll_counts,
        &mut completed_rows,
        total_rows,
        progress,
    )?;
    progress(SetupProgress::indeterminate(
        SetupProgressPhase::WritingIndex,
        "write",
        "Writing embedding index",
        "Writing embedding vector pack metadata.",
    ));
    let row_counts = vec![dictionary_counts, cll_counts];
    let manifest = EmbeddingPackManifest {
        vector_space: native_vector_space_key(),
        model_sha256: Some(spec.native_sha256.clone()),
        build_provenance: Some(NativeBuildProvenance {
            llama_backend: if cfg!(feature = "metal") {
                "metal"
            } else if cfg!(feature = "native-cpu") {
                "native-cpu"
            } else {
                "cpu"
            }
            .to_owned(),
            llama_cpp_version: LLAMA_CPP_SOURCE_VERSION.to_owned(),
            bindings_version: LLAMA_CPP_4_RUNTIME_VERSION.to_owned(),
        }),
        legacy_adoption,
        vector_parameters: Some(native_vector_parameters()),
        schema_version: INDEX_SCHEMA_VERSION,
        model_key: spec.model_key.clone(),
        model_revision: spec.model_revision.clone(),
        pack_id: pack_id.clone(),
        input_format_version: spec.input_format_version.clone(),
        built_by: native_embedding_runtime(),
        dimensions,
        element_type: "f32le".to_owned(),
        normalized: true,
        distance: "dot".to_owned(),
        compatible_query_runtimes: vec![native_embedding_runtime()],
        corpora: vec![dictionary_corpus, cll_corpus],
    };
    write_json_file(&work_pack_root.join("manifest.json"), &manifest)?;
    reader.require_staged_pack(index_root, &work_pack_root, spec, &pack_id)?;
    publish_native_pack(
        &work_pack_root,
        index_root,
        spec,
        &pack_id,
        force,
        workspace,
        &inputs,
        reader,
    )?;
    let _ = fs::remove_dir_all(&work_root);
    progress(SetupProgress::determinate(
        SetupProgressPhase::Complete,
        "complete",
        "Embedding setup complete",
        "Native embeddings are ready for semantic search.",
        total_rows,
        total_rows,
    ));
    Ok(SetupReport {
        row_counts,
        index_root: index_root.to_owned(),
        model_path: None,
        pack_id,
        dictionary_rows,
        cll_rows,
        index_source: SetupIndexSource::BuiltLocal,
    })
}

#[requires(!label.is_empty())]
#[requires(completed_rows <= total_rows)]
#[ensures(true)]
fn emit_indexing_progress(
    label: &str,
    completed_rows: u64,
    total_rows: u64,
    progress: &mut SetupProgressCallback<'_>,
) {
    if total_rows == 0 {
        progress(SetupProgress::indeterminate(
            SetupProgressPhase::Indexing,
            "index",
            label,
            "Preparing embedding index.",
        ));
        return;
    }
    progress(SetupProgress::determinate(
        SetupProgressPhase::Indexing,
        "index",
        label,
        &format!("{label}: {completed_rows}/{total_rows} rows."),
        completed_rows,
        total_rows,
    ));
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|corpus| corpus.corpus_id == VLACKU_CORPUS_ID) || ret.is_err())]
fn write_dictionary_corpus<B: EmbeddingBackend>(
    backend: &mut B,
    dictionary: &Dictionary<'_>,
    pack_dir: &Path,
    checkpoint_path: &Path,
    checkpoint: &mut NativePartialBuildCheckpoint,
    pack_id: &str,
    dimensions: usize,
    fingerprint: &str,
    reusable_rows: Option<&ReusableVectorRows>,
    counts: &mut CorpusRowCounts,
    completed_rows: &mut u64,
    total_rows: u64,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<CorpusManifest, EmbeddingError> {
    let rows = dictionary
        .entries()
        .iter()
        .enumerate()
        .map(|(entry_index, entry)| {
            let input = dictionary_embedding_input(entry);
            let input_hash = sha256_hex_bytes(input.as_bytes());
            let item = DictionaryEmbeddingItem {
                entry_index,
                word: entry.word.to_owned(),
                definition_id: entry.definition_id.0,
                input_hash: input_hash.clone(),
                kind: dictionary_embedding_kind(entry),
            };
            EmbeddingBuildRow {
                item,
                input,
                input_hash,
            }
        })
        .collect::<Vec<_>>();
    write_chunked_corpus(
        backend,
        &rows,
        pack_dir,
        checkpoint_path,
        checkpoint,
        VLACKU_CORPUS_ID,
        "Indexing dictionary",
        dimensions,
        pack_id,
        fingerprint,
        reusable_rows,
        counts,
        completed_rows,
        total_rows,
        progress,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|corpus| corpus.corpus_id == CUKTA_CORPUS_ID) || ret.is_err())]
fn write_cll_corpus<B: EmbeddingBackend>(
    backend: &mut B,
    chunks: &[CllSearchChunk],
    pack_dir: &Path,
    checkpoint_path: &Path,
    checkpoint: &mut NativePartialBuildCheckpoint,
    pack_id: &str,
    dimensions: usize,
    fingerprint: &str,
    reusable_rows: Option<&ReusableVectorRows>,
    counts: &mut CorpusRowCounts,
    completed_rows: &mut u64,
    total_rows: u64,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<CorpusManifest, EmbeddingError> {
    let rows = chunks
        .iter()
        .enumerate()
        .map(|(chunk_index, chunk)| {
            let input = cll_embedding_input(chunk);
            let input_hash = sha256_hex_bytes(input.as_bytes());
            let item = CllEmbeddingItem {
                chunk_index,
                input_hash: input_hash.clone(),
            };
            EmbeddingBuildRow {
                item,
                input,
                input_hash,
            }
        })
        .collect::<Vec<_>>();
    write_chunked_corpus(
        backend,
        &rows,
        pack_dir,
        checkpoint_path,
        checkpoint,
        CUKTA_CORPUS_ID,
        "Indexing CLL",
        dimensions,
        pack_id,
        fingerprint,
        reusable_rows,
        counts,
        completed_rows,
        total_rows,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(dimensions > 0)]
#[ensures(ret.as_ref().is_ok_and(|corpus| corpus.row_count == rows.len()) || ret.is_err())]
fn write_chunked_corpus<B, T>(
    backend: &mut B,
    rows: &[EmbeddingBuildRow<T>],
    pack_dir: &Path,
    checkpoint_path: &Path,
    checkpoint: &mut NativePartialBuildCheckpoint,
    corpus_id: &str,
    progress_label: &str,
    dimensions: usize,
    _pack_id: &str,
    fingerprint: &str,
    reusable_rows: Option<&ReusableVectorRows>,
    counts: &mut CorpusRowCounts,
    completed_rows: &mut u64,
    total_rows: u64,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<CorpusManifest, EmbeddingError>
where
    B: EmbeddingBackend,
    T: Clone + Serialize,
{
    let corpus_dir = pack_dir.join("corpora").join(corpus_id);
    let url_prefix = format!("corpora/{corpus_id}");
    let items_path = corpus_dir.join("items.json");
    let items = rows.iter().map(|row| row.item.clone()).collect::<Vec<_>>();
    write_json_file_atomically(&items_path, &items)?;
    let items_sha256 = sha256_hex_file(&items_path)?;
    let items_url = format!("{url_prefix}/items.json");
    let mut partial_shards = native_partial_shards_by_row_start(checkpoint, corpus_id);
    let initial_corpus = native_partial_corpus_from_shards(
        corpus_id,
        &checkpoint.input_format_version,
        fingerprint,
        rows.len(),
        dimensions,
        &items_url,
        &items_sha256,
        &partial_shards,
    );
    upsert_native_partial_corpus(checkpoint, initial_corpus);
    write_native_partial_checkpoint(checkpoint_path, checkpoint)?;

    let mut shards = Vec::new();
    for (chunk_index, chunk_rows) in rows.chunks(NATIVE_VECTOR_CHUNK_ROWS).enumerate() {
        let row_start = chunk_index * NATIVE_VECTOR_CHUNK_ROWS;
        let row_count = chunk_rows.len();
        if let Some(partial_shard) = partial_shards.get(&row_start)
            && partial_shard.row_count == row_count
        {
            let _ = read_native_partial_vector_shard(pack_dir, partial_shard, dimensions)?;
            // Compressed copies are derived. A crash can leave an older copy.
            write_brotli_sibling(&pack_dir.join(&partial_shard.url))?;
            shards.push(vector_shard_from_native_partial(partial_shard));
            counts.resumed += row_count;
            *completed_rows = completed_rows.saturating_add(row_count as u64);
            emit_indexing_progress(progress_label, *completed_rows, total_rows, progress);
            continue;
        }

        let mut values = Vec::with_capacity(row_count * dimensions);
        for row in chunk_rows {
            if let Some(reusable) =
                reusable_rows.and_then(|rows| rows.row(&row.input_hash, dimensions))
            {
                validate_vector(reusable, dimensions)?;
                values.extend_from_slice(reusable);
                counts.reused += 1;
            } else {
                values.extend(embed_for_dimensions(backend, &row.input, dimensions)?);
                counts.embedded += 1;
            }
            *completed_rows = completed_rows.saturating_add(1);
            emit_indexing_progress(progress_label, *completed_rows, total_rows, progress);
        }
        let file_name = native_vector_chunk_file_name(chunk_index);
        let shard = write_vector_chunk_file(
            &corpus_dir,
            &url_prefix,
            &file_name,
            values.as_slice(),
            dimensions,
        )?;
        let partial_shard = native_partial_shard_from_vector_shard(&shard, row_start, row_count);
        partial_shards.insert(row_start, partial_shard);
        shards.push(shard);
        let partial_corpus = native_partial_corpus_from_shards(
            corpus_id,
            &checkpoint.input_format_version,
            fingerprint,
            rows.len(),
            dimensions,
            &items_url,
            &items_sha256,
            &partial_shards,
        );
        upsert_native_partial_corpus(checkpoint, partial_corpus);
        write_native_partial_checkpoint(checkpoint_path, checkpoint)?;
    }
    Ok(CorpusManifest {
        corpus_id: corpus_id.to_owned(),
        input_format_version: checkpoint.input_format_version.clone(),
        fingerprint: fingerprint.to_owned(),
        row_count: rows.len(),
        dimensions,
        items_url,
        items_sha256,
        shards,
    })
}

#[requires(true)]
#[ensures(true)]
pub fn reuse_existing_embedding_pack_with_progress(
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<Option<SetupReport>, EmbeddingError> {
    reuse_existing_native_pack(
        dictionary,
        cll_chunks,
        index_root,
        spec,
        &PackFileInventory::default(),
        progress,
    )
}

#[requires(true)]
#[ensures(true)]
fn reuse_existing_native_pack(
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    inputs: &PackFileInventory,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<Option<SetupReport>, EmbeddingError> {
    let identity = native_corpus_identity(dictionary, cll_chunks);
    let pack_id = native_pack_id(spec, &identity);
    progress(SetupProgress::indeterminate(
        SetupProgressPhase::ValidatingIndex,
        "validate",
        "Validating embedding index",
        "Checking existing embedding vector pack.",
    ));
    let destination = plan_install(
        index_root,
        spec,
        &pack_id,
        Some(&identity),
        false,
        PackWork::Reuse,
        inputs,
    )?
    .into_data();
    let Some(root) = destination.reusable else {
        return Ok(None);
    };
    retire_pack_slot(destination.stale.as_deref())?;
    switch_pack_catalog(index_root, destination.catalog, spec, &pack_id, &root)?;
    let total_rows = (dictionary.entries().len() + cll_chunks.len()) as u64;
    progress(SetupProgress::determinate(
        SetupProgressPhase::ReusingIndex,
        "index",
        "Reusing embedding index",
        "Using an existing compatible embedding vector pack.",
        total_rows,
        total_rows,
    ));
    progress(SetupProgress::determinate(
        SetupProgressPhase::Complete,
        "complete",
        "Embedding setup complete",
        "Native embeddings are ready for semantic search.",
        total_rows,
        total_rows,
    ));
    Ok(Some(SetupReport {
        row_counts: reused_corpus_counts(dictionary.entries().len(), cll_chunks.len()),
        index_root: index_root.to_owned(),
        model_path: None,
        pack_id,
        dictionary_rows: dictionary.entries().len(),
        cll_rows: cll_chunks.len(),
        index_source: SetupIndexSource::Reused,
    }))
}

#[requires(!base_url.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|report| report.index_source == SetupIndexSource::DownloadedPrecomputed) || ret.is_err())]
pub fn download_precomputed_embedding_pack_with_progress(
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    base_url: &str,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<SetupReport, EmbeddingError> {
    download_precomputed_native_pack(
        dictionary,
        cll_chunks,
        index_root,
        spec,
        base_url,
        false,
        &PackFileInventory::default(),
        progress,
    )
}

#[invariant(::Model { entry } => !entry.model_key.is_empty())]
#[invariant(::Absent { reason } => matches!(reason, EmbeddingError::Http { .. } | EmbeddingError::InvalidIndex { .. }))]
enum RemoteCatalogLookup {
    Model { entry: EmbeddingCatalogModel },
    Absent { reason: EmbeddingError },
}

#[invariant(::Installed { report } => report.index_source == SetupIndexSource::DownloadedPrecomputed)]
#[invariant(::Absent { reason } => matches!(reason, EmbeddingError::Http { .. } | EmbeddingError::InvalidIndex { .. }))]
pub(crate) enum PrecomputedDownloadOutcome {
    Installed { report: SetupReport },
    Absent { reason: EmbeddingError },
}

#[requires(!base_url.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|report| report.index_source == SetupIndexSource::DownloadedPrecomputed) || ret.is_err())]
#[allow(clippy::too_many_arguments)]
fn download_precomputed_native_pack(
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    base_url: &str,
    force: bool,
    inputs: &PackFileInventory,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<SetupReport, EmbeddingError> {
    match try_download_precomputed_native_pack(
        dictionary, cll_chunks, index_root, spec, base_url, force, inputs, progress,
    )?
    .into_data()
    {
        data!(PrecomputedDownloadOutcome::Installed { report }) => Ok(report),
        data!(PrecomputedDownloadOutcome::Absent { reason }) => Err(reason),
    }
}

#[requires(!base_url.trim().is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn try_download_precomputed_native_pack(
    dictionary: &Dictionary<'_>,
    cll_chunks: &[CllSearchChunk],
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    base_url: &str,
    force: bool,
    inputs: &PackFileInventory,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<PrecomputedDownloadOutcome, EmbeddingError> {
    let identity = native_corpus_identity(dictionary, cll_chunks);
    let expected_pack_id = native_pack_id(spec, &identity);
    let destination = plan_install(
        index_root,
        spec,
        &expected_pack_id,
        Some(&identity),
        force,
        PackWork::Download,
        inputs,
    )?
    .into_data();
    let work_pack_root = destination.work;
    let catalog_url = remote_pack_url(base_url, "catalog.json")?;
    progress(SetupProgress::indeterminate(
        SetupProgressPhase::DownloadingIndex,
        "download",
        "Downloading precomputed index",
        "Fetching native embedding catalog.",
    ));
    let model = match fetch_remote_catalog_entry(&catalog_url, &spec.model_key)?.into_data() {
        data!(RemoteCatalogLookup::Model { entry }) => entry,
        data!(RemoteCatalogLookup::Absent { reason }) => {
            return Ok(new!(PrecomputedDownloadOutcome::Absent { reason }));
        }
    };
    let manifest_url = remote_pack_url(base_url, &model.manifest_url)?;
    progress(SetupProgress::indeterminate(
        SetupProgressPhase::DownloadingIndex,
        "download",
        "Downloading precomputed index",
        "Fetching native embedding vector pack manifest.",
    ));
    let manifest: EmbeddingPackManifest = fetch_json_url(&manifest_url)?;
    validate_native_pack_manifest_with_advice(
        &manifest,
        spec,
        &expected_pack_id,
        &identity.dictionary_fingerprint,
        dictionary.entries().len(),
        &identity.cll_fingerprint,
        cll_chunks.len(),
        NativePackValidation::CurrentCorpus,
        false,
    )?;
    if model.latest_pack_id != manifest.pack_id {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "remote catalog points to pack `{}`, but manifest has pack `{}`",
                model.latest_pack_id, manifest.pack_id
            ),
        });
    }

    retire_pack_slot(destination.stale.as_deref())?;
    remove_dir_all_if_exists(&work_pack_root)?;
    fs::create_dir_all(&work_pack_root).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create `{}`", work_pack_root.display()),
        source,
    })?;
    write_json_file(&work_pack_root.join("manifest.json"), &manifest)?;
    let mut download_buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
    install_native_files(
        &manifest,
        index_root,
        &work_pack_root,
        |relative_path, destination| {
            let url = remote_pack_child_url(base_url, &model.manifest_url, relative_path)?;
            download_url_to_file_with_progress(
                &url,
                destination,
                SetupProgressPhase::DownloadingIndex,
                "Downloading precomputed index",
                &format!("Downloading {relative_path}."),
                &mut download_buffer,
                progress,
            )?;
            Ok(())
        },
    )?;
    progress(SetupProgress::indeterminate(
        SetupProgressPhase::ValidatingIndex,
        "validate",
        "Validating embedding index",
        "Checking downloaded embedding vector pack.",
    ));
    let reader = InstallPackReader::Current {
        identity: Some(&identity),
        row_source: None,
    };
    require_staged_remote_pack(&work_pack_root, spec, &manifest.pack_id, &identity)?;
    publish_native_pack(
        &work_pack_root,
        index_root,
        spec,
        &manifest.pack_id,
        force,
        PackWork::Download,
        inputs,
        reader,
    )?;
    let total_rows = (dictionary.entries().len() + cll_chunks.len()) as u64;
    progress(SetupProgress::determinate(
        SetupProgressPhase::Complete,
        "complete",
        "Embedding setup complete",
        "Native embeddings are ready for semantic search.",
        total_rows,
        total_rows,
    ));
    Ok(new!(PrecomputedDownloadOutcome::Installed {
        report: SetupReport {
            row_counts: reused_corpus_counts(dictionary.entries().len(), cll_chunks.len()),
            index_root: index_root.to_owned(),
            model_path: None,
            pack_id: manifest.pack_id,
            dictionary_rows: dictionary.entries().len(),
            cll_rows: cll_chunks.len(),
            index_source: SetupIndexSource::DownloadedPrecomputed,
        },
    }))
}

#[requires(!base_url.trim().is_empty())]
#[requires(!relative_path.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|url| url.starts_with(base_url.trim().trim_end_matches('/'))) || ret.is_err())]
fn remote_pack_url(base_url: &str, relative_path: &str) -> Result<String, EmbeddingError> {
    let _ = safe_pack_relative_path(relative_path)?;
    Ok(format!(
        "{}/{}",
        base_url.trim().trim_end_matches('/'),
        relative_path.trim_start_matches('/')
    ))
}

#[requires(!base_url.trim().is_empty())]
#[requires(!manifest_relative_path.is_empty())]
#[requires(!child_relative_path.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|url| url.starts_with(base_url.trim().trim_end_matches('/'))) || ret.is_err())]
fn remote_pack_child_url(
    base_url: &str,
    manifest_relative_path: &str,
    child_relative_path: &str,
) -> Result<String, EmbeddingError> {
    let _ = safe_pack_relative_path(manifest_relative_path)?;
    let _ = safe_pack_relative_path(child_relative_path)?;
    let child_relative_path = child_relative_path.trim_start_matches('/');
    let relative_path = if let Some((manifest_parent, _)) = manifest_relative_path.rsplit_once('/')
    {
        if manifest_parent.is_empty() {
            child_relative_path.to_owned()
        } else {
            format!("{manifest_parent}/{child_relative_path}")
        }
    } else {
        child_relative_path.to_owned()
    };
    remote_pack_url(base_url, &relative_path)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| !path.as_os_str().is_empty()) || ret.is_err())]
fn safe_pack_relative_path(value: &str) -> Result<PathBuf, EmbeddingError> {
    if value.is_empty() {
        return Err(EmbeddingError::InvalidIndex {
            message: "remote pack path must not be empty".to_owned(),
        });
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("remote pack path `{value}` must be relative"),
        });
    }
    if path
        .components()
        .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("remote pack path `{value}` is not a normalized relative path"),
        });
    }
    Ok(path.to_owned())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| !pack_data_path_is_reserved(path)) || ret.is_err())]
fn safe_pack_data_relative_path(value: &str) -> Result<PathBuf, EmbeddingError> {
    let path = safe_pack_relative_path(value)?;
    if pack_data_path_is_reserved(&path) {
        return Err(EmbeddingError::InvalidIndex {
            message: "remote pack child path `manifest.json` is reserved for the pack manifest"
                .to_owned(),
        });
    }
    Ok(path)
}

#[requires(true)]
#[ensures(true)]
fn pack_data_path_is_reserved(path: &Path) -> bool {
    path.parent()
        .is_none_or(|parent| parent.as_os_str().is_empty())
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("manifest.json"))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|paths| !paths.contains(&"manifest.json".to_owned())) || ret.is_err())]
fn native_pack_remote_paths(
    manifest: &EmbeddingPackManifest,
) -> Result<Vec<String>, EmbeddingError> {
    let mut paths = BTreeSet::new();
    for corpus in &manifest.corpora {
        let items_path = safe_pack_data_relative_path(&corpus.items_url)?;
        paths.insert(items_path.to_string_lossy().into_owned());
        for shard in &corpus.shards {
            let shard_path = safe_pack_data_relative_path(&shard.url)?;
            paths.insert(shard_path.to_string_lossy().into_owned());
        }
    }
    Ok(paths.into_iter().collect())
}

#[requires(true)]
#[ensures(true)]
fn install_native_files(
    manifest: &EmbeddingPackManifest,
    index_root: &Path,
    work_root: &Path,
    mut download: impl FnMut(&str, &Path) -> Result<(), EmbeddingError>,
) -> Result<(), EmbeddingError> {
    let candidates = local_pack_file_candidates(index_root);
    for relative_path in native_pack_remote_paths(manifest)? {
        let expected =
            manifest_file_sha256(manifest, &relative_path).expect("paths come from the manifest");
        let destination = work_root.join(&relative_path);
        if candidates
            .get(expected)
            .is_some_and(|paths| copy_verified_local_file(paths, &destination, expected))
        {
            continue;
        }
        download(&relative_path, &destination)?;
    }
    Ok(())
}

/// Local bytes are candidates only. The destination is hashed after copying so a changing source cannot authorize reuse.
#[requires(true)]
#[ensures(true)]
fn copy_verified_local_file(
    candidates: &[PathBuf],
    destination: &Path,
    expected_sha256: &str,
) -> bool {
    for source in candidates {
        if source == destination {
            continue;
        }
        if ensure_parent_dir(destination).is_err() {
            return false;
        }
        if fs::copy(source, destination).is_ok()
            && sha256_hex_file(destination).is_ok_and(|actual| actual == expected_sha256)
        {
            return true;
        }
        let _ = fs::remove_file(destination);
    }
    false
}

#[requires(true)]
#[ensures(true)]
fn local_pack_file_candidates(index_root: &Path) -> HashMap<String, Vec<PathBuf>> {
    let mut candidates: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let Ok(models) = fs::read_dir(index_root.join(INDEX_BASE_VERSION).join("models")) else {
        return candidates;
    };
    for model in models.flatten() {
        if !model.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(packs) = fs::read_dir(model.path().join("packs")) else {
            continue;
        };
        for pack in packs.flatten() {
            if !pack.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let pack_dir = pack.path();
            let Ok(CachedPackManifest::Current { manifest }) =
                read_cached_pack_manifest(&pack_dir.join("manifest.json"))
            else {
                continue;
            };
            for corpus in &manifest.corpora {
                for (relative, digest) in std::iter::once((&corpus.items_url, &corpus.items_sha256))
                    .chain(
                        corpus
                            .shards
                            .iter()
                            .map(|shard| (&shard.url, &shard.sha256)),
                    )
                {
                    if let Ok(relative) = safe_pack_data_relative_path(relative) {
                        candidates
                            .entry(digest.clone())
                            .or_default()
                            .push(pack_dir.join(relative));
                    }
                }
            }
        }
    }
    candidates
}

#[requires(!relative.is_empty())]
#[ensures(true)]
fn manifest_file_sha256<'a>(
    manifest: &'a EmbeddingPackManifest,
    relative: &str,
) -> Option<&'a str> {
    for corpus in &manifest.corpora {
        if safe_pack_data_relative_path(&corpus.items_url)
            .is_ok_and(|path| path == Path::new(relative))
        {
            return Some(&corpus.items_sha256);
        }
        for shard in &corpus.shards {
            if safe_pack_data_relative_path(&shard.url)
                .is_ok_and(|path| path == Path::new(relative))
            {
                return Some(&shard.sha256);
            }
        }
    }
    None
}

#[invariant(::CurrentCorpus => true)]
#[invariant(::ReusableRows => true)]
#[invariant(::LegacyRows => true)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum NativePackValidation {
    CurrentCorpus,
    ReusableRows,
    LegacyRows,
}

#[allow(clippy::too_many_arguments)]
#[requires(!expected_pack_id.is_empty())]
#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn validate_native_pack_manifest(
    manifest: &EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    expected_pack_id: &str,
    dictionary_fingerprint: &str,
    dictionary_rows: usize,
    cll_fingerprint: &str,
    cll_rows: usize,
    purpose: NativePackValidation,
) -> Result<(), EmbeddingError> {
    validate_native_pack_manifest_with_advice(
        manifest,
        spec,
        expected_pack_id,
        dictionary_fingerprint,
        dictionary_rows,
        cll_fingerprint,
        cll_rows,
        purpose,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(!expected_pack_id.is_empty())]
#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn validate_native_pack_manifest_with_advice(
    manifest: &EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    expected_pack_id: &str,
    dictionary_fingerprint: &str,
    dictionary_rows: usize,
    cll_fingerprint: &str,
    cll_rows: usize,
    purpose: NativePackValidation,
    include_local_advice: bool,
) -> Result<(), EmbeddingError> {
    validate_native_model_manifest_with_advice(manifest, spec, purpose, include_local_advice)?;
    if manifest.pack_id != expected_pack_id {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "embedding pack id `{}` does not match expected `{expected_pack_id}`",
                manifest.pack_id
            ),
        });
    }
    let dictionary = manifest_corpus(manifest, VLACKU_CORPUS_ID)?;
    validate_native_corpus_identity(dictionary, dictionary_fingerprint, dictionary_rows)?;
    let cll = manifest_corpus(manifest, CUKTA_CORPUS_ID)?;
    validate_native_corpus_identity(cll, cll_fingerprint, cll_rows)
}

#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn validate_native_model_manifest(
    manifest: &EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    purpose: NativePackValidation,
) -> Result<(), EmbeddingError> {
    validate_native_model_manifest_with_advice(manifest, spec, purpose, true)
}

#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn validate_native_model_manifest_with_advice(
    manifest: &EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    purpose: NativePackValidation,
    include_local_advice: bool,
) -> Result<(), EmbeddingError> {
    validate_native_vector_space_with_advice(&manifest.vector_space, include_local_advice)?;
    if manifest.schema_version != INDEX_SCHEMA_VERSION {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "embedding pack schema version {} is unsupported",
                manifest.schema_version
            ),
        });
    }
    if manifest.model_key != spec.model_key || manifest.model_revision != spec.model_revision {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "embedding pack is for `{}` revision `{}`, expected `{}` revision `{}`",
                manifest.model_key, manifest.model_revision, spec.model_key, spec.model_revision
            ),
        });
    }
    match manifest.model_sha256.as_deref() {
        Some(hash) if hash != spec.native_sha256 => {
            let message = if include_local_advice {
                "embedding pack GGUF SHA-256 mismatch. Rebuild with --force"
            } else {
                "embedding pack GGUF SHA-256 mismatch"
            };
            return Err(EmbeddingError::InvalidIndex {
                message: message.to_owned(),
            });
        }
        None if purpose != NativePackValidation::LegacyRows => {
            let message = if include_local_advice {
                "legacy pack requires --adopt-legacy-pack with --reuse-index-dir, or rebuild with --force"
            } else {
                "embedding pack manifest is missing GGUF SHA-256"
            };
            return Err(EmbeddingError::InvalidIndex {
                message: message.to_owned(),
            });
        }
        _ => {}
    }
    match &manifest.vector_parameters {
        Some(parameters) if parameters != &native_vector_parameters() => {
            let message = if include_local_advice {
                "embedding pack preprocessing, window, or pooling differs. Rebuild with --force"
            } else {
                "embedding pack preprocessing, window, or pooling differs"
            };
            return Err(EmbeddingError::InvalidIndex {
                message: message.to_owned(),
            });
        }
        None if purpose != NativePackValidation::LegacyRows => {
            let message = if include_local_advice {
                "legacy pack requires --adopt-legacy-pack with --reuse-index-dir, or rebuild with --force"
            } else {
                "embedding pack manifest is missing preprocessing, window, or pooling parameters"
            };
            return Err(EmbeddingError::InvalidIndex {
                message: message.to_owned(),
            });
        }
        _ => {}
    }
    if manifest.corpora.len() != 2 {
        return Err(EmbeddingError::InvalidIndex {
            message: "embedding pack requires two distinct corpora".to_owned(),
        });
    }
    if purpose != NativePackValidation::ReusableRows
        && manifest.input_format_version != spec.input_format_version
    {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "embedding pack input format `{}` is unsupported for `{}`",
                manifest.input_format_version, spec.model_key
            ),
        });
    }
    if manifest.dimensions != spec.dimensions {
        return Err(EmbeddingError::DimensionMismatch {
            expected: spec.dimensions,
            actual: manifest.dimensions,
        });
    }
    if manifest.element_type != "f32le" || !manifest.normalized || manifest.distance != "dot" {
        return Err(EmbeddingError::InvalidIndex {
            message: "embedding pack must contain normalized f32le dot-product vectors".to_owned(),
        });
    }
    if purpose == NativePackValidation::LegacyRows
        && (manifest.built_by.runtime != "llama-cpp-4"
            || !manifest
                .compatible_query_runtimes
                .iter()
                .any(|runtime| runtime.runtime == "llama-cpp-4"))
    {
        return Err(EmbeddingError::InvalidIndex {
            message: "legacy reuse runtime differs".to_owned(),
        });
    }
    for corpus_id in [VLACKU_CORPUS_ID, CUKTA_CORPUS_ID] {
        let corpus = manifest_corpus(manifest, corpus_id)?;
        validate_native_corpus_layout(corpus, spec.dimensions, &manifest.input_format_version)?;
    }
    Ok(())
}

// A corpus search must not depend on the other corpus's fingerprint or the combined pack id.
#[requires(spec.dimensions > 0)]
#[ensures(true)]
pub(crate) fn load_model_pack_for_search(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
) -> Result<(PathBuf, EmbeddingPackManifest), EmbeddingError> {
    let (pack_dir, manifest) =
        read_catalog_pack_manifest(index_root, &spec.model_key, read_cached_pack_manifest)?
            .ok_or_else(|| EmbeddingError::MissingCompatiblePack {
                model_key: spec.model_key.clone(),
            })?;
    validate_native_model_manifest(&manifest, spec, NativePackValidation::CurrentCorpus)?;
    Ok((pack_dir, manifest))
}

#[requires(dimensions > 0)]
#[ensures(true)]
fn validate_native_corpus_layout(
    corpus: &CorpusManifest,
    dimensions: usize,
    input_format_version: &str,
) -> Result<(), EmbeddingError> {
    if input_format_version.is_empty() || corpus.input_format_version != input_format_version {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "corpus `{}` input format `{}` is unsupported",
                corpus.corpus_id, corpus.input_format_version
            ),
        });
    }
    if corpus.dimensions != dimensions {
        return Err(EmbeddingError::DimensionMismatch {
            expected: dimensions,
            actual: corpus.dimensions,
        });
    }
    let _ = safe_pack_data_relative_path(&corpus.items_url)?;
    for shard in &corpus.shards {
        let _ = safe_pack_data_relative_path(&shard.url)?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn validate_native_corpus_identity(
    corpus: &CorpusManifest,
    fingerprint: &str,
    rows: usize,
) -> Result<(), EmbeddingError> {
    if corpus.fingerprint != fingerprint {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("corpus `{}` fingerprint mismatch", corpus.corpus_id),
        });
    }
    if corpus.row_count != rows {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "corpus `{}` has {} rows, expected {rows}",
                corpus.corpus_id, corpus.row_count
            ),
        });
    }
    Ok(())
}

#[requires(!url.is_empty())]
#[ensures(true)]
fn read_json_response<T: DeserializeOwned>(
    url: &str,
    response: ureq::http::Response<ureq::Body>,
) -> Result<T, EmbeddingError> {
    let mut reader = response.into_body().into_reader();
    let mut bytes = Vec::new();
    // `read_to_end` retries an interrupt inside std.
    // A local file does not use this path.
    reader
        .read_to_end(&mut bytes)
        .map_err(|source| EmbeddingError::Io {
            context: format!("failed to read `{url}`"),
            source,
        })?;
    serde_json::from_slice(&bytes).map_err(|source| EmbeddingError::Json {
        context: format!("failed to parse `{url}`"),
        source,
    })
}

#[requires(!url.is_empty())]
#[ensures(true)]
fn fetch_json_url<T: DeserializeOwned>(url: &str) -> Result<T, EmbeddingError> {
    let response = ureq::get(url)
        .call()
        .map_err(|source| EmbeddingError::Http {
            message: format!("failed to fetch `{url}`: {source}"),
        })?;
    read_json_response(url, response)
}

#[requires(!catalog_url.is_empty())]
#[requires(!model_key.is_empty())]
#[ensures(true)]
fn fetch_remote_catalog_entry(
    catalog_url: &str,
    model_key: &str,
) -> Result<RemoteCatalogLookup, EmbeddingError> {
    // Only HTTP 404 for the catalog itself or a valid schema 1 catalog that omits
    // the model counts as a definite remote miss. Every other failure propagates.
    let response = match ureq::get(catalog_url).call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => {
            return Ok(new!(RemoteCatalogLookup::Absent {
                reason: EmbeddingError::Http {
                    message: format!(
                        "failed to fetch `{catalog_url}`: {}",
                        ureq::Error::StatusCode(404)
                    ),
                },
            }));
        }
        Err(source) => {
            return Err(EmbeddingError::Http {
                message: format!("failed to fetch `{catalog_url}`: {source}"),
            });
        }
    };
    let catalog: EmbeddingCatalog = read_json_response(catalog_url, response)?;
    if catalog.schema_version != INDEX_SCHEMA_VERSION {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "remote embedding catalog schema version {} is unsupported",
                catalog.schema_version
            ),
        });
    }
    match catalog
        .models
        .into_iter()
        .find(|model| model.model_key == model_key)
    {
        Some(entry) => Ok(new!(RemoteCatalogLookup::Model { entry })),
        None => Ok(new!(RemoteCatalogLookup::Absent {
            reason: EmbeddingError::InvalidIndex {
                message: format!(
                    "no compatible embedding vector pack found for `{model_key}` in remote catalog"
                ),
            },
        })),
    }
}

#[requires(!url.is_empty())]
#[requires(!destination.as_os_str().is_empty())]
#[requires(!label.is_empty())]
#[requires(!detail.is_empty())]
#[requires(buffer.len() == DOWNLOAD_CHUNK_BYTES)]
#[ensures(ret.as_ref().is_ok_and(|_| destination.is_file()) || ret.is_err())]
fn download_url_to_file_with_progress(
    url: &str,
    destination: &Path,
    phase: SetupProgressPhase,
    label: &str,
    detail: &str,
    buffer: &mut [u8],
    progress: &mut SetupProgressCallback<'_>,
) -> Result<(), EmbeddingError> {
    ensure_parent_dir(destination)?;
    progress(SetupProgress::indeterminate(
        phase, "download", label, detail,
    ));
    let response = ureq::get(url)
        .call()
        .map_err(|source| EmbeddingError::Http {
            message: format!("failed to download `{url}`: {source}"),
        })?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let temp_path = sibling_path_with_suffix(destination, FileSuffix::Download)?;
    let mut reader = response.into_body().into_reader();
    stream_reader_to_file_with_progress(
        &mut reader,
        url,
        &temp_path,
        destination,
        total,
        phase,
        label,
        detail,
        buffer,
        progress,
    )?;
    Ok(())
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn write_catalog(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
) -> Result<(), EmbeddingError> {
    let catalog = read_index_catalog(index_root)?;
    let url = format!("models/{}/packs/{}/manifest.json", spec.model_key, pack_id);
    write_index_catalog_entry_at(index_root, catalog, spec, pack_id, url)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|catalog| catalog.schema_version == INDEX_SCHEMA_VERSION) || ret.is_err())]
fn read_index_catalog(index_root: &Path) -> Result<EmbeddingCatalog, EmbeddingError> {
    let path = catalog_path(index_root)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(EmbeddingCatalog {
                schema_version: INDEX_SCHEMA_VERSION,
                models: Vec::new(),
            });
        }
        Err(source) => {
            return Err(EmbeddingError::Io {
                context: format!("failed to inspect `{}`", path.display()),
                source,
            });
        }
    }
    let catalog: EmbeddingCatalog = read_json_file(&path)?;
    if catalog.schema_version != INDEX_SCHEMA_VERSION {
        return Err(EmbeddingError::InvalidIndex {
            message: "unsupported embedding catalog schema version".to_owned(),
        });
    }
    Ok(catalog)
}

#[cfg(test)]
#[requires(catalog.schema_version == INDEX_SCHEMA_VERSION)]
#[ensures(true)]
fn write_index_catalog_entry_at(
    index_root: &Path,
    catalog: EmbeddingCatalog,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    manifest_url: String,
) -> Result<(), EmbeddingError> {
    let path = catalog_path(index_root)?;
    write_catalog_file(
        &path,
        &select_catalog_entry(catalog, spec, pack_id, manifest_url),
    )
}

#[requires(catalog.schema_version == INDEX_SCHEMA_VERSION)]
#[ensures(ret.schema_version == INDEX_SCHEMA_VERSION)]
fn select_catalog_entry(
    mut catalog: EmbeddingCatalog,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    manifest_url: String,
) -> EmbeddingCatalog {
    if let Some(model) = catalog
        .models
        .iter_mut()
        .find(|model| model.model_key == spec.model_key)
    {
        model.latest_pack_id = pack_id.to_owned();
        model.manifest_url = manifest_url;
    } else {
        catalog.models.push(EmbeddingCatalogModel {
            model_key: spec.model_key.clone(),
            latest_pack_id: pack_id.to_owned(),
            manifest_url,
        });
    }
    catalog
}

#[requires(true)]
#[ensures(true)]
fn catalog_write_paths(path: &Path) -> Result<[PathBuf; 4], EmbeddingError> {
    let compressed = sibling_path_with_suffix(path, FileSuffix::Brotli)?;
    Ok([
        path.to_owned(),
        sibling_path_with_suffix(path, FileSuffix::Temporary)?,
        sibling_path_with_suffix(&compressed, FileSuffix::Temporary)?,
        compressed,
    ])
}

#[requires(true)]
#[ensures(true)]
pub fn write_native_export_catalog<T: Serialize>(
    root: &Path,
    catalog: &T,
) -> Result<(), EmbeddingError> {
    write_catalog_file(&root.join("catalog.json"), catalog)
}

#[requires(true)]
#[ensures(true)]
fn write_catalog_file<T: Serialize>(path: &Path, catalog: &T) -> Result<(), EmbeddingError> {
    write_json_file_atomically(path, catalog)?;
    write_brotli_sibling(path)
}

#[requires(path.is_dir())]
#[ensures(true)]
pub fn validate_pack_dir(path: &Path) -> Result<(), EmbeddingError> {
    let manifest_path = path.join("manifest.json");
    require_index_file(&manifest_path, "embedding pack manifest")?;
    let manifest: EmbeddingPackManifest = read_json_file(&manifest_path)?;
    validate_pack_files(path, &manifest)
}

#[requires(path.is_dir())]
#[ensures(true)]
fn validate_pack_files(
    path: &Path,
    manifest: &EmbeddingPackManifest,
) -> Result<(), EmbeddingError> {
    validate_pack_files_with_advice(path, manifest, true)
}

#[requires(path.is_dir())]
#[ensures(true)]
fn validate_pack_files_with_advice(
    path: &Path,
    manifest: &EmbeddingPackManifest,
    include_local_advice: bool,
) -> Result<(), EmbeddingError> {
    validate_native_vector_space_with_advice(&manifest.vector_space, include_local_advice)?;
    if manifest.schema_version != INDEX_SCHEMA_VERSION {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "unsupported index schema version {}",
                manifest.schema_version
            ),
        });
    }
    if manifest.dimensions == 0 {
        return Err(EmbeddingError::InvalidIndex {
            message: "embedding pack dimensions must be positive".to_owned(),
        });
    }
    let remote_paths = native_pack_remote_paths(manifest)?;
    for corpus in &manifest.corpora {
        match corpus.corpus_id.as_str() {
            VLACKU_CORPUS_ID => drop(read_corpus_items::<DictionaryEmbeddingItem>(path, corpus)?),
            CUKTA_CORPUS_ID => drop(read_corpus_items::<CllEmbeddingItem>(path, corpus)?),
            _ => validate_corpus_items_file(&path.join(&corpus.items_url), corpus)?,
        }
        let _ = read_vector_shards(path, corpus, manifest.dimensions)?;
    }
    validate_brotli_sibling(&path.join("manifest.json"))?;
    for relative in remote_paths {
        validate_brotli_sibling(&path.join(relative))?;
    }
    Ok(())
}

#[invariant(jbotci_hex::decode_hex_array::<32>(dictionary_fingerprint.as_bytes(), jbotci_hex::HexAlphabet::Lower).is_ok())]
#[invariant(jbotci_hex::decode_hex_array::<32>(cll_fingerprint.as_bytes(), jbotci_hex::HexAlphabet::Lower).is_ok())]
#[derive(Debug, Clone)]
struct NativeCorpusIdentity {
    dictionary_fingerprint: String,
    dictionary_rows: usize,
    cll_fingerprint: String,
    cll_rows: usize,
}

#[requires(true)]
#[ensures(ret.dictionary_rows == dictionary.entries().len() && ret.cll_rows == chunks.len())]
fn native_corpus_identity(
    dictionary: &Dictionary<'_>,
    chunks: &[CllSearchChunk],
) -> NativeCorpusIdentity {
    new!(NativeCorpusIdentity {
        dictionary_fingerprint: dictionary_fingerprint(dictionary),
        dictionary_rows: dictionary.entries().len(),
        cll_fingerprint: cll_fingerprint(chunks),
        cll_rows: chunks.len(),
    })
}

#[requires(!spec.input_format_version.is_empty())]
#[ensures(!ret.is_empty())]
fn native_pack_id(spec: &EmbeddingModelSpec, identity: &NativeCorpusIdentity) -> String {
    deterministic_pack_id(
        &spec.input_format_version,
        &spec.model_revision,
        &spec.native_sha256,
        &identity.dictionary_fingerprint,
        &identity.cll_fingerprint,
    )
}

#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[requires(work_pack_root.is_dir())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
fn publish_native_pack(
    work_pack_root: &Path,
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    force: bool,
    workspace: PackWork,
    inputs: &PackFileInventory,
    reader: InstallPackReader<'_>,
) -> Result<(), EmbeddingError> {
    let operation = if workspace == PackWork::Build {
        PackWork::Rebuild
    } else {
        workspace
    };
    let plan =
        plan_install_with_reader(index_root, spec, pack_id, force, operation, inputs, reader)?
            .into_data();
    place_staged_pack(work_pack_root, &plan.target)?;
    if workspace != PackWork::Download {
        reader.require_staged_pack(index_root, &plan.target, spec, pack_id)?;
        let mut installed = PackFileInventory::default();
        installed.protect_manifest(&plan.target.join("manifest.json"))?;
        installed.refuse_overlap(&plan.work)?;
        if let Some(old) = &plan.retire {
            installed.refuse_overlap(old)?;
        }
    }
    switch_pack_catalog(index_root, plan.catalog, spec, pack_id, &plan.target)?;
    retire_pack_slot(plan.retire.as_deref())
}

#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
fn preflight_native_setup(
    index: &Path,
    model_root: &Path,
    spec: &EmbeddingModelSpec,
    identity: &NativeCorpusIdentity,
    options: &SetupOptions,
    inputs: &PackFileInventory,
    build_reader: InstallPackReader<'_>,
    seed: Option<&ProjectedSeed<'_>>,
) -> Result<Option<PathBuf>, EmbeddingError> {
    let pack_id = native_pack_id(spec, identity);
    let path = model_file_path(model_root, spec);
    let write_model = !path.is_file() || (options.force && options.reuse_index_dir.is_none());
    let mut protected = inputs.clone();
    if write_model {
        protected.protect_index(index)?;
        if let Some(seed) = seed {
            let manifest = seed.target.join("manifest.json");
            protected.protect(&manifest)?;
            protected.protect_pack_data(&manifest, &seed.source.manifest.corpora)?;
        }
        protected.protect_other_models(model_root, spec)?;
        protected.refuse_overlap(&path)?;
        protected.protect(&path)?;
        protected.refuse_overlap(&sibling_path_with_suffix(&path, FileSuffix::Download)?)?;
    }
    let mut pack_inputs = inputs.clone();
    pack_inputs.protect_models(model_root)?;
    pack_inputs.protect(&path)?;
    if !options.force
        && options.reuse_index_dir.is_none()
        && let Some(root) = plan_install(
            index,
            spec,
            &pack_id,
            Some(identity),
            false,
            PackWork::Reuse,
            &pack_inputs,
        )?
        .into_data()
        .reusable
    {
        return Ok(Some(root));
    }
    let mut target = None;
    if options.use_precomputed != UsePrecomputed::Always || options.reuse_index_dir.is_some() {
        let plan = if let Some(seed) = seed {
            plan_install_after_seed(
                index,
                spec,
                &pack_id,
                options.force,
                &pack_inputs,
                build_reader,
                seed,
            )?
        } else {
            plan_install_with_reader(
                index,
                spec,
                &pack_id,
                options.force,
                PackWork::Rebuild,
                &pack_inputs,
                build_reader,
            )?
        };
        target = Some(plan.into_data().target);
    }
    if options.use_precomputed != UsePrecomputed::Never && options.reuse_index_dir.is_none() {
        plan_install(
            index,
            spec,
            &pack_id,
            Some(identity),
            options.force,
            PackWork::Download,
            &pack_inputs,
        )?;
    }
    Ok(target)
}

#[requires(true)]
#[ensures(true)]
fn setup_index_inputs(
    index: &Path,
    options: &SetupOptions,
) -> Result<PackFileInventory, EmbeddingError> {
    let mut inputs = PackFileInventory::default();
    inputs.protect_setup_indexes(
        Some(index),
        std::iter::once(index)
            .chain(options.reuse_index_dir.as_deref())
            .chain(options.protected_index_dirs.iter().map(PathBuf::as_path)),
    )?;
    Ok(inputs)
}

/// Check all cache paths used by the local setup subprocess before export starts.
#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub fn preflight_native_export_setup(
    index: &Path,
    model_root: &Path,
    spec: &EmbeddingModelSpec,
    reuse: Option<&NativeReuseSource>,
    force: bool,
    adopt_legacy_pack: bool,
    external: &PackFileInventory,
) -> Result<PathBuf, EmbeddingError> {
    let options = SetupOptions {
        reuse_index_dir: reuse.map(|_| index.to_owned()),
        use_precomputed: UsePrecomputed::Never,
        force,
        adopt_legacy_pack,
        ..SetupOptions::default()
    };
    let mut protected = external.clone();
    protected.protect_index(index)?;
    protected.protect_models(model_root)?;
    protected.protect(&model_file_path(model_root, spec))?;
    let identity = current_native_corpus_identity()?;
    let pack_id = native_pack_id(spec, identity);
    let seed = if let Some(source) = reuse {
        let mut inputs = external.clone();
        inputs.protect_models(model_root)?;
        inputs.protect(&model_file_path(model_root, spec))?;
        let plan = plan_seed_install(source, index, spec, force, adopt_legacy_pack, &mut inputs)?
            .into_data();
        let catalog = catalog_selecting_pack(
            index,
            plan.catalog,
            spec,
            &source.manifest.pack_id,
            &plan.target,
        )?;
        let manifest = plan.target.join("manifest.json");
        protected.protect(&manifest)?;
        protected.protect_pack_data(&manifest, &source.manifest.corpora)?;
        Some(new!(ProjectedSeed {
            catalog,
            target: plan.target,
            source
        }))
    } else {
        None
    };
    for suffix in [
        "setup-report.json",
        "setup-report.json.br",
        "setup-report.json.br.tmp",
    ] {
        protected.refuse_overlap(&index.join(suffix))?;
    }
    let target = preflight_native_setup(
        index,
        model_root,
        spec,
        identity,
        &options,
        external,
        InstallPackReader::Current {
            identity: Some(identity),
            row_source: None,
        },
        seed.as_ref(),
    )?;
    if reuse.is_none() && !force {
        if let Some(root) = plan_install(
            index,
            spec,
            &pack_id,
            Some(identity),
            false,
            PackWork::Reuse,
            external,
        )?
        .into_data()
        .reusable
        {
            refuse_pack_copy_links(&root)?;
        }
    }
    Ok(target.expect("export setup always selects or builds a local pack"))
}

// The embedded corpora cannot change while this process runs. Hash them once.
#[requires(true)]
#[ensures(true)]
fn current_native_corpus_identity() -> Result<&'static NativeCorpusIdentity, EmbeddingError> {
    static IDENTITY: jbotci_process_table::ProcessTable<Result<NativeCorpusIdentity, String>> =
        jbotci_process_table::ProcessTable::new(|| {
            jbotci_cll::embedded_cll_site()
                .map(|site| {
                    native_corpus_identity(
                        jbotci_dictionary_data::english(),
                        cll_search_all_chunks(site),
                    )
                })
                .map_err(|error| error.to_string())
        });
    IDENTITY
        .as_ref()
        .map_err(|message| EmbeddingError::InvalidIndex {
            message: message.clone(),
        })
}

// Whole-pack identity is a test oracle for setup and explicit reuse, never a search gate.
#[cfg(test)]
#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn load_pack_for_identity(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    identity: &NativeCorpusIdentity,
) -> Result<(PathBuf, EmbeddingPackManifest), EmbeddingError> {
    let (pack_dir, manifest) = read_latest_pack_manifest(index_root, &spec.model_key)?;
    let expected_pack_id = deterministic_pack_id(
        &spec.input_format_version,
        &spec.model_revision,
        &spec.native_sha256,
        &identity.dictionary_fingerprint,
        &identity.cll_fingerprint,
    );
    validate_native_pack_manifest(
        &manifest,
        spec,
        &expected_pack_id,
        &identity.dictionary_fingerprint,
        identity.dictionary_rows,
        &identity.cll_fingerprint,
        identity.cll_rows,
        NativePackValidation::CurrentCorpus,
    )?;
    Ok((pack_dir, manifest))
}

#[invariant(::Absent => true)]
#[invariant(::Downloading => true)]
#[invariant(::VerifiedCurrent => true)]
#[invariant(::Stale => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CorpusAvailability {
    Absent,
    Downloading,
    VerifiedCurrent,
    Stale,
}

/// Warm each valid native search corpus before request accounting starts.
/// Each query still proves its own corpus, so an absent or stale peer does not
/// disable a valid corpus or the model.
#[requires(!model_key.is_empty())]
#[ensures(true)]
pub fn preload_native_search_corpora(
    index_root: &Path,
    model_key: &str,
) -> Result<(), EmbeddingError> {
    let spec = model_spec(model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
        model_key: model_key.to_owned(),
    })?;
    let identity = current_native_corpus_identity()?;
    let _dictionary =
        client_corpus::dictionary(index_root, &spec, identity).require_current(model_key);
    let _cll = client_corpus::cll(index_root, &spec, identity).require_current(model_key);
    Ok(())
}

#[requires(!model_key.is_empty())]
#[ensures(ret.as_ref().map_or(true, |states| states.len() == 2))]
pub fn corpus_availability(
    index_root: &Path,
    model_key: &str,
) -> Result<std::collections::BTreeMap<String, CorpusAvailability>, EmbeddingError> {
    let spec = model_spec(model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
        model_key: model_key.to_owned(),
    })?;
    let identity = current_native_corpus_identity()?;
    Ok(std::collections::BTreeMap::from([
        (
            VLACKU_CORPUS_ID.to_owned(),
            client_corpus::dictionary(index_root, &spec, identity).availability(),
        ),
        (
            CUKTA_CORPUS_ID.to_owned(),
            client_corpus::cll(index_root, &spec, identity).availability(),
        ),
    ]))
}

/// Read untrusted metadata for export or explicit reuse. Search requires the
/// selected corpus capability, which proves its identity and bytes separately.
#[requires(!model_key.is_empty())]
#[ensures(true)]
pub fn read_latest_pack_manifest(
    index_root: &Path,
    model_key: &str,
) -> Result<(PathBuf, EmbeddingPackManifest), EmbeddingError> {
    read_catalog_pack_manifest(index_root, model_key, |path| {
        read_json_file(path).map(|manifest| CachedPackManifest::Current { manifest })
    })?
    .ok_or_else(|| EmbeddingError::MissingCompatiblePack {
        model_key: model_key.to_owned(),
    })
}

// This is the manifest format before f59547a451 added `vector_space`.
// Serde still reads fields that the cache does not use.
#[invariant(*schema_version == 1)]
#[invariant(*dimensions > 0, "historical pack dimensions must be positive")]
#[invariant(element_type == "f32le", "historical pack element type must be f32le")]
#[invariant(*normalized, "historical pack vectors must be normalized")]
#[invariant(distance == "dot", "historical pack distance must be dot")]
#[invariant(corpora.iter().all(|corpus| corpus.dimensions == *dimensions), "historical corpus dimensions must match the pack")]
#[derive(Deserialize)]
struct HistoricalPackManifest {
    #[serde(default, rename = "model_sha256")]
    _model_sha256: Option<String>,
    #[serde(default, rename = "build_provenance")]
    _build_provenance: Option<NativeBuildProvenance>,
    #[serde(default, rename = "legacy_adoption")]
    _legacy_adoption: Option<LegacyPackAdoption>,
    #[serde(default, rename = "vector_parameters")]
    _vector_parameters: Option<NativeVectorParameters>,
    schema_version: u32,
    model_key: String,
    #[serde(rename = "model_revision")]
    _model_revision: String,
    pack_id: String,
    #[serde(rename = "input_format_version")]
    _input_format_version: String,
    #[serde(rename = "built_by")]
    _built_by: EmbeddingRuntime,
    dimensions: usize,
    element_type: String,
    normalized: bool,
    distance: String,
    #[serde(rename = "compatible_query_runtimes")]
    _compatible_query_runtimes: Vec<EmbeddingRuntime>,
    corpora: Vec<CorpusManifest>,
}

#[invariant(::Current { .. } => true)]
#[invariant(::Outdated { .. } => true)]
enum CachedPackManifest {
    Current {
        manifest: EmbeddingPackManifest,
    },
    Outdated {
        model_key: String,
        pack_id: String,
        corpora: Vec<CorpusManifest>,
    },
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
fn read_cached_pack_manifest(path: &Path) -> Result<CachedPackManifest, EmbeddingError> {
    let bytes = fs::read(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to read `{}`", path.display()),
        source,
    })?;
    let manifest = match serde_json::from_slice(&bytes) {
        Ok(manifest) => Ok(CachedPackManifest::Current { manifest }),
        Err(source)
            if source.is_data()
                && serde_json::from_slice::<HashMap<String, serde::de::IgnoredAny>>(&bytes)
                    .is_ok_and(|fields| !fields.contains_key("vector_space")) =>
        {
            // Decode the original bytes so Serde can still reject duplicate fields.
            serde_json::from_slice::<HistoricalPackManifest>(&bytes).map(|historical| {
                let data!(HistoricalPackManifest {
                    model_key,
                    pack_id,
                    corpora,
                    ..
                }) = historical.into_data();
                CachedPackManifest::Outdated {
                    model_key,
                    pack_id,
                    corpora,
                }
            })
        }
        Err(source) => Err(source),
    };
    manifest.map_err(|source| EmbeddingError::Json {
        context: format!("failed to parse `{}`", path.display()),
        source,
    })
}

#[requires(!model_key.is_empty())]
#[ensures(ret.as_ref().ok().and_then(Option::as_ref).is_none_or(|(path, _)| !path.as_os_str().is_empty()))]
#[expensive_ensures(ret.as_ref().ok().and_then(Option::as_ref).is_none_or(|(_, manifest)| manifest.model_key == model_key))]
fn read_catalog_pack_manifest(
    index_root: &Path,
    model_key: &str,
    read_manifest: impl FnOnce(&Path) -> Result<CachedPackManifest, EmbeddingError>,
) -> Result<Option<(PathBuf, EmbeddingPackManifest)>, EmbeddingError> {
    let catalog = read_index_catalog(index_root)?;
    let Some(model) = catalog
        .models
        .iter()
        .find(|model| model.model_key == model_key)
    else {
        return Ok(None);
    };
    let path = catalog_manifest_path(index_root, model)?;
    require_index_file(&path, "embedding pack manifest")?;
    let manifest =
        read_identified_pack_manifest(&path, model_key, &model.latest_pack_id, read_manifest)?;
    Ok(manifest.map(|manifest| {
        (
            path.parent().expect("manifest has a parent").to_owned(),
            manifest,
        )
    }))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.ends_with("manifest.json") && path.parent().is_some()) || ret.is_err())]
fn catalog_manifest_path(
    index_root: &Path,
    model: &EmbeddingCatalogModel,
) -> Result<PathBuf, EmbeddingError> {
    let manifest_url = index_root
        .join(INDEX_BASE_VERSION)
        .join(safe_pack_relative_path(&model.manifest_url)?);
    let pack_dir = manifest_url
        .parent()
        .ok_or_else(|| EmbeddingError::InvalidIndex {
            message: format!("manifest URL `{}` has no parent", model.manifest_url),
        })?;
    Ok(pack_dir.join("manifest.json"))
}

#[requires(!path.as_os_str().is_empty())]
#[expensive_ensures(ret.as_ref().ok().and_then(Option::as_ref).is_none_or(|manifest| manifest.model_key == model_key && manifest.pack_id == pack_id))]
fn read_identified_pack_manifest(
    path: &Path,
    model_key: &str,
    pack_id: &str,
    read_manifest: impl FnOnce(&Path) -> Result<CachedPackManifest, EmbeddingError>,
) -> Result<Option<EmbeddingPackManifest>, EmbeddingError> {
    let decoded = read_manifest(path)?;
    let (manifest_model_key, manifest_pack_id) = match &decoded {
        CachedPackManifest::Current { manifest } => (&manifest.model_key, &manifest.pack_id),
        CachedPackManifest::Outdated {
            model_key, pack_id, ..
        } => (model_key, pack_id),
    };
    if manifest_model_key != model_key || manifest_pack_id != pack_id {
        return Err(EmbeddingError::InvalidIndex {
            message: "embedding catalog and manifest identity differ".to_owned(),
        });
    }
    Ok(match decoded {
        CachedPackManifest::Current { manifest } => Some(manifest),
        CachedPackManifest::Outdated { .. } => None,
    })
}

#[requires(!path.as_os_str().is_empty())]
#[ensures(true)]
fn read_cached_manifest_if_present(
    path: &Path,
    model_key: &str,
    pack_id: &str,
) -> Result<Option<EmbeddingPackManifest>, EmbeddingError> {
    match fs::symlink_metadata(path) {
        Ok(_) => read_identified_pack_manifest(path, model_key, pack_id, read_cached_pack_manifest),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(EmbeddingError::Io {
            context: format!("failed to inspect `{}`", path.display()),
            source,
        }),
    }
}

#[requires(spec.dimensions > 0 && !pack_id.is_empty())]
#[ensures(true)]
fn require_staged_remote_pack(
    directory: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    identity: &NativeCorpusIdentity,
) -> Result<(), EmbeddingError> {
    let manifest_path = directory.join("manifest.json");
    let Some(manifest) = read_cached_manifest_if_present(&manifest_path, &spec.model_key, pack_id)?
    else {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "staged remote embedding pack manifest for `{}` is missing",
                spec.model_key
            ),
        });
    };
    validate_native_pack_manifest_with_advice(
        &manifest,
        spec,
        pack_id,
        &identity.dictionary_fingerprint,
        identity.dictionary_rows,
        &identity.cll_fingerprint,
        identity.cll_rows,
        NativePackValidation::CurrentCorpus,
        false,
    )?;
    validate_pack_files_with_advice(directory, &manifest, false)
}

#[requires(path.parent().is_some())]
#[requires(spec.dimensions > 0)]
#[ensures(ret.as_ref().ok().and_then(Option::as_ref).is_none_or(|manifest| manifest.dimensions == spec.dimensions))]
fn read_validated_cached_pack(
    path: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    identity: Option<&NativeCorpusIdentity>,
) -> Result<Option<EmbeddingPackManifest>, EmbeddingError> {
    let Some(manifest) = read_cached_manifest_if_present(path, &spec.model_key, pack_id)? else {
        return Ok(None);
    };
    validate_current_pack_identity(&manifest, spec, pack_id, identity)?;
    validate_pack_files(path.parent().expect("manifest has a parent"), &manifest)?;
    Ok(Some(manifest))
}

#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn validate_current_pack_identity(
    manifest: &EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    identity: Option<&NativeCorpusIdentity>,
) -> Result<(), EmbeddingError> {
    if let Some(identity) = identity {
        validate_native_pack_manifest(
            manifest,
            spec,
            pack_id,
            &identity.dictionary_fingerprint,
            identity.dictionary_rows,
            &identity.cll_fingerprint,
            identity.cll_rows,
            NativePackValidation::CurrentCorpus,
        )
    } else {
        validate_native_model_manifest(manifest, spec, NativePackValidation::CurrentCorpus)
    }
}

#[cfg(test)]
#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
fn validate_cached_pack_destination(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    force: bool,
) -> Result<(), EmbeddingError> {
    plan_install(
        index_root,
        spec,
        pack_id,
        None,
        force,
        PackWork::Download,
        &PackFileInventory::default(),
    )?;
    Ok(())
}

#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub fn remove_cached_embedding_index(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
) -> Result<(), EmbeddingError> {
    remove_cached_embedding_setup(index_root, None, spec)
}

#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub fn remove_cached_embedding_setup(
    index_root: &Path,
    model_root: Option<&Path>,
    spec: &EmbeddingModelSpec,
) -> Result<(), EmbeddingError> {
    let mut catalog = read_index_catalog(index_root)?;
    let packs_root = model_packs_root(index_root, &spec.model_key);
    let model_dir = packs_root
        .parent()
        .expect("pack directory has a model directory");
    let mut protected = PackFileInventory::default();
    let catalog_file = catalog_path(index_root)?;
    for entry in catalog
        .models
        .iter()
        .filter(|entry| entry.model_key != spec.model_key)
    {
        protected.protect_manifest(&catalog_manifest_path(index_root, entry)?)?;
    }
    if let Some(model_root) = model_root {
        protected.protect_other_models(model_root, spec)?;
    }
    protected.refuse_catalog_write(&catalog_file)?;
    for path in catalog_write_paths(&catalog_file)? {
        protected.protect(&path)?;
    }
    protected.refuse_overlap(model_dir)?;
    if let Some(model_root) = model_root {
        let model = model_file_path(model_root, spec);
        protected.refuse_overlap(&model)?;
        protected.refuse_overlap(&sibling_path_with_suffix(&model, FileSuffix::Download)?)?;
    }
    unselect_model(index_root, &mut catalog, &spec.model_key)?;
    remove_dir_all_if_exists(model_dir)?;
    if let Some(model_root) = model_root {
        remove_cached_embedding_model(model_root, spec)?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn unselect_model(
    index: &Path,
    catalog: &mut EmbeddingCatalog,
    model_key: &str,
) -> Result<(), EmbeddingError> {
    let old_count = catalog.models.len();
    catalog.models.retain(|model| model.model_key != model_key);
    if catalog.models.len() != old_count {
        write_catalog_file(&catalog_path(index)?, catalog)?;
    }
    Ok(())
}

/// A source whose metadata and stored rows passed the native reuse checks.
#[invariant(!pack_dir.as_os_str().is_empty() && manifest.dimensions > 0)]
#[expensive_invariant(rows.dictionary.rows_by_input_hash.values().chain(rows.cll.rows_by_input_hash.values()).all(|vector| vector.len() == manifest.dimensions && vector.iter().all(|value| value.is_finite())))]
#[derive(Debug)]
pub struct NativeReuseSource {
    pub pack_dir: PathBuf,
    index_root: PathBuf,
    pub manifest: EmbeddingPackManifest,
    rows: ReusablePackRows,
}

impl NativeReuseSource {
    #[requires(true)]
    #[ensures(true)]
    fn protect_inputs(&self, inventory: &mut PackFileInventory) -> Result<(), EmbeddingError> {
        inventory.protect_index(&self.index_root)?;
        let path = self.pack_dir.join("manifest.json");
        inventory.protect(&path)?;
        inventory.protect_pack_data(&path, &self.manifest.corpora)
    }

    #[requires(true)]
    #[ensures(true)]
    fn protect_if_separate(
        &self,
        destination: &Path,
        inventory: &mut PackFileInventory,
    ) -> Result<(), EmbeddingError> {
        if !pack_inventory::same_root(destination, &self.index_root)? {
            self.protect_inputs(inventory)?;
        }
        Ok(())
    }
}

/// Validate an explicit reuse source without requiring its corpus to match today's corpus.
/// Model bytes identify the vector function. Legacy packs require runtime attestation.
#[requires(spec.dimensions > 0)]
#[ensures(ret.as_ref().is_ok_and(|source| source.manifest.dimensions == spec.dimensions) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|source| source.manifest.model_key == spec.model_key) || ret.is_err())]
pub fn validate_native_reuse_source(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
) -> Result<NativeReuseSource, EmbeddingError> {
    validate_native_reuse_source_with_adoption(index_root, spec, false)
}

#[requires(spec.dimensions > 0)]
#[ensures(true)]
pub fn validate_native_reuse_source_with_adoption(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    adopt_legacy_pack: bool,
) -> Result<NativeReuseSource, EmbeddingError> {
    let (pack_dir, manifest) = read_latest_pack_manifest(index_root, &spec.model_key)?;
    validate_native_reuse_pack(index_root, pack_dir, manifest, spec, adopt_legacy_pack)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|purpose| *purpose != NativePackValidation::CurrentCorpus) || ret.is_err())]
fn native_reuse_validation(
    manifest: &EmbeddingPackManifest,
    adopt_legacy_pack: bool,
) -> Result<NativePackValidation, EmbeddingError> {
    if manifest.model_sha256.is_some() && manifest.vector_parameters.is_some() {
        Ok(NativePackValidation::ReusableRows)
    } else if adopt_legacy_pack {
        Ok(NativePackValidation::LegacyRows)
    } else {
        Err(EmbeddingError::InvalidIndex {
            message: "legacy pack requires --adopt-legacy-pack".to_owned(),
        })
    }
}

#[requires(!pack_dir.as_os_str().is_empty())]
#[requires(spec.dimensions > 0)]
#[ensures(ret.as_ref().is_ok_and(|source| source.manifest.dimensions == spec.dimensions) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|source| source.manifest.model_key == spec.model_key) || ret.is_err())]
fn validate_native_reuse_pack(
    index_root: &Path,
    pack_dir: PathBuf,
    manifest: EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    adopt_legacy_pack: bool,
) -> Result<NativeReuseSource, EmbeddingError> {
    if safe_pack_relative_path(&manifest.pack_id)?
        .components()
        .count()
        != 1
        || manifest.corpora.len() != 2
        || manifest.corpora[0].corpus_id == manifest.corpora[1].corpus_id
    {
        return Err(EmbeddingError::InvalidIndex {
            message: "reuse pack must have a single pack id and two distinct corpora".to_owned(),
        });
    }
    let dictionary = manifest_corpus(&manifest, VLACKU_CORPUS_ID)?;
    let cll = manifest_corpus(&manifest, CUKTA_CORPUS_ID)?;
    // Exact row hashes identify inputs independently of export format versions.
    let purpose = native_reuse_validation(&manifest, adopt_legacy_pack)?;
    validate_native_pack_manifest(
        &manifest,
        spec,
        &manifest.pack_id,
        &dictionary.fingerprint,
        dictionary.row_count,
        &cll.fingerprint,
        cll.row_count,
        purpose,
    )?;
    // This helper checks path safety. The row loaders below check file hashes.
    native_pack_remote_paths(&manifest)?;
    let dictionary = load_reusable_corpus_rows::<DictionaryEmbeddingItem, _>(
        &pack_dir,
        dictionary,
        spec.dimensions,
        |item| item.input_hash.as_str(),
    )?;
    let cll = load_reusable_corpus_rows::<CllEmbeddingItem, _>(
        &pack_dir,
        cll,
        spec.dimensions,
        |item| item.input_hash.as_str(),
    )?;
    for (hash, vector) in &dictionary.rows_by_input_hash {
        if let Some(other) = cll.rows_by_input_hash.get(hash)
            && vector
                .iter()
                .map(|value| value.to_bits())
                .ne(other.iter().map(|value| value.to_bits()))
        {
            return Err(EmbeddingError::InvalidIndex {
                message: "reuse pack contains conflicting vectors across corpora".to_owned(),
            });
        }
    }
    Ok(new!(NativeReuseSource {
        pack_dir,
        index_root: index_root.to_owned(),
        manifest,
        rows: ReusablePackRows { dictionary, cll }
    }))
}

#[requires(spec.dimensions > 0)]
#[ensures(true)]
fn load_reusable_native_source(
    index_root: &Path,
    spec: &EmbeddingModelSpec,
) -> Result<Option<NativeReuseSource>, EmbeddingError> {
    let catalog = read_index_catalog(index_root)?;
    let Some(model) = catalog
        .models
        .iter()
        .find(|model| model.model_key == spec.model_key)
    else {
        return Ok(None);
    };
    let path = catalog_manifest_path(index_root, model)?;
    read_cached_native_reuse_pack(index_root, &path, spec, &model.latest_pack_id, false)
}

#[requires(path.parent().is_some() && spec.dimensions > 0)]
#[ensures(true)]
fn read_cached_native_reuse_pack(
    index_root: &Path,
    path: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    adopt_legacy_pack: bool,
) -> Result<Option<NativeReuseSource>, EmbeddingError> {
    let manifest = read_cached_manifest_if_present(path, &spec.model_key, pack_id)?;
    manifest
        .map(|manifest| {
            let pack_dir = path.parent().expect("manifest has a parent").to_owned();
            validate_native_reuse_pack(index_root, pack_dir, manifest, spec, adopt_legacy_pack)
        })
        .transpose()
}

#[requires(dimensions > 0)]
#[ensures(true)]
fn load_reusable_corpus_rows<T, F>(
    pack_dir: &Path,
    corpus: &CorpusManifest,
    dimensions: usize,
    input_hash: F,
) -> Result<ReusableVectorRows, EmbeddingError>
where
    T: DeserializeOwned,
    F: Fn(&T) -> &str,
{
    let items_path = pack_dir.join(&corpus.items_url);
    if sha256_hex_file(&items_path)? != corpus.items_sha256 {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "reuse items file `{}` SHA-256 mismatch",
                items_path.display()
            ),
        });
    }
    let items: Vec<T> = read_json_file(&items_path)?;
    if items.len() != corpus.row_count {
        return Err(EmbeddingError::InvalidIndex {
            message: "reuse item count does not match corpus row count".to_owned(),
        });
    }
    let values = read_vector_shards(pack_dir, corpus, dimensions)?;
    let mut rows_by_input_hash: HashMap<String, Vec<f32>> = HashMap::new();
    for (row_index, item) in items.iter().enumerate() {
        let hash = input_hash(item);
        if jbotci_hex::decode_hex_array::<32>(hash.as_bytes(), jbotci_hex::HexAlphabet::Lower)
            .is_err()
        {
            return Err(EmbeddingError::InvalidIndex {
                message: "reuse row must have a lowercase SHA-256 input hash".to_owned(),
            });
        }
        let start = row_index * dimensions;
        let end = start + dimensions;
        if let Some(previous) = rows_by_input_hash.get(hash) {
            if previous
                .iter()
                .map(|value| value.to_bits())
                .ne(values[start..end].iter().map(|value| value.to_bits()))
            {
                return Err(EmbeddingError::InvalidIndex {
                    message: "reuse pack contains conflicting vectors for one input hash"
                        .to_owned(),
                });
            }
        } else {
            rows_by_input_hash.insert(hash.to_owned(), values[start..end].to_vec());
        }
    }
    Ok(ReusableVectorRows { rows_by_input_hash })
}

#[requires(true)]
#[ensures(true)]
fn dictionary_corpus_cache()
-> &'static Mutex<HashMap<LoadedCorpusCacheKey, Arc<LoadedCorpus<DictionaryEmbeddingItem>>>> {
    &*DICTIONARY_CORPUS_CACHE
}

#[requires(true)]
#[ensures(true)]
fn cll_corpus_cache()
-> &'static Mutex<HashMap<LoadedCorpusCacheKey, Arc<LoadedCorpus<CllEmbeddingItem>>>> {
    &*CLL_CORPUS_CACHE
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|corpus| corpus.dimensions == manifest.dimensions) || ret.is_err())]
fn load_cached_corpus<T>(
    cache: &Mutex<HashMap<LoadedCorpusCacheKey, Arc<LoadedCorpus<T>>>>,
    pack_dir: &Path,
    manifest: &EmbeddingPackManifest,
    corpus: &CorpusManifest,
) -> Result<Arc<LoadedCorpus<T>>, EmbeddingError>
where
    T: DeserializeOwned,
{
    let key = loaded_corpus_cache_key(pack_dir, manifest, corpus);
    if let Some(cached) = cache
        .lock()
        .map_err(|_| EmbeddingError::InvalidIndex {
            message: "embedding corpus cache lock is poisoned".to_owned(),
        })?
        .get(&key)
        .cloned()
    {
        return Ok(cached);
    }

    let loaded = Arc::new(load_corpus_from_disk(
        pack_dir,
        corpus,
        manifest.dimensions,
    )?);
    let mut cache = cache.lock().map_err(|_| EmbeddingError::InvalidIndex {
        message: "embedding corpus cache lock is poisoned".to_owned(),
    })?;
    Ok(Arc::clone(
        cache.entry(key).or_insert_with(|| Arc::clone(&loaded)),
    ))
}

#[requires(true)]
#[ensures(ret.dimensions == manifest.dimensions)]
fn loaded_corpus_cache_key(
    pack_dir: &Path,
    manifest: &EmbeddingPackManifest,
    corpus: &CorpusManifest,
) -> LoadedCorpusCacheKey {
    LoadedCorpusCacheKey {
        pack_dir: pack_dir.to_owned(),
        model_key: manifest.model_key.clone(),
        pack_id: manifest.pack_id.clone(),
        corpus_id: corpus.corpus_id.clone(),
        items_sha256: corpus.items_sha256.clone(),
        vector_shards_hash: vector_shard_manifest_fingerprint(&corpus.shards),
        row_count: corpus.row_count,
        dimensions: manifest.dimensions,
    }
}

#[requires(true)]
#[ensures(ret.len() == 64)]
fn vector_shard_manifest_fingerprint(shards: &[VectorShardManifest]) -> String {
    let mut hasher = Sha256::new();
    for shard in shards {
        hasher.update(shard.url.as_bytes());
        hasher.update([0]);
        hasher.update(shard.byte_len.to_le_bytes());
        hasher.update([0]);
        hasher.update(shard.sha256.as_bytes());
        hasher.update([0]);
    }
    base16ct::lower::encode_string(&hasher.finalize())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|corpus| corpus.dimensions == dimensions) || ret.is_err())]
fn load_corpus_from_disk<T>(
    pack_dir: &Path,
    corpus: &CorpusManifest,
    dimensions: usize,
) -> Result<LoadedCorpus<T>, EmbeddingError>
where
    T: DeserializeOwned,
{
    let items = read_corpus_items(pack_dir, corpus)?;
    let values = read_vector_shards(pack_dir, corpus, dimensions)?;
    Ok(new!(LoadedCorpus {
        items: items,
        values: values,
        row_count: corpus.row_count,
        dimensions: dimensions,
    }))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|items| items.len() == corpus.row_count) || ret.is_err())]
fn read_corpus_items<T: DeserializeOwned>(
    pack_dir: &Path,
    corpus: &CorpusManifest,
) -> Result<Vec<T>, EmbeddingError> {
    let items_path = pack_dir.join(&corpus.items_url);
    validate_corpus_items_file(&items_path, corpus)?;
    let items: Vec<T> = read_json_file(&items_path)?;
    if items.len() != corpus.row_count {
        return Err(EmbeddingError::InvalidIndex {
            message: format!(
                "items file `{}` has {} rows, expected {}",
                items_path.display(),
                items.len(),
                corpus.row_count
            ),
        });
    }
    Ok(items)
}

#[requires(true)]
#[ensures(true)]
fn validate_corpus_items_file(path: &Path, corpus: &CorpusManifest) -> Result<(), EmbeddingError> {
    require_index_file(path, "embedding corpus items file")?;
    if sha256_hex_file(path)? != corpus.items_sha256 {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("items file `{}` SHA-256 mismatch", path.display()),
        });
    }
    Ok(())
}

#[requires(dimensions > 0)]
#[ensures(ret.as_ref().is_ok_and(|values| values.len() == dimensions) || ret.is_err())]
fn embed_query_for_dimensions<B: EmbeddingBackend>(
    backend: &mut B,
    query: &str,
    dimensions: usize,
) -> Result<Vec<f32>, EmbeddingError> {
    embed_for_dimensions(backend, &build_retrieval_query_input(query), dimensions)
}

#[requires(dimensions > 0)]
#[requires(!input.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|values| values.len() == dimensions) || ret.is_err())]
fn embed_for_dimensions<B: EmbeddingBackend>(
    backend: &mut B,
    input: &str,
    dimensions: usize,
) -> Result<Vec<f32>, EmbeddingError> {
    let actual = backend.dimensions()?;
    if actual != dimensions {
        return Err(EmbeddingError::DimensionMismatch {
            expected: dimensions,
            actual,
        });
    }
    let mut values = backend.embed(input)?.values;
    normalize_vector(&mut values, dimensions)?;
    Ok(values)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= count.max(1)) || ret.is_err())]
pub fn semantic_vlacku_hits<B: EmbeddingBackend>(
    backend: &mut B,
    query: &str,
    count: usize,
    index_root: &Path,
    model_key: &str,
) -> Result<Vec<DictionarySemanticHit>, EmbeddingError> {
    semantic_vlacku_hits_filtered(backend, query, count, index_root, model_key, |_| true)
}

/// Ranked dictionary entries for `query` among the entries `entry_allowed`
/// accepts. Filtering happens while ranking, so a caller with word-type or
/// vote filters gets `count` matching hits from a bounded top-k instead of
/// ranking the whole dictionary into memory and filtering afterwards.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= count.max(1)) || ret.is_err())]
pub fn semantic_vlacku_hits_filtered<B, F>(
    backend: &mut B,
    query: &str,
    count: usize,
    index_root: &Path,
    model_key: &str,
    entry_allowed: F,
) -> Result<Vec<DictionarySemanticHit>, EmbeddingError>
where
    B: EmbeddingBackend,
    F: FnMut(usize) -> bool,
{
    let spec = model_spec(model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
        model_key: model_key.to_owned(),
    })?;
    semantic_vlacku_hits_with_identity(
        backend,
        query,
        count,
        index_root,
        &spec,
        current_native_corpus_identity()?,
        entry_allowed,
    )
}

/// Copy only the requested window after ranking eligible entries.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= count.max(1)) || ret.is_err())]
pub fn semantic_vlacku_hits_window_filtered<B, F>(
    backend: &mut B,
    query: &str,
    skip: usize,
    count: usize,
    index_root: &Path,
    model_key: &str,
    entry_allowed: F,
) -> Result<Vec<DictionarySemanticHit>, EmbeddingError>
where
    B: EmbeddingBackend,
    F: FnMut(usize) -> bool,
{
    let spec = model_spec(model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
        model_key: model_key.to_owned(),
    })?;
    semantic_vlacku_hits_window_filtered_with_identity(
        backend,
        query,
        skip,
        count,
        index_root,
        &spec,
        current_native_corpus_identity()?,
        entry_allowed,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= count.max(1)) || ret.is_err())]
fn semantic_vlacku_hits_with_identity<B, F>(
    backend: &mut B,
    query: &str,
    count: usize,
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    identity: &NativeCorpusIdentity,
    entry_allowed: F,
) -> Result<Vec<DictionarySemanticHit>, EmbeddingError>
where
    B: EmbeddingBackend,
    F: FnMut(usize) -> bool,
{
    semantic_vlacku_hits_window_filtered_with_identity(
        backend,
        query,
        0,
        count,
        index_root,
        spec,
        identity,
        entry_allowed,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|hits| hits.len() <= count.max(1)) || ret.is_err())]
fn semantic_vlacku_hits_window_filtered_with_identity<B, F>(
    backend: &mut B,
    query: &str,
    skip: usize,
    count: usize,
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    identity: &NativeCorpusIdentity,
    mut entry_allowed: F,
) -> Result<Vec<DictionarySemanticHit>, EmbeddingError>
where
    B: EmbeddingBackend,
    F: FnMut(usize) -> bool,
{
    let loaded =
        client_corpus::dictionary(index_root, spec, identity).require_current(&spec.model_key)?;
    let query_embedding = embed_query_for_dimensions(backend, query, loaded.dimensions)?;
    let items = &loaded.items;
    let hits = top_vector_hits_by_row(
        &loaded.values,
        loaded.dimensions,
        &query_embedding,
        loaded.row_count,
        skip.saturating_add(count.max(1)),
        |row_index| {
            items
                .get(row_index)
                .is_some_and(|item| entry_allowed(item.entry_index))
        },
    )?;
    Ok(hits
        .into_iter()
        .skip(skip)
        .take(count.max(1))
        .filter_map(|hit| {
            let item = items.get(hit.row_index)?;
            Some(DictionarySemanticHit {
                entry_index: item.entry_index,
                score: hit.score,
            })
        })
        .collect())
}

#[requires(true)]
#[ensures(true)]
pub fn semantic_cukta_output<B: EmbeddingBackend>(
    backend: &mut B,
    chunks: &[CllSearchChunk],
    query: &str,
    window: CuktaSearchWindow,
    targets: CuktaTargetFilter,
    index_root: &Path,
    model_key: &str,
) -> Result<CuktaSearchOutput, EmbeddingError> {
    let spec = model_spec(model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
        model_key: model_key.to_owned(),
    })?;
    let current = current_native_corpus_identity()?;
    let site = jbotci_cll::embedded_cll_site().map_err(|error| EmbeddingError::InvalidIndex {
        message: error.to_string(),
    })?;
    let supplied;
    let identity = if std::ptr::eq(chunks, cll_search_all_chunks(site)) {
        current
    } else {
        supplied = new!(NativeCorpusIdentity {
            dictionary_fingerprint: current.dictionary_fingerprint.clone(),
            dictionary_rows: current.dictionary_rows,
            cll_fingerprint: cll_fingerprint(chunks),
            cll_rows: chunks.len(),
        });
        &supplied
    };
    semantic_cukta_output_with_identity(
        backend, chunks, query, window, targets, index_root, &spec, identity,
    )
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
fn semantic_cukta_output_with_identity<B: EmbeddingBackend>(
    backend: &mut B,
    chunks: &[CllSearchChunk],
    query: &str,
    window: CuktaSearchWindow,
    targets: CuktaTargetFilter,
    index_root: &Path,
    spec: &EmbeddingModelSpec,
    identity: &NativeCorpusIdentity,
) -> Result<CuktaSearchOutput, EmbeddingError> {
    let count = window.count;
    if !targets.sections && !targets.paragraphs && !targets.examples {
        return Ok(CuktaSearchOutput {
            mode: CuktaSearchMode::Meaning,
            query: query.to_owned(),
            count,
            matches: Vec::new(),
            message: Some("Select at least one search target.".to_owned()),
            has_more: false,
        });
    }
    let loaded = client_corpus::cll(index_root, spec, identity).require_current(&spec.model_key)?;
    let query_embedding = embed_query_for_dimensions(backend, query, loaded.dimensions)?;
    // The ranking has to reach the end of the window, and one further to
    // know whether anything follows it. What is ranked is a row and a score;
    // the book's text is copied below, for the window alone.
    let hit_limit = window
        .skip
        .saturating_add(count)
        .saturating_add(1)
        .min(loaded.row_count);
    let hits = top_vector_hits_by_row(
        &loaded.values,
        loaded.dimensions,
        &query_embedding,
        loaded.row_count,
        hit_limit,
        |row_index| {
            loaded
                .items
                .get(row_index)
                .and_then(|item| chunks.get(item.chunk_index))
                .is_some_and(|chunk| chunk_allowed(chunk, targets))
        },
    )?;
    let mut matches = Vec::new();
    // Where in the whole ranking this hit sits, so a match names its place in
    // the results rather than its place on the page.
    let mut ranked = 0usize;
    let mut has_more = false;
    for hit in hits {
        let Some(item) = loaded.items.get(hit.row_index) else {
            continue;
        };
        let Some(chunk) = chunks.get(item.chunk_index) else {
            continue;
        };
        if !chunk_allowed(chunk, targets) {
            continue;
        }
        ranked += 1;
        if ranked <= window.skip {
            continue;
        }
        if matches.len() == count {
            has_more = true;
            break;
        }
        matches.push(CllSearchMatch {
            chunk_index: item.chunk_index,
            rank: ranked,
            similarity: Some(hit.score),
            chunk: chunk.clone(),
        });
    }
    let message = matches.is_empty().then(|| "No matches found.".to_owned());
    Ok(CuktaSearchOutput {
        mode: CuktaSearchMode::Meaning,
        query: query.to_owned(),
        count,
        matches,
        message,
        has_more,
    })
}

#[requires(true)]
#[ensures(true)]
fn chunk_allowed(chunk: &CllSearchChunk, targets: CuktaTargetFilter) -> bool {
    match chunk.kind {
        jbotci_cll::CllSearchChunkKind::Section => targets.sections,
        jbotci_cll::CllSearchChunkKind::Paragraph => targets.paragraphs,
        jbotci_cll::CllSearchChunkKind::Example => targets.examples,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|corpus| corpus.corpus_id == corpus_id) || ret.is_err())]
fn manifest_corpus<'a>(
    manifest: &'a EmbeddingPackManifest,
    corpus_id: &str,
) -> Result<&'a CorpusManifest, EmbeddingError> {
    manifest
        .corpora
        .iter()
        .find(|corpus| corpus.corpus_id == corpus_id)
        .ok_or_else(|| EmbeddingError::InvalidIndex {
            message: format!("manifest is missing corpus `{corpus_id}`"),
        })
}

#[requires(true)]
#[ensures(true)]
pub fn setup_embeddings_with_backend<B: EmbeddingBackend>(
    backend: &mut B,
    options: &SetupOptions,
) -> Result<SetupReport, EmbeddingError> {
    let mut progress = |_| {};
    setup_embeddings_with_backend_and_progress(backend, options, &mut progress)
}

#[requires(true)]
#[ensures(true)]
pub fn setup_embeddings_with_backend_and_progress<B: EmbeddingBackend>(
    backend: &mut B,
    options: &SetupOptions,
    progress: &mut SetupProgressCallback<'_>,
) -> Result<SetupReport, EmbeddingError> {
    if options.skip_validation {
        return Err(EmbeddingError::SkipValidationRequiresPrecomputed);
    }
    let spec = model_spec(&options.model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
        model_key: options.model_key.clone(),
    })?;
    let index_root = options
        .index_dir
        .clone()
        .map(Ok)
        .unwrap_or_else(default_index_root)?;
    let dictionary = jbotci_dictionary_data::english();
    let cll_site =
        jbotci_cll::embedded_cll_site().map_err(|error| EmbeddingError::InvalidIndex {
            message: error.to_string(),
        })?;
    let source = options
        .reuse_index_dir
        .as_ref()
        .map(|root| {
            validate_native_reuse_source_with_adoption(root, &spec, options.adopt_legacy_pack)
        })
        .transpose()?;
    let rebuild = source.is_some();
    let inputs = setup_index_inputs(&index_root, options)?;
    build_native_pack(
        backend,
        dictionary,
        cll_search_all_chunks(cll_site),
        &index_root,
        &spec,
        options.force,
        source,
        rebuild,
        inputs,
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{contract_trait, ensures, requires};
    use std::collections::BTreeMap;

    #[derive(Debug)]
    #[invariant(true)]
    pub(super) struct FakeBackend {
        pub(super) dimensions: usize,
        pub(super) calls: usize,
    }

    #[derive(Debug)]
    #[invariant(true)]
    struct ContentHashBackend {
        calls: usize,
    }

    #[contract_trait]
    impl EmbeddingBackend for ContentHashBackend {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|dimensions| *dimensions == 4))]
        fn dimensions(&self) -> Result<usize, EmbeddingError> {
            Ok(4)
        }

        #[requires(!input.is_empty())]
        #[ensures(ret.as_ref().is_ok_and(|embedding| embedding.values.len() == 4))]
        fn embed(&mut self, input: &str) -> Result<QueryEmbedding, EmbeddingError> {
            self.calls += 1;
            // All inputs share a prefix. Hash the full text so a wrong row
            // mapping cannot hide behind identical vectors in this test.
            let digest = Sha256::digest(input.as_bytes());
            let values = digest[..4]
                .iter()
                .map(|value| f32::from(*value) + 1.0)
                .collect();
            Ok(QueryEmbedding { values })
        }
    }

    #[derive(Debug)]
    #[invariant(true)]
    struct FailingBackend {
        dimensions: usize,
        calls: usize,
        fail_after: usize,
    }

    #[invariant(
        cursor.borrow().position() <= cursor.borrow().get_ref().len() as u64,
        "scripted reader cursor must stay within its input"
    )]
    #[derive(Debug)]
    struct ScriptedReader {
        cursor: std::cell::RefCell<std::io::Cursor<Vec<u8>>>,
        steps: std::cell::RefCell<
            std::collections::VecDeque<Result<NonZeroUsize, std::io::ErrorKind>>,
        >,
    }

    impl Read for ScriptedReader {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|read| *read <= buffer.len()) || ret.is_err())]
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if buffer.is_empty() {
                return Ok(0);
            }
            let Some(step) = self.steps.borrow_mut().pop_front() else {
                return Ok(0);
            };
            match step {
                Ok(count) => {
                    let count = count.get();
                    let read_limit = count.min(buffer.len());
                    let mut cursor = self.cursor.borrow_mut();
                    let read = cursor.read(&mut buffer[..read_limit])?;
                    if read < count && cursor.position() < cursor.get_ref().len() as u64 {
                        self.steps
                            .borrow_mut()
                            .push_front(Ok(NonZeroUsize::new(count - read)
                                .expect("remaining scripted read count is nonzero")));
                    }
                    Ok(read)
                }
                Err(kind) => Err(std::io::Error::new(kind, "scripted read failure")),
            }
        }
    }

    #[invariant(true)]
    struct CheckpointFailureBackend {
        inner: FakeBackend,
        checkpoint_temp: PathBuf,
    }

    #[contract_trait]
    impl EmbeddingBackend for CheckpointFailureBackend {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|dimensions| *dimensions > 0) || ret.is_err())]
        fn dimensions(&self) -> Result<usize, EmbeddingError> {
            self.inner.dimensions()
        }

        #[requires(!input.is_empty())]
        #[ensures(ret.as_ref().is_ok_and(|embedding| embedding.values.len() == self.inner.dimensions) || ret.is_err())]
        fn embed(&mut self, input: &str) -> Result<QueryEmbedding, EmbeddingError> {
            let embedding = self.inner.embed(input)?;
            if self.inner.calls == 2 * NATIVE_VECTOR_CHUNK_ROWS {
                // The next chunk write succeeds, but its checkpoint cannot be
                // replaced. This leaves the same state as an interrupted save.
                fs::create_dir(&self.checkpoint_temp).unwrap();
            }
            Ok(embedding)
        }
    }

    #[requires(dimensions > 0)]
    #[requires(!input.is_empty())]
    #[ensures(ret.len() == dimensions)]
    fn fake_embedding_values(input: &str, dimensions: usize) -> Vec<f32> {
        let mut values = (0..dimensions)
            .map(|index| {
                let byte = input.as_bytes()[index % input.len()];
                f32::from(byte) + index as f32
            })
            .collect::<Vec<_>>();
        normalize_vector(&mut values, dimensions).unwrap();
        values
    }

    #[contract_trait]
    impl EmbeddingBackend for FakeBackend {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|dimensions| *dimensions > 0) || ret.is_err())]
        fn dimensions(&self) -> Result<usize, EmbeddingError> {
            Ok(self.dimensions)
        }

        #[requires(!input.is_empty())]
        #[ensures(ret.as_ref().is_ok_and(|embedding| embedding.values.len() == self.dimensions) || ret.is_err())]
        fn embed(&mut self, input: &str) -> Result<QueryEmbedding, EmbeddingError> {
            self.calls += 1;
            let values = fake_embedding_values(input, self.dimensions);
            Ok(QueryEmbedding { values })
        }
    }

    #[contract_trait]
    impl EmbeddingBackend for FailingBackend {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|dimensions| *dimensions > 0) || ret.is_err())]
        fn dimensions(&self) -> Result<usize, EmbeddingError> {
            Ok(self.dimensions)
        }

        #[requires(!input.is_empty())]
        #[ensures(ret.as_ref().is_ok_and(|embedding| embedding.values.len() == self.dimensions) || ret.is_err())]
        fn embed(&mut self, input: &str) -> Result<QueryEmbedding, EmbeddingError> {
            if self.calls >= self.fail_after {
                return Err(EmbeddingError::Backend {
                    message: format!("intentional embedding failure after {}", self.fail_after),
                });
            }
            self.calls += 1;
            let values = fake_embedding_values(input, self.dimensions);
            Ok(QueryEmbedding { values })
        }
    }

    #[requires(true)]
    #[ensures(ret.dimensions == 4)]
    fn test_embedding_spec() -> EmbeddingModelSpec {
        EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn per_corpus_native_file_installer_downloads_only_changed_files() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let mut original = sample_pack_manifest();
        let template = original.corpora[0].clone();
        original.corpora = [VLACKU_CORPUS_ID, CUKTA_CORPUS_ID]
            .into_iter()
            .map(|id| CorpusManifest {
                corpus_id: id.to_owned(),
                items_url: format!("corpora/{id}/items.json"),
                shards: vec![VectorShardManifest {
                    url: format!("corpora/{id}/vectors.f32"),
                    byte_len: 0,
                    sha256: "0".repeat(64),
                }],
                ..template.clone()
            })
            .collect();
        let old = pack_root(source.path(), "model", "old");
        let mut original_bytes = HashMap::new();
        for corpus in &mut original.corpora {
            let items = format!("{} items", corpus.corpus_id).into_bytes();
            let vectors = format!("{} vectors", corpus.corpus_id).into_bytes();
            corpus.items_sha256 = sha256_hex_bytes(&items);
            corpus.shards[0].sha256 = sha256_hex_bytes(&vectors);
            original_bytes.insert(corpus.items_url.clone(), items);
            original_bytes.insert(corpus.shards[0].url.clone(), vectors);
        }
        for (path, bytes) in &original_bytes {
            let path = old.join(path);
            ensure_parent_dir(&path).unwrap();
            fs::write(path, bytes).unwrap();
        }
        write_json_file(&old.join("manifest.json"), &original).unwrap();
        for changed in [VLACKU_CORPUS_ID, CUKTA_CORPUS_ID] {
            for damage in ["none", "missing", "corrupt"] {
                let mut desired = original.clone();
                let mut bytes = original_bytes.clone();
                for corpus in &mut desired.corpora {
                    if corpus.corpus_id == changed {
                        for path in [&corpus.items_url, &corpus.shards[0].url] {
                            bytes.get_mut(path).unwrap().push(b'!');
                        }
                        corpus.items_sha256 = sha256_hex_bytes(&bytes[&corpus.items_url]);
                        corpus.shards[0].sha256 = sha256_hex_bytes(&bytes[&corpus.shards[0].url]);
                    }
                }
                let unchanged = original
                    .corpora
                    .iter()
                    .find(|corpus| corpus.corpus_id != changed)
                    .unwrap();
                let broken_path = old.join(&unchanged.shards[0].url);
                if damage == "missing" {
                    fs::remove_file(&broken_path).unwrap();
                }
                if damage == "corrupt" {
                    let mut wrong = original_bytes[&unchanged.shards[0].url].clone();
                    wrong[0] ^= 1;
                    fs::write(&broken_path, wrong).unwrap();
                }
                let mut fetched = Vec::new();
                install_native_files(
                    &desired,
                    source.path(),
                    target.path(),
                    |path, destination| {
                        fetched.push(path.to_owned());
                        ensure_parent_dir(destination)?;
                        fs::write(destination, &bytes[path]).map_err(|source| EmbeddingError::Io {
                            context: "stub download".to_owned(),
                            source,
                        })
                    },
                )
                .unwrap();
                assert_eq!(
                    fetched.len(),
                    if damage != "none" { 3 } else { 2 },
                    "{changed}/{damage}: {fetched:?}"
                );
                for path in native_pack_remote_paths(&desired).unwrap() {
                    assert_eq!(fs::read(target.path().join(&path)).unwrap(), bytes[&path]);
                }
                fs::write(&broken_path, &original_bytes[&unchanged.shards[0].url]).unwrap();
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn per_corpus_search_ignores_only_the_other_stale_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = jbotci_dictionary_data::english();
        let site = jbotci_cll::embedded_cll_site().unwrap();
        let chunks = &site.search_chunks[..4];
        let spec = test_embedding_spec();
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            dictionary,
            chunks,
            dir.path(),
            &spec,
            false,
        )
        .unwrap();
        let identity = native_corpus_identity(dictionary, chunks);
        for stale_dictionary in [false, true] {
            let live = if stale_dictionary {
                identity
                    .clone()
                    .with_data(data! { dictionary_fingerprint: "f".repeat(64) })
            } else {
                identity
                    .clone()
                    .with_data(data! { cll_fingerprint: "f".repeat(64) })
            };
            let mut backend = FakeBackend {
                dimensions: 4,
                calls: 0,
            };
            let dictionary_result = semantic_vlacku_hits_with_identity(
                &mut backend,
                "test",
                1,
                dir.path(),
                &spec,
                &live,
                |_| true,
            );
            assert_eq!(dictionary_result.is_ok(), !stale_dictionary);
            if let Err(error) = dictionary_result {
                let EmbeddingError::SearchIndex {
                    kind: SearchIndexFailure::Stale,
                    source,
                } = error
                else {
                    panic!("unexpected index error: {error}");
                };
                let EmbeddingError::InvalidIndex { message } = *source else {
                    panic!("unexpected index error: {source}");
                };
                assert_eq!(
                    message,
                    format!("corpus `{VLACKU_CORPUS_ID}` fingerprint mismatch")
                );
            }
            let result = semantic_cukta_output_with_identity(
                &mut backend,
                chunks,
                "test",
                CuktaSearchWindow::first(1),
                CuktaTargetFilter {
                    sections: true,
                    paragraphs: true,
                    examples: true,
                },
                dir.path(),
                &spec,
                &live,
            );
            assert_eq!(result.is_ok(), stale_dictionary);
            if let Err(error) = result {
                let EmbeddingError::SearchIndex {
                    kind: SearchIndexFailure::Stale,
                    source,
                } = error
                else {
                    panic!("unexpected index error: {error}");
                };
                let EmbeddingError::InvalidIndex { message } = *source else {
                    panic!("unexpected index error: {source}");
                };
                assert_eq!(
                    message,
                    format!("corpus `{CUKTA_CORPUS_ID}` fingerprint mismatch")
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn per_corpus_local_reuse_requires_the_copied_file_hash() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let good = source.path().join("good");
        let bad = source.path().join("bad");
        fs::write(&good, b"verified bytes").unwrap();
        fs::write(&bad, b"modified bytes").unwrap();
        assert_eq!(
            fs::metadata(&good).unwrap().len(),
            fs::metadata(&bad).unwrap().len()
        );
        let digest = sha256_hex_file(&good).unwrap();
        let target = destination.path().join("target");
        assert!(!copy_verified_local_file(
            &[bad, source.path().join("evicted")],
            &target,
            &digest
        ));
        assert!(!target.exists());
        assert!(copy_verified_local_file(&[good.clone()], &target, &digest));
        assert_eq!(fs::read(&target).unwrap(), b"verified bytes");
        fs::write(&good, b"modified bytes").unwrap();
        assert_eq!(
            fs::read(&target).unwrap(),
            b"verified bytes",
            "reuse must not share mutable source storage"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_tokenization_composes_query_and_document_inputs() {
        for (composed, decomposed) in [
            (
                build_retrieval_query_input("café"),
                build_retrieval_query_input("cafe\u{301}"),
            ),
            (
                build_retrieval_document_input("café", "café"),
                build_retrieval_document_input("cafe\u{301}", "cafe\u{301}"),
            ),
        ] {
            let expected = tokenize_native_input(&composed, |input| {
                assert!(std::ptr::eq(input.as_ptr(), composed.as_ptr()));
                Ok(input.as_bytes().to_vec())
            })
            .unwrap();
            let actual =
                tokenize_native_input(&decomposed, |input| Ok(input.as_bytes().to_vec())).unwrap();
            assert_eq!(actual, expected);
        }
    }

    #[contract_trait]
    impl EmbeddingBackend for QueryEmbedding {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|dimensions| *dimensions > 0) || ret.is_err())]
        fn dimensions(&self) -> Result<usize, EmbeddingError> {
            if self.values.is_empty() {
                return Err(EmbeddingError::Backend {
                    message: "test vector is empty".to_owned(),
                });
            }
            Ok(self.values.len())
        }
        #[requires(!input.is_empty())]
        #[ensures(ret.as_ref().is_ok_and(|embedding| !embedding.values.is_empty()) || ret.is_err())]
        fn embed(&mut self, input: &str) -> Result<QueryEmbedding, EmbeddingError> {
            self.dimensions()?;
            Ok(self.clone())
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_vectors_fail_inference_pack_loading_and_ranking() {
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..1];
        let spec = test_embedding_spec();
        for invalid in [vec![0.0; 4], vec![f32::NAN; 4], vec![f32::INFINITY; 4]] {
            let dir = tempfile::tempdir().unwrap();
            let mut backend = QueryEmbedding {
                values: invalid.clone(),
            };
            assert!(normalize_vector(&mut invalid.clone(), 4).is_err());
            assert!(embed_for_dimensions(&mut backend, "document", 4).is_err());
            assert!(embed_query_for_dimensions(&mut backend, "query", 4).is_err());
            assert!(
                build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false)
                    .is_err()
            );
            assert!(top_vector_hits(&invalid, 4, &[1., 0., 0., 0.], 1, 1).is_err());
            let path = dir.path().join("invalid.f32");
            let bytes = invalid
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>();
            fs::write(&path, &bytes).unwrap();
            let corpus = CorpusManifest {
                corpus_id: CUKTA_CORPUS_ID.to_owned(),
                input_format_version: spec.input_format_version.clone(),
                fingerprint: "test".to_owned(),
                row_count: 1,
                dimensions: 4,
                items_url: "items.json".to_owned(),
                items_sha256: "unused".to_owned(),
                shards: vec![VectorShardManifest {
                    url: "invalid.f32".to_owned(),
                    byte_len: bytes.len() as u64,
                    sha256: sha256_hex_bytes(&bytes),
                }],
            };
            assert!(read_vector_shards(dir.path(), &corpus, 4).is_err());
        }
        assert!(top_vector_hits(&[1., 0.], 2, &[1.], 1, 1).is_err());
        assert!(top_vector_hits(&[f32::MAX, f32::MAX], 2, &[f32::MAX, f32::MAX], 1, 1).is_err());
        let hits = top_vector_hits(&[0., 1.], 2, &[1., 0.], 1, 1).unwrap();
        assert_eq!(hits[0].score, 0.0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_hits_keep_distinct_indices_for_equal_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunk = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[0];
        let chunks = vec![chunk.clone(), chunk.clone()];
        let spec = test_embedding_spec();
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &dictionary,
            &chunks,
            dir.path(),
            &spec,
            false,
        )
        .unwrap();
        let result = semantic_cukta_output_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &chunks,
            "grammar",
            CuktaSearchWindow::first(2),
            CuktaTargetFilter::default(),
            dir.path(),
            &spec,
            &native_corpus_identity(&dictionary, &chunks),
        )
        .unwrap();
        assert_eq!(
            result
                .matches
                .iter()
                .map(|hit| hit.chunk_index)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(result.matches[0].chunk, result.matches[1].chunk);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn conflicting_native_vector_space_requires_force() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &dictionary,
            chunks,
            dir.path(),
            &spec,
            false,
        )
        .unwrap();
        let (root, mut manifest) = read_latest_pack_manifest(dir.path(), &spec.model_key).unwrap();
        let identity = native_corpus_identity(&dictionary, chunks);
        load_pack_for_identity(dir.path(), &spec, &identity).unwrap();
        validate_native_reuse_source(dir.path(), &spec).unwrap();
        manifest.vector_space =
            NativeVectorSpaceKey("jbotci-native-f2llm-q4-k-m-windowed-2048-v2".to_owned());
        write_json_file(&root.join("manifest.json"), &manifest).unwrap();
        assert!(load_pack_for_identity(dir.path(), &spec, &identity).is_err());
        assert!(validate_pack_dir(&root).is_err());
        for adopt in [false, true] {
            assert!(validate_native_reuse_source_with_adoption(dir.path(), &spec, adopt).is_err());
        }
        let search_error = load_model_pack_for_search(dir.path(), &spec).unwrap_err();
        assert!(search_error.to_string().contains("--force"));
        let setup_error = reuse_existing_embedding_pack_with_progress(
            &dictionary,
            chunks,
            dir.path(),
            &spec,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(setup_error.to_string().contains("--force"));
        let mut backend = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        let build_error =
            build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false)
                .unwrap_err();
        assert!(build_error.to_string().contains("--force"));
        assert_eq!(backend.calls, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn meaning_search_and_local_builder_treat_old_manifest_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        let identity = native_corpus_identity(&dictionary, chunks);
        let mut backend = FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        let missing = load_model_pack_for_search(dir.path(), &spec).unwrap_err();
        build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false).unwrap();
        let (pack_dir, manifest) = read_latest_pack_manifest(dir.path(), &spec.model_key).unwrap();
        let path = pack_dir.join("manifest.json");
        let mut old = serde_json::to_value(&manifest).unwrap();
        old["vector_space"] = serde_json::Value::Null;
        write_json_file(&path, &old).unwrap();
        assert!(matches!(
            load_model_pack_for_search(dir.path(), &spec),
            Err(EmbeddingError::Json { .. })
        ));
        old.as_object_mut().unwrap().remove("vector_space").unwrap();
        backend.calls = 0;
        for (contents, diagnostic) in corrupt_historical_manifest_cases(&old) {
            fs::write(&path, &contents).unwrap();
            let before = snapshot_pack_files(dir.path());
            let search_error = load_model_pack_for_search(dir.path(), &spec).unwrap_err();
            assert!(matches!(search_error, EmbeddingError::Json { .. }));
            assert!(
                search_error.to_string().contains(diagnostic),
                "{search_error}"
            );

            let setup_error = reuse_existing_embedding_pack_with_progress(
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                &mut |_| {},
            )
            .unwrap_err();
            assert!(matches!(setup_error, EmbeddingError::Json { .. }));
            assert!(
                setup_error.to_string().contains(diagnostic),
                "{setup_error}"
            );

            let build_error =
                build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false)
                    .unwrap_err();
            assert!(matches!(build_error, EmbeddingError::Json { .. }));
            assert!(
                build_error.to_string().contains(diagnostic),
                "{build_error}"
            );

            let direct_build_error = build_embedding_pack_with_reuse(
                &mut backend,
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                false,
                None,
                &mut |_| {},
            )
            .unwrap_err();
            assert!(matches!(direct_build_error, EmbeddingError::Json { .. }));
            assert!(
                direct_build_error.to_string().contains(diagnostic),
                "{direct_build_error}"
            );
            assert_eq!(snapshot_pack_files(dir.path()), before);
        }
        assert_eq!(backend.calls, 0);
        for field in ["model_key", "pack_id"] {
            let mut mismatched = old.clone();
            mismatched[field] = serde_json::json!("different");
            write_json_file(&path, &mismatched).unwrap();
            let error = load_model_pack_for_search(dir.path(), &spec).unwrap_err();
            assert!(matches!(error, EmbeddingError::InvalidIndex { .. }));
            assert_eq!(
                error.to_string(),
                "embedding catalog and manifest identity differ"
            );
        }
        write_json_file(&path, &old).unwrap();
        assert!(matches!(
            read_latest_pack_manifest(dir.path(), &spec.model_key),
            Err(EmbeddingError::Json { .. })
        ));
        assert!(validate_pack_dir(&pack_dir).is_err());
        for adopt in [false, true] {
            assert!(validate_native_reuse_source_with_adoption(dir.path(), &spec, adopt).is_err());
        }
        let search_error = semantic_vlacku_hits_window_filtered_with_identity(
            &mut backend,
            "grammar",
            0,
            1,
            dir.path(),
            &spec,
            &identity,
            |_| true,
        )
        .unwrap_err();
        assert!(matches!(
            search_error,
            EmbeddingError::MissingCompatiblePack { .. }
        ));
        assert_eq!(search_error.to_string(), missing.to_string());
        assert_eq!(backend.calls, 0);
        assert_eq!(
            client_corpus::cll(dir.path(), &spec, &identity).availability(),
            CorpusAvailability::Absent
        );
        assert!(
            reuse_existing_embedding_pack_with_progress(
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                &mut |_| {},
            )
            .unwrap()
            .is_none()
        );
        let report =
            build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false)
                .unwrap();
        assert_eq!(report.index_source, SetupIndexSource::BuiltLocal);
        assert_eq!(report.pack_id, manifest.pack_id);
        assert!(backend.calls > 0);
        let (installed, _) = load_model_pack_for_search(dir.path(), &spec).unwrap();
        validate_pack_dir(&installed).unwrap();
        assert!(!pack_dir.exists());
    }

    #[requires(manifest.as_object().is_some_and(|fields| fields.contains_key("dimensions") && !fields.contains_key("vector_space")))]
    #[requires(manifest["corpora"].as_array().is_some_and(|corpora| !corpora.is_empty()))]
    #[ensures(true)]
    pub(super) fn corrupt_historical_manifest_cases(
        manifest: &serde_json::Value,
    ) -> Vec<(String, &'static str)> {
        let mut wrong_type = manifest.clone();
        wrong_type["dimensions"] = serde_json::json!("broken");
        let complete = manifest.to_string();
        let duplicate = format!(
            r#"{{"dimensions":0,{}"#,
            complete.strip_prefix('{').unwrap()
        );
        let mut cases = vec![
            (r#"{"schema_version":1}"#.to_owned(), "missing field"),
            (wrong_type.to_string(), "expected usize"),
            (duplicate, "duplicate field `dimensions`"),
        ];
        for (field, value, message) in [
            (
                "dimensions",
                serde_json::json!(0),
                "dimensions must be positive",
            ),
            (
                "element_type",
                serde_json::json!("f16le"),
                "element type must be f32le",
            ),
            (
                "normalized",
                serde_json::json!(false),
                "vectors must be normalized",
            ),
            (
                "distance",
                serde_json::json!("cosine"),
                "distance must be dot",
            ),
        ] {
            let mut invalid = manifest.clone();
            invalid[field] = value;
            cases.push((invalid.to_string(), message));
        }
        let mut invalid = manifest.clone();
        invalid["corpora"][0]["dimensions"] = serde_json::json!(0);
        cases.push((invalid.to_string(), "corpus dimensions must match the pack"));
        cases
    }

    #[requires(root.is_dir())]
    #[ensures(true)]
    pub(super) fn snapshot_pack_files(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut files = std::collections::BTreeMap::new();
        let mut directories = vec![root.to_owned()];
        while let Some(dir) = directories.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    directories.push(path);
                } else {
                    files.insert(
                        path.strip_prefix(root).unwrap().to_owned(),
                        fs::read(path).unwrap(),
                    );
                }
            }
        }
        files
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_manifest_requires_each_serialized_field() {
        let dir = tempfile::tempdir().unwrap();
        let sample = sample_pack_manifest();
        let spec = test_embedding_spec();
        let current = serde_json::to_value(&sample).unwrap();
        let path = pack_root(dir.path(), &spec.model_key, &sample.pack_id).join("manifest.json");
        write_catalog(dir.path(), &spec, &sample.pack_id).unwrap();
        for key in current.as_object().unwrap().keys() {
            let mut missing = current.clone();
            missing.as_object_mut().unwrap().remove(key);
            write_json_file(&path, &missing).unwrap();
            assert!(
                matches!(
                    read_latest_pack_manifest(dir.path(), &spec.model_key),
                    Err(EmbeddingError::Json { .. })
                ),
                "{key}"
            );
            if key == "vector_space" {
                assert!(matches!(
                    read_cached_pack_manifest(&path),
                    Ok(CachedPackManifest::Outdated { .. })
                ));
            } else {
                assert!(
                    matches!(
                        read_cached_pack_manifest(&path),
                        Err(EmbeddingError::Json { .. })
                    ),
                    "{key}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_destinations_keep_pack_and_catalog_bytes() {
        let index = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        let mut backend = FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        let initial = build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            index.path(),
            &spec,
            false,
        )
        .unwrap();
        backend.calls = 0;
        let root = pack_root(index.path(), &spec.model_key, &initial.pack_id);
        let manifest_path = root.join("manifest.json");
        let catalog_path = catalog_path(index.path()).unwrap();
        let current: serde_json::Value = read_json_file(&manifest_path).unwrap();
        let items_path = root.join(current["corpora"][0]["items_url"].as_str().unwrap());
        let items_bytes = fs::read(&items_path).unwrap();
        let catalog: EmbeddingCatalog = read_json_file(&catalog_path).unwrap();
        for historical in [false, true] {
            let defects = [
                "catalog-json",
                "catalog-schema",
                "catalog-model-key",
                "catalog-pack-id",
                "model_key",
                "pack_id",
                "manifest-json",
            ];
            let current_only = [
                "vector_space",
                "schema_version",
                "model_sha256",
                "pooling",
                "normalized",
                "dimensions",
                "corpora",
                "corpus-id",
                "corpus-dimensions",
                "corpus-input-format",
                "corpus-items",
            ];
            for defect in defects
                .into_iter()
                .chain(current_only.into_iter().filter(|_| !historical))
            {
                let mut manifest = current.clone();
                if historical {
                    manifest.as_object_mut().unwrap().remove("vector_space");
                }
                let mut candidate_catalog = catalog.clone();
                match defect {
                    "catalog-schema" => candidate_catalog.schema_version += 1,
                    "catalog-model-key" => {
                        candidate_catalog.models[0].model_key = "other".to_owned()
                    }
                    "catalog-pack-id" => {
                        candidate_catalog.models[0].latest_pack_id = "other".to_owned()
                    }
                    "model_key" | "pack_id" | "vector_space" => {
                        manifest[defect] = serde_json::json!("other")
                    }
                    "schema_version" => manifest[defect] = serde_json::json!(2),
                    "model_sha256" => manifest[defect] = serde_json::json!("a".repeat(64)),
                    "pooling" => manifest["vector_parameters"][defect] = serde_json::json!("mean"),
                    "normalized" => manifest[defect] = serde_json::json!(false),
                    "dimensions" => manifest[defect] = serde_json::json!(0),
                    "corpora" => manifest[defect] = serde_json::json!([]),
                    "corpus-id" => manifest["corpora"][0]["corpus_id"] = serde_json::json!("other"),
                    "corpus-dimensions" => {
                        manifest["corpora"][0]["dimensions"] = serde_json::json!(0)
                    }
                    "corpus-input-format" => {
                        manifest["corpora"][0]["input_format_version"] = serde_json::json!("other")
                    }
                    "corpus-items" => {
                        let invalid = br#"[{"unexpected":"field"}]"#;
                        fs::write(&items_path, invalid).unwrap();
                        manifest["corpora"][0]["items_sha256"] =
                            serde_json::json!(sha256_hex_bytes(invalid));
                    }
                    _ => {}
                }
                write_json_file(&manifest_path, &manifest).unwrap();
                write_json_file(&catalog_path, &candidate_catalog).unwrap();
                if defect == "catalog-json" {
                    fs::write(&catalog_path, "{").unwrap();
                }
                if defect == "manifest-json" {
                    fs::write(&manifest_path, "{").unwrap();
                }
                let before = snapshot_pack_files(index.path());
                let setup = reuse_existing_embedding_pack_with_progress(
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    &mut |_| {},
                )
                .unwrap_err();
                assert_eq!(snapshot_pack_files(index.path()), before, "setup: {defect}");
                let builder = build_embedding_pack_with_reuse(
                    &mut backend,
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    false,
                    None,
                    &mut |_| {},
                )
                .unwrap_err();
                assert_eq!(
                    snapshot_pack_files(index.path()),
                    before,
                    "builder: {defect}"
                );
                let download = download_precomputed_embedding_pack_with_progress(
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    "http://127.0.0.1:1",
                    &mut |_| {},
                )
                .unwrap_err();
                assert_eq!(
                    snapshot_pack_files(index.path()),
                    before,
                    "download: {defect}"
                );
                assert!(
                    matches!(
                        setup,
                        EmbeddingError::InvalidIndex { .. }
                            | EmbeddingError::Json { .. }
                            | EmbeddingError::DimensionMismatch { .. }
                    ),
                    "{defect}: {setup}"
                );
                assert_eq!(builder.to_string(), setup.to_string(), "{defect}");
                assert_eq!(download.to_string(), setup.to_string(), "{defect}");
                assert!(
                    validate_cached_pack_destination(index.path(), &spec, &initial.pack_id, false,)
                        .is_err()
                );
                assert_eq!(snapshot_pack_files(index.path()), before, "seed: {defect}");
                if matches!(
                    defect,
                    "catalog-json" | "catalog-schema" | "catalog-model-key"
                ) {
                    assert!(remove_cached_embedding_index(index.path(), &spec).is_err());
                    assert_eq!(
                        snapshot_pack_files(index.path()),
                        before,
                        "remove: {defect}"
                    );
                }
                if defect == "dimensions" {
                    let error = validate_pack_dir(&root).unwrap_err();
                    assert!(
                        matches!(error, EmbeddingError::InvalidIndex { .. }),
                        "{error}"
                    );
                    assert!(
                        error.to_string().contains("dimensions must be positive"),
                        "{error}"
                    );
                    assert_eq!(snapshot_pack_files(index.path()), before, "file validation");
                }
                if defect == "corpus-items" {
                    assert!(matches!(setup, EmbeddingError::Json { .. }), "{setup}");
                    fs::write(&items_path, &items_bytes).unwrap();
                }
                assert_eq!(backend.calls, 0, "{defect}");
            }
        }
        let rebuilt = build_embedding_pack_with_reuse(
            &mut backend,
            &dictionary,
            chunks,
            index.path(),
            &spec,
            true,
            None,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(rebuilt.index_source, SetupIndexSource::BuiltLocal);
        let (installed, _) = load_model_pack_for_search(index.path(), &spec).unwrap();
        validate_pack_dir(&installed).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replacement_validates_catalog_pack_at_each_selected_path() {
        let index = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        let mut backend = FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        let report = build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            index.path(),
            &spec,
            false,
        )
        .unwrap();
        let pack = pack_root(index.path(), &spec.model_key, &report.pack_id);
        let files = snapshot_pack_files(&pack);
        let mut catalog: EmbeddingCatalog =
            read_json_file(&catalog_path(index.path()).unwrap()).unwrap();
        for placement in [
            "canonical",
            "custom",
            "nested",
            "external",
            "tmp",
            "work-pack",
            "download",
        ] {
            let index = tempfile::tempdir().unwrap();
            let canonical = pack_root(index.path(), &spec.model_key, &report.pack_id);
            let packs = model_packs_root(index.path(), &spec.model_key);
            let version = index.path().join(INDEX_BASE_VERSION);
            let build_work = packs.join(format!("{}.tmp", report.pack_id));
            let selected = match placement {
                "canonical" => canonical.clone(),
                "custom" => packs.with_file_name("custom").join(&report.pack_id),
                "nested" => canonical.join("nested"),
                "external" => version.join("external").join(&report.pack_id),
                "tmp" => build_work.clone(),
                "work-pack" => native_work_pack_root(&build_work),
                "download" => packs.join(format!("{}.downloadInProgress", report.pack_id)),
                _ => unreachable!(),
            };
            for (relative, bytes) in &files {
                let file = selected.join(relative);
                ensure_parent_dir(&file).unwrap();
                fs::write(file, bytes).unwrap();
            }
            let manifest = selected.join("manifest.json");
            catalog.models[0].manifest_url = manifest
                .strip_prefix(&version)
                .unwrap()
                .components()
                .map(|part| part.as_os_str().to_str().unwrap())
                .collect::<Vec<_>>()
                .join("/");
            write_json_file(&catalog_path(index.path()).unwrap(), &catalog).unwrap();
            let manifest: EmbeddingPackManifest = read_json_file(&manifest).unwrap();
            let items = selected.join(&manifest.corpora[0].items_url);
            fs::remove_file(&items).unwrap();
            let before = snapshot_pack_files(index.path());
            let error =
                validate_cached_pack_destination(index.path(), &spec, &report.pack_id, false)
                    .unwrap_err();
            assert!(error.to_string().contains("corpus items file"), "{error}");
            assert_eq!(
                snapshot_pack_files(index.path()),
                before,
                "selected at {placement}"
            );
            if matches!(placement, "nested" | "tmp" | "work-pack") {
                let error = build_embedding_pack_with_reuse(
                    &mut backend,
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    false,
                    None,
                    &mut |_| {},
                )
                .unwrap_err();
                assert!(error.to_string().contains("corpus items file"), "{error}");
                assert_eq!(snapshot_pack_files(index.path()), before, "builder staging");
            }
            if matches!(placement, "nested" | "download") {
                let error = download_precomputed_embedding_pack_with_progress(
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    "http://127.0.0.1:1",
                    &mut |_| {},
                )
                .unwrap_err();
                assert!(error.to_string().contains("corpus items file"), "{error}");
                assert_eq!(
                    snapshot_pack_files(index.path()),
                    before,
                    "download staging"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn removal_preserves_another_models_relative_shard() {
        let index = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        let other = EmbeddingModelSpec {
            dimensions: spec.dimensions,
            ..model_spec("f2llm-v2-80m-q4-k-m-320").unwrap()
        };
        let mut backend = FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        for spec in [&spec, &other] {
            build_embedding_pack(&mut backend, &dictionary, chunks, index.path(), spec, false)
                .unwrap();
        }
        let (other_pack, mut manifest) = load_model_pack_for_search(index.path(), &other).unwrap();
        let version = index.path().join(INDEX_BASE_VERSION);
        for path in native_pack_remote_paths(&manifest).unwrap() {
            let destination = version.join(&path);
            ensure_parent_dir(&destination).unwrap();
            fs::copy(other_pack.join(&path), destination).unwrap();
        }
        let cll = manifest
            .corpora
            .iter_mut()
            .find(|corpus| corpus.corpus_id == CUKTA_CORPUS_ID)
            .unwrap();
        let shard = &mut cll.shards[0];
        let under_removed_model = format!("models/{}/shared.f32", spec.model_key);
        fs::rename(version.join(&shard.url), version.join(&under_removed_model)).unwrap();
        shard.url = under_removed_model;
        write_json_file(&version.join("manifest.json"), &manifest).unwrap();
        write_index_catalog_entry_at(
            index.path(),
            read_index_catalog(index.path()).unwrap(),
            &other,
            &manifest.pack_id,
            "manifest.json".to_owned(),
        )
        .unwrap();
        validate_pack_dir(&version).unwrap();
        let before = snapshot_pack_files(index.path());
        let error = remove_cached_embedding_index(index.path(), &spec).unwrap_err();
        assert!(error.to_string().contains("must not overlap"), "{error}");
        assert_eq!(snapshot_pack_files(index.path()), before);
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn builder_and_downloader_preserve_files_that_resolve_into_work() {
        use std::os::unix::fs::symlink;
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        for workspace in [PackWork::Build, PackWork::Download] {
            let index = tempfile::tempdir().unwrap();
            let mut backend = FakeBackend {
                dimensions: spec.dimensions,
                calls: 0,
            };
            build_embedding_pack(
                &mut backend,
                &dictionary,
                chunks,
                index.path(),
                &spec,
                false,
            )
            .unwrap();
            let (selected, manifest) = load_model_pack_for_search(index.path(), &spec).unwrap();
            let work = model_packs_root(index.path(), &spec.model_key).join(match workspace {
                PackWork::Build => format!("{}.tmp", manifest.pack_id),
                PackWork::Download => format!("{}.downloadInProgress", manifest.pack_id),
                _ => unreachable!(),
            });
            let items = selected.join(&manifest.corpora[0].items_url);
            let moved = work.join("items.json");
            ensure_parent_dir(&moved).unwrap();
            fs::rename(&items, &moved).unwrap();
            symlink(&moved, &items).unwrap();
            validate_pack_dir(&selected).unwrap();
            let before = snapshot_pack_files(index.path());
            let link = fs::read_link(&items).unwrap();
            let error = match workspace {
                PackWork::Build => build_embedding_pack_with_reuse(
                    &mut backend,
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    true,
                    None,
                    &mut |_| {},
                ),
                PackWork::Download => download_precomputed_embedding_pack_with_progress(
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    "http://127.0.0.1:1",
                    &mut |_| {},
                ),
                _ => unreachable!(),
            }
            .unwrap_err();
            assert!(error.to_string().contains("must not overlap"), "{error}");
            assert_eq!(snapshot_pack_files(index.path()), before);
            assert_eq!(fs::read_link(&items).unwrap(), link);
        }
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn builder_protects_pack_files_reached_through_linked_work_directories() {
        use std::os::unix::fs::symlink;
        let index = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        let mut backend = FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        let report = build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            index.path(),
            &spec,
            false,
        )
        .unwrap();
        let (selected, _) = load_model_pack_for_search(index.path(), &spec).unwrap();
        let work =
            model_packs_root(index.path(), &spec.model_key).join(format!("{}.tmp", report.pack_id));
        let work_pack = native_work_pack_root(&work);
        let external = index.path().join("other-work");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&external).unwrap();
        let file_link = external.join("manifest.json");
        symlink(selected.join("manifest.json"), &file_link).unwrap();
        symlink(&external, &work_pack).unwrap();
        let pack_bytes = snapshot_pack_files(&selected);
        let catalog = catalog_path(index.path()).unwrap();
        let catalog_bytes = fs::read(&catalog).unwrap();
        let error = build_embedding_pack_with_reuse(
            &mut backend,
            &dictionary,
            chunks,
            index.path(),
            &spec,
            true,
            None,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(error.to_string().contains("must not overlap"), "{error}");
        assert_eq!(snapshot_pack_files(&selected), pack_bytes);
        assert_eq!(fs::read(catalog).unwrap(), catalog_bytes);
        assert_eq!(fs::read_link(work_pack).unwrap(), external);
        assert_eq!(
            fs::read_link(file_link).unwrap(),
            selected.join("manifest.json")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn model_file_removal_preserves_an_index_inside_the_model_directory() {
        let root = tempfile::tempdir().unwrap();
        let spec = test_embedding_spec();
        let model = model_file_path(root.path(), &spec);
        let partial = sibling_path_with_suffix(&model, FileSuffix::Download).unwrap();
        let index = model.with_file_name("index");
        let pack = pack_root(&index, &spec.model_key, "cached-pack");
        ensure_parent_dir(&pack.join("manifest.json")).unwrap();
        fs::write(pack.join("manifest.json"), b"unreadable manifest").unwrap();
        write_catalog(&index, &spec, "cached-pack").unwrap();
        fs::write(&model, b"model").unwrap();
        fs::write(&partial, b"partial model").unwrap();
        let before = snapshot_pack_files(&index);

        remove_cached_embedding_model(root.path(), &spec).unwrap();
        assert!(!model.exists());
        assert!(!partial.exists());
        assert_eq!(snapshot_pack_files(&index), before);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_destination_directory_without_a_manifest_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        let identity = native_corpus_identity(&dictionary, chunks);
        let pack_id = native_pack_id(&spec, &identity);
        let destination = pack_root(dir.path(), &spec.model_key, &pack_id);
        fs::create_dir_all(&destination).unwrap();
        fs::write(destination.join("partial"), b"partial pack").unwrap();
        write_catalog(dir.path(), &spec, &pack_id).unwrap();
        let before = snapshot_pack_files(dir.path());
        assert!(
            reuse_existing_embedding_pack_with_progress(
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                &mut |_| {},
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(snapshot_pack_files(dir.path()), before);
        let mut backend = FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        let report =
            build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false)
                .unwrap();
        assert_eq!(report.index_source, SetupIndexSource::BuiltLocal);
        assert_eq!(report.pack_id, pack_id);
        validate_pack_dir(&destination).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stale_native_vector_spaces_cannot_resume_checkpoints() {
        let dir = tempfile::tempdir().unwrap();
        let pack_root = native_work_pack_root(dir.path());
        let spec = test_embedding_spec();
        let checkpoint = initial_native_partial_checkpoint(
            &spec,
            Some(&spec.native_sha256),
            "pack",
            4,
            "dictionary",
            0,
            "cll",
            2,
        );
        let path = native_partial_checkpoint_path(dir.path());
        write_native_partial_checkpoint(&path, &checkpoint).unwrap();
        assert!(
            load_compatible_native_partial_checkpoint(
                dir.path(),
                &pack_root,
                &spec,
                Some(&spec.native_sha256),
                "pack",
                4,
                "dictionary",
                0,
                "cll",
                2,
            )
            .is_some()
        );
        for key in [Some("jbotci-native-f2llm-q4-k-m-windowed-2048-v2"), None] {
            let mut value = serde_json::to_value(&checkpoint).unwrap();
            if let Some(key) = key {
                value["vector_space"] = serde_json::json!(key);
            } else {
                value.as_object_mut().unwrap().remove("vector_space");
            }
            write_json_file(&path, &value).unwrap();
            assert!(
                load_compatible_native_partial_checkpoint(
                    dir.path(),
                    &pack_root,
                    &spec,
                    Some(&spec.native_sha256),
                    "pack",
                    4,
                    "dictionary",
                    0,
                    "cll",
                    2,
                )
                .is_none()
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_identity_adoption_and_environment_rules() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        let mut backend = ContentHashBackend { calls: 0 };
        build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false).unwrap();
        let (root, original) = read_latest_pack_manifest(dir.path(), &spec.model_key).unwrap();
        let path = root.join("manifest.json");
        let mut changed = original.clone();
        changed.built_by.version = "different-backend-version".to_owned();
        changed.compatible_query_runtimes.clear();
        changed.build_provenance.as_mut().unwrap().llama_backend = "metal".to_owned();
        write_json_file(&path, &changed).unwrap();
        validate_native_reuse_source(dir.path(), &spec).expect("environment does not block reuse");
        changed.model_sha256 = Some("f".repeat(64));
        write_json_file(&path, &changed).unwrap();
        for adopt in [false, true] {
            assert!(
                validate_native_reuse_source_with_adoption(dir.path(), &spec, adopt)
                    .unwrap_err()
                    .to_string()
                    .contains("GGUF SHA-256 mismatch")
            );
        }
        let mut legacy = original.clone();
        legacy.model_sha256 = None;
        legacy.build_provenance = None;
        write_json_file(&path, &legacy).unwrap();
        assert!(
            validate_native_reuse_source(dir.path(), &spec)
                .unwrap_err()
                .to_string()
                .contains("--adopt-legacy-pack")
        );
        let source = validate_native_reuse_source_with_adoption(dir.path(), &spec, true).unwrap();
        let output = dir.path().join("adopted");
        backend.calls = 0;
        let report = build_embedding_pack_with_reuse(
            &mut backend,
            &dictionary,
            chunks,
            &output,
            &spec,
            true,
            Some(source),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(backend.calls, 0);
        assert_eq!(report.row_counts[1].reused, 2);
        let (_, adopted) = read_latest_pack_manifest(&output, &spec.model_key).unwrap();
        assert_eq!(
            adopted.legacy_adoption.unwrap().compatibility,
            "owner-attested-unrecorded-identity"
        );
        for field in [
            "model_key",
            "model_revision",
            "built_by",
            "dimensions",
            "element_type",
            "normalized",
            "distance",
            "compatible_query_runtimes",
        ] {
            let mut value = serde_json::to_value(&legacy).unwrap();
            value[field] = match field {
                "dimensions" => serde_json::json!(5),
                "normalized" => serde_json::json!(false),
                "built_by" => serde_json::json!({"runtime": "other", "version": "other"}),
                "compatible_query_runtimes" => serde_json::json!([]),
                _ => serde_json::json!("other"),
            };
            write_json_file(&path, &value).unwrap();
            assert!(
                validate_native_reuse_source_with_adoption(dir.path(), &spec, true).is_err(),
                "{field}"
            );
        }
        for corpora in [
            vec![legacy.corpora[0].clone()],
            vec![legacy.corpora[0].clone(); 2],
        ] {
            let mut changed = legacy.clone();
            changed.corpora = corpora;
            write_json_file(&path, &changed).unwrap();
            assert!(validate_native_reuse_source_with_adoption(dir.path(), &spec, true).is_err());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_conflicting_vector_bytes_refuse_signed_zero() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "a".repeat(64);
        let items = vec![
            CllEmbeddingItem {
                chunk_index: 0,
                input_hash: hash.clone(),
            },
            CllEmbeddingItem {
                chunk_index: 1,
                input_hash: hash,
            },
        ];
        let items_path = dir.path().join("items.json");
        write_json_file(&items_path, &items).unwrap();
        let shards = write_vector_shards(
            &dir.path().join("vectors"),
            "vectors",
            &[1.0, 0.0, 1.0, -0.0],
            2,
            NonZeroUsize::new(1024).unwrap(),
        )
        .unwrap();
        let corpus = CorpusManifest {
            corpus_id: CUKTA_CORPUS_ID.to_owned(),
            input_format_version: "test".to_owned(),
            fingerprint: "test".to_owned(),
            row_count: 2,
            dimensions: 2,
            items_url: "items.json".to_owned(),
            items_sha256: sha256_hex_file(&items_path).unwrap(),
            shards,
        };
        let error =
            load_reusable_corpus_rows::<CllEmbeddingItem, _>(dir.path(), &corpus, 2, |item| {
                &item.input_hash
            })
            .unwrap_err();
        assert!(error.to_string().contains("conflicting vectors"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_gguf_file_hash_mismatch_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        fs::write(&path, b"small test model").unwrap();
        let mut spec = EmbeddingModelSpec::default_f2llm();
        spec.native_size_bytes = 16;
        spec.native_sha256 = sha256_hex_bytes(b"small test model");
        validate_model_file(&spec, &path).unwrap();
        fs::write(&path, b"other test model").unwrap();
        assert!(
            validate_model_file(&spec, &path)
                .unwrap_err()
                .to_string()
                .contains("SHA-256")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn setup_report_model_path_can_be_absent_without_sentinel() {
        let report = SetupReport {
            row_counts: Vec::new(),
            index_root: PathBuf::from("/tmp/jbotci-index"),
            model_path: None,
            pack_id: "test-pack".to_owned(),
            dictionary_rows: 1,
            cll_rows: 1,
            index_source: SetupIndexSource::Reused,
        };
        assert!(report.model_path.is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rename_replacing_overwrites_existing_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("source.bin");
        let destination = dir.path().join("destination.bin");
        std::fs::write(&source, b"new").expect("write source");
        std::fs::write(&destination, b"old").expect("write destination");

        rename_replacing(&source, &destination).expect("replace destination");

        assert_eq!(
            std::fs::read(&destination).expect("read destination"),
            b"new"
        );
        assert!(!source.exists());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stream_reader_retries_an_interrupted_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir.path().join("model.bin");
        let partial = dir.path().join("model.bin.downloadInProgress");
        let mut reader = jbotci_test_helpers::stub_io::InterruptBeforeEachByte::new(b"Z");
        let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        let mut progress = |_event: SetupProgress| {};
        let loaded = stream_reader_to_file_with_progress(
            &mut reader,
            "http://example.test/model",
            &partial,
            &destination,
            Some(1),
            SetupProgressPhase::DownloadingModel,
            "Downloading model",
            "Downloading embedding model.",
            &mut buffer,
            &mut progress,
        )
        .expect("an interrupt is retried");
        assert_eq!(loaded, 1);
        assert_eq!(std::fs::read(&destination).expect("the file"), b"Z");
        assert!(!partial.exists());
        assert!(reader.is_exhausted());
        assert_eq!(reader.index(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn streaming_download_uses_heap_buffer_on_small_stack() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir.path().join("download.bin");
        let partial_path =
            sibling_path_with_suffix(&destination, FileSuffix::Download).expect("partial path");
        let input = (0..(2 * DOWNLOAD_CHUNK_BYTES + 17))
            .map(|index| (index % 251) as u8)
            .collect::<Vec<_>>();
        let thread_destination = destination.clone();
        let thread_partial_path = partial_path.clone();

        // Replacing the Vec with an inline 1 MiB array overflows this stack in
        // release mode and aborts the entire test process. Box::new([0; N]) can
        // expose the same regression only in debug, so production deliberately
        // uses the initialized vec! spelling rather than relying on this guard.
        let worker = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut reader = std::io::Cursor::new(input.as_slice());
                let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
                let mut progress_events = Vec::new();
                let mut progress = |event| progress_events.push(event);
                let loaded = stream_reader_to_file_with_progress(
                    &mut reader,
                    "memory://small-stack",
                    &thread_partial_path,
                    &thread_destination,
                    Some(input.len() as u64),
                    SetupProgressPhase::DownloadingIndex,
                    "Downloading test data",
                    "Testing heap-backed streaming.",
                    &mut buffer,
                    &mut progress,
                )
                .expect("stream download");
                drop(reader);
                (loaded, progress_events, input)
            })
            .expect("spawn small-stack worker");
        let (loaded, progress_events, input) = worker.join().expect("small-stack worker");

        assert_eq!(loaded, input.len() as u64);
        assert_eq!(std::fs::read(&destination).expect("published file"), input);
        assert!(!partial_path.exists());
        assert_eq!(
            progress_events.first().and_then(|event| event.loaded),
            Some(0)
        );
        assert_eq!(
            progress_events.last().and_then(|event| event.loaded),
            Some(loaded)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn streaming_download_reports_short_reads_monotonically_and_clamps_total() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir.path().join("short-reads.bin");
        let partial_path =
            sibling_path_with_suffix(&destination, FileSuffix::Download).expect("partial path");
        let input = b"abcdefghij".to_vec();
        let mut reader = new!(ScriptedReader {
            cursor: std::cell::RefCell::new(std::io::Cursor::new(input.clone())),
            steps: std::cell::RefCell::new(
                [2, 1, 4, 3]
                    .into_iter()
                    .map(|count| {
                        Ok(NonZeroUsize::new(count).expect("nonzero scripted read count"))
                    })
                    .collect(),
            ),
        });
        let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        let mut progress_events = Vec::new();
        let mut progress = |event| progress_events.push(event);

        let loaded = stream_reader_to_file_with_progress(
            &mut reader,
            "memory://short-reads",
            &partial_path,
            &destination,
            Some(7),
            SetupProgressPhase::DownloadingIndex,
            "Downloading test data",
            "Testing short reads.",
            &mut buffer,
            &mut progress,
        )
        .expect("stream short reads");

        assert_eq!(loaded, input.len() as u64);
        assert_eq!(std::fs::read(&destination).expect("published file"), input);
        let loaded_events = progress_events
            .iter()
            .map(|event| event.loaded.expect("determinate progress"))
            .collect::<Vec<_>>();
        assert_eq!(loaded_events, [0, 2, 3, 7, 7]);
        assert!(loaded_events.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(progress_events.iter().all(|event| event.total == Some(7)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn streaming_download_without_content_length_has_no_determinate_progress() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir.path().join("indeterminate.bin");
        let partial_path =
            sibling_path_with_suffix(&destination, FileSuffix::Download).expect("partial path");
        let input = b"no content length".to_vec();
        let mut reader = std::io::Cursor::new(input.as_slice());
        let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        let mut progress_events = Vec::new();
        let mut progress = |event| progress_events.push(event);

        let loaded = stream_reader_to_file_with_progress(
            &mut reader,
            "memory://indeterminate",
            &partial_path,
            &destination,
            None,
            SetupProgressPhase::DownloadingIndex,
            "Downloading test data",
            "Testing unknown content length.",
            &mut buffer,
            &mut progress,
        )
        .expect("stream without content length");

        assert_eq!(loaded, input.len() as u64);
        assert_eq!(std::fs::read(&destination).expect("published file"), input);
        assert!(progress_events.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failed_stream_leaves_partial_file_without_publishing_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let destination = dir.path().join("published.bin");
        let partial_path =
            sibling_path_with_suffix(&destination, FileSuffix::Download).expect("partial path");
        std::fs::write(&destination, b"previous publication").expect("existing destination");
        let mut reader = new!(ScriptedReader {
            cursor: std::cell::RefCell::new(std::io::Cursor::new(b"partial data".to_vec())),
            steps: std::cell::RefCell::new(
                [
                    Ok(NonZeroUsize::new(7).expect("nonzero scripted read count")),
                    Err(std::io::ErrorKind::ConnectionReset),
                ]
                .into_iter()
                .collect(),
            ),
        });
        let mut buffer = vec![0u8; DOWNLOAD_CHUNK_BYTES];
        let mut progress = |_| {};

        let error = stream_reader_to_file_with_progress(
            &mut reader,
            "memory://failure",
            &partial_path,
            &destination,
            Some(12),
            SetupProgressPhase::DownloadingIndex,
            "Downloading test data",
            "Testing interrupted publication.",
            &mut buffer,
            &mut progress,
        )
        .expect_err("scripted read must fail");

        assert!(matches!(error, EmbeddingError::Io { .. }));
        assert_eq!(
            std::fs::read(&destination).expect("existing destination"),
            b"previous publication"
        );
        assert!(partial_path.is_file());
        assert_eq!(
            std::fs::read(&partial_path).expect("partial file"),
            b"partial"
        );
    }

    const WIFI_PAGE: &[u8] = b"<html>Sign in to Wi-Fi</html>";

    #[invariant(address.port() != 0)]
    #[derive(Debug)]
    struct ScriptedModelServer {
        address: std::net::SocketAddr,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl ScriptedModelServer {
        #[requires(true)]
        #[ensures(ret.0.address.port() != 0)]
        #[ensures(TEST_MODEL_ENDPOINT.with(|slot| {
            slot.borrow().as_deref() == Some(ret.0.endpoint().as_str())
        }))]
        fn start(bodies: Vec<Vec<u8>>) -> (Self, TestModelEndpointGuard) {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind model server");
            let address = listener.local_addr().expect("model server address");
            let gets = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let bodies = std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::VecDeque::from(bodies),
            ));
            let gets_for_thread = std::sync::Arc::clone(&gets);
            let stop_for_thread = std::sync::Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                serve_scripted_model_bodies(listener, bodies, gets_for_thread, stop_for_thread);
            });
            // The guard joins the thread. A real invariant cannot wrap that Drop type.
            let guard = TestModelEndpointGuard {
                address,
                stop: std::sync::Arc::clone(&stop),
                thread: Some(thread),
            };
            let server = new!(ScriptedModelServer {
                address: address,
                gets: gets,
                stop: stop,
            });
            set_test_model_endpoint(Some(server.endpoint()));
            (server, guard)
        }

        #[requires(true)]
        #[ensures(ret.starts_with("http://127.0.0.1:"))]
        fn endpoint(&self) -> String {
            format!("http://{}", self.address)
        }

        #[requires(true)]
        #[ensures(true)]
        fn get_count(&self) -> usize {
            self.gets.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    // Drop joins the download thread. A real invariant wraps the type, and that wrapper cannot implement Drop.
    #[invariant(true)]
    #[derive(Debug)]
    struct TestModelEndpointGuard {
        address: std::net::SocketAddr,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for TestModelEndpointGuard {
        #[requires(true)]
        #[ensures(self.thread.is_none())]
        #[ensures(TEST_MODEL_ENDPOINT.with(|slot| slot.borrow().is_none()))]
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = std::net::TcpStream::connect(self.address);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            set_test_model_endpoint(None);
        }
    }

    // The guard joins the accept thread. This server only releases the held body.
    #[invariant(address.port() != 0)]
    #[derive(Debug)]
    struct HoldingDownloadServer {
        address: std::net::SocketAddr,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        release_body: std::sync::Arc<std::sync::atomic::AtomicBool>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl HoldingDownloadServer {
        #[requires(true)]
        #[ensures(ret.starts_with("http://127.0.0.1:"))]
        fn endpoint(&self) -> String {
            format!("http://{}", self.address)
        }

        #[requires(true)]
        #[ensures(true)]
        fn get_count(&self) -> usize {
            self.gets.load(std::sync::atomic::Ordering::SeqCst)
        }

        #[requires(true)]
        #[ensures(self.release_body.load(std::sync::atomic::Ordering::SeqCst))]
        fn release_body(&self) {
            self.release_body
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[requires(true)]
    #[ensures(ret.0.address.port() != 0)]
    #[ensures(TEST_MODEL_ENDPOINT.with(|slot| {
        slot.borrow().as_deref() == Some(ret.0.endpoint().as_str())
    }))]
    fn start_holding_download_server(
        delay_response: bool,
    ) -> (HoldingDownloadServer, TestModelEndpointGuard) {
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("bind holding model server");
        let address = listener.local_addr().expect("holding model server address");
        let gets = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let release_body = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gets_for_thread = std::sync::Arc::clone(&gets);
        let release_for_thread = std::sync::Arc::clone(&release_body);
        let stop_for_thread = std::sync::Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            serve_holding_download(
                listener,
                gets_for_thread,
                release_for_thread,
                stop_for_thread,
                delay_response,
            );
        });
        let guard = TestModelEndpointGuard {
            address,
            stop: std::sync::Arc::clone(&stop),
            thread: Some(thread),
        };
        let server = new!(HoldingDownloadServer {
            address: address,
            gets: gets,
            release_body: release_body,
            stop: stop,
        });
        set_test_model_endpoint(Some(server.endpoint()));
        (server, guard)
    }

    #[requires(true)]
    #[ensures(true)]
    fn serve_holding_download(
        listener: std::net::TcpListener,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        release_body: std::sync::Arc<std::sync::atomic::AtomicBool>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        delay_response: bool,
    ) {
        let claimed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        loop {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let Ok((stream, _)) = listener.accept() else {
                break;
            };
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let hold_body = claimed
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_ok();
            let gets_for_connection = std::sync::Arc::clone(&gets);
            let release_for_connection = std::sync::Arc::clone(&release_body);
            let stop_for_connection = std::sync::Arc::clone(&stop);
            std::thread::spawn(move || {
                handle_holding_download(
                    stream,
                    hold_body,
                    gets_for_connection,
                    release_for_connection,
                    stop_for_connection,
                    delay_response,
                );
            });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn handle_holding_download(
        mut stream: std::net::TcpStream,
        hold_body: bool,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        release_body: std::sync::Arc<std::sync::atomic::AtomicBool>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        delay_response: bool,
    ) {
        use std::io::{Read, Write};
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(2)));
        let mut header = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            match stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    header.push(byte[0]);
                    if header.ends_with(b"\r\n\r\n") || header.len() > 65_536 {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
        let text = String::from_utf8_lossy(&header);
        if !text
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("GET "))
        {
            return;
        }
        gets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if hold_body && delay_response {
            while !release_body.load(std::sync::atomic::Ordering::SeqCst)
                && !stop.load(std::sync::atomic::Ordering::SeqCst)
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let header = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(header);
            let _ = stream.write_all(b"abc");
            let _ = stream.flush();
            return;
        }
        if hold_body {
            let header = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n";
            if stream.write_all(header).is_err() || stream.flush().is_err() {
                return;
            }
            while !release_body.load(std::sync::atomic::Ordering::SeqCst)
                && !stop.load(std::sync::atomic::Ordering::SeqCst)
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let _ = stream.write_all(b"abc");
            let _ = stream.flush();
            return;
        }
        // A later caller must get a finished response while the first body is held.
        let body = b"abd";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }

    #[requires(true)]
    #[ensures(true)]
    fn directory_names(path: &Path) -> Vec<String> {
        let mut names = std::fs::read_dir(path)
            .expect("list the model directory")
            .map(|entry| {
                entry
                    .expect("read a model directory entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[requires(path.file_name().is_some())]
    #[ensures(ret.file_name().is_some_and(|name| name.to_string_lossy().ends_with(".downloadLock")))]
    fn download_lock_path(path: &Path) -> PathBuf {
        let mut name = path.file_name().expect("model file name").to_os_string();
        name.push(".downloadLock");
        path.with_file_name(name)
    }

    #[requires(true)]
    #[ensures(true)]
    fn serve_scripted_model_bodies(
        listener: std::net::TcpListener,
        bodies: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>>,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        use std::io::{Read, Write};
        loop {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
            let mut header = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                match stream.read(&mut byte) {
                    Ok(0) => break,
                    Ok(_) => {
                        header.push(byte[0]);
                        if header.ends_with(b"\r\n\r\n") || header.len() > 65_536 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let text = String::from_utf8_lossy(&header);
            if text
                .lines()
                .next()
                .is_some_and(|line| line.starts_with("GET "))
            {
                gets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            let body = bodies.lock().expect("scripted model bodies").pop_front();
            let (status, payload) = match body {
                Some(bytes) => ("200 OK", bytes),
                None => ("500 Internal Server Error", b"no scripted body".to_vec()),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(&payload);
            let _ = stream.flush();
        }
    }

    #[requires(true)]
    #[ensures(ret.native_size_bytes == 3)]
    #[ensures(ret.native_sha256 == sha256_hex_bytes(b"abc"))]
    fn tiny_download_spec() -> EmbeddingModelSpec {
        let mut spec = test_embedding_spec();
        spec.native_size_bytes = 3;
        spec.native_sha256 = sha256_hex_bytes(b"abc");
        spec
    }

    #[requires(!failure.is_empty())]
    #[ensures(true)]
    fn assert_rejected_download_then_good_model(first_body: &[u8], failure: &str) {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = tiny_download_spec();
        let path = dir.path().join("model.gguf");
        let (server, _guard) =
            ScriptedModelServer::start(vec![first_body.to_vec(), b"abc".to_vec()]);
        let mut progress = |_| {};
        let error = ensure_model_file_with_progress(&spec, &path, false, false, &mut progress)
            .expect_err("the first body is not the model");
        let text = error.to_string();
        assert!(
            matches!(error, EmbeddingError::InvalidModel { .. }),
            "{text}"
        );
        assert!(text.contains(failure), "{text}");
        assert!(!text.contains(INVALID_MODEL_REMEDY), "{text}");
        assert!(!path.exists(), "the bad download was published");
        let sibling = sibling_path_with_suffix(&path, FileSuffix::Download).expect("sibling");
        assert!(sibling.is_file(), "the rejected sibling is missing");
        ensure_model_file_with_progress(&spec, &path, false, false, &mut progress)
            .expect("the second body is the model");
        assert_eq!(std::fs::read(&path).expect("final model"), b"abc");
        assert!(!sibling.exists(), "the sibling remains after publication");
        assert_eq!(server.get_count(), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn second_download_reports_the_model_download_is_already_running() {
        const BUSY: &str = "another download of this model is running";
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = tiny_download_spec();
        let path = dir.path().join("model.gguf");
        let sibling = sibling_path_with_suffix(&path, FileSuffix::Download).expect("sibling");
        let lock_path = download_lock_path(&path);
        let (server, guard) = start_holding_download_server(false);
        let endpoint = server.endpoint();
        let (a_done, a_result) = std::sync::mpsc::channel();
        let a_spec = spec.clone();
        let a_path = path.clone();
        let a_endpoint = endpoint.clone();
        let a_thread = std::thread::spawn(move || {
            set_test_model_endpoint(Some(a_endpoint));
            let result = download_model_file(&a_spec, &a_path);
            let _ = a_done.send(result.map_err(|error| error.to_string()));
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if server.get_count() >= 1 && sibling.is_file() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            server.get_count() >= 1 && sibling.is_file(),
            "A did not open the sibling, gets {}",
            server.get_count()
        );
        let sibling_before = std::fs::read(&sibling).expect("sibling bytes");
        let names_before = directory_names(dir.path());
        let mut messages = Vec::new();
        for api in 0..6 {
            let (done, result) = std::sync::mpsc::channel();
            let b_spec = spec.clone();
            let b_path = path.clone();
            let b_endpoint = endpoint.clone();
            std::thread::spawn(move || {
                set_test_model_endpoint(Some(b_endpoint));
                let mut progress = |_| {};
                let download = match api {
                    0 => download_model_file(&b_spec, &b_path),
                    1 => download_model_file_with_progress(&b_spec, &b_path, &mut progress),
                    2 => ensure_model_file(&b_spec, &b_path, true),
                    3 => ensure_model_file_with_progress(
                        &b_spec,
                        &b_path,
                        true,
                        false,
                        &mut progress,
                    ),
                    4 => ensure_model_file(&b_spec, &b_path, false),
                    _ => ensure_model_file_with_progress(
                        &b_spec,
                        &b_path,
                        false,
                        false,
                        &mut progress,
                    ),
                };
                let text = match download {
                    Ok(()) => "published".to_owned(),
                    Err(error) => error.to_string(),
                };
                let _ = done.send(text);
            });
            messages.push(
                result
                    .recv_timeout(std::time::Duration::from_secs(3))
                    .unwrap_or_else(|_| format!("api {api} did not return")),
            );
        }
        assert_eq!(messages, vec![BUSY.to_owned(); 6]);
        assert_eq!(server.get_count(), 1, "B fetched the model");
        assert_eq!(
            std::fs::read(&sibling).expect("sibling bytes"),
            sibling_before
        );
        assert!(!path.exists(), "B created the model file");
        assert_eq!(directory_names(dir.path()), names_before);
        server.release_body();
        let published = a_result
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("A finished");
        assert_eq!(published, Ok(()), "A should publish abc");
        assert_eq!(std::fs::read(&path).expect("model"), b"abc");
        assert!(!sibling.exists(), "the sibling remains after publication");
        assert!(lock_path.is_file(), "the lock file stays in place");
        drop(server);
        drop(guard);
        let _ = a_thread.join();
        let (later, _guard) = ScriptedModelServer::start(vec![b"abd".to_vec()]);
        let error = ensure_model_file(&spec, &path, true).expect_err("abd is not the model");
        assert!(
            matches!(error, EmbeddingError::InvalidModel { .. }),
            "{error}"
        );
        assert_eq!(std::fs::read(&path).expect("model"), b"abc");
        assert!(
            lock_path.is_file(),
            "the lock file stays after the failed replacement"
        );
        assert!(!error.to_string().contains(INVALID_MODEL_REMEDY), "{error}");
        assert_eq!(later.get_count(), 1);
    }

    #[invariant(address.port() != 0)]
    #[derive(Debug)]
    struct MidBodyServer {
        address: std::net::SocketAddr,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl MidBodyServer {
        #[requires(true)]
        #[ensures(ret.starts_with("http://127.0.0.1:"))]
        fn endpoint(&self) -> String {
            format!("http://{}", self.address)
        }

        #[requires(true)]
        #[ensures(true)]
        fn get_count(&self) -> usize {
            self.gets.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[requires(truncated_responses > 0)]
    #[ensures(ret.0.address.port() != 0)]
    #[ensures(TEST_MODEL_ENDPOINT.with(|slot| {
        slot.borrow().as_deref() == Some(ret.0.endpoint().as_str())
    }))]
    fn start_mid_body_server(
        truncated_responses: usize,
    ) -> (MidBodyServer, TestModelEndpointGuard) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mid-body server");
        let address = listener.local_addr().expect("mid-body server address");
        let gets = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gets_for_thread = std::sync::Arc::clone(&gets);
        let stop_for_thread = std::sync::Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            serve_mid_body(
                listener,
                truncated_responses,
                gets_for_thread,
                stop_for_thread,
            );
        });
        let guard = TestModelEndpointGuard {
            address,
            stop,
            thread: Some(thread),
        };
        let server = new!(MidBodyServer {
            address: address,
            gets: gets,
        });
        set_test_model_endpoint(Some(server.endpoint()));
        (server, guard)
    }

    #[requires(true)]
    #[ensures(true)]
    fn serve_mid_body(
        listener: std::net::TcpListener,
        truncated_responses: usize,
        gets: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        use std::io::{Read, Write};
        loop {
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
            let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
            let mut header = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                match stream.read(&mut byte) {
                    Ok(0) => break,
                    Ok(_) => {
                        header.push(byte[0]);
                        if header.ends_with(b"\r\n\r\n") || header.len() > 65_536 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let text = String::from_utf8_lossy(&header);
            if !text
                .lines()
                .next()
                .is_some_and(|line| line.starts_with("GET "))
            {
                continue;
            }
            let index = gets.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if index < truncated_responses {
                // Declare three bytes and send one. The client read then fails.
                let header = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(header);
                let _ = stream.write_all(b"a");
                let _ = stream.flush();
                continue;
            }
            let body = b"abc";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(body);
            let _ = stream.flush();
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn short_download_leaves_the_destination_unpublished() {
        let spec = tiny_download_spec();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("model.gguf");
        std::fs::write(&path, b"abc").expect("previous model");
        let (server, _guard) = start_mid_body_server(2);
        let mut phases = Vec::new();
        let error = ensure_model_file_with_progress(&spec, &path, true, false, &mut |event| {
            phases.push(event.phase)
        })
        .expect_err("the body stops in the middle");
        assert!(
            matches!(error, EmbeddingError::Io { .. }),
            "a stopped body was treated as a finished file: {error}"
        );
        assert!(error.to_string().contains("failed to read"), "{error}");
        assert!(
            !phases.contains(&SetupProgressPhase::Complete),
            "a stopped download reached Complete: {error}"
        );
        assert_eq!(std::fs::read(&path).expect("previous model"), b"abc");
        phases.clear();
        std::fs::remove_file(&path).expect("remove the previous model");
        let error = ensure_model_file_with_progress(&spec, &path, false, false, &mut |event| {
            phases.push(event.phase)
        })
        .expect_err("the body stops in the middle");
        assert!(
            matches!(error, EmbeddingError::Io { .. }),
            "a stopped body was treated as a finished file: {error}"
        );
        assert!(
            !phases.contains(&SetupProgressPhase::Complete),
            "a stopped download reached Complete: {error}"
        );
        assert!(!path.exists(), "the stopped download was published");
        phases.clear();
        ensure_model_file_with_progress(&spec, &path, false, false, &mut |event| {
            phases.push(event.phase)
        })
        .expect("the full body is the model");
        assert_eq!(std::fs::read(&path).expect("model"), b"abc");
        assert!(phases.contains(&SetupProgressPhase::ValidatingModel));
        assert!(!phases.contains(&SetupProgressPhase::Complete));
        assert_eq!(server.get_count(), 3);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn remove_before_the_writer_opens_still_installs_the_model() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = tiny_download_spec();
        let path = dir.path().join("model.gguf");
        let sibling = sibling_path_with_suffix(&path, FileSuffix::Download).expect("sibling");
        std::fs::write(&path, b"old").expect("old model");
        std::fs::write(&sibling, b"stale").expect("stale sibling");
        let (server, guard) = start_holding_download_server(true);
        let endpoint = server.endpoint();
        let (done, result) = std::sync::mpsc::channel();
        let spec_for_thread = spec.clone();
        let path_for_thread = path.clone();
        let endpoint_for_thread = endpoint;
        let thread = std::thread::spawn(move || {
            set_test_model_endpoint(Some(endpoint_for_thread));
            let mut phases = Vec::new();
            let download = download_model_file_with_progress(
                &spec_for_thread,
                &path_for_thread,
                &mut |event| phases.push(event.phase),
            );
            let _ = done.send((download.is_ok(), phases));
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline && server.get_count() < 1 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(server.get_count(), 1, "the request did not arrive");
        assert_eq!(std::fs::read(&sibling).expect("stale sibling"), b"stale");
        std::fs::remove_file(&path).expect("remove the model");
        std::fs::remove_file(&sibling).expect("remove the sibling");
        server.release_body();
        let (ok, phases) = result
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the download finished");
        assert!(ok, "removal before the writer opened stopped the install");
        assert_eq!(std::fs::read(&path).expect("model"), b"abc");
        assert!(!sibling.exists(), "the sibling remains after publication");
        assert!(phases.contains(&SetupProgressPhase::ValidatingModel));
        assert!(!phases.contains(&SetupProgressPhase::Complete));
        drop(server);
        drop(guard);
        let _ = thread.join();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unlink_after_the_sibling_opens_returns_io() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = tiny_download_spec();
        let path = dir.path().join("model.gguf");
        let sibling = sibling_path_with_suffix(&path, FileSuffix::Download).expect("sibling");
        let (server, guard) = start_holding_download_server(false);
        let endpoint = server.endpoint();
        let (done, result) = std::sync::mpsc::channel();
        let spec_for_thread = spec.clone();
        let path_for_thread = path.clone();
        let endpoint_for_thread = endpoint;
        let thread = std::thread::spawn(move || {
            set_test_model_endpoint(Some(endpoint_for_thread));
            let mut phases = Vec::new();
            let download = ensure_model_file_with_progress(
                &spec_for_thread,
                &path_for_thread,
                false,
                false,
                &mut |event| phases.push(event.phase),
            );
            let report = match download {
                Ok(()) => "ok".to_owned(),
                Err(error) => format!(
                    "{}: {error}",
                    if matches!(error, EmbeddingError::Io { .. }) {
                        "io"
                    } else {
                        "other"
                    }
                ),
            };
            let _ = done.send((report, phases));
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline && !sibling.is_file() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(sibling.is_file(), "the writer did not open the sibling");
        std::fs::remove_file(&sibling).expect("unlink the sibling");
        server.release_body();
        let (report, phases) = result
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the download finished");
        assert!(
            report.starts_with("io:"),
            "a removed sibling was not an I/O error: {report}"
        );
        assert!(!path.exists(), "the removed sibling was published");
        assert!(!sibling.exists(), "the sibling name returned");
        assert!(!phases.contains(&SetupProgressPhase::Complete));
        drop(server);
        drop(guard);
        let _ = thread.join();
        let mut phases = Vec::new();
        let (retry, _retry_guard) = ScriptedModelServer::start(vec![b"abc".to_vec()]);
        ensure_model_file_with_progress(&spec, &path, false, false, &mut |event| {
            phases.push(event.phase)
        })
        .expect("the retry installs the model");
        assert_eq!(std::fs::read(&path).expect("model"), b"abc");
        assert!(!phases.contains(&SetupProgressPhase::Complete));
        assert_eq!(retry.get_count(), 1);
    }

    // Exactly one stage fails. The bytes go to the real sibling file.
    #[invariant(self.fail_write as u8 + self.fail_flush as u8 + self.fail_sync as u8 == 1)]
    #[derive(Debug)]
    struct FailingWriter {
        fail_write: bool,
        fail_flush: bool,
        fail_sync: bool,
        // The validated wrapper has no mutable field access.
        inner: std::cell::RefCell<std::io::BufWriter<std::fs::File>>,
    }

    impl std::io::Write for FailingWriter {
        #[requires(true)]
        #[ensures(true)]
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.fail_write {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "no space left on device",
                ));
            }
            self.inner.borrow_mut().write(buf)
        }

        #[requires(true)]
        #[ensures(true)]
        fn flush(&mut self) -> std::io::Result<()> {
            if self.fail_flush {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "no space left on device",
                ));
            }
            self.inner.borrow_mut().flush()
        }
    }

    #[contract_trait]
    impl StagedWriter for FailingWriter {
        #[requires(!path.as_os_str().is_empty())]
        #[ensures(true)]
        fn sync_staged(&self, path: &Path) -> Result<(), EmbeddingError> {
            if self.fail_sync {
                return Err(EmbeddingError::Io {
                    context: format!("failed to sync `{}`", path.display()),
                    source: std::io::Error::new(
                        std::io::ErrorKind::StorageFull,
                        "no space left on device",
                    ),
                });
            }
            sync_file(self.inner.borrow().get_ref(), path)
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn full_disk_during_model_install_keeps_the_destination() {
        let stages = [
            (true, false, false, "failed to write"),
            (false, true, false, "failed to flush"),
            (false, false, true, "failed to sync"),
        ];
        for (fail_write, fail_flush, fail_sync, context) in stages {
            for previous in [Some(b"abc".as_slice()), None] {
                let dir = tempfile::tempdir().expect("tempdir");
                let spec = tiny_download_spec();
                let path = dir.path().join("model.gguf");
                if let Some(bytes) = previous {
                    std::fs::write(&path, bytes).expect("previous model");
                }
                let partial =
                    sibling_path_with_suffix(&path, FileSuffix::Download).expect("sibling");
                let file = std::fs::File::create(&partial).expect("sibling file");
                let mut reader = std::io::Cursor::new(b"abc".as_slice());
                let mut writer = new!(FailingWriter {
                    fail_write: fail_write,
                    fail_flush: fail_flush,
                    fail_sync: fail_sync,
                    inner: std::cell::RefCell::new(std::io::BufWriter::new(file)),
                });
                let mut phases = Vec::new();
                let error = publish_model_from_reader(
                    &spec,
                    &mut reader,
                    &mut writer,
                    "memory",
                    &partial,
                    &path,
                    Some(3),
                    false,
                    &mut |event| phases.push(event.phase),
                )
                .expect_err("the disk is full");
                let text = error.to_string();
                assert!(matches!(error, EmbeddingError::Io { .. }), "{text}");
                assert!(text.contains("no space left on device"), "{text}");
                assert!(text.contains(context), "{text}");
                assert!(
                    !phases.contains(&SetupProgressPhase::Complete),
                    "a full disk reached Complete: {text}"
                );
                let staged = std::fs::read(&partial).expect("sibling bytes");
                if fail_sync {
                    assert_eq!(staged, b"abc");
                } else {
                    assert!(staged.is_empty(), "{context}: {staged:?}");
                }
                match previous {
                    Some(bytes) => assert_eq!(std::fs::read(&path).expect("previous model"), bytes),
                    None => assert!(!path.exists(), "a failed install created the model"),
                }
                assert!(partial.exists(), "the retry has no sibling");
                if path.exists() {
                    std::fs::remove_file(&path).expect("clear the destination");
                }
                phases.clear();
                let (server, _guard) = ScriptedModelServer::start(vec![b"abc".to_vec()]);
                ensure_model_file_with_progress(&spec, &path, false, false, &mut |event| {
                    phases.push(event.phase)
                })
                .expect("the retry installs the model");
                assert_eq!(std::fs::read(&path).expect("model"), b"abc");
                assert!(!partial.exists(), "the sibling remains after publication");
                assert!(!phases.contains(&SetupProgressPhase::Complete));
                assert_eq!(server.get_count(), 1, "{context}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ensure_rejects_a_bad_download_and_fetches_the_model_again() {
        assert_eq!(WIFI_PAGE.len(), 29);
        assert_rejected_download_then_good_model(WIFI_PAGE, "is 29 bytes, expected 3");
        assert_rejected_download_then_good_model(b"abd", "SHA-256");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn public_download_keeps_the_good_model_when_the_replacement_is_invalid() {
        let spec = tiny_download_spec();
        for body in [b"abd".as_slice(), b"ab".as_slice()] {
            for api in 0..4 {
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("model.gguf");
                std::fs::write(&path, b"abc").expect("existing model");
                let (server, _guard) = ScriptedModelServer::start(vec![body.to_vec()]);
                let mut progress = |_| {};
                let result = match api {
                    0 => download_model_file(&spec, &path),
                    1 => download_model_file_with_progress(&spec, &path, &mut progress),
                    2 => ensure_model_file(&spec, &path, true),
                    _ => ensure_model_file_with_progress(&spec, &path, true, false, &mut progress),
                };
                let error = result.expect_err("the replacement is not the model");
                assert!(
                    matches!(error, EmbeddingError::InvalidModel { .. }),
                    "{error}"
                );
                assert_eq!(std::fs::read(&path).expect("final model"), b"abc");
                assert_eq!(
                    server.get_count(),
                    1,
                    "api {api} did not fetch the replacement"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn existing_invalid_model_keeps_the_file_and_names_the_remedy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = tiny_download_spec();
        let path = dir.path().join("model.gguf");
        std::fs::write(&path, b"abd").expect("existing model");
        let (server, _guard) = ScriptedModelServer::start(Vec::new());
        let error = ensure_model_file(&spec, &path, false).expect_err("the file is not the model");
        let text = error.to_string();
        assert!(
            matches!(error, EmbeddingError::InvalidModel { .. }),
            "{text}"
        );
        assert!(text.contains("SHA-256"), "{text}");
        assert!(text.contains(&path.display().to_string()), "{text}");
        assert!(text.ends_with(INVALID_MODEL_REMEDY), "{text}");
        assert_eq!(std::fs::read(&path).expect("unchanged model"), b"abd");
        assert_eq!(server.get_count(), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn skipped_hash_rejects_the_wrong_size_and_fetches_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = tiny_download_spec();
        let path = dir.path().join("model.gguf");
        let (server, _guard) = ScriptedModelServer::start(vec![b"ab".to_vec(), b"abd".to_vec()]);
        let mut progress = |_| {};
        let error = ensure_model_file_with_progress(&spec, &path, false, true, &mut progress)
            .expect_err("the first body has the wrong size");
        let text = error.to_string();
        assert!(
            matches!(error, EmbeddingError::InvalidModel { .. }),
            "{text}"
        );
        assert!(text.contains("is 2 bytes, expected 3"), "{text}");
        assert!(!path.exists(), "the short download was published");
        let sibling = sibling_path_with_suffix(&path, FileSuffix::Download).expect("sibling");
        assert!(sibling.is_file(), "the rejected sibling is missing");
        ensure_model_file_with_progress(&spec, &path, false, true, &mut progress)
            .expect("the second body has the right size");
        assert_eq!(std::fs::read(&path).expect("final model"), b"abd");
        assert!(!sibling.exists(), "the sibling remains after publication");
        assert_eq!(server.get_count(), 2);
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|path| !path.as_os_str().is_empty()) || ret.is_err())]
    fn test_work_root(
        index_root: &Path,
        spec: &EmbeddingModelSpec,
        dictionary: &Dictionary<'_>,
        cll_chunks: &[CllSearchChunk],
    ) -> Result<PathBuf, EmbeddingError> {
        let pack_id = deterministic_pack_id(
            &spec.input_format_version,
            &spec.model_revision,
            &spec.native_sha256,
            &dictionary_fingerprint(dictionary),
            &cll_fingerprint(cll_chunks),
        );
        sibling_path_with_suffix(
            &pack_root(index_root, &spec.model_key, &pack_id),
            FileSuffix::Temporary,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn first_positive_index_progress(progress: &[SetupProgress]) -> Option<u64> {
        progress
            .iter()
            .filter(|progress| progress.phase == SetupProgressPhase::Indexing)
            .filter_map(|progress| progress.loaded)
            .find(|loaded| *loaded > 0)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn retrieval_prefixes_match_f2llm() {
        assert_eq!(
            build_retrieval_query_input("klama"),
            "Instruct: Given a question, retrieve passages that can help answer the question.\nQuery: klama"
        );
        assert_eq!(
            build_retrieval_document_input("goer", "klama"),
            "title: klama | text: goer"
        );
        assert_eq!(
            build_retrieval_document_input("goer", " "),
            "title: none | text: goer"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn default_native_model_url_uses_pinned_gguf_revision() {
        let spec = EmbeddingModelSpec::default_f2llm();
        assert_eq!(spec.model_revision, DEFAULT_MODEL_REVISION);
        assert_eq!(spec.input_format_version, DEFAULT_INPUT_FORMAT_VERSION);
        assert_ne!(spec.native_hf_revision, spec.model_revision);
        assert_eq!(
            model_download_url(&spec),
            "https://huggingface.co/mradermacher/F2LLM-v2-330M-GGUF/resolve/03158c3a78ea1c7a7eea2d6829c49e3f1d63f85f/F2LLM-v2-330M.Q4_K_M.gguf"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_model_table_supports_web_size_family() {
        let cases = [
            ("f2llm-v2-80m-q4-k-m-320", 320, 79_111_968),
            ("f2llm-v2-160m-q4-k-m-640", 640, 151_808_704),
            (DEFAULT_MODEL_KEY, DEFAULT_MODEL_DIMENSIONS, 286_198_400),
            ("f2llm-v2-0.6b-q4-k-m-1024", 1024, 396_706_560),
        ];
        for (model_key, dimensions, size_bytes) in cases {
            let spec = model_spec(model_key).expect("native model spec");
            assert_eq!(spec.model_key, model_key);
            assert_eq!(spec.dimensions, dimensions);
            assert_eq!(spec.native_size_bytes, size_bytes);
            assert!(spec.input_format_version.contains("q4-k-m"));
            assert_eq!(spec.web_dtype, "q4");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn temporary_sibling_paths_preserve_dotted_pack_ids() {
        let path = Path::new("models/f2llm-v2-0.6b-q4-k-m-1024/packs/f2llm-v2-0.6b-pack");
        let sibling = sibling_path_with_suffix(path, FileSuffix::Temporary).expect("sibling path");
        assert_eq!(
            sibling,
            PathBuf::from("models/f2llm-v2-0.6b-q4-k-m-1024/packs/f2llm-v2-0.6b-pack.tmp")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn progress_percent_handles_empty_and_complete_totals() {
        assert_eq!(progress_percent(0, 0), None);
        assert_eq!(progress_percent(25, 100), Some(25));
        assert_eq!(progress_percent(100, 100), Some(100));
    }

    #[requires(true)]
    #[ensures(ret.dimensions == 4)]
    fn sample_pack_manifest() -> EmbeddingPackManifest {
        EmbeddingPackManifest {
            vector_space: native_vector_space_key(),
            model_sha256: None,
            build_provenance: None,
            legacy_adoption: None,
            vector_parameters: None,
            schema_version: INDEX_SCHEMA_VERSION,
            model_key: DEFAULT_MODEL_KEY.to_owned(),
            model_revision: DEFAULT_MODEL_REVISION.to_owned(),
            pack_id: "pack".to_owned(),
            input_format_version: DEFAULT_INPUT_FORMAT_VERSION.to_owned(),
            built_by: EmbeddingRuntime {
                runtime: "test".to_owned(),
                version: "test".to_owned(),
            },
            dimensions: 4,
            element_type: "f32le".to_owned(),
            normalized: true,
            distance: "dot".to_owned(),
            compatible_query_runtimes: vec![EmbeddingRuntime {
                runtime: "llama-cpp-4".to_owned(),
                version: LLAMA_CPP_4_RUNTIME_VERSION.to_owned(),
            }],
            corpora: vec![CorpusManifest {
                corpus_id: VLACKU_CORPUS_ID.to_owned(),
                input_format_version: DEFAULT_INPUT_FORMAT_VERSION.to_owned(),
                fingerprint: "f".repeat(64),
                row_count: 0,
                dimensions: 4,
                items_url: "corpora/vlacku-en/items.json".to_owned(),
                items_sha256: "0".repeat(64),
                shards: Vec::new(),
            }],
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn missing_catalog_returns_missing_compatible_pack() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error =
            read_latest_pack_manifest(dir.path(), DEFAULT_MODEL_KEY).expect_err("missing catalog");
        assert!(matches!(
            error,
            EmbeddingError::MissingCompatiblePack { .. }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn catalog_pointing_to_missing_manifest_returns_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = EmbeddingModelSpec::default_f2llm();
        write_catalog(dir.path(), &spec, "missing-pack").expect("catalog");

        let error =
            read_latest_pack_manifest(dir.path(), &spec.model_key).expect_err("missing manifest");
        assert!(matches!(error, EmbeddingError::MissingIndexFile { .. }));
        assert!(error.to_string().contains("manifest"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn index_file_check_distinguishes_absence_from_other_failures() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let error = require_index_file(&missing, "index file").unwrap_err();
        assert!(matches!(error, EmbeddingError::MissingIndexFile { .. }));
        assert_eq!(
            error.to_string(),
            format!("index file `{}` is missing", missing.display())
        );
        let parent = dir.path().join("regular-file");
        std::fs::write(&parent, b"x").unwrap();
        let invalid = parent.join("child");
        let error = require_index_file(&invalid, "index file").unwrap_err();
        assert!(matches!(error, EmbeddingError::InvalidIndex { .. }));
        assert_eq!(
            error.to_string(),
            format!("index file `{}` is missing", invalid.display())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_pack_remote_paths_reject_reserved_manifest_child_path() {
        for path in ["manifest.json", "MANIFEST.JSON"] {
            let mut manifest = sample_pack_manifest();
            manifest.corpora[0].items_url = path.to_owned();
            let error = native_pack_remote_paths(&manifest).expect_err("reserved path");

            assert!(matches!(error, EmbeddingError::InvalidIndex { .. }));
            assert!(error.to_string().contains("manifest.json"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_pack_remote_paths_reject_empty_child_path() {
        let mut manifest = sample_pack_manifest();
        manifest.corpora[0].items_url.clear();
        let error = native_pack_remote_paths(&manifest).expect_err("empty path");

        assert!(matches!(error, EmbeddingError::InvalidIndex { .. }));
        assert!(error.to_string().contains("must not be empty"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_pack_missing_items_or_shards_returns_pathful_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pack_dir = dir.path().join("pack");
        std::fs::create_dir_all(&pack_dir).expect("pack dir");
        let missing_items_manifest = sample_pack_manifest();
        write_json_file(&pack_dir.join("manifest.json"), &missing_items_manifest)
            .expect("missing items manifest");
        let error = validate_pack_dir(&pack_dir).expect_err("missing items");
        assert!(matches!(error, EmbeddingError::MissingIndexFile { .. }));
        assert!(error.to_string().contains("items.json"));

        let items_dir = pack_dir.join("corpora").join(VLACKU_CORPUS_ID);
        std::fs::create_dir_all(&items_dir).expect("items dir");
        let items: Vec<DictionaryEmbeddingItem> = Vec::new();
        let items_path = items_dir.join("items.json");
        write_json_file(&items_path, &items).expect("items");
        let items_sha256 = sha256_hex_file(&items_path).expect("items sha");
        let missing_shard_manifest = EmbeddingPackManifest {
            corpora: vec![CorpusManifest {
                items_sha256,
                shards: vec![VectorShardManifest {
                    url: format!("corpora/{VLACKU_CORPUS_ID}/vectors-0000.f32"),
                    byte_len: 0,
                    sha256: "0".repeat(64),
                }],
                ..missing_items_manifest.corpora[0].clone()
            }],
            ..missing_items_manifest
        };
        write_json_file(&pack_dir.join("manifest.json"), &missing_shard_manifest)
            .expect("missing shard manifest");
        let error = validate_pack_dir(&pack_dir).expect_err("missing shard");
        assert!(error.to_string().contains("vectors-0000.f32"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_embedding_input_uses_title_definition_and_glosses() {
        let dictionary = jbotci_dictionary_data::english();
        let entry = dictionary
            .entries()
            .iter()
            .find(|entry| entry.word == "klama")
            .expect("klama entry");
        let input = dictionary_embedding_input(entry);

        assert!(input.starts_with("title: klama | text: "));
        assert!(input.contains("come"));
        assert!(input.contains("go"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pack_paths_include_schema_model_and_pack() {
        let root = Path::new("/tmp/jbotci-index");
        assert_eq!(
            catalog_path(root).expect("catalog"),
            root.join("v1/catalog.json")
        );
        assert_eq!(
            pack_root(root, DEFAULT_MODEL_KEY, "pack-a"),
            root.join("v1")
                .join("models")
                .join(DEFAULT_MODEL_KEY)
                .join("packs")
                .join("pack-a")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vectors_rank_by_dot_product_then_row_index() {
        let values = vec![1.0, 0.0, 0.8, 0.6, 1.0, 0.0];
        let hits = top_vector_hits(&values, 2, &[1.0, 0.0], 3, 3).unwrap();
        assert_eq!(
            hits.iter().map(|hit| hit.row_index).collect::<Vec<_>>(),
            [0, 2, 1]
        );

        let limited_hits = top_vector_hits(&values, 2, &[1.0, 0.0], 3, 2).unwrap();
        assert_eq!(
            limited_hits
                .iter()
                .map(|hit| hit.row_index)
                .collect::<Vec<_>>(),
            [0, 2]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn filtered_vectors_rank_before_allocating_full_result_set() {
        let values = vec![1.0, 0.0, 0.7, 0.0, 0.9, 0.0, 0.8, 0.0];
        let hits =
            top_vector_hits_by_row(&values, 2, &[1.0, 0.0], 4, 2, |row_index| row_index != 0)
                .unwrap();
        assert_eq!(
            hits.iter().map(|hit| hit.row_index).collect::<Vec<_>>(),
            [2, 3]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vector_shards_round_trip_and_validate_hashes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let corpus_dir = dir.path().join("corpora/test");
        let values = vec![1.0, 0.0, 0.0, 1.0];
        let shards = write_vector_shards(
            &corpus_dir,
            "corpora/test",
            &values,
            2,
            NonZeroUsize::new(8).expect("nonzero"),
        )
        .expect("write shards");
        let corpus = CorpusManifest {
            corpus_id: "test".to_owned(),
            input_format_version: DEFAULT_INPUT_FORMAT_VERSION.to_owned(),
            fingerprint: "f".repeat(64),
            row_count: 2,
            dimensions: 2,
            items_url: "items.json".to_owned(),
            items_sha256: "0".repeat(64),
            shards,
        };
        let actual = read_vector_shards(dir.path(), &corpus, 2).expect("read shards");
        assert_eq!(actual, values);
        assert_eq!(corpus.shards.len(), 2);
        assert!(corpus.shards.iter().all(|shard| shard.byte_len == 8));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vector_shards_reject_dimension_and_hash_mismatches() {
        let dir = tempfile::tempdir().expect("tempdir");
        let corpus_dir = dir.path().join("corpora/test");
        let values = vec![1.0, 0.0, 0.0, 1.0];
        let shards = write_vector_shards(
            &corpus_dir,
            "corpora/test",
            &values,
            2,
            NonZeroUsize::new(16).expect("nonzero"),
        )
        .expect("write shards");
        let corpus = CorpusManifest {
            corpus_id: "test".to_owned(),
            input_format_version: DEFAULT_INPUT_FORMAT_VERSION.to_owned(),
            fingerprint: "f".repeat(64),
            row_count: 2,
            dimensions: 2,
            items_url: "items.json".to_owned(),
            items_sha256: "0".repeat(64),
            shards,
        };

        let dimension_error = read_vector_shards(dir.path(), &corpus, 3).expect_err("dimension");
        assert!(matches!(
            dimension_error,
            EmbeddingError::DimensionMismatch {
                expected: 3,
                actual: 2
            }
        ));

        let mut bad_hash = corpus.clone();
        bad_hash.shards[0].sha256 = "1".repeat(64);
        let hash_error = read_vector_shards(dir.path(), &bad_hash, 2).expect_err("hash");
        assert!(hash_error.to_string().contains("SHA-256 mismatch"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fake_backend_builds_pack_manifest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let entries = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..2];
        let mut backend = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        let report =
            build_embedding_pack(&mut backend, entries, cll_chunks, dir.path(), &spec, false)
                .expect("build pack");
        assert_eq!(report.index_source, SetupIndexSource::BuiltLocal);
        let manifest_path =
            pack_root(dir.path(), &spec.model_key, &report.pack_id).join("manifest.json");
        let manifest: EmbeddingPackManifest = read_json_file(&manifest_path).expect("manifest");
        assert_eq!(manifest.dimensions, 4);
        assert_eq!(manifest.corpora.len(), 2);
        let vlacku_corpus = manifest
            .corpora
            .iter()
            .find(|corpus| corpus.corpus_id == VLACKU_CORPUS_ID)
            .expect("vlacku corpus");
        let items_path =
            pack_root(dir.path(), &spec.model_key, &report.pack_id).join(&vlacku_corpus.items_url);
        let items: Vec<DictionaryEmbeddingItem> =
            read_json_file(&items_path).expect("dictionary items");
        assert!(items.iter().any(|item| item.kind == "gismu"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn existing_pack_reuse_reports_reused_source() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..2];
        let spec = test_embedding_spec();
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            dictionary,
            cll_chunks,
            dir.path(),
            &spec,
            false,
        )
        .expect("build pack");

        let mut progress = |_| {};
        let report = reuse_existing_embedding_pack_with_progress(
            dictionary,
            cll_chunks,
            dir.path(),
            &spec,
            &mut progress,
        )
        .expect("reuse check")
        .expect("existing pack");
        assert_eq!(report.index_source, SetupIndexSource::Reused);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn remote_pack_child_urls_are_manifest_relative() {
        let url = remote_pack_child_url(
            "https://assets.example/embeddings/gguf/v1",
            "models/f2llm/packs/pack-a/manifest.json",
            "corpora/vlacku-en/items.json",
        )
        .expect("child URL");
        assert_eq!(
            url,
            "https://assets.example/embeddings/gguf/v1/models/f2llm/packs/pack-a/corpora/vlacku-en/items.json"
        );

        let error = remote_pack_child_url(
            "https://assets.example/embeddings/gguf/v1",
            "models/f2llm/packs/pack-a/manifest.json",
            "../items.json",
        )
        .expect_err("reject parent traversal");
        assert!(matches!(error, EmbeddingError::InvalidIndex { .. }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn force_rebuild_reuses_existing_native_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..3];
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        let mut first = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        let total_rows = dictionary.entries().len() + cll_chunks.len();
        let mut first_progress = Vec::new();
        {
            let mut progress = |progress| first_progress.push(progress);
            build_embedding_pack_with_progress(
                &mut first,
                dictionary,
                cll_chunks,
                dir.path(),
                &spec,
                false,
                &mut progress,
            )
            .expect("initial pack");
        }
        assert_eq!(first.calls, total_rows);
        assert!(first_progress.iter().any(|progress| {
            progress.phase == SetupProgressPhase::Indexing
                && progress.loaded == Some(total_rows as u64)
                && progress.total == Some(total_rows as u64)
        }));

        let mut second = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        let mut second_progress = Vec::new();
        {
            let mut progress = |progress| second_progress.push(progress);
            build_embedding_pack_with_progress(
                &mut second,
                dictionary,
                cll_chunks,
                dir.path(),
                &spec,
                true,
                &mut progress,
            )
            .expect("force rebuild");
        }
        assert_eq!(second.calls, 0);
        assert!(second_progress.iter().any(|progress| {
            progress.phase == SetupProgressPhase::Indexing
                && progress.loaded == Some(total_rows as u64)
                && progress.total == Some(total_rows as u64)
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incremental_native_pack_matches_full_after_rows_change_move_and_disappear() {
        let dir = tempfile::tempdir().expect("tempdir");
        let incremental = dir.path().join("incremental");
        let full = dir.path().join("full");
        // Empty dictionary keeps this integration test small. Both corpora use
        // the same chunk writer, and the web test covers dictionary edits too.
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        dictionary.validate().expect("empty dictionary is valid");
        let chunks = &jbotci_cll::embedded_cll_site().expect("CLL").search_chunks;
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        let mut backend = ContentHashBackend { calls: 0 };
        build_embedding_pack_with_progress(
            &mut backend,
            &dictionary,
            &chunks[..3],
            &incremental,
            &spec,
            false,
            &mut |_| {},
        )
        .expect("previous pack");
        assert_eq!(backend.calls, 3);
        let new_chunks = vec![
            chunks[1]
                .clone()
                .with_data(data! { text: "changed embedding input".to_owned() }),
            chunks[0].clone(),
            chunks[3].clone(),
        ];
        backend.calls = 0;
        let incremental_report = build_embedding_pack_with_progress(
            &mut backend,
            &dictionary,
            &new_chunks,
            &incremental,
            &spec,
            false,
            &mut |_| {},
        )
        .expect("incremental pack");
        assert_eq!(
            backend.calls, 2,
            "only changed and added inputs reach the backend"
        );
        backend.calls = 0;
        build_embedding_pack_with_progress(
            &mut backend,
            &dictionary,
            &new_chunks,
            &full,
            &spec,
            false,
            &mut |_| {},
        )
        .expect("full pack");
        assert_eq!(backend.calls, 3);
        let (incremental_pack, incremental_manifest) =
            read_latest_pack_manifest(&incremental, &spec.model_key).expect("incremental manifest");
        let (full_pack, full_manifest) =
            read_latest_pack_manifest(&full, &spec.model_key).expect("full manifest");
        assert_eq!(incremental_manifest, full_manifest);
        assert_eq!(
            fs::read(incremental_pack.join("manifest.json")).unwrap(),
            fs::read(full_pack.join("manifest.json")).unwrap()
        );
        assert_eq!(incremental_report.row_counts[1].reused, 1);
        assert_eq!(incremental_report.row_counts[1].embedded, 2);
        assert_eq!(
            pack_file_tree(&incremental_pack),
            pack_file_tree(&full_pack)
        );
        let shard = full_manifest
            .corpora
            .iter()
            .flat_map(|corpus| &corpus.shards)
            .next()
            .unwrap();
        let original = full_pack.join(&shard.url);
        let compressed = sibling_path_with_suffix(&original, FileSuffix::Brotli).unwrap();
        fs::write(&compressed, b"truncated").unwrap();
        assert!(validate_pack_dir(&full_pack).is_err());
        write_brotli_sibling(&original).unwrap();
        validate_pack_dir(&full_pack).unwrap();
        let bytes = fs::read(&original).unwrap();
        fs::write(&original, b"other content").unwrap();
        write_brotli_sibling(&original).unwrap();
        fs::write(&original, bytes).unwrap();
        assert!(validate_pack_dir(&full_pack).is_err());
    }

    #[requires(root.is_dir())]
    #[ensures(true)]
    fn pack_file_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut directories = vec![root.to_path_buf()];
        while let Some(directory) = directories.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    directories.push(path);
                } else {
                    files.insert(
                        path.strip_prefix(root).unwrap().to_path_buf(),
                        fs::read(path).unwrap(),
                    );
                }
            }
        }
        files
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_reuse_refuses_incompatible_metadata_and_corrupt_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().expect("CLL").search_chunks[..3];
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        let mut backend = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        build_embedding_pack_with_progress(
            &mut backend,
            &dictionary,
            chunks,
            dir.path(),
            &spec,
            false,
            &mut |_| {},
        )
        .expect("pack");
        let reuse = validate_native_reuse_source(dir.path(), &spec).expect("valid source");
        let root = &reuse.pack_dir;
        let manifest = &reuse.manifest;
        let path = root.join("manifest.json");
        for field in ["model_key", "model_revision", "dimensions", "element_type"] {
            let mut value = serde_json::to_value(&manifest).expect("manifest value");
            value[field] = match field {
                "dimensions" => serde_json::json!(5),
                _ => serde_json::json!("other"),
            };
            write_json_file(&path, &value).expect("write incompatible manifest");
            assert!(
                validate_native_reuse_source(dir.path(), &spec).is_err(),
                "{field}"
            );
            assert!(
                load_reusable_native_source(dir.path(), &spec).is_err(),
                "{field}"
            );
        }
        write_json_file(&path, &manifest).expect("restore manifest");
        let cll = manifest_corpus(&manifest, CUKTA_CORPUS_ID).expect("CLL corpus");
        for relative in [&cll.items_url, &cll.shards[0].url] {
            let path = root.join(relative);
            let original = fs::read(&path).expect("original file");
            let mut corrupt = original.clone();
            corrupt[0] ^= 1;
            fs::write(&path, &corrupt).expect("corrupt file");
            let error =
                validate_native_reuse_source(dir.path(), &spec).expect_err("corrupt source");
            assert!(error.to_string().contains("SHA-256 mismatch"), "{error}");
            assert!(load_reusable_native_source(dir.path(), &spec).is_err());
            fs::write(&path, &original).expect("restore file");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_setup_resumes_completed_dictionary_chunks_after_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..3];
        let spec = test_embedding_spec();
        let fail_after = NATIVE_VECTOR_CHUNK_ROWS + 17;
        let mut failing = FailingBackend {
            dimensions: 4,
            calls: 0,
            fail_after,
        };
        let mut failed_progress = Vec::new();
        {
            let mut progress = |progress| failed_progress.push(progress);
            let error = build_embedding_pack_with_progress(
                &mut failing,
                dictionary,
                cll_chunks,
                dir.path(),
                &spec,
                false,
                &mut progress,
            )
            .expect_err("interrupted build");
            assert!(matches!(error, EmbeddingError::Backend { .. }));
        }
        assert_eq!(failing.calls, fail_after);
        let work_root =
            test_work_root(dir.path(), &spec, dictionary, cll_chunks).expect("work root");
        assert!(
            native_partial_checkpoint_path(&work_root).is_file(),
            "interrupted build should leave a checkpoint"
        );

        let total_rows = dictionary.entries().len() + cll_chunks.len();
        let mut retry = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        let mut retry_progress = Vec::new();
        {
            let mut progress = |progress| retry_progress.push(progress);
            build_embedding_pack_with_progress(
                &mut retry,
                dictionary,
                cll_chunks,
                dir.path(),
                &spec,
                false,
                &mut progress,
            )
            .expect("resumed build");
        }
        assert_eq!(retry.calls, total_rows - NATIVE_VECTOR_CHUNK_ROWS);
        assert_eq!(
            first_positive_index_progress(&retry_progress),
            Some(NATIVE_VECTOR_CHUNK_ROWS as u64)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_setup_resumes_dictionary_and_cll_chunks_after_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        assert!(cll_site.search_chunks.len() > NATIVE_VECTOR_CHUNK_ROWS + 17);
        let cll_chunks = &cll_site.search_chunks[..NATIVE_VECTOR_CHUNK_ROWS + 17];
        let spec = test_embedding_spec();
        let dictionary_rows = dictionary.entries().len();
        let fail_after = dictionary_rows + NATIVE_VECTOR_CHUNK_ROWS + 9;
        let mut failing = FailingBackend {
            dimensions: 4,
            calls: 0,
            fail_after,
        };
        {
            let mut progress = |_| {};
            let error = build_embedding_pack_with_progress(
                &mut failing,
                dictionary,
                cll_chunks,
                dir.path(),
                &spec,
                false,
                &mut progress,
            )
            .expect_err("interrupted CLL build");
            assert!(matches!(error, EmbeddingError::Backend { .. }));
        }
        assert_eq!(failing.calls, fail_after);

        let total_rows = dictionary_rows + cll_chunks.len();
        let reusable_rows = dictionary_rows + NATIVE_VECTOR_CHUNK_ROWS;
        let mut retry = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        build_embedding_pack(&mut retry, dictionary, cll_chunks, dir.path(), &spec, false)
            .expect("resumed CLL build");
        assert_eq!(retry.calls, total_rows - reusable_rows);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_setup_ignores_incompatible_partial_checkpoint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..3];
        let spec = test_embedding_spec();
        let mut failing = FailingBackend {
            dimensions: 4,
            calls: 0,
            fail_after: NATIVE_VECTOR_CHUNK_ROWS + 1,
        };
        {
            let mut progress = |_| {};
            build_embedding_pack_with_progress(
                &mut failing,
                dictionary,
                cll_chunks,
                dir.path(),
                &spec,
                false,
                &mut progress,
            )
            .expect_err("interrupted build");
        }
        let work_root =
            test_work_root(dir.path(), &spec, dictionary, cll_chunks).expect("work root");
        let checkpoint_path = native_partial_checkpoint_path(&work_root);
        let mut checkpoint: NativePartialBuildCheckpoint =
            read_json_file(&checkpoint_path).expect("checkpoint");
        checkpoint.model_revision.push_str("-stale");
        write_native_partial_checkpoint(&checkpoint_path, &checkpoint).expect("corrupt checkpoint");

        let total_rows = dictionary.entries().len() + cll_chunks.len();
        let mut retry = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        build_embedding_pack(&mut retry, dictionary, cll_chunks, dir.path(), &spec, false)
            .expect("rebuilt after incompatible checkpoint");
        assert_eq!(retry.calls, total_rows);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_resume_checks_model_hash_and_matches_uninterrupted_artifacts() {
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let site = jbotci_cll::embedded_cll_site().unwrap();
        let chunks = &site.search_chunks[..NATIVE_VECTOR_CHUNK_ROWS + 7];
        let spec = test_embedding_spec();
        for change in [
            "none",
            "model_sha256",
            "native_sha256",
            "layout",
            "window",
            "pooling",
            "backend-version",
            "unverified",
            "corpus",
            "missing",
            "corrupt",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let full = tempfile::tempdir().unwrap();
            let mut failing = FailingBackend {
                dimensions: 4,
                calls: 0,
                fail_after: NATIVE_VECTOR_CHUNK_ROWS + 1,
            };
            build_embedding_pack_with_reuse(
                &mut failing,
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                true,
                None,
                &mut |_| {},
            )
            .expect_err("interruption");
            let work = test_work_root(dir.path(), &spec, &dictionary, chunks).unwrap();
            let path = native_partial_checkpoint_path(&work);
            let mut checkpoint: NativePartialBuildCheckpoint = read_json_file(&path).unwrap();
            match change {
                "model_sha256" => checkpoint.model_sha256 = Some("other-model".to_owned()),
                "unverified" => checkpoint.model_sha256 = None,
                "native_sha256" => checkpoint.native_sha256 = "other-pinned-model".to_owned(),
                "layout" => checkpoint.chunk_rows += 1,
                "window" => {
                    let window_size = checkpoint.vector_parameters.window_size / 2;
                    checkpoint.vector_parameters = checkpoint
                        .vector_parameters
                        .with_data(data! { window_size: window_size });
                }
                "pooling" => {
                    checkpoint.vector_parameters = checkpoint
                        .vector_parameters
                        .with_data(data! { pooling: "other".to_owned() })
                }
                "backend-version" => checkpoint.built_by.version = "other".to_owned(),
                "corpus" => checkpoint.cll_fingerprint.push_str("different"),
                "missing" | "corrupt" => {
                    let shard = checkpoint
                        .corpora
                        .iter()
                        .find(|c| c.corpus_id == CUKTA_CORPUS_ID)
                        .unwrap()
                        .shards
                        .first()
                        .unwrap();
                    let path = native_work_pack_root(&work).join(&shard.url);
                    if change == "missing" {
                        fs::remove_file(path).unwrap();
                    } else {
                        fs::write(path, b"corrupt").unwrap();
                    }
                }
                _ => {}
            }
            write_native_partial_checkpoint(&path, &checkpoint).unwrap();
            let mut retry = FakeBackend {
                dimensions: 4,
                calls: 0,
            };
            let report = build_embedding_pack_with_reuse(
                &mut retry,
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                true,
                None,
                &mut |_| {},
            )
            .unwrap();
            assert_eq!(
                retry.calls,
                if matches!(change, "none" | "backend-version") {
                    7
                } else {
                    chunks.len()
                },
                "{change}"
            );
            assert!(!work.exists());
            build_embedding_pack_with_reuse(
                &mut FakeBackend {
                    dimensions: 4,
                    calls: 0,
                },
                &dictionary,
                chunks,
                full.path(),
                &spec,
                true,
                None,
                &mut |_| {},
            )
            .unwrap();
            let (actual_root, actual) =
                read_latest_pack_manifest(dir.path(), &spec.model_key).unwrap();
            let (full_root, expected) =
                read_latest_pack_manifest(full.path(), &spec.model_key).unwrap();
            assert_eq!(actual, expected, "{change}");
            assert_eq!(
                fs::read(actual_root.join("manifest.json")).unwrap(),
                fs::read(full_root.join("manifest.json")).unwrap(),
                "{change}"
            );
            assert_eq!(
                report.row_counts.iter().map(|c| c.resumed).sum::<usize>(),
                if matches!(change, "none" | "backend-version") {
                    NATIVE_VECTOR_CHUNK_ROWS
                } else {
                    0
                }
            );
            assert_eq!(
                pack_file_tree(&actual_root),
                pack_file_tree(&full_root),
                "{change}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_resume_combines_checkpoint_with_source_reuse() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let full = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let site = jbotci_cll::embedded_cll_site().unwrap();
        let chunks = &site.search_chunks[..NATIVE_VECTOR_CHUNK_ROWS + 7];
        let spec = test_embedding_spec();
        build_embedding_pack_with_reuse(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &dictionary,
            &chunks[..NATIVE_VECTOR_CHUNK_ROWS + 1],
            source.path(),
            &spec,
            true,
            None,
            &mut |_| {},
        )
        .unwrap();
        let reuse = validate_native_reuse_source(source.path(), &spec).unwrap();
        let mut backend = FailingBackend {
            dimensions: 4,
            calls: 0,
            fail_after: 1,
        };
        build_embedding_pack_with_reuse(
            &mut backend,
            &dictionary,
            chunks,
            target.path(),
            &spec,
            true,
            Some(reuse),
            &mut |_| {},
        )
        .expect_err("interrupt second shard");
        let reuse = validate_native_reuse_source(source.path(), &spec).unwrap();
        let mut retry = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        let report = build_embedding_pack_with_reuse(
            &mut retry,
            &dictionary,
            chunks,
            target.path(),
            &spec,
            true,
            Some(reuse),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(retry.calls, 6);
        assert_eq!(
            report.row_counts.iter().map(|c| c.resumed).sum::<usize>(),
            NATIVE_VECTOR_CHUNK_ROWS
        );
        assert_eq!(report.row_counts.iter().map(|c| c.reused).sum::<usize>(), 1);
        build_embedding_pack_with_reuse(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &dictionary,
            chunks,
            full.path(),
            &spec,
            true,
            None,
            &mut |_| {},
        )
        .unwrap();
        let (root, actual) = read_latest_pack_manifest(target.path(), &spec.model_key).unwrap();
        let (expected_root, expected) =
            read_latest_pack_manifest(full.path(), &spec.model_key).unwrap();
        assert_eq!(actual.corpora, expected.corpora);
        for corpus in actual.corpora {
            for shard in corpus.shards {
                assert_eq!(
                    fs::read(root.join(&shard.url)).unwrap(),
                    fs::read(expected_root.join(&shard.url)).unwrap()
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_chunked_pack_vectors_match_direct_row_embeddings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..NATIVE_VECTOR_CHUNK_ROWS + 3];
        let spec = test_embedding_spec();
        let report = build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            dictionary,
            cll_chunks,
            dir.path(),
            &spec,
            false,
        )
        .expect("chunked pack");

        let pack_dir = pack_root(dir.path(), &spec.model_key, &report.pack_id);
        let manifest: EmbeddingPackManifest =
            read_json_file(&pack_dir.join("manifest.json")).expect("manifest");
        let dictionary_corpus =
            manifest_corpus(&manifest, VLACKU_CORPUS_ID).expect("dictionary corpus");
        let cll_corpus = manifest_corpus(&manifest, CUKTA_CORPUS_ID).expect("CLL corpus");

        let actual_dictionary =
            read_vector_shards(&pack_dir, dictionary_corpus, spec.dimensions).expect("dictionary");
        let expected_dictionary = dictionary
            .entries()
            .iter()
            .flat_map(|entry| fake_embedding_values(&dictionary_embedding_input(entry), 4))
            .collect::<Vec<_>>();
        assert_eq!(actual_dictionary, expected_dictionary);

        let actual_cll = read_vector_shards(&pack_dir, cll_corpus, spec.dimensions).expect("CLL");
        let expected_cll = cll_chunks
            .iter()
            .flat_map(|chunk| fake_embedding_values(&cll_embedding_input(chunk), 4))
            .collect::<Vec<_>>();
        assert_eq!(actual_cll, expected_cll);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_meaning_window_reaches_past_what_one_answer_may_hold() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        // More chunks than one answer may carry, so a window past that bound
        // is a window past the end of any single answer.
        let cll_chunks = &cll_site.search_chunks[..jbotci_cll::MAX_CUKTA_RESULT_COUNT + 60];
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            dictionary,
            cll_chunks,
            dir.path(),
            &spec,
            false,
        )
        .expect("build fixture pack");

        let deep = semantic_cukta_output_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            cll_chunks,
            "grammar",
            CuktaSearchWindow::after(jbotci_cll::MAX_CUKTA_RESULT_COUNT + 5, 5),
            CuktaTargetFilter::default(),
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
        )
        .expect("semantic cukta window");
        assert_eq!(deep.matches.len(), 5);
        assert_eq!(
            deep.matches.first().map(|matched| matched.rank),
            Some(jbotci_cll::MAX_CUKTA_RESULT_COUNT + 6),
            "a match keeps its place in the whole ranking"
        );
        assert!(deep.has_more);

        // Windows that overlap agree about the results they share, so the
        // stretch a window shows is the stretch of one ranking rather than a
        // ranking of its own.
        let overlapping = semantic_cukta_output_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            cll_chunks,
            "grammar",
            CuktaSearchWindow::after(jbotci_cll::MAX_CUKTA_RESULT_COUNT, 10),
            CuktaTargetFilter::default(),
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
        )
        .expect("semantic cukta overlapping window");
        let shared = |matched: &CllSearchMatch| {
            (
                matched.rank,
                matched.chunk.anchor_id.clone(),
                matched.similarity,
            )
        };
        assert_eq!(
            deep.matches.iter().map(shared).collect::<Vec<_>>(),
            overlapping.matches[5..10]
                .iter()
                .map(shared)
                .collect::<Vec<_>>(),
            "two windows over one ranking agree where they overlap"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fake_backend_pack_supports_semantic_search() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        // Two section chunks and two paragraph chunks, chosen by kind so the
        // fixture does not depend on how many paragraphs the book's first
        // sections happen to have.
        let of_kind = |kind| {
            cll_site
                .search_chunks
                .iter()
                .filter(move |chunk| chunk.kind == kind)
                .take(2)
                .cloned()
        };
        let cll_chunks = &of_kind(jbotci_cll::CllSearchChunkKind::Section)
            .chain(of_kind(jbotci_cll::CllSearchChunkKind::Paragraph))
            .collect::<Vec<_>>()[..];
        assert_eq!(cll_chunks.len(), 4);
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            ..EmbeddingModelSpec::default_f2llm()
        };
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            dictionary,
            cll_chunks,
            dir.path(),
            &spec,
            false,
        )
        .expect("build fixture pack");

        let hits = semantic_vlacku_hits_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            "go somewhere",
            3,
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
            |_| true,
        )
        .expect("semantic vlacku search");
        assert_eq!(hits.len(), 3);

        let allowed = |index: usize| index % 2 == 0;
        let identity = native_corpus_identity(dictionary, cll_chunks);
        let prefix = semantic_vlacku_hits_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            "go somewhere",
            8,
            dir.path(),
            &spec,
            &identity,
            allowed,
        )
        .unwrap();
        let window = semantic_vlacku_hits_window_filtered_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            "go somewhere",
            2,
            3,
            dir.path(),
            &spec,
            &identity,
            allowed,
        )
        .unwrap();
        assert_eq!(
            window,
            prefix[2..5],
            "the window skips eligible hits without copying the whole prefix"
        );

        let output = semantic_cukta_output_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            cll_chunks,
            "grammar",
            CuktaSearchWindow::first(2),
            CuktaTargetFilter {
                sections: true,
                paragraphs: true,
                examples: true,
            },
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
        )
        .expect("semantic cukta search");
        assert_eq!(output.matches.len(), 2);

        let section_output = semantic_cukta_output_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            cll_chunks,
            "grammar",
            CuktaSearchWindow::first(1),
            CuktaTargetFilter {
                sections: true,
                paragraphs: false,
                examples: false,
            },
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
        )
        .expect("semantic cukta section search");
        assert_eq!(section_output.matches.len(), 1);
        assert!(section_output.has_more);

        // The same ranking, asked for from further in: the match keeps the
        // place it holds in the whole ranking, and the chunks passed over are
        // never copied.
        let second = semantic_cukta_output_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            cll_chunks,
            "grammar",
            CuktaSearchWindow::after(1, 1),
            CuktaTargetFilter {
                sections: true,
                paragraphs: false,
                examples: false,
            },
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
        )
        .expect("semantic cukta section window");
        assert_eq!(second.matches.len(), 1);
        assert_eq!(second.matches[0].rank, 2);
        assert_ne!(
            second.matches[0].chunk.anchor_id,
            section_output.matches[0].chunk.anchor_id
        );
        assert!(
            section_output
                .matches
                .iter()
                .all(|item| item.chunk.kind == jbotci_cll::CllSearchChunkKind::Section)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn semantic_vlacku_search_reuses_cached_loaded_corpus() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dictionary = jbotci_dictionary_data::english();
        let cll_site = jbotci_cll::embedded_cll_site().expect("embedded CLL");
        let cll_chunks = &cll_site.search_chunks[..1];
        let spec = EmbeddingModelSpec {
            dimensions: 4,
            model_revision: "cache-reuse-test-revision".to_owned(),
            ..EmbeddingModelSpec::default_f2llm()
        };
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            dictionary,
            cll_chunks,
            dir.path(),
            &spec,
            false,
        )
        .expect("build fixture pack");

        let first_hits = semantic_vlacku_hits_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            "go somewhere",
            2,
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
            |_| true,
        )
        .expect("initial semantic vlacku search");
        assert_eq!(first_hits.len(), 2);

        let (pack_dir, manifest) =
            read_latest_pack_manifest(dir.path(), &spec.model_key).expect("latest pack");
        let corpus = manifest_corpus(&manifest, VLACKU_CORPUS_ID).expect("vlacku corpus");
        std::fs::remove_file(pack_dir.join(&corpus.items_url)).expect("remove items");
        for shard in &corpus.shards {
            std::fs::remove_file(pack_dir.join(&shard.url)).expect("remove vector shard");
        }

        let second_hits = semantic_vlacku_hits_with_identity(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            "go somewhere",
            2,
            dir.path(),
            &spec,
            &native_corpus_identity(dictionary, cll_chunks),
            |_| true,
        )
        .expect("cached semantic vlacku search");
        assert_eq!(second_hits, first_hits);
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_and_word_type_eligibility_precedes_native_result_limit() {
        use jbotci_search::vlacku::{
            VlackuSearchOptions, WordTypeFilter, dictionary_entry_passes_vlacku_entry_filters,
        };
        let dictionary = jbotci_dictionary_data::english();
        let window = 21;
        let low_votes = dictionary
            .entries()
            .iter()
            .filter(|entry| entry.score.get() < 20.0)
            .take(window)
            .collect::<Vec<_>>();
        let high_votes = dictionary
            .entries()
            .iter()
            .filter(|entry| entry.score.get() >= 20.0)
            .take(window)
            .collect::<Vec<_>>();
        let wrong_type = dictionary
            .entries()
            .iter()
            .filter(|entry| entry.word_type == jbotci_dictionary::WordType::Cmavo)
            .take(window)
            .collect::<Vec<_>>();
        let right_type = dictionary
            .entries()
            .iter()
            .filter(|entry| entry.word_type == jbotci_dictionary::WordType::Gismu)
            .take(window)
            .collect::<Vec<_>>();
        for (excluded, admitted, options) in [
            (
                low_votes,
                high_votes,
                VlackuSearchOptions::default().with_data(data! { min_votes: Some(20) }),
            ),
            (
                wrong_type,
                right_type,
                VlackuSearchOptions::default()
                    .with_data(data! { word_types: vec![WordTypeFilter::Gismu] }),
            ),
        ] {
            assert_eq!(excluded.len(), window);
            assert_eq!(admitted.len(), window);
            let entries = excluded.into_iter().chain(admitted).collect::<Vec<_>>();
            let values = (0..entries.len())
                .map(|row| (entries.len() - row) as f32)
                .collect::<Vec<_>>();
            let unfiltered = top_vector_hits(&values, 1, &[1.0], entries.len(), window).unwrap();
            assert!(
                unfiltered
                    .iter()
                    .all(|hit| !dictionary_entry_passes_vlacku_entry_filters(
                        entries[hit.row_index],
                        &options
                    ))
            );
            let filtered =
                top_vector_hits_by_row(&values, 1, &[1.0], entries.len(), window, |row| {
                    dictionary_entry_passes_vlacku_entry_filters(entries[row], &options)
                })
                .unwrap();
            assert_eq!(
                filtered.iter().map(|hit| hit.row_index).collect::<Vec<_>>(),
                (window..2 * window).collect::<Vec<_>>()
            );
        }
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn installed_shortcuts_require_the_full_vector_function() {
        let dir = tempfile::tempdir().unwrap();
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &dictionary,
            chunks,
            dir.path(),
            &spec,
            false,
        )
        .unwrap();
        let (root, original) = read_latest_pack_manifest(dir.path(), &spec.model_key).unwrap();
        for change in [
            "hash",
            "missing-hash",
            "window",
            "scheme",
            "pooling",
            "missing-parameters",
        ] {
            let mut manifest = original.clone();
            match change {
                "hash" => manifest.model_sha256 = Some("f".repeat(64)),
                "missing-hash" => manifest.model_sha256 = None,
                "window" => {
                    let parameters = manifest.vector_parameters.take().unwrap();
                    let window_size = parameters.window_size / 2;
                    manifest.vector_parameters =
                        Some(parameters.with_data(data! { window_size: window_size }));
                }
                "scheme" => {
                    let parameters = manifest.vector_parameters.take().unwrap();
                    manifest.vector_parameters =
                        Some(parameters.with_data(data! { window_scheme: "other".to_owned() }));
                }
                "pooling" => {
                    let parameters = manifest.vector_parameters.take().unwrap();
                    manifest.vector_parameters =
                        Some(parameters.with_data(data! { pooling: "other".to_owned() }));
                }
                "missing-parameters" => manifest.vector_parameters = None,
                _ => unreachable!(),
            }
            write_json_file(&root.join("manifest.json"), &manifest).unwrap();
            let error = reuse_existing_embedding_pack_with_progress(
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                &mut |_| {},
            )
            .unwrap_err();
            assert!(error.to_string().contains("--force"), "{change}: {error}");
            let mut backend = FakeBackend {
                dimensions: 4,
                calls: 0,
            };
            let error = build_embedding_pack_with_reuse(
                &mut backend,
                &dictionary,
                chunks,
                dir.path(),
                &spec,
                false,
                None,
                &mut |_| {},
            )
            .unwrap_err();
            assert!(error.to_string().contains("--force"), "{change}: {error}");
            assert_eq!(backend.calls, 0);
            for adopt in [false, true] {
                let result = validate_native_reuse_source_with_adoption(dir.path(), &spec, adopt);
                assert_eq!(
                    result.is_ok(),
                    adopt && matches!(change, "missing-hash" | "missing-parameters"),
                    "{change}, adopt={adopt}"
                );
            }
        }
        let mut environment = original.clone();
        environment.built_by.version = "new-bindings".to_owned();
        environment.compatible_query_runtimes.clear();
        write_json_file(&root.join("manifest.json"), &environment).unwrap();
        reuse_existing_embedding_pack_with_progress(
            &dictionary,
            chunks,
            dir.path(),
            &spec,
            &mut |_| {},
        )
        .unwrap()
        .unwrap();
        let identity = native_corpus_identity(&dictionary, chunks);
        load_pack_for_identity(dir.path(), &spec, &identity).unwrap();
        let other = EmbeddingModelSpec {
            native_sha256: "e".repeat(64),
            ..spec.clone()
        };
        assert_ne!(
            deterministic_pack_id(
                &spec.input_format_version,
                &spec.model_revision,
                &spec.native_sha256,
                &identity.dictionary_fingerprint,
                &identity.cll_fingerprint
            ),
            deterministic_pack_id(
                &other.input_format_version,
                &other.model_revision,
                &other.native_sha256,
                &identity.dictionary_fingerprint,
                &identity.cll_fingerprint
            )
        );
        let reusable = validate_native_reuse_source(dir.path(), &spec).unwrap();
        let mut backend = FakeBackend {
            dimensions: 4,
            calls: 0,
        };
        assert!(
            build_embedding_pack_with_reuse(
                &mut backend,
                &dictionary,
                chunks,
                dir.path(),
                &other,
                true,
                Some(reusable),
                &mut |_| {}
            )
            .is_err()
        );
        assert_eq!(backend.calls, 0);
        assert!(validate_native_reuse_source(dir.path(), &other).is_err());
        // An older or other-model catalog entry declines the shortcut and leads to a verified download.
        let result = reuse_existing_embedding_pack_with_progress(
            &dictionary,
            chunks,
            dir.path(),
            &other,
            &mut |_| {},
        );
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_bad_or_unrecorded_chunk_keeps_the_other_finished_chunks() {
        let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..515];
        let spec = test_embedding_spec();
        for change in [
            "missing",
            "corrupt",
            "unrecorded",
            "checkpoint-write",
            "brotli",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let full = tempfile::tempdir().unwrap();
            let work = test_work_root(dir.path(), &spec, &dictionary, chunks).unwrap();
            let checkpoint_temp = native_partial_checkpoint_path(&work)
                .with_file_name(format!("{NATIVE_PARTIAL_BUILD_FILE}.tmp"));
            if change == "checkpoint-write" {
                let mut failing = CheckpointFailureBackend {
                    inner: FakeBackend {
                        dimensions: 4,
                        calls: 0,
                    },
                    checkpoint_temp: checkpoint_temp.clone(),
                };
                build_embedding_pack(&mut failing, &dictionary, chunks, dir.path(), &spec, false)
                    .unwrap_err();
                assert_eq!(failing.inner.calls, 512);
                let unrecorded =
                    native_work_pack_root(&work).join(native_vector_chunk_url(CUKTA_CORPUS_ID, 1));
                assert!(unrecorded.is_file());
                fs::remove_dir(&checkpoint_temp).unwrap();
            } else {
                let mut failing = FailingBackend {
                    dimensions: 4,
                    calls: 0,
                    fail_after: 513,
                };
                build_embedding_pack(&mut failing, &dictionary, chunks, dir.path(), &spec, false)
                    .unwrap_err();
            }
            let checkpoint_path = native_partial_checkpoint_path(&work);
            let mut checkpoint: NativePartialBuildCheckpoint =
                read_json_file(&checkpoint_path).unwrap();
            let corpus = checkpoint
                .corpora
                .iter_mut()
                .find(|corpus| corpus.corpus_id == CUKTA_CORPUS_ID)
                .unwrap();
            assert_eq!(
                corpus.shards.len(),
                if change == "checkpoint-write" { 1 } else { 2 }
            );
            let path = native_work_pack_root(&work).join(&corpus.shards[0].url);
            match change {
                "missing" => fs::remove_file(path).unwrap(),
                "corrupt" => fs::write(path, b"damaged").unwrap(),
                // A crash after the durable chunk rename but before the checkpoint
                // leaves the chunk on disk without a checkpoint entry.
                "unrecorded" => {
                    corpus.shards.pop();
                }
                "checkpoint-write" => {}
                "brotli" => {
                    let compressed = sibling_path_with_suffix(&path, FileSuffix::Brotli).unwrap();
                    let mut bytes = fs::read(&compressed).unwrap();
                    bytes.truncate(bytes.len() / 2);
                    fs::write(compressed, bytes).unwrap();
                    assert!(validate_brotli_sibling(&path).is_err());
                }
                _ => unreachable!(),
            }
            write_native_partial_checkpoint(&checkpoint_path, &checkpoint).unwrap();
            let mut backend = FakeBackend {
                dimensions: 4,
                calls: 0,
            };
            let report =
                build_embedding_pack(&mut backend, &dictionary, chunks, dir.path(), &spec, false)
                    .unwrap();
            let resumed = if change == "brotli" { 512 } else { 256 };
            assert_eq!(backend.calls, 515 - resumed, "{change}");
            assert_eq!(report.row_counts[1].resumed, resumed);
            build_embedding_pack(
                &mut FakeBackend {
                    dimensions: 4,
                    calls: 0,
                },
                &dictionary,
                chunks,
                full.path(),
                &spec,
                false,
            )
            .unwrap();
            let (root, _) = read_latest_pack_manifest(dir.path(), &spec.model_key).unwrap();
            let (expected, _) = read_latest_pack_manifest(full.path(), &spec.model_key).unwrap();
            assert_eq!(
                fs::read(root.join("manifest.json")).unwrap(),
                fs::read(expected.join("manifest.json")).unwrap(),
                "{change}"
            );
            assert_eq!(pack_file_tree(&root), pack_file_tree(&expected), "{change}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn search_rejects_only_changed_or_reordered_corpus_before_query_embedding() {
        let dir = tempfile::tempdir().unwrap();
        let entries = &jbotci_dictionary_data::english().entries()[..2];
        let dictionary = Dictionary::from_static_slices(entries, &[], &[], &[], &[], &[], &[], 0);
        let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
        let spec = test_embedding_spec();
        build_embedding_pack(
            &mut FakeBackend {
                dimensions: 4,
                calls: 0,
            },
            &dictionary,
            chunks,
            dir.path(),
            &spec,
            false,
        )
        .unwrap();
        let reversed_entries = vec![entries[1], entries[0]];
        let changed_entries = vec![
            jbotci_dictionary::DictionaryEntry {
                definition: "changed definition",
                ..entries[0]
            },
            entries[1],
        ];
        let reversed_chunks = vec![chunks[1].clone(), chunks[0].clone()];
        let changed_chunks = vec![
            chunks[0]
                .clone()
                .with_data(data! { text: "changed passage".to_owned() }),
            chunks[1].clone(),
        ];
        for (live_entries, live_chunks, stale_dictionary) in [
            (reversed_entries.as_slice(), chunks, true),
            (changed_entries.as_slice(), chunks, true),
            (&entries[..1], chunks, true),
            (entries, reversed_chunks.as_slice(), false),
            (entries, changed_chunks.as_slice(), false),
            (entries, &chunks[..1], false),
        ] {
            let live_dictionary =
                Dictionary::from_static_slices(live_entries, &[], &[], &[], &[], &[], &[], 0);
            let identity = native_corpus_identity(&live_dictionary, live_chunks);
            let mut backend = FakeBackend {
                dimensions: 4,
                calls: 0,
            };
            // Each mutation changes exactly one corpus. Its peer must still reach query embedding.
            let dictionary_result = semantic_vlacku_hits_with_identity(
                &mut backend,
                "query",
                1,
                dir.path(),
                &spec,
                &identity,
                |_| {
                    assert!(!stale_dictionary, "no stale row filter");
                    true
                },
            );
            assert_eq!(dictionary_result.is_err(), stale_dictionary);
            assert_eq!(backend.calls, usize::from(!stale_dictionary));
            backend.calls = 0;
            let cll_result = semantic_cukta_output_with_identity(
                &mut backend,
                live_chunks,
                "query",
                CuktaSearchWindow::first(1),
                CuktaTargetFilter::default(),
                dir.path(),
                &spec,
                &identity,
            );
            assert_eq!(cll_result.is_err(), !stale_dictionary);
            assert_eq!(backend.calls, usize::from(stale_dictionary));
        }
        // Whole-pack setup validation still refuses this small, stale fixture.
        assert!(
            load_pack_for_identity(dir.path(), &spec, current_native_corpus_identity().unwrap())
                .is_err()
        );
        let identity = native_corpus_identity(&dictionary, chunks);
        for changed_spec in [
            EmbeddingModelSpec {
                model_revision: "other".to_owned(),
                ..spec.clone()
            },
            EmbeddingModelSpec {
                native_sha256: "f".repeat(64),
                ..spec.clone()
            },
            EmbeddingModelSpec {
                dimensions: 5,
                ..spec.clone()
            },
        ] {
            assert!(load_pack_for_identity(dir.path(), &changed_spec, &identity).is_err());
        }
        let mut wrong_dimensions = FakeBackend {
            dimensions: 5,
            calls: 0,
        };
        assert!(matches!(
            semantic_vlacku_hits_with_identity(
                &mut wrong_dimensions,
                "query",
                1,
                dir.path(),
                &spec,
                &identity,
                |_| true
            ),
            Err(EmbeddingError::DimensionMismatch { .. })
        ));
        assert!(matches!(
            semantic_cukta_output_with_identity(
                &mut wrong_dimensions,
                chunks,
                "query",
                CuktaSearchWindow::first(1),
                CuktaTargetFilter::default(),
                dir.path(),
                &spec,
                &identity
            ),
            Err(EmbeddingError::DimensionMismatch { .. })
        ));
        assert_eq!(wrong_dimensions.calls, 0);
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn search_load_checks_same_dimension_model_bytes_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stub.gguf");
        let expected = b"stub-gguf-A";
        let wrong = b"stub-gguf-B";
        let spec = EmbeddingModelSpec {
            native_sha256: sha256_hex_bytes(expected),
            native_size_bytes: expected.len() as u64,
            ..test_embedding_spec()
        };
        fs::write(&path, wrong).unwrap();
        let error = load_validated_search_backend(
            &spec,
            &path,
            |_, _| -> Result<FakeBackend, EmbeddingError> {
                panic!("a wrong model cannot reach the backend loader")
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("SHA-256 mismatch"));
        fs::write(&path, expected).unwrap();
        let mut loads = 0;
        let mut backend = load_validated_search_backend(&spec, &path, |spec, _| {
            loads += 1;
            Ok(FakeBackend {
                dimensions: spec.dimensions,
                calls: 0,
            })
        })
        .unwrap();
        assert_eq!(loads, 1);
        fs::remove_file(&path).unwrap();
        backend.embed("query one").unwrap();
        backend.embed("query two").unwrap();
        assert_eq!(backend.calls, 2);
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_parameters_keep_the_wire_shape_and_reject_invalid_records() {
        let expected = serde_json::json!({
            "window_size": 2048,
            "window_scheme": "nfc-content-windows-with-eos-single-sequence-v3",
            "pooling": "token_weighted_mean_normalized_windows",
        });
        assert_eq!(
            serde_json::to_value(native_vector_parameters()).unwrap(),
            expected
        );
        for field in ["window_size", "window_scheme", "pooling"] {
            let mut invalid = expected.clone();
            invalid[field] = if field == "window_size" {
                serde_json::json!(0)
            } else {
                serde_json::json!("")
            };
            assert!(
                serde_json::from_value::<NativeVectorParameters>(invalid).is_err(),
                "{field}"
            );
        }
    }
}
