//! Validation of the book's explanation marks.

use crate::xml_space::{is_all_xml_space, trim_xml_space};
#[allow(unused_imports)]
use bityzba::{ensures, requires};
use roxmltree::Node;

#[requires(root.is_element())]
#[ensures(true)]
pub(crate) fn validate<'a, 'input>(
    root: Node<'a, 'input>,
) -> Result<(), (Node<'a, 'input>, String)> {
    for node in root.descendants().filter(Node::is_element) {
        let name = node.tag_name().name();
        if name == "explains" {
            let parent = node.parent_element();
            if !parent.is_some_and(|parent| parent.has_tag_name("section")) {
                return Err((
                    node,
                    "<explains> must be a direct child of a section".to_owned(),
                ));
            }
            if node
                .prev_siblings()
                .skip(1)
                .any(|previous| previous.has_tag_name("explains"))
            {
                return Err((node, "a section can have only one <explains>".to_owned()));
            }
            if node
                .prev_siblings()
                .skip(1)
                .filter(Node::is_element)
                .next()
                .is_none_or(|previous| !previous.has_tag_name("title"))
            {
                return Err((node, "<explains> must follow the section title".to_owned()));
            }
            if node.attributes().len() != 0 {
                return Err((node, "<explains> must not have attributes".to_owned()));
            }
            for child in node.children() {
                if child.is_text() && !is_all_xml_space(child.text().unwrap_or_default()) {
                    return Err((
                        node,
                        "<explains> must contain only word elements".to_owned(),
                    ));
                }
                if child.is_element() && !child.has_tag_name("word") {
                    return Err((
                        child,
                        "<explains> must contain only word elements".to_owned(),
                    ));
                }
            }
        }
        if name == "word" {
            if !node
                .parent_element()
                .is_some_and(|parent| parent.has_tag_name("explains"))
            {
                return Err((node, "<word> must be inside <explains>".to_owned()));
            }
            if node.attributes().any(|attribute| {
                attribute.namespace().is_some()
                    || attribute.name() != "primary"
                    || attribute.value() != "yes"
            }) {
                return Err((node, "<word> only accepts primary=\"yes\"".to_owned()));
            }
            let text = node
                .children()
                .filter(Node::is_text)
                .filter_map(|child| child.text())
                .collect::<String>();
            if node.children().any(|child| child.is_element()) || trim_xml_space(&text).is_empty() {
                return Err((
                    node,
                    "<word> must contain a nonempty headword as plain text".to_owned(),
                ));
            }
        }
    }
    Ok(())
}
