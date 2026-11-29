# Bounded diagnostic rendering

This copy comes from annotate-snippets 0.12.18 on crates.io.
The existing license files apply.

The patch adds `Renderer::render_into` for a caller that supplies a bounded writer.
The layout buffer refuses excess text before it grows.
The caller also bounds the final UTF-8 output, which includes style codes and line breaks.
The original `Renderer::render` keeps its output and its unrestricted limit.

The public entry point lives in `src/renderer/mod.rs`.
The graphics renderer is `src/renderer/graphics.rs`.
The layout limit lives in `StyledBuffer` (`src/renderer/styled_buffer.rs`).
The no-graphics renderer has no layout buffer.
`render_into` applies the limit to that renderer's finished text after the text is allocated.

The shared server policy uses this entry point for diagnostics in issue #945.
A bound on the final capture buffer cannot control an earlier allocation inside the diagnostic renderer.
Before the layout limit applies, the renderer still allocates in:
- `Preprocessed::preprocess` and `SourceMap` (`new`, `annotated_lines`, and `splice_lines` for suggestions);
- `format_origin`, which copies the origin `path` and `section` (plus line and column) into an owned `String` for full messages, short messages, and suggestions;
- `render_title`, which formats any `Id` hyperlink URL and builds the continuation-line padding string;
- `normalize_whitespace`, which copies a source line or unstyled title when it contains a replaced character;
- `draw_line` (copying the trimmed visible slice of a source line), `maybe_anonymized` (formatting line numbers), and per-snippet/per-line scratch collections during graphics layout.

The same patch reserves exact vector capacity before the layout limit.
`SourceMap::new` counts lines, then allocates that many line records.
`annotated_lines` does the same for annotated lines and for each line's annotations.
`normalize_whitespace` counts the normalized bytes, then allocates that many.
`draw_line` allocates the visible copy at that size.
`StyledBuffer` reserves the exact row length before it writes a cell when a finite layout limit is active, and `put_repeat` reserves repeated underline and bar ranges in one checked step.
`render_snippet_annotations` sorts unique active multiline depths with `sort_unstable_by_key`, avoiding a merge buffer.
`format_origin` and the line-number text reserve exact capacity too.
`Snippet::annotations` and `Group::reserve_elements` reserve the exact element count.
`src/renderer/heap.rs` computes a provable upper bound on every allocation for one snippet, including merge-sort scratch for `sort_by_key`, `StyledBuffer` storage, and rendered output bytes.
The server preflight adds these sizes.
When the sum exceeds the remaining budget, the preflight refuses the input.
A larger charge is allowed. A smaller charge is not.

A short message borrows each primary label.
The renderer appends that label and its separator straight to the layout buffer.
It does not build an owned copy of the label text before the layout limit applies.

The package manifest ends with an empty `[workspace]` table so that Cargo commands started in this directory do not discover the enclosing `jbotci` workspace, because this vendored crate is a path dependency rather than a workspace member.

`/Cargo.lock` is removed from `.gitignore`, and the committed `Cargo.lock` replaces the `Cargo.lock` shipped in the published `annotate-snippets 0.12.18` crates.io package (which the old `.gitignore` hid). This local replacement ensures that standalone `cargo test --locked` runs of the vendored crate resolve reproducible versions and that every package shared with the enclosing `jbotci` workspace matches the exact version and checksum that `jbotci` ships.

To regenerate `crates/vendor/annotate-snippets/Cargo.lock` after a vendor update or a workspace dependency update, seed it from the root `Cargo.lock` and resolve offline from the repository root:

```sh
cp Cargo.lock crates/vendor/annotate-snippets/Cargo.lock
cargo metadata --offline --manifest-path crates/vendor/annotate-snippets/Cargo.toml --format-version 1 > /dev/null
```

Cargo keeps every locked version from the root lock that still satisfies the manifest, adds the vendored dev-only dependencies, and drops unused packages. Verify that every shared package still matches the root lock with `python3 -m unittest tools.tests.test_vendored_locks -v`.
