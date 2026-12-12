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
    assert_eq!(<() as Mapper>::map(&(), 6), 6);
}

mod api {
    #[bityzba::contract_trait(dispatch = api_routes)]
    pub(crate) trait Scaled {
        #[bityzba::requires(factor > 0)]
        #[bityzba::ensures(ret >= factor)]
        fn scale(&self, factor: u8) -> u8;

        fn unit(&self) -> u8 {
            1
        }
    }

    pub(crate) mod nested {
        #[bityzba::contract_trait(dispatch = super::api_routes)]
        impl super::Scaled for u8 {
            fn scale(&self, factor: u8) -> u8 {
                self * factor
            }
        }
    }
}

mod elsewhere {
    #[bityzba::contract_trait(dispatch = crate::api::api_routes)]
    impl crate::api::Scaled for u16 {
        fn scale(&self, factor: u8) -> u8 {
            factor + 1
        }

        fn unit(&self) -> u8 {
            2
        }
    }
}

#[test]
fn impls_in_other_modules_name_the_dispatcher_by_path() {
    use api::Scaled;

    assert_eq!(3u8.scale(2), 6);
    assert_eq!(3u8.unit(), 1);
    assert_eq!(7u16.scale(4), 5);
    assert_eq!(7u16.unit(), 2);
    let checked = std::panic::catch_unwind(|| 3u8.scale(0));
    assert_eq!(checked.is_err(), !cfg!(feature = "disable_contracts"));
}

struct DispatchFirst(u8);
struct InvariantFirst(u8);

#[contract_trait(dispatch = invariant_step_routes)]
trait InvariantStep {
    #[bityzba::requires(x > 0)]
    fn step(&mut self, x: u8);
}

#[contract_trait(dispatch = invariant_step_routes)]
#[bityzba::invariant(self.0 < 5)]
#[bityzba::expensive_invariant(self.0 < 4)]
impl InvariantStep for DispatchFirst {
    fn step(&mut self, x: u8) {
        self.0 = x;
    }
}

#[bityzba::expensive_invariant(self.0 < 4)]
#[bityzba::invariant(self.0 < 5)]
#[contract_trait(dispatch = invariant_step_routes)]
impl InvariantStep for InvariantFirst {
    fn step(&mut self, x: u8) {
        self.0 = x;
    }
}

fn check_impl_invariants<T: InvariantStep>(value: &mut T) {
    let cheap = !cfg!(feature = "disable_contracts");
    let expensive = cfg!(all(
        feature = "expensive_contracts",
        not(feature = "disable_contracts")
    ));
    assert_eq!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| value.step(0))).is_err(),
        cheap
    );
    value.step(3);
    assert_eq!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| value.step(4))).is_err(),
        expensive
    );
    assert_eq!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| value.step(5))).is_err(),
        cheap
    );
}

#[test]
fn impl_invariants_survive_both_attribute_orders() {
    check_impl_invariants(&mut DispatchFirst(0));
    check_impl_invariants(&mut InvariantFirst(0));
}

#[contract_trait(dispatch = prior_routes)]
trait Prior {
    fn before(&self) -> u8 {
        3
    }
}

#[contract_trait(dispatch = dispatched_mapper_routes)]
trait DispatchedMapper<T>: Prior {
    fn map<DispatchedMapper>(&self, item: DispatchedMapper) -> DispatchedMapper {
        item
    }

    fn convert(&self, item: T) -> T;
}

#[contract_trait(dispatch = prior_routes)]
impl Prior for () {}

pub(crate) use DispatchedMapper as RenamedMapper;
pub(crate) use dispatched_mapper_routes as separately_imported_routes;

#[contract_trait(dispatch = separately_imported_routes)]
impl RenamedMapper<u8> for () {
    fn convert(&self, item: u8) -> u8 {
        item + 1
    }
}

#[test]
fn slots_stay_with_their_declaration_and_unshadowed_trait() {
    assert_eq!(().before(), 3);
    assert_eq!(<() as DispatchedMapper<u8>>::map(&(), 7u16), 7);
    assert_eq!(<() as RenamedMapper<u8>>::convert(&(), 8), 9);
}

mod renamed_api {
    pub(crate) use crate::api::Scaled as RenamedScaled;
    pub(crate) use crate::api::api_routes as separate_routes;
}

#[contract_trait(dispatch = crate::renamed_api::separate_routes)]
impl crate::renamed_api::RenamedScaled for u32 {
    fn scale(&self, factor: u8) -> u8 {
        u8::try_from(*self * u32::from(factor)).unwrap()
    }
}

#[test]
fn a_renamed_trait_uses_a_separately_imported_dispatcher() {
    use renamed_api::RenamedScaled;

    assert_eq!(3u32.scale(4), 12);
    assert_eq!(
        std::panic::catch_unwind(|| 3u32.scale(0)).is_err(),
        !cfg!(feature = "disable_contracts")
    );
}
