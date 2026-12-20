#[bityzba::contract_trait]
trait GenericConditional<#[allow(non_upper_case_globals)] #[cfg(any())] const N: usize> {
    fn read(&self) {}
}

#[bityzba::contract_trait]
trait ValueConditional {
    fn show(
        &self,
        before: u8,
        #[allow(unused_variables)]
        #[cfg_attr(all(), cfg(any()))]
        middle: u8,
        after: u8,
    ) {
    }
}

fn main() {}
