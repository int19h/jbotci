#[bityzba::invariant(*value > 0)]
struct ConditionalLifetime<#[cfg(any())] 'a> {
    value: u8,
}

#[bityzba::invariant(*value > 0)]
struct ConditionalType<#[cfg(any())] T> {
    value: u8,
}

#[bityzba::invariant(*value > 0)]
struct ConditionalConst<#[cfg(any())] const N: usize> {
    value: u8,
}

fn main() {}
