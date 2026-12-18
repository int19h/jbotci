#[bityzba::invariant(::A(value) => *value > 0)]
enum ConditionalLifetime<#[cfg(any())] 'a> {
    A(u8),
}

#[bityzba::invariant(::A(value) => *value > 0)]
enum ConditionalType<#[cfg(any())] T> {
    A(u8),
}

#[bityzba::invariant(::A(value) => *value > 0)]
enum ConditionalConst<#[cfg(any())] const N: usize> {
    A(u8),
}

fn main() {}
