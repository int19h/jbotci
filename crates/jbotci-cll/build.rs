extern crate bityzba;

use std::env;
use std::fs;
use std::io::Write;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

// The vendored identity records are parsed by the same code the crate's tests
// use, so a test cannot pass against a laxer parse than the build performed.
#[path = "src/ebnf_index.rs"]
mod ebnf_index;
#[path = "src/explains.rs"]
mod explains;
#[path = "src/reading.rs"]
mod reading;
#[path = "src/vendor_metadata.rs"]
mod vendor_metadata;
#[allow(dead_code)]
#[path = "src/xml_space.rs"]
mod xml_space;
use bzip2::Compression;
use bzip2::write::BzEncoder;
use serde::Deserialize;
use vendor_metadata::{check_version_matches_release_tag, parse_key_value_file, required_field};

#[invariant(!chrestomathy_chapter_id.is_empty())]
#[invariant(!ebnf_section_id.is_empty())]
#[invariant(!ebnf_symbols.is_empty())]
#[invariant(!edition_ancestry.is_empty())]
#[derive(Debug, Deserialize)]
struct CllImportMetadata {
    chrestomathy_chapter_id: String,
    ebnf_section_id: String,
    edition_ancestry: Vec<CllEditionAncestorMetadata>,
    ebnf_symbols: std::collections::BTreeMap<String, String>,
}

#[invariant(!title.is_empty())]
#[invariant(!version.is_empty())]
#[derive(Debug, Deserialize)]
struct CllEditionAncestorMetadata {
    title: String,
    version: String,
}

#[invariant(section.iter().all(|item| !item.id.is_empty()))]
#[derive(Debug, Deserialize)]
struct CllChrestomathyMetadata {
    section: Vec<CllChrestomathySectionMetadata>,
}

#[invariant(!id.is_empty())]
#[derive(Debug, Deserialize)]
struct CllChrestomathySectionMetadata {
    id: String,
}

#[invariant(!id.is_empty() && !title.is_empty())]
struct MarkedSectionLink {
    id: String,
    number: String,
    title: String,
    primary: bool,
}

#[requires(true)]
#[ensures(true)]
fn main() {
    bityzba::require_contracts().unwrap();
    if let Err(error) = write_embedded_chapters() {
        panic!("failed to embed CLL chapters: {error}");
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_embedded_chapters() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let workspace_dir = manifest_dir
        .parent()
        .and_then(Path::parent)
        .ok_or("crate is not under the workspace crates directory")?;
    let chapter_dir = workspace_dir.join("vendor/cll/chapters");
    let import_metadata_path = workspace_dir.join("vendor/cll-import-metadata.toml");
    let chrestomathy_metadata_path = workspace_dir.join("vendor/cll-chrestomathy.toml");
    let edition_env_path = workspace_dir.join("vendor/cll/.env");
    let vendored_from_path = workspace_dir.join("vendor/cll.VENDORED_FROM");
    println!("cargo:rerun-if-changed={}", chapter_dir.display());
    println!("cargo:rerun-if-changed={}", import_metadata_path.display());
    println!(
        "cargo:rerun-if-changed={}",
        chrestomathy_metadata_path.display()
    );
    println!("cargo:rerun-if-changed={}", edition_env_path.display());
    println!("cargo:rerun-if-changed={}", vendored_from_path.display());
    let import_metadata = validate_import_metadata(&import_metadata_path)?;
    validate_chrestomathy_metadata(&chrestomathy_metadata_path)?;
    let edition = read_edition(&edition_env_path, &vendored_from_path, &import_metadata)?;

    let mut chapters = fs::read_dir(&chapter_dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    chapters.retain(|path| path.extension().is_some_and(|extension| extension == "xml"));
    chapters.sort();

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let mut generated = String::new();
    generated.push_str("pub const EMBEDDED_CLL_CHAPTERS: &[(&str, CllDivision, &[u8])] = &[\n");
    // `NN.xml` files are the numbered chapters and `aNN.xml` files are the
    // appendices; the sort above puts every numbered chapter before every
    // appendix, so a numbered chapter's sorted position is its chapter number
    // and appendices never need one synthesized for them. An appendix's `NN`
    // is upstream's stable file id, not a running count: colojban 1.3.5 moved
    // `a02` into chapter 21 and kept `a03`, so the ids may have gaps.
    println!("cargo:rerun-if-changed=src/ebnf_index.rs");
    println!("cargo:rerun-if-changed=src/reading.rs");
    println!("cargo:rerun-if-changed=src/xml_space.rs");
    let mut readings = reading::Table::new();
    let mut ebnf_rules = std::collections::BTreeMap::<String, String>::new();
    let mut explained: Vec<(jbotci_dictionary::LookupKey, Vec<MarkedSectionLink>)> = Vec::new();
    let mut missing = std::collections::BTreeSet::new();
    for (chapter_index, path) in chapters.into_iter().enumerate() {
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or("chapter path has no UTF-8 file name")?;
        let division = division_for_file_name(file_name)?;
        match division {
            EmbeddedDivision::Chapter { number } => {
                if usize::from(number.get()) != chapter_index + 1 {
                    return Err(format!(
                        "CLL chapter file {file_name} maps to chapter {number}, but sorted position is {}",
                        chapter_index + 1
                    )
                    .into());
                }
            }
            // Nothing to check: a chapter sorted after an appendix would fail
            // the position check above, so every appendix already follows all
            // numbered chapters, in `aNN` order.
            EmbeddedDivision::Appendix => {}
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let source = fs::read(&path)?;
        let xml = reading::sanitize_xml_entities(std::str::from_utf8(&source)?);
        let document = roxmltree::Document::parse(&xml)?;
        if let Err((node, message)) = explains::validate(document.root_element()) {
            let pos = document.text_pos_at(node.range().start);
            return Err(format!("{file_name}:{pos}: {message}").into());
        }
        reading::candidates(&document, |mode, text| {
            readings
                .entry(mode)
                .or_default()
                .entry(text)
                .or_insert_with_key(|input| reading::read(input, mode));
        });
        let fallback_chapter_id = match division {
            EmbeddedDivision::Chapter { number } => format!("chapter-{number}"),
            EmbeddedDivision::Appendix => {
                format!("appendix-{}", file_name.trim_end_matches(".xml"))
            }
        };
        let chapter_id = ebnf_index::xml_id(document.root_element())
            .unwrap_or_else(|| fallback_chapter_id.clone());
        let mut section_ids = std::collections::HashMap::new();
        ebnf_index::collect_section_ids(document.root_element(), &chapter_id, &mut section_ids);
        for (section_index, section) in document
            .root_element()
            .children()
            .filter(|node| node.has_tag_name("section"))
            .enumerate()
        {
            let mut sections = vec![(section, None)];
            sections.extend(
                section
                    .children()
                    .filter(|node| node.has_tag_name("section"))
                    .enumerate()
                    .map(|(index, child)| (child, Some(index + 1))),
            );
            for (node, subindex) in sections {
                let Some(marks) = node.children().find(|child| child.has_tag_name("explains"))
                else {
                    continue;
                };
                let title = node
                    .children()
                    .find(|child| child.has_tag_name("title"))
                    .ok_or("marked section has no title")?;
                let title_xml = xml[title.range()].to_owned();
                let number = match division {
                    EmbeddedDivision::Chapter { number } => match subindex {
                        Some(index) => format!("{}.{}.{}", number, section_index + 1, index),
                        None => format!("{}.{}", number, section_index + 1),
                    },
                    EmbeddedDivision::Appendix => String::new(),
                };
                let id = section_ids[&node.id()].clone();
                for word in marks.children().filter(|child| child.has_tag_name("word")) {
                    let text = word
                        .children()
                        .filter(roxmltree::Node::is_text)
                        .filter_map(|child| child.text())
                        .collect::<String>();
                    let spelling = xml_space::trim_xml_space(&text);
                    let key = jbotci_dictionary::LookupKey::from_stored(spelling);
                    if jbotci_dictionary_data::english()
                        .lookup_word(&key)
                        .is_none()
                    {
                        missing.insert(spelling.to_owned());
                        continue;
                    }
                    let position = explained.iter().position(|(existing, _)| *existing == key);
                    let index = match position {
                        Some(index) => index,
                        None => {
                            explained.push((key, Vec::new()));
                            explained.len() - 1
                        }
                    };
                    explained[index].1.push(bityzba::new!(MarkedSectionLink {
                        id: id.clone(),
                        number: number.clone(),
                        title: title_xml.clone(),
                        primary: word.attribute("primary") == Some("yes"),
                    }));
                }
            }
        }
        collect_document_ebnf_rules(
            &document,
            &fallback_chapter_id,
            &import_metadata.ebnf_section_id,
            &mut ebnf_rules,
        )?;
        let compressed = compress_bzip2(&source)?;
        let compressed_file_name = format!("{file_name}.bz2");
        let compressed_path = out_dir.join(&compressed_file_name);
        fs::write(&compressed_path, compressed)?;
        generated.push_str("    (");
        generated.push_str(&format!("{file_name:?}"));
        generated.push_str(", ");
        generated.push_str(&division.rust_literal());
        generated.push_str(", include_bytes!(concat!(env!(\"OUT_DIR\"), \"/\", ");
        generated.push_str(&format!("{compressed_file_name:?}"));
        generated.push_str("))");
        generated.push_str("),\n");
    }
    generated.push_str("];\n\n");
    generated.push_str(&edition);

    fs::write(
        out_dir.join("readings.json.bz2"),
        compress_bzip2(&serde_json::to_vec(&readings)?)?,
    )?;
    write_embedded_ebnf_rules(&out_dir.join("embedded_cll_ebnf_rules.rs"), &ebnf_rules)?;
    if !missing.is_empty() {
        println!(
            "cargo:warning=CLL explanation words missing from the dictionary ({}): {}",
            missing.len(),
            missing.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    let mut explanation_source = String::from(
        "pub(crate) const EMBEDDED_EXPLANATIONS: &[(&str, &[(&str, &str, &str, bool)])] = &[\n",
    );
    for (key, mut sections) in explained {
        sections.sort_by_key(|section| !section.primary);
        explanation_source.push_str(&format!(
            "({:?}, &[",
            key.literal_spelling().unwrap_or_else(|| key.as_str())
        ));
        for section in sections {
            explanation_source.push_str(&format!(
                "({:?}, {:?}, {:?}, {}),",
                section.id, section.number, section.title, section.primary
            ));
        }
        explanation_source.push_str("]),\n");
    }
    explanation_source.push_str("];\n");
    fs::write(out_dir.join("embedded_explanations.rs"), explanation_source)?;
    fs::write(out_dir.join("embedded_cll.rs"), generated)?;
    Ok(())
}

#[requires(path.file_name().is_some())]
#[ensures(ret.as_ref().is_ok_and(|metadata| !metadata.edition_ancestry.is_empty()) || ret.is_err())]
fn validate_import_metadata(path: &Path) -> Result<CllImportMetadata, Box<dyn std::error::Error>> {
    let metadata = fs::read_to_string(path)?;
    let metadata: CllImportMetadata = toml::from_str(&metadata)?;
    if metadata.chrestomathy_chapter_id.trim().is_empty() {
        return Err("vendor/cll-import-metadata.toml has empty chrestomathy_chapter_id".into());
    }
    if metadata.ebnf_section_id.trim().is_empty() {
        return Err("vendor/cll-import-metadata.toml has empty ebnf_section_id".into());
    }
    if metadata
        .ebnf_symbols
        .values()
        .any(|section_id| section_id.trim().is_empty())
    {
        return Err("vendor/cll-import-metadata.toml contains an empty EBNF target".into());
    }
    if metadata.edition_ancestry.is_empty() {
        return Err("vendor/cll-import-metadata.toml has no edition_ancestry entries".into());
    }
    if metadata
        .edition_ancestry
        .iter()
        .any(|ancestor| ancestor.title.trim().is_empty() || ancestor.version.trim().is_empty())
    {
        return Err(
            "vendor/cll-import-metadata.toml has an edition_ancestry entry with an empty field"
                .into(),
        );
    }
    Ok(metadata)
}

/// Emits the vendored edition's identity as generated constants.
///
/// Every value comes from a vendored file, so a submodule bump cannot leave the
/// reported edition behind: the book's own `.env` declares its title, version,
/// and publisher line, and `vendor/cll.VENDORED_FROM` records the pin we
/// vendored it at. The two are then cross-checked against each other, because a
/// version that can drift from the actual vendored text is worse than no
/// version at all; both the parse and that check live in `vendor_metadata` so
/// the crate's tests exercise the same rules this build applied.
#[requires(env_path.file_name().is_some())]
#[requires(vendored_from_path.file_name().is_some())]
#[ensures(ret.as_ref().is_ok_and(|generated| !generated.is_empty()) || ret.is_err())]
fn read_edition(
    env_path: &Path,
    vendored_from_path: &Path,
    import_metadata: &CllImportMetadata,
) -> Result<String, Box<dyn std::error::Error>> {
    let env_text = fs::read_to_string(env_path)?;
    let env = parse_key_value_file(&env_text, "=", "vendor/cll/.env")?;
    let vendored_from_text = fs::read_to_string(vendored_from_path)?;
    let vendored_from =
        parse_key_value_file(&vendored_from_text, ": ", "vendor/cll.VENDORED_FROM")?;

    let title = required_field(&env, "TITLE", "vendor/cll/.env")?;
    let version = required_field(&env, "VERSION", "vendor/cll/.env")?;
    let publisher = required_field(&env, "PUBLISHER", "vendor/cll/.env")?;
    let upstream_url = required_field(&vendored_from, "upstream-url", "vendor/cll.VENDORED_FROM")?;
    let release_tag = required_field(&vendored_from, "release-tag", "vendor/cll.VENDORED_FROM")?;
    let commit = required_field(&vendored_from, "commit", "vendor/cll.VENDORED_FROM")?;
    check_version_matches_release_tag(version, release_tag)?;

    let mut generated = String::from(
        "pub(crate) const EMBEDDED_CLL_EDITION: EmbeddedCllEdition = EmbeddedCllEdition {\n",
    );
    generated.push_str(&format!("    title: {title:?},\n"));
    generated.push_str(&format!("    version: {version:?},\n"));
    generated.push_str(&format!("    publisher: {publisher:?},\n"));
    generated.push_str("    ancestry: &[\n");
    for ancestor in &import_metadata.edition_ancestry {
        let ancestor_title = ancestor.title.trim();
        let ancestor_version = ancestor.version.trim();
        generated.push_str(&format!(
            "        EmbeddedCllEditionAncestor {{ title: {ancestor_title:?}, version: {ancestor_version:?} }},\n"
        ));
    }
    generated.push_str("    ],\n");
    generated.push_str(&format!("    upstream_url: {upstream_url:?},\n"));
    generated.push_str(&format!("    release_tag: {release_tag:?},\n"));
    generated.push_str(&format!("    commit: {commit:?},\n"));
    generated.push_str("};\n");
    Ok(generated)
}

#[requires(path.file_name().is_some())]
#[ensures(ret.as_ref().is_ok_and(|_| true) || ret.is_err())]
fn validate_chrestomathy_metadata(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let metadata = fs::read_to_string(path)?;
    let metadata: CllChrestomathyMetadata = toml::from_str(&metadata)?;
    let mut section_ids = std::collections::BTreeSet::new();
    for section in &metadata.section {
        if !section_ids.insert(section.id.clone()) {
            return Err(format!("duplicate chrestomathy metadata section: {}", section.id).into());
        }
    }
    Ok(())
}

/// How a vendored chapter file names its division. An appendix carries no
/// number: its `aNN` is upstream's stable file id, which may have gaps, and the
/// book cites appendices by title and stable id rather than by ordinal.
#[invariant(::Chapter => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmbeddedDivision {
    Chapter { number: NonZeroU16 },
    Appendix,
}

impl EmbeddedDivision {
    #[requires(true)]
    #[ensures(ret.starts_with("CllDivision::"))]
    fn rust_literal(self) -> String {
        match self {
            // `Option::unwrap` is a `const fn`, and the ordinal is already
            // known non-zero here, so the generated table stays a plain `const`.
            Self::Chapter { number } => format!(
                "CllDivision::Chapter {{ number: std::num::NonZeroU16::new({number}).unwrap() }}"
            ),
            Self::Appendix => "CllDivision::Appendix".to_owned(),
        }
    }
}

#[requires(!file_name.is_empty())]
#[ensures(
    ret.as_ref().is_ok_and(|division| {
        matches!(division, EmbeddedDivision::Appendix) == file_name.starts_with('a')
    }) || ret.is_err(),
    "`aNN.xml` names appendices and `NN.xml` names numbered chapters; anything else is rejected"
)]
fn division_for_file_name(file_name: &str) -> Result<EmbeddedDivision, Box<dyn std::error::Error>> {
    let stem = file_name
        .strip_suffix(".xml")
        .ok_or_else(|| format!("CLL chapter file does not end in .xml: {file_name}"))?;
    if !stem.is_empty() && stem.chars().all(|ch| ch.is_ascii_digit()) {
        let number = NonZeroU16::new(stem.parse::<u16>()?)
            .ok_or_else(|| format!("CLL chapter file has zero chapter number: {file_name}"))?;
        return Ok(EmbeddedDivision::Chapter { number });
    }
    if let Some(appendix_stem) = stem.strip_prefix('a')
        && !appendix_stem.is_empty()
        && appendix_stem.chars().all(|ch| ch.is_ascii_digit())
    {
        if appendix_stem.parse::<usize>()? == 0 {
            return Err(format!("CLL appendix file has zero appendix id: {file_name}").into());
        }
        return Ok(EmbeddedDivision::Appendix);
    }
    Err(format!("CLL chapter file has unsupported numeric prefix: {file_name}").into())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|bytes| !bytes.is_empty()) || ret.is_err())]
fn compress_bzip2(source: &[u8]) -> Result<Vec<u8>, std::io::Error> {
    let mut encoder = BzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(source)?;
    encoder.finish()
}

/// Collects every EBNF rule-to-section mapping from a parsed chapter document
/// using the same section ID and rule-name logic as the runtime importer.
#[requires(!fallback_chapter_id.is_empty())]
#[requires(!ebnf_section_id.is_empty())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn collect_document_ebnf_rules(
    document: &roxmltree::Document<'_>,
    fallback_chapter_id: &str,
    ebnf_section_id: &str,
    rules: &mut std::collections::BTreeMap<String, String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = document.root_element();
    let chapter_id = ebnf_index::xml_id(root).unwrap_or_else(|| fallback_chapter_id.to_owned());
    let mut section_ids = std::collections::HashMap::new();
    ebnf_index::collect_section_ids(root, &chapter_id, &mut section_ids);

    for section in root
        .descendants()
        .filter(|node| ebnf_index::is_ebnf_section(*node, ebnf_section_id))
    {
        if section
            .ancestors()
            .any(|ancestor| ancestor.is_element() && ebnf_index::is_display_none_element(ancestor))
        {
            continue;
        }
        for (rule_name, section_id) in ebnf_index::collect_ebnf_rule_sections(section, &section_ids)
        {
            if let Some(existing) = rules.insert(rule_name.clone(), section_id.clone())
                && existing != section_id
            {
                return Err(format!(
                    "EBNF rule {rule_name:?} is defined in two sections: {existing:?} and {section_id:?}"
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Writes the build-time table that maps each EBNF rule name to its section ID
/// and anchor ID.
#[requires(path.file_name().is_some())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn write_embedded_ebnf_rules(
    path: &Path,
    rules: &std::collections::BTreeMap<String, String>,
) -> Result<(), Box<dyn std::error::Error>> {
    if rules.is_empty() {
        return Err("no EBNF rules were found in vendored CLL chapters".into());
    }
    let mut generated =
        String::from("pub(crate) const EMBEDDED_CLL_EBNF_RULES: &[(&str, &str, &str)] = &[\n");
    for (rule_name, section_id) in rules {
        let anchor_id = ebnf_index::ebnf_rule_anchor_id(rule_name);
        generated.push_str(&format!(
            "    ({rule_name:?}, {section_id:?}, {anchor_id:?}),\n"
        ));
    }
    generated.push_str("];\n");
    fs::write(path, generated)?;
    Ok(())
}
