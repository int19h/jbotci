#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires, try_new};
use jbotci_tree::PrettyDebug as StreamDebug;
use jbotci_tree::pretty_debug::{PrettyDebug, RawDebug};

#[requires(true)]
#[ensures(true)]
fn assert_native(value: &impl PrettyDebug) {
    let mut actual = String::new();
    RawDebug(value).write(&mut actual).expect("write to string");
    assert_eq!(actual, format!("{value:#?}"));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_identifiers_match_rust_debug() {
    #[invariant(true)]
    #[derive(Debug, StreamDebug)]
    #[allow(non_camel_case_types)]
    struct r#struct {
        r#type: usize,
    }

    #[invariant(::r#loop => true)]
    #[invariant(::r#const(..) => true)]
    #[derive(Debug, StreamDebug)]
    #[allow(non_camel_case_types)]
    enum RawVariants {
        r#loop { r#match: usize },
        r#const(usize),
        r#move,
    }

    assert_native(&r#struct { r#type: 15 });
    assert_native(&RawVariants::r#loop { r#match: 15 });
    assert_native(&RawVariants::r#const(15));
    assert_native(&RawVariants::r#move);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn derive_after_invariant_matches_rust_debug() {
    #[invariant(start <= end)]
    #[derive(Debug, StreamDebug)]
    struct Span<T> {
        start: usize,
        end: usize,
        value: T,
    }

    #[invariant(!self.is_empty())]
    #[derive(Debug, StreamDebug)]
    struct NonEmpty(&'static str);

    #[invariant(::Named => *value > 0)]
    #[invariant(::Tuple(value) => *value > 0)]
    #[derive(Debug, StreamDebug)]
    enum OptionValue {
        Named { value: usize },
        Tuple(usize),
        Unit,
    }

    assert_native(&new!(Span {
        start: 1,
        end: 2,
        value: "a"
    }));
    assert_native(&new!(NonEmpty("a")));
    assert_native(&new!(OptionValue::Named { value: 15 }));
    assert_native(&new!(OptionValue::Tuple(15)));
    assert_native(&new!(OptionValue::Unit));
}

#[test]
// The raw keyword name also makes bityzba generate lowercase helper names.
#[allow(non_camel_case_types)]
#[requires(true)]
#[ensures(true)]
fn derive_before_invariant_matches_rust_debug() {
    // Exercise the reverse order even though the workspace puts invariants first.
    #[derive(StreamDebug)]
    #[invariant(start <= end)]
    #[derive(Debug)]
    struct Before {
        start: usize,
        end: usize,
    }

    #[derive(StreamDebug)]
    #[invariant(::A => *x > 0)]
    #[derive(Debug)]
    enum BeforeEnum {
        A { x: usize },
        B,
    }

    #[derive(StreamDebug)]
    #[bityzba::r#invariant(start <= end)]
    #[derive(Debug)]
    struct BeforeQualified {
        start: usize,
        end: usize,
    }

    #[derive(StreamDebug)]
    #[invariant(*value > 0)]
    #[derive(Debug)]
    struct r#type {
        value: usize,
    }

    assert_native(&new!(Before { start: 1, end: 2 }));
    assert_native(&new!(BeforeEnum::A { x: 3 }));
    assert_native(&new!(BeforeEnum::B));
    assert_native(&new!(BeforeQualified { start: 1, end: 2 }));
    assert_native(&new!(r#type { value: 5 }));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_checked_enum_uses_original_fields_and_constructor() {
    #[invariant(::r#loop => *r#type > 0)]
    #[invariant(::Plain(value) => *value > 0)]
    #[derive(Debug, StreamDebug)]
    #[allow(non_camel_case_types)]
    enum r#Match {
        r#loop { r#type: usize },
        r#Plain(usize),
        Unit,
    }

    let named = new!(r#Match::r#loop { r#type: 15 });
    let tuple = try_new!(r#Match::Plain(15)).unwrap();
    let unit = new!(r#Match::Unit);
    assert_native(&named);
    assert_native(&tuple);
    assert_native(&unit);
    assert!(matches!(
        named.as_data(),
        data!(r#Match::r#loop { r#type: 15 })
    ));
    assert!(matches!(tuple.as_data(), data!(r#Match::Plain(15))));
    assert!(try_new!(r#Match::r#loop { r#type: 0 }).is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn const_generic_arguments_keep_their_kind_with_a_local_type_alias() {
    #[allow(dead_code)]
    type N = u8;

    #[invariant(*value > 0)]
    #[derive(Debug, StreamDebug)]
    struct ConstValue<const N: usize> {
        value: usize,
    }

    assert_native(&new!(ConstValue::<2> { value: 7 }));
}
