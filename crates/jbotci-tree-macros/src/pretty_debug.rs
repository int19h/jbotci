//! Generate pretty Debug from the same fields used to define each model.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Fields, Ident, Index, Item, ItemEnum, ItemStruct};

use super::{enum_uses_data_patterns, enum_variant_payload_bindings, enum_variant_payload_pattern};

#[requires(true)]
#[ensures(true)]
pub(super) fn implementations(items: &[Item]) -> syn::Result<TokenStream> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(item) => Some(Ok(struct_impl(item))),
            Item::Enum(item) => Some(enum_impl(item)),
            _ => None,
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn struct_impl(item: &ItemStruct) -> TokenStream {
    let values = item
        .fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            if let Some(field) = &field.ident {
                quote!(&self.#field)
            } else {
                let index = Index::from(index);
                quote!(&self.#index)
            }
        })
        .collect::<Vec<_>>();
    let body = format_fields(&item.ident, &item.fields, &values);
    implementation(&item.ident, body)
}

#[requires(true)]
#[ensures(true)]
fn enum_impl(item: &ItemEnum) -> syn::Result<TokenStream> {
    let uses_data = enum_uses_data_patterns(item);
    let matched = if uses_data {
        quote!(self.as_data())
    } else {
        quote!(self)
    };
    let arms = item
        .variants
        .iter()
        .map(|variant| {
            let bindings = enum_variant_payload_bindings(&variant.fields);
            let pattern = enum_variant_payload_pattern(
                &item.ident,
                &variant.ident,
                &variant.fields,
                uses_data,
                &bindings,
            )?;
            let values = bindings
                .iter()
                .map(|binding| quote!(#binding))
                .collect::<Vec<_>>();
            let format = format_fields(&variant.ident, &variant.fields, &values);
            Ok(quote!(#pattern => #format,))
        })
        .collect::<syn::Result<Vec<_>>>()?;
    Ok(implementation(
        &item.ident,
        quote!(match #matched { #(#arms)* }),
    ))
}

#[requires(values.len() == fields.len())]
#[ensures(true)]
fn format_fields(name: &Ident, fields: &Fields, values: &[TokenStream]) -> TokenStream {
    if let Fields::Named(fields) = fields {
        let names = fields.named.iter().map(|field| &field.ident);
        quote! {
            __pretty_debug_out.record(stringify!(#name), &[
                #(::jbotci_tree::pretty_debug::DebugField {
                    name: Some(stringify!(#names)),
                    value: #values,
                },)*
            ])
        }
    } else {
        quote!(__pretty_debug_out.tuple(stringify!(#name), &[#(#values),*]))
    }
}

#[requires(true)]
#[ensures(true)]
fn implementation(name: &Ident, body: TokenStream) -> TokenStream {
    quote! {
        #[::bityzba::contract_trait]
        impl ::jbotci_tree::pretty_debug::PrettyDebug for #name {
            fn fmt_pretty(
                &self,
                __pretty_debug_out: &mut ::jbotci_tree::pretty_debug::PrettyDebugWriter<'_>,
            ) -> ::std::fmt::Result {
                ::jbotci_tree::with_tree_stack(|| #body)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn recovered_free_modifiers() -> TokenStream {
    quote! {
        #[::bityzba::contract_trait]
        impl<T, F> ::jbotci_tree::pretty_debug::PrettyDebug for WithFreeModifiers<T, F>
        where
            T: ::jbotci_tree::pretty_debug::PrettyDebug,
            F: ::jbotci_tree::pretty_debug::PrettyDebug,
        {
            fn fmt_pretty(
                &self,
                out: &mut ::jbotci_tree::pretty_debug::PrettyDebugWriter<'_>,
            ) -> ::std::fmt::Result {
                out.record("WithFreeModifiers", &[
                    ::jbotci_tree::pretty_debug::DebugField {
                        name: Some("value"), value: &self.value,
                    },
                    ::jbotci_tree::pretty_debug::DebugField {
                        name: Some("free_modifiers"), value: &self.free_modifiers,
                    },
                ])
            }
        }
    }
}
