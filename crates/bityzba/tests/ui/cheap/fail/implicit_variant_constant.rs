use bityzba::invariant;

#[allow(non_upper_case_globals)]
const gate: u8 = 7;

#[invariant(::Named => *gate > 0)]
enum Choice {
    Named { gate: u8 },
    Unit,
}

fn main() {}
