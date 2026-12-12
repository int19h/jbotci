/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#![deny(warnings)]

use bityzba::{data, invariant, new, try_new};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, PartialEq)]
struct HostDataBuilder;
struct HostDataUpdate;
struct HostDataBuilderSet;
struct HostDataBuilderUnset;

macro_rules! builder_type {
    () => {
        HostDataBuilder
    };
}

#[invariant(*n > 0)]
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Host<F, S, D, BityzbaXState> {
    n: usize,
    x: F,
    _x: S,
    __state: D,
    r#type: BityzbaXState,
}

#[invariant(*n > 0)]
#[derive(Debug, PartialEq)]
struct WithMacro {
    n: usize,
    host: builder_type!(),
}

#[invariant(*n > 0)]
struct HigherRanked<'de, F>
where
    F: for<'a> Fn(&'a u8) -> u8,
{
    n: usize,
    borrowed: &'de str,
    callback: F,
}

#[invariant(!text.is_empty())]
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct NestedBound<'a> {
    text: &'a str,
}

#[derive(Serialize, Deserialize)]
struct Borrowed<'a> {
    text: &'a str,
}

#[test]
fn builder_generics_fields_and_old_helper_type_names_coexist() {
    let _outer_types = (
        HostDataBuilder,
        HostDataUpdate,
        HostDataBuilderSet,
        HostDataBuilderUnset,
    );

    let value = new!(Host {
        n: 1,
        x: 2u8,
        _x: 3u8,
        __state: 4u8,
        r#type: 5u8,
    });
    assert_eq!(
        format!("{value:?}"),
        "Host { n: 1, x: 2, _x: 3, __state: 4, type: 5 }"
    );
    let value = value.with_data::<_>(data! { _x: 4, r#type: 9 });
    let expected = json!({"n": 1, "x": 2, "_x": 4, "__state": 4, "type": 9});
    assert_eq!(serde_json::to_value(&value).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<Host<u8, u8, u8, u8>>(expected).unwrap(),
        value
    );
    let rejected = try_new!(Host {
        n: 0,
        x: 1u8,
        _x: 2u8,
        __state: 3u8,
        r#type: 4u8,
    });
    assert_eq!(rejected.is_err(), !cfg!(feature = "disable_contracts"));

    let masked_type = new!(WithMacro {
        n: 1,
        host: HostDataBuilder
    });
    assert_eq!(masked_type.host, HostDataBuilder);
    let callback: for<'a> fn(&'a u8) -> u8 = |value| value + 1;
    let quantified = new!(HigherRanked {
        n: 1,
        borrowed: "mi",
        callback
    });
    assert_eq!(quantified.n, 1);
    assert_eq!(quantified.borrowed, "mi");
    assert_eq!((quantified.callback)(&2), 3);

    let wrapped: NestedBound<'_> = serde_json::from_str(r#"{"text":"a"}"#).unwrap();
    let plain: Borrowed<'_> = serde_json::from_str(r#"{"text":"a"}"#).unwrap();
    assert_eq!(wrapped.text, plain.text);
}

#[allow(non_upper_case_globals)]
mod ordinary_constants {
    use super::*;

    const value: u8 = 1;
    const data: u8 = 2;
    const formatter: u8 = 3;
    const debug: u8 = 4;
    const f: u8 = 5;
    const serializer: u8 = 6;
    const deserializer: u8 = 7;
    const field_0: u8 = 8;

    #[invariant(::Tuple(n) => *n > 0)]
    #[invariant(::Named { formatter: identifier, .. } => *identifier > 0)]
    #[derive(Debug)]
    enum Dbg {
        Tuple(u8),
        Named { formatter: u8, debug: u8 },
    }

    #[invariant(*n > 0)]
    #[derive(Debug, Serialize, Deserialize)]
    struct S {
        n: u8,
    }

    #[test]
    fn constants_do_not_capture_generated_bindings() {
        let _constants = (
            value,
            data,
            formatter,
            debug,
            f,
            serializer,
            deserializer,
            field_0,
        );
        let tuple = new!(Dbg::Tuple(3));
        let named = new!(Dbg::Named {
            formatter: 1,
            debug: 2
        });
        assert_eq!(format!("{tuple:?}"), "Tuple(3)");
        assert_eq!(format!("{named:?}"), "Named { formatter: 1, debug: 2 }");
        let checked = new!(S { n: 1 }).with_data(data! { n: 2 });
        let json = serde_json::to_string(&checked).unwrap();
        assert_eq!(format!("{checked:?}"), "S { n: 2 }");
        assert_eq!(serde_json::from_str::<S>(&json).unwrap().n, 2);
    }
}

#[allow(non_camel_case_types)]
#[invariant(::Loop => *value > 0)]
#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum lowercase {
    Loop { value: u8 },
    Move,
}

#[allow(non_camel_case_types)]
#[invariant(*n > 0)]
#[derive(Debug, PartialEq)]
struct lowercase_struct {
    n: u8,
}

#[test]
fn item_allow_reaches_the_wrapper_of_a_lowercase_type() {
    let value = new!(lowercase::Loop { value: 1 });
    assert_eq!(format!("{value:?}"), "Loop { value: 1 }");
    let json = serde_json::to_string(&value).unwrap();
    assert_eq!(serde_json::from_str::<lowercase>(&json).unwrap(), value);
    assert_eq!(new!(lowercase::Move).as_data(), &lowercaseData::Move);
    assert_eq!(
        try_new!(lowercase::Loop { value: 0 }).is_err(),
        !cfg!(feature = "disable_contracts")
    );
    assert_eq!(new!(lowercase_struct { n: 2 }).n, 2);
}
