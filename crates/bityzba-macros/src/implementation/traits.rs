/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use bityzba_contract_syntax::{
    GenericArgumentStyle, generic_arguments, path_is_ident, reject_conditional_generics,
    reject_conditional_signature, unraw,
};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::{
    FnArg, ImplItem, ItemImpl, ItemTrait, Meta, Pat, Path, Token, TraitItem, TraitItemFn,
    parse::Parser, punctuated::Punctuated, spanned::Spanned,
};

const BUILTIN_ATTRIBUTES: &[&str] = &[
    "cfg",
    "cfg_attr",
    "test",
    "ignore",
    "should_panic",
    "derive",
    "automatically_derived",
    "macro_export",
    "macro_use",
    "proc_macro",
    "proc_macro_derive",
    "proc_macro_attribute",
    "allow",
    "expect",
    "warn",
    "deny",
    "forbid",
    "deprecated",
    "must_use",
    "diagnostic::on_unimplemented",
    "diagnostic::do_not_recommend",
    "link",
    "link_name",
    "link_ordinal",
    "no_link",
    "repr",
    "crate_type",
    "no_main",
    "export_name",
    "link_section",
    "no_mangle",
    "used",
    "crate_name",
    "inline",
    "cold",
    "naked",
    "no_builtins",
    "target_feature",
    "track_caller",
    "instruction_set",
    "doc",
    "no_std",
    "no_implicit_prelude",
    "path",
    "recursion_limit",
    "type_length_limit",
    "panic_handler",
    "global_allocator",
    "windows_subsystem",
    "feature",
    "non_exhaustive",
    "debugger_visualizer",
    "collapse_debuginfo",
];

#[derive(Default)]
struct AttributeShares {
    slot: Vec<syn::Attribute>,
    wrapper: Vec<syn::Attribute>,
}

impl AttributeShares {
    fn extend(&mut self, other: Self) {
        self.slot.extend(other.slot);
        self.wrapper.extend(other.wrapper);
    }
}

fn attribute_path_name(path: &Path) -> String {
    path.segments
        .iter()
        .map(|segment| unraw(&segment.ident).to_string())
        .collect::<Vec<_>>()
        .join("::")
}

fn split_meta(meta: &Meta) -> syn::Result<AttributeShares> {
    let mut shares = AttributeShares::default();
    let path = meta.path();
    if path_is_ident(path, "cfg") || path_is_ident(path, "doc") {
        let attr: syn::Attribute = syn::parse_quote!(#[#meta]);
        shares.slot.push(attr.clone());
        shares.wrapper.push(attr);
        return Ok(shares);
    }
    if path_is_ident(path, "cfg_attr") {
        let Meta::List(list) = meta else {
            return Err(syn::Error::new_spanned(meta, "expected cfg_attr arguments"));
        };
        let nested = Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())?;
        let predicate = nested.iter().next().cloned().ok_or_else(|| {
            syn::Error::new_spanned(meta, "cfg_attr requires a predicate and attributes")
        })?;
        let mut slot_metas = Vec::new();
        let mut wrapper_metas = Vec::new();
        for meta in nested.iter().skip(1) {
            let nested_shares = split_meta(&meta)?;
            slot_metas.extend(nested_shares.slot.into_iter().map(|attr| attr.meta));
            wrapper_metas.extend(nested_shares.wrapper.into_iter().map(|attr| attr.meta));
        }
        if !slot_metas.is_empty() {
            shares
                .slot
                .push(syn::parse_quote!(#[cfg_attr(#predicate, #(#slot_metas),*)]));
        }
        if !wrapper_metas.is_empty() {
            shares
                .wrapper
                .push(syn::parse_quote!(#[cfg_attr(#predicate, #(#wrapper_metas),*)]));
        }
        return Ok(shares);
    }

    let attr: syn::Attribute = syn::parse_quote!(#[#meta]);
    if BUILTIN_ATTRIBUTES.contains(&attribute_path_name(path).as_str()) {
        shares.slot.push(attr);
    } else {
        shares.wrapper.push(attr);
    }
    Ok(shares)
}

fn split_attributes(attrs: &[syn::Attribute]) -> syn::Result<AttributeShares> {
    let mut shares = AttributeShares::default();
    for attr in attrs {
        shares.extend(split_meta(&attr.meta)?);
    }
    Ok(shares)
}

fn reject_removed_options(attrs: &TokenStream) -> syn::Result<()> {
    if attrs.is_empty() {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            attrs,
            "`dispatch = ...` was removed; #[contract_trait] takes no arguments",
        ))
    }
}

fn private_trait_alias(item: &ItemTrait) -> syn::Result<TokenStream> {
    let trait_ident = &item.ident;
    let alias = format_ident!(
        "__bityzba_trait_{}",
        unraw(trait_ident),
        span = trait_ident.span()
    );
    let shares = split_attributes(&item.attrs)?;
    let cfg = shares
        .slot
        .into_iter()
        .chain(shares.wrapper)
        .filter(|attr| path_is_ident(attr.path(), "cfg") || path_is_ident(attr.path(), "cfg_attr"));
    Ok(quote! {
        #(#cfg)*
        #[doc(hidden)]
        #[allow(unused_imports)]
        use #trait_ident as #alias;
    })
}

/// Name used for the "re-routed" method.
fn contract_method_impl_ident(name: &Ident) -> Ident {
    format_ident!("__contracts_impl_{}", unraw(name))
}

/// Modifies a trait item in a way that it includes contracts.
pub(crate) fn contract_trait_item_trait(attrs: TokenStream, trait_: ItemTrait) -> TokenStream {
    expand_trait(attrs, trait_).unwrap_or_else(|error| error.to_compile_error())
}

fn expand_trait(attrs: TokenStream, mut trait_: ItemTrait) -> syn::Result<TokenStream> {
    reject_removed_options(&attrs)?;
    reject_conditional_generics(&trait_.generics)?;

    /// Just rename the method to have an internal, generated name.
    fn create_method_rename(
        method: &TraitItemFn,
        slot: &Ident,
        attrs: Vec<syn::Attribute>,
    ) -> TraitItemFn {
        let mut m = method.clone();

        let mut new_attrs = vec![];
        new_attrs.push(syn::parse_quote!(#[doc(hidden)]));
        new_attrs.push(syn::parse_quote!(#[doc = "This is an internal function that is not meant to be used directly!"]));
        new_attrs.push(syn::parse_quote!(#[doc = "See the documentation of the `#[contract_trait]` attribute."]));
        new_attrs.extend(attrs);

        m.attrs = new_attrs;
        m.sig.ident = slot.clone();
        m
    }

    /// Create a wrapper function which has a default implementation and
    /// includes contracts.
    ///
    /// This new function forwards the call to the actual implementation.
    fn create_method_wrapper(
        method: &TraitItemFn,
        slot: &Ident,
        attrs: Vec<syn::Attribute>,
        trait_path: &TokenStream,
    ) -> syn::Result<TraitItemFn> {
        struct ArgInfo {
            call_toks: proc_macro2::TokenStream,
        }

        // Calculate name and pattern tokens
        fn arg_pat_info(pat: &mut Pat, next_synthetic: &mut usize) -> syn::Result<ArgInfo> {
            match pat {
                Pat::Ident(ident) => {
                    if let Some((at_token, _)) = &ident.subpat {
                        return Err(syn::Error::new_spanned(
                            at_token,
                            "#[contract_trait] does not support `@` parameter patterns",
                        ));
                    }
                    let ident = ident.ident.clone();
                    *pat = syn::parse_quote!(#ident);
                    let toks = quote::quote! {
                        #ident
                    };
                    Ok(ArgInfo { call_toks: toks })
                }
                Pat::Wild(wild) => {
                    let index = *next_synthetic;
                    *next_synthetic += 1;
                    // Keep the generated name context, and point at the `_`.
                    let ident = syn::Ident::new(
                        &format!("__bityzba_contract_arg_{index}"),
                        Span::mixed_site().located_at(wild.underscore_token.span),
                    );
                    *pat = syn::parse_quote!(#ident @ _);
                    Ok(ArgInfo {
                        call_toks: quote::quote!(#ident),
                    })
                }
                Pat::Tuple(tup) => {
                    let infos = tup
                        .elems
                        .iter_mut()
                        .map(|elem| arg_pat_info(elem, next_synthetic))
                        .collect::<syn::Result<Vec<_>>>()?;

                    let toks = {
                        let mut toks = proc_macro2::TokenStream::new();

                        for info in infos {
                            toks.extend(info.call_toks);
                            toks.extend(quote::quote!(,));
                        }

                        toks
                    };

                    Ok(ArgInfo {
                        call_toks: quote::quote!((#toks)),
                    })
                }
                _ => Err(syn::Error::new_spanned(
                    pat,
                    "#[contract_trait] supports identifier, wildcard, and tuple parameter patterns",
                )),
            }
        }

        let mut m = method.clone();
        let mut next_synthetic = 0usize;

        let argument_data = m
            .sig
            .inputs
            .iter_mut()
            .map(|t: &mut FnArg| match t {
                FnArg::Receiver(_) => Ok(quote::quote!(self)),
                FnArg::Typed(p) => {
                    arg_pat_info(&mut p.pat, &mut next_synthetic).map(|info| info.call_toks)
                }
            })
            .collect::<syn::Result<Vec<_>>>()?;

        let arguments = {
            let mut toks = proc_macro2::TokenStream::new();

            for arg in argument_data {
                toks.extend(arg);
                toks.extend(quote::quote!(,));
            }

            toks
        };

        let body: TokenStream = {
            let generics = generic_arguments(&m.sig.generics, GenericArgumentStyle::MethodCall);
            let turbofish = (!generics.is_empty()).then(|| quote!(::<#(#generics),*>));
            let mut call = quote!(<Self as #trait_path>::#slot #turbofish (#arguments));
            if matches!(m.sig.safety, syn::Safety::Unsafe(_)) {
                call = quote!(unsafe { #call });
            }
            if m.sig.asyncness.is_some() {
                call = quote!(#call.await);
            }
            let mut block = proc_macro2::Group::new(proc_macro2::Delimiter::Brace, call);
            // Required methods use the source semicolon as their body span.
            let span = method.default.as_ref().map_or_else(
                || method.semi_token.expect("required trait method").span(),
                |block| block.brace_token.span.join(),
            );
            block.set_span(span);
            block.into_token_stream()
        };

        // The generated inline attribute stays last on the public method.
        let mut attrs = attrs;
        attrs.push(syn::parse_quote!(#[inline(always)]));

        m.attrs = attrs;

        {
            let block: syn::Block = syn::parse2(body).unwrap();
            m.default = Some(block);
            m.semi_token = None;
        }

        Ok(m)
    }

    let private_alias = private_trait_alias(&trait_)?;
    let trait_ident = &trait_.ident;
    let alias = format_ident!(
        "__bityzba_trait_{}",
        unraw(trait_ident),
        span = trait_ident.span()
    );
    let generics = generic_arguments(&trait_.generics, GenericArgumentStyle::TypePath);
    let generics = (!generics.is_empty()).then(|| quote!(<#(#generics),*>));
    let trait_path = quote!(#alias #generics);
    let methods = trait_.items.iter().filter_map(|item| match item {
        TraitItem::Fn(method) => Some(method),
        _ => None,
    });
    let mut wrappers = Vec::new();
    for method in methods {
        reject_conditional_signature(&method.sig)?;
        let slot = contract_method_impl_ident(&method.sig.ident);
        let shares = split_attributes(&method.attrs)?;
        wrappers.push(TraitItem::Fn(create_method_rename(
            method,
            &slot,
            shares.slot,
        )));
        wrappers.push(TraitItem::Fn(create_method_wrapper(
            method,
            &slot,
            shares.wrapper,
            &trait_path,
        )?));
    }

    trait_
        .items
        .retain(|item| !matches!(item, TraitItem::Fn(_)));
    trait_.items.extend(wrappers);

    Ok(quote!(#trait_ #private_alias))
}

/// Route each override to the hidden declaration for that method.
pub(crate) fn contract_trait_item_impl(attrs: TokenStream, mut impl_: ItemImpl) -> TokenStream {
    if let Err(error) = reject_removed_options(&attrs) {
        return error.to_compile_error();
    }

    for item in &mut impl_.items {
        match item {
            ImplItem::Fn(method) => {
                method.sig.ident = contract_method_impl_ident(&method.sig.ident);
            }
            ImplItem::Const(_) | ImplItem::Type(_) => {}
            other => {
                return syn::Error::new_spanned(
                    other,
                    "contract trait requires explicit impl members",
                )
                .to_compile_error();
            }
        }
    }
    impl_.into_token_stream()
}

#[cfg(test)]
mod tests {

    #[test]
    fn attributes_stay_on_trait_def() {
        // attributes on functions should apply to the outer "wrapping" function
        // only, the "internal" function should be hidden and be inlined.

        let code = syn::parse_quote! {
            trait Random {
                /// Test!
                #[aaa]
                #[ensures((min..max).contains(ret))]
                fn random_number(min: u8, max: u8) -> u8;
            }
        };

        let expected = quote::quote! {
            trait Random {
                #[doc(hidden)]
                #[doc = "This is an internal function that is not meant to be used directly!"]
                #[doc = "See the documentation of the `#[contract_trait]` attribute."]
                /// Test!
                fn __contracts_impl_random_number(min: u8, max: u8) -> u8;

                /// Test!
                #[aaa]
                #[ensures((min..max).contains(ret))]
                #[inline(always)]
                fn random_number(min: u8, max: u8) -> u8 {
                    <Self as __bityzba_trait_Random>::__contracts_impl_random_number(min, max,)
                }
            }
            #[doc(hidden)]
            #[allow(unused_imports)]
            use Random as __bityzba_trait_Random;
        };

        let generated = super::contract_trait_item_trait(Default::default(), code);

        assert_eq!(generated.to_string(), expected.to_string());
    }

    #[test]
    fn attributes_stay_on_trait_impl() {
        // attributes on functions should apply to the outer "wrapping" function
        // only, the "internal" function should be hidden and be inlined.

        let code = syn::parse_quote! {
            impl Random for AlwaysMin {
                /// docs for this function!
                #[no_panic]
                fn random_number(min: u8, max: u8) -> u8 {
                    min
                }
            }
        };

        let expected = quote::quote! {
            impl Random for AlwaysMin {
                /// docs for this function!
                #[no_panic]
                fn __contracts_impl_random_number(min: u8, max: u8) -> u8 {
                    min
                }
            }
        };

        let generated = super::contract_trait_item_impl(Default::default(), code);

        assert_eq!(generated.to_string(), expected.to_string());
    }

    #[test]
    fn unknown_attribute_macros_stay_on_the_public_method() {
        let code = syn::parse_quote! {
            trait Random {
                #[cold]
                #[allow(unused)]
                #[doc = "shared"]
                #[aaa]
                #[x::y::z(1)]
                fn random_number(&self) {}
            }
        };

        let expected = quote::quote! {
            trait Random {
                #[doc(hidden)]
                #[doc = "This is an internal function that is not meant to be used directly!"]
                #[doc = "See the documentation of the `#[contract_trait]` attribute."]
                #[cold]
                #[allow(unused)]
                #[doc = "shared"]
                fn __contracts_impl_random_number(&self) {}

                #[doc = "shared"]
                #[aaa]
                #[x::y::z(1)]
                #[inline(always)]
                fn random_number(&self) {
                    <Self as __bityzba_trait_Random>::__contracts_impl_random_number(self,)
                }
            }
            #[doc(hidden)]
            #[allow(unused_imports)]
            use Random as __bityzba_trait_Random;
        };

        let generated = super::contract_trait_item_trait(Default::default(), code);
        assert_eq!(generated.to_string(), expected.to_string());
    }

    #[test]
    fn cfg_attr_splits_by_builtin_attribute_name() {
        let code = syn::parse_quote! {
            trait Random {
                #[cfg_attr(p, allow(unused), aaa)]
                fn random_number(&self) {}
            }
        };

        let expected = quote::quote! {
            trait Random {
                #[doc(hidden)]
                #[doc = "This is an internal function that is not meant to be used directly!"]
                #[doc = "See the documentation of the `#[contract_trait]` attribute."]
                #[cfg_attr(p, allow(unused))]
                fn __contracts_impl_random_number(&self) {}

                #[cfg_attr(p, aaa)]
                #[inline(always)]
                fn random_number(&self) {
                    <Self as __bityzba_trait_Random>::__contracts_impl_random_number(self,)
                }
            }
            #[doc(hidden)]
            #[allow(unused_imports)]
            use Random as __bityzba_trait_Random;
        };

        let generated = super::contract_trait_item_trait(Default::default(), code);
        assert_eq!(generated.to_string(), expected.to_string());
    }

    #[test]
    fn impl_invariants_have_the_same_expansion_in_either_order() {
        let source = quote::quote! {
            impl Step for A {
                fn step(&mut self, x: u8) {
                    self.0 = x;
                }
            }
        };

        let invariant_first = super::contract_trait_item_impl(
            Default::default(),
            syn::parse2(crate::implementation::invariant::invariant(
                crate::implementation::ContractMode::Always,
                quote::quote!(self.0 < 5),
                source.clone(),
            ))
            .expect("impl after invariant expansion"),
        );
        let contract_trait_first = crate::implementation::invariant::invariant(
            crate::implementation::ContractMode::Always,
            quote::quote!(self.0 < 5),
            super::contract_trait_item_impl(
                Default::default(),
                syn::parse2(source).expect("source impl"),
            ),
        );

        assert_eq!(
            invariant_first.to_string(),
            contract_trait_first.to_string()
        );
    }

    #[test]
    fn wrappers_use_the_private_trait_alias() {
        let code = syn::parse_quote! {
            trait Mapper {
                fn map<Mapper>(&self, item: Mapper) -> Mapper {
                    item
                }
            }
        };

        let generated = super::contract_trait_item_trait(Default::default(), code).to_string();
        assert!(generated.contains("use Mapper as __bityzba_trait_Mapper"));
        assert!(generated.contains("< Self as __bityzba_trait_Mapper >"));
        assert!(!generated.contains("< Self as Mapper >"));
        assert!(!generated.contains("self :: Mapper"));
    }
}
