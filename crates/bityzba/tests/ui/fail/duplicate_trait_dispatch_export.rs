use bityzba::contract_trait;

#[contract_trait(dispatch = route)]
trait First {
    fn first(&self) {}
}

#[contract_trait(dispatch = route)]
trait Second {
    fn second(&self) {}
}

fn main() {}
