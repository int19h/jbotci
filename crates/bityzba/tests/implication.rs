/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use bityzba::*;

#[test]
fn test_ret_implication() {
    #[ensures(do_thing -> ret.is_some(), "do_thing should cause a Some(_)")]
    #[ensures(!do_thing -> ret.is_none(), "!do_thing should cause a None")]
    fn perform_thing(do_thing: bool) -> Option<usize> {
        if do_thing { Some(12) } else { None }
    }

    perform_thing(true);
    perform_thing(false);
}

#[test]
fn test_ret_implication_old() {
    #[ensures(old(*x).is_multiple_of(2) -> (*x).is_multiple_of(2))]
    #[ensures(old(*x) % 2 == 1 -> *x % 2 == 1)]
    fn incr(x: &mut usize) {
        *x += 2;
    }

    let mut x = 0;
    incr(&mut x);

    let mut x = 1;
    incr(&mut x);
}

#[test]
fn test_requires_implication() {
    #[requires(!negative -> value >= 0)]
    #[requires(negative -> value < 0)]
    fn thing(negative: bool, value: isize) {}

    thing(true, -123);

    thing(false, 123);
}

#[test]
fn test_failing_implication() {
    #[ensures(t -> ret)]
    #[allow(unused_variables)]
    fn only_true(t: bool) -> bool {
        false // oops
    }

    let outcome = std::panic::catch_unwind(|| only_true(true));
    assert_eq!(
        outcome.is_err(),
        !cfg!(feature = "disable_contracts"),
        "the post-condition panics only while cheap contracts run"
    );
    if let Err(error) = &outcome {
        let message = error
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| error.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(message.contains("Post"));
    } else {
        // With cheap contracts off the call returns the body value.
        assert!(!outcome.unwrap());
    }
}

#[test]
fn test_nested_implication() {
    #[ensures(a -> b -> ret.is_some())]
    fn test(a: bool, b: bool) -> Option<usize> {
        if a {
            if b { Some(9) } else { Some(3) }
        } else {
            None
        }
    }

    test(true, false);
    test(false, true);
    test(true, true);
}

#[test]
fn implication_allows_rust_closure_return_arrows() {
    #[requires((|candidate: i32| -> bool { candidate > 0 })(value))]
    #[ensures(ret)]
    fn accepts_positive(value: i32) -> bool {
        value > 0
    }

    assert!(accepts_positive(1));
}

#[test]
fn implication_allows_rust_function_pointer_return_arrows() {
    #[requires(::std::mem::size_of::<fn(i32) -> bool>() > 0)]
    #[ensures(ret)]
    fn has_function_pointer_type() -> bool {
        true
    }

    assert!(has_function_pointer_type());
}

#[test]
fn top_level_commas_separate_implication_predicates() {
    #[requires(flag -> value > 0, !flag -> value <= 0)]
    #[ensures(ret)]
    fn valid_flag_value(flag: bool, value: i32) -> bool {
        (flag && value > 0) || (!flag && value <= 0)
    }

    assert!(valid_flag_value(true, 1));
    assert!(valid_flag_value(false, 0));
}
