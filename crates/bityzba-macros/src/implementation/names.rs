/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use std::collections::BTreeSet;

use bityzba_contract_syntax::unraw;
use proc_macro2::{Ident, Span, TokenStream, TokenTree};

#[derive(Clone)]
pub(super) struct FreshNames {
    occupied: BTreeSet<String>,
    cursor: usize,
}

impl FreshNames {
    pub(super) fn new(source: TokenStream) -> Self {
        fn reserve(tokens: TokenStream, names: &mut BTreeSet<String>) {
            for token in tokens {
                match token {
                    TokenTree::Ident(ident) => {
                        names.insert(unraw(&ident).to_string());
                    }
                    TokenTree::Group(group) => reserve(group.stream(), names),
                    TokenTree::Literal(_) | TokenTree::Punct(_) => {}
                }
            }
        }

        let mut occupied = BTreeSet::new();
        reserve(source, &mut occupied);
        Self {
            occupied,
            cursor: 0,
        }
    }

    pub(super) fn take(&mut self, prefix: &str) -> Ident {
        loop {
            let candidate = format!("{prefix}{}", self.cursor);
            // Each occupied spelling consumes at least one source token or one
            // allocation. Neither can exceed the address space.
            self.cursor = self
                .cursor
                .checked_add(1)
                .expect("generated name index overflow");
            if self.occupied.insert(candidate.clone()) {
                return Ident::new(&candidate, Span::mixed_site());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::format_ident;

    #[test]
    fn cursor_skips_each_occupied_name_once() {
        for n in [8, 16, 32, 64] {
            let input = (0..n)
                .map(|i| format_ident!("r#__B{i}"))
                .map(TokenTree::Ident)
                .collect();
            let mut names = FreshNames::new(input);
            let output: Vec<_> = (0..n).map(|_| names.take("__B")).collect();

            assert_eq!(output.first().unwrap(), &format_ident!("__B{n}"));
            assert_eq!(output.last().unwrap(), &format_ident!("__B{}", 2 * n - 1));
            assert_eq!(names.cursor, 2 * n);
            assert_eq!(names.occupied.len() - n, n);
        }
    }
}
