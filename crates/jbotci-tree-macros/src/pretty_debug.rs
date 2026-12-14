//! Generate pretty Debug from the same fields used to define each model.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use bityzba_contract_syntax::{GenericArgumentStyle, generic_arguments, path_is_ident, unraw};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, Generics, Ident, Index, Item, Variant, parse_quote};

use super::{data_pattern_ident, enum_variant_payload_pattern, uses_data_wrapper};

#[requires(true)]
#[ensures(true)]
pub(super) fn implementations(items: &[Item]) -> syn::Result<TokenStream> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Struct(item) => Some(Ok(struct_impl(
                &item.ident,
                &item.generics,
                &item.fields,
                uses_data_wrapper(&item.attrs),
            ))),
            Item::Enum(item) => Some(Ok(enum_impl(
                &item.ident,
                &item.generics,
                item.variants.iter(),
                &data_pattern_ident(&item.ident, uses_data_wrapper(&item.attrs)),
                uses_data_wrapper(&item.attrs),
            ))),
            _ => None,
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn derive(input: DeriveInput) -> syn::Result<TokenStream> {
    // The unchecked type has the original fields. It generates the impl for
    // the validated type, so the wrapper's separate derive has no work to do.
    if input
        .attrs
        .iter()
        .any(|attr| path_is_ident(attr.path(), "bityzba_wrapper"))
    {
        return Ok(TokenStream::new());
    }
    let original = input
        .attrs
        .iter()
        .find(|attr| path_is_ident(attr.path(), "bityzba_data_for"))
        .map(|attr| attr.parse_args::<Ident>())
        .transpose()?;
    let ident = original.as_ref().unwrap_or(&input.ident);
    let uses_data = original.is_some() || uses_data_wrapper(&input.attrs);
    match input.data {
        Data::Struct(item) => Ok(struct_impl(ident, &input.generics, &item.fields, uses_data)),
        Data::Enum(item) => {
            let pattern_ident = if original.is_some() {
                input.ident.clone()
            } else {
                data_pattern_ident(ident, uses_data)
            };
            Ok(enum_impl(
                ident,
                &input.generics,
                item.variants.iter(),
                &pattern_ident,
                uses_data,
            ))
        }
        Data::Union(item) => Err(syn::Error::new_spanned(
            item.union_token,
            "PrettyDebug supports structs and enums",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn struct_impl(
    ident: &Ident,
    generics: &Generics,
    fields: &Fields,
    uses_data: bool,
) -> TokenStream {
    let value = if uses_data {
        quote!(self.as_data())
    } else {
        quote!(self)
    };
    let values = fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            if let Some(field) = &field.ident {
                quote!(&#value.#field)
            } else {
                let index = Index::from(index);
                quote!(&#value.#index)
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
    pattern_ident: &Ident,
    uses_data: bool,
) -> TokenStream {
    let matched = if uses_data {
        quote!(self.as_data())
    } else {
        quote!(self)
    };
    let arms = variants
        .map(|variant| {
            let bindings = (0..variant.fields.len())
                .map(|index| quote::format_ident!("__bityzba_pretty_field_{index}"))
                .collect::<Vec<_>>();
            let pattern = enum_variant_payload_pattern(
                pattern_ident,
                &variant.ident,
                &variant.fields,
                &bindings,
            );
            let values = bindings
                .iter()
                .map(|binding| quote!(#binding))
                .collect::<Vec<_>>();
            let format = format_fields(&variant.ident, &variant.fields, &values);
            quote!(#pattern => #format,)
        })
        .collect::<Vec<_>>();
    implementation(ident, generics, quote!(match #matched { #(#arms)* }))
}

#[requires(values.len() == fields.len())]
#[ensures(true)]
fn format_fields(name: &Ident, fields: &Fields, values: &[TokenStream]) -> TokenStream {
    let name = unraw(name).to_string();
    if let Fields::Named(fields) = fields {
        let names = fields
            .named
            .iter()
            .map(|field| unraw(field.ident.as_ref().expect("named field")).to_string());
        quote! {
            __pretty_debug_out.record(#name, &[
                #(::bityzba::new!(struct ::jbotci_tree::pretty_debug::NamedField {
                    name: #names,
                    value: #values,
                }),)*
            ])
        }
    } else {
        quote!(__pretty_debug_out.tuple(#name, &[#(#values),*]))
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
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let ty_generics = generic_arguments(&generics, GenericArgumentStyle::TypePath);
    let ty_generics = (!ty_generics.is_empty()).then(|| quote!(<#(#ty_generics),*>));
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
