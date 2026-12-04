#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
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
