//! Which text of the book is Lojban, so a reader can see it in another
//! orthography.
//!
//! The web reader, the HTML and Markdown renderers and the MCP tool all use
//! these rules, so a page shows the same words in Cyrillic or Zbalermorna in
//! each of them. A word converts through the morphology only, with the prose
//! options of `jbotci_orthography::display_lojban_text`.

use std::borrow::Cow;

use jbotci_orthography::{
    LojbanOrthography, display_lojban_phoneme_options, display_lojban_text, display_lojban_text_if,
    render_lojban_text_for_orthography, render_loose_latin_text_for_orthography,
};

use super::*;

/// Whether text that states no language of its own is Lojban, given the
/// elements around it.
///
/// An element that states a language decides for its content, as
/// `xml:lang` does. An element that states none keeps the scope of its
/// parent. Outside every element, text is not Lojban.
#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CllLanguageScope {
    lojban: bool,
}

impl CllLanguageScope {
    /// The scope outside every element: text there is not Lojban.
    pub const OUTSIDE: Self = Self { lojban: false };

    /// The scope of a construct whose kind decides, such as a `jbo` row of
    /// an interlinear gloss or a `veljvo` part of a lujvo.
    #[requires(true)]
    #[ensures(ret.text_is_lojban() == lojban)]
    pub fn lojban_if(lojban: bool) -> Self {
        Self { lojban }
    }

    /// The scope inside an element whose own language is `language`.
    #[requires(true)]
    #[ensures(ret.text_is_lojban() == language.map_or(self.text_is_lojban(), CllLanguage::is_lojban))]
    pub fn within(self, language: Option<&CllLanguage>) -> Self {
        Self {
            lojban: language.map_or(self.lojban, CllLanguage::is_lojban),
        }
    }

    /// The scope inside a language span.
    ///
    /// The span is Lojban by the shared rule (`cll_lojban_context`), so an
    /// English phrase inside a Lojban line keeps its letters. A Zbalermorna
    /// example keeps its own script when the reader picks another
    /// orthography for ordinary Lojban text.
    #[requires(true)]
    #[ensures(kind.role() == Some(CllPhraseRole::Zbalermorna) -> !ret.text_is_lojban())]
    #[ensures(kind.role() != Some(CllPhraseRole::Zbalermorna) -> ret.text_is_lojban() == cll_lojban_context(self.text_is_lojban(), kind, language))]
    pub fn in_span(self, kind: &CllLanguageSpanKind, language: Option<&CllLanguage>) -> Self {
        Self {
            lojban: kind.role() != Some(CllPhraseRole::Zbalermorna)
                && cll_lojban_context(self.lojban, kind, language),
        }
    }

    /// The scope inside a link. The shown text of a dictionary, rafsi or
    /// parse link is Lojban.
    #[requires(true)]
    #[ensures(ret.text_is_lojban() == (self.text_is_lojban() || cll_link_text_is_lojban(kind)))]
    pub fn in_link(self, kind: CllLinkKind) -> Self {
        Self {
            lojban: self.lojban || cll_link_text_is_lojban(kind),
        }
    }

    /// The scope of a lojbanization or lujvo-making line comment. A comment
    /// is not part of its line's Lojban, so only its own language decides.
    #[requires(true)]
    #[ensures(ret.text_is_lojban() == comment.language.as_ref().is_some_and(CllLanguage::is_lojban))]
    pub fn of_line_comment(comment: &CllLineComment) -> Self {
        Self::OUTSIDE.within(comment.language.as_ref())
    }

    /// Whether text that states no language of its own is Lojban here.
    #[requires(true)]
    #[ensures(true)]
    pub fn text_is_lojban(self) -> bool {
        self.lojban
    }

    /// `text` in `orthography` when it is Lojban here, and as written when
    /// it is not.
    #[requires(true)]
    #[ensures(!self.text_is_lojban() || orthography == LojbanOrthography::Latin -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
    pub fn display_text<'text>(
        self,
        orthography: LojbanOrthography,
        text: &'text str,
    ) -> Cow<'text, str> {
        display_lojban_text_if(orthography, text, self.lojban)
    }
}

impl CllExampleLine {
    /// The shown text of this legacy example line in `orthography`. The text
    /// of a Lojban line is in the orthography. Its comment is not Lojban, so
    /// it keeps its letters.
    #[requires(true)]
    #[ensures((orthography == LojbanOrthography::Latin || !self.kind.is_lojban()) && self.comment.is_none() -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, self.text.as_str())))]
    #[expensive_ensures(orthography == LojbanOrthography::Latin || !self.kind.is_lojban() -> ret == self.display_text())]
    pub fn display_text_in(&self, orthography: LojbanOrthography) -> Cow<'_, str> {
        if orthography == LojbanOrthography::Latin || !self.kind.is_lojban() {
            return self.display_text();
        }
        let shown = display_lojban_text(orthography, &self.text);
        match &self.comment {
            None => shown,
            Some(comment) if shown.is_empty() => Cow::Borrowed(comment),
            Some(comment) => Cow::Owned(format!("{shown} {comment}")),
        }
    }
}

/// Whether the shown text of a link of `kind` is Lojban.
#[requires(true)]
#[ensures(ret == matches!(kind, CllLinkKind::Dictionary | CllLinkKind::Rafsi | CllLinkKind::Parse))]
pub fn cll_link_text_is_lojban(kind: CllLinkKind) -> bool {
    matches!(
        kind,
        CllLinkKind::Dictionary | CllLinkKind::Rafsi | CllLinkKind::Parse
    )
}

/// One word of a cmavo list in `orthography`.
///
/// A word that the morphology accepts uses that rendering. A word that it
/// rejects uses the loose orthography map. The lists cite cmavo forms that
/// are not words of their own, such as experimental or bare forms, and the
/// web reader has always shown those in the selected orthography too. Every
/// output keeps that one rule, so the lists read the same everywhere.
#[requires(true)]
#[ensures(orthography == LojbanOrthography::Latin -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
pub fn display_cmavo_word(orthography: LojbanOrthography, text: &str) -> Cow<'_, str> {
    if orthography == LojbanOrthography::Latin {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        render_lojban_text_for_orthography(text, orthography, display_lojban_phoneme_options())
            .unwrap_or_else(|_| render_loose_latin_text_for_orthography(orthography, text)),
    )
}

/// How the renderers write the text of the book in one orthography.
///
/// Prose text follows its language scope. A cmavo-list cell that holds
/// words, such as `[word]`, one unlinked token or adjacent valsi parts,
/// writes each word with `display_cmavo_word`, and keeps its brackets as
/// they are. Those are the web reader's rules for the same cells.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CllTextContext {
    orthography: LojbanOrthography,
    mode: CllTextMode,
}

#[invariant(::Prose(_) => true, "every language scope is a valid prose scope")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CllTextMode {
    /// Ordinary text in a language scope.
    Prose(CllLanguageScope),
    /// The top level of a cmavo-list cell that holds words. Text here is a
    /// bracket, or `[word]` in one text node.
    CmavoCell,
    /// The text of a link or a Lojban span in a cmavo-list cell that holds
    /// words.
    CmavoWord,
}

impl CllTextContext {
    /// Prose outside every element.
    #[requires(true)]
    #[ensures(ret.orthography() == orthography)]
    pub(crate) fn new(orthography: LojbanOrthography) -> Self {
        Self {
            orthography,
            mode: CllTextMode::Prose(CllLanguageScope::OUTSIDE),
        }
    }

    /// The Latin context. Search text, embedding input and Discord output
    /// keep the book's letters.
    #[requires(true)]
    #[ensures(ret.orthography() == LojbanOrthography::Latin)]
    pub(crate) fn latin() -> Self {
        Self::new(LojbanOrthography::Latin)
    }

    #[requires(true)]
    #[ensures(ret == self.orthography)]
    pub(crate) fn orthography(self) -> LojbanOrthography {
        self.orthography
    }

    /// Prose in `scope`, with the same orthography.
    #[requires(true)]
    #[ensures(ret.orthography() == self.orthography())]
    pub(crate) fn with_scope(self, scope: CllLanguageScope) -> Self {
        Self {
            mode: CllTextMode::Prose(scope),
            ..self
        }
    }

    /// The context inside an element whose own language is `language`.
    #[requires(true)]
    #[ensures(ret.orthography() == self.orthography())]
    pub(crate) fn within(self, language: Option<&CllLanguage>) -> Self {
        match self.mode {
            CllTextMode::Prose(scope) => self.with_scope(scope.within(language)),
            CllTextMode::CmavoCell | CllTextMode::CmavoWord => self,
        }
    }

    /// The context inside a language span.
    #[requires(true)]
    #[ensures(ret.orthography() == self.orthography())]
    pub(crate) fn in_span(
        self,
        kind: &CllLanguageSpanKind,
        language: Option<&CllLanguage>,
    ) -> Self {
        match self.mode {
            CllTextMode::Prose(scope) => self.with_scope(scope.in_span(kind, language)),
            CllTextMode::CmavoCell | CllTextMode::CmavoWord => Self {
                mode: CllTextMode::CmavoWord,
                ..self
            },
        }
    }

    /// The context inside a link.
    #[requires(true)]
    #[ensures(ret.orthography() == self.orthography())]
    pub(crate) fn in_link(self, kind: CllLinkKind) -> Self {
        match self.mode {
            CllTextMode::Prose(scope) => self.with_scope(scope.in_link(kind)),
            CllTextMode::CmavoCell | CllTextMode::CmavoWord => Self {
                mode: CllTextMode::CmavoWord,
                ..self
            },
        }
    }

    /// The context of one cmavo-list body cell, in a list whose prose scope
    /// is `self`.
    ///
    /// A cell that holds words is `[word]`, an unlinked token, or adjacent
    /// valsi parts, as the web reader draws them. A linked token and every
    /// other cell are prose in the cell's own language.
    #[requires(true)]
    #[ensures(ret.orthography() == self.orthography())]
    pub(crate) fn cmavo_cell(self, cell: &CllCmavoListCell) -> Self {
        let holds_words = cell.word_cell().is_some_and(|word_cell| {
            word_cell.bracket().is_some() || word_cell.unlinked_token().is_some()
        }) || cell.word_parts().is_some();
        if holds_words {
            Self {
                mode: CllTextMode::CmavoCell,
                ..self
            }
        } else {
            self.within(cell.language())
        }
    }

    /// `text`, one text node of the book, in this context.
    #[requires(true)]
    #[ensures(self.orthography() == LojbanOrthography::Latin -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
    pub(crate) fn display<'text>(self, text: &'text str) -> Cow<'text, str> {
        match self.mode {
            CllTextMode::Prose(scope) => scope.display_text(self.orthography, text),
            CllTextMode::CmavoWord => display_cmavo_word(self.orthography, text),
            CllTextMode::CmavoCell => match crate::cmavo_table::bracketed_dictionary_word(text) {
                Some(word) if self.orthography != LojbanOrthography::Latin => {
                    Cow::Owned(format!("[{}]", display_cmavo_word(self.orthography, word)))
                }
                _ => Cow::Borrowed(text),
            },
        }
    }

    /// One cmavo word, such as a bracketed word or a valsi part, in this
    /// orthography.
    #[requires(true)]
    #[ensures(self.orthography() == LojbanOrthography::Latin -> matches!(&ret, Cow::Borrowed(written) if std::ptr::eq(*written, text)))]
    pub(crate) fn cmavo_word<'text>(self, text: &'text str) -> Cow<'text, str> {
        display_cmavo_word(self.orthography, text)
    }
}

/// Render each text leaf from its original byte range. A failed read or a
/// word across two leaves leaves the entire row to the old inline renderer.
impl CllInterlinearRow {
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|row| row.kind==self.kind && row.cells.len()==self.cells.len()))]
    pub fn display_row(&self, orthography: LojbanOrthography) -> Option<Self> {
        if !self.kind.is_lojban() || orthography == LojbanOrthography::Latin {
            return None;
        }
        let mut source = RowSource::default();
        for (index, cell) in self.cells.iter().enumerate() {
            if index > 0 {
                source.text.push(' ');
            }
            source.visit_inline_run(cell);
        }
        let surface = jbotci_orthography::SourceSurface::new(
            &source.text,
            orthography,
            &Default::default(),
            display_lojban_phoneme_options(),
        )
        .ok()?;
        let mut writer = RowWriter {
            surface,
            offset: Some(0),
            scope: CllLanguageScope::lojban_if(true),
        };
        let mut cells = self.cells.clone();
        for (index, cell) in cells.iter_mut().enumerate() {
            if index > 0 {
                writer.offset = Some(writer.offset? + 1);
            }
            writer.visit_inline_run_mut(cell);
            writer.offset?;
        }
        Some(new!(CllInterlinearRow {
            kind: self.kind,
            cells
        }))
    }

    #[requires(true)]
    #[ensures(ret.0.cells.len()==self.cells.len())]
    pub(crate) fn for_render(&self, context: CllTextContext) -> (Cow<'_, Self>, CllTextContext) {
        if let Some(row) = self.display_row(context.orthography()) {
            (Cow::Owned(row), CllTextContext::latin())
        } else {
            (
                Cow::Borrowed(self),
                context.with_scope(CllLanguageScope::lojban_if(self.kind.is_lojban())),
            )
        }
    }
}

use crate::visitor::{CllBlockVisitor, walk_inline, walk_inline_mut};

#[invariant(true)]
#[derive(Default)]
struct RowSource {
    text: String,
}

#[contract_trait]
impl CllBlockVisitor for RowSource {
    #[requires(true)]
    #[ensures(self.text.len()>=old(self.text.len()))]
    fn visit_inline(&mut self, inline: &CllInline) {
        match inline {
            CllInline::Text(text) => self.text.push_str(text),
            CllInline::Place { .. } | CllInline::Code(_) | CllInline::InlineMath { .. } => {
                self.text.push(' ')
            }
            _ => walk_inline(self, inline),
        }
    }
}

#[invariant(true)]
struct RowWriter<'a> {
    surface: jbotci_orthography::SourceSurface<'a>,
    offset: Option<usize>,
    scope: CllLanguageScope,
}

#[contract_trait]
impl CllBlockVisitor for RowWriter<'_> {
    #[requires(true)]
    #[ensures(old(self.offset).is_none() -> self.offset.is_none())]
    fn visit_inline_mut(&mut self, inline: &mut CllInline) {
        let Some(start) = self.offset else {
            return;
        };
        match inline {
            CllInline::Text(text) => {
                let end = start + text.len();
                self.offset = Some(end);
                if !self.surface.can_render_range(start, end) {
                    self.offset = None;
                    return;
                }
                if self.scope.text_is_lojban() {
                    *text = self
                        .surface
                        .render_range(start, end)
                        .expect("checked source range");
                }
            }
            CllInline::Place { .. } | CllInline::Code(_) | CllInline::InlineMath { .. } => {
                self.offset = Some(start + 1)
            }
            _ => {
                let parent = self.scope;
                self.scope = match inline {
                    CllInline::LanguageSpan { kind, language, .. } => {
                        parent.in_span(kind, language.as_ref())
                    }
                    CllInline::Link { kind, .. } => parent.in_link(*kind),
                    _ => parent,
                };
                walk_inline_mut(self, inline);
                self.scope = parent;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule for a span is the shared Lojban-context rule. An English
    /// phrase inside a Lojban line keeps its letters, and a cited Lojban form
    /// in English prose takes the reader's orthography.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn span_scope_follows_the_shared_lojban_rule() {
        let lojban = CllLanguage::lojban();
        let english = CllLanguage::parse("en").expect("en is a language tag");
        let phrase = |role| CllLanguageSpanKind::Phrase { role };
        let cases = [
            // (span, language, inside Lojban text, text in the span is Lojban)
            (phrase(None), Some(&english), true, false),
            (phrase(None), None, true, true),
            (phrase(None), Some(&lojban), false, true),
            (phrase(None), None, false, false),
            (
                phrase(Some(CllPhraseRole::CitedForm)),
                Some(&lojban),
                false,
                true,
            ),
            (
                phrase(Some(CllPhraseRole::ExampleLabel)),
                Some(&english),
                true,
                false,
            ),
            (CllLanguageSpanKind::JboPhrase, None, false, true),
            // A span with no language inherits its parent's scope. Every
            // foreign phrase in the book states its language.
            (
                CllLanguageSpanKind::ForeignPhrase { role: None },
                None,
                true,
                true,
            ),
            // A Zbalermorna example keeps its own script.
            (
                CllLanguageSpanKind::ForeignPhrase {
                    role: Some(CllPhraseRole::Zbalermorna),
                },
                Some(&lojban),
                true,
                false,
            ),
        ];
        for (kind, language, inside_lojban, expected) in cases {
            let scope = CllLanguageScope::lojban_if(inside_lojban).in_span(&kind, language);
            assert_eq!(
                scope.text_is_lojban(),
                expected,
                "{kind:?} {language:?} in Lojban: {inside_lojban}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn link_kinds_identify_lojban_link_text() {
        assert!(cll_link_text_is_lojban(CllLinkKind::Dictionary));
        assert!(cll_link_text_is_lojban(CllLinkKind::Rafsi));
        assert!(cll_link_text_is_lojban(CllLinkKind::Parse));
        assert!(!cll_link_text_is_lojban(CllLinkKind::Section));
        assert!(!cll_link_text_is_lojban(CllLinkKind::External));
        assert!(
            CllLanguageScope::OUTSIDE
                .in_link(CllLinkKind::Dictionary)
                .text_is_lojban()
        );
        assert!(
            !CllLanguageScope::OUTSIDE
                .in_link(CllLinkKind::Section)
                .text_is_lojban()
        );
    }

    /// An element's own language decides, and an element with none keeps
    /// the scope around it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn element_language_overrides_the_scope_around_it() {
        let lojban = CllLanguage::lojban();
        let english = CllLanguage::parse("en").expect("en is a language tag");
        let inside = CllLanguageScope::OUTSIDE.within(Some(&lojban));
        assert!(inside.text_is_lojban());
        assert!(inside.within(None).text_is_lojban());
        assert!(!inside.within(Some(&english)).text_is_lojban());
        assert!(!CllLanguageScope::OUTSIDE.within(None).text_is_lojban());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn example_lines_convert_only_lojban_text() {
        let line = |kind, text: &str, comment: Option<&str>| {
            new!(CllExampleLine {
                kind,
                text: text.to_owned(),
                comment: comment.map(str::to_owned),
            })
        };
        let jbo = line(CllExampleLineKind::Jbo, "mi klama", Some("(note)"));
        assert_eq!(
            jbo.display_text_in(LojbanOrthography::Cyrillic),
            "ми клама (note)"
        );
        assert_eq!(
            jbo.display_text_in(LojbanOrthography::Latin),
            jbo.display_text()
        );
        let natlang = line(CllExampleLineKind::Natlang, "I go", None);
        assert_eq!(natlang.display_text_in(LojbanOrthography::Cyrillic), "I go");
    }

    /// The Latin orthography writes every text as the book does, with no
    /// conversion and no copy.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_context_borrows_every_text() {
        let context = CllTextContext::latin().with_scope(CllLanguageScope::lojban_if(true));
        assert!(matches!(
            context.display("mi klama"),
            Cow::Borrowed("mi klama")
        ));
        assert!(matches!(context.cmavo_word("roi"), Cow::Borrowed("roi")));
        assert!(matches!(
            display_cmavo_word(LojbanOrthography::Latin, "zzzz"),
            Cow::Borrowed("zzzz")
        ));
    }

    /// A cmavo-list word converts by the morphology, and a form that the
    /// morphology rejects uses the loose map, as on the web.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmavo_words_fall_back_to_the_loose_map() {
        assert_eq!(
            display_cmavo_word(LojbanOrthography::Cyrillic, "coi"),
            "шой"
        );
        // A run of consonants with no vowel is no Lojban word.
        assert!(
            render_lojban_text_for_orthography(
                "zzzz",
                LojbanOrthography::Cyrillic,
                display_lojban_phoneme_options()
            )
            .is_err()
        );
        assert_eq!(
            display_cmavo_word(LojbanOrthography::Cyrillic, "zzzz"),
            render_loose_latin_text_for_orthography(LojbanOrthography::Cyrillic, "zzzz")
        );
        let cell = CllTextContext {
            orthography: LojbanOrthography::Cyrillic,
            mode: CllTextMode::CmavoCell,
        };
        assert_eq!(cell.display("[coi]"), "[шой]");
        assert_eq!(cell.display("["), "[");
    }
}
