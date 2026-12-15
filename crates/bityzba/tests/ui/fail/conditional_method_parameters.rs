#[bityzba::contract_trait]
trait ConditionalMethodLifetime {
    fn read<#[cfg(any())] 'a>(&self) {}
}

#[bityzba::contract_trait]
trait ConditionalMethodType {
    fn read<#[cfg(any())] T>(&self) -> u8 {
        1
    }
}

#[bityzba::contract_trait]
trait ConditionalMethodConst {
    fn read<#[cfg_attr(all(), cfg(any()))] const N: usize>(&self) {}
}

#[bityzba::contract_trait]
trait ConditionalValue {
    fn read(&self, #[cfg(any())] value: u8) {}
}

#[bityzba::contract_trait]
trait ConditionalAttrValue {
    fn read(&self, #[cfg_attr(all(), cfg(any()))] value: u8) {}
}

fn main() {}
