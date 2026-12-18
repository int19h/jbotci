#[bityzba::invariant(self.0 > 0)]
struct ConditionalLifetime<#[cfg(any())] 'a>(u8);

#[bityzba::invariant(self.0 > 0)]
struct ConditionalType<#[cfg(any())] T>(u8);

#[bityzba::invariant(self.0 > 0)]
struct ConditionalConst<#[cfg(any())] const N: usize>(u8);

fn main() {}
