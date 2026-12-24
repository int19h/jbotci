use bityzba::invariant;

// No arm names `Pair`, so the error must point at the declaration below and
// suggest a tuple pattern.
#[invariant(::Count(n) => *n > 0)]
enum Value {
    Count(u8),
    Pair(u8, u8),
}

fn main() {}
