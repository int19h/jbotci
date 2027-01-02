//! Test the server cache and query wrappers with real corpus proofs and synthetic inference.

use super::*;
use jbotci_embeddings::{
    CUKTA_CORPUS_ID, EmbeddingBackend, EmbeddingCatalog, EmbeddingCatalogModel, EmbeddingModelSpec,
    EmbeddingPackManifest, INDEX_BASE_VERSION, INDEX_SCHEMA_VERSION, QueryEmbedding,
    VLACKU_CORPUS_ID, build_embedding_pack, deterministic_pack_id, read_latest_pack_manifest,
    sha256_hex_bytes, validate_pack_dir,
};
use std::fs;

#[invariant(true)]
#[derive(Debug)]
struct UnitBackend {
    dimensions: NonZeroUsize,
    calls: usize,
}

#[contract_trait]
impl EmbeddingBackend for UnitBackend {
    fn dimensions(&self) -> std::result::Result<usize, EmbeddingError> {
        Ok(self.dimensions.get())
    }

    fn embed(&mut self, _input: &str) -> std::result::Result<QueryEmbedding, EmbeddingError> {
        self.calls += 1;
        let mut values = vec![0.0; self.dimensions.get()];
        values[0] = 1.0;
        Ok(QueryEmbedding { values })
    }
}

#[invariant(true)]
#[derive(Debug)]
pub(super) struct FixtureService {
    model_key: ServerEmbeddingModelKey,
    index_root: PathBuf,
    backend: UnitBackend,
}

#[contract_trait]
impl jbotci_cli::ToolEmbeddingSearch for FixtureService {
    fn vlacku_hits(
        &mut self,
        query: &str,
        count: usize,
        filter: &mut dyn FnMut(usize) -> bool,
    ) -> std::result::Result<Vec<DictionarySemanticHit>, EmbeddingError> {
        self.semantic_vlacku_hits_window_filtered(query, 0, count, filter)
    }

    fn cukta_output(
        &mut self,
        chunks: &[jbotci_cll::CllSearchChunk],
        query: &str,
        window: CuktaSearchWindow,
        targets: CuktaTargetFilter,
    ) -> std::result::Result<CuktaSearchOutput, EmbeddingError> {
        self.semantic_cukta_output(chunks, query, window, targets)
    }
}

#[contract_trait]
impl ServerEmbeddingSearch for FixtureService {
    fn load(model_key: &str, paths: &EmbeddingSearchPaths) -> Result<Self> {
        let spec = model_spec(model_key).expect("fixture model");
        let index_root = paths.index_dir.clone().expect("fixture index");
        jbotci_embeddings::native::validate_native_search_pack(&index_root, model_key)?;
        if let Some(model_dir) = &paths.model_dir {
            jbotci_embeddings::native::load_backend_for_search(model_key, Some(model_dir.clone()))?;
        }
        Ok(Self {
            model_key: new!(ServerEmbeddingModelKey {
                value: model_key.to_owned()
            }),
            index_root,
            backend: UnitBackend {
                dimensions: NonZeroUsize::new(spec.dimensions).unwrap(),
                calls: 0,
            },
        })
    }

    fn model_key(&self) -> &str {
        self.model_key.as_str()
    }

    fn semantic_vlacku_hits_window_filtered<F: FnMut(usize) -> bool>(
        &mut self,
        query: &str,
        skip: usize,
        count: usize,
        entry_allowed: F,
    ) -> std::result::Result<Vec<DictionarySemanticHit>, EmbeddingError> {
        jbotci_embeddings::semantic_vlacku_hits_window_filtered(
            &mut self.backend,
            query,
            skip,
            count,
            &self.index_root,
            self.model_key.as_str(),
            entry_allowed,
        )
    }

    fn semantic_cukta_output(
        &mut self,
        chunks: &[jbotci_cll::CllSearchChunk],
        query: &str,
        window: CuktaSearchWindow,
        targets: CuktaTargetFilter,
    ) -> std::result::Result<CuktaSearchOutput, EmbeddingError> {
        jbotci_embeddings::semantic_cukta_output(
            &mut self.backend,
            chunks,
            query,
            window,
            targets,
            &self.index_root,
            self.model_key.as_str(),
        )
    }
}

#[requires(true)]
#[ensures(true)]
fn fixture_dir() -> tempfile::TempDir {
    let root = std::env::var_os(FIXTURE_PARENT_ENV)
        .or_else(|| std::env::var_os("CARGO_TARGET_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    tempfile::tempdir_in(root).unwrap()
}

pub(super) const FIXTURE_PARENT_ENV: &str = "JBOTCI_EMBEDDING_FIXTURE_PARENT";

/// The spawning test owns this directory, including every child fixture.
#[requires(true)]
#[ensures(ret.path().is_dir())]
pub(super) fn fixture_parent() -> tempfile::TempDir {
    let parent = fixture_dir();
    let spec = model_spec(SERVER_DEFAULT_EMBEDDING_MODEL_KEY).unwrap();
    let mut backend = UnitBackend {
        dimensions: NonZeroUsize::new(spec.dimensions).unwrap(),
        calls: 0,
    };
    build_embedding_pack(
        &mut backend,
        jbotci_dictionary_data::english(),
        cll_search_all_chunks(embedded_cll_site().unwrap()),
        &parent.path().join("pack"),
        &spec,
        false,
    )
    .unwrap();
    parent
}

#[requires(source.is_dir())]
#[ensures(true)]
fn copy_raw_pack(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy_raw_pack(&entry.path(), &destination.join(entry.file_name()));
        } else if entry
            .path()
            .extension()
            .is_none_or(|extension| extension != "br")
        {
            fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
        }
    }
}

#[requires([VLACKU_CORPUS_ID, CUKTA_CORPUS_ID].contains(&stale))]
#[ensures(true)]
fn stale_fixture(
    index: &Path,
    original_root: &Path,
    original: &EmbeddingPackManifest,
    spec: &EmbeddingModelSpec,
    stale: &str,
) -> PathBuf {
    let mut manifest = original.clone();
    manifest
        .corpora
        .iter_mut()
        .find(|corpus| corpus.corpus_id == stale)
        .unwrap()
        .fingerprint = sha256_hex_bytes(b"previous corpus inputs");
    let fingerprint = |id| {
        &manifest
            .corpora
            .iter()
            .find(|corpus| corpus.corpus_id == id)
            .unwrap()
            .fingerprint
    };
    manifest.pack_id = deterministic_pack_id(
        &spec.input_format_version,
        &spec.model_revision,
        &spec.native_sha256,
        fingerprint(VLACKU_CORPUS_ID),
        fingerprint(CUKTA_CORPUS_ID),
    );
    let relative = format!(
        "models/{}/packs/{}/manifest.json",
        spec.model_key, manifest.pack_id
    );
    let manifest_path = index.join(INDEX_BASE_VERSION).join(&relative);
    let pack_root = manifest_path.parent().unwrap();
    copy_raw_pack(original_root, pack_root);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let catalog = EmbeddingCatalog {
        schema_version: INDEX_SCHEMA_VERSION,
        models: vec![EmbeddingCatalogModel {
            model_key: spec.model_key.clone(),
            latest_pack_id: manifest.pack_id,
            manifest_url: relative,
        }],
    };
    fs::write(
        index.join(INDEX_BASE_VERSION).join("catalog.json"),
        serde_json::to_vec(&catalog).unwrap(),
    )
    .unwrap();
    validate_pack_dir(pack_root).unwrap();
    pack_root.to_owned()
}

#[requires([VLACKU_CORPUS_ID, CUKTA_CORPUS_ID].contains(&id))]
#[ensures(true)]
fn query(
    cache: &mut EmbeddingSearchCache<FixtureService>,
    id: &str,
) -> std::result::Result<usize, SemanticSearchError> {
    let query = SearchQuery::new("query").unwrap();
    if id == VLACKU_CORPUS_ID {
        run_semantic_vlacku_hits(
            cache,
            &query,
            NonZeroUsize::new(1).unwrap(),
            &VlackuSearchOptions::default(),
        )
        .map(|hits| hits.len())
    } else {
        run_semantic_cukta_search(
            cache,
            &query,
            CuktaSearchWindow::first(1),
            CuktaTargetFilter::default(),
        )
        .map(|output| output.matches.len())
    }
}

#[requires(true)]
#[ensures(true)]
fn query_calls(cache: &EmbeddingSearchCache<FixtureService>) -> usize {
    match cache {
        EmbeddingSearchCache::Loaded { service } => service.backend.calls,
        _ => panic!("a stale corpus cannot make the model service unavailable"),
    }
}

#[requires([VLACKU_CORPUS_ID, CUKTA_CORPUS_ID].contains(&corpus))]
#[requires(["stale", "missing", "damaged", "empty", "catalog", "model", "no-pack", "catalog-alone", "manifest-missing", "manifest-truncated", "items-missing", "items-truncated", "shard-truncated"].contains(&damage))]
#[ensures(true)]
pub(super) fn fixture_cache(
    corpus: &str,
    damage: &str,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    EmbeddingSearchCache<FixtureService>,
) {
    let spec = model_spec(SERVER_DEFAULT_EMBEDDING_MODEL_KEY).unwrap();
    let source = fixture_dir();
    let parent = std::env::var_os(FIXTURE_PARENT_ENV).expect("parent-owned fixture directory");
    let (original_root, original) =
        read_latest_pack_manifest(&PathBuf::from(parent).join("pack"), &spec.model_key).unwrap();
    let index = fixture_dir();
    let other = if corpus == VLACKU_CORPUS_ID {
        CUKTA_CORPUS_ID
    } else {
        VLACKU_CORPUS_ID
    };
    let stale = if damage == "stale" { corpus } else { other };
    let root = stale_fixture(index.path(), &original_root, &original, &spec, stale);
    if damage == "empty" {
        fs::remove_dir_all(index.path().join(INDEX_BASE_VERSION)).unwrap();
    } else if damage == "catalog" {
        fs::write(
            index.path().join(INDEX_BASE_VERSION).join("catalog.json"),
            b"{",
        )
        .unwrap();
    } else if damage == "no-pack" {
        fs::write(
            index.path().join(INDEX_BASE_VERSION).join("catalog.json"),
            br#"{"schema_version":1,"models":[]}"#,
        )
        .unwrap();
    } else if damage == "catalog-alone" {
        fs::remove_dir_all(index.path().join(INDEX_BASE_VERSION).join("models")).unwrap();
    } else if damage == "manifest-missing" {
        fs::remove_file(root.join("manifest.json")).unwrap();
    } else if damage == "manifest-truncated" {
        fs::write(root.join("manifest.json"), b"{").unwrap();
    } else if damage == "items-missing" || damage == "items-truncated" {
        let entry = original
            .corpora
            .iter()
            .find(|entry| entry.corpus_id == corpus)
            .unwrap();
        let path = root.join(&entry.items_url);
        if damage == "items-missing" {
            fs::remove_file(path).unwrap();
        } else {
            fs::write(path, b"[").unwrap();
        }
    } else if damage == "shard-truncated" {
        let entry = original
            .corpora
            .iter()
            .find(|entry| entry.corpus_id == corpus)
            .unwrap();
        fs::write(root.join(&entry.shards[0].url), b"x").unwrap();
    } else if damage == "missing" || damage == "damaged" {
        let entry = original
            .corpora
            .iter()
            .find(|entry| entry.corpus_id == corpus)
            .unwrap();
        let path = root.join(&entry.shards[0].url);
        if damage == "missing" {
            fs::remove_file(path).unwrap();
        } else {
            let mut bytes = fs::read(&path).unwrap();
            bytes[0] ^= 1;
            fs::write(path, bytes).unwrap();
        }
    }
    let cache = EmbeddingSearchCache::<FixtureService>::Unloaded {
        model_key: new!(ServerEmbeddingModelKey {
            value: spec.model_key.clone()
        }),
        paths: EmbeddingSearchPaths {
            model_dir: (damage == "model").then(|| source.path().join("missing-model")),
            index_dir: Some(index.path().to_owned()),
        },
    };
    (source, index, cache)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn server_search_wrappers_keep_each_current_corpus_available() {
    let spec = model_spec(SERVER_DEFAULT_EMBEDDING_MODEL_KEY).unwrap();
    let source = fixture_dir();
    let mut backend = UnitBackend {
        dimensions: NonZeroUsize::new(spec.dimensions).unwrap(),
        calls: 0,
    };
    build_embedding_pack(
        &mut backend,
        jbotci_dictionary_data::english(),
        cll_search_all_chunks(embedded_cll_site().unwrap()),
        source.path(),
        &spec,
        false,
    )
    .unwrap();
    let (original_root, original) =
        read_latest_pack_manifest(source.path(), &spec.model_key).unwrap();
    for stale in [VLACKU_CORPUS_ID, CUKTA_CORPUS_ID] {
        for damage in [None, Some("hash"), Some("missing")] {
            let index = fixture_dir();
            let root = stale_fixture(index.path(), &original_root, &original, &spec, stale);
            let current = if stale == VLACKU_CORPUS_ID {
                CUKTA_CORPUS_ID
            } else {
                VLACKU_CORPUS_ID
            };
            if let Some(damage) = damage {
                let corpus = original
                    .corpora
                    .iter()
                    .find(|corpus| corpus.corpus_id == current)
                    .unwrap();
                let path = root.join(&corpus.shards[0].url);
                if damage == "hash" {
                    let mut bytes = fs::read(&path).unwrap();
                    bytes[0] ^= 1;
                    fs::write(path, bytes).unwrap();
                } else {
                    fs::remove_file(path).unwrap();
                }
            }
            preload_native_search_corpora(index.path(), &spec.model_key).unwrap();
            let mut cache = EmbeddingSearchCache::<FixtureService>::Unloaded {
                model_key: new!(ServerEmbeddingModelKey {
                    value: spec.model_key.clone()
                }),
                paths: EmbeddingSearchPaths {
                    model_dir: None,
                    index_dir: Some(index.path().to_owned()),
                },
            };
            let error = query(&mut cache, stale).unwrap_err();
            assert!(
                matches!(error.as_data(), bityzba::data!(SemanticSearchError::Embedding { error: actual }) if crate::failure::embedding_load_cause(actual) == crate::failure::Cause::IndexStale)
            );
            assert!(
                error.to_string().contains(stale)
                    && error.to_string().contains("fingerprint mismatch")
            );
            assert_eq!(query_calls(&cache), 0);
            if let Some(damage) = damage {
                let error = query(&mut cache, current).unwrap_err();
                let cause = if damage == "hash" {
                    crate::failure::Cause::IndexDamaged
                } else {
                    crate::failure::Cause::IndexMissing
                };
                assert!(
                    matches!(error.as_data(), bityzba::data!(SemanticSearchError::Embedding { error: actual }) if crate::failure::embedding_load_cause(actual) == cause)
                );
                let expected = if damage == "hash" {
                    "SHA-256 mismatch"
                } else {
                    "failed to read"
                };
                assert!(error.to_string().contains(expected), "{error}");
                assert_eq!(query_calls(&cache), 0);
                continue;
            }
            assert_eq!(query(&mut cache, current).unwrap(), 1);
            assert_eq!(query_calls(&cache), 1);
            assert!(query(&mut cache, stale).is_err());
            assert_eq!(query_calls(&cache), 1);
            assert_eq!(query(&mut cache, current).unwrap(), 1);
            assert_eq!(query_calls(&cache), 2);
        }
    }
}
