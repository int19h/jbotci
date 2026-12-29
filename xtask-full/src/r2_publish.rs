use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_interrupt::{Clock, PollableChild, SystemClock};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::R2UploadObject;
#[cfg(test)]
use crate::R2UploadObjectData;
use crate::r2_skip::{LiveMetadata, StoredObject, StoredObjectData, local_proof_with};

const WRANGLER_VERSION: &str = "4.149.0";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(180);
pub(super) const ATTEMPTS: usize = 3;
pub(super) const RETRY_BACKOFF: Duration = Duration::from_secs(2);
static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

#[invariant(account.len() == 32 && account.bytes().all(|byte| byte.is_ascii_hexdigit()))]
pub(super) struct Verifier {
    script: PathBuf,
    account: String,
    scratch: PathBuf,
}

impl Verifier {
    #[requires(true)]
    #[ensures(ret.as_ref().map_or(true, |reader| !reader.account.is_empty()))]
    pub(super) fn from_env() -> Result<Self> {
        require_unix_host(cfg!(unix))?;
        let account = std::env::var("CLOUDFLARE_ACCOUNT_ID")
            .context("Set CLOUDFLARE_ACCOUNT_ID before R2 access")?;
        if account.len() != 32 || !account.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            bail!("CLOUDFLARE_ACCOUNT_ID must contain 32 hexadecimal digits");
        }
        let install = PathBuf::from(std::env::var_os("JBOTCI_R2_WRANGLER_DIR")
            .context("Set JBOTCI_R2_WRANGLER_DIR to the pinned Wrangler installation. See docs/embedding-publish.md")?);
        let package = install.join("node_modules/wrangler");
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(package.join("package.json"))?)?;
        if metadata["name"] != "wrangler" || metadata["version"] != WRANGLER_VERSION {
            bail!("The publisher requires Wrangler {WRANGLER_VERSION}");
        }
        let script = package.join("wrangler-dist/cli.js").canonicalize()?;
        let scratch = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target"))
            .join("r2-readback");
        Ok(Self::from_data(data!(Verifier {
            script: script,
            account: account,
            scratch: scratch,
        })))
    }

    #[requires(!bucket.trim().is_empty())]
    #[ensures(true)]
    pub(super) fn verify_existing(
        &self,
        bucket: &str,
        object: &R2UploadObject,
        report: impl Fn(&VerificationFacts),
    ) -> Result<()> {
        let expected = fingerprint(&object.local_path)?;
        self.verify_with_readback(
            object,
            &expected,
            |downloaded, metadata| self.read_existing(bucket, object, downloaded, metadata),
            report,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn verify_with_readback(
        &self,
        object: &R2UploadObject,
        expected: &Fingerprint,
        readback: impl FnOnce(&Path, &Path) -> Result<()>,
        report: impl Fn(&VerificationFacts),
    ) -> Result<()> {
        let result = self
            .compare_stored(object, expected, readback)
            .and_then(|facts| facts.context("the object does not exist"));
        match result {
            Ok(facts) => {
                report(&facts);
                facts.require_match(object)
            }
            Err(error) => {
                report(&VerificationFacts::unavailable());
                Err(error).with_context(|| {
                    format!("R2 object `{}` verification failed", object.object_key)
                })
            }
        }
    }

    /// Read the stored object and compare it with the local file.
    /// `None` means that the key does not exist.
    #[requires(true)]
    #[ensures(true)]
    fn compare_stored(
        &self,
        object: &R2UploadObject,
        expected: &Fingerprint,
        readback: impl FnOnce(&Path, &Path) -> Result<()>,
    ) -> Result<Option<VerificationFacts>> {
        let temporary = Readback::new(&self.scratch)?;
        let downloaded = temporary.path.join("object");
        let metadata = temporary.path.join("metadata.json");
        readback(&downloaded, &metadata)?;
        match readback_receipt(&metadata, object)? {
            ReadbackReceipt::Absent { absent } if absent == object.object_key => Ok(None),
            ReadbackReceipt::Absent { .. } => bail!("the read-back names another object key"),
            ReadbackReceipt::Present(metadata) => {
                verification_facts(object, expected, &downloaded, &metadata).map(Some)
            }
        }
    }

    #[requires(!bucket.trim().is_empty())]
    #[ensures(true)]
    fn read_existing(
        &self,
        bucket: &str,
        object: &R2UploadObject,
        downloaded: &Path,
        metadata: &Path,
    ) -> Result<()> {
        let mut get = self.node_command();
        get.arg("-e")
            .arg(concat!(
                include_str!("r2_readback.cjs"),
                "\nmain(process.argv.slice(1)).catch(reportReadbackError);"
            ))
            .arg(&self.script)
            .arg(&self.account)
            .arg(bucket.trim())
            .arg(&object.object_key)
            .arg(object.content_encoding.unwrap_or("identity"))
            .arg(downloaded)
            .arg(metadata);
        run_readback(&mut get, COMMAND_TIMEOUT).context("R2 read-back failed")
    }

    #[requires(!bucket.is_empty() && !prefix.is_empty())]
    #[ensures(true)]
    pub(super) fn live_metadata(
        &self,
        bucket: &str,
        prefix: &str,
    ) -> Result<std::collections::BTreeMap<String, crate::r2_skip::LiveMetadata>> {
        let temporary = Readback::new(&self.scratch)?;
        let output = temporary.path.join("live.json");
        let mut list = self.node_command();
        list.arg("-e")
            .arg(concat!(include_str!("r2_readback.cjs"), "\nmetadataMain(process.argv.slice(1)).catch(() => { console.error('R2 live metadata request failed'); process.exitCode = 1; });"))
            .arg(&self.script).arg(&self.account).arg(bucket).arg(prefix).arg(&output);
        run_bounded(&mut list, COMMAND_TIMEOUT).context("R2 live metadata failed")?;
        let objects: Vec<crate::r2_skip::LiveMetadata> =
            serde_json::from_slice(&fs::read(output)?)?;
        let mut metadata = std::collections::BTreeMap::new();
        for object in objects {
            if metadata.insert(object.key.clone(), object).is_some() {
                bail!("R2 returned duplicate live metadata keys");
            }
        }
        Ok(metadata)
    }

    #[requires(true)]
    #[ensures(true)]
    fn node_command(&self) -> Command {
        let mut command = Command::new("node");
        configure_child_environment(&mut command, &self.account);
        command.stdin(Stdio::null());
        command
    }
}

// The verifier exposes only reads. Only this separate type can construct an R2 put command.
#[invariant(true)]
pub(super) struct Publisher {
    reader: Verifier,
}

impl Publisher {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn from_env() -> Result<Self> {
        Ok(Self {
            reader: Verifier::from_env()?,
        })
    }

    /// Compare the stored object with the local file. This method makes one attempt and never writes.
    /// An error means that the proof is incomplete.
    #[requires(!bucket.trim().is_empty())]
    #[ensures(true)]
    pub(super) fn check(&self, bucket: &str, object: &R2UploadObject) -> Result<StoredObject> {
        self.check_with_readback(object, |downloaded, metadata| {
            self.reader
                .read_existing(bucket, object, downloaded, metadata)
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn check_with_readback(
        &self,
        object: &R2UploadObject,
        readback: impl FnOnce(&Path, &Path) -> Result<()>,
    ) -> Result<StoredObject> {
        let expected = fingerprint(&object.local_path)?;
        let Some(facts) = self.reader.compare_stored(object, &expected, readback)? else {
            return Ok(new!(StoredObject::Absent));
        };
        Ok(match facts.difference() {
            None => new!(StoredObject::Equal),
            Some(difference) => new!(StoredObject::Different { difference }),
        })
    }

    #[requires(!bucket.is_empty() && !prefix.is_empty())]
    #[ensures(true)]
    pub(super) fn live_metadata(
        &self,
        bucket: &str,
        prefix: &str,
    ) -> Result<std::collections::BTreeMap<String, LiveMetadata>> {
        self.reader.live_metadata(bucket, prefix)
    }

    /// Send one write. This replaces whatever the key holds, so `r2_skip` decides when it is allowed.
    #[requires(!bucket.trim().is_empty())]
    #[ensures(true)]
    pub(super) fn upload(&self, bucket: &str, object: &R2UploadObject) -> Result<()> {
        let mut put = self.reader.node_command();
        put.arg(&self.reader.script)
            .args(["r2", "object", "put"])
            .arg(format!("{}/{}", bucket.trim(), object.object_key))
            .arg("--file")
            .arg(&object.local_path)
            .args([
                "--content-type",
                object.content_type,
                "--cache-control",
                object.role.cache_control(),
                "--remote",
                "--force",
            ]);
        if let Some(encoding) = object.content_encoding {
            put.args(["--content-encoding", encoding]);
        }
        run_bounded(&mut put, COMMAND_TIMEOUT).context("R2 upload failed")
    }
}

#[requires(true)]
#[ensures(ret.is_ok() == is_unix)]
fn require_unix_host(is_unix: bool) -> Result<()> {
    if !is_unix {
        bail!("R2 access requires a Unix host. Use Linux or macOS.");
    }
    Ok(())
}

#[requires(!account.is_empty())]
#[ensures(true)]
fn configure_child_environment(command: &mut Command, account: &str) {
    command
        .env("CLOUDFLARE_ACCOUNT_ID", account)
        .env("WRANGLER_WRITE_LOGS", "false")
        .env("WRANGLER_LOG", "log")
        .env("WRANGLER_LOG_SANITIZE", "true")
        .env("WRANGLER_SEND_METRICS", "false")
        .env("CI", "true")
        .env("NODE_V8_COVERAGE", "");
    for name in [
        "WRANGLER_LOG_PATH",
        "WRANGLER_OUTPUT_FILE_PATH",
        "WRANGLER_OUTPUT_FILE_DIRECTORY",
        "DEBUG",
        "NODE_DEBUG",
        "NODE_DEBUG_NATIVE",
        "NODE_OPTIONS",
        "SSLKEYLOGFILE",
        "LOG_STREAM",
        "LOG_TOKENS",
    ] {
        command.env_remove(name);
    }
}

#[invariant(true)]
#[derive(Deserialize)]
struct ReadbackMetadata {
    stored: LiveMetadata,
    body_encoding: Option<String>,
}

/// The two results of a complete read-back.
/// Absence has a field of its own, so a malformed receipt cannot read as a missing object.
#[invariant(::Absent { .. } => true)]
#[invariant(::Present(_) => true)]
#[derive(Deserialize)]
#[serde(untagged)]
enum ReadbackReceipt {
    Absent { absent: String },
    Present(ReadbackMetadata),
}

#[invariant(::Matched => true)]
#[invariant(::Mismatched => true)]
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
enum Fact {
    Matched,
    Mismatched { reason: String },
}

impl Fact {
    #[requires(true)]
    #[ensures(true)]
    fn from_result(result: Result<()>) -> Self {
        match result {
            Ok(()) => Self::Matched,
            Err(error) => Self::Mismatched {
                reason: format!("{error:#}"),
            },
        }
    }
}

#[invariant(true)]
#[derive(Debug, Serialize)]
pub(super) struct VerificationFacts {
    stored_size: Fact,
    stored_md5: Fact,
    encoding: Fact,
    content_type: Fact,
    cache_control: Fact,
    body_sha256: Fact,
}

impl VerificationFacts {
    #[requires(true)]
    #[ensures(true)]
    fn unavailable() -> Self {
        Self {
            stored_size: Fact::Mismatched {
                reason: "proof unavailable: read-back failed".to_owned(),
            },
            stored_md5: Fact::Mismatched {
                reason: "proof unavailable: read-back failed".to_owned(),
            },
            encoding: Fact::Mismatched {
                reason: "proof unavailable: read-back failed".to_owned(),
            },
            content_type: Fact::Mismatched {
                reason: "proof unavailable: read-back failed".to_owned(),
            },
            cache_control: Fact::Mismatched {
                reason: "proof unavailable: read-back failed".to_owned(),
            },
            body_sha256: Fact::Mismatched {
                reason: "proof unavailable: read-back failed".to_owned(),
            },
        }
    }

    /// Name every fact that does not match, or return `None` for an equal object.
    #[requires(true)]
    #[ensures(ret.is_none() == (matches!(&self.stored_size, Fact::Matched)
        && matches!(&self.stored_md5, Fact::Matched)
        && matches!(&self.encoding, Fact::Matched)
        && matches!(&self.content_type, Fact::Matched)
        && matches!(&self.cache_control, Fact::Matched)
        && matches!(&self.body_sha256, Fact::Matched)))]
    fn difference(&self) -> Option<String> {
        let differences = [
            ("stored size", &self.stored_size),
            ("stored MD5", &self.stored_md5),
            ("encoding", &self.encoding),
            ("content type", &self.content_type),
            ("cache policy", &self.cache_control),
            ("body SHA-256", &self.body_sha256),
        ]
        .into_iter()
        .filter_map(|(name, fact)| match fact {
            Fact::Matched => None,
            Fact::Mismatched { reason } => Some(format!("{name}: {reason}")),
        })
        .collect::<Vec<_>>();
        (!differences.is_empty()).then(|| differences.join("; "))
    }

    #[requires(true)]
    #[ensures(ret.is_ok() == self.difference().is_none())]
    fn require_match(&self, object: &R2UploadObject) -> Result<()> {
        if let Some(difference) = self.difference() {
            bail!("R2 object `{}`: {difference}", object.object_key);
        }
        Ok(())
    }
}

#[requires(true)]
#[ensures(true)]
fn verification_facts(
    object: &R2UploadObject,
    expected: &Fingerprint,
    downloaded: &Path,
    metadata: &ReadbackMetadata,
) -> Result<VerificationFacts> {
    let actual = fingerprint(downloaded)?;
    let check_key = || -> Result<()> {
        if metadata.stored.key != object.object_key {
            bail!("stored object key differs from the upload");
        }
        Ok(())
    };
    let stored_size = Fact::from_result((|| {
        check_key()?;
        if metadata.stored.stored_size()? != expected.size {
            bail!("stored size differs from the local upload file");
        }
        Ok(())
    })());
    let stored_md5 = Fact::from_result((|| {
        check_key()?;
        if metadata.stored.stored_md5()? != expected.md5 {
            bail!("stored MD5 differs from the local upload file");
        }
        Ok(())
    })());
    let encoding = Fact::from_result((|| {
        check_key()?;
        if metadata.stored.stored_encoding()? != object.content_encoding {
            bail!("stored Content-Encoding differs from the upload");
        }
        match (object.content_encoding, metadata.body_encoding.as_deref()) {
            (None, None) | (Some("br"), Some("br")) => Ok(()),
            (Some("br"), None | Some("identity")) => {
                bail!("R2 returned a decoded Brotli body. Exact stored bytes cannot be verified")
            }
            _ => bail!("R2 returned an unexpected Content-Encoding"),
        }
    })());
    let content_type = Fact::from_result((|| {
        check_key()?;
        let stored = metadata.stored.stored_content_type()?;
        if stored != object.content_type {
            bail!(
                "stored Content-Type {stored:?} differs from {:?}",
                object.content_type
            );
        }
        Ok(())
    })());
    let cache_control = Fact::from_result((|| {
        check_key()?;
        let stored = metadata.stored.stored_cache_control()?;
        if stored != object.role.cache_control() {
            bail!(
                "stored Cache-Control {stored:?} differs from {:?}",
                object.role.cache_control()
            );
        }
        Ok(())
    })());
    Ok(VerificationFacts {
        stored_size,
        stored_md5,
        encoding,
        content_type,
        cache_control,
        body_sha256: Fact::from_result(compare_fingerprint(expected, &actual)),
    })
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn verify_readback(
    object: &R2UploadObject,
    expected: &Fingerprint,
    downloaded: &Path,
    metadata: &ReadbackMetadata,
) -> Result<()> {
    verification_facts(object, expected, downloaded, metadata)?.require_match(object)
}

#[requires(true)]
#[ensures(true)]
fn readback_receipt(path: &Path, object: &R2UploadObject) -> Result<ReadbackReceipt> {
    serde_json::from_slice(&fs::read(path)?).map_err(|_| {
        anyhow::anyhow!(
            "R2 object `{}` has malformed read-back metadata",
            object.object_key
        )
    })
}

#[invariant(true)]
#[derive(Debug, PartialEq, Eq)]
struct Fingerprint {
    size: u64,
    digest: [u8; 32],
    md5: [u8; 16],
}

#[requires(true)]
#[ensures(true)]
fn fingerprint(path: &Path) -> Result<Fingerprint> {
    let mut digest = Sha256::new();
    let proof = local_proof_with(path, |bytes| digest.update(bytes))?;
    Ok(Fingerprint {
        size: proof.size,
        digest: digest.finalize().into(),
        md5: proof.md5,
    })
}

#[requires(true)]
#[ensures(ret.is_ok() == (expected == actual))]
fn compare_fingerprint(expected: &Fingerprint, actual: &Fingerprint) -> Result<()> {
    if expected != actual {
        bail!("R2 read-back size or SHA-256 digest differs from the source file");
    }
    Ok(())
}

#[requires(attempts > 0)]
#[ensures(true)]
pub(super) fn retry<T>(
    mut attempts: usize,
    mut backoff: Duration,
    mut operation: impl FnMut() -> Result<T>,
    mut sleep: impl FnMut(Duration),
) -> Result<T> {
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) => {
                attempts -= 1;
                if attempts == 0 {
                    return Err(error);
                }
                eprintln!(
                    "R2 attempt failed: {error:#}. Retry in {} seconds",
                    backoff.as_secs()
                );
                sleep(backoff);
                backoff = backoff.saturating_mul(2);
            }
        }
    }
}

#[requires(!timeout.is_zero())]
#[ensures(true)]
fn run_bounded(command: &mut Command, timeout: Duration) -> Result<()> {
    let mut child = spawn_bounded(command)?;
    wait_bounded(&mut child, timeout, &SystemClock)
}

#[requires(true)]
#[ensures(true)]
fn spawn_bounded(command: &mut Command) -> Result<std::process::Child> {
    require_unix_host(cfg!(unix))?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .spawn()
        .context("Cannot start the publisher command")
}

/// Turn one exit status into the command result.
#[requires(true)]
#[ensures(true)]
fn command_status(status: std::process::ExitStatus) -> Result<()> {
    if !status.success() {
        bail!("Publisher command failed with {status}");
    }
    Ok(())
}

/// Add one stop error to `result`.
/// The I/O error stays the source when `result` is success.
/// An earlier error stays the source, and the new text is the context.
#[requires(true)]
#[ensures(true)]
fn attach_stop_error(result: Result<()>, error: std::io::Error) -> Result<()> {
    match result {
        Ok(()) => {
            let message = error.to_string();
            Err(anyhow::Error::from(error).context(format!("the publisher stop failed: {message}")))
        }
        Err(cause) => Err(cause.context(format!("the publisher stop failed: {error}"))),
    }
}

/// Signal the process group of a leader that was already reaped or failed to poll.
/// Does not kill or poll the leader again.
#[requires(true)]
#[ensures(true)]
fn signal_publisher_group(child: &mut impl PollableChild, mut result: Result<()>) -> Result<()> {
    if let Err(error) = child.kill_group() {
        result = attach_stop_error(result, error);
    }
    result
}

/// Stop a running child and its process group.
/// The reap stops at `deadline`, and never later than one drain after the call.
/// An unreaped child stays unreaped.
/// Every non-absent stop error is attached to `result`.
#[requires(true)]
#[ensures(true)]
fn stop_publisher_child(
    child: &mut impl PollableChild,
    deadline: Instant,
    mut result: Result<()>,
    clock: &dyn Clock,
) -> Result<()> {
    let reap = jbotci_interrupt::reap_after_kill(child, deadline, true, clock);
    let (poll_error, kill_error, group_error) = match reap.into_data() {
        jbotci_interrupt::ReapAfterKillData::Reaped { group_error, .. } => {
            (None, None, group_error)
        }
        jbotci_interrupt::ReapAfterKillData::Unreaped {
            kill_error,
            group_error,
        } => (None, kill_error, group_error),
        jbotci_interrupt::ReapAfterKillData::PollFailed {
            error,
            kill_error,
            group_error,
        } => (Some(error), kill_error, group_error),
    };
    if let Some(error) = group_error {
        result = attach_stop_error(result, error);
    }
    if let Some(error) = kill_error {
        result = attach_stop_error(result, error);
    }
    if let Some(error) = poll_error {
        result = attach_stop_error(result, error);
    }
    result
}

#[invariant(command <= shared)]
struct PublisherDeadlines {
    command: Instant,
    shared: Instant,
}

#[requires(!timeout.is_zero())]
#[ensures(ret.command <= ret.shared)]
fn publisher_deadlines(clock: &dyn Clock, start: Instant, timeout: Duration) -> PublisherDeadlines {
    let shared = jbotci_interrupt::shared_drain_deadline(clock, start, timeout);
    let command = start
        .checked_add(timeout)
        .map_or(shared, |command| command.min(shared));
    new!(PublisherDeadlines { command, shared })
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublisherTimeoutStage {
    Command,
    Reader,
}

#[invariant(!duration.is_zero())]
#[derive(Debug)]
struct PublisherTimeout {
    stage: PublisherTimeoutStage,
    duration: Duration,
}

impl std::fmt::Display for PublisherTimeout {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Publisher command timed out after {} seconds",
            self.duration.as_secs_f64()
        )
    }
}

impl std::error::Error for PublisherTimeout {}

#[requires(!duration.is_zero())]
#[ensures(ret.stage == stage && ret.duration == duration)]
fn publisher_timeout(stage: PublisherTimeoutStage, duration: Duration) -> PublisherTimeout {
    new!(PublisherTimeout { stage, duration })
}

#[requires(!timeout.is_zero())]
#[ensures(true)]
fn wait_bounded(
    child: &mut impl PollableChild<Status = std::process::ExitStatus>,
    timeout: Duration,
    clock: &dyn Clock,
) -> Result<()> {
    let start = clock.now();
    let deadlines = publisher_deadlines(clock, start, timeout);
    match jbotci_interrupt::wait_until(child, deadlines.command, clock).into_data() {
        jbotci_interrupt::WaitStepData::Finished(status) => command_status(status),
        jbotci_interrupt::WaitStepData::TimedOut => {
            let stop = jbotci_interrupt::deadline_after_kill(deadlines.shared, clock.now());
            stop_publisher_child(
                child,
                stop,
                Err(publisher_timeout(PublisherTimeoutStage::Command, timeout).into()),
                clock,
            )
        }
        jbotci_interrupt::WaitStepData::TimedOutAfterExit => signal_publisher_group(
            child,
            Err(publisher_timeout(PublisherTimeoutStage::Command, timeout).into()),
        ),
        jbotci_interrupt::WaitStepData::Failed(error) => {
            signal_publisher_group(child, Err(error.into()))
        }
        jbotci_interrupt::WaitStepData::Continue { .. } => {
            unreachable!("wait_until never returns Continue")
        }
    }
}

#[invariant(true)]
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReadbackDiagnostic {
    Changed,
    Decoded,
    Metadata,
    Http,
    Io,
}

#[invariant(true)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiagnosticEnvelope {
    r2_readback_error: ReadbackDiagnostic,
    body_etag: Option<String>,
    stored_etag: Option<String>,
}

#[requires(bytes.len() <= 4096)]
#[ensures(ret.len() < 2048)]
fn redacted_readback_stderr(bytes: &[u8]) -> String {
    // ETag values are not credentials. Keep their bounded ASCII fields separate from arbitrary stderr.
    let Ok(value) = serde_json::from_slice::<DiagnosticEnvelope>(bytes) else {
        return "[redacted untrusted read-back stderr]".to_owned();
    };
    match (value.r2_readback_error, value.body_etag, value.stored_etag) {
        (ReadbackDiagnostic::Changed, Some(body), Some(stored))
            if body.len() <= 128 && body.is_ascii() && stored.len() <= 128 && stored.is_ascii() =>
        {
            format!(
                "R2 object changed between metadata and body reads; body ETag={}; stored ETag={}",
                serde_json::to_string(&body).expect("ASCII string serialization"),
                serde_json::to_string(&stored).expect("ASCII string serialization")
            )
        }
        (ReadbackDiagnostic::Decoded, None, None) => {
            "R2 returned a decoded Brotli body. Exact stored bytes cannot be verified".to_owned()
        }
        (ReadbackDiagnostic::Metadata, None, None) => {
            "R2 returned invalid or incomplete object metadata".to_owned()
        }
        (ReadbackDiagnostic::Http, None, None) => "R2 read-back HTTP request failed".to_owned(),
        (ReadbackDiagnostic::Io, None, None) => {
            "R2 read-back failed (untrusted details redacted)".to_owned()
        }
        _ => "[redacted untrusted read-back stderr]".to_owned(),
    }
}

/// Bytes drained from the read-back stderr pipe.
/// `error` is set when the pipe operation fails.
/// The buffer stops at 4096 bytes.
#[invariant(bytes.len() <= 4096)]
struct ReadbackDrain {
    bytes: Vec<u8>,
    error: Option<std::io::Error>,
}

/// A stderr worker failure.
/// An I/O error keeps its kind.
/// A panic keeps a non-empty text.
#[invariant(::Io(_) => true)]
#[invariant(::Panic(message) => !message.is_empty())]
enum ReadbackWorkerFault {
    Io(std::io::Error),
    Panic(String),
}

impl std::fmt::Display for ReadbackWorkerFault {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.as_data() {
            data!(ReadbackWorkerFault::Io(error)) => write!(formatter, "{error}"),
            data!(ReadbackWorkerFault::Panic(message)) => write!(formatter, "{message}"),
        }
    }
}

/// True when the stderr worker already failed.
/// A missing worker is not a failure.
/// An I/O error and a panic are both failures.
#[requires(true)]
#[ensures(true)]
fn worker_is_fault(worker: Option<&std::thread::Result<ReadbackDrain>>) -> bool {
    match worker {
        Some(Ok(drain)) => drain.error.is_some(),
        Some(Err(_)) => true,
        None => false,
    }
}

/// Join the child status with the stderr worker.
/// A worker error or panic fails the command.
/// The child status stays in the message.
/// Stderr bytes stay redacted.
/// An I/O error keeps its kind.
#[requires(match &worker {
    Ok(drain) => drain.bytes.len() <= 4096,
    Err(_) => true,
})]
#[ensures(true)]
fn combine_readback(child: Result<()>, worker: std::thread::Result<ReadbackDrain>) -> Result<()> {
    let (bytes, worker_error) = match worker {
        Ok(drain) => {
            let data = drain.into_data();
            (
                data.bytes,
                data.error.map(|error| new!(ReadbackWorkerFault::Io(error))),
            )
        }
        Err(payload) => (
            Vec::new(),
            Some(new!(ReadbackWorkerFault::Panic(
                jbotci_interrupt::panic_message(payload.as_ref(), "the worker panicked"),
            ))),
        ),
    };
    let redacted = redacted_readback_stderr(&bytes);
    match (child, worker_error) {
        (Ok(()), None) => Ok(()),
        (Ok(()), Some(error)) => {
            bail!("the read-back stderr worker failed: {error}")
        }
        (Err(error), None) => Err(error).context(format!("Read-back stderr: {redacted}")),
        (Err(error), Some(worker_error)) => Err(error).context(format!(
            "Read-back stderr: {redacted}; the read-back stderr worker failed: {worker_error}"
        )),
    }
}

/// The thread that drains the read-back stderr pipe.
/// Production uses the thread handle itself.
/// A test wraps the handle, so that the test can still join the thread after a failure.
/// `join` takes the reader by value, so the trait requires `Sized`.
#[bityzba::contract_trait]
trait ReadbackReader: Sized {
    /// True when the thread has finished.
    /// A later `join` then returns at once.
    #[requires(true)]
    #[ensures(true)]
    fn is_finished(&self) -> bool;

    /// Wait until the thread finishes, and return its drain or its panic.
    #[requires(true)]
    #[ensures(true)]
    fn join(self) -> std::thread::Result<ReadbackDrain>;
}

#[bityzba::contract_trait]
impl ReadbackReader for std::thread::JoinHandle<ReadbackDrain> {
    fn is_finished(&self) -> bool {
        std::thread::JoinHandle::is_finished(self)
    }

    fn join(self) -> std::thread::Result<ReadbackDrain> {
        std::thread::JoinHandle::join(self)
    }
}

/// Wait for the stderr reader.
/// The wait stops at `deadline`.
/// `None` means the reader did not finish.
/// A deadline that is already due returns at once.
#[requires(true)]
#[ensures(true)]
fn join_readback_reader(
    reader: impl ReadbackReader,
    deadline: Instant,
    clock: &dyn Clock,
) -> Option<std::thread::Result<ReadbackDrain>> {
    if reader.is_finished() {
        return Some(reader.join());
    }
    while let Some(pause) = jbotci_interrupt::poll_pause(clock.now(), deadline) {
        std::thread::sleep(pause);
        if reader.is_finished() {
            return jbotci_interrupt::remaining_before(clock.now(), deadline)
                .map(|_| reader.join());
        }
    }
    None
}

#[requires(!timeout.is_zero())]
#[ensures(true)]
fn run_readback(command: &mut Command, timeout: Duration) -> Result<()> {
    let data!(ReadbackChild { child, stderr }) = spawn_readback(command)?.into_data();
    let mut child = child;
    let reader = spawn_readback_reader(stderr);
    let result = wait_readback(&mut child, reader, timeout, &SystemClock)?;
    combine_readback(result.child, result.worker)
}

/// The child process and the stderr pipe taken from it.
/// `child.stderr` is `None` because the pipe is stored in `stderr`.
#[invariant(child.stderr.is_none())]
struct ReadbackChild {
    child: std::process::Child,
    stderr: std::process::ChildStderr,
}

#[requires(true)]
#[ensures(true)]
fn spawn_readback(command: &mut Command) -> Result<ReadbackChild> {
    require_unix_host(cfg!(unix))?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let stderr = child
        .stderr
        .take()
        .context("missing read-back stderr pipe")?;
    Ok(new!(ReadbackChild { child, stderr }))
}

#[invariant(true)]
struct ReadbackResult {
    child: Result<()>,
    worker: std::thread::Result<ReadbackDrain>,
}

/// Start the thread that drains `stderr`.
/// The thread keeps the first 4096 bytes and discards the rest.
#[requires(true)]
#[ensures(true)]
fn spawn_readback_reader(
    mut stderr: impl Read + Send + 'static,
) -> std::thread::JoinHandle<ReadbackDrain> {
    std::thread::spawn(move || {
        // Drain after the captured prefix, so verbose failures cannot block the child.
        let mut bytes = Vec::new();
        let error = match stderr.by_ref().take(4096).read_to_end(&mut bytes) {
            Ok(_) => match std::io::copy(&mut stderr, &mut std::io::sink()) {
                Ok(_) => None,
                Err(error) => Some(error),
            },
            Err(error) => Some(error),
        };
        new!(ReadbackDrain { bytes, error })
    })
}

/// Wait for the child and for its stderr `reader`.
#[requires(!timeout.is_zero())]
#[ensures(true)]
fn wait_readback(
    child: &mut impl PollableChild<Status = std::process::ExitStatus>,
    reader: impl ReadbackReader,
    timeout: Duration,
    clock: &dyn Clock,
) -> Result<ReadbackResult> {
    let mut reader = Some(reader);
    let mut worker_outcome = None;
    let start = clock.now();
    let deadlines = publisher_deadlines(clock, start, timeout);
    // Success keeps the shared drain deadline for the reader.
    // A stop uses the instant computed at the kill.
    let mut reader_deadline = deadlines.shared;
    let mut stopped = false;
    let mut result = loop {
        if worker_outcome.is_none() && reader.as_ref().is_some_and(|handle| handle.is_finished()) {
            worker_outcome = Some(reader.take().expect("the reader handle is present").join());
        }
        // The clock is read after the child poll returns.
        // The deadline is checked before that result is accepted.
        if worker_is_fault(worker_outcome.as_ref()) {
            stopped = true;
            let poll = jbotci_interrupt::poll_child(child);
            let stop = jbotci_interrupt::deadline_after_kill(deadlines.shared, clock.now());
            reader_deadline = stop;
            break match poll.into_data() {
                jbotci_interrupt::ChildPollData::Exited(status) => {
                    signal_publisher_group(child, command_status(status))
                }
                jbotci_interrupt::ChildPollData::Failed(error) => {
                    signal_publisher_group(child, Err(error.into()))
                }
                jbotci_interrupt::ChildPollData::Running
                | jbotci_interrupt::ChildPollData::Interrupted => stop_publisher_child(
                    child,
                    stop,
                    Err(anyhow::anyhow!("Publisher command is still running")),
                    clock,
                ),
            };
        }
        let poll = jbotci_interrupt::poll_child(child);
        let now = clock.now();
        match jbotci_interrupt::wait_step(poll, now, deadlines.command).into_data() {
            jbotci_interrupt::WaitStepData::Finished(status) => break command_status(status),
            jbotci_interrupt::WaitStepData::Continue { pause } => std::thread::sleep(pause),
            jbotci_interrupt::WaitStepData::TimedOut => {
                stopped = true;
                let stop = jbotci_interrupt::deadline_after_kill(deadlines.shared, clock.now());
                reader_deadline = stop;
                break stop_publisher_child(
                    child,
                    stop,
                    Err(publisher_timeout(PublisherTimeoutStage::Command, timeout).into()),
                    clock,
                );
            }
            jbotci_interrupt::WaitStepData::TimedOutAfterExit => {
                stopped = true;
                let stop = jbotci_interrupt::deadline_after_kill(deadlines.shared, clock.now());
                reader_deadline = stop;
                break signal_publisher_group(
                    child,
                    Err(publisher_timeout(PublisherTimeoutStage::Command, timeout).into()),
                );
            }
            jbotci_interrupt::WaitStepData::Failed(error) => {
                stopped = true;
                let stop = jbotci_interrupt::deadline_after_kill(deadlines.shared, clock.now());
                reader_deadline = stop;
                break signal_publisher_group(child, Err(error.into()));
            }
        }
    };
    // The success path already saw the leader exit.
    // The group kill is cleanup, and its error stays with the result.
    // A stop path already signaled the group.
    // The reader uses the shared deadline on success.
    // A stop uses the instant computed at the kill.
    // A grandchild in a new session keeps the pipe.
    // An expired reader keeps an existing command timeout.
    if !stopped {
        result = signal_publisher_group(child, result);
    }
    let worker_outcome = if let Some(outcome) = worker_outcome {
        outcome
    } else {
        let reader = reader.take().expect("the reader handle is present");
        match join_readback_reader(reader, reader_deadline, clock) {
            Some(outcome) => outcome,
            None => return Err(finish_reader_timeout(result, timeout)),
        }
    };
    Ok(ReadbackResult {
        child: result,
        worker: worker_outcome,
    })
}

/// Finish a reader that did not join.
/// A command that already timed out keeps that result.
/// The timeout sentence is not added a second time.
#[requires(!timeout.is_zero())]
#[ensures(true)]
fn finish_reader_timeout(result: Result<()>, timeout: Duration) -> anyhow::Error {
    let reader_timeout = publisher_timeout(PublisherTimeoutStage::Reader, timeout);
    match result {
        Ok(()) => reader_timeout.into(),
        Err(error)
            if error
                .downcast_ref::<PublisherTimeout>()
                .is_some_and(|cause| cause.stage == PublisherTimeoutStage::Command) =>
        {
            error
        }
        Err(error) => error.context(reader_timeout),
    }
}

#[invariant(true)]
struct Readback {
    path: PathBuf,
}
impl Readback {
    #[requires(true)]
    #[ensures(true)]
    fn new(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        loop {
            let path = root.join(format!(
                "{}-{}",
                std::process::id(),
                NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
}
impl Drop for Readback {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[cfg(unix)]
    #[invariant(true)]
    struct TestClock {
        now: std::sync::Mutex<Instant>,
        watchdog: Instant,
    }

    #[cfg(unix)]
    impl TestClock {
        #[requires(true)]
        #[ensures(true)]
        fn new() -> Self {
            let now = Instant::now();
            Self {
                now: std::sync::Mutex::new(now),
                watchdog: now + Duration::from_secs(60),
            }
        }

        #[requires(true)]
        #[ensures(true)]
        fn advance_to(&self, instant: Instant) {
            let mut now = self.now.lock().unwrap();
            assert!(instant >= *now);
            *now = instant;
        }
    }

    #[cfg(unix)]
    #[bityzba::contract_trait]
    impl Clock for TestClock {
        fn now(&self) -> Instant {
            assert!(
                Instant::now() < self.watchdog,
                "publisher test watchdog fired"
            );
            *self.now.lock().unwrap()
        }
    }

    #[cfg(unix)]
    #[invariant(true)]
    enum ChildEvent {
        Poll,
        GroupSignal,
    }

    /// Record child observations and clean up the owned group if a test fails.
    #[cfg(unix)]
    #[invariant(true)]
    struct ObservedChild<
        F: FnMut(ChildEvent),
        C: xtask_common::stub_io::BlockingChild = std::process::Child,
    > {
        child: C,
        observe: F,
        signalled: bool,
        reaped: bool,
        poll_failed: bool,
    }

    #[cfg(unix)]
    impl<F: FnMut(ChildEvent), C: xtask_common::stub_io::BlockingChild> ObservedChild<F, C> {
        #[requires(true)]
        #[ensures(!ret.signalled && !ret.reaped && !ret.poll_failed)]
        fn new(child: C, observe: F) -> Self {
            Self {
                child,
                observe,
                signalled: false,
                reaped: false,
                poll_failed: false,
            }
        }
    }

    #[cfg(unix)]
    #[bityzba::contract_trait]
    impl<F: FnMut(ChildEvent), C: xtask_common::stub_io::BlockingChild> PollableChild
        for ObservedChild<F, C>
    {
        type Status = C::Status;

        fn kill(&mut self) -> std::io::Result<()> {
            self.child.kill()
        }

        fn kill_group(&mut self) -> std::io::Result<()> {
            if self.poll_failed {
                return Ok(());
            }
            let result = self.child.kill_group();
            self.signalled = result.is_ok();
            (self.observe)(ChildEvent::GroupSignal);
            result
        }

        fn try_wait(&mut self) -> std::io::Result<Option<Self::Status>> {
            let result = self.child.try_wait();
            if matches!(result, Ok(Some(_))) {
                self.reaped = true;
            }
            if result
                .as_ref()
                .is_err_and(|error| error.kind() != std::io::ErrorKind::Interrupted)
            {
                self.poll_failed = true;
            }
            (self.observe)(ChildEvent::Poll);
            result
        }
    }

    #[cfg(unix)]
    impl<F: FnMut(ChildEvent), C: xtask_common::stub_io::BlockingChild> Drop for ObservedChild<F, C> {
        #[requires(true)]
        #[ensures(true)]
        fn drop(&mut self) {
            if !self.signalled || !self.reaped {
                let signal_group = !self.signalled;
                let reap = (!self.poll_failed).then(|| {
                    jbotci_interrupt::reap_after_kill(
                        self,
                        SystemClock.now() + jbotci_interrupt::DRAIN_AFTER_DEADLINE,
                        signal_group,
                        &SystemClock,
                    )
                });
                let cleanup = xtask_common::stub_io::finish_child_reap(&mut self.child, reap);
                if let Some(error) = cleanup.failure_text() {
                    xtask_common::stub_io::report_child_cleanup_failure(
                        "R2 child cleanup failed",
                        &error,
                    );
                }
            }
        }
    }

    #[cfg(unix)]
    #[invariant(true)]
    struct PipeHeldChild<'a> {
        child: std::process::Child,
        collected: &'a mut Option<std::process::ExitStatus>,
    }

    #[cfg(unix)]
    #[bityzba::contract_trait]
    impl PollableChild for PipeHeldChild<'_> {
        type Status = std::process::ExitStatus;

        fn kill_group(&mut self) -> std::io::Result<()> {
            // Keep the real child alive until a wait closes its stdin.
            Ok(())
        }

        fn kill(&mut self) -> std::io::Result<()> {
            Ok(())
        }

        fn try_wait(&mut self) -> std::io::Result<Option<Self::Status>> {
            self.child.try_wait()
        }
    }

    #[cfg(unix)]
    #[bityzba::contract_trait]
    impl xtask_common::stub_io::BlockingChild for PipeHeldChild<'_> {
        fn wait(&mut self) -> std::io::Result<Self::Status> {
            let status = self.child.wait()?;
            *self.collected = Some(status);
            Ok(status)
        }
    }

    #[cfg(unix)]
    impl Drop for PipeHeldChild<'_> {
        #[requires(true)]
        #[ensures(true)]
        fn drop(&mut self) {
            // A backstop for the fixture if ObservedChild skips its final wait.
            if self.collected.is_none()
                && let Err(error) = self.child.wait()
            {
                xtask_common::stub_io::report_child_cleanup_failure(
                    "R2 fixture cleanup failed",
                    &error.to_string(),
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn observed_child_drop_collects_after_the_bounded_reap_misses() {
        let child = spawn_bounded(
            Command::new("sh")
                .args(["-c", "read -r held; exit 42"])
                .stdin(std::process::Stdio::piped()),
        )
        .unwrap();
        let mut collected = None;
        let mut owner = ObservedChild::new(
            PipeHeldChild {
                child,
                collected: &mut collected,
            },
            |_| {},
        );
        assert!(owner.try_wait().unwrap().is_none());
        drop(owner);
        assert_eq!(
            collected.and_then(|status| status.code()),
            Some(42),
            "ObservedChild must collect the real exit status in its final wait"
        );
    }

    /// Own the reader until readback joins it or test cleanup takes over.
    #[cfg(unix)]
    #[invariant(true)]
    struct ReadbackReaderOwner {
        stop: Option<std::io::PipeWriter>,
        wake: std::io::PipeReader,
        reader: std::cell::RefCell<Option<std::thread::JoinHandle<ReadbackDrain>>>,
    }

    #[cfg(unix)]
    impl ReadbackReaderOwner {
        #[requires(true)]
        #[ensures(ret.as_ref().is_ok_and(|owner| owner.stop.is_some() && owner.reader.borrow().is_none()) || ret.is_err())]
        fn new() -> std::io::Result<Self> {
            let (wake, stop) = std::io::pipe()?;
            Ok(Self {
                stop: Some(stop),
                wake,
                reader: std::cell::RefCell::new(None),
            })
        }

        #[requires(self.stop.is_some() && self.reader.borrow().is_none())]
        #[requires(!timeout.is_zero())]
        #[ensures(true)]
        fn wait(
            &self,
            child: &mut impl PollableChild<Status = std::process::ExitStatus>,
            stderr: impl Read + std::os::fd::AsFd + Send + 'static,
            timeout: Duration,
            clock: &dyn Clock,
        ) -> Result<ReadbackResult> {
            let stderr = CancellableStderr {
                stderr,
                wake: self.wake.try_clone()?,
            };
            let reader = self.register(spawn_readback_reader(stderr));
            wait_readback(child, reader, timeout, clock)
        }

        #[requires(self.stop.is_some() && self.reader.borrow().is_none())]
        #[ensures(self.reader.borrow().is_some())]
        fn register(
            &self,
            reader: std::thread::JoinHandle<ReadbackDrain>,
        ) -> BorrowedReadbackReader<'_> {
            *self.reader.borrow_mut() = Some(reader);
            BorrowedReadbackReader { owner: self }
        }

        #[requires(true)]
        #[ensures(self.stop.is_none() && self.reader.borrow().is_none())]
        fn stop_and_join(&mut self) -> Option<std::thread::Result<ReadbackDrain>> {
            drop(self.stop.take());
            self.reader.get_mut().take().map(|reader| reader.join())
        }
    }

    #[cfg(unix)]
    impl Drop for ReadbackReaderOwner {
        #[requires(true)]
        #[ensures(self.stop.is_none() && self.reader.borrow().is_none())]
        fn drop(&mut self) {
            let _ = self.stop_and_join();
        }
    }

    /// Let readback poll and join the reader while the test keeps ownership.
    /// The owner holds the thread handle from `register` until `join` takes it.
    #[cfg(unix)]
    #[invariant(true)]
    struct BorrowedReadbackReader<'a> {
        owner: &'a ReadbackReaderOwner,
    }

    #[cfg(unix)]
    #[bityzba::contract_trait]
    impl ReadbackReader for BorrowedReadbackReader<'_> {
        fn is_finished(&self) -> bool {
            self.owner
                .reader
                .borrow()
                .as_ref()
                .is_some_and(|reader| reader.is_finished())
        }

        fn join(self) -> std::thread::Result<ReadbackDrain> {
            self.owner
                .reader
                .take()
                .expect("the test owns the stderr reader until readback joins it")
                .join()
        }
    }

    /// Wait for input or for the test to close its cancellation pipe.
    #[cfg(unix)]
    #[invariant(true)]
    struct CancellableStderr<R> {
        stderr: R,
        wake: std::io::PipeReader,
    }

    #[cfg(unix)]
    impl<R: Read + std::os::fd::AsFd> Read for CancellableStderr<R> {
        #[requires(true)]
        #[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|n| *n <= buffer.len()))]
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            use std::os::fd::AsRawFd;

            if buffer.is_empty() {
                return Ok(0);
            }
            let mut descriptors = [
                libc::pollfd {
                    fd: self.wake.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.stderr.as_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            if unsafe {
                libc::poll(
                    descriptors.as_mut_ptr(),
                    descriptors.len() as libc::nfds_t,
                    -1,
                )
            } < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if descriptors[0].revents != 0 {
                return Ok(0);
            }
            // The worker is the only reader. Data, EOF, or an error is ready.
            self.stderr.read(buffer)
        }
    }

    #[cfg(unix)]
    #[invariant(true)]
    struct ObservedStderr {
        stderr: std::process::ChildStderr,
        seen: Vec<u8>,
        ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    #[cfg(unix)]
    impl std::os::fd::AsFd for ObservedStderr {
        #[requires(true)]
        #[ensures(true)]
        fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
            self.stderr.as_fd()
        }
    }

    #[cfg(unix)]
    impl Read for ObservedStderr {
        #[requires(true)]
        #[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|n| *n <= buffer.len()))]
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let read = self.stderr.read(buffer)?;
            let take = read.min(b"FAKE_TOKEN".len().saturating_sub(self.seen.len()));
            self.seen.extend_from_slice(&buffer[..take]);
            if self.seen == b"FAKE_TOKEN" {
                self.ready.store(true, Ordering::Release);
            }
            Ok(read)
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_timeout_stage(error: &anyhow::Error, stage: PublisherTimeoutStage) {
        assert_eq!(
            error
                .downcast_ref::<PublisherTimeout>()
                .map(|cause| cause.stage),
            Some(stage),
            "{error:#}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn receipt(object: &R2UploadObject) -> serde_json::Value {
        use md5::Md5;
        let bytes = fs::read(&object.local_path).unwrap();
        let mut http = serde_json::json!({"contentType": object.content_type, "cacheControl": object.role.cache_control()});
        if let Some(encoding) = object.content_encoding {
            http["contentEncoding"] = encoding.into();
        }
        serde_json::json!({"stored": {"key": object.object_key, "size": bytes.len(),
            "etag": base16ct::lower::encode_string(&Md5::digest(&bytes)), "http_metadata": http},
            "body_encoding": object.content_encoding})
    }

    const REQUEST_HEAD_LIMIT: usize = 16 * 1024;
    const STUB_SOCKET_POLL: Duration = Duration::from_millis(100);

    /// Read one HTTP request head.
    /// An interrupt returns to this loop.
    /// The stop flag is checked on every pass.
    /// A timeout or a would-block result is the same kind of pass.
    /// `Ok(None)` means the stop flag is true.
    /// Stop at the blank line, at a closed socket, or past the size limit.
    #[requires(true)]
    #[ensures(match &ret {
        Ok(Some(request)) => request.len() < REQUEST_HEAD_LIMIT,
        Ok(None) => true,
        Err(error) => !error.is_empty(),
    })]
    fn read_request_head(
        socket: &mut impl std::io::Read,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<Vec<u8>>, String> {
        use std::ops::ControlFlow;
        xtask_common::stub_io::read_bytes_loop(
            socket,
            |request| {
                if stop.load(Ordering::Relaxed) {
                    return ControlFlow::Break(Ok(None));
                }
                if request.ends_with(b"\r\n\r\n") {
                    return ControlFlow::Break(Ok(Some(std::mem::take(request))));
                }
                ControlFlow::Continue(())
            },
            |request| {
                if request.len() >= REQUEST_HEAD_LIMIT {
                    ControlFlow::Break(Err(
                        "the stub server request is longer than 16 KiB".to_owned()
                    ))
                } else {
                    ControlFlow::Continue(())
                }
            },
            |request| Ok(Some(request)),
            |error| {
                if xtask_common::stub_io::is_poll_stall(&error) {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(Err(format!("the stub server read failed: {error}")))
                }
            },
        )
    }

    /// Write every byte.
    /// An interrupt leaves the byte offset unchanged.
    /// The stop flag is checked on every pass.
    /// `Ok(false)` means the stop flag ended the write.
    #[requires(true)]
    #[ensures(true)]
    fn write_stub_bytes(
        socket: &mut impl std::io::Write,
        bytes: &[u8],
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<bool, String> {
        use std::ops::ControlFlow;
        xtask_common::stub_io::write_bytes_loop(
            socket,
            bytes,
            || {
                if stop.load(Ordering::Relaxed) {
                    ControlFlow::Break(Ok(false))
                } else {
                    ControlFlow::Continue(())
                }
            },
            |_| ControlFlow::Continue(()),
            || Err("the stub server write returned no bytes".to_owned()),
            |error| {
                if xtask_common::stub_io::is_poll_stall(&error) {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(Err(format!("the stub server write failed: {error}")))
                }
            },
            || Ok(true),
        )
    }

    #[requires(true)]
    #[ensures(ret.starts_with("the stub server thread panicked"))]
    fn thread_panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
        xtask_common::stub_io::prefixed_panic_message(
            payload.as_ref(),
            "the stub server thread panicked",
        )
    }

    /// One injected pipe error.
    #[requires(true)]
    #[ensures(true)]
    fn injected_pipe(message: &str) -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::Other, message.to_owned())
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_reports_a_pipe_error_after_a_clean_child() {
        let error = super::combine_readback(
            Ok(()),
            Ok(new!(super::ReadbackDrain {
                bytes: Vec::new(),
                error: Some(injected_pipe("injected pipe")),
            })),
        )
        .expect_err("a pipe error fails the command");
        let text = format!("{error:#}");
        assert!(text.contains("injected pipe"), "{text}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_reports_the_worker_panic_after_a_clean_child() {
        let error = super::combine_readback(Ok(()), Err(Box::new("readback sentinel")))
            .expect_err("a worker panic fails the command");
        let text = format!("{error:#}");
        assert!(text.contains("readback sentinel"), "{text}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_keeps_the_child_status_and_the_worker_error() {
        let bytes = br#"{"r2_readback_error":"io","body_etag":null,"stored_etag":null}"#;
        let error = super::combine_readback(
            Err(anyhow::anyhow!(
                "Publisher command failed with exit status: 1"
            )),
            Ok(new!(super::ReadbackDrain {
                bytes: bytes.to_vec(),
                error: Some(injected_pipe("injected pipe")),
            })),
        )
        .expect_err("both failures stay in the command error");
        let text = format!("{error:#}");
        assert!(text.contains("exit status: 1"), "{text}");
        assert!(text.contains("injected pipe"), "{text}");
        assert!(
            text.contains("R2 read-back failed (untrusted details redacted)"),
            "{text}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_reports_a_worker_failure_while_the_child_runs() {
        // The worker has already failed.
        // The child result says the command is still running.
        // That pair is a worker fault, so the parent stops the child.
        let bytes = br#"{"r2_readback_error":"io","body_etag":null,"stored_etag":null}"#;
        let drain = new!(super::ReadbackDrain {
            bytes: bytes.to_vec(),
            error: Some(injected_pipe("injected pipe")),
        });
        assert!(super::worker_is_fault(Some(&Ok(drain))));
        let error = super::combine_readback(
            Err(anyhow::anyhow!("Publisher command is still running")),
            Ok(new!(super::ReadbackDrain {
                bytes: bytes.to_vec(),
                error: Some(injected_pipe("injected pipe")),
            })),
        )
        .expect_err("the worker failure is reported");
        let text = format!("{error:#}");
        assert!(
            text.contains("Publisher command is still running"),
            "{text}"
        );
        assert!(text.contains("injected pipe"), "{text}");
        assert!(
            text.contains("R2 read-back failed (untrusted details redacted)"),
            "{text}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn read_request_head_retries_an_interrupted_read() {
        // One interrupt comes before each byte.
        // A read path that stops on Interrupted fails this test.
        let head = b"GET / HTTP/1.1\r\n\r\n";
        let mut reader = xtask_common::stub_io::InterruptBeforeEachByte::new(head);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let request = read_request_head(&mut reader, &stop)
            .expect("the head is complete")
            .expect("the stop flag is false");
        assert_eq!(request, head);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn read_request_head_returns_to_the_stop_flag_on_persistent_interrupts() {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut reader =
            xtask_common::stub_io::StopThenInterrupt::new(std::sync::Arc::clone(&stop));
        let head = read_request_head(&mut reader, &stop).expect("the read returns");
        assert!(head.is_none());
        assert!(reader.calls() < 5, "calls={}", reader.calls());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn write_stub_bytes_keeps_the_offset_across_interrupts() {
        let mut writer = xtask_common::stub_io::ScriptedWrite::new(vec![
            Err(std::io::ErrorKind::Interrupted),
            Ok(1),
            Err(std::io::ErrorKind::Interrupted),
            Ok(3),
        ]);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let finished = write_stub_bytes(&mut writer, b"abcd", &stop).expect("the write finishes");
        assert!(finished);
        assert_eq!(writer.written(), b"abcd");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn write_stub_bytes_returns_to_the_stop_flag_on_persistent_interrupts() {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut writer =
            xtask_common::stub_io::StopThenInterrupt::new(std::sync::Arc::clone(&stop));
        let finished = write_stub_bytes(&mut writer, b"abcd", &stop).expect("the write returns");
        assert!(!finished);
        assert!(writer.calls() < 5, "calls={}", writer.calls());
    }

    #[invariant(true)]
    struct R6Server {
        url: String,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        worker: Option<std::thread::JoinHandle<Result<(), String>>>,
    }

    impl R6Server {
        #[requires(true)]
        #[ensures(ret.worker.is_some())]
        fn start(stored: serde_json::Value, body: Vec<u8>, encoding: Option<&'static str>) -> Self {
            let listener = xtask_common::stub_io::bind_loopback(std::net::TcpListener::bind)
                .expect("bind the R2 stub to a free loopback port");
            listener.set_nonblocking(true).unwrap_or_else(|error| {
                panic!("the stub server socket accepts nonblocking mode: {error}")
            });
            let url = format!("http://{}", listener.local_addr().unwrap());
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let worker_stop = stop.clone();
            let worker_requests = requests.clone();
            let worker = std::thread::spawn(move || -> Result<(), String> {
                let send = |socket: &mut std::net::TcpStream,
                            bytes: &[u8],
                            stop: &std::sync::atomic::AtomicBool|
                 -> Result<bool, String> {
                    write_stub_bytes(socket, bytes, stop)
                };
                while !worker_stop.load(Ordering::Relaxed) {
                    let (mut socket, _) = match listener.accept() {
                        Ok(connection) => connection,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(error) => {
                            return Err(format!("the stub server accept failed: {error}"));
                        }
                    };
                    // On macOS and BSD, an accepted socket keeps the nonblocking mode of the listener.
                    // A nonblocking read returns WouldBlock.
                    // Set this socket to blocking mode.
                    // The read and write polls are 100 milliseconds.
                    // Each poll returns to the stop flag.
                    if !xtask_common::stub_io::call_until_stop(&worker_stop, || {
                        socket.set_nonblocking(false)
                    })
                    .map_err(|error| {
                        format!("the stub server accepted socket did not become blocking: {error}")
                    })? {
                        break;
                    }
                    if !xtask_common::stub_io::call_until_stop(&worker_stop, || {
                        socket.set_read_timeout(Some(STUB_SOCKET_POLL))
                    })
                    .map_err(|error| {
                        format!("the stub server accepted socket has no read timeout: {error}")
                    })? {
                        break;
                    }
                    if !xtask_common::stub_io::call_until_stop(&worker_stop, || {
                        socket.set_write_timeout(Some(STUB_SOCKET_POLL))
                    })
                    .map_err(|error| {
                        format!("the stub server accepted socket has no write timeout: {error}")
                    })? {
                        break;
                    }
                    let Some(request) = read_request_head(&mut socket, &worker_stop)? else {
                        break;
                    };
                    let request = String::from_utf8(request).map_err(|error| {
                        format!("the stub server request is not utf-8: {error}")
                    })?;
                    let first = request.lines().next().unwrap_or("").to_owned();
                    worker_requests.lock().unwrap().push(first.clone());
                    if !first.starts_with("GET ") {
                        return Err(format!(
                            "the stub server saw a request that is not GET: {first}"
                        ));
                    }
                    let path = first.split_whitespace().nth(1).unwrap_or("");
                    let listing = path.split('?').next().unwrap_or("").ends_with("/objects");
                    if listing {
                        let json = serde_json::to_vec(
                            &serde_json::json!({"success":true,"result":[stored]}),
                        )
                        .map_err(|error| format!("the stub server listing failed: {error}"))?;
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            json.len()
                        );
                        if !send(&mut socket, header.as_bytes(), &worker_stop)? {
                            break;
                        }
                        if !send(&mut socket, &json, &worker_stop)? {
                            break;
                        }
                    } else {
                        let etag = stored["etag"]
                            .as_str()
                            .ok_or_else(|| "the stub server record has no etag".to_owned())?;
                        if encoding == Some("br") {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nETag: \"{etag}\"\r\nContent-Encoding: br\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            if !send(&mut socket, header.as_bytes(), &worker_stop)? {
                                break;
                            }
                            if !send(&mut socket, &body, &worker_stop)? {
                                break;
                            }
                        } else {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nETag: W/\"{etag}\"\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",
                                body.len()
                            );
                            if !send(&mut socket, header.as_bytes(), &worker_stop)? {
                                break;
                            }
                            if !send(&mut socket, &body, &worker_stop)? {
                                break;
                            }
                            if !send(&mut socket, b"\r\n0\r\n\r\n", &worker_stop)? {
                                break;
                            }
                        }
                    }
                }
                Ok(())
            });
            Self {
                url,
                stop,
                requests,
                worker: Some(worker),
            }
        }

        /// Stop the worker and return its result.
        /// The listener and each socket read and write return control to the stop flag.
        #[requires(true)]
        #[ensures(self.worker.is_none())]
        fn shutdown(&mut self) -> Result<(), String> {
            self.stop.store(true, Ordering::Relaxed);
            let Some(worker) = self.worker.take() else {
                return Ok(());
            };
            worker.join().map_err(thread_panic_message)?
        }
    }

    impl Drop for R6Server {
        #[requires(true)]
        #[ensures(self.worker.is_none())]
        fn drop(&mut self) {
            if let Err(error) = self.shutdown() {
                let _ = std::io::Write::write_fmt(
                    &mut std::io::stderr(),
                    format_args!("the stub server thread failed during drop: {error}\n"),
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r6_shutdown_returns_while_a_peer_holds_a_partial_request() {
        // The peer sends only the start of the request.
        // The socket stays open.
        // Shutdown must see the stop flag on the next poll.
        let stored = serde_json::json!({ "etag": "abc" });
        let mut server = R6Server::start(stored, b"body".to_vec(), None);
        let address = server.url.trim_start_matches("http://");
        let mut client = std::net::TcpStream::connect(address).expect("the peer connects");
        client
            .write_all(b"GET /")
            .expect("the peer writes a partial request");
        // The accept loop sleeps 2 ms. A socket poll waits 100 ms.
        // Shutdown returns on the next poll that sees the stop flag.
        let result = server.shutdown();
        result.expect("the stub server stops during a partial request");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r2_read_only_verifier_uses_http_and_reports_each_fact_and_wrong_local_files() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        let temporary = Readback::new(&root).unwrap();
        let reader = Verifier::from_data(data!(Verifier {
            script: temporary.path.join("must-not-run.cjs"),
            account: "0123456789abcdef0123456789abcdef".to_owned(),
            scratch: temporary.path.clone(),
        }));
        for encoding in [None, Some("br")] {
            for case in [
                "match",
                "size",
                "md5",
                "encoding",
                "type",
                "cache",
                "body",
                "wrong-local",
            ] {
                let original = temporary.path.join("source.f16");
                let sibling = crate::brotli_sidecar_path(&original).unwrap();
                fs::write(&original, b"validated original bytes").unwrap();
                if encoding.is_some() {
                    fs::write(&sibling, b"\x83\x0b\x80validated original bytes\x03").unwrap();
                } else if sibling.exists() {
                    fs::remove_file(&sibling).unwrap();
                }
                let args = crate::VerifyR2ObjectArgs {
                    bucket: "stub-bucket".to_owned(),
                    key: "packs/test.f16".to_owned(),
                    file: original.clone(),
                    brotli_file: encoding.map(|_| sibling.clone()),
                    catalog_prefix: None,
                };
                let good = args.object().unwrap();
                let mut stored = receipt(&good)["stored"].clone();
                let mut body = fs::read(&good.local_path).unwrap();
                match case {
                    "size" => stored["size"] = (body.len() + 1).into(),
                    "md5" => stored["etag"] = "00000000000000000000000000000000".into(),
                    "encoding" if encoding.is_some() => {
                        stored["http_metadata"]
                            .as_object_mut()
                            .unwrap()
                            .remove("contentEncoding");
                    }
                    "encoding" => stored["http_metadata"]["contentEncoding"] = "br".into(),
                    "type" => stored["http_metadata"]["contentType"] = "text/plain".into(),
                    "cache" => stored["http_metadata"]["cacheControl"] = "no-cache".into(),
                    "body" => body[0] ^= 1,
                    "wrong-local" if encoding.is_some() => {
                        fs::write(&sibling, b"\x85\x0b\x80validated original bytes\x03").unwrap()
                    }
                    "wrong-local" => {
                        let mut wrong = body.clone();
                        wrong[0] ^= 1;
                        fs::write(&original, wrong).unwrap();
                    }
                    _ => {}
                }
                let object = args.object().unwrap();
                let mut server = R6Server::start(stored, body, encoding);
                let expected = fingerprint(&object.local_path).unwrap();
                let report = std::cell::RefCell::new(None);
                let result = reader.verify_with_readback(&object, &expected, |downloaded, metadata| {
                    let mut command = reader.node_command();
                    command.arg("-e").arg(concat!(include_str!("r2_readback.cjs"), "\nconst [apiBase,key,encoding,downloaded,metadata] = process.argv.slice(1); readback({account:'stub-account',bucket:'stub-bucket',key,encoding,downloaded,metadata,headers:{Authorization:'Bearer stub-token'},apiBase}).catch(reportReadbackError);"))
                        .arg(&server.url).arg(&object.object_key).arg(object.content_encoding.unwrap_or("identity")).arg(downloaded).arg(metadata);
                    // This limit only stops a hang.
                    run_readback(&mut command, Duration::from_secs(60))
                }, |facts| *report.borrow_mut() = Some(serde_json::to_value(facts).unwrap()));
                let stopped = server.shutdown();
                assert!(
                    stopped.is_ok(),
                    "{encoding:?}/{case}: stub {stopped:?}, read-back {result:?}"
                );
                assert_eq!(
                    result.is_ok(),
                    case == "match",
                    "{encoding:?}/{case}: {result:?}"
                );
                let report = report.into_inner().unwrap();
                for (field, failure) in [
                    ("stored_size", case == "size"),
                    ("stored_md5", case == "md5" || case == "wrong-local"),
                    ("encoding", case == "encoding"),
                    ("content_type", case == "type"),
                    ("cache_control", case == "cache"),
                    ("body_sha256", case == "body" || case == "wrong-local"),
                ] {
                    assert_eq!(
                        report[field]["status"],
                        if failure { "mismatched" } else { "matched" },
                        "{encoding:?}/{case}/{field}: {report}"
                    );
                }
                {
                    let requests = server.requests.lock().unwrap();
                    assert_eq!(requests.len(), 2);
                    assert!(requests.iter().all(|request| request.starts_with("GET ")));
                }
            }
        }
        let original = temporary.path.join("source.f16");
        let sibling = crate::brotli_sidecar_path(&original).unwrap();
        let mut args = crate::VerifyR2ObjectArgs {
            bucket: "stub-bucket".to_owned(),
            key: "packs/test.f16".to_owned(),
            file: original,
            brotli_file: None,
            catalog_prefix: None,
        };
        assert_eq!(args.object().unwrap().content_encoding, Some("br"));
        let other = temporary.path.join("other.br");
        fs::copy(&sibling, &other).unwrap();
        args.brotli_file = Some(other);
        assert!(args.object().is_err());
        args.brotli_file = Some(sibling.clone());
        fs::remove_file(&sibling).unwrap();
        assert!(args.object().is_err());
        args.brotli_file = None;
        let object = args.object().unwrap();
        assert_eq!(object.content_encoding, None);
        let expected = fingerprint(&object.local_path).unwrap();
        let report = std::cell::RefCell::new(None);
        assert!(
            reader
                .verify_with_readback(
                    &object,
                    &expected,
                    |_, _| bail!("stub network failure"),
                    |facts| *report.borrow_mut() = Some(serde_json::to_value(facts).unwrap())
                )
                .is_err()
        );
        let report = report.into_inner().unwrap();
        for field in [
            "stored_size",
            "stored_md5",
            "encoding",
            "content_type",
            "cache_control",
            "body_sha256",
        ] {
            assert_eq!(report[field]["status"], "mismatched");
            assert!(
                report[field]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("unavailable")
            );
        }
        fs::write(&sibling, b"invalid Brotli").unwrap();
        assert!(args.object().is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stub_retry_succeeds_and_uses_bounded_backoff() {
        let mut calls = 0;
        let mut delays = Vec::new();
        retry(
            3,
            Duration::from_secs(2),
            || {
                calls += 1;
                if calls < 3 {
                    bail!("stub transient failure");
                }
                Ok(())
            },
            |delay| delays.push(delay),
        )
        .unwrap();
        assert_eq!(calls, 3);
        assert_eq!(delays, [Duration::from_secs(2), Duration::from_secs(4)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stub_permanent_failure_stops_at_attempt_limit() {
        let mut calls = 0;
        let error = retry(
            3,
            Duration::ZERO,
            || -> Result<()> {
                calls += 1;
                bail!("stub permanent failure");
            },
            |_| {},
        )
        .unwrap_err();
        assert_eq!(calls, 3);
        assert!(error.to_string().contains("stub permanent failure"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_rejects_same_size_wrong_digest_and_wrong_size() {
        let expected = Fingerprint {
            size: 2,
            digest: [1; 32],
            md5: [0; 16],
        };
        assert!(
            compare_fingerprint(
                &expected,
                &Fingerprint {
                    size: 2,
                    digest: [2; 32],
                    md5: [0; 16]
                }
            )
            .is_err()
        );
        assert!(
            compare_fingerprint(
                &expected,
                &Fingerprint {
                    size: 3,
                    digest: [1; 32],
                    md5: [0; 16]
                }
            )
            .is_err()
        );
        assert!(compare_fingerprint(&expected, &expected).is_ok());
    }

    /// A publisher whose upload script is `script`, and one uncompressed object to publish.
    #[requires(true)]
    #[ensures(true)]
    fn stub_publisher(temporary: &Readback, script: &str) -> (Publisher, R2UploadObject) {
        let path = temporary.path.join("stub.cjs");
        fs::write(&path, script).unwrap();
        let source = temporary.path.join("source");
        fs::write(&source, b"exact upload bytes").unwrap();
        let object = R2UploadObject::from_data(data!(R2UploadObject {
            local_path: source,
            object_key: "packs/test.f16".to_owned(),
            content_type: "application/octet-stream",
            content_encoding: None,
            role: crate::R2ObjectRole::Data,
        }));
        let reader = Verifier::from_data(data!(Verifier {
            script: path,
            account: "0123456789abcdef0123456789abcdef".to_owned(),
            scratch: temporary.path.clone(),
        }));
        (Publisher { reader }, object)
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stub_upload_sends_the_exact_bytes_in_one_command() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        let temporary = Readback::new(&root).unwrap();
        let (publisher, object) = stub_publisher(
            &temporary,
            r#"
const fs = require('node:fs');
const path = require('node:path');
const args = process.argv.slice(2);
if (process.env.CLOUDFLARE_ACCOUNT_ID !== '0123456789abcdef0123456789abcdef') process.exit(9);
if (!args.includes('--remote')) process.exit(10);
if (args.slice(0, 4).join(' ') !== 'r2 object put stub-bucket/packs/test.f16') process.exit(11);
fs.appendFileSync(path.join(__dirname, 'calls'), 'put\n');
fs.copyFileSync(args[args.indexOf('--file') + 1], path.join(__dirname, 'remote'));
"#,
        );
        publisher.upload("stub-bucket", &object).unwrap();
        let stored = publisher
            .check_with_readback(&object, |downloaded, metadata| {
                fs::copy(temporary.path.join("remote"), downloaded)?;
                fs::write(metadata, serde_json::to_vec(&receipt(&object))?)?;
                Ok(())
            })
            .unwrap();
        assert!(matches!(stored.as_data(), data!(StoredObject::Equal)));
        assert_eq!(
            fs::read(temporary.path.join("remote")).unwrap(),
            b"exact upload bytes"
        );
        assert_eq!(
            fs::read_to_string(temporary.path.join("calls")).unwrap(),
            "put\n"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_read_only_command_accepts_what_each_publication_stores() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        fs::create_dir_all(&root).unwrap();
        let temporary = Readback::new(&root).unwrap();
        let (publisher, _) = stub_publisher(&temporary, "process.exit(11);");
        let long = "public, max-age=31536000, immutable";
        let short = "public, max-age=300";
        for (prefix, option) in [
            (crate::GGUF_EMBEDDINGS_R2_PREFIX, None),
            (crate::F2LLM_EMBEDDINGS_R2_PREFIX, None),
            ("custom/v2", Some("custom/v2")),
        ] {
            for (relative, stored_policy, other_policy) in [
                ("catalog.json", short, long),
                ("models/model/packs/pack/manifest.json", short, long),
                ("models/model/packs/pack/items.json", long, short),
                ("models/model/packs/pack/catalog.json", long, short),
            ] {
                let file = temporary.path.join(relative);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, "{}").unwrap();
                let planned =
                    crate::r2_upload_object_for_key(&temporary.path, prefix, relative).unwrap();
                let mut args = crate::VerifyR2ObjectArgs {
                    bucket: "stub-bucket".to_owned(),
                    key: planned.object_key.clone(),
                    file: file.clone(),
                    brotli_file: None,
                    catalog_prefix: option.map(str::to_owned),
                };
                let object = args.object().unwrap();
                assert_eq!(object, planned);
                let verify = |object: &R2UploadObject, policy: &str| {
                    let mut stored = receipt(&planned);
                    stored["stored"]["http_metadata"]["cacheControl"] = policy.into();
                    publisher.reader.verify_with_readback(
                        object,
                        &fingerprint(&object.local_path).unwrap(),
                        |downloaded, metadata| {
                            fs::copy(&file, downloaded)?;
                            fs::write(metadata, serde_json::to_vec(&stored)?)?;
                            Ok(())
                        },
                        |_| {},
                    )
                };
                verify(&object, stored_policy).unwrap();
                let error = verify(&object, other_policy).unwrap_err().to_string();
                assert!(error.contains("cache policy"), "{relative}: {error}");

                // Without the option, a custom catalog has the policy of a data object.
                args.catalog_prefix = None;
                let result = verify(&args.object().unwrap(), stored_policy);
                let custom_catalog = option.is_some() && relative == "catalog.json";
                assert_eq!(result.is_err(), custom_catalog, "{prefix}/{relative}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_check_separates_absent_different_and_unproven_objects_without_an_upload() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        fs::create_dir_all(&root).unwrap();
        let temporary = Readback::new(&root).unwrap();
        let (publisher, object) = stub_publisher(&temporary, "process.exit(11);");
        let check = |body: &[u8], receipt: serde_json::Value| {
            publisher.check_with_readback(&object, |downloaded, metadata| {
                fs::write(downloaded, body)?;
                fs::write(metadata, serde_json::to_vec(&receipt)?)?;
                Ok(())
            })
        };
        // This is the receipt that `r2_readback.cjs` writes for a missing key.
        let absent = check(b"", serde_json::json!({"absent": object.object_key})).unwrap();
        assert!(matches!(absent.as_data(), data!(StoredObject::Absent)));

        let mut other = receipt(&object);
        other["stored"]["http_metadata"]["contentType"] = "text/plain".into();
        other["stored"]["http_metadata"]["cacheControl"] = "no-cache".into();
        let other = check(b"wrong upload bytes", other).unwrap();
        let data!(StoredObject::Different { difference }) = other.as_data() else {
            panic!("{other:?}");
        };
        for part in [
            "content type: stored Content-Type \"text/plain\"",
            "cache policy: stored Cache-Control \"no-cache\"",
            "body SHA-256: ",
        ] {
            assert!(difference.contains(part), "{difference}");
        }
        assert!(!difference.contains("encoding"), "{difference}");

        // A missing or malformed receipt never reads as a free key.
        for malformed in [
            serde_json::json!({}),
            serde_json::json!({"stored": null, "body_encoding": null}),
            serde_json::json!({"absent": null}),
            serde_json::json!({"absent": "packs/other.f16"}),
        ] {
            assert!(check(b"", malformed.clone()).is_err(), "{malformed}");
        }
        assert!(
            publisher
                .check_with_readback(&object, |_, _| bail!("stub network failure"))
                .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r4_readback_requires_every_stored_fact_and_the_exact_body() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        let temporary = Readback::new(&root).unwrap();
        for encoding in [None, Some("br")] {
            let source = temporary.path.join("source");
            let original = b"validated original bytes";
            let encoded = b"\x83\x0b\x80validated original bytes\x03";
            fs::write(
                &source,
                if encoding.is_some() {
                    encoded.as_slice()
                } else {
                    original.as_slice()
                },
            )
            .unwrap();
            let object = R2UploadObject::from_data(data!(R2UploadObject {
                local_path: source,
                object_key: "packs/test.f16".to_owned(),
                content_type: "application/octet-stream",
                content_encoding: encoding,
                role: crate::R2ObjectRole::Data,
            }));
            let expected = fingerprint(&object.local_path).unwrap();
            let downloaded = temporary.path.join("download");
            fs::copy(&object.local_path, &downloaded).unwrap();
            let good = receipt(&object);
            let metadata: ReadbackMetadata = serde_json::from_value(good.clone()).unwrap();
            verify_readback(&object, &expected, &downloaded, &metadata).unwrap();
            let mut cases = Vec::new();
            let mut wrong = good.clone();
            wrong["stored"]["size"] = (expected.size + 1).into();
            cases.push(("stored size", wrong));
            let mut wrong = good.clone();
            wrong["stored"]["etag"] = "00000000000000000000000000000000".into();
            cases.push(("stored MD5", wrong));
            let mut wrong = good.clone();
            wrong["stored"]["etag"] =
                format!("{}-2", good["stored"]["etag"].as_str().unwrap()).into();
            cases.push(("not a plain", wrong));
            for (field, reason) in [
                ("etag", "missing stored ETag"),
                ("size", "missing stored size"),
                ("http_metadata", "missing stored HTTP metadata"),
            ] {
                let mut wrong = good.clone();
                wrong["stored"].as_object_mut().unwrap().remove(field);
                cases.push((reason, wrong));
            }
            let mut wrong = good.clone();
            if encoding.is_some() {
                wrong["stored"]["http_metadata"]
                    .as_object_mut()
                    .unwrap()
                    .remove("contentEncoding");
            } else {
                wrong["stored"]["http_metadata"]["contentEncoding"] = "br".into();
            }
            cases.push(("Content-Encoding", wrong));
            for (field, name) in [
                ("contentType", "Content-Type"),
                ("cacheControl", "Cache-Control"),
            ] {
                let mut wrong = good.clone();
                wrong["stored"]["http_metadata"][field] = "other".into();
                cases.push((name, wrong.clone()));
                wrong["stored"]["http_metadata"]
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
                cases.push((name, wrong));
            }
            for (reason, value) in cases {
                let metadata = serde_json::from_value(value).unwrap();
                let error =
                    verify_readback(&object, &expected, &downloaded, &metadata).unwrap_err();
                let text = format!("{error:#}");
                assert!(
                    text.contains(reason) && text.contains(&object.object_key),
                    "{encoding:?}: {text}"
                );
            }
            let mut wrong_body = fs::read(&object.local_path).unwrap();
            wrong_body[0] ^= 1;
            fs::write(&downloaded, wrong_body).unwrap();
            assert!(
                verify_readback(&object, &expected, &downloaded, &metadata)
                    .unwrap_err()
                    .to_string()
                    .contains("SHA-256")
            );
            if encoding.is_some() {
                // Equal decoded content is insufficient: read-back must retain the encoded stream.
                fs::write(&downloaded, b"\x85\x0b\x80validated original bytes\x03").unwrap();
                assert!(verify_readback(&object, &expected, &downloaded, &metadata).is_err());
                fs::write(&downloaded, original).unwrap();
                let mut decoded = good;
                decoded["body_encoding"] = serde_json::Value::Null;
                assert!(
                    verify_readback(
                        &object,
                        &expected,
                        &downloaded,
                        &serde_json::from_value(decoded).unwrap()
                    )
                    .unwrap_err()
                    .to_string()
                    .contains("decoded Brotli")
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn skipped_readback_uses_the_existing_comparison_and_never_uploads() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        fs::create_dir_all(&root).unwrap();
        let temporary = Readback::new(&root).unwrap();
        let source = temporary.path.join("source");
        fs::write(&source, b"right bytes").unwrap();
        let object = R2UploadObject::from_data(data!(R2UploadObject {
            local_path: source,
            object_key: "packs/test.f16".to_owned(),
            content_type: "application/octet-stream",
            content_encoding: None,
            role: crate::R2ObjectRole::Data,
        }));
        let reader = Verifier::from_data(data!(Verifier {
            script: temporary.path.join("must-not-run.cjs"),
            account: "0123456789abcdef0123456789abcdef".to_owned(),
            scratch: temporary.path.clone(),
        }));
        for bytes in [b"right bytes", b"wrong bytes"] {
            let mut calls = 0;
            let expected = fingerprint(&object.local_path).unwrap();
            let result = reader.verify_with_readback(
                &object,
                &expected,
                |downloaded, metadata| {
                    calls += 1;
                    fs::write(downloaded, bytes)?;
                    fs::write(metadata, serde_json::to_vec(&receipt(&object))?)?;
                    Ok(())
                },
                |_| {},
            );
            assert_eq!(calls, 1);
            assert_eq!(result.is_ok(), bytes == b"right bytes");
        }
        assert_eq!(fs::read_dir(&temporary.path).unwrap().count(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn non_unix_publication_is_refused() {
        assert!(require_unix_host(true).is_ok());
        assert!(
            require_unix_host(false)
                .unwrap_err()
                .to_string()
                .contains("requires a Unix host")
        );
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raw_http_readback_uses_local_server_stubs() {
        // This bound only fails a node test that does not exit.
        // It matches the publisher command timeout. It is not a latency limit.
        run_bounded(
            Command::new("node")
                .arg("--test")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/r2-readback.test.cjs")),
            super::COMMAND_TIMEOUT,
        )
        .unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r5_changed_diagnostics_accept_only_bounded_ascii_etags() {
        let safe = serde_json::json!({"r2_readback_error":"changed", "body_etag":"\"wrong\"", "stored_etag":"stored"});
        let error = redacted_readback_stderr(&serde_json::to_vec(&safe).unwrap());
        assert!(error.contains("wrong") && error.contains("stored"));
        let controls = serde_json::json!({"r2_readback_error":"changed", "body_etag":"\u{0001}".repeat(128), "stored_etag":"\u{0001}".repeat(128)});
        let error = redacted_readback_stderr(&serde_json::to_vec(&controls).unwrap());
        assert!(error.len() < 2048 && !error.contains('\u{0001}'));
        for field in ["body_etag", "stored_etag"] {
            for unsafe_value in ["x".repeat(129), "non-ASCII é".to_owned()] {
                let mut wrong = safe.clone();
                wrong[field] = unsafe_value.into();
                assert!(
                    redacted_readback_stderr(&serde_json::to_vec(&wrong).unwrap())
                        .contains("redacted")
                );
            }
        }
        let mut wrong = safe;
        wrong["Authorization"] = "FAKE_TOKEN".into();
        let error = redacted_readback_stderr(&serde_json::to_vec(&wrong).unwrap());
        assert!(error.contains("redacted") && !error.contains("FAKE_TOKEN"));
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn r4_stderr_surfaces_known_errors_and_redacts_untrusted_text() {
        let root = PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap());
        let temporary = Readback::new(&root).unwrap();
        let script = temporary.path.join("failure.cjs");
        fs::write(
            &script,
            r#"console.error(JSON.stringify({r2_readback_error:'changed',body_etag:'W/"00000000000000000000000000000000"',stored_etag:'3503455e520328d564c05beb0020a517'})); process.exitCode=1;"#,
        )
        .unwrap();
        let error =
            run_readback(Command::new("node").arg(&script), Duration::from_secs(60)).unwrap_err();
        assert!(format!("{error:#}").contains("R2 object changed between metadata and body reads"));
        assert!(format!("{error:#}").contains("W/\\\"00000000000000000000000000000000\\\""));
        assert!(format!("{error:#}").contains("3503455e520328d564c05beb0020a517"));
        for text in [
            "Authorization: Bearer FAKE_TOKEN; X-Auth-Key: FAKE_KEY".to_owned(),
            format!("{{\"r2_readback_error\":\"changed\",\"Authorization\":\"FAKE_TOKEN\"}}"),
            "FAKE_KEY".repeat(10_000),
        ] {
            fs::write(
                &script,
                format!(
                    "process.stderr.write({}); process.exitCode=1;",
                    serde_json::to_string(&text).unwrap()
                ),
            )
            .unwrap();
            let error = run_readback(Command::new("node").arg(&script), Duration::from_secs(60))
                .unwrap_err();
            let error = format!("{error:#}");
            assert!(error.contains("redacted") && error.len() < 512);
            for forbidden in ["FAKE_TOKEN", "FAKE_KEY", "Authorization", "X-Auth-Key"] {
                assert!(!error.contains(forbidden));
            }
        }
        fs::write(
            &script,
            "process.stderr.write('FAKE_TOKEN'); setInterval(() => {}, 30000);",
        )
        .unwrap();
        let timeout = Duration::from_secs(2);
        let clock = TestClock::new();
        let cutoff = clock.now() + timeout;
        let data!(ReadbackChild { child, stderr }) =
            spawn_readback(Command::new("node").arg(&script))
                .unwrap()
                .into_data();
        let ready = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = ObservedStderr {
            stderr,
            seen: Vec::new(),
            ready: ready.clone(),
        };
        let mut child = ObservedChild::new(child, |_| {
            if ready.load(Ordering::Acquire) {
                clock.advance_to(cutoff);
            }
        });
        let ReadbackResult { child, worker } = ReadbackReaderOwner::new()
            .unwrap()
            .wait(&mut child, reader, timeout, &clock)
            .unwrap();
        assert_eq!(worker.as_ref().unwrap().bytes, b"FAKE_TOKEN");
        let error = combine_readback(child, worker).unwrap_err();
        assert_timeout_stage(&error, PublisherTimeoutStage::Command);
        let text = format!("{error:#}");
        assert!(
            text.contains("timed out") && text.contains("redacted") && !text.contains("FAKE_TOKEN"),
            "{text}"
        );
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_child_environment_blocks_fake_token_logs() {
        let root = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target"));
        fs::create_dir_all(&root).unwrap();
        let temporary = Readback::new(&root).unwrap();
        let mut command = Command::new("node");
        command
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/wrangler-4.149.0-logging.cjs"),
            )
            .arg("--stub-upload")
            .env("TEST_OUTPUT_DIR", &temporary.path)
            .env("WRANGLER_WRITE_LOGS", "true")
            .env("WRANGLER_LOG", "debug")
            .env("WRANGLER_LOG_SANITIZE", "false")
            .env("WRANGLER_SEND_METRICS", "true")
            .env("CI", "false")
            .env("NODE_V8_COVERAGE", "hostile logging setting");
        let removed = [
            "WRANGLER_LOG_PATH",
            "WRANGLER_OUTPUT_FILE_PATH",
            "WRANGLER_OUTPUT_FILE_DIRECTORY",
            "DEBUG",
            "NODE_DEBUG",
            "NODE_DEBUG_NATIVE",
            "NODE_OPTIONS",
            "SSLKEYLOGFILE",
            "LOG_STREAM",
            "LOG_TOKENS",
        ];
        for name in removed {
            command.env(name, "hostile logging setting");
        }
        configure_child_environment(&mut command, "0123456789abcdef0123456789abcdef");
        let output = command.output().unwrap();
        assert!(output.status.success(), "{:?}", output);
        assert_eq!(output.stdout, b"upload stub completed\n");
        assert!(output.stderr.is_empty());
        let token = b"FAKE_PUBLICATION_TOKEN_1068_REGRESSION_ONLY";
        assert!(
            !output
                .stdout
                .windows(token.len())
                .any(|bytes| bytes == token)
        );
        assert!(
            !output
                .stderr
                .windows(token.len())
                .any(|bytes| bytes == token)
        );
        for entry in walkdir::WalkDir::new(&temporary.path) {
            let entry = entry.unwrap();
            if entry.file_type().is_file() {
                let bytes = fs::read(entry.path()).unwrap();
                assert!(
                    !bytes.windows(token.len()).any(|bytes| bytes == token),
                    "{}",
                    entry.path().display()
                );
            }
        }
        let observed: serde_json::Value =
            serde_json::from_slice(&fs::read(temporary.path.join("environment.json")).unwrap())
                .unwrap();
        for (name, value) in [
            ("WRANGLER_WRITE_LOGS", "false"),
            ("WRANGLER_LOG", "log"),
            ("WRANGLER_LOG_SANITIZE", "true"),
            ("WRANGLER_SEND_METRICS", "false"),
            ("CI", "true"),
            ("NODE_V8_COVERAGE", ""),
        ] {
            assert_eq!(observed[name], value);
        }
        for name in removed {
            assert!(observed[name].is_null(), "{name}");
        }
    }

    #[cfg(unix)]
    #[invariant(true)]
    enum LeaderAfterFork {
        Wait,
        Exit,
    }

    /// Release the descendant on drop and wait for its event pipe to close.
    #[cfg(unix)]
    #[invariant(true)]
    struct PipeHeldGrandchild {
        release: Option<std::io::PipeWriter>,
        events: std::io::PipeReader,
    }

    #[cfg(unix)]
    impl PipeHeldGrandchild {
        const WAIT_LIMIT: Duration = Duration::from_secs(15);

        #[requires(true)]
        #[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|(fixture, _)| fixture.release.is_some()))]
        fn spawn<T>(
            after_fork: LeaderAfterFork,
            spawn: impl FnOnce(&mut Command) -> Result<T>,
        ) -> Result<(Self, T)> {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;

            let (hold, release) = std::io::pipe()?;
            let (events, event_writer) = std::io::pipe()?;
            let fixture = Self {
                release: Some(release),
                events,
            };
            let mut command = Command::new("sh");
            command
                .args([
                    "-c",
                    // A background shell can replace stdin with /dev/null.
                    // Save the control pipe before the fork and read it through fd 4.
                    r#"exec 4<&0
(
    printf R >&3
    IFS= read -r release <&4
    exit 0
) &
exec 3>&-
if [ "$1" = wait ]; then wait; fi"#,
                    "r2-pipe-held-grandchild",
                    match after_fork {
                        LeaderAfterFork::Wait => "wait",
                        LeaderAfterFork::Exit => "exit",
                    },
                ])
                .stdin(Stdio::from(hold));

            // SAFETY: This runs after fork. The closure only reads the owned fd,
            // calls async-signal-safe syscalls, and captures errno on failure.
            unsafe {
                command.pre_exec(move || {
                    if libc::dup2(event_writer.as_raw_fd(), 3) < 0
                        || libc::fcntl(3, libc::F_SETFD, 0) < 0
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let child = spawn(&mut command)?;
            // The parent Command still owns a writer through its pre_exec closure.
            drop(command);
            Ok((fixture, child))
        }

        #[requires(self.release.is_some())]
        #[ensures(true)]
        fn wait_until_ready(&mut self) -> std::io::Result<()> {
            if self.event_before(Instant::now() + Self::WAIT_LIMIT)? != Some(b'R') {
                return Err(std::io::Error::other(
                    "the R2 descendant did not signal readiness",
                ));
            }
            Ok(())
        }

        #[requires(true)]
        #[ensures(true)]
        fn wait_for_exit(&mut self) -> std::io::Result<()> {
            let deadline = Instant::now() + Self::WAIT_LIMIT;
            // Drop can run before wait_until_ready consumes the marker.
            while self.event_before(deadline)?.is_some() {}
            Ok(())
        }

        #[requires(true)]
        #[ensures(true)]
        fn event_before(&mut self, deadline: Instant) -> std::io::Result<Option<u8>> {
            use std::io::{Error, ErrorKind};
            use std::os::fd::AsRawFd;

            let mut descriptor = libc::pollfd {
                fd: self.events.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            loop {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(Error::new(
                        ErrorKind::TimedOut,
                        "the R2 descendant event pipe timed out",
                    ));
                };
                let millis =
                    i32::try_from(remaining.as_millis().saturating_add(1)).unwrap_or(i32::MAX);
                let result = unsafe { libc::poll(&mut descriptor, 1, millis) };
                let mut byte = [0];
                let read = match result {
                    0 => continue,
                    result if result < 0 => Err(Error::last_os_error()),
                    // The fixture owns the only reader. Data, EOF, or an error is ready.
                    _ => self.events.read(&mut byte),
                };
                match read {
                    Ok(count) => return Ok((count == 1).then_some(byte[0])),
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                }
            }
        }
    }

    #[cfg(unix)]
    impl Drop for PipeHeldGrandchild {
        #[requires(true)]
        #[ensures(self.release.is_none())]
        fn drop(&mut self) {
            drop(self.release.take());
            match self.wait_for_exit() {
                // The descendant retains the event writer until it exits.
                Ok(()) if std::thread::panicking() => {
                    let _ = writeln!(
                        std::io::stderr(),
                        "R2 fixture cleanup observed descendant exit"
                    );
                }
                Ok(()) => {}
                Err(error) => xtask_common::stub_io::report_child_cleanup_failure(
                    "R2 descendant cleanup failed",
                    &error.to_string(),
                ),
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_reader_timeout_does_not_repeat_the_command_timeout() {
        let timeout = Duration::from_secs(1);
        let sentence = format!(
            "Publisher command timed out after {} seconds",
            timeout.as_secs_f64()
        );
        let already = Err(publisher_timeout(PublisherTimeoutStage::Command, timeout).into());
        let kept = finish_reader_timeout(already, timeout);
        assert_timeout_stage(&kept, PublisherTimeoutStage::Command);
        let text = format!("{kept:#}");
        assert_eq!(text.matches(sentence.as_str()).count(), 1, "{text}");
        let fresh = finish_reader_timeout(Ok(()), timeout);
        assert_timeout_stage(&fresh, PublisherTimeoutStage::Reader);
        assert_eq!(fresh.to_string().matches(sentence.as_str()).count(), 1);
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn spawn_bounded_starts_a_process_group() {
        let child = spawn_bounded(Command::new("sleep").arg("300")).unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        let _child = ObservedChild::new(child, |_: ChildEvent| {});
        let group = unsafe { libc::getpgid(pid) };
        assert_eq!(group, pid, "The upload child must lead its process group");
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn timeout_stops_the_child_and_its_grandchild() {
        let timeout = Duration::from_secs(5);
        let clock = TestClock::new();
        let cutoff = clock.now() + timeout;
        let (mut fixture, child) =
            PipeHeldGrandchild::spawn(LeaderAfterFork::Wait, spawn_bounded).unwrap();
        let mut child = ObservedChild::new(child, |event| {
            if matches!(event, ChildEvent::Poll) {
                clock.advance_to(cutoff);
            }
        });
        fixture.wait_until_ready().unwrap();
        let error = wait_bounded(&mut child, timeout, &clock).unwrap_err();
        assert_timeout_stage(&error, PublisherTimeoutStage::Command);
        assert!(
            child.signalled && child.reaped,
            "the leader must be collected"
        );
        fixture
            .wait_for_exit()
            .expect("the grandchild must exit after the group signal");
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_stops_a_grandchild_that_inherits_stderr() {
        let timeout = Duration::from_secs(10);
        let (mut fixture, readback) =
            PipeHeldGrandchild::spawn(LeaderAfterFork::Exit, spawn_readback).unwrap();
        let data!(ReadbackChild { child, stderr }) = readback.into_data();
        let mut child = ObservedChild::new(child, |_| {});
        fixture.wait_until_ready().unwrap();
        let outcome =
            ReadbackReaderOwner::new()
                .unwrap()
                .wait(&mut child, stderr, timeout, &SystemClock);
        assert!(
            child.signalled && child.reaped,
            "the leader must be collected"
        );
        let ReadbackResult {
            child: status,
            worker,
        } = outcome.expect("the inherited stderr pipe must close after the group signal");
        combine_readback(status, worker).expect("an on-time exit and stderr EOF succeed");
        fixture
            .wait_for_exit()
            .expect("the grandchild must exit after the group signal");
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn readback_times_out_when_stderr_stays_open_after_group_kill() {
        let clock = TestClock::new();
        let timeout = Duration::from_secs(10);
        let drain_end = clock.now() + timeout + jbotci_interrupt::DRAIN_AFTER_DEADLINE;
        let data!(ReadbackChild { child, .. }) =
            spawn_readback(Command::new("sh").args(["-c", "exit 0"]))
                .unwrap()
                .into_data();
        let mut child = ObservedChild::new(child, |event| {
            if matches!(event, ChildEvent::GroupSignal) {
                clock.advance_to(drain_end);
            }
        });

        // The writer stays open after the group signal, as it would in a new session.
        let (reader, _writer) = std::io::pipe().unwrap();
        let mut owner = ReadbackReaderOwner::new().unwrap();
        let result = owner.wait(&mut child, reader, timeout, &clock);
        let joined = owner
            .stop_and_join()
            .expect("the test still owns the timed-out reader");
        let drain = joined.expect("cleanup joins the timed-out reader");
        assert!(drain.bytes.is_empty() && drain.error.is_none());
        let Err(error) = result else {
            panic!("the test writer still held stderr at the deadline");
        };
        assert!(child.reaped && child.signalled);
        assert_timeout_stage(&error, PublisherTimeoutStage::Reader);
    }

    #[cfg(unix)]
    #[invariant(true)]
    struct ScriptedUpload<'a> {
        clock: &'a TestClock,
        cutoff: Instant,
        kills: usize,
        reaped: bool,
    }

    #[cfg(unix)]
    #[bityzba::contract_trait]
    impl PollableChild for ScriptedUpload<'_> {
        type Status = std::process::ExitStatus;

        fn kill_group(&mut self) -> std::io::Result<()> {
            Ok(())
        }

        fn kill(&mut self) -> std::io::Result<()> {
            self.kills += 1;
            Ok(())
        }

        fn try_wait(&mut self) -> std::io::Result<Option<Self::Status>> {
            use std::os::unix::process::ExitStatusExt;
            if self.kills == 0 {
                self.clock.advance_to(self.cutoff);
                Ok(None)
            } else {
                self.reaped = true;
                Ok(Some(Self::Status::from_raw(0)))
            }
        }
    }

    #[cfg(unix)]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stub_uploader_timeout_is_retried_and_reaped() {
        let mut calls = 0;
        let clock = TestClock::new();
        let timeout = Duration::from_millis(40);
        let error = retry(
            2,
            Duration::ZERO,
            || {
                calls += 1;
                let mut child = ScriptedUpload {
                    clock: &clock,
                    cutoff: clock.now() + timeout,
                    kills: 0,
                    reaped: false,
                };
                let error = wait_bounded(&mut child, timeout, &clock).unwrap_err();
                assert_timeout_stage(&error, PublisherTimeoutStage::Command);
                assert_eq!(child.kills, 1);
                assert!(child.reaped);
                Err::<(), _>(error)
            },
            |_| {},
        )
        .unwrap_err();
        assert_eq!(calls, 2);
        assert_timeout_stage(&error, PublisherTimeoutStage::Command);
    }
}
