/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#[test]
fn ui_compile_tests() {
    let tests = trybuild::TestCases::new();
    tests.pass("tests/ui/pass/*.rs");
    tests.compile_fail("tests/ui/fail/*.rs");
    // The fixtures under `ui/cheap` and `ui/disabled` hold the same sources.
    // Each set states the result for one state of `disable_contracts`.
    // With cheap contracts off, a cheap predicate does not run. It does not
    // keep a helper live, and it gives no type error or lint.
    if cfg!(feature = "disable_contracts") {
        tests.pass("tests/ui/disabled/pass/*.rs");
        tests.compile_fail("tests/ui/disabled/fail/*.rs");
    } else {
        tests.pass("tests/ui/cheap/pass/*.rs");
        tests.compile_fail("tests/ui/cheap/fail/*.rs");
    }
}
