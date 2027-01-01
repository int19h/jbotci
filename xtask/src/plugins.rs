//! Generate and verify plugin packages from the server skills and release metadata.
//! The generated copies stay in sync with the authoritative repository sources.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use bityzba::{invariant, new, requires};
use clap::Parser;
use serde::{Deserialize, Serialize};

/// The release metadata as read from the maintainer's TOML file.
///
/// The invariants validate the input before it is used to generate packages.
#[invariant(!name.trim().is_empty() && !version.trim().is_empty() && !publisher.trim().is_empty() && !email.trim().is_empty() && !server_url.trim().is_empty() && !description.trim().is_empty() && !short_description.trim().is_empty() && !category.trim().is_empty() && !website_url.trim().is_empty() && !privacy_url.trim().is_empty() && !terms_url.trim().is_empty() && !support_url.trim().is_empty() && !license.trim().is_empty() && !marketplace.trim().is_empty() && !registry_name.trim().is_empty() && !starter_prompts.is_empty() && starter_prompts.iter().all(|p| !p.trim().is_empty()) && positive_cases.len() == 5 && negative_cases.len() == 3 && positive_cases.iter().all(|case| case.tools_triggered.as_ref().is_some_and(|value| !value.trim().is_empty()) && case.expected_behavior.as_ref().is_some_and(|value| !value.trim().is_empty())) && negative_cases.iter().all(|case| case.tools_triggered.is_none() && case.expected_behavior.is_none()))]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    name: String,
    version: String,
    publisher: String,
    email: String,
    server_url: String,
    description: String,
    short_description: String,
    category: String,
    website_url: String,
    privacy_url: String,
    terms_url: String,
    support_url: String,
    license: String,
    marketplace: String,
    registry_name: String,
    starter_prompts: Vec<String>,
    positive_cases: Vec<ReviewCase>,
    negative_cases: Vec<ReviewCase>,
    skills: Vec<Skill>,
}

#[invariant(!directory.trim().is_empty() && !display_name.trim().is_empty() && !short_description.trim().is_empty())]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Skill {
    directory: String,
    display_name: String,
    short_description: String,
}

/// A review prompt, optionally paired with the expected tool and behavior.
#[invariant(!description.trim().is_empty() && !prompt.trim().is_empty() && tools_triggered.is_some() == expected_behavior.is_some())]
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewCase {
    description: String,
    prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tools_triggered: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_behavior: Option<String>,
}

#[invariant(::Build => true)]
#[derive(Debug, Parser)]
enum PluginCommand {
    /// Build packages and archives into an empty directory.
    Build {
        #[arg(long)]
        out: PathBuf,
    },
    /// Build twice and compare the resulting packages and archives.
    Check,
}

/// Dispatch the plugin packaging commands from the workspace xtask.
#[requires(!args.is_empty())]
#[ensures(true)]
pub(super) fn run(args: &[OsString]) -> Result<()> {
    let command = PluginCommand::try_parse_from(args)?;
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("xtask has no workspace parent")?;
    let release = read_release(&repository.join("plugins/release.toml"))?;
    match command {
        PluginCommand::Build { out } => {
            ensure!(!out.as_os_str().is_empty(), "output path is empty");
            build_release(repository, &out, &release)
        }
        PluginCommand::Check => {
            let first = tempfile::tempdir()?;
            let second = tempfile::tempdir()?;
            build_release(repository, first.path(), &release)?;
            build_release(repository, second.path(), &release)?;
            compare_trees(first.path(), second.path())?;
            println!("Plugin package builds match.");
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn build_release(repository: &Path, output: &Path, release: &Release) -> Result<()> {
    assemble_tree(repository, output, release)?;
    archive_packages(output)?;
    validate_package_files(repository, output, release)?;
    validate_metadata(output, release)?;
    validate_archives(output)?;
    Ok(())
}

/// Read the single source of product metadata for package generation.
#[requires(true)]
#[ensures(true)]
fn read_release(path: &Path) -> Result<Release> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading release metadata {}", path.display()))?;
    toml::from_str(&text).context("parsing plugin release metadata")
}

/// Replace the single copyright line with the public publisher identity.
#[requires(true)]
#[ensures(true)]
fn package_license(source: &str, release: &Release) -> Result<String> {
    let mut lines = source.lines().filter(|line| line.starts_with("Copyright "));
    let copyright = lines.next().context("license has no copyright line")?;
    ensure!(
        lines.next().is_none(),
        "license has multiple copyright lines"
    );
    let rest = copyright
        .strip_prefix("Copyright © ")
        .context("unexpected copyright line")?;
    let (year, _) = rest.split_once(' ').context("copyright year missing")?;
    let replacement = format!(
        "Copyright © {year} {} <{}>",
        release.publisher, release.email
    );
    Ok(source.replacen(copyright, &replacement, 1))
}

/// Copy all authoritative skill files, preserving their relative paths.
#[requires(true)]
#[ensures(true)]
fn copy_skills(source: &Path, destination: &Path) -> Result<()> {
    for relative in tree_files(source)? {
        let output = destination.join(&relative);
        std::fs::create_dir_all(output.parent().context("skill file has no parent")?)?;
        std::fs::copy(source.join(&relative), &output)
            .with_context(|| format!("copying skill file {}", relative.display()))?;
    }
    Ok(())
}

/// Manifest and connection dialect for the two basic plugin targets.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BasicTarget {
    Portable,
    Claude,
}

#[invariant(!name.is_empty())]
#[derive(Serialize)]
struct Author<'a> {
    name: &'a str,
}

#[invariant(!name.is_empty() && !version.is_empty() && !description.is_empty())]
#[derive(Serialize)]
struct PluginManifest<'a> {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    schema: Option<&'a str>,
    name: &'a str,
    version: &'a str,
    description: &'a str,
    author: Author<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    license: Option<&'a str>,
    #[serde(rename = "privacyPolicyUrl", skip_serializing_if = "Option::is_none")]
    privacy_policy_url: Option<&'a str>,
}

#[invariant(!transport.is_empty() && !url.is_empty())]
#[derive(Serialize)]
struct Server<'a> {
    #[serde(rename = "type")]
    transport: &'a str,
    url: &'a str,
}

#[invariant(servers.len() == 1)]
#[derive(Serialize)]
struct ServerFile<'a> {
    #[serde(rename = "$schema", skip_serializing_if = "Option::is_none")]
    schema: Option<&'a str>,
    #[serde(rename = "mcpServers")]
    servers: BTreeMap<&'a str, Server<'a>>,
}

#[invariant(!name.is_empty() && !source.is_empty())]
#[derive(Serialize)]
struct MarketplacePlugin<'a> {
    name: &'a str,
    source: &'a str,
}

#[invariant(!name.is_empty() && plugins.len() == 1)]
#[derive(Serialize)]
struct ClaudeMarketplace<'a> {
    name: &'a str,
    owner: Author<'a>,
    plugins: [MarketplacePlugin<'a>; 1],
}

#[invariant(!schema.is_empty() && !name.is_empty() && !description.is_empty() && !version.is_empty())]
#[derive(Serialize)]
struct RegistryRecord<'a> {
    #[serde(rename = "$schema")]
    schema: &'a str,
    name: &'a str,
    description: &'a str,
    version: &'a str,
    remotes: [Server<'a>; 1],
}

/// Write the distribution marketplace and the separate MCP registry record.
#[requires(true)]
#[ensures(true)]
fn write_distribution_metadata(output: &Path, release: &Release) -> Result<()> {
    let marketplace = new!(ClaudeMarketplace {
        name: &release.marketplace,
        owner: new!(Author {
            name: &release.publisher
        }),
        plugins: [new!(MarketplacePlugin {
            name: &release.name,
            source: "./packages/claude"
        })],
    });
    let registry = new!(RegistryRecord {
        schema: "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json",
        name: &release.registry_name,
        description: &release.description,
        version: &release.version,
        remotes: [new!(Server {
            transport: "streamable-http",
            url: &release.server_url
        })],
    });
    write_json(
        &output.join(".claude-plugin/marketplace.json"),
        &marketplace,
    )?;
    write_json(&output.join("server.json"), &registry)?;
    Ok(())
}

#[invariant(!name.is_empty() && !version.is_empty() && !display_name.is_empty() && !logo.is_empty() && !suggested_prompts.is_empty() && !description.is_empty())]
#[derive(Serialize)]
struct AntigravityManifest<'a> {
    name: &'a str,
    version: &'a str,
    #[serde(rename = "displayName")]
    display_name: &'a str,
    logo: &'a str,
    #[serde(rename = "suggestedPrompts")]
    suggested_prompts: &'a [String],
    description: &'a str,
    author: Author<'a>,
}

#[invariant(!server_url.is_empty())]
#[derive(Serialize)]
struct AntigravityServer<'a> {
    #[serde(rename = "serverUrl")]
    server_url: &'a str,
}

#[invariant(servers.len() == 1)]
#[derive(Serialize)]
struct AntigravityConnections<'a> {
    #[serde(rename = "mcpServers")]
    servers: BTreeMap<&'a str, AntigravityServer<'a>>,
}

#[invariant(!name.is_empty() && !version.is_empty() && !description.is_empty() && !skills.is_empty() && servers.len() == 1)]
#[derive(Serialize)]
struct KimiManifest<'a> {
    name: &'a str,
    version: &'a str,
    description: &'a str,
    skills: &'a str,
    #[serde(rename = "mcpServers")]
    servers: BTreeMap<&'a str, Server<'a>>,
}

#[invariant(!display_name.is_empty() && !short_description.is_empty() && !long_description.is_empty() && !developer_name.is_empty() && !category.is_empty() && !website_url.is_empty() && !privacy_url.is_empty() && !terms_url.is_empty() && !support_url.is_empty() && !prompts.is_empty() && !composer_icon.is_empty() && !logo.is_empty())]
#[derive(Serialize)]
struct OpenAiInterface<'a> {
    #[serde(rename = "displayName")]
    display_name: &'a str,
    #[serde(rename = "shortDescription")]
    short_description: &'a str,
    #[serde(rename = "longDescription")]
    long_description: &'a str,
    #[serde(rename = "developerName")]
    developer_name: &'a str,
    category: &'a str,
    capabilities: [&'a str; 1],
    #[serde(rename = "websiteURL")]
    website_url: &'a str,
    #[serde(rename = "privacyPolicyURL")]
    privacy_url: &'a str,
    #[serde(rename = "termsOfServiceURL")]
    terms_url: &'a str,
    #[serde(rename = "supportURL")]
    support_url: &'a str,
    #[serde(rename = "defaultPrompt")]
    prompts: &'a [String],
    #[serde(rename = "composerIcon")]
    composer_icon: &'a str,
    logo: &'a str,
}

#[invariant(!name.is_empty() && !version.is_empty() && !description.is_empty() && !license.is_empty() && !skills.is_empty() && !mcp_servers.is_empty())]
#[derive(Serialize)]
struct OpenAiManifest<'a> {
    name: &'a str,
    version: &'a str,
    description: &'a str,
    author: Author<'a>,
    license: &'a str,
    skills: &'a str,
    #[serde(rename = "mcpServers")]
    mcp_servers: &'a str,
    interface: OpenAiInterface<'a>,
    extensions: OpenAiReviewExtensions<'a>,
}

#[invariant(positive.len() == 5 && negative.len() == 3)]
#[derive(Serialize)]
struct OpenAiReviewCases<'a> {
    positive: &'a [ReviewCase],
    negative: &'a [ReviewCase],
}

#[invariant(test_cases.positive.len() == 5 && test_cases.negative.len() == 3)]
#[derive(Serialize)]
struct OpenAiReview<'a> {
    test_cases: OpenAiReviewCases<'a>,
}

#[invariant(review.test_cases.positive.len() == 5 && review.test_cases.negative.len() == 3)]
#[derive(Serialize)]
struct OpenAiReviewSettings<'a> {
    review: OpenAiReview<'a>,
}

#[invariant(openai.review.test_cases.positive.len() == 5 && openai.review.test_cases.negative.len() == 3)]
#[derive(Serialize)]
struct OpenAiReviewExtensions<'a> {
    #[serde(rename = "com.openai")]
    openai: OpenAiReviewSettings<'a>,
}

#[invariant(*kind == "none")]
#[derive(Serialize)]
struct OpenAiAuth<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
}

#[invariant(auth.kind == "none")]
#[derive(Serialize)]
struct OpenAiSettings<'a> {
    auth: OpenAiAuth<'a>,
}

#[invariant(openai.auth.kind == "none")]
#[derive(Serialize)]
struct OpenAiExtensions<'a> {
    #[serde(rename = "com.openai")]
    openai: OpenAiSettings<'a>,
}

#[invariant(!url.is_empty() && extensions.openai.auth.kind == "none")]
#[derive(Serialize)]
struct OpenAiServer<'a> {
    url: &'a str,
    extensions: OpenAiExtensions<'a>,
}

#[invariant(servers.len() == 1)]
#[derive(Serialize)]
struct OpenAiConnections<'a> {
    #[serde(rename = "mcpServers")]
    servers: BTreeMap<&'a str, OpenAiServer<'a>>,
}

/// Write the Codex-format submission metadata and one anonymous connection.
#[requires(!release.name.is_empty() && !release.server_url.is_empty())]
#[ensures(true)]
fn write_openai_metadata(output: &Path, release: &Release) -> Result<()> {
    let manifest = new!(OpenAiManifest {
        name: &release.name,
        version: &release.version,
        description: &release.description,
        author: new!(Author {
            name: &release.publisher,
        }),
        license: &release.license,
        skills: "./skills/",
        mcp_servers: "./.mcp.json",
        interface: new!(OpenAiInterface {
            display_name: &release.name,
            short_description: &release.short_description,
            long_description: &release.description,
            developer_name: &release.publisher,
            category: &release.category,
            capabilities: ["Read"],
            website_url: &release.website_url,
            privacy_url: &release.privacy_url,
            terms_url: &release.terms_url,
            support_url: &release.support_url,
            prompts: &release.starter_prompts,
            composer_icon: "./assets/icon.png",
            logo: "./assets/icon.png",
        }),
        extensions: new!(OpenAiReviewExtensions {
            openai: new!(OpenAiReviewSettings {
                review: new!(OpenAiReview {
                    test_cases: new!(OpenAiReviewCases {
                        positive: &release.positive_cases,
                        negative: &release.negative_cases
                    }),
                }),
            }),
        }),
    });
    let mut servers = BTreeMap::new();
    servers.insert(
        release.name.as_str(),
        new!(OpenAiServer {
            url: &release.server_url,
            extensions: new!(OpenAiExtensions {
                openai: new!(OpenAiSettings {
                    auth: new!(OpenAiAuth { kind: "none" }),
                }),
            }),
        }),
    );
    write_json(&output.join(".codex-plugin/plugin.json"), &manifest)?;
    write_json(
        &output.join(".mcp.json"),
        &new!(OpenAiConnections { servers }),
    )?;
    Ok(())
}

/// Write OpenAI interface and MCP dependency metadata for each skill.
#[requires(!release.name.is_empty() && !release.server_url.is_empty())]
#[ensures(true)]
fn write_openai_dependencies(output: &Path, release: &Release) -> Result<()> {
    let mut directories = BTreeSet::new();
    for entry in std::fs::read_dir(output.join("skills"))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            directories.insert(
                entry
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("skill directory is not UTF-8"))?,
            );
        }
    }
    let declared: BTreeSet<_> = release
        .skills
        .iter()
        .map(|skill| skill.directory.clone())
        .collect();
    ensure!(
        declared.len() == release.skills.len() && declared == directories,
        "skill metadata and directories differ"
    );
    for skill in &release.skills {
        let path = output
            .join("skills")
            .join(&skill.directory)
            .join("agents/openai.yaml");
        std::fs::create_dir_all(path.parent().context("skill metadata has no parent")?)?;
        let metadata = serde_json::json!({
            "interface": {"display_name": skill.display_name, "short_description": skill.short_description},
            "dependencies": {"tools": [{"type": "mcp", "value": release.name, "description": release.description, "transport": "streamable_http", "url": release.server_url}]}
        });
        write_json(&path, &metadata)?;
    }
    Ok(())
}

/// Write Antigravity's native manifest and server configuration.
#[requires(!release.name.is_empty() && !release.server_url.is_empty())]
#[ensures(true)]
fn write_antigravity_metadata(output: &Path, release: &Release) -> Result<()> {
    let manifest = new!(AntigravityManifest {
        name: &release.name,
        version: &release.version,
        display_name: &release.name,
        logo: "assets/logo.png",
        suggested_prompts: &release.starter_prompts,
        description: &release.description,
        author: new!(Author {
            name: &release.publisher,
        }),
    });
    let mut servers = BTreeMap::new();
    servers.insert(
        release.name.as_str(),
        new!(AntigravityServer {
            server_url: &release.server_url,
        }),
    );
    write_json(&output.join("plugin.json"), &manifest)?;
    write_json(
        &output.join("mcp_config.json"),
        &new!(AntigravityConnections { servers }),
    )?;
    Ok(())
}

/// Write Kimi's native manifest with its embedded server configuration.
#[requires(!release.name.is_empty() && !release.server_url.is_empty())]
#[ensures(true)]
fn write_kimi_metadata(output: &Path, release: &Release) -> Result<()> {
    let mut servers = BTreeMap::new();
    servers.insert(
        release.name.as_str(),
        new!(Server {
            transport: "http",
            url: &release.server_url,
        }),
    );
    write_json(
        &output.join("kimi.plugin.json"),
        &new!(KimiManifest {
            name: &release.name,
            version: &release.version,
            description: &release.description,
            skills: "./skills/",
            servers,
        }),
    )
}

/// Write the native manifest and MCP connection for a basic target.
#[requires(!release.name.is_empty() && !release.server_url.is_empty())]
#[ensures(true)]
fn write_basic_metadata(output: &Path, release: &Release, target: BasicTarget) -> Result<()> {
    let portable = target == BasicTarget::Portable;
    let manifest_path = if portable {
        "plugin.json"
    } else {
        ".claude-plugin/plugin.json"
    };
    let connection_path = if portable { "mcp.json" } else { ".mcp.json" };
    let manifest = new!(PluginManifest {
        schema: portable.then_some("https://agent-plugins.org/schemas/1.0.0/plugin.schema.json"),
        name: &release.name,
        version: &release.version,
        description: &release.description,
        author: new!(Author {
            name: &release.publisher,
        }),
        license: (!portable).then_some(&release.license),
        privacy_policy_url: (!portable).then_some(&release.privacy_url),
    });
    let mut servers = BTreeMap::new();
    servers.insert(
        release.name.as_str(),
        new!(Server {
            transport: if portable { "streamable-http" } else { "http" },
            url: &release.server_url,
        }),
    );
    let connection = new!(ServerFile {
        schema: portable.then_some("https://agent-plugins.org/schemas/1.0.0/mcp.schema.json"),
        servers,
    });
    write_json(&output.join(manifest_path), &manifest)?;
    write_json(&output.join(connection_path), &connection)?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("metadata file has no parent")?;
    std::fs::create_dir_all(parent)?;
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    std::fs::write(path, bytes)?;
    Ok(())
}

/// Assemble the package directories from the checked-in source files.
/// Archive generation and release validation are separate steps.
#[requires(!release.name.is_empty() && !release.server_url.is_empty())]
#[ensures(true)]
fn assemble_tree(repository: &Path, output: &Path, release: &Release) -> Result<()> {
    std::fs::create_dir_all(output)?;
    ensure!(
        std::fs::read_dir(output)?.next().is_none(),
        "output directory is not empty"
    );
    let commit = std::process::Command::new("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(repository)
        .output()
        .context("reading source commit")?;
    ensure!(
        commit.status.success(),
        "git could not determine the source commit"
    );
    let commit = String::from_utf8(commit.stdout).context("source commit is not UTF-8")?;
    std::fs::write(output.join("SOURCE_COMMIT"), commit)?;
    let source = repository.join("apps/jbotci-server/resources/skills");
    let icon = repository.join("crates/jbotci-ui/assets/icons/jbotci-icon-512.png");
    let license = package_license(
        &std::fs::read_to_string(repository.join("LICENSE.md"))?,
        release,
    )?;
    let claude = output.join("packages/claude");
    let openai = output.join("packages/openai");
    let agy = output.join("packages/agy");
    let kimi = output.join("packages/kimi");
    let readme_template = std::fs::read_to_string(repository.join("plugins/templates/README.md"))?;
    let readme = readme_template
        .replace("{{name}}", &release.name)
        .replace("{{description}}", &release.description)
        .replace("{{server_url}}", &release.server_url);
    for package in [
        output,
        claude.as_path(),
        openai.as_path(),
        agy.as_path(),
        kimi.as_path(),
    ] {
        std::fs::create_dir_all(package)?;
        copy_skills(&source, &package.join("skills"))?;
        std::fs::write(package.join("LICENSE.md"), &license)?;
        std::fs::write(package.join("README.md"), &readme)?;
    }
    write_basic_metadata(output, release, BasicTarget::Portable)?;
    write_basic_metadata(&claude, release, BasicTarget::Claude)?;
    write_openai_metadata(&openai, release)?;
    write_openai_dependencies(&openai, release)?;
    write_antigravity_metadata(&agy, release)?;
    write_kimi_metadata(&kimi, release)?;
    write_distribution_metadata(output, release)?;
    for path in [
        output.join("assets/icon.png"),
        claude.join(".claude-plugin/icon.png"),
        openai.join("assets/icon.png"),
    ] {
        std::fs::create_dir_all(path.parent().expect("icon path has parent"))?;
        std::fs::copy(&icon, path)?;
    }
    std::fs::create_dir_all(agy.join("assets"))?;
    std::fs::copy(
        repository.join("plugins/assets/logo-margin.png"),
        agy.join("assets/logo.png"),
    )?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn archive_files(root: &Path, entries: &[&str]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in entries {
        let path = root.join(entry);
        ensure!(path.exists(), "archive input missing: {}", path.display());
        for item in walkdir::WalkDir::new(path) {
            let item = item?;
            if item.file_type().is_file() {
                files.push(item.path().strip_prefix(root)?.to_path_buf());
            }
        }
    }
    files.sort();
    Ok(files)
}

const PORTABLE_FILES: &[&str] = &[
    "plugin.json",
    "mcp.json",
    "skills",
    "README.md",
    "LICENSE.md",
    "assets",
    "SOURCE_COMMIT",
];
const OPENAI_FILES: &[&str] = &[
    ".codex-plugin",
    ".mcp.json",
    "skills",
    "README.md",
    "LICENSE.md",
    "assets",
];

#[requires(true)]
#[ensures(true)]
fn write_zip(root: &Path, files: &[PathBuf], output: &Path) -> Result<()> {
    let mut archive = zip::ZipWriter::new(std::fs::File::create(output)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for relative in files {
        let name = relative.to_str().context("archive path is not UTF-8")?;
        archive.start_file(name.replace('\\', "/"), options)?;
        std::io::copy(&mut std::fs::File::open(root.join(relative))?, &mut archive)?;
    }
    archive.finish()?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn write_tar_gz(root: &Path, files: &[PathBuf], output: &Path) -> Result<()> {
    let gzip = flate2::GzBuilder::new().mtime(0).write(
        std::fs::File::create(output)?,
        flate2::Compression::default(),
    );
    let mut archive = tar::Builder::new(gzip);
    for relative in files {
        let mut input = std::fs::File::open(root.join(relative))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(input.metadata()?.len());
        header.set_mode(0o644);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_cksum();
        archive.append_data(&mut header, relative, &mut input)?;
    }
    archive.into_inner()?.finish()?;
    Ok(())
}

/// Create the portable archives and the OpenAI submission ZIP from an assembled tree.
#[requires(true)]
#[ensures(true)]
fn archive_packages(output: &Path) -> Result<()> {
    let portable = archive_files(output, PORTABLE_FILES)?;
    let openai_root = output.join("packages/openai");
    let openai = archive_files(&openai_root, OPENAI_FILES)?;
    let artifacts = output.join("artifacts");
    std::fs::create_dir_all(&artifacts)?;
    write_zip(output, &portable, &artifacts.join("jbotci-portable.zip"))?;
    write_tar_gz(output, &portable, &artifacts.join("jbotci-portable.tar.gz"))?;
    write_zip(&openai_root, &openai, &artifacts.join("jbotci-openai.zip"))?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn tree_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(root) {
        let entry = entry?;
        if entry.file_type().is_file() {
            files.push(entry.path().strip_prefix(root)?.to_path_buf());
        }
    }
    files.sort();
    Ok(files)
}

/// Compare complete output inventories and bytes, including archives.
#[requires(true)]
#[ensures(true)]
fn compare_trees(expected: &Path, actual: &Path) -> Result<()> {
    let files = tree_files(expected)?;
    ensure!(files == tree_files(actual)?, "package inventories differ");
    for relative in files {
        ensure!(
            std::fs::read(expected.join(&relative))? == std::fs::read(actual.join(&relative))?,
            "package file differs: {}",
            relative.display()
        );
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn validate_zip(archive_path: &Path, source: &Path, expected: &[PathBuf]) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(archive_path)?)?;
    let mut found = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let relative = PathBuf::from(entry.name()?.as_ref());
        ensure!(
            expected.contains(&relative),
            "unexpected ZIP entry: {}",
            relative.display()
        );
        let mut content = Vec::new();
        entry.read_to_end(&mut content)?;
        ensure!(
            content == std::fs::read(source.join(&relative))?,
            "ZIP content differs: {}",
            relative.display()
        );
        found.push(relative);
    }
    found.sort();
    ensure!(found == expected, "ZIP inventory differs");
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn validate_tar(archive_path: &Path, source: &Path, expected: &[PathBuf]) -> Result<()> {
    let gzip = flate2::read::GzDecoder::new(std::fs::File::open(archive_path)?);
    let mut archive = tar::Archive::new(gzip);
    let mut found = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let relative = entry.path()?.into_owned();
        ensure!(
            expected.contains(&relative),
            "unexpected tar entry: {}",
            relative.display()
        );
        let mut content = Vec::new();
        entry.read_to_end(&mut content)?;
        ensure!(
            content == std::fs::read(source.join(&relative))?,
            "tar content differs: {}",
            relative.display()
        );
        found.push(relative);
    }
    found.sort();
    ensure!(found == expected, "tar inventory differs");
    Ok(())
}

/// Check each archive against its source tree and the explicit archive allowlist.
#[requires(true)]
#[ensures(true)]
fn validate_archives(output: &Path) -> Result<()> {
    let portable = archive_files(output, PORTABLE_FILES)?;
    let openai_root = output.join("packages/openai");
    let openai = archive_files(&openai_root, OPENAI_FILES)?;
    validate_zip(
        &output.join("artifacts/jbotci-portable.zip"),
        output,
        &portable,
    )?;
    validate_tar(
        &output.join("artifacts/jbotci-portable.tar.gz"),
        output,
        &portable,
    )?;
    validate_zip(
        &output.join("artifacts/jbotci-openai.zip"),
        &openai_root,
        &openai,
    )?;
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn validate_skill_links(repository: &Path, package: &Path) -> Result<()> {
    let source = repository.join("apps/jbotci-server/resources/skills");
    let packaged = package.join("skills");
    let mut pending = vec![
        PathBuf::from("lojban/SKILL.md"),
        PathBuf::from("gismu-making/SKILL.md"),
    ];
    let mut visited = BTreeSet::new();
    while let Some(relative) = pending.pop() {
        if !visited.insert(relative.clone()) {
            continue;
        }
        let original = std::fs::read(source.join(&relative))?;
        ensure!(
            original == std::fs::read(packaged.join(&relative))?,
            "skill file differs: {}",
            relative.display()
        );
        let text = std::str::from_utf8(&original)?;
        for event in pulldown_cmark::Parser::new(text) {
            if let pulldown_cmark::Event::Start(pulldown_cmark::Tag::Link { dest_url, .. }) = event
            {
                let destination = dest_url.as_ref();
                if destination.starts_with("https://")
                    || destination.starts_with("http://")
                    || destination.starts_with('#')
                    || destination.starts_with("mailto:")
                {
                    continue;
                }
                let linked = relative
                    .parent()
                    .context("skill link has no parent")?
                    .join(destination);
                ensure!(
                    source.join(&linked).is_file(),
                    "missing linked skill file: {}",
                    linked.display()
                );
                pending.push(linked);
            }
        }
    }
    Ok(())
}

/// Verify the exact assembled inventory and all bundled Markdown links.
#[requires(true)]
#[ensures(true)]
fn validate_package_files(repository: &Path, output: &Path, release: &Release) -> Result<()> {
    let license = package_license(
        &std::fs::read_to_string(repository.join("LICENSE.md"))?,
        release,
    )?;
    let skill_files = tree_files(&repository.join("apps/jbotci-server/resources/skills"))?;
    let mut expected = vec![
        PathBuf::from("plugin.json"),
        PathBuf::from("mcp.json"),
        PathBuf::from("README.md"),
        PathBuf::from("LICENSE.md"),
        PathBuf::from("SOURCE_COMMIT"),
        PathBuf::from("assets/icon.png"),
        PathBuf::from(".claude-plugin/marketplace.json"),
        PathBuf::from("server.json"),
        PathBuf::from("artifacts/jbotci-portable.zip"),
        PathBuf::from("artifacts/jbotci-portable.tar.gz"),
        PathBuf::from("artifacts/jbotci-openai.zip"),
    ];
    for package in [
        "",
        "packages/claude",
        "packages/openai",
        "packages/agy",
        "packages/kimi",
    ] {
        let base = Path::new(package);
        for skill in &skill_files {
            let packaged = base.join("skills").join(skill);
            expected.push(packaged.clone());
            ensure!(
                std::fs::read(output.join(&packaged))?
                    == std::fs::read(
                        repository
                            .join("apps/jbotci-server/resources/skills")
                            .join(skill)
                    )?,
                "package skill differs: {}",
                packaged.display()
            );
        }
        if !package.is_empty() {
            expected.push(base.join("README.md"));
            expected.push(base.join("LICENSE.md"));
        }
        validate_skill_links(repository, &output.join(base))?;
        ensure!(
            std::fs::read_to_string(output.join(base).join("LICENSE.md"))? == license,
            "package license differs"
        );
    }
    for path in [
        "packages/claude/.claude-plugin/icon.png",
        "packages/claude/.claude-plugin/plugin.json",
        "packages/claude/.mcp.json",
        "packages/openai/.codex-plugin/plugin.json",
        "packages/openai/.mcp.json",
        "packages/openai/assets/icon.png",
        "packages/agy/plugin.json",
        "packages/agy/mcp_config.json",
        "packages/agy/assets/logo.png",
        "packages/kimi/kimi.plugin.json",
    ] {
        expected.push(PathBuf::from(path));
    }
    for skill in &release.skills {
        expected.push(
            PathBuf::from("packages/openai/skills")
                .join(&skill.directory)
                .join("agents/openai.yaml"),
        );
    }
    expected.sort();
    ensure!(
        expected == tree_files(output)?,
        "package inventory differs from the expected layout"
    );
    let icon = std::fs::read(repository.join("crates/jbotci-ui/assets/icons/jbotci-icon-512.png"))?;
    for path in [
        "assets/icon.png",
        "packages/claude/.claude-plugin/icon.png",
        "packages/openai/assets/icon.png",
    ] {
        ensure!(
            std::fs::read(output.join(path))? == icon,
            "package icon differs: {path}"
        );
    }
    ensure!(
        std::fs::read(output.join("packages/agy/assets/logo.png"))?
            == std::fs::read(repository.join("plugins/assets/logo-margin.png"))?,
        "Antigravity logo differs"
    );
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn read_json(path: &Path) -> Result<serde_json::Value> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

/// Verify host identities, addresses and transport details independently of the writers.
#[requires(true)]
#[ensures(true)]
fn validate_metadata(output: &Path, release: &Release) -> Result<()> {
    for path in [
        "plugin.json",
        "packages/claude/.claude-plugin/plugin.json",
        "packages/openai/.codex-plugin/plugin.json",
        "packages/agy/plugin.json",
        "packages/kimi/kimi.plugin.json",
    ] {
        let manifest = read_json(&output.join(path))?;
        ensure!(
            manifest["name"] == release.name
                && manifest["version"] == release.version
                && manifest["description"] == release.description,
            "identity differs: {path}"
        );
        if path != "packages/kimi/kimi.plugin.json" {
            ensure!(
                manifest["author"]["name"] == release.publisher,
                "publisher differs: {path}"
            );
        }
    }
    let portable = read_json(&output.join("mcp.json"))?;
    let servers = portable["mcpServers"]
        .as_object()
        .context("portable servers missing")?;
    ensure!(
        servers.len() == 1
            && servers.get(&release.name)
                == Some(&serde_json::json!({"type":"streamable-http", "url":release.server_url})),
        "portable connection differs"
    );
    let claude = read_json(&output.join("packages/claude/.mcp.json"))?;
    let servers = claude["mcpServers"]
        .as_object()
        .context("Claude servers missing")?;
    ensure!(
        servers.len() == 1
            && servers.get(&release.name)
                == Some(&serde_json::json!({"type":"http", "url":release.server_url})),
        "Claude connection differs"
    );
    let agy = read_json(&output.join("packages/agy/mcp_config.json"))?;
    let servers = agy["mcpServers"]
        .as_object()
        .context("Antigravity servers missing")?;
    ensure!(
        servers.len() == 1
            && servers.get(&release.name)
                == Some(&serde_json::json!({"serverUrl":release.server_url})),
        "Antigravity connection differs"
    );
    let kimi = read_json(&output.join("packages/kimi/kimi.plugin.json"))?;
    ensure!(kimi["skills"] == "./skills/", "Kimi skills path differs");
    let servers = kimi["mcpServers"]
        .as_object()
        .context("Kimi servers missing")?;
    ensure!(
        servers.len() == 1
            && servers.get(&release.name)
                == Some(&serde_json::json!({"type":"http", "url":release.server_url})),
        "Kimi connection differs"
    );
    let openai = read_json(&output.join("packages/openai/.mcp.json"))?;
    let servers = openai["mcpServers"]
        .as_object()
        .context("OpenAI servers missing")?;
    ensure!(
        servers.len() == 1
            && servers.get(&release.name)
                == Some(
                    &serde_json::json!({"url":release.server_url, "extensions":{"com.openai":{"auth":{"type":"none"}}}})
                ),
        "OpenAI connection differs"
    );
    let manifest = read_json(&output.join("packages/openai/.codex-plugin/plugin.json"))?;
    let interface = &manifest["interface"];
    ensure!(
        manifest["extensions"]["com.openai"]["review"]["test_cases"]["positive"]
            == serde_json::to_value(&release.positive_cases)?
            && manifest["extensions"]["com.openai"]["review"]["test_cases"]["negative"]
                == serde_json::to_value(&release.negative_cases)?,
        "OpenAI review cases differ"
    );
    ensure!(
        interface["developerName"] == release.publisher
            && interface["websiteURL"] == release.website_url
            && interface["privacyPolicyURL"] == release.privacy_url
            && interface["termsOfServiceURL"] == release.terms_url
            && interface["supportURL"] == release.support_url,
        "OpenAI interface metadata differs"
    );
    ensure!(
        interface["displayName"] == release.name
            && interface["shortDescription"] == release.short_description
            && interface["longDescription"] == release.description
            && interface["category"] == release.category
            && interface["capabilities"] == serde_json::json!(["Read"])
            && interface["defaultPrompt"] == serde_json::json!(release.starter_prompts)
            && interface["composerIcon"] == "./assets/icon.png"
            && interface["logo"] == "./assets/icon.png",
        "OpenAI interface presentation differs"
    );
    let claude_manifest = read_json(&output.join("packages/claude/.claude-plugin/plugin.json"))?;
    ensure!(
        claude_manifest["privacyPolicyUrl"] == release.privacy_url
            && claude_manifest["license"] == release.license,
        "Claude manifest differs"
    );
    let agy_manifest = read_json(&output.join("packages/agy/plugin.json"))?;
    ensure!(
        agy_manifest["logo"] == "assets/logo.png"
            && agy_manifest["suggestedPrompts"] == serde_json::json!(release.starter_prompts),
        "Antigravity manifest differs"
    );
    for skill in &release.skills {
        let metadata = read_json(
            &output
                .join("packages/openai/skills")
                .join(&skill.directory)
                .join("agents/openai.yaml"),
        )?;
        ensure!(
            metadata["interface"]["display_name"] == skill.display_name
                && metadata["interface"]["short_description"] == skill.short_description
                && metadata["dependencies"]["tools"]
                    == serde_json::json!([{"type":"mcp", "value":release.name, "description":release.description, "transport":"streamable_http", "url":release.server_url}]),
            "OpenAI skill metadata differs: {}",
            skill.directory
        );
    }
    let marketplace = read_json(&output.join(".claude-plugin/marketplace.json"))?;
    ensure!(
        marketplace["name"] == release.marketplace
            && marketplace["owner"]["name"] == release.publisher
            && marketplace["plugins"]
                == serde_json::json!([{"name":release.name,"source":"./packages/claude"}]),
        "Claude marketplace differs"
    );
    let registry = read_json(&output.join("server.json"))?;
    ensure!(
        registry["name"] == release.registry_name
            && registry["version"] == release.version
            && registry["remotes"]
                == serde_json::json!([{"type":"streamable-http","url":release.server_url}]),
        "registry metadata differs"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replaces_exactly_one_license_copyright_line() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let release = read_release(&root.join("plugins/release.toml")).unwrap();
        let source = "License\nCopyright © 2026 Someone <old@example.org>\nText\n";
        assert_eq!(
            package_license(source, &release).unwrap(),
            format!(
                "License\nCopyright © 2026 {} <{}>\nText\n",
                release.publisher, release.email
            )
        );
        assert!(package_license("License\n", &release).is_err());
        assert!(package_license(&format!("{source}Copyright © 2025 Another\n"), &release).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn archives_are_reproducible_and_portable_archive_excludes_other_packages() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let release = read_release(&root.join("plugins/release.toml")).unwrap();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        for directory in [first.path(), second.path()] {
            assemble_tree(root, directory, &release).unwrap();
            archive_packages(directory).unwrap();
            validate_archives(directory).unwrap();
        }
        compare_trees(first.path(), second.path()).unwrap();
        for name in [
            "jbotci-portable.zip",
            "jbotci-portable.tar.gz",
            "jbotci-openai.zip",
        ] {
            assert_eq!(
                std::fs::read(first.path().join("artifacts").join(name)).unwrap(),
                std::fs::read(second.path().join("artifacts").join(name)).unwrap(),
                "{name}"
            );
        }
        let file = std::fs::File::open(first.path().join("artifacts/jbotci-portable.zip")).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names = (0..archive.len())
            .map(|index| {
                archive
                    .by_index(index)
                    .unwrap()
                    .name()
                    .unwrap()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert!(names.contains(&"plugin.json".to_owned()));
        assert!(names.contains(&"skills/lojban/references/checks.md".to_owned()));
        assert!(names.iter().all(|name| !name.starts_with("packages/")
            && !name.starts_with(".claude-plugin/")
            && !name.contains("agents/openai.yaml")));
        let file = std::fs::File::open(first.path().join("artifacts/jbotci-openai.zip")).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert!(archive.by_name(".mcp.json").is_ok());
        assert!(archive.by_name("skills/lojban/agents/openai.yaml").is_ok());
        assert!(
            archive
                .by_name("skills/gismu-making/agents/openai.yaml")
                .is_ok()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_requested_package_mutations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let release = read_release(&root.join("plugins/release.toml")).unwrap();
        let expected = tempfile::tempdir().unwrap();
        assemble_tree(root, expected.path(), &release).unwrap();
        archive_packages(expected.path()).unwrap();
        for mutation in 0..8 {
            let actual = tempfile::tempdir().unwrap();
            assemble_tree(root, actual.path(), &release).unwrap();
            archive_packages(actual.path()).unwrap();
            match mutation {
                0 => std::fs::remove_file(actual.path().join("skills/lojban/references/checks.md"))
                    .unwrap(),
                1 => std::fs::remove_file(
                    actual
                        .path()
                        .join("packages/claude/skills/gismu-making/references/presets.md"),
                )
                .unwrap(),
                2 => std::fs::rename(
                    actual.path().join("packages/openai/.mcp.json"),
                    actual
                        .path()
                        .join("packages/openai/skills/lojban/.mcp.json"),
                )
                .unwrap(),
                3 => {
                    let path = actual.path().join("mcp.json");
                    let mut json: serde_json::Value =
                        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                    json["mcpServers"][&release.name]["extensions"] =
                        serde_json::json!({"com.openai": {"auth": {"type": "none"}}});
                    std::fs::write(path, serde_json::to_vec(&json).unwrap()).unwrap();
                }
                4 => {
                    let path = actual
                        .path()
                        .join("packages/openai/skills/lojban/agents/openai.yaml");
                    let text = std::fs::read_to_string(&path)
                        .unwrap()
                        .replace("streamable_http", "sse");
                    std::fs::write(path, text).unwrap();
                }
                5..=7 => {
                    let path = actual
                        .path()
                        .join("packages/openai/skills/lojban/agents/openai.yaml");
                    let mut json = read_json(&path).unwrap();
                    match mutation {
                        5 => {
                            json.as_object_mut().unwrap().remove("interface");
                        }
                        6 => json["interface"]["display_name"] = serde_json::json!(""),
                        7 => json["interface"]["short_description"] = serde_json::json!(""),
                        _ => unreachable!(),
                    }
                    std::fs::write(path, serde_json::to_vec(&json).unwrap()).unwrap();
                }
                _ => unreachable!(),
            }
            assert!(
                compare_trees(expected.path(), actual.path()).is_err(),
                "mutation {mutation}"
            );
            if mutation < 3 {
                assert!(
                    validate_package_files(root, actual.path(), &release).is_err(),
                    "mutation {mutation}"
                );
            } else {
                assert!(
                    validate_metadata(actual.path(), &release).is_err(),
                    "mutation {mutation}"
                );
            }
        }
    }
}
