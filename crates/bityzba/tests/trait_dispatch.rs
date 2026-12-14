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
#[bityzba::expensive_invariant(self.0 < 6)]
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

fn check_impl_invariants<T: InvariantStep>(
    make: impl Fn() -> T,
    postcondition_input: u8,
    cheap_failure: bool,
    expensive_failure: bool,
) {
    let cheap = !cfg!(feature = "disable_contracts");
    let expensive = cfg!(feature = "expensive_contracts");
    assert_eq!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make().step(0))).is_err(),
        cheap
    );
    make().step(3);
    assert_eq!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            make().step(postcondition_input)
        }))
        .is_err(),
        match (cheap_failure, expensive_failure) {
            (true, true) => cheap || expensive,
            (true, false) => cheap,
            (false, true) => expensive,
            (false, false) => false,
        }
    );
}

#[test]
fn impl_invariants_survive_both_attribute_orders() {
    check_impl_invariants(|| DispatchFirst(0), 5, true, false);
    check_impl_invariants(|| InvariantFirst(0), 4, false, true);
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

mod aliases {
    use bityzba::{contract_trait, ensures as post, requires as pre};

    #[contract_trait(dispatch = aliased_routes)]
    trait AliasedDispatch {
        #[pre(x > 0)]
        fn required(&self, x: i32);

        #[post(ret > 0)]
        fn overridden(&self, x: i32) -> i32 {
            x
        }

        #[bityzba::requires(x > 0)]
        fn defaulted(&self, x: i32) -> i32 {
            x
        }

        #[cfg_attr(all(), pre(x > 0))]
        fn active(&self, x: i32) -> i32 {
            x
        }

        #[cfg_attr(any(), pre(x > 0))]
        fn inactive(&self, x: i32) -> i32 {
            x
        }
    }

    #[contract_trait(dispatch = aliased_routes)]
    impl AliasedDispatch for () {
        fn required(&self, x: i32) {
            let _ = x;
        }

        fn overridden(&self, _x: i32) -> i32 {
            0
        }
    }

    #[contract_trait]
    trait AliasedLegacy {
        #[pre(x > 0)]
        fn required(&self, x: i32);

        #[post(ret > 0)]
        fn overridden(&self, x: i32) -> i32 {
            x
        }

        #[bityzba::requires(x > 0)]
        fn defaulted(&self, x: i32) -> i32 {
            x
        }

        #[cfg_attr(all(), pre(x > 0))]
        fn active(&self, x: i32) -> i32 {
            x
        }

        #[cfg_attr(any(), pre(x > 0))]
        fn inactive(&self, x: i32) -> i32 {
            x
        }
    }

    #[contract_trait]
    impl AliasedLegacy for () {
        fn required(&self, x: i32) {
            let _ = x;
        }

        fn overridden(&self, _x: i32) -> i32 {
            0
        }
    }

    macro_rules! check {
        ($trait:ty) => {{
            let cheap = !cfg!(feature = "disable_contracts");
            assert_eq!(
                std::panic::catch_unwind(|| <() as $trait>::required(&(), 0)).is_err(),
                cheap
            );
            assert_eq!(
                std::panic::catch_unwind(|| <() as $trait>::overridden(&(), 1)).is_err(),
                cheap
            );
            assert_eq!(
                std::panic::catch_unwind(|| <() as $trait>::defaulted(&(), 0)).is_err(),
                cheap
            );
            assert_eq!(
                std::panic::catch_unwind(|| <() as $trait>::active(&(), 0)).is_err(),
                cheap
            );
            assert!(<() as $trait>::inactive(&(), 0) == 0);
        }};
    }

    #[test]
    fn imported_contracts_stay_on_public_wrappers() {
        check!(AliasedDispatch);
        check!(AliasedLegacy);
    }

    #[pre(x > 0)]
    #[post(ret > 0)]
    fn aliased_function(x: i32) -> i32 {
        x - 1
    }

    #[test]
    fn imported_contracts_on_a_function_keep_their_order() {
        let cheap = !cfg!(feature = "disable_contracts");
        assert_eq!(
            std::panic::catch_unwind(|| aliased_function(0)).is_err(),
            cheap
        );
        assert_eq!(
            std::panic::catch_unwind(|| aliased_function(1)).is_err(),
            cheap
        );
    }
}

mod alias_scopes {
    use bityzba::contract_trait;

    #[test]
    #[allow(non_local_definitions)]
    fn function_local_traits_use_the_private_alias() {
        #[contract_trait]
        trait Mapper {
            fn map<Mapper>(&self, item: Mapper) -> Mapper {
                item
            }
        }
        #[contract_trait]
        impl Mapper for () {}

        assert_eq!(<() as Mapper>::map(&(), 6), 6);

        {
            #[contract_trait(dispatch = nested_routes)]
            trait Nested {
                #[bityzba::requires(x > 0)]
                fn map<Nested: core::cmp::PartialOrd<i32>>(&self, x: Nested) -> Nested {
                    x
                }
            }
            #[contract_trait(dispatch = nested_routes)]
            impl Nested for () {}

            assert_eq!(<() as Nested>::map(&(), 7), 7);
            assert_eq!(
                std::panic::catch_unwind(|| <() as Nested>::map(&(), 0)).is_err(),
                !cfg!(feature = "disable_contracts")
            );
        }
    }

    struct Host;

    impl Host {
        fn check() {
            #[contract_trait]
            trait Mapper {
                fn map<Mapper>(&self, item: Mapper) -> Mapper {
                    item
                }
            }
            #[contract_trait]
            impl Mapper for () {}

            assert_eq!(<() as Mapper>::map(&(), 8), 8);
        }
    }

    #[test]
    fn an_inherent_method_can_declare_a_contract_trait() {
        Host::check();
    }

    #[contract_trait]
    trait Generic<Generic> {
        fn map(&self, item: Generic) -> Generic {
            item
        }
    }
    #[contract_trait]
    impl Generic<u8> for () {}

    #[test]
    fn a_trait_parameter_can_share_the_trait_name() {
        assert_eq!(<() as Generic<u8>>::map(&(), 9), 9);
    }

    #[contract_trait]
    trait Prior {
        fn map(&self, item: u8) -> u8 {
            item
        }
    }
    #[contract_trait]
    trait Sub: Prior {
        fn map(&self, item: u8) -> u8 {
            item + 1
        }
    }
    #[contract_trait]
    impl Prior for () {}
    #[contract_trait]
    impl Sub for () {}

    #[test]
    fn qualified_calls_select_the_declared_trait() {
        assert_eq!(<() as Prior>::map(&(), 4), 4);
        assert_eq!(<() as Sub>::map(&(), 4), 5);
    }

    #[allow(dead_code)]
    #[contract_trait]
    #[cfg(any())]
    trait Gone {
        fn f(&self);
    }

    #[allow(dead_code)]
    #[contract_trait(dispatch = gone_routes)]
    #[cfg(any())]
    trait AlsoGone {
        fn f(&self);
    }

    #[test]
    fn a_cfg_disabled_trait_leaves_no_live_alias() {}
}
