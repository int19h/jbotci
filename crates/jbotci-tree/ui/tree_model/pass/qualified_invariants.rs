use jbotci_tree::{PrettyDebug, RecoveryItemKind, RecoveryItemState, tree_model};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, PrettyDebug)]
pub enum RecoveryTreeItem {
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, PrettyDebug)]
pub struct Count(usize);

#[bityzba::contract_trait]
impl RecoveryItemState for RecoveryTreeItem {
    type JsonWord = ();

    fn recovery_item_kind(&self) -> RecoveryItemKind {
        RecoveryItemKind::Missing
    }
}

tree_model! {
    #![tree_recovered]
    #![tree_pretty_debug]

    #[bityzba::invariant(value.0 > 0)]
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub struct Positive {
        pub value: Count,
    }

    #[bityzba::r#invariant(::Positive => value.0 > 0)]
    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    pub enum Bound {
        Positive { value: Count },
    }
}

fn main() {
    let positive = bityzba::new!(Positive { value: Count(7) });
    let recovered = recovered::Positive::from_valid(positive.clone());
    assert_eq!(recovered.try_into_valid().unwrap(), positive);

    let bound = bityzba::new!(Bound::Positive { value: Count(7) });
    let recovered = recovered::Bound::from_valid(bound.clone());
    assert_eq!(recovered.try_into_valid().unwrap(), bound);
}
