mod cukta;
mod gentufa;
mod gimfihi;
mod jvozba;
mod setup;
mod vlacku;
mod vlasei;
mod vlatai;

pub(super) use cukta::run_cukta;
pub(super) use gentufa::run_gentufa;
pub(super) use gimfihi::run_gimfihi;
pub(super) use jvozba::run_jvozba;
pub(super) use setup::run_setup;
pub use vlacku::VlackuRenderOptions;
pub(super) use vlacku::{
    render_dictionary_definitions_with_limits, render_vlacku_output,
    render_vlacku_output_with_options, render_vlacku_output_with_width, run_vlacku,
};
pub(super) use vlasei::run_vlasei;
pub(super) use vlatai::run_vlatai;

#[bityzba::requires(true)]
#[bityzba::ensures(true)]
fn semantic_search_error_message(error: &anyhow::Error, show_setup_hint: bool) -> String {
    use jbotci_embeddings::EmbeddingError;
    let underlying = match error.downcast_ref::<EmbeddingError>() {
        Some(EmbeddingError::SearchIndex { source, .. }) => Some(source.as_ref()),
        other => other,
    };
    let needs_hint = underlying.is_some_and(|error| match error {
        EmbeddingError::InvalidIndex { .. } | EmbeddingError::MissingIndexFile { .. } => true,
        EmbeddingError::Environment { .. }
        | EmbeddingError::Io { .. }
        | EmbeddingError::Json { .. }
        | EmbeddingError::Http { .. }
        | EmbeddingError::InvalidModel { .. }
        | EmbeddingError::SearchIndex { .. }
        | EmbeddingError::UnsupportedModel { .. }
        | EmbeddingError::SkipValidationRequiresPrecomputed
        | EmbeddingError::SymlinkCopySource { .. }
        | EmbeddingError::MissingCompatiblePack { .. }
        | EmbeddingError::DimensionMismatch { .. }
        | EmbeddingError::Backend { .. } => false,
    });
    if show_setup_hint && needs_hint {
        format!("{}\nRun `jbotci setup --embedding`.", underlying.unwrap())
    } else {
        error.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn local_semantic_search_index_errors_include_the_setup_command() {
        use jbotci_embeddings::EmbeddingError;
        for corpus in ["vlacku-en", "cukta-cll"] {
            let message = format!("corpus `{corpus}` fingerprint mismatch");
            let error = anyhow::Error::new(EmbeddingError::InvalidIndex {
                message: message.clone(),
            });
            assert_eq!(
                semantic_search_error_message(&error, true),
                format!("{message}\nRun `jbotci setup --embedding`.")
            );
            assert_eq!(semantic_search_error_message(&error, false), message);
            let wrapped = anyhow::Error::new(EmbeddingError::SearchIndex {
                kind: jbotci_embeddings::SearchIndexFailure::Stale,
                source: Box::new(EmbeddingError::InvalidIndex {
                    message: message.clone(),
                }),
            });
            assert_eq!(
                semantic_search_error_message(&wrapped, true),
                format!("{message}\nRun `jbotci setup --embedding`.")
            );
        }
        for wrapped in [false, true] {
            let missing = EmbeddingError::MissingIndexFile {
                path: "pack/manifest.json".into(),
                description: "manifest".into(),
            };
            let message = missing.to_string();
            let error = if wrapped {
                EmbeddingError::SearchIndex {
                    kind: jbotci_embeddings::SearchIndexFailure::Missing,
                    source: Box::new(missing),
                }
            } else {
                missing
            };
            let error = anyhow::Error::new(error);
            assert_eq!(
                semantic_search_error_message(&error, true),
                format!("{message}\nRun `jbotci setup --embedding`.")
            );
            assert_eq!(semantic_search_error_message(&error, false), message);
        }
        let error = EmbeddingError::DimensionMismatch {
            expected: 4,
            actual: 2,
        };
        let cause = error.to_string();
        assert_eq!(
            semantic_search_error_message(&anyhow::Error::new(error), true),
            cause
        );
    }
}
