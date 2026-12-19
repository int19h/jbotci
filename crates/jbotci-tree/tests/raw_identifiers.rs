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

mod foreign {
    pub use std::fmt::Debug as Deserialize;
    pub use std::fmt::Debug as Serialize;
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, PrettyDebug)]
pub struct DebugOnlyValue(usize);

tree_model! {
    #![tree_recovered]
    #![tree_view]
    #![tree_pretty_debug]

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub struct r#Leaf {
        pub r#value: LeafValue,
    }

    #[invariant(true)]
    #[derive(foreign::Serialize, Clone, PartialEq, Eq)]
    pub struct ForeignDerive(pub DebugOnlyValue);

    #[invariant(true)]
    #[derive(foreign::Deserialize, Clone, PartialEq, Eq)]
    pub struct ForeignRead {
        pub data: LeafValue,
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

#[invariant(*n > 0)]
struct EnabledProbe {
    n: u8,
}

/// Whether this build runs cheap type invariants. jbotci-tree has no
/// `disable_contracts` feature of its own, but feature unification can turn
/// on `bityzba/disable_contracts` for the whole build.
#[requires(true)]
#[ensures(true)]
fn contracts_enabled() -> bool {
    bityzba::try_new!(EnabledProbe { n: 0 }).is_err()
}

macro_rules! check_invariant_enum {
    ($module:ident, $name:ident, $test:ident) => {
        mod $module {
            use super::RecoveryTreeItem;
            use bityzba::{data, invariant, new, requires, try_new};
            use jbotci_tree::pretty_debug::RawDebug;
            use jbotci_tree::{
                NodeTrailing, PrettyDebug, RecoveredField, TreePathStep, tree_model,
            };
            use serde::{Deserialize, Serialize};

            use self::view::AsView;

            #[invariant(true)]
            #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, PrettyDebug)]
            pub struct LeafValue(usize);

            tree_model! {
                #![tree_recovered]
                #![tree_view]
                #![tree_pretty_debug]

                #[invariant(::Named => leaf.0 > 0)]
                #[invariant(::One(v) => v.0 > 0)]
                #[derive(Debug, Clone, PartialEq, Eq)]
                pub enum $name {
                    Named { leaf: LeafValue },
                    One(LeafValue),
                    Unit,
                }
            }

            #[invariant(true)]
            #[derive(Default)]
            struct AtomCount(usize);

            impl<'tree> TreeWalker<'tree> for AtomCount {
                #[requires(true)]
                #[bityzba::ensures(true)]
                fn walk_atom(&mut self, _atom: AtomRef<'tree>) {
                    self.0 += 1;
                }
            }

            #[test]
            #[requires(true)]
            #[bityzba::ensures(true)]
            fn $test() {
                let named = new!($name::Named { leaf: LeafValue(1) });
                let one = new!($name::One(LeafValue(2)));
                let unit = new!($name::Unit);

                assert_eq!(
                    try_new!($name::Named { leaf: LeafValue(1) }).unwrap(),
                    named
                );
                assert_eq!(try_new!($name::One(LeafValue(2))).unwrap(), one);
                assert_eq!(try_new!($name::Unit).unwrap(), unit);
                // The probe makes the check hold in a build with contracts
                // disabled: the lowercase and raw names check exactly when
                // a plain struct checks.
                let checks_enabled = super::contracts_enabled();
                assert_eq!(
                    try_new!($name::Named { leaf: LeafValue(0) }).is_err(),
                    checks_enabled
                );
                assert_eq!(try_new!($name::One(LeafValue(0))).is_err(), checks_enabled);
                assert!(matches!(
                    data!($name::Named { leaf: LeafValue(1) }),
                    data!($name::Named { .. })
                ));
                assert!(matches!(
                    data!($name::One(LeafValue(2))),
                    data!($name::One(LeafValue(2)))
                ));
                assert!(matches!(data!($name::Unit), data!($name::Unit)));

                for (value, variant, atom_count) in
                    [(named, "Named", 1), (one, "One", 1), (unit, "Unit", 0)]
                {
                    let mut output = String::new();
                    RawDebug(&value).write(&mut output).unwrap();
                    assert_eq!(output, format!("{value:#?}"));

                    let recovered = recovered::$name::from_valid(value.clone());
                    assert!(matches!(value.as_view(), jbotci_tree::view::Slot::Valid(_)));
                    assert!(matches!(
                        recovered.as_view(),
                        jbotci_tree::view::Slot::Valid(_)
                    ));
                    assert_eq!(recovered.try_into_valid().unwrap(), value);

                    #[invariant(true)]
                    #[derive(Default)]
                    struct Nodes(Vec<&'static str>);

                    impl<'tree> jbotci_tree::TreeVisitor<'tree> for Nodes {
                        type Node = NodeRef<'tree>;
                        type Atom = AtomRef<'tree>;

                        #[requires(true)]
                        #[bityzba::ensures(true)]
                        fn enter_node(&mut self, node: Self::Node) {
                            self.0.push(node.constructor_name());
                        }
                    }
                    let mut nodes = Nodes::default();
                    value.visit_in_order(&mut nodes);
                    assert_eq!(nodes.0, [variant]);
                    let mut walker = AtomCount::default();
                    value.walk_with(&mut walker);
                    assert_eq!(walker.0, atom_count);
                }

                let missing = recovered::$name::Named {
                    leaf: RecoveredField::clean(recovered::Recovered::error(
                        RecoveryTreeItem::Missing,
                    )),
                    trailing: NodeTrailing::empty(),
                };
                let error = missing.try_into_valid().unwrap_err();
                assert_eq!(error.path.steps(), &[TreePathStep::field(Some("leaf"), 0)]);
                assert_eq!(error.item, RecoveryTreeItem::Missing);
            }
        }
    };
}

check_invariant_enum!(lowercase_enum, thing, lowercase_enum_uses_data_companion);
check_invariant_enum!(keyword_enum, r#gen, keyword_enum_uses_data_companion);
check_invariant_enum!(control_enum, Control, uppercase_enum_uses_data_companion);

#[test]
#[requires(true)]
#[ensures(true)]
fn recovered_newtype_preserves_foreign_serde_names() {
    #[requires(true)]
    #[ensures(true)]
    fn assert_deserialize<'de, T: Deserialize<'de>>() {}

    let strict = ForeignDerive(DebugOnlyValue(3));
    assert_eq!(format!("{strict:?}"), "ForeignDerive(DebugOnlyValue(3))");
    let recovered = recovered::ForeignDerive::from_valid(strict.clone());
    assert!(format!("{recovered:?}").starts_with("ForeignDerive("));
    assert_eq!(recovered.try_into_valid().unwrap(), strict);
    assert_deserialize::<recovered::ForeignRead>();
}

mod payload_names {
    use super::RecoveryTreeItem;
    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_tree::{PrettyDebug, tree_model};
    use serde::{Deserialize, Serialize};

    #[invariant(true)]
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, PrettyDebug)]
    pub struct LeafValue(usize);

    tree_model! {
        #![tree_recovered]
        #![tree_view]

        #[invariant(true)]
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Leaf {
            pub value: LeafValue,
        }

        #[invariant(::Named =>
            node.value.0 > 0
            && visitor.value.0 > 0
            && target.value.0 > 0
            && path.value.0 > 0
            && steps.value.0 > 0
            && field_ref.value.0 > 0
            && value.value.0 > 0
        )]
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum PayloadNames {
            Named {
                node: Leaf,
                visitor: Leaf,
                target: Leaf,
                path: Leaf,
                steps: Leaf,
                field_ref: Leaf,
                value: Leaf,
            },
            Unit,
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
    fn tree_payloads_do_not_capture_visitor_or_path_locals() {
        #[requires(true)]
        #[ensures(true)]
        fn leaf() -> Leaf {
            Leaf {
                value: LeafValue(1),
            }
        }

        let value = bityzba::new!(PayloadNames::Named {
            node: leaf(),
            visitor: leaf(),
            target: leaf(),
            path: leaf(),
            steps: leaf(),
            field_ref: leaf(),
            value: leaf(),
        });
        let mut names = Names::default();
        value.visit_in_order(&mut names);
        assert_eq!(
            names.fields,
            [
                "node",
                "value",
                "visitor",
                "value",
                "target",
                "value",
                "path",
                "value",
                "steps",
                "value",
                "field_ref",
                "value",
                "value",
                "value",
            ]
        );
        assert_eq!(
            names.constructors,
            [
                "Named", "Leaf", "Leaf", "Leaf", "Leaf", "Leaf", "Leaf", "Leaf",
            ]
        );

        let PayloadNamesData::Named {
            node,
            visitor,
            target,
            path,
            steps,
            field_ref,
            value: value_field,
        } = value.as_data()
        else {
            panic!("constructed the named payload")
        };
        for (name, child) in [
            ("node", node),
            ("visitor", visitor),
            ("target", target),
            ("path", path),
            ("steps", steps),
            ("field_ref", field_ref),
            ("value", value_field),
        ] {
            let target = NodeRef::Leaf(child);
            let path = value.path_to_node(target).unwrap();
            assert_eq!(path.to_string(), name);
            assert_eq!(value.node_at_path(&path), Some(target));
        }

        use self::view::AsView;
        assert!(matches!(value.as_view(), jbotci_tree::view::Slot::Valid(_)));
        let recovered = recovered::PayloadNames::from_valid(value.clone());
        assert_eq!(recovered.try_into_valid().unwrap(), value);
    }
}
