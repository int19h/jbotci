#[bityzba::expensive_invariant(*value > 0)]
struct ConditionalStruct<#[cfg_attr(all(), cfg(any()))] const N: usize> {
    value: u8,
}

#[bityzba::expensive_invariant(self.0 > 0)]
struct ConditionalNewtype<#[cfg_attr(all(), cfg(any()))] const N: usize>(u8);

#[bityzba::expensive_invariant(::A(value) => *value > 0)]
enum ConditionalEnum<#[cfg_attr(all(), cfg(any()))] const N: usize> {
    A(u8),
}

fn main() {}
