/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#![deny(warnings)]
#![cfg_attr(feature = "disable_contracts", allow(dead_code, unused_macros))]

use std::cell::Cell;

use bityzba::{ensures, invariant, requires, try_new};

#[allow(non_upper_case_globals)]
const gate: u8 = 7;
#[allow(non_upper_case_globals)]
const other: u8 = 11;

#[invariant(self.gate > 0)]
struct StructProjection {
    gate: u8,
    other: u8,
}

#[test]
fn struct_self_projection_binds_no_field_aliases() {
    assert_eq!(
        try_new!(StructProjection { gate: 0, other: 0 }).is_err(),
        !cfg!(feature = "disable_contracts")
    );
    assert_eq!(
        try_new!(StructProjection { gate: 1, other: 0 })
            .unwrap()
            .other,
        0
    );
    assert_eq!(gate, 7);
    assert_eq!(other, 11);
}

#[invariant(::Named => false)]
enum Literal {
    Named { gate: u8 },
    Unit,
}

#[invariant(::Named { .. } => false)]
enum NoBindings {
    Named { gate: u8 },
    Unit,
}

#[invariant(::Named { gate: actual } => *actual > gate)]
enum ExplicitBinding {
    Named { gate: u8 },
    Unit,
}

#[invariant(::Named { gate: 7 } => false)]
enum Refutable {
    Named { gate: u8 },
    Unit,
}

#[test]
fn only_an_explicit_pattern_can_limit_which_payloads_are_checked() {
    let checks_enabled = !cfg!(feature = "disable_contracts");
    for input in [6, 7] {
        assert_eq!(
            try_new!(Literal::Named { gate: input }).is_err(),
            checks_enabled
        );
        assert_eq!(
            try_new!(NoBindings::Named { gate: input }).is_err(),
            checks_enabled
        );
        assert_eq!(
            try_new!(ExplicitBinding::Named { gate: input }).is_err(),
            checks_enabled
        );
    }
    assert_eq!(
        try_new!(Refutable::Named { gate: 7 }).is_err(),
        checks_enabled
    );
    assert!(try_new!(ExplicitBinding::Named { gate: 8 }).is_ok());
    assert!(try_new!(Refutable::Named { gate: 6 }).is_ok());

    assert!(try_new!(Literal::Unit).is_ok());
    assert!(try_new!(NoBindings::Unit).is_ok());
    assert!(try_new!(ExplicitBinding::Unit).is_ok());
    assert!(try_new!(Refutable::Unit).is_ok());

    assert_eq!(LiteralData::Named { gate: 1 }.gate(), 1);
    assert!(matches!(
        NoBindingsData::Named { gate: 1 },
        NoBindingsData::Named { gate: 1 }
    ));
}

impl LiteralData {
    fn gate(&self) -> u8 {
        match self {
            Self::Named { gate: value } => *value,
            Self::Unit => 0,
        }
    }
}

trait History {
    fn old(state: &Cell<u8>) -> u8;
}

struct LiveHistory;

impl History for LiveHistory {
    fn old(state: &Cell<u8>) -> u8 {
        state.get()
    }
}

#[ensures(ret == <LiveHistory as History>::old(state), ret == <LiveHistory>::old(state))]
#[ensures(ret == old(state.get()) + 1)]
#[bityzba::expensive_ensures(ret == old(old({ captures.set(captures.get() + 1); state.get() })) + 1)]
fn update(state: &Cell<u8>, captures: &Cell<u8>) -> u8 {
    let _ = captures;
    state.set(state.get() + 1);
    state.get()
}

#[test]
fn qualified_old_calls_stay_live_and_nested_capture_runs_once() {
    let state = Cell::new(4);
    let captures = Cell::new(0);
    assert_eq!(update(&state, &captures), 5);
    assert_eq!(
        captures.get(),
        u8::from(cfg!(feature = "expensive_contracts")),
    );
}

#[test]
fn local_macros_cannot_disable_contract_assertions() {
    macro_rules! assert {
        ($($ignored:tt)*) => {};
    }
    macro_rules! concat {
        ($($ignored:tt)*) => {
            ""
        };
    }
    macro_rules! stringify {
        ($($ignored:tt)*) => {
            ""
        };
    }
    assert!();
    let _ = (concat!(), stringify!());

    #[requires(false, "from contract")]
    fn guarded() {}

    let outcome = std::panic::catch_unwind(guarded);
    if cfg!(feature = "disable_contracts") {
        ::core::assert!(outcome.is_ok());
    } else {
        let error = outcome.unwrap_err();
        let message = error.downcast_ref::<String>().unwrap();
        ::core::assert!(message.contains("from contract"));
        ::core::assert!(message.contains("false"));
    }
}

#[invariant(self.values.iter().all(|value| *value > self.gate))]
struct ClosureProjection {
    gate: u8,
    values: Vec<u8>,
    value: u8,
}

#[test]
fn projection_allows_a_closure_parameter_with_a_field_name() {
    let valid = try_new!(ClosureProjection {
        gate: 0,
        values: vec![1, 2],
        value: 0,
    })
    .unwrap();
    assert_eq!(valid.gate, 0);
    assert_eq!(valid.values, [1, 2]);
    assert!(valid.values.iter().all(|value| *value > valid.gate));
    assert_eq!(valid.value, 0);
    assert_eq!(
        try_new!(ClosureProjection {
            gate: 1,
            values: vec![1, 2],
            value: 5,
        })
        .is_err(),
        !cfg!(feature = "disable_contracts")
    );
}

#[invariant(self.gate > 0)]
#[bityzba::expensive_invariant(matches!(self.state, 1 | 2))]
struct IndependentPredicates {
    gate: u8,
    state: u8,
}

#[test]
fn each_predicate_selects_its_own_alias_form() {
    assert!(try_new!(IndependentPredicates { gate: 1, state: 1 }).is_ok());
    assert_eq!(
        try_new!(IndependentPredicates { gate: 0, state: 1 }).is_err(),
        !cfg!(feature = "disable_contracts")
    );
    assert_eq!(
        try_new!(IndependentPredicates { gate: 1, state: 3 }).is_err(),
        cfg!(feature = "expensive_contracts")
    );
}

#[invariant(self.limit > 0)]
#[invariant(!values.is_empty())]
struct MixedPredicates {
    limit: u8,
    values: Vec<u8>,
    value: u8,
}

#[test]
fn projection_and_field_forms_share_one_struct() {
    assert!(
        try_new!(MixedPredicates {
            limit: 1,
            values: vec![1],
            value: 0,
        })
        .is_ok()
    );
    assert_eq!(
        try_new!(MixedPredicates {
            limit: 1,
            values: vec![],
            value: 0,
        })
        .is_err(),
        !cfg!(feature = "disable_contracts")
    );
}

#[invariant(matches!(state, 1 | 2))]
struct FieldMacro {
    state: u8,
}

#[test]
fn a_field_form_macro_reads_its_field() {
    assert!(try_new!(FieldMacro { state: 1 }).is_ok());
    assert_eq!(
        try_new!(FieldMacro { state: 3 }).is_err(),
        !cfg!(feature = "disable_contracts")
    );
}

#[invariant(::Named => values.iter().all(|value| *value > 0))]
enum EnumClosure {
    Named { values: Vec<u8>, value: u8 },
}

#[test]
fn enum_implicit_arms_keep_their_field_bindings() {
    assert!(
        try_new!(EnumClosure::Named {
            values: vec![1, 2],
            value: 0,
        })
        .is_ok()
    );
}

macro_rules! projection_field {
    ($who:ident : $field:ident) => {
        $who.$field > 0
    };
    ($who:ident , $field:ident) => {
        $who.$field > 0
    };
}

#[invariant(projection_field!(self: gate))]
struct ColonMacroProjection {
    gate: u8,
}

#[invariant(projection_field!(self, other))]
struct CommaMacroProjection {
    other: u8,
}

#[test]
fn macro_separators_preserve_projection_form() {
    assert!(try_new!(ColonMacroProjection { gate: 1 }).is_ok());
    assert_eq!(
        try_new!(ColonMacroProjection { gate: 0 }).is_err(),
        !cfg!(feature = "disable_contracts")
    );
    assert!(try_new!(CommaMacroProjection { other: 1 }).is_ok());
    assert_eq!(
        try_new!(CommaMacroProjection { other: 0 }).is_err(),
        !cfg!(feature = "disable_contracts")
    );
}

mod enum_constant_pattern {
    #![allow(non_upper_case_globals)]

    #[allow(unused_imports)]
    use super::{gate, invariant, try_new};

    #[invariant(::Named { value: gate, other: actual, .. } => *actual > 0)]
    pub enum EnumConstantPattern {
        Named { value: u8, other: u8 },
    }

    #[test]
    fn explicit_patterns_keep_constant_semantics() {
        assert!(try_new!(EnumConstantPattern::Named { value: 7, other: 1 }).is_ok());
    }
}
