/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use bityzba::*;

#[test]
fn test_old_simple() {
    #[ensures(*x == old(*x) + 1, "x increments")]
    fn incr(x: &mut usize) {
        *x += 1;
    }

    let mut val = 0;
    incr(&mut val);
}

#[test]
fn test_old_nested() {
    #[ensures(*x == old(old(old(*x))) + 1, "x increments")]
    fn incr(x: &mut usize) {
        *x += 1;
    }

    let mut val = 0;
    incr(&mut val);
}

#[test]
fn test_violation() {
    #[ensures(*x == old(*x) + 1, "x increments")]
    fn incr(x: &mut usize) {
        *x += 0; // oops
    }

    let mut val = 0;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| incr(&mut val)));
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
        assert!(message.contains("Post-condition of incr violated"));
    }
    // The body ran in both modes and left the value unchanged.
    assert_eq!(val, 0);
}
