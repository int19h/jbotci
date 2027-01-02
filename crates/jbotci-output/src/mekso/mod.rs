//! Typed mathematical notation projected from the gentufa syntax tree.

pub mod letters;
mod model;
mod presentation;
mod projection;
mod render;
mod serde;

pub use model::{
    CalculusKind, ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind, MathPlacement,
    MeksoDocument, MeksoExpr, MeksoNumberSign, MeksoPrefix, MeksoRun, NotationOrigin, PlainLeaf,
    PlainOccurrence, PlainSpacing, StandardFunction, WordSpan,
};
#[doc(hidden)]
pub use model::{
    MeksoDocumentData, MeksoExprData, MeksoRunData, PlainLeafData, PlainOccurrenceData,
    WordSpanData,
};
pub use projection::{project_mekso, project_recovered_mekso};
pub use render::{
    append_mekso_html_prose, append_mekso_linear, append_mekso_markdown,
    append_mekso_markdown_prose, append_mekso_markdown_with_ascii, append_mekso_mathml,
    write_inline_mathml, write_markdown_math, write_mekso_linear, write_tex_body,
    write_tex_body_with_ascii,
};
