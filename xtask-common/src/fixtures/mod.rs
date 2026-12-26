//! Unified TOML fixture loader, selectors, and runner support.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::num::NonZeroU16;
use std::path::{Component, Path, PathBuf};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, requires};
use jbotci_diagnostics::{Diagnostic, DiagnosticSeverity, source_text_for_span};
use jbotci_dialect::{DialectDefinition, parse_dialect_definition};
use jbotci_orthography::LojbanOrthography;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use walkdir::WalkDir;

mod format;
mod runner;

use format::format_test_case_toml;
#[allow(unused_imports)]
pub use runner::{
    FacetResult, FacetStatus, FixtureBackend, RunSummary, run_fixture_facets,
    run_fixture_facets_parallel,
};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct TestCase {
    pub id: String,
    pub lojban: String,
    #[serde(
        default,
        rename = "lojban-filename",
        alias = "lojban_filename",
        skip_serializing_if = "Option::is_none"
    )]
    pub lojban_filename: Option<PathBuf>,
    #[serde(default)]
    pub dialect: Option<String>,
    #[serde(default, rename = "translation-en")]
    pub translation_en: Option<String>,
    #[serde(default, rename = "gloss-en")]
    pub gloss_en: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub provenance: Vec<Provenance>,
    #[serde(default)]
    pub expectations: Expectations,
}

impl<'de> Deserialize<'de> for TestCase {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        #[invariant(true)]
        struct TestCaseWire {
            id: String,
            #[serde(default)]
            lojban: Option<String>,
            #[serde(default, rename = "lojban-filename", alias = "lojban_filename")]
            lojban_filename: Option<PathBuf>,
            #[serde(default)]
            dialect: Option<String>,
            #[serde(default, rename = "translation-en")]
            translation_en: Option<String>,
            #[serde(default, rename = "gloss-en")]
            gloss_en: Option<String>,
            #[serde(default)]
            tags: Vec<String>,
            #[serde(default)]
            provenance: Vec<Provenance>,
            #[serde(default)]
            expectations: Expectations,
        }

        let wire = TestCaseWire::deserialize(deserializer)?;
        Ok(Self {
            id: wire.id,
            lojban: wire.lojban.unwrap_or_default(),
            lojban_filename: wire.lojban_filename,
            dialect: wire.dialect,
            translation_en: wire.translation_en,
            gloss_en: wire.gloss_en,
            tags: wire.tags,
            provenance: wire.provenance,
            expectations: wire.expectations,
        })
    }
}

/// Compile a fixture dialect and keep its identity in compilation errors.
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| matches!(error, FixtureError::InvalidDialect { .. })))]
pub fn fixture_morphology_options(
    id: &str,
    dialect: &DialectDefinition,
) -> Result<jbotci_morphology::MorphologyOptions, FixtureError> {
    jbotci_morphology::MorphologyOptions::default()
        .try_with_dialect_definition(dialect)
        .map_err(|error| FixtureError::InvalidDialect {
            id: id.to_owned(),
            formula: jbotci_dialect::dialect_definition_to_text(dialect),
            message: error.to_string(),
        })
}

impl TestCase {
    #[requires(true)]
    #[ensures(ret -> !self.id.is_empty())]
    // The checks below repeat the validation that the body runs, including
    // morphology parses, so they run only with the expensive contracts.
    #[expensive_ensures(ret -> self.validate_xfail_metadata().is_ok())]
    #[expensive_ensures(ret -> self.validate_cll_lojban_divergence().is_ok())]
    #[expensive_ensures(ret -> self.dialect_definition().is_ok())]
    // Provenance validity is not checked here: `Provenance` is an
    // invariant-bearing type, so a `TestCase` cannot hold a malformed one -
    // deserialization rejects it before a `TestCase` exists at all.
    pub fn is_valid_fixture_metadata(&self) -> bool {
        !self.id.is_empty()
            && self
                .dialect
                .as_deref()
                .is_none_or(|formula| parse_dialect_definition(formula).is_ok())
            && self.validate_xfail_metadata().is_ok()
            && self.validate_cll_lojban_divergence().is_ok()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn dialect_definition(&self) -> Result<DialectDefinition, FixtureError> {
        match &self.dialect {
            Some(formula) => {
                parse_dialect_definition(formula).map_err(|source| FixtureError::InvalidDialect {
                    id: self.id.clone(),
                    formula: formula.clone(),
                    message: source.message().to_owned(),
                })
            }
            None => Ok(DialectDefinition::baseline()),
        }
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|facet| self.expectation_status(*facet).is_some()))]
    pub fn available_facets(&self) -> BTreeSet<Facet> {
        let mut facets = BTreeSet::new();
        if self.expectations.morphology.is_some() {
            facets.insert(Facet::Morphology);
        }
        if self.expectations.jvozba.is_some() {
            facets.insert(Facet::Jvozba);
        }
        if self.expectations.syntax.is_some() {
            facets.insert(Facet::Syntax);
        }
        if self
            .expectations
            .semantics
            .as_ref()
            .is_some_and(|semantics| semantics.refs.is_some())
        {
            facets.insert(Facet::SemanticsRefs);
        }
        if let Some(output) = &self.expectations.output {
            if output
                .vlasei
                .as_ref()
                .and_then(|vlasei| vlasei.brackets.as_ref())
                .is_some_and(|brackets| brackets.has_orthography(LojbanOrthography::Latin))
            {
                facets.insert(Facet::VlaseiBrackets);
            }
            if output
                .vlasei
                .as_ref()
                .and_then(|vlasei| vlasei.brackets.as_ref())
                .is_some_and(|brackets| brackets.has_orthography(LojbanOrthography::Cyrillic))
            {
                facets.insert(Facet::VlaseiBracketsCyrillic);
            }
            if output
                .vlasei
                .as_ref()
                .and_then(|vlasei| vlasei.brackets.as_ref())
                .is_some_and(|brackets| brackets.has_orthography(LojbanOrthography::Zbalermorna))
            {
                facets.insert(Facet::VlaseiBracketsZbalermorna);
            }
            if output
                .vlasei
                .as_ref()
                .is_some_and(|vlasei| vlasei.tree.is_some())
            {
                facets.insert(Facet::VlaseiTree);
            }
            if output
                .vlasei
                .as_ref()
                .is_some_and(|vlasei| vlasei.json.is_some())
            {
                facets.insert(Facet::VlaseiJson);
            }
            if output
                .gentufa
                .as_ref()
                .is_some_and(|gentufa| gentufa.brackets.is_some())
            {
                facets.insert(Facet::GentufaBrackets);
            }
            if output
                .gentufa
                .as_ref()
                .is_some_and(|gentufa| gentufa.tree.is_some())
            {
                facets.insert(Facet::GentufaTree);
            }
            if output
                .gentufa
                .as_ref()
                .is_some_and(|gentufa| gentufa.json.is_some())
            {
                facets.insert(Facet::GentufaJson);
            }
            if output
                .gentufa
                .as_ref()
                .and_then(|gentufa| gentufa.show_elided.as_ref())
                .is_some_and(|show_elided| show_elided.brackets.is_some())
            {
                facets.insert(Facet::GentufaBracketsShowElided);
            }
            if output
                .gentufa
                .as_ref()
                .and_then(|gentufa| gentufa.show_elided.as_ref())
                .is_some_and(|show_elided| show_elided.tree.is_some())
            {
                facets.insert(Facet::GentufaTreeShowElided);
            }
            if output
                .gentufa
                .as_ref()
                .and_then(|gentufa| gentufa.show_elided.as_ref())
                .is_some_and(|show_elided| show_elided.json.is_some())
            {
                facets.insert(Facet::GentufaJsonShowElided);
            }
        }
        facets
    }

    #[requires(true)]
    #[ensures(ret.is_ok() || self.expectations.syntax.as_ref().and_then(|syntax| syntax.xfail.as_ref()).is_some())]
    pub fn validate_xfail_metadata(&self) -> Result<(), FixtureError> {
        let Some(syntax) = &self.expectations.syntax else {
            return Ok(());
        };
        let Some(xfail) = &syntax.xfail else {
            return Ok(());
        };
        if !xfail.is_valid_for_status(syntax.status) {
            return Err(FixtureError::InvalidXfail {
                id: self.id.clone(),
                message: xfail.invalid_reason_for_status(syntax.status),
            });
        }
        Ok(())
    }

    /// Checks that each CLL divergence that the fixture records holds for
    /// its `lojban` text.
    #[requires(true)]
    #[ensures(true)]
    pub fn validate_cll_lojban_divergence(&self) -> Result<(), FixtureError> {
        for provenance in &self.provenance {
            if let data!(Provenance::Cll {
                lojban_divergence: Some(divergence),
                ..
            }) = provenance.as_data()
                && !divergence.reason.holds(
                    &self.lojban,
                    &divergence.book_text,
                    &fixture_morphology_options(&self.id, &self.dialect_definition()?)?,
                )
            {
                return Err(FixtureError::InvalidCllDivergence {
                    id: self.id.clone(),
                    message: format!(
                        "`{}` and the book's `{}` do not differ by {}",
                        self.lojban,
                        divergence.book_text,
                        divergence.reason.as_str()
                    ),
                });
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn expectation_status(&self, facet: Facet) -> Option<ExpectationStatus> {
        match facet {
            Facet::Morphology => self
                .expectations
                .morphology
                .as_ref()
                .map(|value| value.status),
            Facet::Jvozba => self.expectations.jvozba.as_ref().map(|value| value.status),
            Facet::Syntax => self.expectations.syntax.as_ref().map(|value| value.status),
            Facet::SemanticsRefs => self
                .expectations
                .semantics
                .as_ref()
                .and_then(|semantics| semantics.refs.as_ref())
                .map(|value| value.status),
            Facet::VlaseiBrackets => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.vlasei.as_ref())
                .and_then(|output| output.brackets.as_ref())
                .and_then(|brackets| brackets.expectation_for_orthography(LojbanOrthography::Latin))
                .map(|_| ExpectationStatus::Success),
            Facet::VlaseiBracketsCyrillic => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.vlasei.as_ref())
                .and_then(|output| output.brackets.as_ref())
                .and_then(|brackets| {
                    brackets.expectation_for_orthography(LojbanOrthography::Cyrillic)
                })
                .map(|_| ExpectationStatus::Success),
            Facet::VlaseiBracketsZbalermorna => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.vlasei.as_ref())
                .and_then(|output| output.brackets.as_ref())
                .and_then(|brackets| {
                    brackets.expectation_for_orthography(LojbanOrthography::Zbalermorna)
                })
                .map(|_| ExpectationStatus::Success),
            Facet::VlaseiTree => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.vlasei.as_ref())
                .and_then(|output| output.tree.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::VlaseiJson => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.vlasei.as_ref())
                .and_then(|output| output.json.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::GentufaBrackets => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.gentufa.as_ref())
                .and_then(|output| output.brackets.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::GentufaTree => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.gentufa.as_ref())
                .and_then(|output| output.tree.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::GentufaJson => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.gentufa.as_ref())
                .and_then(|output| output.json.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::GentufaBracketsShowElided => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.gentufa.as_ref())
                .and_then(|output| output.show_elided.as_ref())
                .and_then(|output| output.brackets.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::GentufaTreeShowElided => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.gentufa.as_ref())
                .and_then(|output| output.show_elided.as_ref())
                .and_then(|output| output.tree.as_ref())
                .map(|_| ExpectationStatus::Success),
            Facet::GentufaJsonShowElided => self
                .expectations
                .output
                .as_ref()
                .and_then(|output| output.gentufa.as_ref())
                .and_then(|output| output.show_elided.as_ref())
                .and_then(|output| output.json.as_ref())
                .map(|_| ExpectationStatus::Success),
        }
    }
}

/// Where a fixture's source text came from.
///
/// Every variant is validated on construction and on deserialization, so a
/// fixture file with a malformed provenance block is rejected by the loader
/// itself rather than by a downstream precondition.
#[invariant(
    ::Cll => chapter.is_some() != appendix.is_some()
        && chapter.is_some() == section_number.is_some()
        && appendix.as_ref().is_none_or(|appendix| !appendix.is_empty())
        && section_number.as_ref().is_none_or(|number| !number.is_empty())
        && !section_id.is_empty()
        && example_number.as_ref().is_none_or(|number| !number.is_empty())
        && example_id.as_ref().is_none_or(|id| !id.is_empty())
        && source_path.as_ref().is_none_or(|path| !path.is_empty())
        && (former_cll_example.is_none()
            || (example_number.is_none() && example_id.is_none() && lojban_divergence.is_none())),
    "CLL provenance names exactly one division - a numbered chapter with the section number the book prints, or an appendix by its stable id - every recorded identifier is non-empty, and a fixture whose example left the book claims no current example and no divergence from one"
)]
#[invariant(
    ::Muplis => !collection_id.is_empty()
        && item_id.as_ref().is_none_or(|id| !id.is_empty())
        && url.as_ref().is_none_or(|url| !url.is_empty())
)]
#[invariant(
    ::Corpus => !corpus.is_empty()
        && entry_id.as_ref().is_none_or(|id| !id.is_empty())
        && md5.as_ref().is_none_or(|md5| {
            jbotci_hex::decode_hex_array::<16>(md5.as_bytes(), jbotci_hex::HexAlphabet::Lower)
                .is_ok()
        })
)]
#[invariant(::Adhoc => description.as_ref().is_none_or(|description| !description.is_empty()))]
#[invariant(
    ::Other => !name.is_empty()
        && url.as_ref().is_none_or(|url| !url.is_empty())
        && description.as_ref().is_none_or(|description| !description.is_empty())
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Provenance {
    Cll {
        /// The numbered chapter the source section belongs to. Absent exactly
        /// when the source is an appendix, which the book designates by title
        /// rather than by a chapter number. `NonZeroU16` mirrors the core
        /// `CllDivision::Chapter` so chapter 0 is unrepresentable here too.
        #[serde(default)]
        chapter: Option<NonZeroU16>,
        /// The stable division id of the appendix the source section belongs to
        /// (for example `volume-chrestomathy`). Present exactly when `chapter`
        /// is absent. The book gives appendices no number and no letter, so
        /// their addressable designation is this id, not an invented label.
        #[serde(default)]
        appendix: Option<String>,
        /// The section number the book prints (`"6.3"`). Present exactly when
        /// `chapter` is present; appendix sections are cited by `section-id`
        /// and title alone.
        #[serde(default, rename = "section-number")]
        section_number: Option<String>,
        #[serde(rename = "section-id")]
        section_id: String,
        #[serde(default, rename = "example-number")]
        example_number: Option<String>,
        #[serde(default, rename = "example-id")]
        example_id: Option<String>,
        #[serde(default, rename = "source-path")]
        source_path: Option<String>,
        /// Set when the fixture keeps its `lojban` text on purpose although
        /// the book now prints the example in another form. The CLL
        /// metadata audit reports such a fixture as a known divergence, not
        /// as a mismatch, once it finds `book-text` in the book.
        #[serde(default, rename = "lojban-divergence")]
        lojban_divergence: Option<CllLojbanDivergence>,
        /// Set when the fixture comes from an example that an earlier
        /// edition of the book had and the current edition removed or
        /// rewrote. Such a fixture claims no current example. The CLL
        /// metadata audit reports the record, and reports an error when the
        /// former id or the fixture's text is in the book again, because the
        /// fixture must then point at that example.
        #[serde(default, rename = "former-cll-example")]
        former_cll_example: Option<CllFormerExample>,
    },
    Muplis {
        #[serde(rename = "collection-id")]
        collection_id: String,
        #[serde(default, rename = "item-id")]
        item_id: Option<String>,
        #[serde(default)]
        form: Option<MuplisForm>,
        #[serde(default)]
        url: Option<String>,
    },
    Corpus {
        corpus: String,
        #[serde(default, rename = "entry-id")]
        entry_id: Option<String>,
        #[serde(default)]
        md5: Option<String>,
    },
    Adhoc {
        #[serde(default)]
        description: Option<String>,
    },
    Other {
        name: String,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        description: Option<String>,
    },
}

impl Provenance {
    #[requires(true)]
    #[ensures(true)]
    pub fn kind_name(&self) -> &'static str {
        match self.as_data() {
            data!(Provenance::Cll { .. }) => "cll",
            data!(Provenance::Muplis { .. }) => "muplis",
            data!(Provenance::Corpus { .. }) => "corpus",
            data!(Provenance::Adhoc { .. }) => "adhoc",
            data!(Provenance::Other { .. }) => "other",
        }
    }

    /// Whether this provenance points into the CLL.
    #[requires(true)]
    #[ensures(ret == (self.kind_name() == "cll"))]
    pub fn is_cll(&self) -> bool {
        matches!(self.as_data(), data!(Provenance::Cll { .. }))
    }
}

/// The example of an earlier CLL edition that a fixture comes from.
#[invariant(
    id.strip_prefix('c')
        .and_then(|rest| rest.split_once('e'))
        .and_then(|(chapter, rest)| rest.split_once('d').map(|(section, example)| [chapter, section, example]))
        .is_some_and(|parts| parts.iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))),
    "a former example id has the book's c<chapter>e<section>d<example> form"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct CllFormerExample {
    /// The example's anchor id in `edition`, for example `c6e2d2`.
    pub id: String,
    /// The edition whose example the fixture text matches.
    pub edition: CllEdition,
}

/// An earlier edition of the CLL that fixture provenance can name.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CllEdition {
    /// The 1.1 edition. Its example ids stayed in the 1.2 releases, and the
    /// 1.3 releases removed or rewrote some of these examples.
    #[serde(rename = "1.1")]
    V1_1,
}

/// A CLL fixture's `lojban` text that the book now prints in another form.
/// The fixture stays a test of its own form, and the divergence records how
/// the book differs, so that the CLL metadata audit can report it.
#[invariant(!book_text.trim().is_empty(), "the book's form is a text")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct CllLojbanDivergence {
    /// The text that the book prints in place of the fixture's `lojban`.
    pub book_text: String,
    /// How the fixture's text differs from `book_text`.
    pub reason: CllLojbanDivergenceReason,
}

/// How a CLL fixture's `lojban` text differs from the book's text.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CllLojbanDivergenceReason {
    /// The two texts place their commas differently. A comma only marks a
    /// syllable break, so both texts are the same words with the same
    /// stress, and the fixture keeps its comma places as a morphology test.
    /// A capital letter marks a stressed syllable, so a letter that a comma
    /// moves into or out of that syllable can change its case.
    CommaPlacement,
}

impl CllLojbanDivergenceReason {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CommaPlacement => "comma-placement",
        }
    }

    /// Whether `fixture_text` and `book_text` differ in the way that this
    /// reason says. For [`Self::CommaPlacement`], the texts must differ,
    /// hold the same letters in the same order once the commas are removed
    /// and case is ignored, and give the same words to the morphology
    /// parser, with the same phonemes and stress.
    #[requires(true)]
    #[ensures(ret -> fixture_text != book_text)]
    pub fn holds(
        self,
        fixture_text: &str,
        book_text: &str,
        options: &jbotci_morphology::MorphologyOptions,
    ) -> bool {
        match self {
            Self::CommaPlacement => {
                let letters = |text: &str| {
                    text.chars()
                        .filter(|character| *character != ',')
                        .map(|character| character.to_ascii_lowercase())
                        .collect::<String>()
                };
                let words = |text: &str| {
                    jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id(
                        text, options, None,
                    )
                    .ok()
                    .and_then(|words| serde_json::to_value(words).ok())
                    .map(|mut words| {
                        crate::tree_comparison::remove_source_span_fields(&mut words);
                        words
                    })
                };
                fixture_text != book_text
                    && letters(fixture_text) == letters(book_text)
                    && words(fixture_text)
                        .is_some_and(|words_of_fixture| words(book_text) == Some(words_of_fixture))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MuplisForm {
    Front,
    Canonical,
}

impl fmt::Display for MuplisForm {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Front => f.write_str("front"),
            Self::Canonical => f.write_str("canonical"),
        }
    }
}

impl std::str::FromStr for MuplisForm {
    type Err = String;

    #[requires(true)]
    #[ensures(true)]
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "front" => Ok(Self::Front),
            "canonical" => Ok(Self::Canonical),
            other => Err(format!("unknown Muplis form `{other}`")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct Expectations {
    #[serde(default)]
    pub output: Option<OutputExpectations>,
    #[serde(default)]
    pub morphology: Option<MorphologyExpectation>,
    #[serde(default)]
    pub jvozba: Option<JvozbaExpectation>,
    #[serde(default)]
    pub syntax: Option<SyntaxExpectation>,
    #[serde(default)]
    pub semantics: Option<SemanticsExpectations>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct OutputExpectations {
    #[serde(default)]
    pub vlasei: Option<VlaseiOutputExpectation>,
    #[serde(default)]
    pub gentufa: Option<GentufaOutputExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct VlaseiOutputExpectation {
    #[serde(default)]
    pub brackets: Option<BracketExpectations>,
    #[serde(default)]
    pub tree: Option<TextExpectation>,
    #[serde(default)]
    pub json: Option<TextExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct GentufaOutputExpectation {
    #[serde(default)]
    pub brackets: Option<TextExpectation>,
    #[serde(default)]
    pub tree: Option<TextExpectation>,
    #[serde(default)]
    pub json: Option<TextExpectation>,
    #[serde(default, rename = "show-elided")]
    pub show_elided: Option<CommandOutputExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct CommandOutputExpectation {
    #[serde(default)]
    pub brackets: Option<TextExpectation>,
    #[serde(default)]
    pub tree: Option<TextExpectation>,
    #[serde(default)]
    pub json: Option<TextExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[invariant(::Legacy(_) => true)]
#[invariant(::Orthographies(_) => true)]
pub enum BracketExpectations {
    Legacy(TextExpectation),
    Orthographies(OrthographyBracketExpectations),
}

impl BracketExpectations {
    #[requires(true)]
    #[ensures(ret == self.expectation_for_orthography(orthography).is_some())]
    pub fn has_orthography(&self, orthography: LojbanOrthography) -> bool {
        self.expectation_for_orthography(orthography).is_some()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn expectation_for_orthography(
        &self,
        orthography: LojbanOrthography,
    ) -> Option<&TextExpectation> {
        match self {
            Self::Legacy(expectation) if orthography == LojbanOrthography::Latin => {
                Some(expectation)
            }
            Self::Legacy(_) => None,
            Self::Orthographies(expectations) => {
                expectations.expectation_for_orthography(orthography)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn expectation_for_orthography_mut(
        &mut self,
        orthography: LojbanOrthography,
    ) -> Option<&mut TextExpectation> {
        match self {
            Self::Legacy(expectation) if orthography == LojbanOrthography::Latin => {
                Some(expectation)
            }
            Self::Legacy(_) => None,
            Self::Orthographies(expectations) => {
                expectations.expectation_for_orthography_mut(orthography)
            }
        }
    }

    #[requires(true)]
    #[ensures(matches!(ret, Self::Legacy(_)))]
    pub fn latin(expectation: TextExpectation) -> Self {
        Self::Legacy(expectation)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct OrthographyBracketExpectations {
    #[serde(default)]
    pub latin: Option<TextExpectation>,
    #[serde(default)]
    pub cyrillic: Option<TextExpectation>,
    #[serde(default)]
    pub zbalermorna: Option<TextExpectation>,
}

impl OrthographyBracketExpectations {
    #[requires(true)]
    #[ensures(true)]
    pub fn expectation_for_orthography(
        &self,
        orthography: LojbanOrthography,
    ) -> Option<&TextExpectation> {
        match orthography {
            LojbanOrthography::Latin => self.latin.as_ref(),
            LojbanOrthography::Cyrillic => self.cyrillic.as_ref(),
            LojbanOrthography::Zbalermorna => self.zbalermorna.as_ref(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn expectation_for_orthography_mut(
        &mut self,
        orthography: LojbanOrthography,
    ) -> Option<&mut TextExpectation> {
        match orthography {
            LojbanOrthography::Latin => self.latin.as_mut(),
            LojbanOrthography::Cyrillic => self.cyrillic.as_mut(),
            LojbanOrthography::Zbalermorna => self.zbalermorna.as_mut(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct SemanticsExpectations {
    #[serde(default)]
    pub refs: Option<ReferenceExpectation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct MorphologyExpectation {
    pub status: ExpectationStatus,
    #[serde(default)]
    pub raw: Option<TextExpectation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<DiagnosticExpectation>>,
    #[serde(default)]
    pub recovered: Option<RecoveredExpectation>,
}

#[invariant(matches!(*status, ExpectationStatus::Success | ExpectationStatus::Failure))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveredExpectation {
    pub status: ExpectationStatus,
    #[serde(
        default,
        rename = "max-errors",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_errors: Option<usize>,
    /// The debug rendering of the RECOVERED parse product, in the same form the strict
    /// facets spell as `raw`.
    ///
    /// `tree` below is a projection -- the parsed tokens and the recovery items -- and two
    /// different winning rules can share it. A recovered witness that has to pin WHICH rule
    /// owns an extent needs the node spine itself, which is what this carries. It is opt-in:
    /// a fixture that does not spell it is not given one, exactly as `tree` behaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<TextExpectation>,
    #[serde(default)]
    pub diagnostics: Vec<DiagnosticExpectation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<RecoveredTreeExpectation>,
}

#[invariant(valid_tokens.iter().all(|token| !token.is_empty()))]
#[invariant(recovery_items.iter().all(|item| item.byte_spans.iter().all(|span| span[0] <= span[1])))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveredTreeExpectation {
    #[serde(default, rename = "valid-tokens")]
    pub valid_tokens: Vec<String>,
    #[serde(default, rename = "recovery-items")]
    pub recovery_items: Vec<RecoveredTreeRecoveryItemExpectation>,
}

#[invariant(byte_spans.iter().all(|span| span[0] <= span[1]))]
#[invariant(matches!(*kind, RecoveredTreeRecoveryItemKindExpectation::Missing) -> byte_spans.iter().all(|span| span[0] == span[1]))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveredTreeRecoveryItemExpectation {
    pub kind: RecoveredTreeRecoveryItemKindExpectation,
    #[serde(
        default,
        rename = "error-index",
        skip_serializing_if = "Option::is_none"
    )]
    pub error_index: Option<usize>,
    #[serde(default, rename = "byte-spans")]
    pub byte_spans: Vec<[usize; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum RecoveredTreeRecoveryItemKindExpectation {
    Invalid,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct JvozbaExpectation {
    pub status: ExpectationStatus,
    pub mode: JvozbaFixtureMode,
    pub inputs: Vec<JvozbaFixtureInput>,
    #[serde(default)]
    pub output: Option<JvozbaOutputExpectation>,
    #[serde(default)]
    pub error: Option<TextExpectation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(::Lujvo => true)]
#[invariant(::Cmevla => true)]
pub enum JvozbaFixtureMode {
    Lujvo,
    Cmevla,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
#[invariant(::Word { .. } => true)]
#[invariant(::FixedRafsi { .. } => true)]
pub enum JvozbaFixtureInput {
    Word { text: String },
    FixedRafsi { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct JvozbaOutputExpectation {
    pub word: String,
    pub segments: Vec<JvozbaSegmentExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct JvozbaSegmentExpectation {
    pub kind: JvozbaSegmentKindExpectation,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(::Rafsi => true)]
#[invariant(::Hyphen => true)]
pub enum JvozbaSegmentKindExpectation {
    Rafsi,
    Hyphen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct SyntaxExpectation {
    pub status: ExpectationStatus,
    #[serde(default)]
    pub raw: Option<TextExpectation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<DiagnosticExpectation>>,
    #[serde(default)]
    pub recovered: Option<RecoveredExpectation>,
    #[serde(default)]
    pub xfail: Option<XfailExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct ReferenceExpectation {
    pub status: ExpectationStatus,
    #[serde(default)]
    pub raw: Option<TextExpectation>,
    #[serde(default)]
    pub error: Option<TextExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct XfailExpectation {
    pub source: String,
    pub reason: String,
    #[serde(rename = "accepted-status")]
    pub accepted_status: ExpectationStatus,
}

impl XfailExpectation {
    #[requires(true)]
    #[ensures(true)]
    pub fn is_valid_for_status(&self, expected_status: ExpectationStatus) -> bool {
        self.invalid_reason_for_status(expected_status).is_empty()
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_reason_for_status(&self, expected_status: ExpectationStatus) -> String {
        if self.source.is_empty() {
            return "xfail source must not be empty".to_owned();
        }
        if self.reason.is_empty() {
            return "xfail reason must not be empty".to_owned();
        }
        if !matches!(
            expected_status,
            ExpectationStatus::Success | ExpectationStatus::Failure
        ) {
            return format!("xfail cannot be attached to {expected_status:?} expectation");
        }
        if !matches!(
            self.accepted_status,
            ExpectationStatus::Success | ExpectationStatus::Failure
        ) {
            return format!(
                "xfail accepted-status must be success or failure, got {:?}",
                self.accepted_status
            );
        }
        if self.accepted_status == expected_status {
            return "xfail accepted-status must differ from the normative status".to_owned();
        }
        String::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct DiagnosticExpectation {
    pub severity: DiagnosticSeverity,
    pub code: String,
    #[serde(rename = "byte-span")]
    pub byte_span: [usize; 2],
    #[serde(rename = "source-text")]
    pub source_text: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default, rename = "word-index")]
    pub word_index: Option<usize>,
}

impl DiagnosticExpectation {
    #[requires(true)]
    #[ensures(!ret.code.is_empty())]
    pub fn from_diagnostic(source: &str, diagnostic: &Diagnostic) -> Self {
        let label = diagnostic.primary_label();
        let source_text = source_text_for_span(source, &label.span)
            .expect("diagnostic spans are derived from the fixture source text");
        DiagnosticExpectation {
            severity: diagnostic.severity,
            code: diagnostic.code.clone(),
            byte_span: [label.span.byte_start, label.span.byte_end],
            source_text,
            message: Some(diagnostic.message.clone()),
            word_index: diagnostic.word_index,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextExpectation {
    pub text: String,
    pub sha256: Option<String>,
}

impl Serialize for TextExpectation {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::SerializeMap;

        let Some(sha256) = &self.sha256 else {
            return serializer.serialize_str(&self.text);
        };
        let mut map = serializer.serialize_map(Some(if self.text.is_empty() { 1 } else { 2 }))?;
        if !self.text.is_empty() {
            map.serialize_entry("text", &self.text)?;
        }
        map.serialize_entry("sha256", sha256)?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for TextExpectation {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        #[invariant(true)]
        struct TextExpectationTable {
            #[serde(default)]
            text: String,
            #[serde(default)]
            sha256: Option<String>,
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        #[invariant(::Text(_) => true)]
        #[invariant(::Table(_) => true)]
        enum TextExpectationWire {
            Text(String),
            Table(TextExpectationTable),
        }

        let expectation = match TextExpectationWire::deserialize(deserializer)? {
            TextExpectationWire::Text(text) => Self { text, sha256: None },
            TextExpectationWire::Table(table) => Self {
                text: table.text,
                sha256: table.sha256,
            },
        };
        if let Some(sha256) = &expectation.sha256
            && jbotci_hex::decode_hex_array::<32>(sha256.as_bytes(), jbotci_hex::HexAlphabet::Lower)
                .is_err()
        {
            return Err(serde::de::Error::custom(
                "`sha256` text expectations must be 64 lowercase hex digits",
            ));
        }
        Ok(expectation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExpectationStatus {
    Success,
    Failure,
    Pending,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Facet {
    Morphology,
    Jvozba,
    Syntax,
    SemanticsRefs,
    VlaseiBrackets,
    VlaseiBracketsCyrillic,
    VlaseiBracketsZbalermorna,
    VlaseiTree,
    VlaseiJson,
    GentufaBrackets,
    GentufaTree,
    GentufaJson,
    GentufaBracketsShowElided,
    GentufaTreeShowElided,
    GentufaJsonShowElided,
}

impl Facet {
    #[requires(true)]
    #[ensures(true)]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Morphology,
            Self::Jvozba,
            Self::Syntax,
            Self::SemanticsRefs,
            Self::VlaseiBrackets,
            Self::VlaseiBracketsCyrillic,
            Self::VlaseiBracketsZbalermorna,
            Self::VlaseiTree,
            Self::VlaseiJson,
            Self::GentufaBrackets,
            Self::GentufaTree,
            Self::GentufaJson,
            Self::GentufaBracketsShowElided,
            Self::GentufaTreeShowElided,
            Self::GentufaJsonShowElided,
        ]
    }
}

impl fmt::Display for Facet {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Morphology => "morphology",
            Self::Jvozba => "jvozba",
            Self::Syntax => "syntax",
            Self::SemanticsRefs => "semantics-refs",
            Self::VlaseiBrackets => "vlasei-brackets",
            Self::VlaseiBracketsCyrillic => "vlasei-brackets-cyrillic",
            Self::VlaseiBracketsZbalermorna => "vlasei-brackets-zbalermorna",
            Self::VlaseiTree => "vlasei-tree",
            Self::VlaseiJson => "vlasei-json",
            Self::GentufaBrackets => "gentufa-brackets",
            Self::GentufaTree => "gentufa-tree",
            Self::GentufaJson => "gentufa-json",
            Self::GentufaBracketsShowElided => "gentufa-brackets-show-elided",
            Self::GentufaTreeShowElided => "gentufa-tree-show-elided",
            Self::GentufaJsonShowElided => "gentufa-json-show-elided",
        };
        f.write_str(text)
    }
}

impl std::str::FromStr for Facet {
    type Err = String;

    #[requires(true)]
    #[ensures(true)]
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "morphology" => Ok(Self::Morphology),
            "jvozba" => Ok(Self::Jvozba),
            "syntax" => Ok(Self::Syntax),
            "semantics-refs" => Ok(Self::SemanticsRefs),
            "vlasei-brackets" => Ok(Self::VlaseiBrackets),
            "vlasei-brackets-cyrillic" => Ok(Self::VlaseiBracketsCyrillic),
            "vlasei-brackets-zbalermorna" => Ok(Self::VlaseiBracketsZbalermorna),
            "vlasei-tree" => Ok(Self::VlaseiTree),
            "vlasei-json" => Ok(Self::VlaseiJson),
            "gentufa-brackets" => Ok(Self::GentufaBrackets),
            "gentufa-tree" => Ok(Self::GentufaTree),
            "gentufa-json" => Ok(Self::GentufaJson),
            "gentufa-brackets-show-elided" => Ok(Self::GentufaBracketsShowElided),
            "gentufa-tree-show-elided" => Ok(Self::GentufaTreeShowElided),
            "gentufa-json-show-elided" => Ok(Self::GentufaJsonShowElided),
            other => Err(format!("unknown fixture facet `{other}`")),
        }
    }
}

#[invariant(selector.provenance.iter().all(|value| !value.is_empty()))]
#[invariant(selector.tags.iter().all(|value| !value.is_empty()))]
#[invariant(selector.ids.iter().all(|value| !value.is_empty()))]
#[invariant(selector.path_prefixes.iter().all(|value| !value.is_empty()))]
#[invariant(selector.paths.iter().all(|value| !value.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureProfile {
    #[serde(default)]
    pub facets: Vec<Facet>,
    #[serde(default)]
    pub selector: FixtureSelector,
}

#[invariant(provenance.iter().all(|value| !value.is_empty()))]
#[invariant(tags.iter().all(|value| !value.is_empty()))]
#[invariant(ids.iter().all(|value| !value.is_empty()))]
#[invariant(path_prefixes.iter().all(|value| !value.is_empty()))]
#[invariant(paths.iter().all(|value| !value.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureSelector {
    #[serde(default)]
    pub provenance: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default, rename = "path-prefixes")]
    pub path_prefixes: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub cll: Option<CllSelector>,
    #[serde(default)]
    pub muplis: Option<MuplisSelector>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct CllSelector {
    #[serde(default)]
    pub chapter: Option<NonZeroU16>,
    #[serde(default)]
    pub appendix: Option<String>,
    #[serde(default, rename = "section-number")]
    pub section_number: Option<String>,
    #[serde(default, rename = "section-id")]
    pub section_id: Option<String>,
    #[serde(default, rename = "example-number")]
    pub example_number: Option<String>,
    #[serde(default, rename = "example-id")]
    pub example_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct MuplisSelector {
    #[serde(default, rename = "collection-id")]
    pub collection_id: Option<String>,
    #[serde(default, rename = "item-id")]
    pub item_id: Option<String>,
    #[serde(default)]
    pub form: Option<MuplisForm>,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub struct LoadedTestCase {
    pub path: PathBuf,
    pub test_case: TestCase,
}

#[derive(Debug, Error)]
#[invariant(::Read => true)]
#[invariant(::Write => true)]
#[invariant(::ParseToml => true)]
#[invariant(::EncodeToml => true)]
#[invariant(::ParseJson => true)]
#[invariant(::Walk => true)]
#[invariant(::DuplicateId => true)]
#[invariant(::UnknownFacet => true)]
#[invariant(::InvalidDialect => true)]
#[invariant(::InvalidXfail => true)]
#[invariant(::InvalidCllDivergence => true)]
#[invariant(::InvalidLojbanSource => true)]
#[invariant(::LegacyExpectationFormat => true)]
pub enum FixtureError {
    #[error("failed to read `{path}`: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to write `{path}`: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse TOML `{path}`: {source}")]
    ParseToml {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("failed to encode TOML `{path}`: {source}")]
    EncodeToml {
        path: PathBuf,
        source: toml::ser::Error,
    },
    #[error("failed to parse JSON `{path}`: {source}")]
    ParseJson {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("failed to walk fixture tree `{path}`: {source}")]
    Walk {
        path: PathBuf,
        source: walkdir::Error,
    },
    #[error("duplicate fixture id `{id}` in `{first}` and `{second}`")]
    DuplicateId {
        id: String,
        first: PathBuf,
        second: PathBuf,
    },
    #[error("profile `{profile}` references unknown facet `{facet}`")]
    UnknownFacet { profile: PathBuf, facet: String },
    #[error("fixture `{id}` has invalid dialect formula `{formula}`: {message}")]
    InvalidDialect {
        id: String,
        formula: String,
        message: String,
    },
    #[error("fixture `{id}` has invalid syntax xfail metadata: {message}")]
    InvalidXfail { id: String, message: String },
    #[error("fixture `{id}` has an invalid CLL Lojban divergence: {message}")]
    InvalidCllDivergence { id: String, message: String },
    #[error("fixture `{path}` has invalid Lojban source declaration: {message}")]
    InvalidLojbanSource { path: PathBuf, message: String },
    #[error("fixture `{path}` uses legacy expectation format: {message}")]
    LegacyExpectationFormat { path: PathBuf, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[invariant(true)]
pub struct FixtureExport {
    #[serde(default = "default_schema_version", rename = "schema-version")]
    pub schema_version: u16,
    pub cases: Vec<TestCase>,
}

#[requires(true)]
#[ensures(true)]
fn default_schema_version() -> u16 {
    1
}

#[requires(true)]
#[ensures(true)]
pub fn load_fixture_file(path: impl AsRef<Path>) -> Result<TestCase, FixtureError> {
    let path = path.as_ref();
    let text = read_text(path)?;
    reject_legacy_expectation_format(path, &text)?;
    let mut test_case: TestCase =
        toml::from_str(&text).map_err(|source| FixtureError::ParseToml {
            path: path.to_path_buf(),
            source,
        })?;
    resolve_fixture_lojban_source(path, &text, &mut test_case)?;
    Ok(test_case)
}

#[requires(true)]
#[ensures(ret.is_ok() -> !test_case.lojban.is_empty() || test_case.lojban_filename.is_none())]
fn resolve_fixture_lojban_source(
    fixture_path: &Path,
    fixture_text: &str,
    test_case: &mut TestCase,
) -> Result<(), FixtureError> {
    let shape = fixture_lojban_source_shape(fixture_path, fixture_text)?;
    match (shape.inline, shape.filename) {
        (true, false) => {
            test_case.lojban_filename = None;
            Ok(())
        }
        (false, true) => {
            let Some(relative) = test_case.lojban_filename.as_ref() else {
                return Err(FixtureError::InvalidLojbanSource {
                    path: fixture_path.to_path_buf(),
                    message: "`lojban-filename` must be a string path".to_owned(),
                });
            };
            if !is_safe_fixture_source_path(relative) {
                return Err(FixtureError::InvalidLojbanSource {
                    path: fixture_path.to_path_buf(),
                    message: format!(
                        "`lojban-filename` must be a relative child path, got `{}`",
                        relative.display()
                    ),
                });
            }
            let parent = fixture_path.parent().unwrap_or_else(|| Path::new("."));
            test_case.lojban = read_text(&parent.join(relative))?;
            Ok(())
        }
        (true, true) => Err(FixtureError::InvalidLojbanSource {
            path: fixture_path.to_path_buf(),
            message: "`lojban` and `lojban-filename` are mutually exclusive".to_owned(),
        }),
        (false, false) => Err(FixtureError::InvalidLojbanSource {
            path: fixture_path.to_path_buf(),
            message: "fixture must declare either `lojban` or `lojban-filename`".to_owned(),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct FixtureLojbanSourceShape {
    inline: bool,
    filename: bool,
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn fixture_lojban_source_shape(
    fixture_path: &Path,
    fixture_text: &str,
) -> Result<FixtureLojbanSourceShape, FixtureError> {
    let value =
        toml::from_str::<toml::Value>(fixture_text).map_err(|source| FixtureError::ParseToml {
            path: fixture_path.to_path_buf(),
            source,
        })?;
    let Some(table) = value.as_table() else {
        return Ok(FixtureLojbanSourceShape {
            inline: false,
            filename: false,
        });
    };
    Ok(FixtureLojbanSourceShape {
        inline: table.contains_key("lojban"),
        filename: table.contains_key("lojban-filename") || table.contains_key("lojban_filename"),
    })
}

#[requires(true)]
#[ensures(ret -> !path.is_absolute())]
fn is_safe_fixture_source_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn reject_legacy_expectation_format(path: &Path, text: &str) -> Result<(), FixtureError> {
    let Ok(value) = toml::from_str::<toml::Value>(text) else {
        return Ok(());
    };
    if let Some(message) = legacy_expectation_marker(&value) {
        return Err(FixtureError::LegacyExpectationFormat {
            path: path.to_path_buf(),
            message,
        });
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn legacy_expectation_marker(value: &toml::Value) -> Option<String> {
    legacy_expectation_marker_in_value(value)
}

#[requires(true)]
#[ensures(true)]
fn legacy_expectation_marker_in_value(value: &toml::Value) -> Option<String> {
    let toml::Value::Table(table) = value else {
        if let toml::Value::Array(items) = value {
            for item in items {
                if let Some(message) = legacy_expectation_marker_in_value(item) {
                    return Some(message);
                }
            }
        }
        return None;
    };

    for (key, item) in table {
        if key == "parse-tree" {
            return Some("found legacy `parse-tree` key".to_owned());
        }
        if matches!(
            key.as_str(),
            "BaseWord" | "StandaloneIndicator" | "NotEof" | "LojbanText" | "constructor" | "words"
        ) {
            return Some(format!("found legacy `{key}` key"));
        }
        if key == "kind" && item.as_str().is_some_and(is_legacy_expectation_kind_value) {
            return Some(format!(
                "found legacy `kind = \"{}\"` value",
                item.as_str().unwrap_or_default()
            ));
        }
        if let Some(message) = legacy_expectation_marker_in_value(item) {
            return Some(message);
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn is_legacy_expectation_kind_value(value: &str) -> bool {
    matches!(
        value,
        "node"
            | "base-word"
            | "standalone-indicator"
            | "emphasized"
            | "with-indicator"
            | "not-eof"
            | "bare"
            | "zo-quote"
            | "zoi-quote"
            | "lohu-quote"
            | "single-word-quote"
            | "letter"
            | "zei-lujvo"
    )
}

#[requires(test_case.is_valid_fixture_metadata())]
#[ensures(true)]
pub fn write_fixture_file(
    path: impl AsRef<Path>,
    test_case: &TestCase,
) -> Result<(), FixtureError> {
    let path = path.as_ref();
    let mut text = format_test_case_toml(test_case).map_err(|source| FixtureError::EncodeToml {
        path: path.to_path_buf(),
        source,
    })?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| FixtureError::Write {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(path, text).map_err(|source| FixtureError::Write {
        path: path.to_path_buf(),
        source,
    })
}

#[requires(true)]
#[ensures(true)]
pub fn load_fixture_tree(root: impl AsRef<Path>) -> Result<Vec<LoadedTestCase>, FixtureError> {
    let root = root.as_ref();
    let mut loaded = Vec::new();
    for path in fixture_paths(root)? {
        loaded.push(load_fixture_path(path)?);
    }
    Ok(loaded)
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|paths| paths.iter().all(|path| path.extension().is_some_and(|ext| ext == "toml"))))]
pub fn fixture_paths(root: impl AsRef<Path>) -> Result<Vec<PathBuf>, FixtureError> {
    let root = root.as_ref();
    let mut paths = Vec::new();
    for entry in WalkDir::new(root).sort_by_file_name() {
        let entry = entry.map_err(|source| FixtureError::Walk {
            path: root.to_path_buf(),
            source,
        })?;
        if !entry.file_type().is_file()
            || entry.path().extension().is_none_or(|ext| ext != "toml")
            || entry
                .path()
                .components()
                .any(|component| component.as_os_str() == "profiles")
        {
            continue;
        }
        paths.push(entry.path().to_path_buf());
    }
    Ok(paths)
}

#[requires(true)]
#[ensures(true)]
pub fn load_fixture_path(path: impl AsRef<Path>) -> Result<LoadedTestCase, FixtureError> {
    let path = path.as_ref();
    let test_case = load_fixture_file(path)?;
    Ok(LoadedTestCase {
        path: path.to_path_buf(),
        test_case,
    })
}

#[requires(true)]
#[ensures(true)]
pub fn visit_fixture_tree<F>(root: impl AsRef<Path>, mut visitor: F) -> Result<usize, FixtureError>
where
    F: FnMut(LoadedTestCase) -> Result<(), FixtureError>,
{
    let paths = fixture_paths(root)?;
    let count = paths.len();
    for path in paths {
        visitor(load_fixture_path(path)?)?;
    }
    Ok(count)
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|summary| summary.fixture_count > 0))]
pub fn validate_fixture_tree(root: impl AsRef<Path>) -> Result<FixtureSummary, FixtureError> {
    let root = root.as_ref();
    let mut seen = BTreeMap::new();
    let mut fixture_count = 0;
    for path in fixture_paths(root)? {
        let test_case = load_fixture_file(&path)?;
        test_case.dialect_definition()?;
        test_case.validate_xfail_metadata()?;
        test_case.validate_cll_lojban_divergence()?;
        if let Some(first) = seen.insert(test_case.id.clone(), path.clone()) {
            return Err(FixtureError::DuplicateId {
                id: test_case.id,
                first,
                second: path,
            });
        }
        fixture_count += 1;
    }
    let profiles = load_profiles(root.join("profiles"))?;
    Ok(FixtureSummary {
        fixture_count,
        profile_count: profiles.len(),
    })
}

#[requires(true)]
#[ensures(true)]
pub fn load_profiles(
    root: impl AsRef<Path>,
) -> Result<BTreeMap<String, FixtureProfile>, FixtureError> {
    let root = root.as_ref();
    let mut profiles = BTreeMap::new();
    if !root.exists() {
        return Ok(profiles);
    }
    for entry in WalkDir::new(root).max_depth(1).sort_by_file_name() {
        let entry = entry.map_err(|source| FixtureError::Walk {
            path: root.to_path_buf(),
            source,
        })?;
        if !entry.file_type().is_file() || entry.path().extension().is_none_or(|ext| ext != "toml")
        {
            continue;
        }
        let path = entry.path();
        let text = read_text(path)?;
        let profile: FixtureProfile =
            toml::from_str(&text).map_err(|source| FixtureError::ParseToml {
                path: path.to_path_buf(),
                source,
            })?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        profiles.insert(name, profile);
    }
    Ok(profiles)
}

#[requires(!name.is_empty(), "fixture profile names must not be empty")]
#[ensures(true)]
pub fn load_profile(
    fixtures_root: impl AsRef<Path>,
    name: &str,
) -> Result<FixtureProfile, FixtureError> {
    let path = fixtures_root
        .as_ref()
        .join("profiles")
        .join(format!("{name}.toml"));
    let text = read_text(&path)?;
    toml::from_str(&text).map_err(|source| FixtureError::ParseToml { path, source })
}

#[requires(true)]
#[expensive_ensures(ret.iter().all(|fixture| fixture.test_case.is_valid_fixture_metadata()))]
pub fn filter_fixtures<'a>(
    root: &Path,
    fixtures: &'a [LoadedTestCase],
    selector: &FixtureSelector,
) -> Vec<&'a LoadedTestCase> {
    fixtures
        .iter()
        .filter(|fixture| matches_selector(root, fixture, selector))
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub fn fixture_matches_selector(
    root: &Path,
    fixture: &LoadedTestCase,
    selector: &FixtureSelector,
) -> bool {
    matches_selector(root, fixture, selector)
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|summary| summary.written > 0))]
pub fn import_export_file(
    input_path: impl AsRef<Path>,
    output_root: impl AsRef<Path>,
) -> Result<ImportSummary, FixtureError> {
    let input_path = input_path.as_ref();
    let text = read_text(input_path)?;
    let mut deserializer = serde_json::Deserializer::from_str(&text);
    deserializer.disable_recursion_limit();
    let deserializer = serde_stacker::Deserializer::new(&mut deserializer);
    let export =
        FixtureExport::deserialize(deserializer).map_err(|source| FixtureError::ParseJson {
            path: input_path.to_path_buf(),
            source,
        })?;
    let output_root = output_root.as_ref();
    let mut written = 0;
    for case in &export.cases {
        let path = output_root.join(path_for_case(case));
        write_fixture_file(path, case)?;
        written += 1;
    }
    Ok(ImportSummary { written })
}

#[requires(case.is_valid_fixture_metadata())]
#[ensures(ret.extension().is_some_and(|ext| ext == "toml"))]
pub fn path_for_case(case: &TestCase) -> PathBuf {
    match case.provenance.first().map(Provenance::as_data) {
        Some(
            data!(Provenance::Cll {
                chapter,
                appendix,
                section_number,
                section_id,
                example_id,
                ..
            }),
        ) => {
            let file = example_id
                .as_deref()
                .unwrap_or(case.id.as_str())
                .replace(['/', '\\'], "_");
            // Numbered chapters lay out as `chapter-NN/section-N.M`; appendices
            // have no numbers to lay out by, so they use the stable division and
            // section ids the book addresses them with.
            let division_dir = match (chapter, appendix) {
                (Some(chapter), _) => format!("chapter-{:02}", chapter.get()),
                (None, Some(appendix)) => appendix.replace(['/', '\\'], "_"),
                (None, None) => {
                    unreachable!("the Provenance::Cll invariant names exactly one division")
                }
            };
            let section_dir = match section_number {
                Some(section_number) => format!("section-{section_number}"),
                None => section_id.replace(['/', '\\'], "_"),
            };
            PathBuf::from("cll")
                .join(division_dir)
                .join(section_dir)
                .join(format!("{file}.toml"))
        }
        Some(
            data!(Provenance::Muplis {
                collection_id,
                item_id,
                form,
                ..
            }),
        ) => {
            let item = item_id.as_deref().unwrap_or(case.id.as_str());
            let suffix = form.map_or("unknown", |form| match form {
                MuplisForm::Front => "front",
                MuplisForm::Canonical => "canonical",
            });
            PathBuf::from("muplis")
                .join(format!("collection-{collection_id}"))
                .join(format!("{item}-{suffix}.toml"))
        }
        Some(
            data!(Provenance::Corpus {
                corpus,
                entry_id,
                ..
            }),
        ) => {
            let item = entry_id.as_deref().unwrap_or(case.id.as_str());
            PathBuf::from("corpus")
                .join(corpus)
                .join(format!("{}.toml", item.replace(['/', '\\'], "_")))
        }
        Some(data!(Provenance::Adhoc { .. })) | None => {
            PathBuf::from("adhoc").join(format!("{}.toml", case.id.replace('.', "/")))
        }
        Some(data!(Provenance::Other { name, .. })) => PathBuf::from("other")
            .join(name)
            .join(format!("{}.toml", case.id.replace(['/', '\\'], "_"))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct FixtureSummary {
    pub fixture_count: usize,
    pub profile_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct ImportSummary {
    pub written: usize,
}

#[requires(true)]
#[ensures(true)]
fn matches_selector(root: &Path, fixture: &LoadedTestCase, selector: &FixtureSelector) -> bool {
    if !selector.ids.is_empty() && !selector.ids.iter().any(|id| id == &fixture.test_case.id) {
        return false;
    }
    if !selector.tags.is_empty()
        && !selector.tags.iter().all(|tag| {
            fixture
                .test_case
                .tags
                .iter()
                .any(|fixture_tag| fixture_tag == tag)
        })
    {
        return false;
    }
    if !selector.provenance.is_empty()
        && !fixture.test_case.provenance.iter().any(|provenance| {
            selector
                .provenance
                .iter()
                .any(|kind| kind == provenance.kind_name())
        })
    {
        return false;
    }
    if !selector.path_prefixes.is_empty() {
        let relative = fixture.path.strip_prefix(root).unwrap_or(&fixture.path);
        let relative_text = relative.to_string_lossy();
        if !selector
            .path_prefixes
            .iter()
            .any(|prefix| relative_text.starts_with(prefix))
        {
            return false;
        }
    }
    if !selector.paths.is_empty() {
        let relative = fixture.path.strip_prefix(root).unwrap_or(&fixture.path);
        let relative_text = relative.to_string_lossy();
        if !selector.paths.iter().any(|path| path == &relative_text) {
            return false;
        }
    }
    if let Some(cll) = &selector.cll
        && !fixture
            .test_case
            .provenance
            .iter()
            .any(|provenance| matches_cll_selector(provenance, cll))
    {
        return false;
    }
    if let Some(muplis) = &selector.muplis
        && !fixture
            .test_case
            .provenance
            .iter()
            .any(|provenance| matches_muplis_selector(provenance, muplis))
    {
        return false;
    }
    true
}

#[requires(true)]
#[ensures(true)]
fn matches_cll_selector(provenance: &Provenance, selector: &CllSelector) -> bool {
    let data!(Provenance::Cll {
        chapter,
        appendix,
        section_number,
        section_id,
        example_number,
        example_id,
        ..
    }) = provenance.as_data()
    else {
        return false;
    };
    selector.chapter.is_none_or(|value| *chapter == Some(value))
        && selector
            .appendix
            .as_ref()
            .is_none_or(|value| appendix.as_ref() == Some(value))
        && selector
            .section_number
            .as_ref()
            .is_none_or(|value| section_number.as_ref() == Some(value))
        && selector
            .section_id
            .as_ref()
            .is_none_or(|value| value == section_id)
        && selector
            .example_number
            .as_ref()
            .is_none_or(|value| example_number.as_ref() == Some(value))
        && selector
            .example_id
            .as_ref()
            .is_none_or(|value| example_id.as_ref() == Some(value))
}

#[requires(true)]
#[ensures(true)]
fn matches_muplis_selector(provenance: &Provenance, selector: &MuplisSelector) -> bool {
    let data!(Provenance::Muplis {
        collection_id,
        item_id,
        form,
        ..
    }) = provenance.as_data()
    else {
        return false;
    };
    selector
        .collection_id
        .as_ref()
        .is_none_or(|value| value == collection_id)
        && selector
            .item_id
            .as_ref()
            .is_none_or(|value| item_id.as_ref() == Some(value))
        && selector.form.is_none_or(|value| form == &Some(value))
}

#[requires(true)]
#[ensures(true)]
fn read_text(path: &Path) -> Result<String, FixtureError> {
    let text = fs::read_to_string(path).map_err(|source| FixtureError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(normalize_fixture_storage_newlines(text))
}

#[requires(true)]
#[ensures(!ret.contains('\r'))]
fn normalize_fixture_storage_newlines(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}
