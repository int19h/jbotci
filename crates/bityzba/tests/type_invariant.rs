/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use bityzba::{data, invariant, new, try_new};
use serde::{Deserialize, Serialize};

#[invariant(start <= end, "span bounds must be ordered")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Span {
    pub start: usize,
    pub end: usize,
    pub label: String,
}

#[invariant(::Named => !name.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum Choice {
    Unset,
    Named { name: String },
}

#[invariant(::Pair(label, _) => !label.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum TupleChoice {
    Unset,
    Pair(String, usize),
}

#[invariant(self.len() >= 2, "labels must have at least two bytes")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct Label(String);

#[invariant(::Leaf => !label.is_empty())]
#[invariant(::Branch => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum Tree {
    Leaf { label: String },
    Branch { children: Vec<Tree> },
}

#[invariant(start <= end)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct CustomSpan {
    start: usize,
    end: usize,
}

#[invariant(::Named { name } => !name.is_empty())]
#[invariant(::Pair(label, count) => !label.is_empty() && *count > 0)]
#[bityzba::expensive_invariant(::Expensive => *value > 0)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum PatternChoice {
    Named { name: String },
    Pair(String, usize),
    Expensive { value: usize },
    Empty,
}

#[invariant(true)]
#[derive(Debug, PartialEq, Eq)]
struct PlainMarker {
    pub value: usize,
}

#[invariant(::Named => true)]
#[derive(Debug, PartialEq, Eq)]
enum PlainChoice {
    Empty,
    Named { name: String },
}

#[invariant(!items.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct BorrowedItems<'a, T> {
    items: &'a [T],
}

#[invariant(!self.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct BorrowedLabel<'a>(&'a str);

#[invariant(::Named { items } => !items.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
enum BorrowedChoice<'a, T> {
    Empty,
    Named { items: &'a [T] },
}

#[invariant(!label.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct DefaultedGeneric<T = (), U = ()> {
    label: String,
    first: T,
    second: U,
}

impl CustomSpan {
    fn new(start: usize, end: usize) -> Result<Self, &'static str> {
        if start > end {
            return Err("inverted span");
        }
        Ok(Self::from_data(data!(CustomSpan { start, end })))
    }
}

#[test]
fn constructs_valid_struct_from_data() {
    let span = new!(Span {
        start: 1,
        end: 3,
        label: String::from("sumti"),
    });

    assert_eq!(span.start, 1);
    assert_eq!(span.end, 3);

    let data!(Span { start, label, .. }) = span.as_data();
    assert_eq!(*start, 1);
    assert_eq!(label, "sumti");
}

#[test]
fn invariant_wrapper_debug_matches_original_shape() {
    let span = new!(Span {
        start: 1,
        end: 3,
        label: String::from("sumti"),
    });
    assert_eq!(
        format!("{span:?}"),
        r#"Span { start: 1, end: 3, label: "sumti" }"#
    );

    let named = new!(Choice::Named {
        name: String::from("cmavo"),
    });
    assert_eq!(format!("{named:?}"), r#"Named { name: "cmavo" }"#);

    let pair = new!(TupleChoice::Pair(String::from("cmavo"), 2));
    assert_eq!(format!("{pair:?}"), r#"Pair("cmavo", 2)"#);

    let unset = new!(TupleChoice::Unset);
    assert_eq!(format!("{unset:?}"), "Unset");

    let label = new!(Label(String::from("cmavo")));
    assert_eq!(format!("{label:?}"), r#"Label("cmavo")"#);
}

#[test]
fn invariant_wrapper_debug_normalizes_raw_identifiers() {
    #[allow(dead_code, non_camel_case_types)]
    mod native {
        #[derive(Debug)]
        pub(super) struct r#struct {
            pub(super) r#type: usize,
        }

        #[derive(Debug)]
        pub(super) enum Variants {
            r#loop { r#type: usize },
            r#const(usize),
            r#move,
        }
    }

    #[allow(non_camel_case_types)]
    mod checked {
        use super::invariant;

        #[invariant(*r#type > 0)]
        #[derive(Debug)]
        pub(super) struct r#struct {
            pub(super) r#type: usize,
        }

        #[invariant(::r#loop => *r#type > 0)]
        #[invariant(::r#const(value) => *value > 0)]
        #[derive(Debug)]
        pub(super) enum Variants {
            r#loop { r#type: usize },
            r#const(usize),
            r#move,
        }
    }

    let checked = new!(struct checked::r#struct { r#type: 15 });
    let data!(struct checked::r#struct { r#type }) = checked.as_data();
    assert_eq!(*r#type, 15);
    assert_eq!(
        format!("{checked:#?}"),
        format!("{:#?}", native::r#struct { r#type: 15 })
    );
    let rejected = try_new!(struct checked::r#struct { r#type: 0 });
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "a zero field is rejected only while cheap contracts run"
    );
    if let Err(error) = &rejected {
        assert!(
            error
                .to_string()
                .starts_with("type invariant violated for `struct`")
        );
    } else {
        // With cheap contracts off the value is kept as written.
        assert_eq!(
            format!("{:#?}", rejected.unwrap()),
            format!("{:#?}", native::r#struct { r#type: 0 }),
        );
    }
    assert_eq!(
        format!("{:#?}", new!(checked::Variants::r#loop { r#type: 15 })),
        format!("{:#?}", native::Variants::r#loop { r#type: 15 }),
    );
    assert_eq!(
        format!("{:#?}", new!(checked::Variants::r#const(15))),
        format!("{:#?}", native::Variants::r#const(15)),
    );
    assert_eq!(
        format!("{:#?}", new!(checked::Variants::r#move)),
        format!("{:#?}", native::Variants::r#move),
    );
}

#[test]
fn rejects_invalid_struct_data() {
    let rejected = try_new!(Span {
        start: 3,
        end: 1,
        label: String::from("bad"),
    });
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "inverted bounds are rejected only while cheap contracts run"
    );
    if let Err(error) = &rejected {
        assert!(error.to_string().contains("span bounds must be ordered"));
    } else {
        // With cheap contracts off the value is kept as written.
        let span = rejected.unwrap();
        assert_eq!(span.start, 3);
        assert_eq!(span.end, 1);
    }
}

#[test]
fn constructs_valid_tuple_newtype_from_inner_value() {
    let label = new!(Label(String::from("cmavo")));

    assert_eq!(label.as_str(), "cmavo");
    assert_eq!(label.len(), 5);

    let data!(Label(inner)) = label.as_data();
    assert_eq!(inner, "cmavo");
}

#[test]
fn rejects_invalid_tuple_newtype_inner_value() {
    let rejected = try_new!(Label(String::from("x")));
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "a one-byte label is rejected only while cheap contracts run"
    );
    if let Err(error) = &rejected {
        assert!(
            error
                .to_string()
                .contains("labels must have at least two bytes")
        );
    } else {
        // With cheap contracts off the value is kept as written.
        assert_eq!(rejected.unwrap().as_str(), "x");
    }
}

#[test]
fn tuple_newtype_serde_uses_inner_value_shape() {
    let label = new!(Label(String::from("cmavo")));
    let json = serde_json::to_string(&label).expect("serialize label");
    assert_eq!(json, r#""cmavo""#);

    let parsed: Label = serde_json::from_str(r#""selma'o""#).expect("deserialize label");
    assert_eq!(parsed.as_str(), "selma'o");

    let rejected = serde_json::from_str::<Label>(r#""x""#);
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "a one-byte label is rejected only while cheap contracts run"
    );
    if let Err(error) = &rejected {
        assert!(
            error
                .to_string()
                .contains("labels must have at least two bytes")
        );
    } else {
        // With cheap contracts off the value is kept as written.
        assert_eq!(rejected.unwrap().as_str(), "x");
    }
}

#[test]
fn updates_by_revalidating_whole_value() {
    let span = new!(Span {
        start: 1,
        end: 3,
        label: String::from("sumti"),
    });

    let updated = span.with_data(data! {
        end: 4,
    });

    assert_eq!(updated.end, 4);
    let trial = updated.clone();
    let panic = std::panic::catch_unwind(move || {
        trial.with_data(data! {
            end: 0,
        })
    });
    assert_eq!(
        panic.is_err(),
        !cfg!(feature = "disable_contracts"),
        "an update to inverted bounds panics only while cheap contracts run"
    );
    if let Ok(kept) = panic {
        // With cheap contracts off the value is kept as written.
        assert_eq!(kept.end, 0);
    }
}

#[test]
fn serde_deserialization_validates_invariant() {
    let span = new!(Span {
        start: 1,
        end: 3,
        label: String::from("sumti"),
    });

    let json = serde_json::to_string(&span).expect("serialize");
    assert_eq!(
        serde_json::from_str::<Span>(&json).expect("deserialize"),
        span
    );

    let invalid = r#"{"start":3,"end":1,"label":"bad"}"#;
    let rejected = serde_json::from_str::<Span>(invalid);
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "inverted bounds are rejected only while cheap contracts run"
    );
    if let Ok(kept) = rejected {
        // With cheap contracts off the value is kept as written.
        assert_eq!(kept.start, 3);
        assert_eq!(kept.end, 1);
    }
}

#[test]
fn enum_data_conversion_validates_invariant() {
    assert!(try_new!(Choice::Unset).is_ok());
    let rejected = try_new!(Choice::Named {
        name: String::new()
    });
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "an empty name is rejected only while cheap contracts run"
    );
    if let Ok(kept) = rejected {
        // With cheap contracts off the value is kept as written.
        match kept.as_data() {
            data!(Choice::Named { name }) => assert_eq!(name, ""),
            data!(Choice::Unset) => panic!("wrong variant"),
        }
    }

    let choice = new!(Choice::Named {
        name: String::from("cmavo"),
    });

    match choice.as_data() {
        data!(Choice::Named { name }) => assert_eq!(name, "cmavo"),
        data!(Choice::Unset) => panic!("wrong variant"),
    }
}

#[test]
fn tuple_enum_variants_construct_and_match_through_macros() {
    let unset = new!(TupleChoice::Unset);
    assert!(matches!(unset.as_data(), data!(TupleChoice::Unset)));

    let choice = new!(TupleChoice::Pair(String::from("cmavo"), 2));

    match choice.as_data() {
        data!(TupleChoice::Pair(label, count)) => {
            assert_eq!(label, "cmavo");
            assert_eq!(*count, 2);
        }
        data!(TupleChoice::Unset) => panic!("wrong variant"),
    }

    let rejected = try_new!(TupleChoice::Pair(String::new(), 2));
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "an empty label is rejected only while cheap contracts run"
    );
    if let Ok(kept) = rejected {
        // With cheap contracts off the value is kept as written.
        match kept.as_data() {
            data!(TupleChoice::Pair(label, count)) => {
                assert_eq!(label, "");
                assert_eq!(*count, 2);
            }
            data!(TupleChoice::Unset) => panic!("wrong variant"),
        }
    }
}

#[test]
fn enum_variant_invariants_accept_explicit_patterns_and_unit_variants() {
    let checks_enabled = !cfg!(feature = "disable_contracts");
    assert_eq!(
        try_new!(PatternChoice::Named {
            name: String::new()
        })
        .is_err(),
        checks_enabled,
        "an empty name is rejected only while cheap contracts run"
    );
    assert_eq!(
        try_new!(PatternChoice::Pair(String::from("cmavo"), 0)).is_err(),
        checks_enabled,
        "a zero count is rejected only while cheap contracts run"
    );
    assert!(try_new!(PatternChoice::Empty).is_ok());

    let value = new!(PatternChoice::Pair(String::from("cmavo"), 1));
    match value.as_data() {
        data!(PatternChoice::Pair(label, count)) => {
            assert_eq!(label, "cmavo");
            assert_eq!(*count, 1);
        }
        _ => panic!("wrong variant"),
    }

    #[cfg(not(feature = "expensive_contracts"))]
    {
        let expensive = new!(PatternChoice::Expensive { value: 0 });
        assert!(matches!(
            expensive.as_data(),
            data!(PatternChoice::Expensive { value }) if *value == 0
        ));
    }

    #[cfg(feature = "expensive_contracts")]
    {
        assert!(try_new!(PatternChoice::Expensive { value: 0 }).is_err());
        let expensive = new!(PatternChoice::Expensive { value: 1 });
        assert!(matches!(
            expensive.as_data(),
            data!(PatternChoice::Expensive { value }) if *value == 1
        ));
    }
}

#[test]
fn recursive_enum_invariants_validate_children() {
    let leaf = new!(Tree::Leaf {
        label: String::from("leaf"),
    });
    let tree = new!(Tree::Branch {
        children: vec![leaf],
    });

    match tree.as_data() {
        data!(Tree::Branch { children }) => {
            assert_eq!(children.len(), 1);
            match children[0].as_data() {
                data!(Tree::Leaf { label }) => assert_eq!(label, "leaf"),
                data!(Tree::Branch { .. }) => panic!("wrong child variant"),
            }
        }
        data!(Tree::Leaf { .. }) => panic!("wrong root variant"),
    }

    let invalid = r#"{"kind":"leaf","label":""}"#;
    let rejected = serde_json::from_str::<Tree>(invalid);
    assert_eq!(
        rejected.is_err(),
        !cfg!(feature = "disable_contracts"),
        "an empty leaf label is rejected only while cheap contracts run"
    );
    if let Ok(kept) = rejected {
        // With cheap contracts off the value is kept as written.
        match kept.as_data() {
            data!(Tree::Leaf { label }) => assert_eq!(label, ""),
            data!(Tree::Branch { .. }) => panic!("wrong variant"),
        }
    }
}

#[test]
fn type_invariant_allows_user_defined_new_constructor() {
    let span = CustomSpan::new(1, 3).expect("valid custom span");
    assert_eq!(span.start, 1);
    assert_eq!(span.end, 3);
    assert_eq!(CustomSpan::new(3, 1), Err("inverted span"));
}

#[test]
fn true_type_invariant_is_only_a_marker() {
    let mut marker = PlainMarker { value: 1 };
    marker.value = 2;
    let PlainMarker { value } = marker;
    assert_eq!(value, 2);

    let choice = PlainChoice::Named {
        name: String::from("cmavo"),
    };
    assert!(matches!(choice, PlainChoice::Named { .. }));
    assert!(matches!(PlainChoice::Empty, PlainChoice::Empty));
}

#[test]
fn borrowed_generic_type_invariant_errors_are_not_generic() {
    let values = [1, 2, 3];
    let borrowed = new!(BorrowedItems { items: &values });
    assert_eq!(borrowed.items, &[1, 2, 3]);

    let checks_enabled = !cfg!(feature = "disable_contracts");
    let empty: &[usize] = &[];
    assert_eq!(
        try_new!(BorrowedItems { items: empty }).is_err(),
        checks_enabled,
        "an empty slice is rejected only while cheap contracts run"
    );

    let label = new!(BorrowedLabel("cmavo"));
    let data!(BorrowedLabel(label_text)) = label.as_data();
    assert_eq!(*label_text, "cmavo");
    assert_eq!(
        try_new!(BorrowedLabel("")).is_err(),
        checks_enabled,
        "an empty label is rejected only while cheap contracts run"
    );

    assert!(try_new!(BorrowedChoice::<usize>::Empty).is_ok());
    assert!(try_new!(BorrowedChoice::Named { items: &values }).is_ok());
    assert_eq!(
        try_new!(BorrowedChoice::Named { items: empty }).is_err(),
        checks_enabled,
        "an empty slice is rejected only while cheap contracts run"
    );
}

#[test]
fn defaulted_generic_struct_builds_with_typestate_builder() {
    let value = new!(DefaultedGeneric {
        label: String::from("cmavo"),
        first: (),
        second: (),
    });

    assert_eq!(value.label, "cmavo");
}

#[test]
fn const_generic_arguments_keep_their_kind_with_a_local_type_alias() {
    #[allow(dead_code)]
    type N = u8;

    #[invariant(!bytes.is_empty())]
    #[derive(Clone, PartialEq, Eq)]
    struct ConstNamed<const N: usize> {
        bytes: [u8; N],
    }

    #[invariant(!self.is_empty())]
    #[derive(Clone, PartialEq, Eq)]
    struct ConstNewtype<const N: usize>([u8; N]);

    #[invariant(::Bytes { bytes } => !bytes.is_empty())]
    #[derive(Clone, PartialEq, Eq)]
    enum ConstEnum<const N: usize> {
        Bytes { bytes: [u8; N] },
    }

    let named = new!(ConstNamed { bytes: [1, 2] });
    assert_eq!(named.bytes, [1, 2]);

    let newtype = new!(ConstNewtype([3, 4]));
    assert_eq!(newtype.as_data().0, [3, 4]);

    let enumeration = new!(ConstEnum::Bytes { bytes: [5, 6] });
    let data!(ConstEnum::Bytes { bytes }) = enumeration.as_data();
    assert_eq!(bytes.len(), 2);
    assert_eq!(bytes[0], 5);
    assert_eq!(bytes[1], 6);
}

extern crate self as outer;

#[allow(non_snake_case, non_camel_case_types)]
mod Axis {
    use super::*;

    pub(crate) struct AxisData;

    #[invariant(*x > 0)]
    pub(crate) struct S {
        pub(crate) x: u8,
    }

    pub(crate) fn rooted_structs() {
        assert_eq!(new!(self::S { x: 1 }).x, 1);
        assert_eq!(new!(struct crate::Axis::S { x: 2 }).x, 2);
    }

    #[invariant(::Loop => *value > 0)]
    #[invariant(::Pair(n) => *n > 0)]
    #[derive(Debug, PartialEq)]
    pub(crate) enum thing {
        Loop { value: u8 },
        Pair(u8),
        Move,
    }
}

#[allow(non_camel_case_types)]
mod axis {
    use super::*;

    #[invariant(::Loop => *value > 0)]
    #[invariant(::Pair(n) => *n > 0)]
    #[derive(Debug, PartialEq)]
    pub(crate) enum r#gen {
        Loop { value: u8 },
        Pair(u8),
        Move,
    }

    #[invariant(::Pair(_) => false)]
    pub(crate) enum thing<T> {
        Pair(T),
        Move,
    }

    pub(crate) fn rooted_struct() {
        #[invariant(*x > 0)]
        struct Local {
            x: u8,
        }

        assert_eq!(new!(struct super::Axis::S { x: 3 }).x, 3);
        assert_eq!(new!(Local { x: 4 }).x, 4);
    }
}

#[test]
fn construction_roles_are_independent_of_case_and_raw_spelling() {
    let checks_enabled = !cfg!(feature = "disable_contracts");
    Axis::rooted_structs();
    axis::rooted_struct();
    let _lookalike = Axis::AxisData;

    macro_rules! exercise {
        ($module:ident, $name:ident) => {{
            let named = new!($module::$name::Loop { value: 1 });
            let tuple = new!($module::$name::Pair(2));
            let unit = new!($module::$name::Move);
            assert_eq!(try_new!($module::$name::Loop { value: 1 }).unwrap(), named);
            assert_eq!(try_new!($module::$name::Pair(2)).unwrap(), tuple);
            assert_eq!(try_new!($module::$name::Move).unwrap(), unit);
            assert_eq!(named, $module::$name::from_data(data!($module::$name::Loop { value: 1 })));
            assert_eq!(tuple, $module::$name::from_data(data!($module::$name::Pair(2))));
            assert_eq!(unit, $module::$name::from_data(data!($module::$name::Move)));
            let values = [named, tuple, unit].map(|value| match *value.as_data() {
                data!($module::$name::Loop { value: ref n }) => *n,
                data!($module::$name::Pair(n, ..)) => n,
                data!($module::$name::Move) => 0,
            });
            assert_eq!(values, [1, 2, 0]);
            assert_eq!(try_new!($module::$name::Loop { value: 0 }).is_err(), checks_enabled);
            assert_eq!(try_new!($module::$name::Pair(0)).is_err(), checks_enabled);
        }};
    }
    exercise!(Axis, thing);
    exercise!(axis, r#gen);

    let rooted = new!(::outer::Axis::thing::Move);
    assert!(matches!(
        rooted.as_data(),
        data!(::outer::Axis::thing::Move)
    ));
    let raw = data!(axis::thing::<u8>::Pair(3));
    assert!(matches!(raw, data!(axis::thing::<u8>::Pair(3))));
    assert_eq!(
        try_new!(axis::thing::<u8>::Pair(3)).is_err(),
        checks_enabled
    );
    let unit = try_new!(axis::thing::<u8>::Move).ok().unwrap();
    assert!(matches!(unit.as_data(), data!(axis::thing::<u8>::Move)));
}
