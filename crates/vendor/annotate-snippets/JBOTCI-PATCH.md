# Bounded diagnostic rendering

This copy comes from annotate-snippets 0.12.18 on crates.io.
The existing license files apply.

The patch adds `Renderer::render_into` for a caller that supplies a bounded writer.
The layout buffer refuses excess text before it grows.
The caller also bounds the final UTF-8 output, which includes style codes and line breaks.
The original `Renderer::render` keeps its output and its unrestricted limit.

The graphics renderer is `src/renderer/graphics.rs`.
The layout limit lives in `StyledBuffer` (`src/renderer/styled_buffer.rs`).
The no-graphics renderer has no layout buffer.
`render_into` applies the limit to that renderer's finished text after the text is allocated.

The shared server policy uses this entry point for diagnostics in issue #945.
A bound on the final capture buffer cannot control an earlier allocation inside the diagnostic renderer.
Preprocess, the source map, and whitespace normalization allocate before the layout limit applies.

A short message borrows each primary label.
The renderer appends that label and its separator straight to the layout buffer.
It does not build an owned copy of the label text before the layout limit applies.

The package manifest ends with an empty workspace table.
A Cargo command started in this directory uses that table.
