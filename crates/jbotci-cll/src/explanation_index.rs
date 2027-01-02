//! Compact links from dictionary headwords to book sections.

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use jbotci_dictionary::LookupKey;
use jbotci_process_table::ProcessTable;

use crate::{CllInline, CllSectionNumber};

include!(concat!(env!("OUT_DIR"), "/embedded_explanations.rs"));

/// A section that explains a dictionary headword.
#[invariant(!section_id.is_empty())]
#[invariant(!title.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CllExplanationSection {
    pub section_id: String,
    pub number: Option<CllSectionNumber>,
    pub title: Vec<CllInline>,
    pub primary: bool,
}

static INDEX: ProcessTable<Vec<(LookupKey, Vec<CllExplanationSection>)>> =
    ProcessTable::new(load_index);

#[requires(true)]
#[ensures(true)]
fn load_index() -> Vec<(LookupKey, Vec<CllExplanationSection>)> {
    EMBEDDED_EXPLANATIONS
        .iter()
        .map(|(word, sections)| {
            let sections = sections
                .iter()
                .map(|(id, number, title, primary)| {
                    let document = roxmltree::Document::parse(title)
                        .expect("embedded section title is valid XML");
                    let title = crate::import::title_inlines(Some(document.root_element()), id);
                    bityzba::new!(CllExplanationSection {
                        section_id: (*id).to_owned(),
                        number: if number.is_empty() {
                            None
                        } else {
                            Some(number.parse().expect("embedded section number is valid"))
                        },
                        title,
                        primary: *primary,
                    })
                })
                .collect();
            (LookupKey::from_stored(word), sections)
        })
        .collect()
}

/// Return sections in primary-first book order without loading the book.
#[requires(true)]
#[ensures(true)]
pub fn cll_explanations(key: &LookupKey) -> &'static [CllExplanationSection] {
    INDEX
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map_or(&[], |(_, sections)| sections.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedded_links_match_the_book_and_keep_primary_order() {
        let site = crate::embedded_cll_site().unwrap();
        for (word, _) in EMBEDDED_EXPLANATIONS {
            let links = cll_explanations(&LookupKey::from_stored(word));
            assert!(!links.is_empty(), "{word}");
            let mut last = [None, None];
            let mut saw_secondary = false;
            for link in links {
                if link.primary {
                    assert!(!saw_secondary, "{word}");
                } else {
                    saw_secondary = true;
                }
                let section = &site.sections_by_id[&link.section_id];
                assert_eq!(link.number, section.number);
                assert_eq!(crate::inline_plain_text(&link.title), section.title);
                let index = site
                    .section_order
                    .iter()
                    .position(|id| *id == link.section_id)
                    .unwrap();
                let slot = usize::from(!link.primary);
                assert!(last[slot].is_none_or(|previous| previous < index), "{word}");
                last[slot] = Some(index);
            }
        }
    }
}
