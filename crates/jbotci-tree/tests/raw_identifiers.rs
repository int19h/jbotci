#![allow(non_camel_case_types)]

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, invariant, requires};
use jbotci_tree::{PrettyDebug, RecoveryItemKind, RecoveryItemState, tree_model};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PrettyDebug)]
pub enum RecoveryTreeItem {
    Missing,
}

#[contract_trait]
impl RecoveryItemState for RecoveryTreeItem {
    type JsonWord = ();

    fn recovery_item_kind(&self) -> RecoveryItemKind {
        RecoveryItemKind::Missing
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, PrettyDebug)]
pub struct LeafValue(usize);

tree_model! {
    #![tree_recovered]
    #![tree_view]
    #![tree_pretty_debug]

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub struct r#Leaf {
        pub r#value: LeafValue,
    }

    pub type r#Alias = Box<Leaf>;

    #[invariant(::r#loop => true)]
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub enum r#Item {
        r#loop { r#ref: Alias },
    }

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub struct r#type {
        pub r#type: Item,
    }
}

#[invariant(true)]
#[derive(Default)]
struct Names {
    fields: Vec<&'static str>,
    constructors: Vec<&'static str>,
}

impl<'tree> jbotci_tree::TreeVisitor<'tree> for Names {
    type Node = NodeRef<'tree>;
    type Atom = AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.constructors.push(node.constructor_name());
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: jbotci_tree::FieldRef) {
        if let Some(name) = field.name {
            self.fields.push(name);
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_identifiers_keep_the_same_names_in_json_and_tree_output() {
    use jbotci_tree::pretty_debug::RawDebug;
    use view::AsView;

    let tree = r#type {
        r#type: Item::r#loop {
            r#ref: Box::new(Leaf {
                value: LeafValue(7),
            }),
        },
    };
    let Item::r#loop { r#ref: leaf } = &tree.r#type;
    let target = NodeRef::Leaf(leaf);
    let path = tree.path_to_node(target).unwrap();
    assert_eq!(path.to_string(), "type.ref");
    assert_eq!(tree.node_at_path(&path), Some(target));
    assert_eq!(
        serde_json::to_value(&path).unwrap(),
        json!({"steps": [
            {"kind": "field", "value": {"name": "type", "index": 0}},
            {"kind": "field", "value": {"name": "ref", "index": 0}},
        ]}),
    );
    assert_eq!(
        serde_json::to_value(&tree).unwrap(),
        json!({"type": {"loop": {"ref": {"value": 7}}}})
    );

    let mut names = Names::default();
    tree.visit_in_order(&mut names);
    assert_eq!(names.fields, ["type", "ref", "value"]);
    assert_eq!(names.constructors, ["type", "loop", "Leaf"]);

    let jbotci_tree::view::Slot::Valid(view) = tree.as_view() else {
        panic!("strict root has a view");
    };
    assert!(view.field_type().is_clean());
    assert!(matches!(
        view.field_type().payload,
        jbotci_tree::view::Slot::Valid(_)
    ));
    let mut debug = String::new();
    RawDebug(&tree).write(&mut debug).unwrap();
    assert_eq!(debug, format!("{tree:#?}"));
}
