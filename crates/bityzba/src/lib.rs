/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#![doc = include_str!("../README.md")]

#[cfg(feature = "contract_scanner")]
mod contract_scanner;

#[cfg(feature = "contract_scanner")]
pub use contract_scanner::{ContractScanError, ContractScanner, require_contracts};

mod propagation;

#[doc(hidden)]
pub use bityzba_macros::__TypeInvariant;

pub use bityzba_macros::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, expensive_requires,
    invariant, new, requires, test_ensures, test_invariant, test_requires, try_new,
};

/// Implementation interfaces shared by expansions in downstream crates.
#[doc(hidden)]
pub mod __private {
    pub use crate::propagation::{Branch, FromResidual};

    // Every method name starts with `__bityzba_`, so that rustc does not
    // suggest these traits for a misspelled field or method of user code.
    pub trait Invariant {
        fn __bityzba_holds(&self) -> bool;
    }

    pub trait NamedConstructor: Sized {
        type Data;
        type Empty;
        type Full;

        fn __bityzba_start() -> Self::Empty;
        fn __bityzba_finish(builder: Self::Full) -> Self::Data;

        fn __bityzba_construct(
            convert: fn(Self::Data) -> Self,
            fields: impl FnOnce(Self::Empty) -> Self::Full,
        ) -> Self {
            convert(Self::__bityzba_finish(fields(Self::__bityzba_start())))
        }

        fn __bityzba_try_construct<E>(
            convert: fn(Self::Data) -> Result<Self, E>,
            fields: impl FnOnce(Self::Empty) -> Self::Full,
        ) -> Result<Self, E> {
            convert(Self::__bityzba_finish(fields(Self::__bityzba_start())))
        }
    }

    pub trait TupleConstructor: Sized {
        type Data;
        type Field;

        fn __bityzba_field_data(field: Self::Field) -> Self::Data;

        fn __bityzba_construct(convert: fn(Self::Data) -> Self, field: Self::Field) -> Self {
            convert(Self::__bityzba_field_data(field))
        }

        fn __bityzba_try_construct<E>(
            convert: fn(Self::Data) -> Result<Self, E>,
            field: Self::Field,
        ) -> Result<Self, E> {
            convert(Self::__bityzba_field_data(field))
        }
    }
}
