use bityzba::{invariant, try_new};

#[allow(non_camel_case_types)]
#[invariant(::Pair(n) => *n > 0)]
enum thing {
    Pair(u8),
}

fn main() {
    let _ = try_new!(thing::Absent);
}
