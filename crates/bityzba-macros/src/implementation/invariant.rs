/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{FnArg, ImplItem, ImplItemFn, Item, ItemFn, ItemImpl};

use crate::implementation::{ContractMode, ContractType, FuncWithContracts};

pub(crate) fn invariant(mode: ContractMode, attr: TokenStream, toks: TokenStream) -> TokenStream {
    let item = match syn::parse2::<Item>(toks.clone()) {
        Ok(item) => item,
        Err(error) => return error.to_compile_error(),
    };

    let name = mode.name().to_string() + "invariant";

    match item {
        Item::Fn(fn_) => invariant_fn(mode, attr, fn_),
        Item::Impl(impl_) => invariant_impl(mode, attr, impl_),
        Item::Struct(struct_) => crate::implementation::invariant_struct(mode, attr, struct_),
        Item::Enum(enum_) => crate::implementation::invariant_enum(mode, attr, enum_),
        other => syn::Error::new_spanned(
            other,
            format!("#[{name}] can only be applied to functions, impl blocks, structs, and enums"),
        )
        .to_compile_error(),
    }
}

fn invariant_fn(mode: ContractMode, attr: TokenStream, func: ItemFn) -> TokenStream {
    let ty = ContractType::Invariant;

    let f = FuncWithContracts::new_with_initial_contract(func, ty, mode, attr);

    f.generate()
}

/// Generate the token-stream for an `impl` block with a "global" invariant.
fn invariant_impl(
    mode: ContractMode,
    invariant: TokenStream,
    mut impl_def: ItemImpl,
) -> TokenStream {
    // all that is done is prefix all the function definitions with
    // the invariant attribute.
    // The following expansion of the attributes will then implement the
    // invariant just like it's done for functions.

    // The mode received is unreduced, so it can't be "Disabled" or "LogOnly"
    // but it can't hurt to deal with it anyway.
    let name = mode.name().to_string() + "invariant";

    let invariant_ident = syn::Ident::new(&name, proc_macro2::Span::call_site());

    fn method_uses_self(method: &ImplItemFn) -> bool {
        let inputs = &method.sig.inputs;

        if !inputs.is_empty() {
            matches!(inputs[0], FnArg::Receiver(_))
        } else {
            false
        }
    }

    for item in &mut impl_def.items {
        if let ImplItem::Fn(method) = item {
            // only implement invariants for methods that take `self`
            if !method_uses_self(method) {
                continue;
            }

            // The caller may not import the attribute by its bare name.
            let method_toks = quote::quote! {
                #[::bityzba::#invariant_ident(#invariant)]
                #method
            };

            let met: ImplItemFn = syn::parse_quote!(#method_toks);

            *method = met;
        }
    }

    impl_def.into_token_stream()
}
