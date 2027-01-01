use super::{DocumentSnapshot, ResolvedDiagnostic, WordSnapshot};
use crate::{LineIndex, PositionEncoding};
#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_diagnostics::Diagnostic;
use jbotci_interrupt::{CancellationToken, Interrupted};
use jbotci_web_core::{
    GentufaMorphologyAnalysis, GentufaWebError, GentufaWebOptions,
    analyze_gentufa_morphology_indexed, complete_gentufa_indexed_analysis,
};
use std::sync::Arc;

/// Immutable diagnostics-only view of one document version.
#[invariant(text.len() == line_index.byte_len())]
#[expensive_invariant(text.as_ref() == line_index.text())]
#[derive(Debug, Clone)]
pub struct DiagnosticSnapshot {
    pub text: Arc<str>,
    pub version: i64,
    pub line_index: LineIndex,
    pub diagnostics: Vec<Diagnostic>,
}

impl DiagnosticSnapshot {
    #[requires(true)]
    #[ensures(ret.version == snapshot.version)]
    #[bityzba::expensive_ensures(ret.diagnostics == snapshot.diagnostics)]
    pub fn from_confirmed(snapshot: &DocumentSnapshot) -> Self {
        new!(DiagnosticSnapshot {
            text: Arc::clone(&snapshot.text),
            version: snapshot.version,
            line_index: snapshot.line_index.clone(),
            diagnostics: snapshot.diagnostics.clone(),
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.diagnostics.len())]
    pub fn diagnostics(
        &self,
        encoding: PositionEncoding,
    ) -> impl ExactSizeIterator<Item = ResolvedDiagnostic<'_>> + '_ {
        self.diagnostics.iter().map(move |diagnostic| {
            new!(ResolvedDiagnostic {
                diagnostic,
                line_index: &self.line_index,
                encoding,
            })
        })
    }
}

/// The whole current input after morphology. No prior revision contributes diagnostics.
#[invariant(morphology.morphology().errors.is_empty() || !morphology.diagnostics().is_empty())]
#[derive(Debug)]
pub struct PreparedDocumentAnalysis {
    line_index: LineIndex,
    version: i64,
    morphology: GentufaMorphologyAnalysis,
}

impl PreparedDocumentAnalysis {
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|prepared| prepared.version == version))]
    pub fn prepare_indexed(
        line_index: LineIndex,
        version: i64,
        cancellation: &CancellationToken,
    ) -> Result<Self, Interrupted> {
        let options = GentufaWebOptions::default();
        let morphology = match analyze_gentufa_morphology_indexed(
            line_index.indexed_source(),
            &options,
            cancellation,
        ) {
            Ok(morphology) => morphology,
            Err(GentufaWebError::Interrupted) => return Err(Interrupted),
            Err(GentufaWebError::Dialect(error)) => {
                panic!("the built-in default dialect must always compile: {error}")
            }
        };

        Ok(new!(PreparedDocumentAnalysis {
            line_index,
            version,
            morphology
        }))
    }

    /// Return a report only when the full analysis cannot add syntax diagnostics.
    #[requires(true)]
    #[ensures(ret.is_some() == self.morphology.diagnostics_are_final())]
    pub fn final_morphology_report(&self) -> Option<Arc<DiagnosticSnapshot>> {
        self.morphology.diagnostics_are_final().then(|| {
            Arc::new(new!(DiagnosticSnapshot {
                text: self.line_index.shared_text(),
                version: self.version,
                line_index: self.line_index.clone(),
                diagnostics: self.morphology.diagnostics().to_vec(),
            }))
        })
    }

    /// Index the words after the caller has had a chance to publish spelling errors.
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|indexed| indexed.words.version == old(self.version)))]
    pub fn index_words(
        self,
        cancellation: &CancellationToken,
    ) -> Result<IndexedDocumentAnalysis, Interrupted> {
        let data!(PreparedDocumentAnalysis {
            line_index,
            version,
            morphology
        }) = self.into_data();
        let words = Arc::new(WordSnapshot::build(
            line_index,
            version,
            morphology.shared_morphology(),
            cancellation,
        )?);
        Ok(new!(IndexedDocumentAnalysis { words, morphology }))
    }

    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|snapshot| snapshot.version == old(self.version)))]
    pub fn confirm(
        self,
        cancellation: &CancellationToken,
    ) -> Result<DocumentSnapshot, Interrupted> {
        self.index_words(cancellation)?.confirm(cancellation)
    }
}

/// Syntax consumes the same segmentation that word queries read.
#[invariant(std::ptr::eq(words.words.as_ref(), morphology.morphology()))]
#[derive(Debug)]
pub struct IndexedDocumentAnalysis {
    pub words: Arc<WordSnapshot>,
    morphology: GentufaMorphologyAnalysis,
}

impl IndexedDocumentAnalysis {
    /// Complete the authoritative full syntax parse, consuming the morphology result.
    ///
    /// Display requests build their own projections after this parse.
    /// The result is `Interrupted` only when the cancellation flag is set.
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|snapshot| snapshot.version == old(self.words.version)))]
    pub fn confirm(
        self,
        cancellation: &CancellationToken,
    ) -> Result<DocumentSnapshot, Interrupted> {
        let data!(IndexedDocumentAnalysis {
            words,
            morphology,
            ..
        }) = self.into_data();
        let options = GentufaWebOptions::default();
        let analysis = complete_gentufa_indexed_analysis(
            words.line_index.indexed_source(),
            &options,
            morphology,
            cancellation,
        );
        DocumentSnapshot::from_analysis(words, analysis, cancellation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PositionRange;

    /// Confirm with a token that no owner can set.
    #[requires(true)]
    #[ensures(ret.version == old(prepared.version))]
    fn confirm_uncancelled(prepared: PreparedDocumentAnalysis) -> DocumentSnapshot {
        prepared
            .confirm(&CancellationToken::never())
            .expect("a never token does not stop the confirmation")
    }

    /// A token whose flag is already set.
    #[requires(true)]
    #[ensures(ret.is_cancelled_uninstrumented())]
    fn cancelled_token() -> CancellationToken {
        let source = jbotci_interrupt::CancellationSource::new();
        source.cancel();
        source.token()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_set_flag_stops_preparation_and_confirmation() {
        let line_index = LineIndex::new(Arc::from("mi klama\nni'o\ndo cadzu"));
        assert_eq!(
            PreparedDocumentAnalysis::prepare_indexed(line_index.clone(), 1, &cancelled_token())
                .err(),
            Some(Interrupted),
            "the morphology must read the flag"
        );
        let prepared =
            PreparedDocumentAnalysis::prepare_indexed(line_index, 1, &CancellationToken::never())
                .unwrap();
        assert_eq!(
            prepared.confirm(&cancelled_token()).err(),
            Some(Interrupted),
            "the document parse must read the flag"
        );
    }
    #[requires(true)]
    #[ensures(true)]
    fn assert_matches_fresh_open(snapshot: &DocumentSnapshot) {
        let fresh = DocumentSnapshot::new(snapshot.text.to_string(), snapshot.version);
        assert_eq!(snapshot.text.as_ref(), fresh.text.as_ref());
        assert_eq!(snapshot.version, fresh.version);
        assert_eq!(snapshot.words, fresh.words);
        assert_eq!(snapshot.diagnostics, fresh.diagnostics);
        for encoding in [
            PositionEncoding::Utf8,
            PositionEncoding::Utf16,
            PositionEncoding::Utf32,
        ] {
            assert_eq!(
                label_positions(snapshot, encoding),
                label_positions(&fresh, encoding),
                "{encoding:?}"
            );
        }
        assert_eq!(
            snapshot.semantic_tokens().cloned().collect::<Vec<_>>(),
            fresh.semantic_tokens().cloned().collect::<Vec<_>>()
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn label_positions(
        snapshot: &DocumentSnapshot,
        encoding: PositionEncoding,
    ) -> Vec<PositionRange> {
        snapshot
            .diagnostics(encoding)
            .flat_map(|diagnostic| {
                diagnostic
                    .labels()
                    .map(|label| label.positions)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_final_morphology_reports_can_precede_syntax() {
        for text in [
            "",
            " ",
            "@@@",
            "mi si",
            " ni'o do cadzu",
            "mi klama ni'o ",
            "mi ku ni'o mi klma do",
            "mi ku ni'o mi klama do",
            "mí klama",
            "mi ku",
        ] {
            let prepared = PreparedDocumentAnalysis::prepare_indexed(
                LineIndex::new(Arc::from(text)),
                2,
                &CancellationToken::never(),
            )
            .unwrap();
            let early = prepared.final_morphology_report();
            let snapshot = confirm_uncancelled(prepared);
            assert_eq!(early.is_some(), !snapshot.words.errors.is_empty());
            if let Some(report) = early {
                assert_eq!(report.diagnostics, snapshot.diagnostics);
            }
            assert_matches_fresh_open(&snapshot);
        }
    }
}
