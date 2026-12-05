use jbotci_tree::tree_model;

// The name must keep its raw spelling to differ from the boolean literal.
#[allow(non_upper_case_globals)]
pub const r#false: bool = true;

#[derive(Debug)]
pub struct Flag<const VALUE: bool>;

tree_model! {
    #[derive(Debug)]
    pub struct Pair {
        pub literal: Flag<{ !false }>,
        pub constant: Flag<{ !r#false }>,
    }
}

fn main() {
    let pair = Pair {
        literal: Flag::<true>,
        constant: Flag::<false>,
    };
    let _: Flag<true> = pair.literal;
    let _: Flag<false> = pair.constant;
}
