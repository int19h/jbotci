//! The write rules of an R2 publication, and the live metadata proofs for `--skip-unchanged`.
//!
//! Clients cache data objects for a year, and a manifest names the digests of its data.
//! A key of either kind therefore keeps its first content.
//! A publication creates such an object once, reuses an equal one, and stops at a different one.
//! Only the family catalog changes in place, and it is always the last write.
//! No persisted receipt authorizes a skip.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, bail};
#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_ensures, invariant, new, requires};
use clap::Args;
use jbotci_hex::HexAlphabet;
use md5::{Digest, Md5};
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::r2_publish::{ATTEMPTS, Publisher, RETRY_BACKOFF, retry};
use crate::{R2_UPLOAD_PARALLELISM, R2Batch, R2ObjectRole, R2UploadObject};

#[invariant(true)]
#[derive(Debug, Args, Clone, Copy, Default)]
pub(super) struct Options {
    /// Reuse data by its fresh R2 metadata. Without this flag, each stored object is read in full.
    #[arg(long)]
    skip_unchanged: bool,
    /// Reproduce the skipped-object sample for the same sorted publication plan.
    #[arg(long, requires = "skip_unchanged")]
    skip_sample_seed: Option<u64>,
}

#[invariant(true)]
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(super) struct LiveMetadata {
    pub(super) key: String,
    size: Option<u64>,
    etag: Option<String>,
    http_metadata: Option<HttpMetadata>,
}

#[invariant(true)]
#[derive(Debug, Deserialize, Serialize, Clone)]
struct HttpMetadata {
    #[serde(rename = "contentType")]
    content_type: Option<String>,
    #[serde(rename = "cacheControl")]
    cache_control: Option<String>,
    #[serde(
        rename = "contentEncoding",
        default,
        deserialize_with = "deserialize_present_encoding",
        skip_serializing_if = "Option::is_none"
    )]
    content_encoding: Option<String>,
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|encoding| encoding.is_some()) || ret.is_err())]
fn deserialize_present_encoding<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    // Only an omitted field denotes no encoding. An explicit null is malformed metadata.
    String::deserialize(deserializer).map(Some)
}

#[invariant(true)]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LocalProof {
    pub(super) size: u64,
    pub(super) md5: [u8; 16],
}

/// What one complete check found under an object key.
#[invariant(::Absent => true)]
#[invariant(::Equal => true)]
#[invariant(::Different { difference } => !difference.is_empty())]
#[derive(Debug)]
pub(super) enum StoredObject {
    Absent,
    /// The stored bytes, encoding, type and cache policy all equal the planned upload.
    Equal,
    Different {
        difference: String,
    },
}

#[contract_trait]
pub(super) trait Client: Sync {
    #[requires(!bucket.is_empty() && !prefix.is_empty())]
    #[ensures(true)]
    fn metadata(&self, bucket: &str, prefix: &str) -> Result<BTreeMap<String, LiveMetadata>>;

    /// Compare one stored object with its local file. An error means that the proof is incomplete.
    #[requires(!bucket.is_empty())]
    #[ensures(true)]
    fn check(&self, bucket: &str, object: &R2UploadObject) -> Result<StoredObject>;

    /// Send one write, which replaces any stored object.
    /// Only `create_once` and `replace_catalog` may call this.
    #[requires(!bucket.is_empty())]
    #[ensures(true)]
    fn upload(&self, bucket: &str, object: &R2UploadObject) -> Result<()>;

    /// Wait before the next attempt.
    #[requires(true)]
    #[ensures(true)]
    fn pause(&self, delay: Duration);
}

#[contract_trait]
impl Client for Publisher {
    fn metadata(&self, bucket: &str, prefix: &str) -> Result<BTreeMap<String, LiveMetadata>> {
        self.live_metadata(bucket, prefix)
    }

    fn check(&self, bucket: &str, object: &R2UploadObject) -> Result<StoredObject> {
        Publisher::check(self, bucket, object)
    }

    fn upload(&self, bucket: &str, object: &R2UploadObject) -> Result<()> {
        Publisher::upload(self, bucket, object)
    }

    fn pause(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    uploaded: usize,
    reused: usize,
    skipped: usize,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Uploaded,
    /// The full check found an equal object, so there was nothing to upload.
    Reused,
    /// The listing proved an equal object under `--skip-unchanged`.
    Skipped,
}

#[invariant(!prefix.is_empty())]
#[invariant(object.role == R2ObjectRole::Manifest)]
struct PendingManifest {
    prefix: String,
    object: R2UploadObject,
}

#[invariant(true)]
pub(super) struct Session<C: Client = Publisher> {
    publisher: C,
    seed: Option<u64>,
    pending: Vec<PendingManifest>,
    totals: Mutex<BTreeMap<String, BTreeMap<String, Counts>>>,
}

impl Session<Publisher> {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|session| session.seed.is_some() == options.skip_unchanged) || ret.is_err())]
    pub(super) fn from_env(options: Options) -> Result<Self> {
        // Keep the existing Unix, account, and pinned-tool preflight before any build.
        let publisher = Publisher::from_env()?;
        let seed = options
            .skip_unchanged
            .then(|| options.skip_sample_seed.unwrap_or_else(rand::random));
        Ok(Self {
            publisher,
            seed,
            pending: Vec::new(),
            totals: Mutex::new(BTreeMap::new()),
        })
    }
}

impl<C: Client> Session<C> {
    /// Publish the data objects of one prefix, and keep its manifests for `finish`.
    #[requires(!bucket.trim().is_empty())]
    #[ensures(true)]
    pub(super) fn batch(&mut self, bucket: &str, batch: &R2Batch) -> Result<()> {
        publish_data(
            &self.publisher,
            bucket.trim(),
            &batch.prefix,
            &batch.objects,
            self.seed,
            |object, outcome| self.record(&batch.prefix, object, outcome),
        )?;
        self.pending.extend(
            batch
                .objects
                .iter()
                .filter(|object| object.role == R2ObjectRole::Manifest)
                .map(|object| {
                    new!(PendingManifest {
                        prefix: batch.prefix.clone(),
                        object: object.clone()
                    })
                }),
        );
        Ok(())
    }

    /// Publish every pending manifest and then the family catalog.
    /// The catalog is a separate argument because it is the only object that may change in place.
    #[requires(!bucket.trim().is_empty())]
    #[requires(catalog.role == R2ObjectRole::Catalog)]
    #[ensures(true)]
    pub(super) fn finish(&mut self, bucket: &str, catalog: &R2UploadObject) -> Result<()> {
        let bucket = bucket.trim();
        // The manifests wait for all prefix batches and samples, including later model prefixes.
        for manifest in std::mem::take(&mut self.pending) {
            let outcome = create_once(&self.publisher, bucket, &manifest.object)?;
            report(&manifest.prefix, &manifest.object, outcome);
            self.record(&manifest.prefix, &manifest.object, outcome);
        }
        let prefix = catalog
            .object_key
            .strip_suffix("/catalog.json")
            .context("a family catalog has a prefix")?;
        replace_catalog(&self.publisher, bucket, catalog)?;
        report(prefix, catalog, Outcome::Uploaded);
        self.record(prefix, catalog, Outcome::Uploaded);
        Ok(())
    }

    #[requires(!prefix.is_empty())]
    #[ensures(true)]
    fn record(&self, prefix: &str, object: &R2UploadObject, outcome: Outcome) {
        let corpus = corpus_group(prefix, &object.object_key);
        let mut totals = self.totals.lock().expect("publication totals lock");
        let counts = totals
            .entry(prefix.to_owned())
            .or_default()
            .entry(corpus.to_owned())
            .or_default();
        match outcome {
            Outcome::Uploaded => counts.uploaded += 1,
            Outcome::Reused => counts.reused += 1,
            Outcome::Skipped => counts.skipped += 1,
        }
    }
}

impl<C: Client> Drop for Session<C> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        // The session also prints partial totals when a failed comparison stops publication.
        let Ok(totals) = self.totals.lock() else {
            return;
        };
        for (prefix, corpora) in totals.iter() {
            let mut total = Counts::default();
            for (corpus, counts) in corpora {
                eprintln!(
                    "{}",
                    serde_json::json!({"r2_summary": "corpus", "prefix": prefix,
                    "corpus": corpus, "uploaded_verified": counts.uploaded,
                    "reused_verified": counts.reused, "skipped": counts.skipped})
                );
                total.uploaded += counts.uploaded;
                total.reused += counts.reused;
                total.skipped += counts.skipped;
            }
            eprintln!(
                "{}",
                serde_json::json!({"r2_summary": "prefix", "prefix": prefix,
                "uploaded_verified": total.uploaded, "reused_verified": total.reused,
                "skipped": total.skipped})
            );
        }
    }
}

#[requires(!prefix.is_empty())]
#[ensures(!ret.is_empty())]
fn corpus_group<'a>(prefix: &str, key: &'a str) -> &'a str {
    let relative = key
        .strip_prefix(prefix)
        .unwrap_or(key)
        .trim_start_matches('/');
    // Match the pack layouts so a model name cannot become a corpus label.
    let parts = relative.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        [
            "models",
            _,
            "spaces",
            _,
            "packs",
            _,
            "corpora",
            corpus,
            _,
            ..,
        ]
        | ["models", _, "packs", _, "corpora", corpus, _, ..]
        | ["corpora", corpus, _, ..]
            if !corpus.is_empty() =>
        {
            corpus
        }
        _ => "shared",
    }
}

#[requires(true)]
#[ensures(true)]
fn local_proof(path: &Path) -> Result<LocalProof> {
    local_proof_with(path, |_| {})
}

#[requires(true)]
#[ensures(true)]
pub(super) fn local_proof_with(path: &Path, observe: impl FnMut(&[u8])) -> Result<LocalProof> {
    let mut file = fs::File::open(path)?;
    local_proof_from_reader(&mut file, observe)
}

#[requires(true)]
#[ensures(true)]
fn local_proof_from_reader(
    reader: &mut impl Read,
    mut observe: impl FnMut(&[u8]),
) -> Result<LocalProof> {
    let mut digest = Md5::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        // A local file read does not retry an interrupt.
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
        observe(&buffer[..count]);
        size = size
            .checked_add(count as u64)
            .context("upload file size overflow")?;
    }
    Ok(LocalProof {
        size,
        md5: digest.finalize().into(),
    })
}

#[requires(true)]
#[ensures(ret.is_none() || etag.len() == 32)]
#[expensive_ensures(ret.is_some() == (etag.len() == 32 && etag.bytes().all(|byte| byte.is_ascii_hexdigit())))]
fn plain_md5(etag: &str) -> Option<[u8; 16]> {
    jbotci_hex::decode_hex_array(etag.as_bytes(), HexAlphabet::Mixed).ok()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|proof| live.size == Some(proof.size)))]
#[ensures(ret.is_none() || live.http_metadata.as_ref().is_some_and(|http|
    http.content_encoding.as_deref() == object.content_encoding
        && http.content_encoding.as_deref() != Some("")))]
fn metadata_proof(live: &LiveMetadata, object: &R2UploadObject) -> Option<LocalProof> {
    // Every upload sets type and cache policy, so missing values cannot prove a match.
    if live.stored_content_type().ok()? != object.content_type
        || live.stored_cache_control().ok()? != object.role.cache_control()
    {
        return None;
    }
    stored_byte_proof(live, object).ok()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|proof| live.size == Some(proof.size)) || ret.is_err())]
pub(super) fn stored_byte_proof(
    live: &LiveMetadata,
    object: &R2UploadObject,
) -> Result<LocalProof> {
    if live.key != object.object_key {
        bail!("stored object key differs from the upload");
    }
    let encoding = live.stored_encoding()?;
    if encoding != object.content_encoding {
        bail!("stored Content-Encoding differs from the upload");
    }
    let size = live.stored_size()?;
    let md5 = live.stored_md5()?;
    Ok(LocalProof { size, md5 })
}

impl LiveMetadata {
    #[requires(true)]
    #[ensures(ret.as_ref().map_or(true, |size| self.size == Some(*size)))]
    pub(super) fn stored_size(&self) -> Result<u64> {
        self.size.context("missing stored size")
    }

    #[requires(true)]
    #[ensures(ret.as_ref().map_or(true, |md5| self.etag.as_deref().and_then(plain_md5) == Some(*md5)))]
    pub(super) fn stored_md5(&self) -> Result<[u8; 16]> {
        let etag = self.etag.as_deref().context("missing stored ETag")?;
        plain_md5(etag).context("stored ETag is not a plain 32-hex-digit MD5")
    }

    #[requires(true)]
    #[ensures(ret.as_ref().map_or(true, |encoding| *encoding != Some("")))]
    pub(super) fn stored_encoding(&self) -> Result<Option<&str>> {
        let http = self.stored_http()?;
        // R2 omits contentEncoding when unset. A present metadata object then proves no stored encoding.
        let encoding = http.content_encoding.as_deref();
        if encoding == Some("") {
            bail!("stored Content-Encoding is empty");
        }
        Ok(encoding)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn stored_content_type(&self) -> Result<&str> {
        self.stored_http()?
            .content_type
            .as_deref()
            .context("missing stored Content-Type")
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn stored_cache_control(&self) -> Result<&str> {
        self.stored_http()?
            .cache_control
            .as_deref()
            .context("missing stored Cache-Control")
    }

    #[requires(true)]
    #[ensures(ret.is_ok() == self.http_metadata.is_some())]
    fn stored_http(&self) -> Result<&HttpMetadata> {
        self.http_metadata
            .as_ref()
            .context("missing stored HTTP metadata")
    }
}

#[requires(true)]
#[ensures(ret <= count)]
#[ensures(count == 0 || ret > 0)]
#[ensures(ret == count || (ret >= 20 && ret >= count.div_ceil(100)))]
fn sample_size(count: usize) -> usize {
    count.div_ceil(100).max(20).min(count)
}

#[requires(!bucket.is_empty() && !prefix.is_empty())]
#[ensures(true)]
fn publish_data(
    client: &impl Client,
    bucket: &str,
    prefix: &str,
    objects: &[R2UploadObject],
    seed: Option<u64>,
    record: impl Fn(&R2UploadObject, Outcome) + Sync,
) -> Result<()> {
    let scoped_prefix = format!("{prefix}/");
    if objects
        .iter()
        .any(|object| !object.object_key.starts_with(&scoped_prefix))
    {
        bail!("R2 publication plan contains an object outside its prefix");
    }
    let mut keys = BTreeSet::new();
    if objects
        .iter()
        .any(|object| !keys.insert(object.object_key.as_str()))
    {
        bail!("R2 publication plan contains duplicate object keys");
    }
    let live = if seed.is_some()
        && objects
            .iter()
            .any(|object| object.role != R2ObjectRole::Manifest)
    {
        client.metadata(bucket, &scoped_prefix).unwrap_or_else(|_| {
            eprintln!("R2 live metadata is unavailable. Check every data object in this prefix.");
            BTreeMap::new()
        })
    } else {
        BTreeMap::new()
    };
    let mut skipped = Vec::new();
    // The listing only shortens the work. An object without a matching entry gets the full check.
    let mut unproven = Vec::new();
    for object in objects
        .iter()
        .filter(|object| object.role != R2ObjectRole::Manifest)
    {
        if let Some(metadata) = seed.and_then(|_| live.get(&object.object_key))
            && metadata_proof(metadata, object).is_some_and(|expected| {
                local_proof(&object.local_path).is_ok_and(|actual| actual == expected)
            })
        {
            eprintln!(
                "{}",
                serde_json::json!({"r2_object": &object.object_key, "status": "skipped",
                "prefix": prefix, "corpus": corpus_group(prefix, &object.object_key), "matching_metadata": metadata})
            );
            record(object, Outcome::Skipped);
            skipped.push(object);
        } else {
            unproven.push(object);
        }
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(R2_UPLOAD_PARALLELISM)
        .build()?;
    pool.install(|| {
        unproven.par_iter().try_for_each(|object| {
            let outcome = create_once(client, bucket, object)?;
            report(prefix, object, outcome);
            record(object, outcome);
            Ok::<_, anyhow::Error>(())
        })
    })?;
    if let Some(seed) = seed {
        // Sort before shuffling so filesystem and listing order cannot change a seeded sample.
        skipped.sort_by(|left, right| left.object_key.cmp(&right.object_key));
        let count = sample_size(skipped.len());
        skipped.shuffle(&mut StdRng::seed_from_u64(seed));
        eprintln!(
            "{}",
            serde_json::json!({"r2_sample_seed": seed, "prefix": prefix,
            "skipped": skipped.len(), "sample_size": count})
        );
        for object in skipped.iter().take(count) {
            let context = || {
                format!(
                    "R2 skipped-object sample failed for `{}` with seed {seed}",
                    object.object_key
                )
            };
            match client
                .check(bucket, object)
                .with_context(context)?
                .as_data()
            {
                data!(StoredObject::Equal) => {}
                data!(StoredObject::Absent) => bail!("{}: the object is absent", context()),
                data!(StoredObject::Different { difference }) => {
                    bail!("{}", conflict(bucket, object, difference))
                }
            }
            eprintln!(
                "{}",
                serde_json::json!({"r2_object": &object.object_key, "status": "sample-verified", "seed": seed})
            );
        }
    }
    Ok(())
}

/// Write one data object or manifest if its key is free, and accept an equal stored object.
/// Each write follows a check that found no object, so a different object always stops the publication.
#[requires(!bucket.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|outcome| *outcome != Outcome::Skipped) || ret.is_err())]
fn create_once(client: &impl Client, bucket: &str, object: &R2UploadObject) -> Result<Outcome> {
    let mut uploaded = false;
    let stored = retry(
        ATTEMPTS,
        RETRY_BACKOFF,
        || {
            let mut stored = client.check(bucket, object)?;
            // A failed command may still have stored the object, so the next attempt checks again.
            if matches!(stored.as_data(), data!(StoredObject::Absent)) && !uploaded {
                client.upload(bucket, object)?;
                uploaded = true;
                stored = client.check(bucket, object)?;
            }
            if matches!(stored.as_data(), data!(StoredObject::Absent)) {
                bail!("the object is absent after a successful upload");
            }
            Ok(stored)
        },
        |delay| client.pause(delay),
    )
    .with_context(|| {
        format!(
            "R2 object `{bucket}/{}` has no complete proof after {ATTEMPTS} attempts. \
             The publication stopped before the catalog. Run the same command again with the same files",
            object.object_key
        )
    })?;
    match stored.as_data() {
        data!(StoredObject::Equal) if uploaded => Ok(Outcome::Uploaded),
        data!(StoredObject::Equal) => Ok(Outcome::Reused),
        data!(StoredObject::Different { difference }) => {
            bail!("{}", conflict(bucket, object, difference))
        }
        data!(StoredObject::Absent) => unreachable!("the last attempt refuses an absent object"),
    }
}

/// The stop message for a stored object that a publication must not replace.
#[requires(!difference.is_empty())]
#[ensures(ret.contains(&object.object_key) && ret.contains(difference))]
fn conflict(bucket: &str, object: &R2UploadObject, difference: &str) -> String {
    format!(
        "R2 object `{bucket}/{}` already exists and differs from the local file `{}` ({difference}). \
         The publisher never replaces a stored data object or manifest. \
         It stopped before the catalog. \
         Restore the files of the first upload and run the command again, \
         or publish the new files under a new version. See docs/embedding-publish.md",
        object.object_key,
        object.local_path.display()
    )
}

/// Replace the family catalog. This is the only write over an existing object.
#[requires(!bucket.is_empty())]
#[requires(catalog.role == R2ObjectRole::Catalog)]
#[ensures(true)]
fn replace_catalog(client: &impl Client, bucket: &str, catalog: &R2UploadObject) -> Result<()> {
    retry(
        ATTEMPTS,
        RETRY_BACKOFF,
        || {
            client.upload(bucket, catalog)?;
            match client.check(bucket, catalog)?.as_data() {
                data!(StoredObject::Equal) => Ok(()),
                data!(StoredObject::Absent) => bail!("the catalog is absent after the upload"),
                data!(StoredObject::Different { difference }) => {
                    bail!("the stored catalog differs from the upload ({difference})")
                }
            }
        },
        |delay| client.pause(delay),
    )
    .with_context(|| {
        format!(
            "R2 catalog `{bucket}/{}` failed after {ATTEMPTS} attempts",
            catalog.object_key
        )
    })
}

#[requires(!prefix.is_empty())]
#[requires(outcome != Outcome::Skipped, "a skip reports its matching metadata")]
#[ensures(true)]
fn report(prefix: &str, object: &R2UploadObject, outcome: Outcome) {
    let status = if outcome == Outcome::Uploaded {
        "uploaded-verified"
    } else {
        "reused-verified"
    };
    eprintln!(
        "{}",
        serde_json::json!({"r2_object": &object.object_key, "status": status,
        "prefix": prefix, "corpus": corpus_group(prefix, &object.object_key)})
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::R2UploadObjectData;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST: AtomicU64 = AtomicU64::new(0);

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_interrupted_local_read_is_returned() {
        // A local file read does not retry.
        // The first interrupt is returned from the local proof reader loop.
        let mut reader = xtask_common::stub_io::InterruptBeforeEachByte::new(b"abc");
        let error =
            local_proof_from_reader(&mut reader, |_| {}).expect_err("an interrupt is returned");
        let io_error = error
            .downcast_ref::<std::io::Error>()
            .expect("the error keeps the io::Error cause");
        assert_eq!(io_error.kind(), std::io::ErrorKind::Interrupted);
        assert_eq!(reader.index(), 0);
    }

    #[invariant(true)]
    struct Files {
        root: std::path::PathBuf,
    }
    impl Files {
        #[requires(true)]
        #[ensures(ret.root.is_dir())]
        fn new() -> Self {
            let target = std::path::PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
            let root = target.join(format!(
                "r2-skip-{}-{}",
                std::process::id(),
                NEXT_TEST.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        #[requires(true)]
        #[ensures(true)]
        fn object(&self, key: &str) -> R2UploadObject {
            let source = self.root.join("payload.br");
            fs::write(&source, b"\x83\x0b\x80validated original bytes\x03").unwrap();
            R2UploadObject::from_data(data!(R2UploadObject {
                local_path: source,
                object_key: key.to_owned(),
                content_type: "application/octet-stream",
                content_encoding: Some("br"),
                role: R2ObjectRole::of(key, &["packs"]),
            }))
        }
    }
    impl Drop for Files {
        #[requires(true)]
        #[ensures(true)]
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct StoredCopy {
        bytes: Vec<u8>,
        content_type: String,
        content_encoding: Option<String>,
        cache_control: String,
    }

    /// An in-memory bucket. `calls` holds every request, and a write shows as `put:KEY`.
    #[invariant(true)]
    #[derive(Default)]
    struct Bucket {
        objects: Mutex<BTreeMap<String, StoredCopy>>,
        calls: Mutex<Vec<String>>,
        listing_fails: bool,
        /// Listing entries that replace the true ones.
        listed: BTreeMap<String, LiveMetadata>,
        /// Existing objects that the listing leaves out.
        unlisted: BTreeSet<String>,
        /// Objects whose check never completes.
        unreadable: Mutex<BTreeSet<String>>,
        /// The number of writes before every later write fails.
        writes_left: Mutex<Option<usize>>,
        /// The next write is stored, and its command still fails.
        lose_acknowledgment: Mutex<bool>,
    }

    impl Bucket {
        #[requires(true)]
        #[ensures(true)]
        fn holding(objects: &[&R2UploadObject]) -> Self {
            let bucket = Self::default();
            for object in objects {
                bucket.store(object);
            }
            bucket
        }

        #[requires(true)]
        #[ensures(true)]
        fn store(&self, object: &R2UploadObject) {
            self.objects
                .lock()
                .unwrap()
                .insert(object.object_key.clone(), stored_copy(object));
        }

        #[requires(true)]
        #[ensures(true)]
        fn snapshot(&self) -> BTreeMap<String, StoredCopy> {
            self.objects.lock().unwrap().clone()
        }

        #[requires(true)]
        #[ensures(true)]
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        /// Every write in order, as object keys.
        #[requires(true)]
        #[ensures(true)]
        fn writes(&self) -> Vec<String> {
            self.calls()
                .iter()
                .filter_map(|call| call.strip_prefix("put:"))
                .map(str::to_owned)
                .collect()
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn stored_copy(object: &R2UploadObject) -> StoredCopy {
        StoredCopy {
            bytes: fs::read(&object.local_path).unwrap(),
            content_type: object.content_type.to_owned(),
            content_encoding: object.content_encoding.map(str::to_owned),
            cache_control: object.role.cache_control().to_owned(),
        }
    }

    #[contract_trait]
    impl Client for &Bucket {
        fn metadata(&self, _bucket: &str, prefix: &str) -> Result<BTreeMap<String, LiveMetadata>> {
            self.calls.lock().unwrap().push(format!("list:{prefix}"));
            if self.listing_fails {
                bail!("stub listing error");
            }
            let mut listing = self
                .snapshot()
                .into_iter()
                .filter(|(key, _)| key.starts_with(prefix) && !self.unlisted.contains(key))
                .map(|(key, copy)| {
                    let live = LiveMetadata {
                        key: key.clone(),
                        size: Some(copy.bytes.len() as u64),
                        etag: Some(base16ct::lower::encode_string(&Md5::digest(&copy.bytes))),
                        http_metadata: Some(HttpMetadata {
                            content_type: Some(copy.content_type),
                            cache_control: Some(copy.cache_control),
                            content_encoding: copy.content_encoding,
                        }),
                    };
                    (key, live)
                })
                .collect::<BTreeMap<_, _>>();
            listing.extend(self.listed.clone());
            Ok(listing)
        }
        fn check(&self, _bucket: &str, object: &R2UploadObject) -> Result<StoredObject> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("check:{}", object.object_key));
            if self.unreadable.lock().unwrap().contains(&object.object_key) {
                bail!("stub read error");
            }
            let planned = stored_copy(object);
            Ok(match self.objects.lock().unwrap().get(&object.object_key) {
                None => new!(StoredObject::Absent),
                Some(stored) if *stored == planned => new!(StoredObject::Equal),
                Some(stored) => {
                    let part = if stored.bytes != planned.bytes {
                        "stub bytes differ"
                    } else {
                        "stub headers differ"
                    };
                    new!(StoredObject::Different {
                        difference: part.to_owned()
                    })
                }
            })
        }
        fn upload(&self, _bucket: &str, object: &R2UploadObject) -> Result<()> {
            if let Some(left) = self.writes_left.lock().unwrap().as_mut() {
                if *left == 0 {
                    bail!("stub interruption");
                }
                *left -= 1;
            }
            self.calls
                .lock()
                .unwrap()
                .push(format!("put:{}", object.object_key));
            self.store(object);
            if std::mem::take(&mut *self.lose_acknowledgment.lock().unwrap()) {
                bail!("stub lost acknowledgment");
            }
            Ok(())
        }
        fn pause(&self, _delay: Duration) {}
    }

    #[requires(true)]
    #[ensures(true)]
    fn metadata(object: &R2UploadObject) -> LiveMetadata {
        let local = local_proof(&object.local_path).unwrap();
        let digest = base16ct::lower::encode_string(&local.md5);
        LiveMetadata {
            key: object.object_key.clone(),
            size: Some(local.size),
            etag: Some(digest),
            http_metadata: Some(HttpMetadata {
                content_type: Some(object.content_type.to_owned()),
                cache_control: Some(object.role.cache_control().to_owned()),
                content_encoding: object.content_encoding.map(str::to_owned),
            }),
        }
    }

    #[requires(true)]
    #[ensures(ret.seed == seed)]
    fn session(bucket: &Bucket, seed: Option<u64>) -> Session<&Bucket> {
        Session {
            publisher: bucket,
            seed,
            pending: Vec::new(),
            totals: Mutex::new(BTreeMap::new()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn counts<C: Client>(session: &Session<C>) -> Counts {
        let mut total = Counts::default();
        for corpora in session.totals.lock().unwrap().values() {
            for counts in corpora.values() {
                total.uploaded += counts.uploaded;
                total.reused += counts.reused;
                total.skipped += counts.skipped;
            }
        }
        total
    }

    #[requires(!objects.is_empty())]
    #[ensures(ret.prefix == prefix)]
    fn batch(prefix: &str, objects: &[R2UploadObject]) -> R2Batch {
        new!(R2Batch {
            prefix: prefix.to_owned(),
            objects: objects.to_vec(),
        })
    }

    /// Publish one batch without a manifest or a catalog.
    #[requires(true)]
    #[ensures(true)]
    fn run(bucket: &Bucket, objects: &[R2UploadObject], seed: Option<u64>) -> Result<Counts> {
        let mut session = session(bucket, seed);
        session.batch("stub-bucket", &batch("packs", objects))?;
        Ok(counts(&session))
    }

    /// The default path and `--skip-unchanged`.
    const MODES: [Option<u64>; 2] = [None, Some(17)];
    const SHARD: &str = "packs/models/model/packs/pack/corpora/vlacku-en/vectors-0000.f32";
    const ITEMS: &str = "packs/models/model/packs/pack/corpora/vlacku-en/items.json";
    const MANIFEST: &str = "packs/models/model/packs/pack/manifest.json";
    const CATALOG: &str = "packs/catalog.json";

    /// The content of one native export. The pack ID is always `pack`.
    #[invariant(!shard.is_empty() && !shard_name.is_empty())]
    #[derive(Clone)]
    struct Export {
        shard_name: &'static str,
        shard: Vec<u8>,
        shard_brotli: Option<Vec<u8>>,
        revision: &'static str,
    }

    #[requires(true)]
    #[ensures(ret.shard.len() == 4)]
    fn export(value: f32) -> Export {
        new!(Export {
            shard_name: "vectors-0000.f32",
            shard: value.to_le_bytes().to_vec(),
            shard_brotli: None,
            revision: "revision-1",
        })
    }

    impl Files {
        #[requires(true)]
        #[ensures(ret.object_key == CATALOG)]
        fn catalog(&self, value: &serde_json::Value) -> R2UploadObject {
            let merged = self.root.join("merged");
            fs::create_dir_all(&merged).unwrap();
            crate::write_json_file(&merged.join("catalog.json"), value).unwrap();
            crate::r2_upload_object_for_key(&merged, "packs", "catalog.json").unwrap()
        }

        /// Write the export and publish it with the steps of `publish_gguf_embeddings_r2`.
        #[requires(true)]
        #[ensures(true)]
        fn publish(&self, bucket: &Bucket, seed: Option<u64>, export: &Export) -> Result<Counts> {
            let root = self.root.join("export");
            let _ = fs::remove_dir_all(&root);
            let pack = root.join("models/model/packs/pack");
            let corpus = pack.join("corpora/vlacku-en");
            fs::create_dir_all(&corpus).unwrap();
            fs::write(corpus.join("items.json"), "[]").unwrap();
            fs::write(corpus.join(export.shard_name), &export.shard).unwrap();
            if let Some(brotli) = &export.shard_brotli {
                fs::write(corpus.join("vectors-0000.f32.br"), brotli).unwrap();
            }
            let manifest = serde_json::json!({"schema_version": 1, "revision": export.revision,
                "corpora": [{"corpus_id": "vlacku-en", "items_url": "corpora/vlacku-en/items.json",
                    "shards": [{"url": format!("corpora/vlacku-en/{}", export.shard_name),
                        "byte_len": export.shard.len(), "sha256": crate::sha256_hex(&export.shard)}]}]});
            crate::write_json_file(&pack.join("manifest.json"), &manifest).unwrap();
            let local = serde_json::json!({"schema_version": 1, "models": [{"model_key": "model",
                "latest_pack_id": "pack", "manifest_url": "models/model/packs/pack/manifest.json"}]});
            crate::write_json_file(&root.join("catalog.json"), &local).unwrap();

            let objects = crate::r2_upload_native_objects_without_catalog(&root, "packs")?;
            let mut session = session(bucket, seed);
            session.batch("stub-bucket", &batch("packs", &objects))?;
            let remote = serde_json::from_slice(&bucket.snapshot()[CATALOG].bytes)?;
            let merged = crate::merge_embedding_catalog_models(
                remote,
                local,
                &BTreeSet::from(["model".to_owned()]),
            )?;
            session.finish("stub-bucket", &self.catalog(&merged))?;
            Ok(counts(&session))
        }

        /// A bucket with a catalog that names an older pack of `model` and an unrelated model.
        #[requires(true)]
        #[ensures(true)]
        fn earlier_release(&self) -> Bucket {
            Bucket::holding(&[
                &self.catalog(&serde_json::json!({"schema_version": 1, "models": [
                    {"model_key": "unrelated", "latest_pack_id": "kept"},
                    {"model_key": "model", "latest_pack_id": "older-pack"},
                ]})),
            ])
        }

        /// A bucket after a complete publication of `export`, with an empty call log.
        #[requires(true)]
        #[ensures(ret.calls().is_empty())]
        fn published(&self, export: &Export) -> Bucket {
            let bucket = self.earlier_release();
            self.publish(&bucket, None, export).unwrap();
            bucket.calls.lock().unwrap().clear();
            bucket
        }
    }

    /// Assert that a publication stops at `key` and leaves the bucket as it was.
    #[requires(true)]
    #[ensures(true)]
    fn assert_refused(
        files: &Files,
        bucket: &Bucket,
        seed: Option<u64>,
        export: &Export,
        key: &str,
    ) {
        let before = bucket.snapshot();
        let error = format!("{:#}", files.publish(bucket, seed, export).unwrap_err());
        for part in [key, "already exists and differs", "new version", "differ)"] {
            assert!(error.contains(part), "{seed:?}: {part}: {error}");
        }
        assert_eq!(bucket.writes(), [""; 0], "{seed:?}");
        assert_eq!(bucket.snapshot(), before, "{seed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_changed_native_shard_under_the_same_pack_name_stops_the_publication() {
        let files = Files::new();
        for seed in MODES {
            let bucket = files.published(&export(1.0));
            assert_refused(&files, &bucket, seed, &export(0.5), SHARD);
            // A second try meets the same stored object.
            assert_refused(&files, &bucket, seed, &export(0.5), SHARD);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_manifest_that_differs_in_one_field_stops_before_the_catalog() {
        let files = Files::new();
        let changed = export(1.0).with_data(data! { revision: "revision-2" });
        for seed in MODES {
            let bucket = files.published(&export(1.0));
            assert_refused(&files, &bucket, seed, &changed, MANIFEST);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn equal_content_in_another_brotli_stream_stops_the_publication() {
        let files = Files::new();
        let compressed = |stream: &[u8]| {
            new!(Export {
                shard_name: "vectors-0000.f32",
                shard: b"validated original bytes".to_vec(),
                shard_brotli: Some(stream.to_vec()),
                revision: "revision-1",
            })
        };
        let first = compressed(b"\x83\x0b\x80validated original bytes\x03");
        let second = compressed(b"\x85\x0b\x80validated original bytes\x03");
        for seed in MODES {
            let bucket = files.published(&first);
            assert_refused(&files, &bucket, seed, &second, SHARD);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_equal_publication_reuses_all_data_and_manifests() {
        let files = Files::new();
        for seed in MODES {
            let bucket = files.published(&export(1.0));
            let before = bucket.snapshot();
            let (reused, skipped) = if seed.is_some() { (1, 2) } else { (3, 0) };
            assert_eq!(
                files.publish(&bucket, seed, &export(1.0)).unwrap(),
                Counts {
                    uploaded: 1,
                    reused,
                    skipped
                }
            );
            assert_eq!(bucket.writes(), [CATALOG]);
            assert_eq!(bucket.snapshot(), before);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_or_incomplete_listing_never_permits_a_write_over_an_object() {
        let files = Files::new();
        for omitted in [false, true] {
            let listing = |mut bucket: Bucket| {
                if omitted {
                    bucket.unlisted = BTreeSet::from([SHARD.to_owned(), ITEMS.to_owned()]);
                } else {
                    bucket.listing_fails = true;
                }
                bucket
            };
            let bucket = listing(files.published(&export(1.0)));
            assert_refused(&files, &bucket, Some(17), &export(0.5), SHARD);

            let bucket = listing(files.published(&export(1.0)));
            assert_eq!(
                files.publish(&bucket, Some(17), &export(1.0)).unwrap(),
                Counts {
                    uploaded: 1,
                    reused: 3,
                    skipped: 0
                }
            );
            assert_eq!(bucket.writes(), [CATALOG]);

            // A free key is still filled.
            let bucket = listing(files.earlier_release());
            assert_eq!(
                files.publish(&bucket, Some(17), &export(1.0)).unwrap(),
                Counts {
                    uploaded: 4,
                    ..Counts::default()
                }
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_check_that_never_completes_stops_without_a_write() {
        let files = Files::new();
        for seed in MODES {
            for (key, value) in [(SHARD, 0.5), (MANIFEST, 1.0)] {
                let bucket = files.published(&export(1.0));
                let before = bucket.snapshot();
                bucket.unreadable.lock().unwrap().insert(key.to_owned());
                let error = files.publish(&bucket, seed, &export(value)).unwrap_err();
                let error = format!("{error:#}");
                for part in [key, "no complete proof after 3 attempts", "stub read error"] {
                    assert!(error.contains(part), "{error}");
                }
                let checks = bucket.calls();
                let checks = checks
                    .iter()
                    .filter(|call| **call == format!("check:{key}"));
                assert_eq!(checks.count(), 3);
                assert_eq!(bucket.writes(), [""; 0]);
                assert_eq!(bucket.snapshot(), before);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_restart_with_the_same_files_completes_an_interrupted_publication() {
        let files = Files::new();
        let wanted = files.published(&export(1.0)).snapshot();
        for seed in MODES {
            // One write each for two data objects, the manifest and the catalog.
            for writes in 0..4 {
                let bucket = files.earlier_release();
                let catalog = bucket.snapshot()[CATALOG].clone();
                *bucket.writes_left.lock().unwrap() = Some(writes);
                assert!(files.publish(&bucket, seed, &export(1.0)).is_err());
                assert_eq!(bucket.writes().len(), writes);
                assert_eq!(bucket.snapshot()[CATALOG], catalog);

                *bucket.writes_left.lock().unwrap() = None;
                files.publish(&bucket, seed, &export(1.0)).unwrap();
                let mut written = bucket.writes();
                assert_eq!(written.last().unwrap(), CATALOG);
                written.sort();
                assert_eq!(written, [CATALOG, ITEMS, SHARD, MANIFEST]);
                assert_eq!(bucket.snapshot(), wanted);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_restart_with_changed_files_stops_at_the_first_upload() {
        let files = Files::new();
        for seed in MODES {
            // The interruption comes before the manifest or before the catalog.
            for writes in [2, 3] {
                let bucket = files.earlier_release();
                *bucket.writes_left.lock().unwrap() = Some(writes);
                assert!(files.publish(&bucket, seed, &export(1.0)).is_err());
                *bucket.writes_left.lock().unwrap() = None;
                bucket.calls.lock().unwrap().clear();
                assert_refused(&files, &bucket, seed, &export(0.5), SHARD);
                assert_eq!(bucket.snapshot()[SHARD].bytes, 1.0_f32.to_le_bytes());
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unrelated_models_stay_in_the_catalog_after_a_publication_and_after_a_stop() {
        let files = Files::new();
        for seed in MODES {
            let bucket = files.earlier_release();
            files.publish(&bucket, seed, &export(1.0)).unwrap();
            let expected = serde_json::json!([
                {"model_key": "unrelated", "latest_pack_id": "kept"},
                {"model_key": "model", "latest_pack_id": "pack",
                    "manifest_url": "models/model/packs/pack/manifest.json"},
            ]);
            let models = |bucket: &Bucket| {
                let catalog = &bucket.snapshot()[CATALOG];
                serde_json::from_slice::<serde_json::Value>(&catalog.bytes).unwrap()["models"]
                    .clone()
            };
            assert_eq!(models(&bucket), expected);
            bucket.calls.lock().unwrap().clear();
            assert_refused(&files, &bucket, seed, &export(0.5), SHARD);
            assert_eq!(models(&bucket), expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_file_name_that_wrangler_reads_in_another_way_stops_before_any_request() {
        let files = Files::new();
        for seed in MODES {
            for shard_name in [
                "vectors#1.f32",
                "vectors%201.f32",
                "vectors\\1.f32",
                "vectors 1.f32",
                "vectors-é.f32",
            ] {
                let bucket = files.published(&export(1.0));
                let export = export(0.5).with_data(data! { shard_name: shard_name });
                let error = files.publish(&bucket, seed, &export).unwrap_err();
                assert!(format!("{error:#}").contains(shard_name), "{error:#}");
                assert_eq!(bucket.calls(), [""; 0]);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_lost_acknowledgment_does_not_repeat_the_write() {
        let files = Files::new();
        let object = files.object("packs/data.f16");
        for seed in MODES {
            let bucket = Bucket::default();
            *bucket.lose_acknowledgment.lock().unwrap() = true;
            assert_eq!(
                run(&bucket, std::slice::from_ref(&object), seed).unwrap(),
                Counts {
                    reused: 1,
                    ..Counts::default()
                }
            );
            assert_eq!(bucket.writes(), ["packs/data.f16"]);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_catalog_name_inside_a_batch_gives_no_right_to_replace_it() {
        let files = Files::new();
        let object = files.object("packs/models/model/catalog.json");
        for seed in MODES {
            let bucket =
                Bucket::holding(&[&object.clone().with_data(data! { content_encoding: None })]);
            let error = run(&bucket, std::slice::from_ref(&object), seed).unwrap_err();
            assert!(format!("{error:#}").contains("stub headers differ"));
            assert_eq!(bucket.writes(), [""; 0]);
        }
        // The family catalog itself cannot be part of a batch.
        assert!(crate::r2_batch("packs", vec![files.object(CATALOG)]).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r4_live_snake_case_listing_parses_the_reviewed_skip_proof() {
        let value = r#"{"key":"packs/items.json","etag":"3503455e520328d564c05beb0020a517",
            "last_modified":"2026-10-31","size":508332,
            "http_metadata":{"cacheControl":"public, max-age=31536000, immutable","contentType":"application/json; charset=utf-8"},
            "custom_metadata":{},"storage_class":"Standard"}"#;
        let live: LiveMetadata = serde_json::from_str(value).unwrap();
        let object = R2UploadObject::from_data(data!(R2UploadObject {
            local_path: "unused".into(),
            object_key: "packs/items.json".to_owned(),
            content_type: "application/json; charset=utf-8",
            content_encoding: None,
            role: R2ObjectRole::Data,
        }));
        let proof = metadata_proof(&live, &object)
            .expect("the supplied live entry must qualify for a local byte comparison");
        assert_eq!(proof.size, 508332);
        assert_eq!(
            proof.md5,
            [
                0x35, 0x03, 0x45, 0x5e, 0x52, 0x03, 0x28, 0xd5, 0x64, 0xc0, 0x5b, 0xeb, 0x00, 0x20,
                0xa5, 0x17
            ]
        );
        let mut wrong: serde_json::Value = serde_json::from_str(value).unwrap();
        let http = wrong
            .as_object_mut()
            .unwrap()
            .remove("http_metadata")
            .unwrap();
        wrong["httpMetadata"] = http;
        assert!(metadata_proof(&serde_json::from_value(wrong).unwrap(), &object).is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn matching_data_is_actually_skipped_and_sampled_before_the_manifest_and_catalog() {
        let files = Files::new();
        let objects = [
            files.object("packs/manifest.json"),
            files.object("packs/corpora/vlacku-en/vectors.f16"),
        ];
        let bucket = Bucket::holding(&[&objects[1]]);
        let mut session = session(&bucket, Some(17));
        session
            .batch("stub-bucket", &batch("packs", &objects))
            .unwrap();
        session
            .finish("stub-bucket", &files.object(CATALOG))
            .unwrap();
        assert_eq!(
            counts(&session),
            Counts {
                uploaded: 2,
                reused: 0,
                skipped: 1
            }
        );
        assert_eq!(
            bucket.calls(),
            [
                "list:packs/",
                "check:packs/corpora/vlacku-en/vectors.f16",
                "check:packs/manifest.json",
                "put:packs/manifest.json",
                "check:packs/manifest.json",
                "put:packs/catalog.json",
                "check:packs/catalog.json",
            ]
        );
        assert_eq!(corpus_group("packs", &objects[1].object_key), "vlacku-en");
        assert_eq!(corpus_group("packs", CATALOG), "shared");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_incomplete_or_different_listing_proof_gets_the_full_check() {
        let files = Files::new();
        let object = files.object("packs/data.f16");
        let original = metadata(&object);
        let mut variants = Vec::new();
        let mut wrong = original.clone();
        wrong.size = Some(original.size.unwrap() + 1);
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.etag = Some("00000000000000000000000000000000".to_owned());
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.etag.as_mut().unwrap().push_str("-2");
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.etag = None;
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.size = None;
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata = None;
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata.as_mut().unwrap().content_type = None;
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata.as_mut().unwrap().cache_control = None;
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata.as_mut().unwrap().content_encoding = None;
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata.as_mut().unwrap().content_type = Some("text/plain".to_owned());
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata.as_mut().unwrap().cache_control = Some("no-cache".to_owned());
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.http_metadata.as_mut().unwrap().content_encoding = Some("gzip".to_owned());
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.etag = Some(base16ct::lower::encode_string(&Md5::digest(
            b"validated original bytes",
        )));
        variants.push(wrong);
        let mut wrong = original.clone();
        wrong.etag = Some(format!("\"{}\"", original.etag.unwrap()));
        variants.push(wrong);
        for (case, wrong) in variants.into_iter().enumerate() {
            assert_full_check(&object, wrong, &format!("case {case}"));
        }
    }

    /// Assert that a listing entry proves nothing, so the stored object itself decides.
    #[requires(true)]
    #[ensures(true)]
    fn assert_full_check(object: &R2UploadObject, listed: LiveMetadata, case: &str) {
        let bucket = Bucket {
            listed: BTreeMap::from([(object.object_key.clone(), listed)]),
            ..Bucket::holding(&[object])
        };
        assert_eq!(
            run(&bucket, std::slice::from_ref(object), Some(17)).unwrap(),
            Counts {
                reused: 1,
                ..Counts::default()
            },
            "{case}"
        );
        assert_eq!(
            bucket.calls(),
            ["list:packs/", "check:packs/data.f16"],
            "{case}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_default_mode_checks_each_object_without_a_listing() {
        let files = Files::new();
        let object = files.object("packs/data.f16");
        let bucket = Bucket::holding(&[&object]);
        assert_eq!(
            run(&bucket, std::slice::from_ref(&object), None).unwrap(),
            Counts {
                reused: 1,
                ..Counts::default()
            }
        );
        assert_eq!(bucket.calls(), ["check:packs/data.f16"]);
        let bucket = Bucket::default();
        assert_eq!(
            run(&bucket, std::slice::from_ref(&object), None).unwrap(),
            Counts {
                uploaded: 1,
                ..Counts::default()
            }
        );
        assert_eq!(
            bucket.calls(),
            [
                "check:packs/data.f16",
                "put:packs/data.f16",
                "check:packs/data.f16"
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn all_prefix_data_precedes_every_manifest_and_catalog() {
        let files = Files::new();
        let first = [
            files.object("packs/data.f16"),
            files.object("packs/manifest.json"),
        ];
        let second = [
            files.object("models/data.f16"),
            files.object("models/manifest.json"),
        ];
        let bucket = Bucket::holding(&[&first[0]]);
        let mut session = session(&bucket, Some(17));
        session
            .batch("stub-bucket", &batch("packs", &first))
            .unwrap();
        assert_eq!(bucket.calls(), ["list:packs/", "check:packs/data.f16"]);
        session
            .batch("stub-bucket", &batch("models", &second))
            .unwrap();
        session
            .finish("stub-bucket", &files.object(CATALOG))
            .unwrap();
        assert_eq!(
            bucket.writes(),
            [
                "models/data.f16",
                "packs/manifest.json",
                "models/manifest.json",
                "packs/catalog.json"
            ]
        );
        let totals = session.totals.lock().unwrap();
        assert_eq!(
            totals.keys().map(String::as_str).collect::<Vec<_>>(),
            ["models", "packs"]
        );
        assert_eq!(
            totals["models"]["shared"],
            Counts {
                uploaded: 2,
                ..Counts::default()
            }
        );
        assert_eq!(
            totals["packs"]["shared"],
            Counts {
                uploaded: 2,
                reused: 0,
                skipped: 1
            }
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_later_prefix_sample_failure_leaves_earlier_manifests_unpublished() {
        let files = Files::new();
        let first = [
            files.object("packs/data.f16"),
            files.object("packs/manifest.json"),
        ];
        let second = [
            files.object("models/data.f16"),
            files.object("models/manifest.json"),
        ];
        let bucket = Bucket::holding(&[&first[0], &second[0]]);
        let mut session = session(&bucket, Some(17));
        session
            .batch("stub-bucket", &batch("packs", &first))
            .unwrap();
        bucket
            .unreadable
            .lock()
            .unwrap()
            .insert("models/data.f16".to_owned());
        assert!(
            session
                .batch("stub-bucket", &batch("models", &second))
                .is_err()
        );
        assert_eq!(
            bucket.calls(),
            [
                "list:packs/",
                "check:packs/data.f16",
                "list:models/",
                "check:models/data.f16"
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_or_duplicate_keys_stop_before_any_remote_operation() {
        let files = Files::new();
        let object = files.object("packs/data.f16");
        let bucket = Bucket::default();
        assert!(run(&bucket, &[object.clone(), object], Some(23)).is_err());
        assert!(run(&bucket, &[files.object("other-prefix/data.f16")], Some(23)).is_err());
        assert!(bucket.calls().is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn absent_encoding_on_an_unencoded_upload_skips_and_samples() {
        let files = Files::new();
        let mut data = files.object("packs/data.f16").into_data();
        data.content_encoding = None;
        let object = R2UploadObject::from_data(data);
        let value = serde_json::to_value(metadata(&object)).unwrap();
        assert!(value["http_metadata"].get("contentEncoding").is_none());
        let bucket = Bucket {
            listed: BTreeMap::from([(
                object.object_key.clone(),
                serde_json::from_value(value).unwrap(),
            )]),
            ..Bucket::holding(&[&object])
        };
        assert_eq!(
            run(&bucket, &[object], Some(23)).unwrap(),
            Counts {
                skipped: 1,
                ..Counts::default()
            }
        );
        assert_eq!(bucket.calls(), ["list:packs/", "check:packs/data.f16"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn present_encoding_requires_an_exact_nonempty_match() {
        let files = Files::new();
        for planned in [None, Some("br")] {
            let object = files
                .object("packs/data.f16")
                .with_data(data! { content_encoding: planned });
            for stored in ["gzip", "BR", "identity", ""] {
                let mut live = metadata(&object);
                live.http_metadata.as_mut().unwrap().content_encoding = Some(stored.to_owned());
                assert_full_check(
                    &object,
                    live,
                    &format!("planned={planned:?}, stored={stored:?}"),
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn missing_http_metadata_on_an_unencoded_upload_gets_the_full_check() {
        let files = Files::new();
        let object = files
            .object("packs/data.f16")
            .with_data(data! { content_encoding: None });
        let mut value = serde_json::to_value(metadata(&object)).unwrap();
        value.as_object_mut().unwrap().remove("http_metadata");
        assert_full_check(
            &object,
            serde_json::from_value(value).unwrap(),
            "no http_metadata",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_null_encoding_is_not_an_absent_encoding_field() {
        let files = Files::new();
        let object = files.object("packs/data.f16");
        let mut value = serde_json::to_value(metadata(&object)).unwrap();
        value["http_metadata"]["contentEncoding"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<LiveMetadata>(value).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_sample_that_differs_from_its_listing_stops_the_batch() {
        let files = Files::new();
        let object = files.object("packs/data.f16");
        let other = object
            .clone()
            .with_data(data! { content_type: "text/plain" });
        let bucket = Bucket {
            listed: BTreeMap::from([(object.object_key.clone(), metadata(&object))]),
            ..Bucket::holding(&[&other])
        };
        let error = run(&bucket, &[object], Some(19)).unwrap_err();
        assert!(format!("{error:#}").contains("stub headers differ"));
        assert_eq!(bucket.calls(), ["list:packs/", "check:packs/data.f16"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sample_size_is_bounded_and_seed_is_reproducible_across_input_order() {
        assert_eq!(sample_size(0), 0);
        assert_eq!(sample_size(1), 1);
        assert_eq!(sample_size(19), 19);
        assert_eq!(sample_size(20), 20);
        assert_eq!(sample_size(2001), 21);
        let files = Files::new();
        let mut objects = (0..101)
            .map(|index| files.object(&format!("packs/{index:04}.f16")))
            .collect::<Vec<_>>();
        let first = Bucket::holding(&objects.iter().collect::<Vec<_>>());
        assert_eq!(
            run(&first, &objects, Some(123)).unwrap(),
            Counts {
                skipped: 101,
                ..Counts::default()
            }
        );
        let second = Bucket::holding(&objects.iter().collect::<Vec<_>>());
        objects.reverse();
        run(&second, &objects, Some(123)).unwrap();
        let first_calls = first.calls();
        assert_eq!(first_calls, second.calls());
        assert_eq!(
            first_calls
                .iter()
                .filter(|call| call.starts_with("check:"))
                .count(),
            20
        );
        assert!(first.writes().is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn publication_flags_are_opt_in_and_seed_requires_the_mode() {
        use clap::Parser;
        for command in [
            "publish-web-embeddings-r2",
            "publish-f2llm-webgpu-r2",
            "publish-gguf-embeddings-r2",
        ] {
            assert!(crate::Cli::try_parse_from(["xtask-full", command]).is_ok());
            assert!(
                crate::Cli::try_parse_from([
                    "xtask-full",
                    command,
                    "--skip-unchanged",
                    "--skip-sample-seed",
                    "123"
                ])
                .is_ok()
            );
            assert!(
                crate::Cli::try_parse_from(["xtask-full", command, "--skip-sample-seed", "123"])
                    .is_err()
            );
        }
        assert!(!Options::default().skip_unchanged);
        assert_eq!(
            corpus_group(
                "packs",
                "packs/models/m/spaces/s/packs/p/corpora/cukta/items.json"
            ),
            "cukta"
        );
        assert_eq!(
            corpus_group(
                "packs",
                "packs/models/m/packs/p/corpora/vlacku-en/items.json"
            ),
            "vlacku-en"
        );
        assert_eq!(
            corpus_group("packs", "packs/models/corpora/tensors/shard.bin"),
            "shared"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_md5_requires_exactly_32_hex_digits_and_hashes_encoded_bytes() {
        let expected = [
            0xd4, 0x1d, 0x8c, 0xd9, 0x8f, 0x00, 0xb2, 0x04, 0xe9, 0x80, 0x09, 0x98, 0xec, 0xf8,
            0x42, 0x7e,
        ];
        assert_eq!(
            plain_md5("d41d8cd98f00b204e9800998ecf8427e"),
            Some(expected)
        );
        assert_eq!(
            plain_md5("D41D8CD98F00B204E9800998ECF8427E"),
            Some(expected)
        );
        let signed = format!("+a{}", "00".repeat(15));
        let negative = format!("-a{}", "00".repeat(15));
        let letter = format!("g0{}", "00".repeat(15));
        let mut spaced = format!(" {}", "ab".repeat(15));
        spaced.push('c');
        let fullwidth = format!("\u{FF10}\u{FF10}{}", "00".repeat(13));
        let arabic = format!("\u{0660}{}", "0".repeat(30));
        for text in [
            "",
            "+a",
            "-a",
            "a",
            "abc",
            "g0",
            " a",
            "a ",
            "aa\n",
            "\u{0660}0",
            "\u{FF10}\u{FF10}",
            "d41d8cd98f00b204e9800998ecf8427e-1",
            "W/\"d41d8cd98f00b204e9800998ecf8427e\"",
        ] {
            assert_ne!(text.len(), 32, "{text:?}");
            assert!(plain_md5(text).is_none(), "accepted {text:?}");
        }
        for text in [
            signed.as_str(),
            negative.as_str(),
            letter.as_str(),
            spaced.as_str(),
            fullwidth.as_str(),
            arabic.as_str(),
            "gggggggggggggggggggggggggggggggg",
        ] {
            assert_eq!(text.len(), 32, "{text:?}");
            assert!(plain_md5(text).is_none(), "accepted {text:?}");
        }
        let files = Files::new();
        let object = files.object("packs/data.f16");
        let proof = local_proof(&object.local_path).unwrap();
        assert_eq!(proof.size, 28);
        assert_ne!(
            proof.md5,
            <[u8; 16]>::from(Md5::digest(b"validated original bytes"))
        );
    }
}
