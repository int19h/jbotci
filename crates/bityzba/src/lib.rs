/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

#![doc = include_str!("../README.md")]

#[cfg(feature = "contract_scanner")]
mod contract_scanner;

#[cfg(feature = "contract_scanner")]
pub use contract_scanner::{ContractScanError, ContractScanner, require_contracts};

#[doc(hidden)]
pub use bityzba_macros::__TypeInvariant;

pub use bityzba_macros::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, expensive_requires,
    invariant, new, requires, test_ensures, test_invariant, test_requires, try_new,
};

/// Implementation interfaces shared by expansions in downstream crates.
#[doc(hidden)]
pub mod __private {
    pub trait Invariant {
        fn holds(&self) -> bool;
    }

    pub trait NamedConstructor: Sized {
        type Data;
        type Empty;
        type Full;

        fn start() -> Self::Empty;
        fn finish(builder: Self::Full) -> Self::Data;

        fn construct(
            convert: fn(Self::Data) -> Self,
            fields: impl FnOnce(Self::Empty) -> Self::Full,
        ) -> Self {
            convert(Self::finish(fields(Self::start())))
        }

        fn try_construct<E>(
            convert: fn(Self::Data) -> Result<Self, E>,
            fields: impl FnOnce(Self::Empty) -> Self::Full,
        ) -> Result<Self, E> {
            convert(Self::finish(fields(Self::start())))
        }
    }

    pub trait TupleConstructor: Sized {
        type Data;
        type Field;

        fn data(field: Self::Field) -> Self::Data;

        fn construct(convert: fn(Self::Data) -> Self, field: Self::Field) -> Self {
            convert(Self::data(field))
        }

        fn try_construct<E>(
            convert: fn(Self::Data) -> Result<Self, E>,
            field: Self::Field,
        ) -> Result<Self, E> {
            convert(Self::data(field))
        }
    }
}
