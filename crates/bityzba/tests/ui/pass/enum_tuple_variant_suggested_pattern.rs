use bityzba::{invariant, new};

// This is the arm that the missing-invariant error suggests for a tuple variant.
#[invariant(::Count(n) => *n > 0)]
#[invariant(::Pair(..) => true)]
#[derive(Debug)]
enum Value {
    Count(u8),
    Pair(u8, u8),
}

fn main() {
    let _ = new!(Value::Count(1));
    let _ = new!(Value::Pair(1, 2));
}
