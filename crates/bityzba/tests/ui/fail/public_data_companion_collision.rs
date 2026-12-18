use bityzba::invariant;

struct FooData {
    n: u8,
}

#[invariant(*n > 0)]
struct Foo {
    n: u8,
}

fn main() {}
