use bityzba::contract_trait;

#[contract_trait(dispatch = route)]
trait Example {
    fn known(&self) {}
}

#[contract_trait(dispatch = route)]
impl Example for () {
    fn unknown(&self) {}
}

fn main() {}
