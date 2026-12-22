use bityzba::invariant;

#[invariant(::Count(n) => *n > 0)]
#[invariant(
    // The error must point at `Pair` in this arm, not at the enum declaration.
    ::Pair => true
)]
enum Value {
    Count(u8),
    Pair(u8, u8),
}

fn main() {}
