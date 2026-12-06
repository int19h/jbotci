#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, requires};

#[contract_trait]
trait Matcher {
    #[requires(value > 0)]
    #[ensures(ret > value)]
    fn r#match(&self, value: usize) -> usize;
}

#[contract_trait]
impl Matcher for () {
    fn r#match(&self, value: usize) -> usize {
        value + 1
    }
}

#[test]
fn raw_method_dispatches_to_the_implementation() {
    assert_eq!(().r#match(1), 2);
}

#[cfg(not(feature = "disable_contracts"))]
#[test]
#[should_panic(expected = "Pre-condition of match violated")]
fn raw_method_reports_its_contract_by_name() {
    ().r#match(0);
}
