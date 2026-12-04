//! Generate pretty Debug from the same fields used to define each model.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, Generics, Ident, Index, Item, Variant, parse_quote};

use super::{enum_uses_data_patterns, enum_variant_payload_bindings, enum_variant_payload_pattern};

#[requires(true)]
#[ensures(true)]
pub(super) fn implementations(items: &[Item]) -> syn::Result<TokenStream> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(item) => Some(Ok(struct_impl(&item.ident, &item.generics, &item.fields))),
            Item::Enum(item) => Some(enum_impl(
                &item.ident,
                &item.generics,
                item.variants.iter(),
                enum_uses_data_patterns(&item.attrs),
            )),
            _ => None,
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn derive(input: DeriveInput) -> syn::Result<TokenStream> {
    match input.data {
        Data::Struct(item) => Ok(struct_impl(&input.ident, &input.generics, &item.fields)),
        Data::Enum(item) => enum_impl(
            &input.ident,
            &input.generics,
            item.variants.iter(),
            enum_uses_data_patterns(&input.attrs),
        ),
        Data::Union(item) => Err(syn::Error::new_spanned(
            item.union_token,
            "PrettyDebug supports structs and enums",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn struct_impl(ident: &Ident, generics: &Generics, fields: &Fields) -> TokenStream {
    let values = fields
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
    let body = format_fields(ident, fields, &values);
    implementation(ident, generics, body)
}

#[requires(true)]
#[ensures(true)]
fn enum_impl<'a>(
    ident: &Ident,
    generics: &Generics,
    variants: impl Iterator<Item = &'a Variant>,
    uses_data: bool,
) -> syn::Result<TokenStream> {
    let matched = if uses_data {
        quote!(self.as_data())
    } else {
        quote!(self)
    };
    let arms = variants
        .map(|variant| {
            let bindings = enum_variant_payload_bindings(&variant.fields);
            let pattern = enum_variant_payload_pattern(
                ident,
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
        ident,
        generics,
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
                #(::bityzba::new!(::jbotci_tree::pretty_debug::NamedField {
                    name: stringify!(#names),
                    value: #values,
                }),)*
            ])
        }
    } else {
        quote!(__pretty_debug_out.tuple(stringify!(#name), &[#(#values),*]))
    }
}

#[requires(true)]
#[ensures(true)]
fn implementation(name: &Ident, generics: &Generics, body: TokenStream) -> TokenStream {
    let mut generics = generics.clone();
    for param in generics.type_params_mut() {
        param
            .bounds
            .push(parse_quote!(::jbotci_tree::pretty_debug::PrettyDebug));
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    quote! {
        #[::bityzba::contract_trait]
        impl #impl_generics ::jbotci_tree::pretty_debug::PrettyDebug
            for #name #ty_generics #where_clause
        {
            fn fmt_pretty(
                &self,
                __pretty_debug_out: &mut ::jbotci_tree::pretty_debug::PrettyDebugWriter<'_>,
            ) -> ::std::fmt::Result {
                ::jbotci_tree::with_tree_stack(|| #body)
            }
        }
    }
}
