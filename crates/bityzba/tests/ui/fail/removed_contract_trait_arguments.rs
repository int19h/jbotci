#[bityzba::contract_trait(dispatch = old)]
trait Removed {
    fn run(&self);
}

#[bityzba::contract_trait(dispatch = unused)]
impl Removed for () {
    fn run(&self) {}
}

fn main() {}
