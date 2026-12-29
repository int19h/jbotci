use dioxus::core::Task;
use dioxus::prelude::*;
use dioxus::router::Navigator;
use jbotci_cll::{
    CllBlock, CllCmavoListCell, CllEbnfEntry, CllEbnfToken, CllEdition, CllIndexPath, CllInline,
    CllInterlinearLine, CllInterlinearNoteKind, CllLanguage, CllLanguageScope, CllLineComment,
    CllLinkKind, CllPageReferences, CllSimpleListOrientation, CllTableCell,
    cll_language_span_classes, display_cmavo_word, wrap_ebnf_choice_lines,
};
// The browser page reads no book. The compute worker returns complete pages.
#[cfg(any(test, all(not(target_arch = "wasm32"), feature = "desktop")))]
use jbotci_cll::embedded_cll_site;
#[cfg(test)]
use jbotci_cll::{CllLanguageSpanKind, CllPhraseRole};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticLabel, DiagnosticSeverity, DiagnosticStyledNote, DiagnosticTextLink,
    DiagnosticTextRole, DiagnosticTextSegment, diagnostic_text_segments_text,
};
use jbotci_dialect::{
    CustomDialect, DialectSettings, add_dialect_formula_reference, builtin_dialect_names,
    custom_dialect_is_valid, custom_dialect_name, dialect_definition_to_text,
    dialect_formula_top_level_references, dialect_name_shows_in_gentufa_picker,
    find_builtin_dialect, parse_dialect_definition_with_custom_dialects,
    parse_dialect_selection_formula, remove_dialect_formula_reference, rename_custom_dialect,
};
#[cfg(test)]
use jbotci_gentufa::ReferenceMarkerKind;
use jbotci_output::{
    GlideMark, LujvoFragmentKind, PhonemeRenderOptions, StressMark, display_lojban_text,
    display_lojban_text_if, display_lujvo_fragment,
};
use jbotci_source::{IndexedSource, LineColumn, ScalarOffset};
use jbotci_web_core::CollisionScope;
use jbotci_web_core::GentufaBlockRole;
use jbotci_web_core::{
    APPLE_TOUCH_ICON_ASSET_PATH, CUKTA_WEB_DEFAULT_COUNT, CUKTA_WEB_MAX_COUNT, CuktaModeOption,
    CuktaPageData, CuktaPageKind, CuktaSearchResultCard, CuktaSearchTarget, CuktaSemanticSearchHit,
    CuktaTargetOption, CuktaTocNode, CuktaWebMode, CuktaWebSearchState, CuktaWebState,
    CuktaWebView, DictionaryTooltipCard, EntryIndex, FAVICON_ASSET_PATH, GIMFIHI_MAX_COUNT,
    GIMFIHI_MAX_WEIGHT, GIMFIHI_MIN_WEIGHT, GIMFIHI_WEB_DEFAULT_COUNT, GentufaBlock,
    GentufaBlocksLayout, GentufaBracketFragment, GentufaError, GentufaMeksoPresentation,
    GentufaOrthography, GentufaSuccess, GentufaTextOutput, GentufaTreeGuide, GentufaTreeRow,
    GentufaWebOptions, GentufaWebRequest, GentufaWebResult, GentufaWebState, GentufaWebViewMode,
    GimfihiCandidate, GimfihiOutput, GimfihiPreset, GimfihiPresetOption, GimfihiScorer,
    GimfihiSourceField, GimfihiWebResult, GimfihiWebSource, GimfihiWebState, GismuShape,
    MANIFEST_ASSET_PATH, PageMeta, RafsiAvailabilityData, RafsiCandidate, RafsiClaimKind,
    ReferenceLabel, ReferenceMarker, ReferenceMarkerKey, ReferenceMarkerRole, ReferenceTooltip,
    ReferenceTooltipInline, ReferenceTooltipInlineData, ReferenceTooltipRow,
    VLACKU_WEB_DEFAULT_COUNT, VLACKU_WEB_MAX_COUNT, VlackuCompositionPiece,
    VlackuCompositionPieceKind, VlackuDictionaryCountNode, VlackuDictionaryInfo, VlackuInline,
    VlackuInlineData, VlackuJvozbaItem, VlackuJvozbaItemKind, VlackuJvozbaMode, VlackuJvozbaOutput,
    VlackuJvozbaSegmentTone, VlackuMath, VlackuSemanticEligibility, VlackuSemanticSearchHit,
    VlackuVoteDisplay, VlackuVoteFilter, VlackuWebAuthor, VlackuWebCard, VlackuWebMode,
    VlackuWebResult, VlackuWebState, VlackuWordTypeOption, VlackuWordTypeSection,
    WebComputeRequest, WebComputeResponse, WebFeatureAvailability, WebRoute, all_presets,
    build_gentufa_page_meta_from_result, build_gimfihi_page_meta_from_output,
    build_provisional_page_meta, build_route_page_meta, build_vlacku_jvozba_output,
    check_gimfihi_source_row, dictionary_tooltip_for_entry, dictionary_tooltip_for_rafsi,
    dictionary_tooltip_for_word, gentufa_web_url, gimfihi_source_word_preview, gimfihi_web_url,
    normalize_gimfihi_state, normalize_vlacku_state, parse_web_route, reference_slot_display_text,
    reference_stem_display_text, toggle_cukta_target_selection, toggle_vlacku_word_type_selection,
    vlacku_brivla_filter_indeterminate, vlacku_rafsi_allows_jvozba,
    vlacku_semantic_entry_eligibility, vlacku_web_url, vlacku_word_type_options, web_route_url,
};
#[cfg(test)]
use jbotci_web_core::{ReferenceMarkerSource, ReferenceMarkerSourceData, ReferenceSlotLabel};

#[cfg(target_arch = "wasm32")]
use jbotci_web_core::{PAGE_HEAD_MARK_ATTRIBUTE, build_page_head};

#[allow(unused_imports)]
use bityzba::{
    data, ensures, expensive_ensures, expensive_invariant, expensive_requires, invariant, new,
    requires, try_new,
};
#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
use serde::{Deserialize, Serialize};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::closure::Closure;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use std::future::Future;
use std::hash::Hash;
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
use std::path::Path;
use std::rc::Rc;
use std::str::FromStr;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;

#[cfg(target_arch = "wasm32")]
mod browser_dom;
#[cfg(target_arch = "wasm32")]
use browser_dom::eval_in_app_shell;
#[cfg(all(target_arch = "wasm32", feature = "web"))]
mod browser_history;
#[cfg(all(target_arch = "wasm32", feature = "web-lifecycle-tests"))]
pub mod browser_lifecycle_harness;
#[cfg(all(target_arch = "wasm32", feature = "web-page-find-tests"))]
pub mod browser_page_find_harness;
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop-lifecycle-tests"))]
#[doc(hidden)]
pub mod desktop_lifecycle_harness;
pub mod platform;
mod storage;
use storage::*;
mod settings;
use settings::*;
mod gimfihi;
use gimfihi::*;
mod vlacku;
use vlacku::*;
mod gentufa;
use gentufa::*;
mod cukta;
use cukta::*;
mod diagnostics;
use diagnostics::*;
mod routing;
use routing::*;
mod shell;
use shell::*;
mod reference_tooltip;
use reference_tooltip::*;
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
mod desktop_dom;
#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
use desktop_dom::*;
mod layout;
use layout::*;

include!("page_find.rs");

#[cfg(target_arch = "wasm32")]
mod f2llm_webgpu_runtime;

#[cfg(target_arch = "wasm32")]
pub use jbotci_f2llm_runtime::{
    F2LLM_RUNTIME_VERSION, F2LLM_WEBGPU_RUNTIME, F2LLM_WEBGPU_RUNTIME_VERSION,
};

const MAIN_CSS: Asset = asset!("/assets/main.css");
// These worker module assets must keep stable public URLs because index.html,
// worker constructors, and wasm-bindgen imports refer to them by literal path.
// The worker client and workers add app-bundle URL versioning when loading these
// modules. The server/service worker must not serve either the literal paths or
// wasm-bindgen snippet copies of the helper modules as immutable.
const COMPUTE_WORKER_JS: Asset = asset!(
    "/assets/compute-worker.js",
    AssetOptions::js().with_module(true).with_hash_suffix(false)
);
const EMBEDDING_WORKER_JS: Asset = asset!(
    "/assets/embedding-worker.js",
    AssetOptions::js().with_module(true).with_hash_suffix(false)
);
// These anonymous constants register assets that JavaScript loads by URL.
const _: Asset = asset!(
    "/assets/app-module-ready.js",
    AssetOptions::js().with_module(true).with_hash_suffix(false)
);
const _: Asset = asset!(
    "/assets/model-catalog.js",
    AssetOptions::js().with_module(true).with_hash_suffix(false)
);
// The embedding worker imports these dynamically, so keep explicit asset pins for Dioxus.
// Dioxus 0.7.10 still discovers registered assets, not arbitrary dynamic JavaScript imports.
const ORT_WASM_MIN_MJS: Asset = asset!("/assets/ort/ort.wasm.min.mjs");
const ORT_WASM_SIMD_THREADED_MJS: Asset = asset!("/assets/ort/ort-wasm-simd-threaded.mjs");
const ORT_WASM_SIMD_THREADED_WASM: Asset = asset!("/assets/ort/ort-wasm-simd-threaded.wasm");
// These are referenced from generated head metadata or the web manifest rather than directly
// rendered as RSX assets, so keep explicit pins for raw `dx build` without xtask public prep.
const _: Asset = asset!("/assets/manifest.webmanifest");
const _: Asset = asset!("/assets/icons/jbotci-icon-192.png");
const _: Asset = asset!("/assets/icons/apple-touch-icon.png");
const _: Asset = asset!("/assets/icons/jbotci-icon-512.png");
const _: Asset = asset!("/assets/icons/jbotci-icon.svg");
const _: Asset = asset!("/assets/icons/jbotci-icon-maskable-192.png");
const _: Asset = asset!("/assets/icons/jbotci-icon-maskable-512.png");
const LOGO: Asset = asset!("/assets/icons/jbotci-dark.svg");
pub const APP_DISPLAY_NAME: &str = "jbotci";
const DEFAULT_WEB_EMBEDDINGS_BASE_URL: &str = "https://assets.jbotci.app/embeddings/web/v1";
const BUILD_WEB_EMBEDDINGS_BASE_URL: Option<&str> = option_env!("JBOTCI_WEB_EMBEDDINGS_BASE_URL");
const BUILD_GIT_COMMIT: Option<&str> = option_env!("JBOTCI_GIT_COMMIT");
const BUILD_GIT_COMMIT_SHORT: Option<&str> = option_env!("JBOTCI_GIT_COMMIT_SHORT");
const NOTO_SANS: Asset = asset!("/assets/fonts/noto-sans-variable.ttf");
const NOTO_SANS_ITALIC: Asset = asset!("/assets/fonts/noto-sans-italic-variable.ttf");
const STIX_TWO_MATH: Asset = asset!("/assets/fonts/stix-two-math-regular.ttf");
const STIX_TWO_TEXT: Asset = asset!("/assets/fonts/stix-two-text-regular.ttf");
const STIX_TWO_TEXT_BOLD: Asset = asset!("/assets/fonts/stix-two-text-bold.ttf");
// The CLL book's build of Crisa ("Crisa CLL", vendor/cll/assets/fonts/crisa-cll.otf).
// It is the upstream Crisa with one added glyph: a dotted circle (U+25CC) that
// the bare Zbalermorna vowel marks of CLL section 3.12 attach to. All other
// glyphs, metrics and layout rules are the same as upstream, so other text
// renders as before. The @font-face rule in shell.rs keeps the family name
// "Crisa" that the font stacks in main.css use. Gentufa exports keep
// embedding the upstream crisa-regular.otf, because their text never holds
// U+25CC.
const CRISA: Asset = asset!("/assets/fonts/crisa-cll.otf");
const CLL_MEDIA_CHAPTER_2_DIAGRAM: Asset = asset!("/assets/cll/media/chapter-2-diagram.svg.png");
const CLL_MEDIA_CHAPTER_ABOUT: Asset = asset!("/assets/cll/media/chapter-about.png");
const CLL_MEDIA_CHAPTER_ABSTRACTIONS: Asset = asset!("/assets/cll/media/chapter-abstractions.png");
const CLL_MEDIA_CHAPTER_ANAPHORIC_CMAVO: Asset =
    asset!("/assets/cll/media/chapter-anaphoric-cmavo.png");
const CLL_MEDIA_CHAPTER_ATTITUDINALS: Asset = asset!("/assets/cll/media/chapter-attitudinals.png");
const CLL_MEDIA_CHAPTER_CATALOGUE: Asset = asset!("/assets/cll/media/chapter-catalogue.png");
const CLL_MEDIA_CHAPTER_CONNECTIVES: Asset = asset!("/assets/cll/media/chapter-connectives.png");
const CLL_MEDIA_CHAPTER_GRAMMARS: Asset = asset!("/assets/cll/media/chapter-grammars.png");
const CLL_MEDIA_CHAPTER_LETTERALS: Asset = asset!("/assets/cll/media/chapter-letterals.png");
const CLL_MEDIA_CHAPTER_LUJVO: Asset = asset!("/assets/cll/media/chapter-lujvo.png");
const CLL_MEDIA_CHAPTER_MEKSO: Asset = asset!("/assets/cll/media/chapter-mekso.png");
const CLL_MEDIA_CHAPTER_MORPHOLOGY: Asset = asset!("/assets/cll/media/chapter-morphology.png");
const CLL_MEDIA_CHAPTER_NEGATION: Asset = asset!("/assets/cll/media/chapter-negation.png");
const CLL_MEDIA_CHAPTER_PHONOLOGY: Asset = asset!("/assets/cll/media/chapter-phonology.png");
const CLL_MEDIA_CHAPTER_QUANTIFIERS: Asset = asset!("/assets/cll/media/chapter-quantifiers.png");
const CLL_MEDIA_CHAPTER_RELATIVE_CLAUSES: Asset =
    asset!("/assets/cll/media/chapter-relative-clauses.png");
const CLL_MEDIA_CHAPTER_SELBRI: Asset = asset!("/assets/cll/media/chapter-selbri.png");
const CLL_MEDIA_CHAPTER_STRUCTURE: Asset = asset!("/assets/cll/media/chapter-structure.png");
const CLL_MEDIA_CHAPTER_SUMTI: Asset = asset!("/assets/cll/media/chapter-sumti.png");
const CLL_MEDIA_CHAPTER_SUMTI_TCITA: Asset = asset!("/assets/cll/media/chapter-sumti-tcita.png");
const CLL_MEDIA_CHAPTER_TENSES: Asset = asset!("/assets/cll/media/chapter-tenses.png");
const CLL_MEDIA_CHAPTER_TOUR: Asset = asset!("/assets/cll/media/chapter-tour.png");
const CLL_MEDIA_LOGO: Asset = asset!("/assets/cll/media/logo.png");
const DEFAULT_GENTUFA_TEXT: &str = jbotci_web_core::DEFAULT_GENTUFA_TEXT;
const VLACKU_SEARCH_DEBOUNCE_MS: i32 = 900;
const CUKTA_SEARCH_DEBOUNCE_MS: i32 = VLACKU_SEARCH_DEBOUNCE_MS;
const VLACKU_URL_DEBOUNCE_MS: i32 = 450;
const COMPUTE_CHANNEL_GENTUFA: &str = "gentufa-page";
const COMPUTE_CHANNEL_CUKTA: &str = "cukta-page";
const COMPUTE_CHANNEL_VLACKU: &str = "vlacku-page";
const COMPUTE_CHANNEL_GIMFIHI: &str = "gimfihi-page";
#[cfg(target_arch = "wasm32")]
const COMPUTE_CHANNEL_EMBEDDINGS: &str = "embedding-corpus";
const COMPUTE_CHANNEL_EXPORT: &str = "gentufa-export";
const EMBEDDING_CHANNEL_VLACKU_SEMANTIC: &str = "embedding-vlacku-semantic";
const EMBEDDING_CHANNEL_CUKTA_SEMANTIC: &str = "embedding-cukta-semantic";
const ASYNC_ACTIVITY_INDICATOR_DELAY_MS: i32 = 100;
const SEMANTIC_LOADING_MESSAGE_DELAY_MS: i32 = 100;
const SEMANTIC_SEARCH_SETUP_MESSAGE: &str = "Download model and embeddings to use semantic search";
const SEMANTIC_SEARCH_SETUP_LINK_LABEL: &str = "Download";
const SEMANTIC_SEARCH_SETUP_LINK_SUFFIX: &str = " model and embeddings to use semantic search";
const SEMANTIC_UPDATE_CHECKING_MESSAGE: &str = "Checking for a semantic search update.";
const SEMANTIC_UPDATE_RUNNING_MESSAGE: &str = "Updating semantic search data.";
const EMBEDDING_DICTIONARY_READY_DETAIL: &str =
    "Dictionary ready. The CLL pack for this version is not available.";
const EMBEDDING_CLL_READY_DETAIL: &str =
    "The dictionary pack for this version is not available. CLL ready.";
const EMBEDDING_INDEX_NEEDS_UPDATE_CODE: &str = "embedding-index-needs-update";
const EMBEDDING_PACK_ABSENT_CODE: &str = "embedding-pack-absent";
const EMBEDDING_CORPUS_VLACKU: &str = "vlacku-en";
const EMBEDDING_CORPUS_CUKTA: &str = "cukta-cll";
const PAGE_FIND_INPUT_ID: &str = "app-page-find-input";
#[cfg(target_arch = "wasm32")]
const VLACKU_JVOZBA_MIN_WIDTH_PX: f64 = 981.0;
#[cfg(target_arch = "wasm32")]
const CUKTA_TOC_FORCED_AUTOHIDE_WIDTH_PX: f64 = 1100.0;
#[cfg(any(target_arch = "wasm32", feature = "desktop"))]
const VLACKU_JVOZBA_HEIGHT_SCALE: f64 = 0.5;
const VLACKU_JVOZBA_LAYOUT_FRAME_PASSES: u8 = 2;
const GENTUFA_BLOCK_REFERENCE_LAYOUT_DELAY_MS: i32 = 30;
const GENTUFA_BLOCK_REFERENCE_LAYOUT_FRAME_PASSES: u8 = 2;
const GENTUFA_TREE_LAYOUT_DELAY_MS: i32 = 30;
const GENTUFA_TREE_LAYOUT_FRAME_PASSES: u8 = 2;
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
const BLOCK_REFERENCE_LABEL_GAP_PX: f64 = 8.0;
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
const BLOCK_REFERENCE_CONTAINMENT_GAP_PX: f64 = 1.0;
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
const DICTIONARY_TOOLTIP_VIEWPORT_MARGIN_PX: f64 = 8.0;
#[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
const DICTIONARY_TOOLTIP_HOST_GAP_PX: f64 = 8.0;
const DIALECT_SETTINGS_STORAGE_KEY: &str = "jbotci.dialect-settings.v1";
const EMBEDDING_MODEL_STORAGE_KEY: &str = "jbotci.embedding-model.v1";
#[cfg(not(target_arch = "wasm32"))]
const F2LLM_NATIVE_80M_MODEL_KEY: &str = "f2llm-v2-80m-q4-k-m-320";
#[cfg(not(target_arch = "wasm32"))]
const F2LLM_NATIVE_160M_MODEL_KEY: &str = "f2llm-v2-160m-q4-k-m-640";
#[cfg(not(target_arch = "wasm32"))]
const F2LLM_NATIVE_330M_MODEL_KEY: &str = "f2llm-v2-330m-q4-k-m-896";
#[cfg(not(target_arch = "wasm32"))]
const F2LLM_NATIVE_0_6B_MODEL_KEY: &str = "f2llm-v2-0.6b-q4-k-m-1024";
const F2LLM_80M_MODEL_KEY: &str = "f2llm-v2-80m-q4-320";
#[cfg(target_arch = "wasm32")]
const F2LLM_160M_MODEL_KEY: &str = "f2llm-v2-160m-q4-640";
#[cfg(any(target_arch = "wasm32", test))]
const F2LLM_330M_MODEL_KEY: &str = "f2llm-v2-330m-q4-896";
#[cfg(target_arch = "wasm32")]
const F2LLM_0_6B_MODEL_KEY: &str = "f2llm-v2-0.6b-q4-1024";
#[cfg(target_arch = "wasm32")]
const F2LLM_WASM_RUNTIME: &str = "jbotci-onnxruntime-web-f2llm";
#[cfg(target_arch = "wasm32")]
const F2LLM_BROWSER_QUERY_PREFIX: &str =
    "Instruct: Given a question, retrieve passages that can help answer the question.\nQuery: ";
#[cfg(target_arch = "wasm32")]
const F2LLM_BROWSER_POOLING: &str = "token_weighted_mean_normalized_windows";
#[cfg(target_arch = "wasm32")]
const F2LLM_BROWSER_VECTOR_SPACE_KEY: &str = "jbotci-browser-f2llm-q4-f16-windowed-512-v3";
#[cfg(target_arch = "wasm32")]
const F2LLM_BROWSER_MAX_SEQUENCE_LENGTH: usize = 512;
#[cfg(target_arch = "wasm32")]
const F2LLM_BROWSER_LOCAL_EMBED_BATCH_SIZE: usize = 64;
#[cfg(target_arch = "wasm32")]
const MI_B: usize = 1024 * 1024;
#[cfg(target_arch = "wasm32")]
const WEB_EMBEDDING_MODEL_OPTIONS: &[EmbeddingModelOption] = &[
    EmbeddingModelOption {
        key: F2LLM_80M_MODEL_KEY,
        label: "F2LLM v2 80M",
    },
    EmbeddingModelOption {
        key: F2LLM_160M_MODEL_KEY,
        label: "F2LLM v2 160M",
    },
    EmbeddingModelOption {
        key: F2LLM_330M_MODEL_KEY,
        label: "F2LLM v2 330M",
    },
    EmbeddingModelOption {
        key: F2LLM_0_6B_MODEL_KEY,
        label: "F2LLM v2 0.6B",
    },
];
#[cfg(not(target_arch = "wasm32"))]
const NATIVE_EMBEDDING_MODEL_OPTIONS: &[EmbeddingModelOption] = &[
    EmbeddingModelOption {
        key: F2LLM_NATIVE_80M_MODEL_KEY,
        label: "F2LLM v2 80M",
    },
    EmbeddingModelOption {
        key: F2LLM_NATIVE_160M_MODEL_KEY,
        label: "F2LLM v2 160M",
    },
    EmbeddingModelOption {
        key: F2LLM_NATIVE_330M_MODEL_KEY,
        label: "F2LLM v2 330M",
    },
    EmbeddingModelOption {
        key: F2LLM_NATIVE_0_6B_MODEL_KEY,
        label: "F2LLM v2 0.6B",
    },
];

#[requires(true)]
#[ensures(!ret.is_empty())]
#[cfg(target_arch = "wasm32")]
fn browser_embedding_model_catalog_json() -> String {
    serde_json::to_string(&serde_json::json!({
        "schemaVersion": 1,
        "defaultMobileModelKey": F2LLM_80M_MODEL_KEY,
        "defaultDesktopModelKey": F2LLM_330M_MODEL_KEY,
        "wasmFallbackModelKey": F2LLM_80M_MODEL_KEY,
        "models": {
            F2LLM_80M_MODEL_KEY: browser_embedding_model_spec_json(
                F2LLM_80M_MODEL_KEY,
                "F2LLM v2 80M",
                "codefuse-ai/F2LLM-v2-80M",
                "https://assets.jbotci.app/models/f2llm-v2-80m-webgpu/v1",
                Some("https://assets.jbotci.app/models/f2llm-v2-80m-onnx-q4/v1/model_q4.onnx"),
                320usize,
                68usize * MI_B,
                180usize * MI_B,
            ),
            F2LLM_160M_MODEL_KEY: browser_embedding_model_spec_json(
                F2LLM_160M_MODEL_KEY,
                "F2LLM v2 160M",
                "codefuse-ai/F2LLM-v2-160M",
                "https://assets.jbotci.app/models/f2llm-v2-160m-webgpu/v1",
                None,
                640usize,
                110usize * MI_B,
                260usize * MI_B,
            ),
            F2LLM_330M_MODEL_KEY: browser_embedding_model_spec_json(
                F2LLM_330M_MODEL_KEY,
                "F2LLM v2 330M",
                "codefuse-ai/F2LLM-v2-330M",
                "https://assets.jbotci.app/models/f2llm-v2-330m-webgpu/v1",
                None,
                896usize,
                231usize * MI_B,
                420usize * MI_B,
            ),
            F2LLM_0_6B_MODEL_KEY: browser_embedding_model_spec_json(
                F2LLM_0_6B_MODEL_KEY,
                "F2LLM v2 0.6B",
                "codefuse-ai/F2LLM-v2-0.6B",
                "https://assets.jbotci.app/models/f2llm-v2-0.6b-webgpu/v1",
                None,
                1024usize,
                416usize * MI_B,
                700usize * MI_B,
            ),
        },
    }))
    .expect("browser embedding model catalog is JSON-serializable")
}

#[cfg(target_arch = "wasm32")]
#[requires(!model_key.is_empty())]
#[requires(!label.is_empty())]
#[requires(!model_id.is_empty())]
#[requires(!webgpu_artifact_base_url.is_empty())]
#[requires(dimensions > 0)]
#[requires(q4_model_bytes > 0)]
#[requires(q4_min_free_bytes > 0)]
#[ensures(ret.is_object())]
fn browser_embedding_model_spec_json(
    model_key: &str,
    label: &str,
    model_id: &str,
    webgpu_artifact_base_url: &str,
    wasm_onnx_url: Option<&str>,
    dimensions: usize,
    q4_model_bytes: usize,
    q4_min_free_bytes: usize,
) -> serde_json::Value {
    let mut value = serde_json::json!({
        "modelKey": model_key,
        "label": label,
        "modelId": model_id,
        "customRuntime": {
            "runtime": F2LLM_WEBGPU_RUNTIME,
            "version": F2LLM_WEBGPU_RUNTIME_VERSION,
            "artifactBaseUrl": webgpu_artifact_base_url,
            "dtype": "q4",
            "device": "webgpu",
        },
        "preferredRuntime": { "dtype": "q4", "device": "webgpu" },
        "dimensions": dimensions,
        "maxSequenceLength": F2LLM_BROWSER_MAX_SEQUENCE_LENGTH,
        "queryPrefix": F2LLM_BROWSER_QUERY_PREFIX,
        "remoteVectorPacks": true,
        "browserLocalIndexing": true,
        "localVectorSpaceKey": F2LLM_BROWSER_VECTOR_SPACE_KEY,
        "vectorElementType": "f16le",
        "embedBatchSize": F2LLM_BROWSER_LOCAL_EMBED_BATCH_SIZE,
        "modelSizeEstimates": { "q4": q4_model_bytes },
        "minFreeBytesByDtype": { "q4": q4_min_free_bytes },
        "outputPooling": F2LLM_BROWSER_POOLING,
    });
    if let Some(wasm_onnx_url) = wasm_onnx_url {
        value["wasmRuntime"] = serde_json::json!({
            "runtime": F2LLM_WASM_RUNTIME,
            "version": F2LLM_RUNTIME_VERSION,
            "onnxUrl": wasm_onnx_url,
            "dtype": "q4",
            "device": "wasm",
        });
    }
    value
}

#[cfg(target_arch = "wasm32")]
thread_local! {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum ThemeMode {
    Auto,
    Day,
    Night,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum TopbarSettingsLayout {
    BothInline,
    #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
    ThemeInline,
    #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
    NoneInline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum TopbarNavLayout {
    Full,
    #[cfg(any(test, target_arch = "wasm32", feature = "desktop"))]
    Carousel,
}

#[invariant(!self.settings.shows_orthography_inline() || self.settings.shows_theme_inline())]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TopbarLayout {
    settings: TopbarSettingsLayout,
    nav: TopbarNavLayout,
}

/// The one state that owns the reference arrows and cards.
///
/// `pointer_hovered` is written only by mouse pointer enter and
/// leave. `cards_open` is written only by the label toggle and by
/// the one close function. The arrow target is derived, never
/// stored: open cards pin their label's arrows, and pointer hover
/// shows arrows only while no cards are open. Touch and keyboard
/// input never write `pointer_hovered`, so they cannot leave a
/// stuck hover behind.
#[invariant(overlay.is_none() || cards_open.marker().is_some() || pointer_hovered.is_some())]
#[derive(Debug, Clone, Default, PartialEq)]
struct ReferenceInteractionState {
    pointer_hovered: Option<HoveredReference>,
    cards_open: ReferenceCardsOpen,
    overlay: Option<ArrowOverlay>,
    measurement_id: u64,
}

impl ReferenceInteractionState {
    #[requires(true)]
    #[ensures(match &self.cards_open {
        ReferenceCardsOpen::LabelClick { marker } => ret == Some(marker),
        ReferenceCardsOpen::Closed => ret == self.pointer_hovered.as_ref(),
    })]
    fn arrow_target(&self) -> Option<&HoveredReference> {
        self.cards_open.marker().or(self.pointer_hovered.as_ref())
    }
}

/// The marker that the user points at or opened. It holds the identity of
/// the marker and not its text, because two references can have the same
/// label.
#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct HoveredReference {
    key: ReferenceMarkerKey,
}

/// Why the reference cards are open.
///
/// A word shows its dictionary card on hover, and that path never
/// writes this type. A reference label shows its cards only after a
/// click, a tap, or Enter or Space on the focused label, so the only
/// open reason here is `LabelClick`. Label hover alone can never
/// create an open value, so the two paths cannot mix.
#[invariant(::Closed => true)]
#[invariant(::LabelClick => true)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum ReferenceCardsOpen {
    #[default]
    Closed,
    LabelClick {
        marker: HoveredReference,
    },
}

impl ReferenceCardsOpen {
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::LabelClick { .. }))]
    fn marker(&self) -> Option<&HoveredReference> {
        match self {
            Self::Closed => None,
            Self::LabelClick { marker } => Some(marker),
        }
    }

    #[requires(true)]
    #[ensures(ret == (self.marker() == Some(marker)))]
    fn is_label_click_for(&self, marker: &HoveredReference) -> bool {
        self.marker() == Some(marker)
    }
}

#[invariant(width.is_finite() && *width > 0.0)]
#[invariant(height.is_finite() && *height > 0.0)]
#[invariant(!paths.is_empty())]
#[derive(Debug, Clone, PartialEq)]
struct ArrowOverlay {
    width: f64,
    height: f64,
    paths: Vec<String>,
}

#[cfg(any(target_arch = "wasm32", feature = "desktop", test))]
#[invariant(left.is_finite() && top.is_finite() && right.is_finite() && bottom.is_finite())]
#[invariant(left <= right)]
#[invariant(top <= bottom)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct ReferenceRect {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct UserSettings {
    theme: ThemeMode,
    orthography: GentufaOrthography,
    stress: StressMark,
    glides: GlideMark,
    error_context_depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct GentufaComputeInputs {
    route: AppRoute,
    settings: UserSettings,
    dialect_settings: DialectSettings,
    display: GentufaDisplayState,
    view_mode: GentufaWebViewMode,
    text: String,
    dialect_text: String,
    text_explicit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct GentufaLayoutInputs {
    route: AppRoute,
    parsed_text_len: usize,
    parsed_dialect_len: usize,
    display: GentufaDisplayState,
    view_mode: GentufaWebViewMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct EmbeddingModelOption {
    key: &'static str,
    label: &'static str,
}

#[invariant(::Absent => true)]
#[invariant(::Downloading => true)]
#[invariant(::VerifiedCurrent => true)]
#[invariant(::Stale => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum EmbeddingCorpusState {
    Absent,
    Downloading,
    VerifiedCurrent,
    Stale,
}

/// The operation that currently owns embedding settings.
///
/// Busy is manual setup, automatic setup, or removal. Refresh is not busy,
/// so a user action can replace it. Idle is the start and the end of an
/// accepted run.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmbeddingSettingsPhase {
    Idle,
    Refresh,
    ManualSetup,
    AutomaticSetup,
    Remove,
}

impl EmbeddingSettingsPhase {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::ManualSetup | Self::AutomaticSetup | Self::Remove))]
    fn is_busy(self) -> bool {
        matches!(
            self,
            Self::ManualSetup | Self::AutomaticSetup | Self::Remove
        )
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::ManualSetup | Self::AutomaticSetup))]
    fn is_setup(self) -> bool {
        matches!(self, Self::ManualSetup | Self::AutomaticSetup)
    }
}

/// One settings control. The shell runs it, so leaving the page does not cancel it.
#[invariant(::Select(key) => !key.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum EmbeddingSettingsAction {
    Select(String),
    Download,
    Update,
    OpenRemove,
    CancelRemove,
    ConfirmRemove,
}

/// The generation and phase a reply must match.
///
/// Idle is not a run, and generation 0 is the state before the first run.
#[invariant(*generation > 0 && *phase != EmbeddingSettingsPhase::Idle)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EmbeddingRunToken {
    generation: u64,
    phase: EmbeddingSettingsPhase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct EmbeddingSettingsState {
    corpora: std::collections::BTreeMap<String, EmbeddingCorpusState>,
    selected_model_key: String,
    selected_model_label: String,
    effective_model_key: String,
    webgpu_available: Option<bool>,
    status: String,
    detail: String,
    model_size: String,
    index_size: String,
    progress_kind: Option<String>,
    progress_label: Option<String>,
    progress_loaded: Option<u64>,
    progress_total: Option<u64>,
    progress_percent: Option<u8>,
    generation: u64,
    phase: EmbeddingSettingsPhase,
    remove_confirmation_open: bool,
}

impl EmbeddingSettingsState {
    #[requires(true)]
    #[ensures(ret == self.phase.is_busy())]
    fn is_busy(&self) -> bool {
        self.phase.is_busy()
    }
}

/// Whether the latest setup is still running or has ended.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmbeddingSetupOutcome {
    Running,
    Succeeded,
    Failed,
}

/// The one setup a search can join. It stays after the setup ends.
#[invariant(*generation > 0 && !model_key.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct EmbeddingSetupRecord {
    generation: u64,
    model_key: String,
    vlacku_verified: bool,
    cukta_verified: bool,
    outcome: EmbeddingSetupOutcome,
}

/// The latest setup and one waiter. Refresh and removal are absent.
#[invariant(true)]
#[derive(Clone)]
struct EmbeddingRunInner {
    latest: Option<EmbeddingSetupRecord>,
    waiter: Option<std::task::Waker>,
}

/// Shared setup record. Search tasks and the settings page hold clones.
/// The clones share one record, so a setup that ends during a search is still visible.
#[invariant(true)]
#[derive(Clone)]
struct EmbeddingRunLedger {
    inner: std::rc::Rc<std::cell::RefCell<EmbeddingRunInner>>,
}

impl Default for EmbeddingRunLedger {
    #[requires(true)]
    #[ensures(ret.latest().is_none())]
    #[ensures(ret.ignored_generation() == 0)]
    fn default() -> Self {
        Self {
            inner: std::rc::Rc::new(std::cell::RefCell::new(EmbeddingRunInner {
                latest: None,
                waiter: None,
            })),
        }
    }
}

impl EmbeddingRunLedger {
    #[requires(true)]
    #[ensures(true)]
    fn latest(&self) -> Option<EmbeddingSetupRecord> {
        self.inner.borrow().latest.clone()
    }

    /// A setup that already ended. A search that starts now does not join it.
    #[requires(true)]
    #[ensures(ret == 0 || self.latest().is_some_and(|record| {
        record.generation == ret && record.outcome != EmbeddingSetupOutcome::Running
    }))]
    fn ignored_generation(&self) -> u64 {
        match self.inner.borrow().latest.as_ref() {
            Some(record) if record.outcome != EmbeddingSetupOutcome::Running => record.generation,
            _ => 0,
        }
    }

    /// Replace a finished setup. A running setup stays, so two setups cannot overlap.
    #[requires(generation > 0)]
    #[requires(!model_key.is_empty())]
    #[ensures(!ret -> self.latest().is_some_and(|record| record.outcome == EmbeddingSetupOutcome::Running))]
    #[ensures(ret -> self.latest().is_some_and(|record| {
        record.generation == generation
            && record.model_key == model_key
            && record.outcome == EmbeddingSetupOutcome::Running
            && !record.vlacku_verified
            && !record.cukta_verified
    }))]
    fn begin_setup(&self, generation: u64, model_key: &str) -> bool {
        let waker = {
            let mut inner = self.inner.borrow_mut();
            if inner
                .latest
                .as_ref()
                .is_some_and(|record| record.outcome == EmbeddingSetupOutcome::Running)
            {
                None
            } else {
                inner.latest = Some(new!(EmbeddingSetupRecord {
                    generation: generation,
                    model_key: model_key.to_owned(),
                    vlacku_verified: false,
                    cukta_verified: false,
                    outcome: EmbeddingSetupOutcome::Running,
                }));
                Some(inner.waiter.take())
            }
        };
        let Some(waker) = waker else {
            return false;
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        true
    }

    /// Record one verified corpus while this setup still owns the record.
    #[requires(generation > 0)]
    #[requires(corpus_id == EMBEDDING_CORPUS_VLACKU || corpus_id == EMBEDDING_CORPUS_CUKTA)]
    #[ensures(true)]
    fn note_verified(&self, generation: u64, corpus_id: &str) {
        let waker = {
            let mut inner = self.inner.borrow_mut();
            let Some(record) = inner.latest.clone() else {
                return;
            };
            if record.generation != generation || record.outcome != EmbeddingSetupOutcome::Running {
                return;
            }
            let (vlacku_verified, cukta_verified) = match corpus_id {
                EMBEDDING_CORPUS_VLACKU if !record.vlacku_verified => (true, record.cukta_verified),
                EMBEDDING_CORPUS_CUKTA if !record.cukta_verified => (record.vlacku_verified, true),
                _ => return,
            };
            inner.latest = Some(record.with_data(data! {
                vlacku_verified: vlacku_verified,
                cukta_verified: cukta_verified,
            }));
            inner.waiter.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// End the setup that owns this generation. A late reply does not replace a newer setup.
    #[requires(generation > 0)]
    #[ensures(true)]
    fn finish_setup(&self, generation: u64, vlacku: bool, cukta: bool, success: bool) {
        let waker = {
            let mut inner = self.inner.borrow_mut();
            let Some(record) = inner.latest.clone() else {
                return;
            };
            if record.generation != generation || record.outcome != EmbeddingSetupOutcome::Running {
                return;
            }
            let outcome = if success {
                EmbeddingSetupOutcome::Succeeded
            } else {
                EmbeddingSetupOutcome::Failed
            };
            let vlacku_verified = record.vlacku_verified || vlacku;
            let cukta_verified = record.cukta_verified || cukta;
            inner.latest = Some(record.with_data(data! {
                vlacku_verified: vlacku_verified,
                cukta_verified: cukta_verified,
                outcome: outcome,
            }));
            inner.waiter.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    #[requires(generation > 0 && !model_key.is_empty())]
    #[requires(corpus_id == EMBEDDING_CORPUS_VLACKU || corpus_id == EMBEDDING_CORPUS_CUKTA)]
    #[ensures(true)]
    fn corpus_becomes_current<'a>(
        &'a self,
        generation: u64,
        model_key: &'a str,
        corpus_id: &'a str,
    ) -> impl Future<Output = bool> + 'a {
        let ledger = self.clone();
        std::future::poll_fn(move |context| {
            let mut inner = ledger.inner.borrow_mut();
            let Some(record) = inner.latest.as_ref() else {
                return std::task::Poll::Ready(false);
            };
            let same = record.generation == generation && record.model_key == model_key;
            let verified = (corpus_id == EMBEDDING_CORPUS_VLACKU && record.vlacku_verified)
                || (corpus_id == EMBEDDING_CORPUS_CUKTA && record.cukta_verified);
            let running = record.outcome == EmbeddingSetupOutcome::Running;
            if !same || verified || !running {
                return std::task::Poll::Ready(same && verified);
            }
            inner.waiter = Some(context.waker().clone());
            std::task::Poll::Pending
        })
    }
}

/// Start `phase` as the owner of settings.
///
/// A busy phase refuses the new run and leaves the state unchanged.
/// Any other phase is replaced. The generation advances before the
/// caller spawns the work.
#[requires(phase != EmbeddingSettingsPhase::Idle)]
#[ensures(ret.is_none() -> *state == old(state.clone()))]
#[ensures(ret.as_ref().is_none_or(|token| {
    token.generation > 0
        && token.phase == phase
        && state.phase == phase
        && state.generation == token.generation
        && state.generation == old(state.generation).saturating_add(1).max(1)
}))]
fn begin_embedding_run(
    state: &mut EmbeddingSettingsState,
    runs: &EmbeddingRunLedger,
    phase: EmbeddingSettingsPhase,
) -> Option<EmbeddingRunToken> {
    if state.phase.is_busy() {
        return None;
    }
    let generation = state.generation.saturating_add(1).max(1);
    if phase.is_setup()
        && (state.effective_model_key.is_empty()
            || !runs.begin_setup(generation, &state.effective_model_key))
    {
        return None;
    }
    state.generation = generation;
    state.phase = phase;
    if phase.is_busy() {
        state.remove_confirmation_open = false;
    }
    Some(new!(EmbeddingRunToken { generation, phase }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct DialectHighlightToken {
    class_name: String,
    text: String,
}

type AsyncTaskId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(::Gentufa => true)]
#[invariant(::Cukta => true)]
#[invariant(::Vlacku => true)]
#[invariant(::Gimfihi => true)]
#[invariant(::Settings => true)]
#[invariant(::Export => true)]
enum AsyncTaskKind {
    Gentufa,
    Cukta,
    Vlacku,
    Gimfihi,
    Settings,
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct AsyncActivityTask {
    id: AsyncTaskId,
    kind: AsyncTaskKind,
}

#[invariant(*next_task_id > 0)]
#[invariant(active_tasks.iter().enumerate().all(|(index, task)| {
    task.id > 0 && active_tasks.iter().skip(index + 1).all(|other| other.id != task.id)
}))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct AsyncActivityState {
    next_task_id: AsyncTaskId,
    active_tasks: Vec<AsyncActivityTask>,
}

impl Default for AsyncActivityState {
    #[requires(true)]
    #[ensures(ret.next_task_id == 1)]
    #[ensures(ret.active_tasks.is_empty())]
    fn default() -> Self {
        new!(AsyncActivityState {
            next_task_id: 1,
            active_tasks: Vec::new(),
        })
    }
}

impl AsyncActivityState {
    #[requires(self.next_task_id > 0)]
    #[ensures(ret > 0)]
    fn begin(&mut self, kind: AsyncTaskKind) -> AsyncTaskId {
        let mut data = self.clone().into_data();
        let id = data.next_task_id;
        data.next_task_id = data.next_task_id.saturating_add(1).max(1);
        data.active_tasks.push(AsyncActivityTask { id, kind });
        *self = Self::from_data(data);
        id
    }

    #[requires(task_id > 0)]
    #[ensures(true)]
    fn finish(&mut self, task_id: AsyncTaskId) -> bool {
        let mut data = self.clone().into_data();
        let Some(index) = data.active_tasks.iter().position(|task| task.id == task_id) else {
            return false;
        };
        data.active_tasks.remove(index);
        *self = Self::from_data(data);
        true
    }

    #[requires(true)]
    #[ensures(ret == !self.active_tasks.is_empty())]
    fn is_active(&self) -> bool {
        !self.active_tasks.is_empty()
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_kind(&self, kind: AsyncTaskKind) -> bool {
        self.active_tasks.iter().any(|task| task.kind == kind)
    }
}

#[derive(Debug)]
#[invariant(true)]
struct AsyncActivityGuard {
    activity: Signal<AsyncActivityState>,
    task_id: AsyncTaskId,
    finished: bool,
}

impl AsyncActivityGuard {
    #[requires(true)]
    #[ensures(ret.task_id > 0)]
    fn new(mut activity: Signal<AsyncActivityState>, kind: AsyncTaskKind) -> Self {
        let task_id = activity.with_mut(|state| state.begin(kind));
        Self {
            activity,
            task_id,
            finished: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(&mut self) {
        if self.finished {
            return;
        }
        let task_id = self.task_id;
        self.activity.with_mut(|state| {
            state.finish(task_id);
        });
        self.finished = true;
    }
}

impl Drop for AsyncActivityGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.finish();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct LatestAsyncTask {
    task: Task,
    task_id: AsyncTaskId,
}

#[requires(true)]
#[ensures(true)]
fn spawn_tracked(
    activity: Signal<AsyncActivityState>,
    kind: AsyncTaskKind,
    future: impl Future<Output = ()> + 'static,
) -> Task {
    let guard = AsyncActivityGuard::new(activity, kind);
    spawn(async move {
        let _guard = guard;
        future.await;
    })
}

#[requires(true)]
#[ensures(true)]
fn cancel_latest_task(mut slot: Signal<Option<LatestAsyncTask>>) {
    if let Some(latest) = slot.write().take() {
        latest.task.cancel();
    }
}

#[requires(task_id > 0)]
#[ensures(true)]
fn clear_latest_task_if_current(mut slot: Signal<Option<LatestAsyncTask>>, task_id: AsyncTaskId) {
    slot.with_mut(|current| {
        if current
            .as_ref()
            .is_some_and(|latest| latest.task_id == task_id)
        {
            *current = None;
        }
    });
}

#[requires(true)]
#[ensures(true)]
fn spawn_latest_tracked(
    mut slot: Signal<Option<LatestAsyncTask>>,
    activity: Signal<AsyncActivityState>,
    kind: AsyncTaskKind,
    future: impl Future<Output = ()> + 'static,
) -> Task {
    cancel_latest_task(slot);
    let guard = AsyncActivityGuard::new(activity, kind);
    let task_id = guard.task_id;
    let slot_for_task = slot;
    let task = spawn(async move {
        let _guard = guard;
        future.await;
        clear_latest_task_if_current(slot_for_task, task_id);
    });
    slot.set(Some(LatestAsyncTask { task, task_id }));
    task
}

/// Whether `task` still waits for the answer to `request`. `sent` is the last
/// request that its slot sent.
///
/// A second request for the same page would cancel the first one. The cancel
/// ends the worker, with the book or the dictionary that it holds (#1498). A
/// meaning search needs this check: a change of the search wakes the page
/// effect directly and through the search result, in no fixed order.
#[requires(true)]
#[ensures(!ret || task.peek().is_some())]
fn compute_request_is_open(
    task: Signal<Option<LatestAsyncTask>>,
    sent: Signal<Option<WebComputeRequest>>,
    request: &WebComputeRequest,
) -> bool {
    task.peek().is_some() && sent.peek().as_ref() == Some(request)
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
struct VlackuSemanticResultState {
    state: Option<VlackuWebState>,
    hits: Vec<VlackuSemanticSearchHit>,
    message: Option<String>,
    loading: bool,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
struct CuktaSemanticResultState {
    state: Option<CuktaWebSearchState>,
    hits: Vec<CuktaSemanticSearchHit>,
    message: Option<String>,
    loading: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct GentufaAsyncPageState {
    state: Option<GentufaWebState>,
    source: Option<IndexedSource<'static>>,
    result: GentufaWebResult,
    /// The name of `result`. Each stored result takes a fresh serial.
    result_serial: GentufaResultSerial,
    meta: Option<PageMeta>,
    loading: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct CuktaAsyncPageState {
    state: Option<CuktaWebState>,
    page: CuktaPageData,
    meta: Option<PageMeta>,
    loading: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct CuktaPendingScroll {
    mode: CuktaPendingScrollMode,
    target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum CuktaPendingScrollMode {
    Anchor,
    Stored,
    Top,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
struct VlackuAsyncResultState {
    state: Option<VlackuWebState>,
    result: VlackuWebResult,
    meta: Option<PageMeta>,
    loading: bool,
    error: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone, Default)]
#[invariant(true)]
struct GimfihiTestSlot {
    committed: Option<Signal<GimfihiWebState>>,
    result: Option<Signal<GimfihiAsyncResultState>>,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
struct GimfihiAsyncResultState {
    state: Option<GimfihiWebState>,
    result: GimfihiWebResult,
    meta: Option<PageMeta>,
    loading: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct GentufaDisplayState {
    show_elided: bool,
    show_glosses: bool,
    show_compounds: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct VlackuJvozbaPaneState {
    open: bool,
    mode: VlackuJvozbaMode,
    items: Vec<VlackuJvozbaItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct VlackuJvozbaDragState {
    start_index: usize,
    target_index: usize,
    item_height: usize,
    preview_visible: bool,
}

#[invariant(self.start_x.is_finite())]
#[invariant(self.start_width >= cukta_toc_width_min() && self.start_width <= cukta_toc_width_max())]
#[derive(Debug, Clone, PartialEq)]
struct CuktaTocResizeState {
    start_x: f64,
    start_width: f64,
}

#[invariant(self.expanded.iter().all(|node_id| !node_id.is_empty()))]
#[invariant(self.collapsed.iter().all(|node_id| !node_id.is_empty()))]
#[invariant(
    self.expanded
        .iter()
        .all(|expanded| !self.collapsed.iter().any(|collapsed| collapsed == expanded))
)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct CuktaTocExpansionState {
    expanded: Vec<String>,
    collapsed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct CuktaTocInteractionState {
    pinned: bool,
    overlay_visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum CuktaTocButtonState {
    Hidden,
    ForcedAutoHideVisible,
    PinnedVisible,
    UnpinnedVisible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum CuktaTocButtonAction {
    ShowOverlay,
    HideOverlay,
    Pin,
    Unpin,
}

impl Default for UserSettings {
    #[requires(true)]
    #[ensures(ret.theme == ThemeMode::Auto)]
    fn default() -> Self {
        Self {
            theme: ThemeMode::Auto,
            orthography: GentufaOrthography::Latin,
            stress: StressMark::Acute,
            glides: GlideMark::Breve,
            error_context_depth: 1,
        }
    }
}

impl Default for GentufaAsyncPageState {
    #[requires(true)]
    #[ensures(matches!(ret.result, GentufaWebResult::Blank))]
    fn default() -> Self {
        Self {
            state: None,
            source: None,
            result: GentufaWebResult::Blank,
            result_serial: GentufaResultSerial::fresh(),
            meta: None,
            loading: false,
            error: None,
        }
    }
}

impl Default for CuktaAsyncPageState {
    #[requires(true)]
    #[ensures(ret.state.is_none())]
    fn default() -> Self {
        Self {
            state: None,
            page: cukta_loading_page_data("Loading CLL page."),
            meta: None,
            loading: false,
            error: None,
        }
    }
}

impl Default for VlackuAsyncResultState {
    #[requires(true)]
    #[ensures(ret.state.is_none())]
    fn default() -> Self {
        let state = VlackuWebState::default();
        Self {
            state: None,
            result: vlacku_loading_result(&state, "Loading dictionary results."),
            meta: None,
            loading: false,
            error: None,
        }
    }
}

impl Default for GimfihiAsyncResultState {
    #[requires(true)]
    #[ensures(ret.state.is_none())]
    fn default() -> Self {
        let state = GimfihiWebState::default();
        Self {
            state: None,
            result: gimfihi_empty_result(&state),
            meta: None,
            loading: false,
            error: None,
        }
    }
}

impl Default for EmbeddingSettingsState {
    #[requires(true)]
    #[ensures(!ret.is_busy())]
    #[ensures(ret.generation == 0)]
    #[ensures(ret.phase == EmbeddingSettingsPhase::Idle)]
    fn default() -> Self {
        let selected_model_key = load_embedding_model_key();
        let selected_model_label = embedding_model_label(&selected_model_key).to_owned();
        Self {
            effective_model_key: selected_model_key.clone(),
            selected_model_key,
            selected_model_label,
            webgpu_available: None,
            status: "unknown".to_owned(),
            corpora: std::collections::BTreeMap::new(),
            detail: "Checking embedding storage.".to_owned(),
            model_size: "unknown".to_owned(),
            index_size: "unknown".to_owned(),
            progress_kind: None,
            progress_label: None,
            progress_loaded: None,
            progress_total: None,
            progress_percent: None,
            generation: 0,
            phase: EmbeddingSettingsPhase::Idle,
            remove_confirmation_open: false,
        }
    }
}

impl Default for VlackuSemanticResultState {
    #[requires(true)]
    #[ensures(!ret.loading)]
    fn default() -> Self {
        Self {
            state: None,
            hits: Vec::new(),
            message: None,
            loading: false,
        }
    }
}

impl Default for CuktaSemanticResultState {
    #[requires(true)]
    #[ensures(!ret.loading)]
    fn default() -> Self {
        Self {
            state: None,
            hits: Vec::new(),
            message: None,
            loading: false,
        }
    }
}

impl Default for GentufaDisplayState {
    #[requires(true)]
    #[ensures(!ret.show_elided)]
    #[ensures(!ret.show_glosses)]
    #[ensures(ret.show_compounds)]
    fn default() -> Self {
        Self {
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        }
    }
}

impl Default for VlackuJvozbaPaneState {
    #[requires(true)]
    #[ensures(!ret.open)]
    fn default() -> Self {
        Self {
            open: false,
            mode: VlackuJvozbaMode::Lujvo,
            items: Vec::new(),
        }
    }
}

impl Default for CuktaTocExpansionState {
    #[requires(true)]
    #[ensures(ret.expanded.is_empty())]
    #[ensures(ret.collapsed.is_empty())]
    fn default() -> Self {
        new!(CuktaTocExpansionState {
            expanded: Vec::new(),
            collapsed: Vec::new(),
        })
    }
}

// The worker stores this function before it imports the module.
// Rust main calls it after fetch, compile, and instantiate.
// The page does not call it. A worker has no window document.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = globalThis, js_name = jbotciWorkerStarted)]
    fn jbotci_worker_started();
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub fn launch_app() {
    if is_window_document_context() {
        #[cfg(feature = "web")]
        {
            let (dom, config) = browser_history::web_app();
            dioxus::web::launch::launch_virtual_dom(dom, config);
        }
        #[cfg(not(feature = "web"))]
        dioxus::launch(App);
    } else {
        jbotci_worker_started();
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "desktop")))]
#[requires(true)]
#[ensures(true)]
pub fn launch_app() {
    dioxus::launch(App);
}

#[cfg(all(not(target_arch = "wasm32"), feature = "desktop"))]
#[requires(true)]
#[ensures(true)]
pub fn launch_app() {
    dioxus::LaunchBuilder::new()
        .with_cfg(
            dioxus::desktop::Config::new()
                .with_window(dioxus::desktop::WindowBuilder::new().with_title(APP_DISPLAY_NAME)),
        )
        .launch(App);
}

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
fn is_window_document_context() -> bool {
    let global = js_sys::global();
    let Ok(window) = js_sys::Reflect::get(&global, &JsValue::from_str("window")) else {
        return false;
    };
    if window.is_null() || window.is_undefined() {
        return false;
    }
    let Ok(document) = js_sys::Reflect::get(&window, &JsValue::from_str("document")) else {
        return false;
    };
    !document.is_null() && !document.is_undefined()
}

#[requires(true)]
#[ensures(ret.gentufa)]
fn _feature_availability_for_linking() -> WebFeatureAvailability {
    WebFeatureAvailability::default()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod compound_dom_tests;

#[cfg(test)]
mod tooltip_dom_tests;

#[cfg(test)]
mod page_find_view_tests;

#[cfg(any(test, all(target_arch = "wasm32", feature = "web-page-find-tests")))]
mod page_find_fixtures;
