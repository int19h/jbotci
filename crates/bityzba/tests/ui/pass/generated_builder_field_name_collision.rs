#![deny(warnings)]

use bityzba::{data, invariant, new};

#[invariant(*build <= *from_data && *from_data <= *new)]
struct Collision {
    build: usize,
    from_data: usize,
    new: usize,
}

fn main() {
    let value = new!(Collision {
        build: 1,
        from_data: 2,
        new: 3,
    });
    let value = value.with_data(data! { build: 4, from_data: 5, new: 6 });
    assert_eq!((value.build, value.from_data, value.new), (4, 5, 6));
}
