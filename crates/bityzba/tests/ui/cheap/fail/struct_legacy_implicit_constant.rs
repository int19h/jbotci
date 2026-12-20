use bityzba::invariant;

#[allow(non_upper_case_globals)]
const gate: u8 = 3;

#[invariant(gate > 0)]
struct S {
    gate: u8,
}

fn main() {}
