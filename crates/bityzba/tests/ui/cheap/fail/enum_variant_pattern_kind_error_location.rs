use bityzba::invariant;

#[invariant(::Count(n) => *n > 0)]
// `Empty` is a unit variant, so the tuple pattern below is wrong. The error
// must point at this arm, not at the first `#[invariant]` attribute.
#[invariant(
    ::Empty(x) => *x > 0
)]
enum Value {
    Empty,
    Count(u8),
}

fn main() {}
