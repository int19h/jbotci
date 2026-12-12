use bityzba::contract_trait;

struct D;

#[contract_trait(dispatch = steps)]
trait Step {
    #[bityzba::requires(x > 0)]
    fn step(&mut self, x: u8) {}

    fn act(&mut self, x: u8) {}
}

#[contract_trait(dispatch = other_routes)]
trait Other {
    fn act(&mut self, x: u8) {}

    fn step(&mut self, x: u8) {}
}

#[contract_trait(dispatch = other_routes)]
impl Step for D {
    fn step(&mut self, x: u8) {}
}

fn main() {}
