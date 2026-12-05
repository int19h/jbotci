use jbotci_tree::tree_model;

macro_rules! has_raw_prefix {
    ($name:ident) => {
        stringify!($name).len() > 4
    };
}

#[derive(Debug)]
pub struct Flag<const VALUE: bool>;

tree_model! {
    #[derive(Debug)]
    pub struct Pair {
        pub plain: Flag<{ has_raw_prefix!(name) }>,
        pub raw: Flag<{ has_raw_prefix!(r#name) }>,
    }
}

fn main() {
    let pair = Pair {
        plain: Flag::<false>,
        raw: Flag::<true>,
    };
    let _: Flag<false> = pair.plain;
    let _: Flag<true> = pair.raw;
}
