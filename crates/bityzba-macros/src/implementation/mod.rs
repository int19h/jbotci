/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

pub(crate) mod codegen;
pub(crate) mod data;
pub(crate) mod doc;
pub(crate) mod ensures;
pub(crate) mod invariant;
mod names;
pub(crate) mod parse;
pub(crate) mod requires;
pub(crate) mod traits;
pub(crate) mod type_invariant;

use bityzba_contract_syntax::{bityzba_attribute_name, expr_is_true_literal};
pub(crate) use data::{data, new_value, try_new_value};
pub(crate) use ensures::ensures;
pub(crate) use invariant::invariant;
use proc_macro2::TokenStream;
use quote::ToTokens;
pub(crate) use requires::requires;
use syn::{Attribute, Expr, ItemFn};
pub(crate) use traits::{contract_trait_item_impl, contract_trait_item_trait};
pub(crate) use type_invariant::{invariant_enum, invariant_struct};

/// Checking-mode of a contract.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum ContractMode {
    /// Always check contract
    Always,
    /// Do not emit a runtime check.
    Disabled,
    /// Check contract only in `#[cfg(test)]` configurations
    Test,
    /// Check the contract only when the consuming crate enables its
    /// `expensive_contracts` feature.
    Expensive,
}

impl ContractMode {
    /// Return the prefix of attributes of `self` mode.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ContractMode::Always | ContractMode::Disabled => "",
            ContractMode::Test => "test_",
            ContractMode::Expensive => "expensive_",
        }
    }

    /// Computes the runtime mode used for generated checks.
    pub(crate) fn final_mode(self) -> Self {
        if cfg!(feature = "disable_contracts") && self == Self::Always {
            Self::Disabled
        } else {
            self
        }
    }
}

/// The different contract types.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum ContractType {
    Requires,
    Ensures,
    Invariant,
}

impl ContractType {
    /// Get the name that is used as a message-prefix on violation of a
    /// contract.
    pub(crate) fn message_name(self) -> &'static str {
        match self {
            ContractType::Requires => "Pre-condition",
            ContractType::Ensures => "Post-condition",
            ContractType::Invariant => "Invariant",
        }
    }

    /// Determine the type and mode of a contract attribute.
    pub(crate) fn from_attribute(attr: &Attribute) -> Option<(ContractType, ContractMode)> {
        let name = bityzba_attribute_name(attr.path())?;
        match name.to_string().as_str() {
            "requires" => Some((ContractType::Requires, ContractMode::Always)),
            "ensures" => Some((ContractType::Ensures, ContractMode::Always)),
            "invariant" => Some((ContractType::Invariant, ContractMode::Always)),
            "test_requires" => Some((ContractType::Requires, ContractMode::Test)),
            "test_ensures" => Some((ContractType::Ensures, ContractMode::Test)),
            "test_invariant" => Some((ContractType::Invariant, ContractMode::Test)),
            "expensive_requires" => Some((ContractType::Requires, ContractMode::Expensive)),
            "expensive_ensures" => Some((ContractType::Ensures, ContractMode::Expensive)),
            "expensive_invariant" => Some((ContractType::Invariant, ContractMode::Expensive)),
            _ => None,
        }
    }
}

/// Representation of a contract
#[derive(Debug)]
pub(crate) struct Contract {
    pub(crate) ty: ContractType,
    pub(crate) mode: ContractMode,
    pub(crate) assertions: Vec<Expr>,
    pub(crate) streams: Vec<TokenStream>,
    pub(crate) old_assertions: Vec<Vec<codegen::OldExpr>>,
    pub(crate) desc: Option<String>,
}

impl Contract {
    pub(crate) fn from_toks(ty: ContractType, mode: ContractMode, toks: TokenStream) -> Self {
        let (assertions, streams, desc) = parse::parse_attributes(toks);
        let old_assertions = (0..assertions.len()).map(|_| Vec::new()).collect();

        Self {
            ty,
            mode,
            assertions,
            streams,
            old_assertions,
            desc,
        }
    }

    fn remove_true_assertions(&mut self) {
        let keep = self
            .assertions
            .iter()
            .map(|assertion| !expr_is_true_literal(assertion))
            .collect::<Vec<_>>();
        retain_marked(&mut self.assertions, &keep);
        retain_marked(&mut self.streams, &keep);
        retain_marked(&mut self.old_assertions, &keep);
    }
}

fn retain_marked<T>(items: &mut Vec<T>, keep: &[bool]) {
    let mut marks = keep.iter();
    items.retain(|_| *marks.next().expect("one mark for each item"));
}

/// A function that is annotated with contracts
#[derive(Debug)]
pub(crate) struct FuncWithContracts {
    pub(crate) contracts: Vec<Contract>,
    pub(crate) function: ItemFn,
}

impl FuncWithContracts {
    /// Create a `FuncWithContracts` value from the attribute-tokens of the
    /// first contract and a parsed version of the function.
    ///
    /// The initial contract is parsed from the tokens, others will be read from
    /// parsed function.
    pub(crate) fn new_with_initial_contract(
        mut func: ItemFn,
        cty: ContractType,
        cmode: ContractMode,
        ctoks: TokenStream,
    ) -> Self {
        // add in the first attribute
        let mut contracts: Vec<Contract> = {
            let initial_contract = Contract::from_toks(cty, cmode, ctoks);
            vec![initial_contract]
        };

        // find all other attributes

        let contract_attrs = func
            .attrs
            .iter()
            .filter_map(|attr| {
                let (ty, mode) = ContractType::from_attribute(attr)?;
                Some((ty, mode, attr))
            })
            .map(|(ty, mode, attr)| {
                // the tts on attributes contains the out parenthesis, so some
                // code might be mistakenly parsed as tuples, that's not good!
                //
                // this is a hack to get to the inner token stream.

                fn extract_first_arg_stream(attr: &syn::Attribute) -> TokenStream {
                    match &attr.meta {
                        syn::Meta::List(list) => list.tokens.clone(),
                        syn::Meta::Path(path) => path.to_token_stream(),
                        syn::Meta::NameValue(nv) => nv.value.to_token_stream(),
                    }
                }

                let toks = extract_first_arg_stream(attr);

                Contract::from_toks(ty, mode, toks)
            });

        contracts.extend(contract_attrs);

        // remove contract attributes
        {
            let attrs = std::mem::take(&mut func.attrs);

            let other_attrs = attrs
                .into_iter()
                .filter(|attr| ContractType::from_attribute(attr).is_none())
                .collect();

            func.attrs = other_attrs;
        }

        Self {
            function: func,
            contracts,
        }
    }

    /// Generates the resulting tokens including all contract-checks
    pub(crate) fn generate(mut self) -> TokenStream {
        let doc_attrs = doc::generate_attributes(&self.contracts);
        self.contracts
            .retain(|contract| contract.mode.final_mode() != ContractMode::Disabled);
        // A literal `true` states a decision. It has nothing to run.
        for contract in &mut self.contracts {
            contract.remove_true_assertions();
        }
        self.contracts
            .retain(|contract| !contract.assertions.is_empty());

        if self.contracts.is_empty() {
            self.function.attrs.extend(doc_attrs);
            return self.function.into_token_stream();
        }

        codegen::extract_old_calls(&mut self.contracts);

        codegen::generate(self, doc_attrs)
    }
}
