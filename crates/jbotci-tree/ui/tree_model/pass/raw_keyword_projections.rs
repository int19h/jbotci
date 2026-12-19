use jbotci_tree::{RecoveryItemKind, RecoveryItemState, tree_model};

// The name must keep its raw spelling to differ from the boolean literal.
#[allow(non_upper_case_globals)]
pub const r#true: bool = false;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Flag<const VALUE: bool>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RecoveryTreeItem {
    Missing,
}

#[bityzba::contract_trait]
impl RecoveryItemState for RecoveryTreeItem {
    type JsonWord = ();

    fn recovery_item_kind(&self) -> RecoveryItemKind {
        RecoveryItemKind::Missing
    }
}

tree_model! {
    #![tree_recovered]
    #![tree_view]

    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub struct Pair {
        pub literal: Vec<Flag<{ !true }>>,
        pub constant: Vec<Flag<{ !r#true }>>,
    }
}

fn main() {
    use view::AsView;

    let pair = Pair {
        literal: vec![Flag::<false>],
        constant: vec![Flag::<true>],
    };
    let view::PairView {
        literal,
        constant,
        trailing,
    } = pair.as_view().valid().unwrap().get();
    assert!(trailing.is_empty());
    let _: &Flag<false> = literal.payload.get(0).unwrap().valid().unwrap();
    let _: &Flag<true> = constant.payload.get(0).unwrap().valid().unwrap();

    let recovered = recovered::Pair::from_valid(pair.clone());
    let view::PairView {
        literal,
        constant,
        trailing,
    } = recovered.as_view().valid().unwrap().get();
    assert!(trailing.is_empty());
    let _: &Flag<false> = literal.payload.get(0).unwrap().valid().unwrap();
    let _: &Flag<true> = constant.payload.get(0).unwrap().valid().unwrap();
    assert_eq!(recovered.try_into_valid().unwrap(), pair);
}
