# Publish embedding packs

Run the R2 publishers on Linux or macOS.
They refuse non-Unix hosts before they read credentials, build files, or start uploads.
They use Wrangler 4.149.0 from one local installation.
They invoke the installed CLI with Node 22 or later and never resolve packages through npx.
The publisher reads the installed package version before it starts a build or upload.
A missing installation, wrong version, or missing account stops the command.

Install Wrangler once on the publishing host, before you start any publisher:

```sh
export JBOTCI_R2_WRANGLER_DIR=/build/jbotci/tools/r2-publisher
npm install --prefix "$JBOTCI_R2_WRANGLER_DIR" --save-exact wrangler@4.149.0
export CLOUDFLARE_ACCOUNT_ID=fe55e0fbc7fbba2097b5f1e31957470f
```

Keep this installation unchanged while publishers run.
Set `CLOUDFLARE_API_TOKEN` with object read and write access, or use existing Wrangler credentials.
`JBOTCI_R2_WRANGLER_DIR` names the installation directory, which contains `node_modules/wrangler`.
`CLOUDFLARE_ACCOUNT_ID` must contain 32 hexadecimal digits.
The publisher passes this account to every upload and download command.
It disables Wrangler metrics and interactive input.

The read-back obtains credentials from the pinned Wrangler `auth token --json` command.
The publisher captures credential stdout and stderr in memory.
It forces `WRANGLER_WRITE_LOGS=false` for every child, including the credential child.
This overrides any value from the parent environment.
The pinned CLI otherwise writes credential JSON to its log file.
Capturing stdout alone does not stop that file write.

The publisher forces `WRANGLER_LOG=log` and `WRANGLER_LOG_SANITIZE=true`.
It removes inherited Wrangler log paths and structured output paths.
It removes Node debug, startup instrumentation, TLS key logging, and YAML token trace controls.
It forces `NODE_V8_COVERAGE` to an empty value because Node forwards that variable when a child environment omits it.
These controls cannot turn child logging back on.

Each upload command has a 180-second limit.
Each read-back command has the same limit.
The read-back uses Node's raw HTTP client and the Cloudflare API.
The same 180-second limit covers credentials, metadata, and body download.
The request advertises `br` for a Brotli upload and `identity` for an uncompressed upload.
Node keeps the response bytes encoded when the server returns `Content-Encoding: br`.

The publisher lists the exact object to read its stored size, MD5 ETag, Content-Encoding, Content-Type, and Cache-Control.
The stored size and plain MD5 must equal those of the local upload file.
The stored encoding must also match, with no encoding field for an uncompressed upload.
The stored Content-Type and Cache-Control must equal the values of the planned upload.
A missing metadata object, missing size or ETag, malformed value, or multipart ETag fails the comparison.

The publisher compares the listing ETag with the body's quoted MD5 after removing one optional `W/` prefix.
Cloudflare marks uncompressed responses weak, so this comparison accepts a matching weak ETag.
This ETag comparison detects changes between the listing and the body read.
The local metadata proof and the body's SHA-256 provide the content proof.
A missing body ETag, a different digest, or extra prefixes fail.

The response must match the uploaded file through size and SHA-256.
For a Brotli upload, only an encoded response can succeed.
A decoded response fails because it does not prove the identity of the stored bytes.
The planner also validates each Brotli sibling against the original file before publication.

The skip path and full read-back share the stored metadata parser and the file reader for MD5.
An unexpected encoding or a different body stops the attempt.
Wrangler's fetch client decodes compressed responses, so `r2 object get` does not preserve stored Brotli bytes.
The [Cloudflare compression guide](https://developers.cloudflare.com/speed/optimization/content/compression/) describes response transformations and content negotiation.
The [R2 object API](https://developers.cloudflare.com/api/resources/r2/subresources/buckets/subresources/objects/) describes metadata and body reads.

If a command fails or times out, or if a read-back is incomplete, the publisher tries again.
It makes at most three attempts, with waits of two and four seconds.
For a data object or a manifest, each new attempt starts with a check of the stored object, because a failed upload command can still store the object.
A final failure names the object and stops publication.
A stored data object or manifest that differs stops publication without another attempt.

Read-back errors include a diagnostic from stderr.
The publisher accepts known diagnostic codes and bounded ASCII ETag fields.
It redacts all other stderr text.
It retains at most 4,096 stderr bytes and drains the rest without retaining them.

An ETag mismatch also reports the raw body and stored ETags, with at most 128 ASCII characters per value.
A non-ASCII ETag uses a placeholder.
ETag values use JSON quotes, so control characters cannot create new log lines.

A timeout kills the entire command process group and reaps the child.

Read-back files use `CARGO_TARGET_DIR/r2-readback`, or `target/r2-readback` when the environment variable is absent.
The publisher removes each temporary directory after success or failure.
Four data objects can run together.
The manifests and then the catalog run in order after all required data comparisons pass.
A failed batch prevents the later manifests and the catalog from publication.

## Each key is written once

Clients keep a data object for one year, and each manifest names the digests of its data objects.
A new object under an old key gives a client a mixture of two releases.
For this reason, the publisher never replaces a stored data object or manifest.
This rule applies with and without `--skip-unchanged`.

Before each write, the publisher checks the key in R2:

- If the key is absent, the publisher uploads the object and reads it back.
- If the stored object is equal, the publisher reuses it and uploads nothing.
- If the stored object differs, or if the check is still incomplete after three attempts, the publication stops.

An equal object has the same stored bytes, encoding, Content-Type, and Cache-Control.
The stored bytes of a Brotli object are the bytes of the `.br` file.
The same content in a different Brotli stream is therefore a different object.
A key is absent only when the exact listing omits it and the object request returns HTTP 404.

Only the catalog of a family, such as `embeddings/gguf/v1/catalog.json`, changes in place.
It is always the last write.
A stop before the catalog leaves the published release as it was.
The stopped run can leave new objects in R2, but no catalog names them.
Do not delete them.

Run one publisher at a time.
The check and the write are two requests, so the publisher does not protect a key against a second publisher.
Keep the exported files, their `.br` files, and the model files unchanged until the publication finishes.

Each key and each prefix consists of parts with single slashes between them.
A part contains only the characters `A-Z a-z 0-9 . _ -`, and it is never `.` or `..`.
The read-back and Wrangler treat other characters, such as `#` and `%`, in different ways, so they could address two different objects.
The publisher refuses such a prefix when it reads the command line.
It refuses such a file name before the first request to R2.
The error names the key.

### When a publication stops

The message `already exists and differs from the local file` names the key, the local file, and each difference.
The local file is not the file that R2 stores under that key.
A usual cause is a new build between two runs, because a new build can keep the pack name and change the bytes.
Do one of these:

- If the stored object belongs to a release or to an interrupted run, restore the exact files of that run. Then run the same command again. The publisher reuses the objects that R2 already holds.
- If you want to publish the new files, build them under a new version, so that every changed object gets a new key. The clients must use the same new version.

Treat a new version as a release change. Do not change one constant and retry the upload.

- For native packs, coordinate the pack ID with native setup in `crates/jbotci-embeddings/src/lib.rs`. Older clients can reject a new ID. The 330M input format in `crates/jbotci-embedding-inputs/src/lib.rs` also affects web packs.
- For web packs, change `ARTIFACT_VERSION` together in `tools/embedding-pack/f2llm/build-vector-pack.py` and `validate-vector-pack.py`. If the vector space changes, update both scripts, `xtask-full` and the browser together.
- For model files, update the R2 prefixes and local output paths in `xtask-full/src/main.rs` together. Update the corresponding WebGPU and ONNX URLs in `crates/jbotci-ui/src/lib.rs`, and the WebGPU URL in `.github/workflows/render-image.yml`. Keep the old files available for older clients.

Before publication, make sure that the target clients accept the new packs and use the intended models.

Do not delete the stored object, and do not edit a pack ID in the exported files.
Clients can still hold the old object under that key.

### Releases that change only the dictionary or the book

Keep the model files of the last release, and do not publish rebuilt ones.
The manifest of a WebGPU model contains the full path of the ONNX file that the build read.
A build from another directory therefore gives a different manifest for the same model, and the publication stops at that manifest.
Use `--skip-build`, and give the kept model files and the new vector packs:

```sh
cargo xtask publish-f2llm-webgpu-r2 --skip-build \
  --model-out-root LAST_RELEASE_MODELS --vector-out-dir NEW_VECTOR_PACKS
```

### Other stop messages

The message `has no complete proof after 3 attempts` means that the publisher did not get a complete answer about the named object.
The cause at the end of the message names the request that failed.
Correct that cause, and then run the same command again with the same files.

The message `R2 catalog ... failed after 3 attempts` comes from the last write.
All data objects and manifests are complete at that time.
Run the same command again with the same files.

## Pre-publish live check

The release coordinator runs `verify-r2-object` before publication against one uncompressed object and one Brotli object.
The command reads R2 and never uploads, deletes, or repairs an object.
Its verifier has no upload method.
It uses the same pinned Wrangler installation, account, credential handling, and read-back proof as publication.
Set `JBOTCI_R2_WRANGLER_DIR` and `CLOUDFLARE_ACCOUNT_ID` as described above.

Use the built `xtask-full` binary for these examples.
Replace the uppercase arguments with the selected bucket, keys, and local paths.
`--file` names the original uncompressed file.
The command selects its valid `.br` sibling when present, exactly as the publish planner does.
The command expects the headers that a publication sets, and it knows the default catalogs of both families.
If you check the catalog of a custom prefix, add `--catalog-prefix PREFIX`.
Without this option, the command treats that file as a data object and reports a different cache policy.
`--brotli-file` requires that exact sibling, so a missing sibling cannot silently select an unencoded file.
A different path or an invalid Brotli pair fails before R2 access.

Run the positive uncompressed check with a local file that has no `.br` sibling:

```sh
xtask-full verify-r2-object --bucket BUCKET --key IDENTITY_KEY --file IDENTITY_FILE
```

Run the positive Brotli check with the original file and its valid sibling:

```sh
xtask-full verify-r2-object --bucket BUCKET --key BROTLI_KEY --file BROTLI_FILE --brotli-file BROTLI_FILE.br
```

Each JSON report includes the selected upload file and six facts: stored size, stored MD5, encoding, content type, cache policy, and body SHA-256.
Each fact reports `matched` or `mismatched`.
Both positive checks must report six matches and exit zero.
An unavailable read-back reports mismatches with a reason that the proof is unavailable.
Any mismatch exits nonzero without changing R2.
The Brotli proof compares the encoded bytes with the local `.br` file.

Prepare separate wrong local files for the negative checks.
For identity, use a different uncompressed file without a `.br` sibling.
For Brotli, use a different original file and its matching valid `.br` sibling.
Run the same commands with those local paths and the same remote keys.
Both negative checks must fail and report mismatched facts.
A malformed local Brotli pair fails local validation before the read-back and does not test the live proof.

## Skip unchanged data

The default mode downloads every stored object that it reuses, and compares all bytes.
Add `--skip-unchanged` to any R2 publish command to reuse matching data objects by their metadata.
This mode downloads only a sample of the reused data objects.
It still makes the full comparison for every manifest and for the catalog.
The order is data objects, their sampled comparison, manifests, and then the catalog.
A failed data object or sample prevents the later manifests and the catalog.

The publisher obtains a fresh REST listing for each target prefix before its data objects.
It requests up to 1,000 entries per page and follows the returned cursors.
The [R2 listing API](https://developers.cloudflare.com/api/resources/r2/subresources/buckets/subresources/objects/methods/list/) can include size, ETag, and HTTP metadata.
This lets one listing supply the proof fields without a separate request for each object.
The listing only shortens the work, and it never permits a write.
If the listing fails or omits an object, the publisher makes the full check of that object.
No cached listing or earlier publication receipt can authorize a skip.

A skip requires the stored size, content-type, cache-control, and content-encoding to equal the intended upload values.
It also requires a plain 32-digit hexadecimal MD5 ETag that equals the local upload file's MD5.
The size and digest describe the encoded `.br` file when the planner selects a Brotli sibling.

An absent `contentEncoding` field in a present HTTP metadata object means that the stored object has no Content-Encoding.
It matches only an upload that sets no encoding.
A present encoding must match exactly, and an empty value is malformed.
The publisher does not replace absence with `identity`.

A missing HTTP metadata object, content-type, or cache-control still prevents a skip.
The publisher always sets content-type and cache-control, so their absence cannot prove a match.
A multipart ETag, malformed value, other missing proof field, or mismatch leads to the full check of that object.
The full check then decides between an upload, a reuse, and a stop.

After the data objects, the publisher reads back a random sample of the skipped objects.
For each prefix batch, it samples the larger of 20 objects and 1% rounded up, limited to the skipped count.
It compares these downloads with the local files through the same full comparison.
A different body or a failed read stops the publish.
The sampler never repairs a mismatch by silently uploading that object.

The publisher prints its random seed and the sample size for each prefix batch.
Use `--skip-unchanged --skip-sample-seed NUMBER` to reproduce a sample with the same publisher build and object plan.
The sampler sorts keys before it shuffles them, so listing and filesystem order do not change the sample.
The seed option requires `--skip-unchanged`.
A command without the flag makes the full comparison of every object.

Each object emits a JSON status line for `skipped`, `reused-verified`, or `uploaded-verified`.
A `reused-verified` object was equal in the full check, so the publisher did not upload it.
A skipped line includes the matching live metadata.
Sampled objects also emit `sample-verified` after the full comparison succeeds.
At command exit, the publisher prints totals by prefix and corpus, including partial totals after a failed publish.
Model assets and objects outside a corpus pack use the `shared` corpus label.

Use this release order after review and merge approval:

1. Merge the accepted pack changes into `main`.
2. Publish the GGUF packs with `cargo xtask publish-gguf-embeddings-r2 --skip-build` from that checkout.
3. Publish the web packs with `cargo xtask publish-f2llm-webgpu-r2 --skip-build` from the same checkout.
4. Dispatch `render-image.yml` on `main`.

The Render image build needs the published GGUF packs.
A merge does not dispatch the workflow.
These commands write remote objects, so run them only with explicit publication authority.
