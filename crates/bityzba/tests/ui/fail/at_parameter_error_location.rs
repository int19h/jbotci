use bityzba::contract_trait;

#[contract_trait]
trait AtParameter {
    #[bityzba::requires(true)]
    #[bityzba::ensures(true)]
    fn check(
        &self,
        // The error must point at the `@` token below.
        pair @ (left, right): (u8, u8),
    ) -> bool;
}

fn main() {}
