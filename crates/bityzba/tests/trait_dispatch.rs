/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#![deny(warnings)]

use bityzba::contract_trait;

#[contract_trait(dispatch = route_sample)]
trait Sample {
    fn f(&self, _: u8) -> u8;

    fn __contracts_impl_f(&self) -> u8 {
        3
    }

    fn tuple(&self, (_, (middle, _), last): (u8, (u8, u8), u8)) -> (u8, u8) {
        (middle, last)
    }
}

#[contract_trait(dispatch = route_sample)]
impl Sample for () {
    fn f(&self, _: u8) -> u8 {
        9
    }
}

#[allow(non_upper_case_globals)]
#[contract_trait(dispatch = route_constant)]
trait AssociatedConstant {
    const __bityzba_contract_slot_0: u8 = 4;
    const __contracts_impl_make: u8 = 5;

    fn make<T: Default, const N: usize>() -> ([T; N], u8) {
        (
            std::array::from_fn(|_| T::default()),
            Self::__bityzba_contract_slot_0 + Self::__contracts_impl_make,
        )
    }
}

#[contract_trait(dispatch = route_constant)]
impl AssociatedConstant for () {}

#[test]
fn declaration_owns_slots_for_defaults_and_overrides() {
    let sample: &dyn Sample = &();
    assert_eq!(sample.f(1), 9);
    assert_eq!(sample.__contracts_impl_f(), 3);
    assert_eq!(sample.tuple((1, (2, 3), 4)), (2, 4));
    assert_eq!(<() as AssociatedConstant>::make::<u8, 2>(), ([0, 0], 9));
}

#[contract_trait]
trait Mapper {
    fn map<Mapper>(&self, item: Mapper) -> Mapper {
        item
    }
}

#[contract_trait]
impl Mapper for () {}

#[test]
fn a_method_type_parameter_can_share_its_traits_name() {
    assert_eq!(().map(6), 6);
}
