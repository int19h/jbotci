//! What one page of the book takes from the rest of the book.
//!
//! The blocks of a page name each example by its ID and each place in the
//! book by the target of a link. A reader that holds only the page cannot
//! show those. [`CllPageReferences`] carries them next to the page, so a
//! reader needs no book of its own.

use std::collections::{BTreeMap, BTreeSet};

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, invariant, new, requires};
use serde::{Deserialize, Serialize};

use crate::visitor::{CllBlockVisitor, walk_block, walk_inline};
use crate::{CllBlock, CllError, CllExample, CllInline, CllLinkKind, CllSite, cll_link_href};

/// The examples and the places in the book that one page names.
#[invariant(examples.iter().all(|(example_id, example)| *example_id == example.anchor_id), "an example is keyed by its anchor ID")]
#[invariant(internal_hrefs.iter().all(|(target, href)| !target.is_empty() && !href.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CllPageReferences {
    /// Every example that the page shows, by its anchor ID.
    examples: BTreeMap<String, CllExample>,
    /// The href of every section or example link on the page, by the target
    /// as the link writes it. The href is the result of [`cll_link_href`].
    internal_hrefs: BTreeMap<String, String>,
}

impl Default for CllPageReferences {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        new!(CllPageReferences {
            examples: BTreeMap::new(),
            internal_hrefs: BTreeMap::new(),
        })
    }
}

impl CllPageReferences {
    #[requires(true)]
    #[ensures(ret == (self.examples.is_empty() && self.internal_hrefs.is_empty()))]
    pub fn is_empty(&self) -> bool {
        self.examples.is_empty() && self.internal_hrefs.is_empty()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn examples(&self) -> &BTreeMap<String, CllExample> {
        &self.examples
    }

    /// The hrefs of the page's section and example links, by link target.
    #[requires(true)]
    #[ensures(true)]
    pub fn internal_hrefs(&self) -> &BTreeMap<String, String> {
        &self.internal_hrefs
    }
}

/// Collects the names of the examples and of the places in the book that the
/// content of one page uses.
///
/// `examples` holds the examples that the page can show. The collector also
/// reads the blocks of each example that the page shows, because an example
/// can hold links of its own.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct CllPageReferenceCollector<'a> {
    examples: &'a BTreeMap<String, CllExample>,
    example_ids: BTreeSet<String>,
    link_targets: BTreeSet<String>,
}

impl<'a> CllPageReferenceCollector<'a> {
    #[requires(true)]
    #[ensures(ret.example_ids.is_empty() && ret.link_targets.is_empty())]
    pub fn new(examples: &'a BTreeMap<String, CllExample>) -> Self {
        Self {
            examples,
            example_ids: BTreeSet::new(),
            link_targets: BTreeSet::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn add_blocks(&mut self, blocks: &[CllBlock]) {
        self.visit_blocks(blocks);
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn add_inlines(&mut self, inlines: &[CllInline]) {
        self.visit_inline_run(inlines);
    }

    /// Whether `references` holds an entry for each name that the page uses,
    /// and no other entry.
    #[requires(true)]
    #[ensures(true)]
    pub fn names_exactly(&self, references: &CllPageReferences) -> bool {
        self.example_ids.iter().eq(references.examples.keys())
            && self
                .link_targets
                .iter()
                .eq(references.internal_hrefs.keys())
    }

    /// The page's references, taken from `site`. A name that has no entry is
    /// an error, because a page without it would lose an example or a link.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|references| self.names_exactly(references)) || ret.is_err())]
    pub fn resolve(&self, site: &CllSite) -> Result<CllPageReferences, CllError> {
        let examples = self
            .example_ids
            .iter()
            .map(|example_id| {
                site.examples_by_id
                    .get(example_id)
                    .map(|example| (example_id.clone(), example.clone()))
                    .ok_or_else(|| {
                        CllError::NotFound(format!("CLL example not found: {example_id}"))
                    })
            })
            .collect::<Result<_, _>>()?;
        if self.link_targets.contains("") {
            return Err(CllError::NotFound("a CLL link has no target".to_owned()));
        }
        let internal_hrefs = self
            .link_targets
            .iter()
            .map(|target| {
                (
                    target.clone(),
                    cll_link_href(site, CllLinkKind::Section, target),
                )
            })
            .collect();
        Ok(new!(CllPageReferences {
            examples: examples,
            internal_hrefs: internal_hrefs,
        }))
    }
}

#[contract_trait]
impl CllBlockVisitor for CllPageReferenceCollector<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_block(&mut self, block: &CllBlock) {
        match block {
            CllBlock::Example { example_id } => {
                if self.example_ids.insert(example_id.clone())
                    && let Some(example) = self.examples.get(example_id)
                {
                    self.visit_blocks(&example.blocks);
                }
            }
            _ => walk_block(self, block),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_inline(&mut self, inline: &CllInline) {
        if let CllInline::Link {
            target,
            kind: CllLinkKind::Section | CllLinkKind::Example,
            ..
        } = inline
        {
            self.link_targets.insert(target.clone());
        }
        walk_inline(self, inline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedded_cll_site;

    #[requires(!target.is_empty())]
    #[ensures(true)]
    fn link(target: &str, kind: CllLinkKind, inlines: Vec<CllInline>) -> CllInline {
        CllInline::Link {
            target: target.to_owned(),
            inlines,
            kind,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_link_target_takes_the_href_that_the_book_gives_it() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut names = CllPageReferenceCollector::new(&site.examples_by_id);
        names.add_inlines(&[
            // `7.2` is an example number and a section number. The example wins.
            // The second link is inside the first one.
            link(
                "7.2",
                CllLinkKind::Section,
                vec![link("unknown-target", CllLinkKind::Example, Vec::new())],
            ),
            link("klama", CllLinkKind::Dictionary, Vec::new()),
            link("https://example.org/", CllLinkKind::External, Vec::new()),
        ]);
        let references = names.resolve(site).expect("each target has an href");
        assert!(references.examples().is_empty());
        assert_eq!(
            references.internal_hrefs(),
            &BTreeMap::from([
                (
                    "7.2".to_owned(),
                    "section/section-anaphoric-cmavo-introduction#c7e1d2".to_owned()
                ),
                ("unknown-target".to_owned(), "#unknown-target".to_owned()),
            ])
        );
        assert!(names.names_exactly(&references));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_example_brings_the_links_of_its_own_blocks() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let linked = |example_id: &str| {
            let mut names = CllPageReferenceCollector::new(&site.examples_by_id);
            names.add_blocks(&site.examples_by_id[example_id].blocks);
            names.link_targets
        };
        let (example_id, targets) = site
            .examples_by_id
            .keys()
            .map(|example_id| (example_id, linked(example_id)))
            .find(|(_, targets)| !targets.is_empty())
            .expect("an example of the book links to a place in the book");
        let block = CllBlock::Example {
            example_id: example_id.clone(),
        };
        let mut names = CllPageReferenceCollector::new(&site.examples_by_id);
        names.add_blocks(&[block.clone(), block]);
        let references = names.resolve(site).expect("the example exists");
        assert_eq!(
            references.examples(),
            &BTreeMap::from([(example_id.clone(), site.examples_by_id[example_id].clone())])
        );
        assert!(references.internal_hrefs().keys().eq(&targets));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_that_the_book_does_not_have_is_an_error() {
        let site = embedded_cll_site().expect("embedded CLL should load");
        let mut names = CllPageReferenceCollector::new(&site.examples_by_id);
        names.add_blocks(&[CllBlock::Example {
            example_id: "no-such-example".to_owned(),
        }]);
        let error = names
            .resolve(site)
            .expect_err("the book has no such example");
        assert_eq!(error.to_string(), "CLL example not found: no-such-example");
        assert!(!names.names_exactly(&CllPageReferences::default()));

        let mut names = CllPageReferenceCollector::new(&site.examples_by_id);
        names.add_inlines(&[CllInline::Link {
            target: String::new(),
            inlines: Vec::new(),
            kind: CllLinkKind::Section,
        }]);
        assert!(names.resolve(site).is_err(), "an empty link target");
    }
}
