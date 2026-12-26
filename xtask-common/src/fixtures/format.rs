use bityzba::{data, requires};
use serde::Serialize;

use super::{
    BracketExpectations, CommandOutputExpectation, Expectations, Provenance, ProvenanceData,
    TestCase,
};

/// Marks a fixture whose detailed expectations the owner accepted as unverified
/// regression baselines. Tagging is what makes the set findable mechanically -
/// `fixture-test --tag owner-waived-baseline` - and what makes the note below
/// survive a rewrite, since the note is generated from the tag rather than
/// stored as loose text a formatter would discard.
pub const OWNER_WAIVED_BASELINE_TAG: &str = "owner-waived-baseline";

/// The note emitted for [`OWNER_WAIVED_BASELINE_TAG`].
const OWNER_WAIVED_BASELINE_NOTE: &str = concat!(
    "# OWNER-WAIVED REGRESSION BASELINE (2026-09-01, jbotci #879).\n",
    "# The morphology, syntax, semantics and rendering expectations below were\n",
    "# produced by the implementation and have not been reviewed field by field.\n",
    "# AGENTS.md sanctions an automatic update only when the change is proven to\n",
    "# be surface-only; colojban 1.3.4 replaced this text outright, so no prior\n",
    "# baseline existed to compare against, and the owner accepted these values\n",
    "# as unverified regression baselines instead.\n",
    "# Independently established: the source text is byte-identical to the\n",
    "# vendored book as read by a non-Rust extractor; the recorded word spans\n",
    "# tile it with only separators between them; every comma falls strictly\n",
    "# inside a word; character spans agree with byte spans; the syntax tree's\n",
    "# word leaves are the morphology's words in the same order; every recorded\n",
    "# word class passes a coarse shape necessary-condition; no facet was\n",
    "# weakened to xfail or skip; and five parses were read against the book's\n",
    "# English translation.\n",
    "# Not established: stress, syllabification and glide choices; lujvo part and\n",
    "# rafsi structure; comma-sensitive pronunciation; the syntax tree's\n",
    "# interior; the semantics frames; and the vlasei/gentufa tree and JSON\n",
    "# renderings.\n",
);

#[requires(test_case.is_valid_fixture_metadata())]
#[bityzba::ensures(ret.is_err() || ret.as_ref().is_ok_and(|text| !text.is_empty()))]
pub(super) fn format_test_case_toml(test_case: &TestCase) -> Result<String, toml::ser::Error> {
    let mut output = String::new();
    push_field(&mut output, "id", &test_case.id)?;
    if let Some(filename) = &test_case.lojban_filename {
        push_field(
            &mut output,
            "lojban-filename",
            &filename.to_string_lossy().replace('\\', "/"),
        )?;
    } else {
        push_field(&mut output, "lojban", &test_case.lojban)?;
    }
    push_optional_field(&mut output, "dialect", &test_case.dialect)?;
    push_optional_field(&mut output, "translation-en", &test_case.translation_en)?;
    push_optional_field(&mut output, "gloss-en", &test_case.gloss_en)?;
    if !test_case.tags.is_empty() {
        push_field(&mut output, "tags", &test_case.tags)?;
    }
    // The note a fixture carries about its own expectations is derived from its
    // tags rather than stored as text, so that rewriting the fixture cannot drop
    // it and so that the tag stays the machine-readable form of the same fact.
    if test_case
        .tags
        .iter()
        .any(|tag| tag == OWNER_WAIVED_BASELINE_TAG)
    {
        output.push_str(OWNER_WAIVED_BASELINE_NOTE);
    } else if test_case
        .tags
        .iter()
        .any(|tag| tag == "regression-baseline")
    {
        output.push_str(
            "# Initial expectations are parser-output regression baselines, not semantically verified truth.\n",
        );
    }
    for provenance in &test_case.provenance {
        push_provenance_toml(&mut output, provenance)?;
    }
    push_expectations_toml(&mut output, &test_case.expectations)?;
    Ok(output)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn push_provenance_toml(
    output: &mut String,
    provenance: &Provenance,
) -> Result<(), toml::ser::Error> {
    output.push_str("\n[[provenance]]\n");
    push_field(output, "kind", provenance.kind_name())?;
    match provenance.as_data() {
        data!(Provenance::Cll {
            chapter,
            appendix,
            section_number,
            section_id,
            example_number,
            example_id,
            source_path,
            lojban_divergence,
            former_cll_example,
        }) => {
            push_optional_field(output, "chapter", chapter)?;
            push_optional_field(output, "appendix", appendix)?;
            push_optional_field(output, "section-number", section_number)?;
            push_field(output, "section-id", section_id)?;
            push_optional_field(output, "example-number", example_number)?;
            push_optional_field(output, "example-id", example_id)?;
            push_optional_field(output, "source-path", source_path)?;
            push_optional_field(output, "lojban-divergence", lojban_divergence)?;
            push_optional_field(output, "former-cll-example", former_cll_example)?;
        }
        data!(Provenance::Muplis {
            collection_id,
            item_id,
            form,
            url,
        }) => {
            push_field(output, "collection-id", collection_id)?;
            push_optional_field(output, "item-id", item_id)?;
            push_optional_field(output, "form", form)?;
            push_optional_field(output, "url", url)?;
        }
        data!(Provenance::Corpus {
            corpus,
            entry_id,
            md5,
        }) => {
            push_field(output, "corpus", corpus)?;
            push_optional_field(output, "entry-id", entry_id)?;
            push_optional_field(output, "md5", md5)?;
        }
        data!(Provenance::Adhoc { description }) => {
            push_optional_field(output, "description", description)?;
        }
        data!(Provenance::Other {
            name,
            url,
            description,
        }) => {
            push_field(output, "name", name)?;
            push_optional_field(output, "url", url)?;
            push_optional_field(output, "description", description)?;
        }
    }
    Ok(())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn push_expectations_toml(
    output: &mut String,
    expectations: &Expectations,
) -> Result<(), toml::ser::Error> {
    if let Some(morphology) = &expectations.morphology {
        output.push_str("\n[expectations.morphology]\n");
        push_field(output, "status", &morphology.status)?;
        push_optional_field(output, "raw", &morphology.raw)?;
        if let Some(diagnostics) = &morphology.diagnostics {
            push_field(output, "diagnostics", diagnostics)?;
        }
        if let Some(recovered) = &morphology.recovered {
            output.push_str("\n[expectations.morphology.recovered]\n");
            push_field(output, "status", &recovered.status)?;
            push_optional_field(output, "max-errors", &recovered.max_errors)?;
            push_optional_field(output, "raw", &recovered.raw)?;
            if !recovered.diagnostics.is_empty() {
                push_field(output, "diagnostics", &recovered.diagnostics)?;
            }
            push_optional_field(output, "tree", &recovered.tree)?;
        }
    }
    if let Some(jvozba) = &expectations.jvozba {
        output.push_str("\n[expectations.jvozba]\n");
        push_field(output, "status", &jvozba.status)?;
        push_field(output, "mode", &jvozba.mode)?;
        push_field(output, "inputs", &jvozba.inputs)?;
        push_optional_field(output, "output", &jvozba.output)?;
        push_optional_field(output, "error", &jvozba.error)?;
    }
    if let Some(syntax) = &expectations.syntax {
        output.push_str("\n[expectations.syntax]\n");
        push_field(output, "status", &syntax.status)?;
        push_optional_field(output, "raw", &syntax.raw)?;
        if let Some(diagnostics) = &syntax.diagnostics {
            push_field(output, "diagnostics", diagnostics)?;
        }
        push_optional_field(output, "xfail", &syntax.xfail)?;
        if let Some(recovered) = &syntax.recovered {
            output.push_str("\n[expectations.syntax.recovered]\n");
            push_field(output, "status", &recovered.status)?;
            push_optional_field(output, "max-errors", &recovered.max_errors)?;
            push_optional_field(output, "raw", &recovered.raw)?;
            if !recovered.diagnostics.is_empty() {
                push_field(output, "diagnostics", &recovered.diagnostics)?;
            }
            push_optional_field(output, "tree", &recovered.tree)?;
        }
    }
    if let Some(semantics) = &expectations.semantics
        && let Some(refs) = &semantics.refs
    {
        output.push_str("\n[expectations.semantics.refs]\n");
        push_field(output, "status", &refs.status)?;
        push_optional_field(output, "raw", &refs.raw)?;
        push_optional_field(output, "error", &refs.error)?;
    }
    if let Some(output_expectation) = &expectations.output {
        if let Some(vlasei) = &output_expectation.vlasei {
            let has_inline_brackets =
                matches!(vlasei.brackets, Some(BracketExpectations::Legacy(_)));
            if has_inline_brackets || vlasei.tree.is_some() || vlasei.json.is_some() {
                output.push_str("\n[expectations.output.vlasei]\n");
                if let Some(BracketExpectations::Legacy(brackets)) = &vlasei.brackets {
                    push_field(output, "brackets", brackets)?;
                }
                if let Some(tree) = &vlasei.tree {
                    push_field(output, "tree", tree)?;
                }
                if let Some(json) = &vlasei.json {
                    push_field(output, "json", json)?;
                }
            }
            if let Some(BracketExpectations::Orthographies(brackets)) = &vlasei.brackets
                && (brackets.latin.is_some()
                    || brackets.cyrillic.is_some()
                    || brackets.zbalermorna.is_some())
            {
                output.push_str("\n[expectations.output.vlasei.brackets]\n");
                push_optional_field(output, "latin", &brackets.latin)?;
                push_optional_field(output, "cyrillic", &brackets.cyrillic)?;
                push_optional_field(output, "zbalermorna", &brackets.zbalermorna)?;
            }
        }
        if let Some(gentufa) = &output_expectation.gentufa {
            if gentufa.brackets.is_some() || gentufa.tree.is_some() || gentufa.json.is_some() {
                output.push_str("\n[expectations.output.gentufa]\n");
                push_optional_field(output, "brackets", &gentufa.brackets)?;
                push_optional_field(output, "tree", &gentufa.tree)?;
                push_optional_field(output, "json", &gentufa.json)?;
            }
            if let Some(show_elided) = &gentufa.show_elided
                && (show_elided.brackets.is_some()
                    || show_elided.tree.is_some()
                    || show_elided.json.is_some())
            {
                output.push_str("\n[expectations.output.gentufa.show-elided]\n");
                push_command_output_fields(output, show_elided)?;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn push_command_output_fields(
    output: &mut String,
    expectation: &CommandOutputExpectation,
) -> Result<(), toml::ser::Error> {
    if let Some(brackets) = &expectation.brackets {
        push_field(output, "brackets", brackets)?;
    }
    if let Some(tree) = &expectation.tree {
        push_field(output, "tree", tree)?;
    }
    if let Some(json) = &expectation.json {
        push_field(output, "json", json)?;
    }
    Ok(())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn push_field<T: Serialize + ?Sized>(
    output: &mut String,
    key: &str,
    value: &T,
) -> Result<(), toml::ser::Error> {
    output.push_str(key);
    output.push_str(" = ");
    output.push_str(&format_toml_value(value)?);
    output.push('\n');
    Ok(())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn push_optional_field<T: Serialize>(
    output: &mut String,
    key: &str,
    value: &Option<T>,
) -> Result<(), toml::ser::Error> {
    if let Some(value) = value {
        push_field(output, key, value)?;
    }
    Ok(())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn format_toml_value<T: Serialize + ?Sized>(value: &T) -> Result<String, toml::ser::Error> {
    let mut output = String::new();
    value.serialize(toml::ser::ValueSerializer::new(&mut output))?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::format_test_case_toml;
    use crate::fixtures::{TestCase, load_fixture_path};
    use bityzba::requires;

    /// A CLL Lojban divergence survives formatting, and the formatter
    /// writes it on the line that the fixture file stores.
    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn cll_lojban_divergence_survives_fixture_formatting() {
        let path = "tests/fixtures/cll/chapter-04/section-4.7/c4e7d3.2.toml";
        let fixture = load_repo_fixture(path);
        let stored =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path))
                .unwrap();
        let formatted = format_test_case_toml(&fixture).unwrap();
        let provenance = |text: &str| {
            text.split("\n\n")
                .find(|block| block.starts_with("[[provenance]]"))
                .map(str::to_owned)
        };
        assert_eq!(provenance(&formatted), provenance(&stored));
        let reparsed: TestCase = toml::from_str(&formatted).unwrap();
        assert_eq!(reparsed.provenance, fixture.provenance);
        assert!(formatted.contains(
            r#"lojban-divergence = { book-text = "cid,jr,spageti", reason = "comma-placement" }"#
        ));
    }

    /// A former-example record survives formatting, and the formatter
    /// writes it on the line that the fixture file stores.
    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn cll_former_example_survives_fixture_formatting() {
        let path = "tests/fixtures/cll/chapter-06/section-6.2/c6e2d2.toml";
        let fixture = load_repo_fixture(path);
        let stored =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path))
                .unwrap();
        let formatted = format_test_case_toml(&fixture).unwrap();
        let provenance = |text: &str| {
            text.split("\n\n")
                .find(|block| block.starts_with("[[provenance]]"))
                .map(str::to_owned)
        };
        assert_eq!(provenance(&formatted), provenance(&stored));
        let reparsed: TestCase = toml::from_str(&formatted).unwrap();
        assert_eq!(reparsed.provenance, fixture.provenance);
        assert!(formatted.contains(r#"former-cll-example = { id = "c6e2d2", edition = "1.1" }"#));
    }

    /// The loader rejects a former-example record next to a claim on a
    /// current example, and a former id that is not an example id.
    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn cll_former_example_claims_no_current_example() {
        let parse = |extra: &str, id: &str| {
            toml::from_str::<TestCase>(&format!(
                r#"
id = "format.former-example"
lojban = "le zarci cu barda"

[[provenance]]
kind = "cll"
chapter = 6
section-number = "6.2"
section-id = "section-basic-descriptors"
{extra}
former-cll-example = {{ id = "{id}", edition = "1.1" }}
"#
            ))
        };
        assert!(parse("", "c6e2d2").is_ok());
        assert!(parse(r#"example-id = "c6e2d5""#, "c6e2d2").is_err());
        assert!(parse(r#"example-number = "6.6""#, "c6e2d2").is_err());
        assert!(parse("", "c6e2").is_err());
        assert!(parse("", "6e2d2").is_err());
        assert!(parse("", "c6e2dx").is_err());
    }

    /// A divergence record must differ from the fixture's text in the way
    /// that its reason says.
    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn cll_lojban_divergence_must_hold_for_the_fixture_text() {
        let fixture: TestCase = toml::from_str(
            r#"
id = "format.bad-divergence"
lojban = "cidj,r,spageti"

[[provenance]]
kind = "cll"
chapter = 4
section-number = "4.7"
section-id = "section-fuhivla"
lojban-divergence = { book-text = "spageti", reason = "comma-placement" }
"#,
        )
        .unwrap();
        assert!(!fixture.is_valid_fixture_metadata());
        assert!(fixture.validate_cll_lojban_divergence().is_err());
    }

    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_syntax_max_errors_survives_fixture_formatting() {
        let fixture =
            load_repo_fixture("tests/fixtures/adhoc/recovery/syntax/error-cap-truncation.toml");
        let formatted = format_test_case_toml(&fixture).unwrap();
        let reparsed: TestCase = toml::from_str(&formatted).unwrap();

        assert_eq!(
            reparsed
                .expectations
                .syntax
                .as_ref()
                .and_then(|expectation| expectation.recovered.as_ref())
                .and_then(|recovered| recovered.max_errors),
            Some(3)
        );
    }

    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn recovered_syntax_tree_survives_fixture_formatting() {
        let fixture = load_repo_fixture(
            "tests/fixtures/adhoc/recovery/syntax/mid-input-token-conservation.toml",
        );
        let expected_tree = fixture
            .expectations
            .syntax
            .as_ref()
            .and_then(|expectation| expectation.recovered.as_ref())
            .and_then(|recovered| recovered.tree.clone());
        let formatted = format_test_case_toml(&fixture).unwrap();
        let reparsed: TestCase = toml::from_str(&formatted).unwrap();

        assert_eq!(
            reparsed
                .expectations
                .syntax
                .as_ref()
                .and_then(|expectation| expectation.recovered.as_ref())
                .and_then(|recovered| recovered.tree.clone()),
            expected_tree
        );
    }

    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn explicit_empty_success_diagnostics_survive_fixture_formatting() {
        let fixture: TestCase = toml::from_str(
            r#"
id = "format.explicit-empty-diagnostics"
lojban = "coi"

[expectations.morphology]
status = "success"
diagnostics = []

[expectations.syntax]
status = "success"
diagnostics = []
"#,
        )
        .unwrap();

        assert_eq!(
            fixture
                .expectations
                .morphology
                .as_ref()
                .and_then(|expectation| expectation.diagnostics.as_ref()),
            Some(&Vec::new())
        );
        assert_eq!(
            fixture
                .expectations
                .syntax
                .as_ref()
                .and_then(|expectation| expectation.diagnostics.as_ref()),
            Some(&Vec::new())
        );
        let formatted = format_test_case_toml(&fixture).unwrap();
        assert!(formatted.contains("diagnostics = []"));
    }

    #[test]
    #[requires(true)]
    #[bityzba::ensures(true)]
    fn omitted_success_diagnostics_remain_unspecified_after_formatting() {
        let fixture: TestCase = toml::from_str(
            r#"
id = "format.omitted-diagnostics"
lojban = "coi"

[expectations.morphology]
status = "success"

[expectations.syntax]
status = "success"
"#,
        )
        .unwrap();

        assert!(
            fixture
                .expectations
                .morphology
                .as_ref()
                .is_some_and(|expectation| expectation.diagnostics.is_none())
        );
        assert!(
            fixture
                .expectations
                .syntax
                .as_ref()
                .is_some_and(|expectation| expectation.diagnostics.is_none())
        );
        let formatted = format_test_case_toml(&fixture).unwrap();
        assert!(!formatted.contains("diagnostics ="));
    }

    #[requires(!Path::new(relative).is_absolute())]
    #[bityzba::ensures(ret.is_valid_fixture_metadata())]
    fn load_repo_fixture(relative: &str) -> TestCase {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask-common must be in the workspace root")
            .join(relative);
        load_fixture_path(&path).unwrap().test_case
    }
}
