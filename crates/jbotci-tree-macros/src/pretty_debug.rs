//! Generate pretty Debug from the same fields used to define each model.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::{Data, DeriveInput, Fields, Generics, Ident, Index, Item, Variant, parse_quote};

use super::{enum_uses_data_patterns, enum_variant_payload_bindings, enum_variant_payload_pattern};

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
                enum_uses_data_patterns(&item.attrs),
            ))),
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
    // The unchecked type has the original fields. It generates the impl for
    // the validated type, so the wrapper's separate derive has no work to do.
    if input
        .attrs
        .iter()
        .any(|attr| attr.path().is_ident("bityzba_wrapper"))
    {
        return Ok(TokenStream::new());
    }
    let original = input
        .attrs
        .iter()
        .find(|attr| attr.path().is_ident("bityzba_data_for"))
        .map(|attr| attr.parse_args::<Ident>())
        .transpose()?;
    let ident = original.as_ref().unwrap_or(&input.ident);
    let uses_data = original.is_some() || enum_uses_data_patterns(&input.attrs);
    match input.data {
        Data::Struct(item) => Ok(struct_impl(ident, &input.generics, &item.fields, uses_data)),
        Data::Enum(item) => enum_impl(ident, &input.generics, item.variants.iter(), uses_data),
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
    let name = name.unraw().to_string();
    if let Fields::Named(fields) = fields {
        let names = fields.named.iter().map(|field| {
            field
                .ident
                .as_ref()
                .expect("named field")
                .unraw()
                .to_string()
        });
        quote! {
            __pretty_debug_out.record(#name, &[
                #(::bityzba::new!(::jbotci_tree::pretty_debug::NamedField {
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
