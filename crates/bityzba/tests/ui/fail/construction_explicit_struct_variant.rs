use bityzba::{data, invariant};

#[allow(non_camel_case_types)]
#[invariant(::Pair(_) => false)]
enum thing<T> {
    Pair(T),
}

fn main() {
    let _ = data!(struct thing::<u8>::Pair(3));
}
