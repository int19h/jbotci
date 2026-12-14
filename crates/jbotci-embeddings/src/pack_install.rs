//! Native pack publication. The catalog is the switch between complete slots.

use super::*;

#[invariant(::Primary => true)]
#[invariant(::Alternate => true)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PackSlot {
    Primary,
    Alternate,
}

impl PackSlot {
    #[requires(true)]
    #[ensures(true)]
    fn other(self) -> Self {
        match self {
            Self::Primary => Self::Alternate,
            Self::Alternate => Self::Primary,
        }
    }

    #[requires(!model_key.is_empty())]
    #[ensures(true)]
    fn root(self, index: &Path, model_key: &str, pack_id: &str) -> PathBuf {
        let packs = model_packs_root(index, model_key);
        match self {
            Self::Primary => packs.join(pack_id),
            Self::Alternate => packs.join(format!("{pack_id}.alt")),
        }
    }
}

#[invariant(::Reuse => true)]
#[invariant(::Build => true)]
#[invariant(::Rebuild => true)]
#[invariant(::Download => true)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PackWork {
    Reuse,
    Build,
    Rebuild,
    Download,
}

impl PackWork {
    #[requires(!model_key.is_empty())]
    #[ensures(true)]
    fn path(self, index: &Path, model_key: &str, pack_id: &str) -> PathBuf {
        let name = match self {
            Self::Reuse | Self::Build | Self::Rebuild => format!("{pack_id}.tmp"),
            Self::Download => format!("{pack_id}.downloadInProgress"),
        };
        model_packs_root(index, model_key).join(name)
    }
}

#[invariant(::Current { .. } => true)]
#[invariant(::Seed { .. } => true)]
#[derive(Clone, Copy)]
pub(super) enum InstallPackReader<'a> {
    Current {
        identity: Option<&'a NativeCorpusIdentity>,
        row_source: Option<&'a NativeReuseSource>,
    },
    Seed {
        adopt_legacy_pack: bool,
    },
}

impl InstallPackReader<'_> {
    #[requires(path.parent().is_some() && spec.dimensions > 0)]
    #[ensures(true)]
    fn accepts(
        self,
        index: &Path,
        path: &Path,
        spec: &EmbeddingModelSpec,
        pack_id: &str,
    ) -> Result<bool, EmbeddingError> {
        match self {
            Self::Current { identity, .. } => {
                Ok(read_validated_cached_pack(path, spec, pack_id, identity)?.is_some())
            }
            Self::Seed { adopt_legacy_pack } => {
                let Some(source) =
                    read_cached_native_reuse_pack(index, path, spec, pack_id, adopt_legacy_pack)?
                else {
                    return Ok(false);
                };
                let manifest = source.into_data().manifest;
                validate_pack_files(path.parent().expect("manifest has a parent"), &manifest)?;
                Ok(true)
            }
        }
    }

    #[requires(spec.dimensions > 0)]
    #[ensures(true)]
    pub(super) fn require_staged_pack(
        self,
        index: &Path,
        directory: &Path,
        spec: &EmbeddingModelSpec,
        pack_id: &str,
    ) -> Result<(), EmbeddingError> {
        if self.accepts(index, &directory.join("manifest.json"), spec, pack_id)? {
            Ok(())
        } else {
            Err(EmbeddingError::MissingCompatiblePack {
                model_key: spec.model_key.clone(),
            })
        }
    }
}

#[invariant(catalog.schema_version == INDEX_SCHEMA_VERSION)]
pub(super) struct PackInstall {
    pub(super) catalog: EmbeddingCatalog,
    pub(super) reusable: Option<PathBuf>,
    pub(super) target: PathBuf,
    pub(super) work: PathBuf,
    pub(super) stale: Option<PathBuf>,
    pub(super) retire: Option<PathBuf>,
}

#[invariant(catalog.schema_version == INDEX_SCHEMA_VERSION)]
pub(super) struct ProjectedSeed<'a> {
    pub(super) catalog: EmbeddingCatalog,
    pub(super) target: PathBuf,
    pub(super) source: &'a NativeReuseSource,
}

#[requires(!spec.model_key.is_empty() && spec.dimensions > 0)]
#[ensures(!force || ret.as_ref().is_ok_and(|plan| plan.reusable.is_none()) || ret.is_err())]
pub(super) fn plan_install(
    index: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    identity: Option<&NativeCorpusIdentity>,
    force: bool,
    workspace: PackWork,
    inputs: &PackFileInventory,
) -> Result<PackInstall, EmbeddingError> {
    plan_install_with_reader(
        index,
        spec,
        pack_id,
        force,
        workspace,
        inputs,
        InstallPackReader::Current {
            identity,
            row_source: None,
        },
    )
}

#[requires(!spec.model_key.is_empty() && spec.dimensions > 0)]
#[ensures(!force || ret.as_ref().is_ok_and(|plan| plan.reusable.is_none()) || ret.is_err())]
pub(super) fn plan_install_with_reader(
    index: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    force: bool,
    workspace: PackWork,
    inputs: &PackFileInventory,
    reader: InstallPackReader<'_>,
) -> Result<PackInstall, EmbeddingError> {
    plan_install_from_selection(index, spec, pack_id, force, workspace, inputs, reader, None)
}

#[requires(!spec.model_key.is_empty() && spec.dimensions > 0)]
#[ensures(true)]
pub(super) fn plan_install_after_seed(
    index: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    force: bool,
    inputs: &PackFileInventory,
    reader: InstallPackReader<'_>,
    seed: &ProjectedSeed<'_>,
) -> Result<PackInstall, EmbeddingError> {
    plan_install_from_selection(
        index,
        spec,
        pack_id,
        force,
        PackWork::Rebuild,
        inputs,
        reader,
        Some(seed),
    )
}

#[requires(!spec.model_key.is_empty() && spec.dimensions > 0)]
#[requires(seed.is_none() || workspace == PackWork::Rebuild)]
#[ensures(!force || ret.as_ref().is_ok_and(|plan| plan.reusable.is_none()) || ret.is_err())]
#[allow(clippy::too_many_arguments)]
fn plan_install_from_selection(
    index: &Path,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    force: bool,
    workspace: PackWork,
    inputs: &PackFileInventory,
    reader: InstallPackReader<'_>,
    seed: Option<&ProjectedSeed<'_>>,
) -> Result<PackInstall, EmbeddingError> {
    let catalog = match seed {
        Some(seed) => seed.catalog.clone(),
        None => read_index_catalog(index)?,
    };
    let seeded_manifest = seed.map(|seed| seed.target.join("manifest.json"));
    let mut retained = inputs.clone();
    let mut selected_files = PackFileInventory::default();
    let mut selected = None;
    let catalog_file = catalog_path(index)?;
    for entry in &catalog.models {
        let manifest = catalog_manifest_path(index, entry)?;
        if entry.model_key != spec.model_key {
            retained.protect_manifest(&manifest)?;
            continue;
        }
        if selected.is_some() {
            return Err(EmbeddingError::InvalidIndex {
                message: format!("catalog contains multiple entries for `{}`", spec.model_key),
            });
        }
        if let Some(seed) = seed.filter(|_| Some(&manifest) == seeded_manifest.as_ref()) {
            selected_files.protect(&manifest)?;
            selected_files.protect_pack_data(&manifest, &seed.source.manifest.corpora)?;
        } else {
            selected_files.protect_manifest(&manifest)?;
        }
        selected = Some((entry, manifest));
    }
    let selected_slot = selected.as_ref().and_then(|(entry, path)| {
        [PackSlot::Primary, PackSlot::Alternate]
            .into_iter()
            .find(|slot| {
                slot.root(index, &spec.model_key, &entry.latest_pack_id)
                    .join("manifest.json")
                    == *path
            })
    });
    let primary = PackSlot::Primary.root(index, &spec.model_key, pack_id);
    let alternate = PackSlot::Alternate.root(index, &spec.model_key, pack_id);
    let mut reusable = None;
    if !force {
        let mut candidates = vec![
            primary.join("manifest.json"),
            alternate.join("manifest.json"),
        ];
        if let Some((entry, manifest)) = &selected {
            if entry.latest_pack_id == pack_id {
                candidates = vec![manifest.clone()];
            } else if Some(manifest) != seeded_manifest.as_ref() {
                require_index_file(manifest, "embedding pack manifest")?;
                // A different ID stays on disk. Its data files remain protected,
                // and the installer checks the hash of each file that it reuses.
                read_identified_pack_manifest(
                    manifest,
                    &spec.model_key,
                    &entry.latest_pack_id,
                    read_cached_pack_manifest,
                )?;
            }
        }
        for manifest in candidates {
            for entry in catalog
                .models
                .iter()
                .filter(|entry| entry.model_key != spec.model_key)
            {
                if pack_inventory::same_root(&manifest, &catalog_manifest_path(index, entry)?)? {
                    return Err(EmbeddingError::InvalidIndex {
                        message: format!(
                            "embedding catalog and destination pack identity differ at `{}`",
                            manifest.display()
                        ),
                    });
                }
            }
            if let Some(seed) = seed.filter(|_| Some(&manifest) == seeded_manifest.as_ref()) {
                // The seed reader already accepted the files that placement will install.
                let pack = &seed.source.manifest;
                if let InstallPackReader::Current { identity, .. } = reader
                    && !requires_row_reuse(pack, spec)
                {
                    validate_current_pack_identity(pack, spec, pack_id, identity)?;
                }
                break;
            }
            // A build can use the rows of its validated source even if search
            // cannot use that pack directly.
            if let InstallPackReader::Current {
                row_source: Some(source),
                ..
            } = reader
            {
                let pack = &source.manifest;
                let adopt_legacy_pack =
                    native_reuse_validation(pack, true)? == NativePackValidation::LegacyRows;
                if requires_row_reuse(pack, spec)
                    && pack_inventory::same_root(index, &source.index_root)?
                    && pack_inventory::same_root(&manifest, &source.pack_dir.join("manifest.json"))?
                {
                    let _ = read_cached_native_reuse_pack(
                        index,
                        &manifest,
                        spec,
                        pack_id,
                        adopt_legacy_pack,
                    )?;
                    break;
                }
            }
            if reader.accepts(index, &manifest, spec, pack_id)? {
                reusable = manifest.parent().map(Path::to_path_buf);
                break;
            }
            if manifest.symlink_metadata().is_ok() {
                break;
            }
        }
    }
    let installing = match workspace {
        PackWork::Reuse => false,
        PackWork::Build => reusable.is_none(),
        PackWork::Rebuild | PackWork::Download => true,
    };
    let work = workspace.path(index, &spec.model_key, pack_id);
    if !installing && reusable.is_none() {
        return Ok(new!(PackInstall {
            catalog,
            reusable,
            target: primary,
            work,
            stale: None,
            retire: None,
        }));
    }
    let target = if !installing || selected_files.overlap(&primary)?.is_none() {
        primary
    } else {
        selected_files.refuse_overlap(&alternate)?;
        alternate
    };
    let stale = selected
        .as_ref()
        .zip(selected_slot)
        .map(|((entry, _), slot)| {
            slot.other()
                .root(index, &spec.model_key, &entry.latest_pack_id)
        });
    let retire = selected
        .as_ref()
        .filter(|(entry, path)| {
            installing
                && entry.latest_pack_id == pack_id
                && selected_slot.is_some()
                && path.parent() != Some(target.as_path())
        })
        .and_then(|(_, path)| path.parent().map(Path::to_path_buf));

    let mut before_switch = retained.clone();
    before_switch.extend(&selected_files);
    if !installing && let Some(root) = &reusable {
        before_switch.protect_manifest(&root.join("manifest.json"))?;
    }
    before_switch.refuse_overlap(&catalog_file)?;
    before_switch.protect(&catalog_file)?;
    retained.protect(&catalog_file)?;
    for path in catalog_write_paths(&catalog_file)?.into_iter().skip(1) {
        before_switch.refuse_overlap(&path)?;
        before_switch.protect(&path)?;
        retained.protect(&path)?;
    }
    if let Some(path) = &stale {
        before_switch.refuse_overlap(path)?;
    }
    if installing {
        before_switch.refuse_overlap(&target)?;
        if workspace == PackWork::Download {
            before_switch.refuse_overlap(&work)?;
        } else {
            before_switch.refuse_resume_overlap(&work)?;
        }
        let mut staged_files = PackFileInventory::default();
        staged_files.protect(&work)?;
        staged_files.refuse_overlap(&target)?;
        if let Some(path) = &stale
            && path != &target
        {
            staged_files.refuse_overlap(path)?;
        }
        if let Some(path) = &retire {
            retained.extend(&staged_files);
            retained.protect(&target)?;
            retained.refuse_overlap(path)?;
        }
    }
    Ok(new!(PackInstall {
        catalog,
        reusable,
        target,
        work,
        stale,
        retire
    }))
}

#[requires(true)]
#[ensures(true)]
fn requires_row_reuse(manifest: &EmbeddingPackManifest, spec: &EmbeddingModelSpec) -> bool {
    manifest.model_sha256.is_none()
        || manifest.vector_parameters.is_none()
        || manifest.input_format_version != spec.input_format_version
}

#[requires(stage.is_dir())]
#[ensures(true)]
pub(super) fn place_staged_pack(stage: &Path, target: &Path) -> Result<(), EmbeddingError> {
    ensure_parent_dir(target)?;
    remove_dir_all_if_exists(target)?;
    fs::rename(stage, target).map_err(|source| EmbeddingError::Io {
        context: format!(
            "failed to publish `{}` as `{}`",
            stage.display(),
            target.display()
        ),
        source,
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn switch_pack_catalog(
    index: &Path,
    catalog: EmbeddingCatalog,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    target: &Path,
) -> Result<(), EmbeddingError> {
    let catalog = catalog_selecting_pack(index, catalog, spec, pack_id, target)?;
    write_catalog_file(&catalog_path(index)?, &catalog)
}

#[requires(catalog.schema_version == INDEX_SCHEMA_VERSION)]
#[ensures(ret.as_ref().is_ok_and(|catalog| catalog.schema_version == INDEX_SCHEMA_VERSION) || ret.is_err())]
pub(super) fn catalog_selecting_pack(
    index: &Path,
    catalog: EmbeddingCatalog,
    spec: &EmbeddingModelSpec,
    pack_id: &str,
    target: &Path,
) -> Result<EmbeddingCatalog, EmbeddingError> {
    let relative_dir = target
        .strip_prefix(index.join(INDEX_BASE_VERSION))
        .map_err(|_| EmbeddingError::InvalidIndex {
            message: format!("pack directory `{}` is outside its index", target.display()),
        })?;
    let relative = relative_dir.join("manifest.json");
    let parts = relative
        .components()
        .map(|part| {
            part.as_os_str()
                .to_str()
                .ok_or_else(|| EmbeddingError::InvalidIndex {
                    message: format!("pack path `{}` is not UTF-8", relative.display()),
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let manifest_url = parts.join("/");
    safe_pack_relative_path(&manifest_url)?;
    Ok(select_catalog_entry(catalog, spec, pack_id, manifest_url))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn retire_pack_slot(old: Option<&Path>) -> Result<(), EmbeddingError> {
    if let Some(path) = old {
        remove_dir_all_if_exists(path)?;
    }
    Ok(())
}

/// Refuse links before making a copy of a native pack tree.
#[requires(true)]
#[ensures(true)]
pub fn refuse_pack_copy_links(root: &Path) -> Result<(), EmbeddingError> {
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        let kind = fs::symlink_metadata(&path)
            .map_err(|source| EmbeddingError::Io {
                context: format!("failed to inspect `{}`", path.display()),
                source,
            })?
            .file_type();
        if kind.is_symlink() {
            return Err(EmbeddingError::SymlinkCopySource { path });
        }
        if kind.is_dir() {
            let entries = fs::read_dir(&path).map_err(|source| EmbeddingError::Io {
                context: format!("failed to list `{}`", path.display()),
                source,
            })?;
            for entry in entries {
                pending.push(
                    entry
                        .map_err(|source| EmbeddingError::Io {
                            context: format!("failed to read an entry in `{}`", path.display()),
                            source,
                        })?
                        .path(),
                );
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn copy_pack_file(source: &Path, target: &Path) -> Result<(), EmbeddingError> {
    ensure_parent_dir(target)?;
    fs::copy(source, target).map_err(|source_error| EmbeddingError::Io {
        context: format!(
            "failed to copy `{}` to `{}`",
            source.display(),
            target.display()
        ),
        source: source_error,
    })?;
    if sha256_hex_file(source)? != sha256_hex_file(target)? {
        return Err(EmbeddingError::InvalidIndex {
            message: format!("copy of `{}` has a different SHA-256", source.display()),
        });
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn copy_brotli_sibling(source: &Path, target: &Path) -> Result<(), EmbeddingError> {
    let compressed = sibling_path_with_suffix(source, FileSuffix::Brotli)?;
    if compressed.is_file() {
        copy_pack_file(
            &compressed,
            &sibling_path_with_suffix(target, FileSuffix::Brotli)?,
        )?;
    }
    Ok(())
}

#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub(super) fn plan_seed_install(
    source: &NativeReuseSource,
    index: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
    adopt_legacy_pack: bool,
    inputs: &mut PackFileInventory,
) -> Result<PackInstall, EmbeddingError> {
    native_reuse_validation(&source.manifest, adopt_legacy_pack)?;
    refuse_pack_copy_links(&source.pack_dir)?;
    source.protect_inputs(inputs)?;
    plan_install_with_reader(
        index,
        spec,
        &source.manifest.pack_id,
        force,
        PackWork::Download,
        inputs,
        InstallPackReader::Seed { adopt_legacy_pack },
    )
}

/// Publish a copy of a validated reuse source in the destination index.
#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub fn seed_native_reuse_index(
    source: &NativeReuseSource,
    index: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
    adopt_legacy_pack: bool,
) -> Result<(), EmbeddingError> {
    seed_native_reuse_index_with_inventory(
        source,
        index,
        spec,
        force,
        adopt_legacy_pack,
        PackFileInventory::default(),
    )
}

/// Publish a seed while protecting the other inputs of the command.
#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub fn seed_native_reuse_index_with_inventory(
    source: &NativeReuseSource,
    index: &Path,
    spec: &EmbeddingModelSpec,
    force: bool,
    adopt_legacy_pack: bool,
    mut inputs: PackFileInventory,
) -> Result<(), EmbeddingError> {
    let pack_id = &source.manifest.pack_id;
    let reader = InstallPackReader::Seed { adopt_legacy_pack };
    let plan =
        plan_seed_install(source, index, spec, force, adopt_legacy_pack, &mut inputs)?.into_data();
    retire_pack_slot(plan.stale.as_deref())?;
    remove_dir_all_if_exists(&plan.work)?;
    let manifest_path = plan.work.join("manifest.json");
    let original = source.pack_dir.join("manifest.json");
    copy_pack_file(&original, &manifest_path)?;
    copy_brotli_sibling(&original, &manifest_path)?;
    install_native_files(&source.manifest, index, &plan.work, |relative, target| {
        copy_pack_file(&source.pack_dir.join(relative), target)
    })?;
    for relative in native_pack_remote_paths(&source.manifest)? {
        copy_brotli_sibling(&source.pack_dir.join(&relative), &plan.work.join(&relative))?;
    }
    reader.require_staged_pack(index, &plan.work, spec, pack_id)?;
    publish_native_pack(
        &plan.work,
        index,
        spec,
        pack_id,
        force,
        PackWork::Download,
        &inputs,
        reader,
    )
}

/// Copy the selected pack into the canonical directory of a fresh export tree.
#[requires(spec.dimensions > 0 && !spec.model_key.is_empty())]
#[ensures(true)]
pub fn copy_native_pack_for_export(
    index: &Path,
    output: &Path,
    spec: &EmbeddingModelSpec,
) -> Result<EmbeddingCatalogModel, EmbeddingError> {
    let (source, manifest) = read_latest_pack_manifest(index, &spec.model_key)?;
    refuse_pack_copy_links(&source)?;
    validate_pack_files(&source, &manifest)?;
    let directory = format!("models/{}/packs/{}", spec.model_key, manifest.pack_id);
    let target = output.join(safe_pack_relative_path(&directory)?);
    ensure_parent_dir(&target)?;
    fs::create_dir(&target).map_err(|source| EmbeddingError::Io {
        context: format!("failed to create export pack `{}`", target.display()),
        source,
    })?;
    for file in
        std::iter::once("manifest.json".to_owned()).chain(native_pack_remote_paths(&manifest)?)
    {
        let original = source.join(&file);
        let destination = target.join(&file);
        copy_pack_file(&original, &destination)?;
        copy_brotli_sibling(&original, &destination)?;
    }
    Ok(EmbeddingCatalogModel {
        model_key: spec.model_key.clone(),
        latest_pack_id: manifest.pack_id,
        manifest_url: format!("{directory}/manifest.json"),
    })
}

/// Read each staged export manifest at the location that its catalog selects.
#[requires(true)]
#[ensures(true)]
pub fn validate_native_export(
    root: &Path,
    catalog: &EmbeddingCatalog,
) -> Result<(), EmbeddingError> {
    for entry in &catalog.models {
        let spec =
            model_spec(&entry.model_key).ok_or_else(|| EmbeddingError::UnsupportedModel {
                model_key: entry.model_key.clone(),
            })?;
        let path = root.join(safe_pack_relative_path(&entry.manifest_url)?);
        read_validated_cached_pack(&path, &spec, &entry.latest_pack_id, None)?.ok_or_else(
            || EmbeddingError::MissingCompatiblePack {
                model_key: entry.model_key.clone(),
            },
        )?;
    }
    Ok(())
}
