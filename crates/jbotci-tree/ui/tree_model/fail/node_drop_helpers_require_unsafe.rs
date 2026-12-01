use std::sync::Arc;

use jbotci_tree::{Recovered, node_drop};

unsafe fn dummy_release(_: &mut u8) {}

fn main() {
    let mut arc = Arc::new(String::from("x"));
    node_drop::release_arc(&mut arc);

    let mut rec_arc = Arc::new(Recovered::<u8, u8>::valid(7));
    node_drop::release_arc_recovered(&mut rec_arc);

    let mut unique_arc = Arc::new(String::from("y"));
    node_drop::with_unique_arc(&mut unique_arc, |_| {});

    let mut recovered = Recovered::<u8, u8>::valid(7);
    node_drop::enqueue_recovered_node(&mut recovered);

    let mut boxed_recovered = Recovered::<Box<u8>, u8>::valid(Box::new(7));
    node_drop::enqueue_recovered_boxed_node(&mut boxed_recovered);

    let mut node = 0u8;
    node_drop::drop_tree_node(&mut node, dummy_release);
}
