use bityzba::contract_trait;

struct C;

#[contract_trait(dispatch = steps)]
trait Step {
    #[bityzba::requires(x > 0)]
    fn step(&mut self, x: u8) {}
}

macro_rules! body {
    () => {
        fn step(&mut self, x: u8) {}
    };
}

#[contract_trait(dispatch = steps)]
impl Step for C {
    body!();
}

fn main() {}
