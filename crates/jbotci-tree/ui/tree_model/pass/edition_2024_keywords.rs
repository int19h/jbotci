#![allow(non_camel_case_types)]

mod node_and_walk {
    jbotci_tree::tree_model! {
        #[derive(Debug)]
        pub struct r#gen {
            pub value: usize,
        }
    }

    impl TreeWalker<'_> for () {}

    pub fn use_generated_names() {
        let node = r#gen { value: 7 };
        walk::r#gen(&mut (), &node);
        assert!(matches!(node.as_node_ref(), Some(NodeRef::r#gen(_))));
    }
}

mod atom {
    #[derive(Debug)]
    pub struct r#gen(pub usize);

    jbotci_tree::tree_model! {
        #[derive(Debug)]
        pub struct Holder {
            pub item: r#gen,
        }
    }

    pub fn use_generated_name() {
        let holder = Holder { item: r#gen(7) };
        let AtomRef::r#gen(atom) = AtomRef::r#gen(&holder.item);
        assert_eq!(atom.0, 7);
    }
}

mod enum_node {
    jbotci_tree::tree_model! {
        #[derive(Debug)]
        pub struct Leaf {
            pub value: usize,
        }

        #[derive(Debug)]
        pub enum r#ty {
            pe { leaf: Leaf },
        }
    }

    pub fn use_generated_name() {
        let node = r#ty::pe { leaf: Leaf { value: 7 } };
        assert!(matches!(node.as_node_ref(), Some(NodeRef::r#type(_))));
    }
}

fn main() {
    node_and_walk::use_generated_names();
    atom::use_generated_name();
    enum_node::use_generated_name();
}
