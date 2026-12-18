#[bityzba::contract_trait]
trait ConditionalLifetime<#[cfg(any())] 'a> {
    fn read(&self) {}
}

#[bityzba::contract_trait]
trait ConditionalType<#[cfg(any())] T> {
    fn read(&self) {}
}

#[bityzba::contract_trait]
trait ConditionalConst<#[cfg(any())] const N: usize> {
    fn read(&self) {}
}

#[bityzba::contract_trait]
trait ConditionalBetween<T, #[cfg(any())] const N: usize, U> {
    fn read(&self) {}
}

fn main() {}
