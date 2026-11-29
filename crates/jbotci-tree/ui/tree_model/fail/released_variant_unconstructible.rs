use jbotci_tree::{Recovered, ReleasedSlot};

fn main() {
    let _: Recovered<u8, u8> = Recovered::Released(ReleasedSlot { _private: () });
}
