use bityzba::invariant;

#[invariant(::Count(n) => *n > 0)]
// The error must point at `Pair` in the arm below, not at the enum declaration.
#[invariant(
    ::Pair => true
)]
enum Value {
    Count(u8),
    Pair(u8, u8),
}

fn main() {}
