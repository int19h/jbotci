use bityzba::{invariant, new, try_new};

#[invariant(self.start <= self.end)]
struct Span {
    start: usize,
    end: usize,
}

fn main() {
    let base = new!(Span { start: 0, end: 1 });
    let _ = new!(Span {
        start: 0,
        // The error must point at the `..` token below.
        ..base
    });
    let _ = try_new!(Span {
        start: 0,
        // The error must point at the `..` token below.
        ..base
    });
    // A bare `..` without a base value is also an incomplete field list.
    let _ = new!(Span {
        start: 0,
        // The error must point at the `..` token below.
        ..
    });
}
