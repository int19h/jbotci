/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use bityzba::{invariant, new};

#[invariant(*n < 3)]
#[derive(::core::fmt::Debug, ::std::default::Default, ::serde::Serialize, ::serde::Deserialize)]
struct CoreDebug {
    n: u8,
}

#[invariant(*n < 3)]
#[derive(::std::fmt::Debug, ::core::default::Default)]
struct StdDebug {
    n: u8,
}

mod foreign {
    pub use serde::Serialize as Debug;
}

#[invariant(*n > 0)]
#[derive(foreign::Debug)]
struct ForeignDebug {
    n: u8,
}

#[test]
fn qualified_standard_derives_apply_to_the_wrapper() {
    assert_eq!(format!("{:?}", CoreDebug::default()), "CoreDebug { n: 0 }");
    assert_eq!(format!("{:?}", StdDebug::default()), "StdDebug { n: 0 }");
    let instance = new!(CoreDebug { n: 2 });
    let json = serde_json::to_string(&instance).unwrap();
    assert_eq!(json, r#"{"n":2}"#);
    assert_eq!(serde_json::from_str::<CoreDebug>(&json).unwrap().n, 2);
}

#[test]
fn qualified_foreign_derive_keeps_its_actual_role() {
    let instance = new!(ForeignDebug { n: 1 });
    assert_eq!(serde_json::to_string(&instance).unwrap(), r#"{"n":1}"#);
}

mod shadowed_debug {
    use super::foreign::Debug;
    use bityzba::{invariant, try_new};

    #[derive(Debug)]
    struct Control(u8);

    #[invariant(*n > 0)]
    struct Checked {
        n: u8,
    }

    #[test]
    fn generated_errors_use_the_standard_derives() {
        assert_eq!(serde_json::to_string(&Control(1)).unwrap(), "1");
        let checked = try_new!(Checked { n: 0 });
        if let Err(error) = checked {
            let clone = error.clone();
            assert_eq!(format!("{error:?}"), format!("{clone:?}"));
            assert_eq!(error, clone);
        } else {
            assert!(cfg!(feature = "disable_contracts"));
        }
    }
}
