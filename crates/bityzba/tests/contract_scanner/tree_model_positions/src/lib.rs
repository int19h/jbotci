mod module_model {
    crate::tree_model! {
        #[invariant(true)]
        #[derive(Debug)]
        #[invariant(::Value(_) => true)]
        enum ModulePair {
            Value(u32),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn function_model() {
    tree_model! {
        #[invariant(true)]
        #[derive(Debug)]
        #[invariant(::Value(_) => true)]
        enum FunctionPair {
            Value(u32),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn closure_model() {
    let _model = || {
        tree_model! {
            #[invariant(true)]
            #[derive(Debug)]
            #[invariant(::Value(_) => true)]
            enum ClosurePair {
                Value(u32),
            }
        };
    };
}

crate::tree_model! {
    struct Broken {
        value:
    }
}

crate::tree_model! {
    #[invariant(true)]
    struct Broken
}
