//! File dependencies of a native pack and paths an operation can change.

use super::*;
use std::path::Component;

#[invariant(true)]
#[derive(Clone, Debug, Default)]
pub struct PackFileInventory {
    protected: BTreeSet<PathBuf>,
}

impl PackFileInventory {
    /// Include the actual file and each link needed to reach it.
    #[requires(true)]
    #[ensures(true)]
    pub fn protect(&mut self, path: &Path) -> Result<(), EmbeddingError> {
        let mut links = BTreeSet::new();
        let resolved = resolve_path(path, &mut links, &mut BTreeSet::new())?;
        self.protected.extend(links);
        self.protected.insert(resolved);
        Ok(())
    }

    /// Include the files selected by a native index, independent of corpus identity.
    #[requires(true)]
    #[ensures(true)]
    pub fn protect_index(&mut self, root: &Path) -> Result<(), EmbeddingError> {
        let catalog = read_index_catalog(root)?;
        self.protect(&catalog_path(root)?)?;
        for entry in &catalog.models {
            self.protect_manifest(&catalog_manifest_path(root, entry)?)?;
        }
        Ok(())
    }

    /// Include catalogs at the named roots and in their model directories.
    #[requires(true)]
    #[ensures(true)]
    pub fn protect_setup_indexes(
        &mut self,
        destination: Option<&Path>,
        roots: impl IntoIterator<Item = impl AsRef<Path>>,
    ) -> Result<(), EmbeddingError> {
        let is_destination = |path: &Path| match destination {
            Some(destination) => same_root(path, destination),
            None => Ok(false),
        };
        for root in roots {
            let root = root.as_ref();
            if !is_destination(root)? {
                self.protect_index(root)?;
            }
            let entries = match fs::read_dir(root) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(path_io(root, error)),
            };
            for entry in entries {
                let index = entry.map_err(|error| path_io(root, error))?.path();
                let catalog = catalog_path(&index)?;
                match fs::symlink_metadata(&catalog) {
                    Ok(_) if !is_destination(&index)? => self.protect_index(&index)?,
                    Ok(_) => {}
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) => {}
                    Err(error) => return Err(path_io(&catalog, error)),
                }
            }
        }
        Ok(())
    }

    /// Include each known model file, even before setup creates its index.
    #[requires(true)]
    #[ensures(true)]
    pub fn protect_models(&mut self, root: &Path) -> Result<(), EmbeddingError> {
        self.protect_models_except(root, None)
    }

    #[requires(!except.model_key.is_empty())]
    #[ensures(true)]
    pub(super) fn protect_other_models(
        &mut self,
        root: &Path,
        except: &EmbeddingModelSpec,
    ) -> Result<(), EmbeddingError> {
        self.protect_models_except(root, Some(&except.model_key))
    }

    #[requires(true)]
    #[ensures(true)]
    fn protect_models_except(
        &mut self,
        root: &Path,
        except: Option<&str>,
    ) -> Result<(), EmbeddingError> {
        for model in NATIVE_F2LLM_MODELS {
            if Some(model.model_key) != except {
                self.protect(&model_file_path(root, &native_f2llm_model_spec(model)))?;
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn protect_manifest(&mut self, path: &Path) -> Result<(), EmbeddingError> {
        match fs::symlink_metadata(path) {
            Ok(_) => self.protect(path)?,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(source) => return Err(path_io(path, source)),
        }
        let pack = match read_cached_pack_manifest(path) {
            Ok(pack) => pack,
            // The reader cannot obtain data paths from an unreadable manifest.
            Err(EmbeddingError::Json { .. } | EmbeddingError::Io { .. }) => return Ok(()),
            Err(error) => return Err(error),
        };
        let corpora = match &pack {
            CachedPackManifest::Current { manifest } => &manifest.corpora,
            CachedPackManifest::Outdated { corpora, .. } => corpora,
        };
        self.protect_pack_data(path, corpora)
    }

    #[requires(path.parent().is_some())]
    #[ensures(true)]
    pub(super) fn protect_pack_data(
        &mut self,
        path: &Path,
        corpora: &[CorpusManifest],
    ) -> Result<(), EmbeddingError> {
        let root = path.parent().expect("manifest has a parent");
        self.protect(&sibling_path_with_suffix(path, FileSuffix::Brotli)?)?;
        for corpus in corpora {
            for url in std::iter::once(corpus.items_url.as_str())
                .chain(corpus.shards.iter().map(|shard| shard.url.as_str()))
            {
                let Ok(relative) = safe_pack_data_relative_path(url) else {
                    // The reader rejects this path before opening the file.
                    continue;
                };
                let file = root.join(relative);
                self.protect(&file)?;
                self.protect(&sibling_path_with_suffix(&file, FileSuffix::Brotli)?)?;
            }
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn extend(&mut self, other: &Self) {
        self.protected.extend(other.protected.iter().cloned());
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn overlap(&self, target: &Path) -> Result<Option<&Path>, EmbeddingError> {
        self.overlap_with_work_links(target, false)
    }

    #[requires(true)]
    #[ensures(true)]
    fn overlap_with_work_links(
        &self,
        target: &Path,
        follow_work_directories: bool,
    ) -> Result<Option<&Path>, EmbeddingError> {
        let mut links = BTreeSet::new();
        let resolved = resolve_path(target, &mut links, &mut BTreeSet::new())?;
        let leaf = if let (Some(parent), Some(name)) = (target.parent(), target.file_name()) {
            let parent = resolve_path(parent, &mut BTreeSet::new(), &mut BTreeSet::new())?;
            parent.join(name)
        } else {
            resolved.clone()
        };
        if let Some(overlap) = self
            .overlap_resolved(&resolved)
            .or_else(|| self.overlap_resolved(&leaf))
        {
            return Ok(Some(overlap));
        }
        let mut visited = BTreeSet::new();
        let mut pending = vec![target.to_owned()];
        while let Some(path) = pending.pop() {
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_dir() => {
                    if follow_work_directories {
                        let real =
                            fs::canonicalize(&path).map_err(|source| path_io(&path, source))?;
                        if !visited.insert(real) {
                            continue;
                        }
                    }
                    for entry in fs::read_dir(&path).map_err(|source| path_io(&path, source))? {
                        pending.push(entry.map_err(|source| path_io(&path, source))?.path());
                    }
                }
                Ok(metadata) if metadata.is_symlink() => {
                    let linked = resolve_path(&path, &mut BTreeSet::new(), &mut BTreeSet::new())?;
                    if let Some(overlap) = self.overlap_resolved(&linked) {
                        return Ok(Some(overlap));
                    }
                    if follow_work_directories {
                        pending.push(linked);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(source) => return Err(path_io(&path, source)),
            }
        }
        Ok(None)
    }

    #[requires(true)]
    #[ensures(true)]
    fn overlap_resolved(&self, path: &Path) -> Option<&Path> {
        self.protected
            .iter()
            .find(|file| file.starts_with(path) || path.starts_with(file))
            .map(PathBuf::as_path)
    }

    /// Refuse an overlap with a catalog write or its temporary files.
    #[requires(true)]
    #[ensures(true)]
    pub fn refuse_catalog_write(&self, path: &Path) -> Result<(), EmbeddingError> {
        for target in catalog_write_paths(path)? {
            self.refuse_overlap(&target)?;
        }
        Ok(())
    }

    /// Include the path and siblings that a later catalog write will use.
    #[requires(true)]
    #[ensures(true)]
    pub fn protect_catalog_write(&mut self, path: &Path) -> Result<(), EmbeddingError> {
        for target in catalog_write_paths(path)? {
            self.protect(&target)?;
        }
        Ok(())
    }

    /// A resumed build can write through directory links below its work root.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn refuse_resume_overlap(&self, target: &Path) -> Result<(), EmbeddingError> {
        if let Some(file) = self.overlap_with_work_links(target, true)? {
            return Err(overlap_error(file, target));
        }
        Ok(())
    }

    /// Refuse a write or removal that can change a protected file.
    #[requires(true)]
    #[ensures(true)]
    pub fn refuse_overlap(&self, target: &Path) -> Result<(), EmbeddingError> {
        if let Some(file) = self.overlap(target)? {
            return Err(overlap_error(file, target));
        }
        Ok(())
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.is_absolute()) || ret.is_err())]
fn resolve_path(
    path: &Path,
    links: &mut BTreeSet<PathBuf>,
    active: &mut BTreeSet<PathBuf>,
) -> Result<PathBuf, EmbeddingError> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    let absolute = std::path::absolute(path).map_err(|source| EmbeddingError::Io {
        context: format!("failed to resolve `{}`", path.display()),
        source,
    })?;
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                let entry = resolved.join(name);
                match fs::symlink_metadata(&entry) {
                    Ok(metadata) if metadata.is_symlink() => {
                        if !active.insert(entry.clone()) {
                            return Err(EmbeddingError::InvalidIndex {
                                message: format!("symbolic link cycle at `{}`", entry.display()),
                            });
                        }
                        let target =
                            fs::read_link(&entry).map_err(|source| EmbeddingError::Io {
                                context: format!("failed to read link `{}`", entry.display()),
                                source,
                            })?;
                        links.insert(entry.clone());
                        resolved = resolve_path(&resolved.join(target), links, active)?;
                        active.remove(&entry);
                    }
                    Ok(_) => {
                        resolved =
                            fs::canonicalize(&entry).map_err(|source| EmbeddingError::Io {
                                context: format!("failed to resolve `{}`", entry.display()),
                                source,
                            })?;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => resolved = entry,
                    Err(source) => {
                        return Err(EmbeddingError::Io {
                            context: format!("failed to inspect `{}`", entry.display()),
                            source,
                        });
                    }
                }
            }
        }
    }
    Ok(resolved)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn same_root(left: &Path, right: &Path) -> Result<bool, EmbeddingError> {
    let left = resolve_path(left, &mut BTreeSet::new(), &mut BTreeSet::new())?;
    let right = resolve_path(right, &mut BTreeSet::new(), &mut BTreeSet::new())?;
    Ok(left == right)
}

#[requires(true)]
#[ensures(true)]
fn path_io(path: &Path, source: std::io::Error) -> EmbeddingError {
    EmbeddingError::Io {
        context: format!("failed to inspect `{}`", path.display()),
        source,
    }
}

#[requires(true)]
#[ensures(true)]
fn overlap_error(file: &Path, target: &Path) -> EmbeddingError {
    EmbeddingError::InvalidIndex {
        message: format!(
            "embedding input or cache `{}` must not overlap `{}`",
            file.display(),
            target.display()
        ),
    }
}
