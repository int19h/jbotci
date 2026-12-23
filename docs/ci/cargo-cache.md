# Cargo target cache

A Cargo unit is one target, profile, feature set, and compilation mode.
A fingerprint is the Cargo record for a build unit.
Each unit keeps a SHA-256 input record in its fingerprint directory.
When later jobs select different units, the record still describes the content that produced that unit.
CI uses Rust 1.100.0 and one target directory for each cached job.
The CLI release workflow never restores a target cache.

## CI setup

Both cached jobs export `JBOTCI_INPUT_SESSION` through `GITHUB_ENV` before their first Cargo step.
Every later step receives the session path under `RUNNER_TEMP`.
The job environment does not use the unavailable `runner` context.
Cargo and DX paths use the container's `RUNNER_TEMP`, outside the checkout.
The cache actions use those exported paths.
Copied native sources cannot discover the checkout as a parent Git repository.
When Render changes `HOME`, one `GIT_CONFIG_GLOBAL` file under `RUNNER_TEMP` keeps Git trust unchanged.
It trusts only the exact checkout and `vendor/cll` paths.
The trust step exercises recursive file listing and Git metadata reads before Cargo work.

The CLI release tooling job installs actionlint 1.7.12 and compares the archive with its pinned SHA-256 before extraction.
It runs actionlint on every workflow with ShellCheck enabled.
When actionlint is installed, the local Python workflow tests run the same command.
Install ShellCheck before you run the actionlint tests.
Install `python3-markdown-it` before you run the drift tests.
The CLI release tooling job pins the Debian package to `2.1.0-5`. [Test workflow](../../.github/workflows/test.yml)

## Completed and unfinished units

Each cached job writes a time marker before its first Cargo call.
Cargo 1.100.0 keeps the modification time of the hash file for a reused unit.
A rebuild of a compile unit, a build-script binary, or a build-script run writes a new hash.

An interrupted rebuild can leave an empty hash file beside metadata from the last build.
If the first build stops during the hash write, the empty hash can precede the metadata.
Inventory treats both units as unfinished.
Restore and save remove the fingerprint and artifacts of each unfinished unit.
The scanner accepts only a Cargo hash name for the pinned layout.
The same metadata rules apply to empty and non-empty hashes.
A malformed non-empty hash, invalid metadata, or multiple metadata files still cause an error.

Before a successful save, CI records each unit whose committed fingerprint is newer than that marker.
It preserves the records of reused units and deletes units without valid records.
The trace also covers units built by nested Cargo commands and by `dx`.
The trace works without Cargo JSON messages or a list of selected units.

## Inputs and dependencies

Compile records include every path in rustc's `.d` file and Cargo's implicit workspace configuration.
The workspace manifest has a separate input representation.
Cargo resolves `Cargo.lock` into each unit's dependency graph and fingerprint, so `Cargo.lock` is not an implicit file input.
A unit that reads `Cargo.lock` directly still declares it through rustc's `.d` file or `rerun-if-changed`.
Cargo 1.100.0 writes compile `.d` files under `build/<package>/<unit id>/out/`.
The cache tool supports this layout.
Cargo's encoded dep-info omits immutable registry package sources, so it cannot replace the full rustc path list.
The record also preserves rustc's environment dependencies and Cargo's filtered environment dependencies.
Environment values use SHA-256 in the record, so the record does not expose secret values.
Cargo continues to compare environment values and compiler configuration independently of file mtimes.

Build-script run records include every `rerun-if-changed` input.
Directory inputs include recursive file content, membership, empty directories, and directory links.
A script without a file declaration uses its whole package directory, without Git metadata or target output.
Records also bind dependency records by SHA-256.
An unbuilt consumer cannot acquire a new dependency record after another unit rebuilds.
Dependency changes invalidate every affected variant, including variants that the current job does not select.
If several profiles share the same Cargo fingerprint, the record binds every match.
This conservative dependency set avoids a guess about the producing profile.

## Workspace manifest inputs

The root package always keeps a raw `Cargo.toml` snapshot.
A package that reads the root manifest also keeps that raw snapshot.
This rule covers rustc dep-info, build-script declarations, and directory declarations.
A raw comparison detects every byte change, including a comment.

A non-root package in the workspace uses a scoped digest when the tool can represent its workspace relationship.
The projection removes the root package's dependency tables and features.
It also removes unreferenced entries from `workspace.dependencies`.
The projection retains package metadata, workspace lints, profiles, membership, patch configuration, and other global content.
It retains the complete inherited declaration for each dependency key that the package names with `workspace = true`.
Normal, build, dev, renamed, optional, inactive, target-specific, and legacy dependency forms all select their central declaration.
A change to inherited authors therefore invalidates every variant of the affected package.
A root dependency edit does not invalidate an unrelated package through file content alone.
Cargo still resolves the graph and features before it accepts any retained unit.
The projection does not implement Cargo's resolver or evaluate target conditions.
Global edits and inactive inherited declarations keep conservative invalidation.

The digest uses a domain-separated, deterministic encoding for strings, Booleans, integers, arrays, and tables.
It preserves array and table order.
Unsupported values or shapes, a missing inherited declaration, and an unknown workspace relationship select the raw file instead.
A linked root manifest also selects the raw file.
A package in another workspace and a registry package are outside the outer root's scope.
The tool never removes an explicit raw root input from a record.

## Restore

Each record has a format version and an integrity hash.
Workspace input paths are relative to the checkout.
Cargo home input paths remain absolute.
Owned target inputs use paths relative to the target directory.
A missing file, changed content, changed directory membership, or damaged record deletes the unit on restore.
The restore also deletes affected consumers.
Only then does it set tracked checkout files and directories to one fixed old time, including submodules.
It never invalidates changed content through a comparison between two runners' clocks.
There is no source commit stamp.

Set `JBOTCI_CARGO_INPUT_DIAGNOSTICS=1` to enable restore and save diagnostics on stderr.
The JSON result on stdout stays unchanged.
Restore prints each rejected unit, its direct causes, and its propagated causes.
A cause names a raw path, a directory, the scoped workspace manifest, a dependency, or a damaged record.
Restore also aggregates each reason by package.
Save prints built, reused, and removed units.
The trace does not identify fresh selections, so save marks unselected units as not observable.
Diagnostics omit file contents, environment values, command arguments, and full records.

For a local reuse probe, run `begin`, `restore`, each traced Cargo command, and `save` with the same session and target.
Enable the diagnostics variable for `restore` and `save`.
If Cargo fingerprint logs are necessary, set `CARGO_LOG=cargo::core::compiler::fingerprint=info` only on the traced build subprocess.
Compare the rejection reasons with Cargo's `Fresh` and `Compiling` lines for each command.
Compare executable behavior and test totals with a clean build of the same revision.
Do not enable Cargo fingerprint logs for normal CI.

## Build tracing

CI traces the builds that it already runs.
`strace -f --seccomp-bpf` follows build scripts, compiler processes, and nested Cargo or dx commands.
The kernel filter stops the tracer only for the requested system calls.
It avoids tracing every read, write, and memory mapping during compilation and linking.
The check compares repository file reads with each unit's declared input set.
It excludes test execution, immutable registry source, system files, and owned target output from this contract.
The trace records the files that a unit opens.
It does not record metadata queries such as `stat`.
A build script must declare files whose metadata affects its output with `cargo:rerun-if-changed`.
For a procedural macro, track the file through the consuming crate's build script or rustc dep-info.
A deliberate undeclared read fails the regression fixture.
An unreadable input record for a workspace or vendored unit fails the contract check.
The trace parser retains file paths, unit metadata, and process identities.
It records the executable, parent PID, and argument count without argument values or environment values.
The path of an executed program (`exe`) is not an argument or an environment value, so it can appear in process identities in the journal and on stderr even when it lies outside the traced target.
When the executable is inside the traced target, a rejected operation also records its target-relative path.
The trace decides a candidate from the operation position in the traced target.
Cargo 1.100.0 runs a build script as `build_script_<stem>`.
An executable with that name under a profile `build` directory is a build-script candidate.
The trace does not treat a name that starts with `build-script-` as a build script.
When that executable is in the Cargo 1.100.0 unit place, the trace reads its fingerprint first.
When the fingerprint has an exact test or bench marker, the trace does not make the execution a unit.
The exact markers are `test-lib-`, `test-bin-`, `test-integration-test-`, `test-example-`, and `test-bench-`.
`test-bench-` is the bench marker.
The `rustc` compilation of that test remains a unit.
When the fingerprint is missing, the trace rejects the execution.
When the marker is another `test-` or `bench-` name, the trace rejects the execution.
A `.json` sidecar is not the marker.
An exact marker must be a regular file.
When the marker name is a directory, the trace rejects the execution.
When the marker name is another entry that is not a regular file, the trace rejects the execution.
A `rustc` call with Cargo metadata is a unit candidate.
The trace does not use environment values for that candidate decision.
When a candidate differs from the Cargo 1.100.0 layout, the trace rejects the operation.
A missing environment value, a malformed id, or an unknown shape is a rejection.
When an operation is outside those positions, the trace does not make it a unit.

## Threat model

The cache tool protects an honest build in the CI image.
It protects that build against configuration drift and against a layout change.
A traced build that deliberately places a fake `rustup` first on `PATH` is outside this tool.
A traced build that swaps the rustup home through a symlink during the trace is outside this tool.

## Compiler selection

The supported compiler is the real path of the pinned toolchain `rustc`.
Before the trace starts, the trace resolves that path from the traced workspace.
It runs `rustup which rustc` and then takes the real path.
The trace clears `RUSTUP_TOOLCHAIN` for that one resolution.
The workspace pin then selects the toolchain.
The trace reads the channel from `rust-toolchain.toml`.
The version line must equal `rustc` plus that channel, then a space or the end of the line.
When the resolved file is the rustup proxy, the trace rejects the build.
When the compiler version differs from that channel, the trace rejects the build.
When `rustup` is absent, the trace uses `rustc` on `PATH` and takes that real path.
When the exec name is `rustc` or `rustc.exe`, that exec is a compiler exec.
When the real path name is `rustc` or `rustc.exe`, that exec is a compiler exec.
When the exec carries `--crate-name` and `-C metadata=`, that exec is a compiler exec.
A caller such as Cargo can search `PATH` before it calls `execve`.
The `execve` syscall uses the path that its caller supplies.
The trace uses `PATH` to resolve a bare program name.
When the loaded file is the rustup proxy, the trace runs `rustup which rustc` in that process directory.
The selected file must be the supported compiler.
When a bare `rustc` name loads the rustup proxy, the resolved compiler file is the compile unit.
A call with Cargo metadata then records that unit.
When a compiler exec resolves to another file, the trace rejects the build.
The dx rules below name the exceptions.
The trace reports one error for that path.
The compiler configuration is not supported.
When a process sets `RUSTC`, that value must have this same real path.
When that value is a bare name or the rustup proxy, the trace resolves it the same way.
Cargo sets `RUSTC` on a build script after it resolves the compiler.
When a process sets `RUSTC_WRAPPER`, the trace rejects the build.
When `RUSTC_WRAPPER` is empty, the trace accepts the command.
When `RUSTC_WORKSPACE_WRAPPER` is empty, the trace accepts the command.

## Environment and workflow pins

Before the trace starts, the trace sets `RUSTUP_AUTO_INSTALL` to `0`.
Every `rustup` call in the trace uses that same value.
Rustup then does not download a toolchain during that trace.
The Render image workflow sets the same variable for every job.
Before the first compiler query, the trace reads its own environment.
When `GITHUB_ACTIONS` is `true`, `RUSTUP_HOME` must equal the pinned home in the Test workflow.
When `GITHUB_ACTIONS` is not `true`, `RUSTUP_HOME` must name an existing directory, and that directory can differ from the pinned home.
`CARGO_TARGET_DIR` must equal the session target.
`RUSTUP_TOOLCHAIN` must be unset, or it must equal the channel in `rust-toolchain.toml`.
When a value does not match, the trace stops.
The compiler configuration is not supported.

When the pinned home exists, the Cargo cache integration tests use that home.
When the pinned home is absent, those tests use `RUSTUP_HOME` from the environment.
When that variable is absent, those tests use the `.rustup` directory in the home directory.
The trace reads workflow declarations at startup with PyYAML.
The Debian package `python3-yaml` provides PyYAML.
CI installs that package in each job that runs the trace.
The `begin`, `restore`, and `save` commands use only the Python standard library.
`RUSTUP_HOME` has one declaration in the Test workflow.
It has one declaration in the Render image workflow.
The two values are the same path.
A second declaration is an error.
A flow mapping is a declaration.
A quoted key is a declaration.
An inline comment is not part of the value.
The drift tests compare Rust pins with the channel in `rust-toolchain.toml`.
The image check is a cheap guard. It is not a complete Dockerfile parser.
They read job container images and workflow or job `env` values.
They accept registry prefixes and tags such as `1.100.0-slim-bookworm`.
The repository name is the last path component before the tag or the digest.
The build configuration names the Dockerfiles that the check reads.
`render.yaml` names one Dockerfile through `dockerfilePath`.
A workflow names a Dockerfile through the `file` input of `docker/build-push-action`.
The check reads each line of a Dockerfile alone.
It reads the second word of each line whose first word is `FROM`, in any letter case.
It does not join a continued line, and it does not know a heredoc.
A continuation line or a heredoc line that starts with `FROM` is read as an instruction.
If a `FROM` instruction has a flag such as `--platform=`, the flag is the second word. The image stays unread.
If a `FROM` instruction continues on the next line, the image on that line stays unread.
A stage name, or an image that is only a build argument, is not a Rust image unless its repository name is `rust`.
If it is not a Rust image, the tests compare nothing.
If its repository name is `rust`, the check raises `PinError`. Two forms are `FROM rust AS final` and `FROM ${BASE:-docker.io/library/rust:1.99.0-bookworm}`.
A build argument in the tag of a Rust image raises `PinError`. One form is `FROM rust:${RUST_VERSION}-bookworm`.
The tests compare each Rust image that the check finds with the channel.
The tests do not read Rust image references in shell commands.
If a container needs a digest, use the resolver output.
The resolver reads the tag and obtains the matching digest.
The tests compare the version text in this guide and `README.md` after they read Markdown formatting.

## Release compiler checks

The release workflow calls the tool `tools.release_compiler`.
The tool reads `rust-toolchain.toml` with `tomllib`.
`tomllib` is the Python reader for TOML.
The tool compares the `release` line from `rustc -vV` with the channel in that file.
On Linux, the tool also compares the `host` line with the expected host.
Each release step only calls the tool.

On Linux, the call comes after the `apk` install of `python3` and before `cargo rustc`.
On macOS and Windows, the install step calls the tool with the expected version line.
On Windows, the build step uses PowerShell.
When `$LASTEXITCODE` is not zero after `cargo build`, the Windows build step fails.
The CI job for a pull request runs the unit tests for the tool.
Those tests use toolchain files with Unix line endings (LF) and Windows line endings (CRLF).

## Dioxus wrapper

`dx` is the Dioxus command.
The pinned CLI is 0.7.10. Its wrapper and nightly graph probe remain active.
The [Cargo fingerprint fix](https://github.com/DioxusLabs/dioxus/pull/6137) targets the upstream main branch, not the 0.7.10 release.
That fix does not replace our content records for restored CI caches.
The [0.7.10 release](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.10) only fixes hotpatch package naming.
Before the traced command starts, the trace looks up `dx` on `PATH`.
The trace reads the Dioxus CLI version from the Render image workflow.
The workflow file must contain one `DIOXUS_CLI_VERSION` declaration.
A declaration at any indentation counts.
When the file has a second declaration, the trace does not start.
When the value is not a dotted version, the trace does not start.
The version line is `dioxus` plus that version.
One hex hash can follow inside parentheses after one space.
The hash has no spaces.
When the line has any other text, the trace rejects that file.
When the line matches, the trace records the real path of that file.
The trace accepts `RUSTC_WORKSPACE_WRAPPER` for this file only.
Any other workspace wrapper is rejected.
The compiler configuration is not supported.

Cargo runs that file as `dx`, then the compiler path, then the compiler arguments.
The compiler path is the second argument.
When the second argument does not resolve to the supported compiler, the trace rejects that exec.
The child `rustc` records the compile unit.
The wrapper exec does not record a unit.
The trace records that unit once.
When the rustup proxy then execs the supported compiler in that same process, the trace keeps the one record.

That `dx` also runs `cargo +nightly rustc --unit-graph` before the build.
When nightly is absent, that probe fails.
Then `dx` builds with the pinned compiler.
When a nightly `rustc` still runs under this `dx`, the trace accepts one probe form.
The probe has `-vV` or `--print`.
The probe has no Cargo metadata.
A nightly compile is rejected.
Cargo reads `.cargo/config.toml`, `.cargo/config`, and `config.toml` under `CARGO_HOME`.
When one of those files contains `build.rustc`, `build.rustc-wrapper`, or `build.rustc-workspace-wrapper`, the trace rejects the build.
The path rule rejects a compiler that those file checks do not name.

## Build scripts for an explicit target

When Cargo passes `--target`, the build-script binary stays in the profile for the host.
`OUT_DIR` is under the `TARGET` value from that build script.
When `TARGET` is absent, the trace rejects that split layout.
When `TARGET` differs from that directory, the trace rejects the script.
The trace records the run unit next to `OUT_DIR`.
When the executable matches the Cargo 1.100.0 build-script place, a missing compile fingerprint is an error.

## Strace line forms

The parser reads each strace line as one change to process state.
A line that contradicts this model fails the run.

Our CI build runs strace, so the trace producer is trusted.
The parser's job is to interpret every trace that real strace prints accurately.
It does not defend against crafted traces or crafted filesystem layouts.

A complete call has its arguments and its result on one line.
The parser applies that result to the current generation.
A `clone`, `fork`, `vfork`, or `clone3` call on that line starts a new clone record.
The record stays in flight until the result is known.

Strace writes a `clone`, `fork`, `vfork`, or `clone3` entry at syscall entry, before the kernel creates the child.
Therefore, a creator's clone entry line always precedes its child's first line.
If another process prints before that clone returns, strace closes the entry line with ` <unfinished ...>` and later prints `<... NAME resumed>` with the result.
A clone result whose entry line does not precede a live unowned child's first line contradicts this rule and fails the run.

An unfinished call ends with the marker ` <unfinished ...>`.
The marker counts at the end of the line.
The same words inside a quoted path or a quoted argument do not start an unfinished call.
The parser saves the call text and waits for the matching resume line.
A clone call in this form stays in flight.

A resume line starts with `<... NAME resumed>`.
NAME is the syscall that the resume finishes.
When strace does not know the syscall, NAME is `???`.
The parser joins the saved call text to the resume text.
The joined text is then one complete call.
A resume whose NAME differs from the saved call fails the run.

The parser records the path from the `-yy` result.
That path is the file the kernel opened.
The parser does not record the path argument in its place.
The parser decodes strace escapes (`\NNN`, `\xHH`, `\\`, `\"`, `\t`, and the other C escapes strace emits) in every `-yy` path and path argument before it compares or records that path.
When the decoded `-yy` path is absolute, the parser records that path.
A result such as `pipe:[inode]` is not absolute, so the parser records no open.

Strace can add a file-type note after the resolved path.
The note sits inside the same brackets, as in `</dev/null<char 1:3>>`.
The parser removes that note before it records the path.
Strace can also add `(deleted)` after the closing bracket, as in `</path/file>(deleted)`, or ` (deleted)` at the end of the path inside the brackets.
The parser removes those marks before it records the path.

A resume with no saved call fails the run for a success result.
A success result is `= 0` or `= N`.
N stands for a numeric pid or a file descriptor.
A result of `= ?` or `= -1` with no saved call is dropped.

One resume form is `<... NAME resumed> <unfinished ...>) = ?`.
This form is a resume with an unknown result.
It is not a new unfinished call.
For a clone, the child pid stays unknown.
The clone record becomes an unknown child.

A result `= -1 E...` means the call failed.
A result `= ? ERESTART...` also means the call failed.
A failed clone creates no child.
The parser drops that clone record.
The parser also clears the in-flight marker on that parent.

A bare result `= ?` means strace did not read the return value.
For a clone, a child can still exist.
The parser keeps that clone as an unknown child.
The parser does not record that clone as a failure.

`+++ exited with N +++` ends the current generation.
`+++ killed by SIG +++` ends the current generation.
An in-flight clone on that process becomes an unknown child.
The next event for that pid starts a new generation.
The new generation does not keep the old unit.

`<pid changed to L ...>` saves the call text on the current pid.
The call continues on pid L after the switch line.
This line does not finish the call.

`L +++ superseded by execve in pid T +++` ends generation T.
When T and L share one known owner, the parser moves the saved `execve` text from T to L.
When T and L do not share an owner, the line fails the run.
A later `<... execve resumed>` on L must end with `= 0`.
Any other result on that resume fails the run.

## Process diagnostics

Strace's `-Y` option supplies process names, including names for short-lived threads.
For an unknown PID, the reader also attempts a live `/proc` snapshot for diagnostics.
Unavailable identity fields remain null. These snapshots never determine a Cargo unit's ownership.
Only reported fork results supply the parent context for input accounting.

When one buffered generation has a certain owner, the clone result adopts that generation.
The clone entry is before that generation's first event.
No exit of that generation is before the clone entry.
When those bounds hold for a live generation, that result adopts the generation and replays its opens.
A second result for that same generation fails the run.
A clone result whose entry does not precede a live unowned generation's first event contradicts strace's line order, fails the run, and records no open for that generation.

For an exited generation whose clone entry precedes its first event, the result adopts the generation immediately when this clone is the sole eligible creator.
When another in-flight clone can still create that exited generation, the result waits.
The trace records no open until every other in-flight clone is ruled out.
When a second result names the waited generation, or another eligible creator becomes an unknown child, the trace fails and records no open for that generation.

A clone whose result is a bare `= ?`, or whose parent exits while the clone is in flight, remains an unknown-child candidate for later generations.
If a later child exits before its own clone result appears, that earlier unknown child prevents adoption and fails the run with `unbound-clone`.
That refusal fails safe rather than guessing ownership.

When that generation has no cache input, the result does not fail the run.
Every other result retires the buffer and fails the run.
An adoption records the unit on that generation.
A later generation of the same pid keeps its own unit.

An incomplete-process error prints these identities and any interrupted parent forks from the journal.

A process-wide exit can interrupt a clone before strace reports the new thread ID.
The new thread then emits only teardown placeholders and a termination event.
If every buffered event matches those exact forms, the parser closes that PID.
Its journal records the accepted placeholders and the explicit termination as `unattributed-exit`.
It never discards an exec, directory change, file open, or other unknown operation through this rule.
Those events remain buffered until the reported parent context arrives.

An exit ends that process generation.
A later event for the same PID starts a new generation.
The new generation does not keep the old unit, the old working directory, the old identity, or the old buffered events.

The trace does not fail for one unknown generation.
That generation has no known owner.
It exits with no file open, no directory change, and no completed exec.
The killed child of `sh -c sleep` is in this group.
Strace shows an unfinished exec and a kill.

The same child can resume that exec with an unknown result.
That result is not a completed exec.
The child reads no build input.
When a resumed file read has no saved call, the trace fails.

An abbreviated or genuinely incomplete trace still fails CI and prevents a cache save.
When the tests pass, an undeclared read must still fail the input contract.
Missing coverage cannot establish that contract, so CI does not replace this failure with a cache warning.
Each job also requires the checkout's tracked content to stay unchanged while it builds.

## Project build inputs

The native script declares the full C++ tree, patches, shim, wrapper, and build helper.
Each native script rerun replaces copied sources and native outputs.
Bindgen tracks original and system headers.
It does not register headers under this run's `OUT_DIR` as external inputs.
Those copied headers are outputs of the run, and their original tree and patches already supply the input records.
The UI and server declare Git inputs for their build tags in local builds.
Cached CI jobs supply `JBOTCI_GIT_COMMIT` for every Cargo call.
The scripts then use that value without reading Git files.
Per-job checkout credentials therefore do not invalidate otherwise unchanged units.
The dictionary and CLL scripts declare their source data and edition metadata.
The contract scanner declares the source trees that it scans.
`option_env!("JBOTCI_WEB_EMBEDDINGS_BASE_URL")` already appears in rustc's environment dependencies.
The regression proves that changing its value rebuilds the unit.

## Cache keys and saved output

Input records use format 3.
Restore rejects format 2 records without translating their mixed raw and implicit inputs.
The `target-v6` keys in Test and Render reject every earlier cache archive.
Both workflows move to the new record format and key namespace together.
The first producer for each workflow starts with a cold target cache.
The key includes the full `rustc -vV`, runner OS, immutable container image digest, and installed system package hash.
An image resolution job pins the manifest before the cached job starts.
The first restore prefix matches the same OS, build environment, and `Cargo.lock` hash.
The second restore prefix omits the `Cargo.lock` hash.
A build that edits `Cargo.lock` then restores the newest cache for the same OS and build environment.
Cargo rebuilds only the units whose resolved dependencies or inputs changed.
`tools.cargo_inputs restore` evicts any unit whose declared file inputs changed.
Only successful jobs save target caches.
DX state and other generated state stay out of the cache.
CI disables and removes incremental directories because their session hashes do not identify Cargo units.
Cargo recreates uplifted outputs, which are copies outside the unit directory.
Save and restore remove the entire `examples` directory for that profile.
The original examples stay in the retained unit directories.
Save and restore keep the profile `build` directory.
They also keep `.cargo-lock`, `.cargo-artifact-lock`, and `.cargo-build-lock`.
Cargo 1.100.0 writes those three lock files.

Save and restore remove every other entry in the profile.
That removal includes a `deps` directory.
