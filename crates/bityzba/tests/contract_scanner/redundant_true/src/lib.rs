#[requires(true)]
#[requires(value > 0)]
#[ensures(ret > 0)]
fn redundant_requires(value: u32) -> u32 {
    value
}

#[requires(value > 0)]
#[requires(true)]
#[ensures(ret > 0)]
fn redundant_requires_after(value: u32) -> u32 {
    value
}

#[requires(true, "no extra precondition")]
#[requires(value > 0)]
#[ensures(true)]
fn redundant_requires_with_note(value: u32) -> u32 {
    value
}

#[requires(value > 0)]
#[ensures(true)]
#[ensures(ret > 0)]
fn redundant_ensures(value: u32) -> u32 {
    value
}

#[expensive_requires(true)]
#[expensive_requires(value > 0)]
#[ensures(true)]
fn redundant_expensive_requires(value: u32) -> u32 {
    value
}

#[requires(true)]
#[expensive_ensures(true)]
#[expensive_ensures(ret > 0)]
fn redundant_expensive_ensures(value: u32) -> u32 {
    value
}

#[bityzba::requires(true)]
#[requires(value > 0)]
#[ensures(true)]
fn redundant_qualified_requires(value: u32) -> u32 {
    value
}

#[requires(true)]
#[expensive_requires(value > 0)]
#[ensures(true)]
fn cheap_true_beside_expensive_requires(value: u32) -> u32 {
    value
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret > 0)]
fn cheap_true_beside_expensive_ensures(value: u32) -> u32 {
    value
}

#[requires(true)]
#[ensures(true)]
fn sole_true_markers(value: u32) -> u32 {
    value
}

#[requires(value > 0)]
#[requires(value < 10)]
#[ensures(ret > 0)]
#[ensures(ret < 10)]
fn two_real_markers(value: u32) -> u32 {
    value
}

#[requires(true)]
#[ensures(true)]
fn outer_with_nested() {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn nested_redundant(value: u32) -> u32 {
        value
    }
    let _ = nested_redundant(1);
}

#[contract_trait]
trait RedundantTrait {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn trait_method(&self, value: u32) -> u32;
}

struct Holder;

impl Holder {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn inherent_method(&self, value: u32) -> u32 {
        value
    }
}

#[contract_trait]
impl RedundantTrait for Holder {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn trait_method(&self, value: u32) -> u32 {
        value
    }
}

#[requires(true)]
#[requires(value > 0)]
enum RedundantEnum {
    Empty,
}
