//! Stack-guarded `Clone`, `PartialEq`, `Eq`, `Debug`, and `Serialize` for tree
//! nodes.
//!
//! A derived impl walks each child on the native stack. One `with_tree_stack`
//! frame at this node lets the child impl grow before the frame runs out.
//! `Deserialize` stays derived and is decoded through `serde_stacker`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{
    Attribute, Fields, Ident, Item, ItemEnum, ItemStruct, Path, Token, punctuated::Punctuated,
};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
struct SelectedTraits {
    clone: bool,
    partial_eq: bool,
    eq: bool,
    debug: bool,
    serialize: bool,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn emit_guarded_traits(items: &[Item], force_all: bool) -> syn::Result<TokenStream> {
    let mut impls = TokenStream::new();
    for item in items {
        impls.extend(emit_item(item, force_all)?);
    }
    Ok(impls)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn strip_guarded_derives(item: &mut Item) {
    let attrs = match item {
        Item::Struct(item) => &mut item.attrs,
        Item::Enum(item) => &mut item.attrs,
        _ => return,
    };
    let mut kept = Vec::new();
    for attr in std::mem::take(attrs) {
        if let Some(stripped) = strip_derive_attr(&attr) {
            kept.push(stripped);
        }
    }
    *attrs = kept;
}

#[requires(true)]
#[ensures(true)]
fn emit_item(item: &Item, force_all: bool) -> syn::Result<TokenStream> {
    match item {
        Item::Struct(item) => emit_struct(item, force_all),
        Item::Enum(item) => emit_enum(item, force_all),
        _ => Ok(TokenStream::new()),
    }
}

#[requires(true)]
#[ensures(true)]
fn reject_serde_attrs(attrs: &[Attribute]) -> syn::Result<()> {
    for attr in attrs {
        if attr.path().is_ident("serde") {
            return Err(syn::Error::new_spanned(
                attr,
                "tree_model! guarded Serialize does not support #[serde(...)] attributes; implement serde manually instead",
            ));
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn reject_field_serde_attrs(fields: &Fields) -> syn::Result<()> {
    for field in fields {
        reject_serde_attrs(&field.attrs)?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn emit_struct(item: &ItemStruct, force_all: bool) -> syn::Result<TokenStream> {
    let selected = selected_traits(&item.attrs, force_all);
    if !selected.any() {
        return Ok(TokenStream::new());
    }
    if selected.serialize {
        reject_serde_attrs(&item.attrs)?;
        reject_field_serde_attrs(&item.fields)?;
    }
    let ident = &item.ident;
    let uses_data = super::item_needs_new_macro(&Item::Struct(item.clone()));
    let data_ident = format_ident!("{}Data", ident);
    let mut impls = TokenStream::new();
    if uses_data {
        if selected.clone {
            let data_body = struct_clone_body(&data_ident, &item.fields);
            impls.extend(clone_impl(&data_ident, &data_body));
            impls.extend(wrapper_clone_impl(ident));
        }
        if selected.partial_eq {
            let data_body = struct_eq_body(&item.fields);
            impls.extend(partial_eq_impl(&data_ident, &data_body));
            impls.extend(wrapper_partial_eq_impl(ident));
        }
        if selected.eq {
            impls.extend(eq_impl(&data_ident));
            impls.extend(eq_impl(ident));
        }
        if selected.debug {
            let data_body = struct_debug_body(&data_ident, &item.fields, false);
            impls.extend(debug_impl(&data_ident, &data_body));
            let wrapper_body = struct_debug_body(ident, &item.fields, true);
            impls.extend(debug_impl(ident, &wrapper_body));
        }
        if selected.serialize {
            let data_body = struct_serialize_body(&data_ident, &item.fields);
            impls.extend(serialize_impl(&data_ident, &data_body));
            impls.extend(wrapper_serialize_impl(ident));
        }
    } else {
        if selected.clone {
            let body = struct_clone_body(ident, &item.fields);
            impls.extend(clone_impl(ident, &body));
        }
        if selected.partial_eq {
            let body = struct_eq_body(&item.fields);
            impls.extend(partial_eq_impl(ident, &body));
        }
        if selected.eq {
            impls.extend(eq_impl(ident));
        }
        if selected.debug {
            let body = struct_debug_body(ident, &item.fields, false);
            impls.extend(debug_impl(ident, &body));
        }
        if selected.serialize {
            let body = struct_serialize_body(ident, &item.fields);
            impls.extend(serialize_impl(ident, &body));
        }
    }
    Ok(impls)
}

#[requires(true)]
#[ensures(true)]
fn emit_enum(item: &ItemEnum, force_all: bool) -> syn::Result<TokenStream> {
    let selected = selected_traits(&item.attrs, force_all);
    if !selected.any() {
        return Ok(TokenStream::new());
    }
    if selected.serialize {
        reject_serde_attrs(&item.attrs)?;
        for variant in &item.variants {
            reject_serde_attrs(&variant.attrs)?;
            reject_field_serde_attrs(&variant.fields)?;
        }
    }
    let ident = &item.ident;
    let uses_data = super::enum_uses_data_patterns(item);
    let data_ident = format_ident!("{}Data", ident);
    let mut impls = TokenStream::new();
    if uses_data {
        if selected.clone {
            let data_body = enum_clone_body(&data_ident, item);
            impls.extend(clone_impl(&data_ident, &data_body));
            impls.extend(wrapper_clone_impl(ident));
        }
        if selected.partial_eq {
            let data_body = enum_eq_body(&data_ident, item);
            impls.extend(partial_eq_impl(&data_ident, &data_body));
            impls.extend(wrapper_partial_eq_impl(ident));
        }
        if selected.eq {
            impls.extend(eq_impl(&data_ident));
            impls.extend(eq_impl(ident));
        }
        if selected.debug {
            let data_body = enum_debug_body(&data_ident, item);
            impls.extend(debug_impl(&data_ident, &data_body));
            impls.extend(wrapper_debug_impl(ident));
        }
        if selected.serialize {
            let data_body = enum_serialize_body(&data_ident, item);
            impls.extend(serialize_impl(&data_ident, &data_body));
            impls.extend(wrapper_serialize_impl(ident));
        }
    } else {
        if selected.clone {
            let body = enum_clone_body(ident, item);
            impls.extend(clone_impl(ident, &body));
        }
        if selected.partial_eq {
            let body = enum_eq_body(ident, item);
            impls.extend(partial_eq_impl(ident, &body));
        }
        if selected.eq {
            impls.extend(eq_impl(ident));
        }
        if selected.debug {
            let body = enum_debug_body(ident, item);
            impls.extend(debug_impl(ident, &body));
        }
        if selected.serialize {
            let body = enum_serialize_body(ident, item);
            impls.extend(serialize_impl(ident, &body));
        }
    }
    Ok(impls)
}

#[requires(true)]
#[ensures(true)]
fn selected_traits(attrs: &[Attribute], force_all: bool) -> SelectedTraits {
    let serialize = derives_trait(attrs, "Serialize");
    if force_all {
        return SelectedTraits {
            clone: true,
            partial_eq: true,
            eq: true,
            debug: true,
            serialize,
        };
    }
    let eq = derives_trait(attrs, "Eq");
    SelectedTraits {
        clone: derives_trait(attrs, "Clone"),
        partial_eq: derives_trait(attrs, "PartialEq") || eq,
        eq,
        debug: derives_trait(attrs, "Debug"),
        serialize,
    }
}

impl SelectedTraits {
    #[requires(true)]
    #[ensures(true)]
    fn any(self) -> bool {
        self.clone || self.partial_eq || self.eq || self.debug || self.serialize
    }
}

#[requires(true)]
#[ensures(true)]
fn derives_trait(attrs: &[Attribute], trait_name: &str) -> bool {
    attrs.iter().any(|attr| {
        derive_paths(attr)
            .is_some_and(|paths| paths.iter().any(|path| path_is_trait(path, trait_name)))
    })
}

#[requires(true)]
#[ensures(true)]
fn derive_paths(attr: &Attribute) -> Option<Vec<Path>> {
    if !attr.path().is_ident("derive") {
        return None;
    }
    attr.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
        .ok()
        .map(|paths| paths.into_iter().collect())
}

#[requires(!trait_name.is_empty())]
#[ensures(true)]
fn path_is_trait(path: &Path, trait_name: &str) -> bool {
    path.segments
        .last()
        .is_some_and(|segment| segment.ident == trait_name)
}

#[requires(true)]
#[ensures(true)]
fn strip_derive_attr(attr: &Attribute) -> Option<Attribute> {
    let Some(paths) = derive_paths(attr) else {
        return Some(attr.clone());
    };
    let kept: Vec<_> = paths
        .into_iter()
        .filter(|path| {
            !path_is_trait(path, "Clone")
                && !path_is_trait(path, "Debug")
                && !path_is_trait(path, "Eq")
                && !path_is_trait(path, "PartialEq")
                && !path_is_trait(path, "Serialize")
        })
        .collect();
    if kept.is_empty() {
        return None;
    }
    Some(syn::parse_quote!(#[derive(#(#kept),*)]))
}

#[requires(true)]
#[ensures(true)]
fn clone_impl(ident: &Ident, body: &TokenStream) -> TokenStream {
    quote! {
        impl ::core::clone::Clone for #ident {
            fn clone(&self) -> Self {
                ::jbotci_tree::with_tree_stack(|| #body)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn wrapper_clone_impl(ident: &Ident) -> TokenStream {
    quote! {
        impl ::core::clone::Clone for #ident {
            fn clone(&self) -> Self {
                Self(::core::clone::Clone::clone(&self.0))
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn partial_eq_impl(ident: &Ident, body: &TokenStream) -> TokenStream {
    quote! {
        impl ::core::cmp::PartialEq for #ident {
            fn eq(&self, other: &Self) -> bool {
                ::jbotci_tree::with_tree_stack(|| #body)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn wrapper_partial_eq_impl(ident: &Ident) -> TokenStream {
    quote! {
        impl ::core::cmp::PartialEq for #ident {
            fn eq(&self, other: &Self) -> bool {
                ::core::cmp::PartialEq::eq(self.as_data(), other.as_data())
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn eq_impl(ident: &Ident) -> TokenStream {
    quote! {
        impl ::core::cmp::Eq for #ident {}
    }
}

#[requires(true)]
#[ensures(true)]
fn debug_impl(ident: &Ident, body: &TokenStream) -> TokenStream {
    quote! {
        impl ::core::fmt::Debug for #ident {
            fn fmt(&self, formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::jbotci_tree::with_tree_stack(|| #body)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn wrapper_debug_impl(ident: &Ident) -> TokenStream {
    quote! {
        impl ::core::fmt::Debug for #ident {
            fn fmt(&self, formatter: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::fmt::Debug::fmt(self.as_data(), formatter)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn struct_clone_body(ident: &Ident, fields: &Fields) -> TokenStream {
    match fields {
        Fields::Unit => quote!(#ident),
        Fields::Unnamed(unnamed) if unnamed.unnamed.is_empty() => quote!(#ident()),
        Fields::Unnamed(unnamed) => {
            let clones = unnamed.unnamed.iter().enumerate().map(|(index, _)| {
                let index = syn::Index::from(index);
                quote!(self.#index.clone())
            });
            quote!(#ident(#(#clones),*))
        }
        Fields::Named(named) => {
            let clones = named.named.iter().map(|field| {
                let name = field.ident.as_ref().expect("named field");
                quote!(#name: self.#name.clone())
            });
            quote!(#ident { #(#clones,)* })
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn struct_eq_body(fields: &Fields) -> TokenStream {
    let comparisons = match fields {
        Fields::Unit => Vec::new(),
        Fields::Unnamed(unnamed) if unnamed.unnamed.is_empty() => Vec::new(),
        Fields::Unnamed(unnamed) => unnamed
            .unnamed
            .iter()
            .enumerate()
            .map(|(index, _)| {
                let index = syn::Index::from(index);
                quote!(self.#index == other.#index)
            })
            .collect(),
        Fields::Named(named) => named
            .named
            .iter()
            .map(|field| {
                let name = field.ident.as_ref().expect("named field");
                quote!(self.#name == other.#name)
            })
            .collect(),
    };
    and_chain(comparisons)
}

#[requires(true)]
#[ensures(true)]
fn struct_debug_body(ident: &Ident, fields: &Fields, uses_data: bool) -> TokenStream {
    match fields {
        Fields::Unit => quote!(formatter.write_str(::core::stringify!(#ident))),
        Fields::Unnamed(unnamed) if unnamed.unnamed.is_empty() => {
            quote!(formatter.debug_tuple(::core::stringify!(#ident)).finish())
        }
        Fields::Unnamed(unnamed) => {
            let fields = unnamed.unnamed.iter().enumerate().map(|(index, _)| {
                let index = syn::Index::from(index);
                if uses_data {
                    quote!(.field(&__data.#index))
                } else {
                    quote!(.field(&self.#index))
                }
            });
            if uses_data {
                quote! {
                    {
                        let __data = self.as_data();
                        formatter.debug_tuple(::core::stringify!(#ident)) #(#fields)* .finish()
                    }
                }
            } else {
                quote!(formatter.debug_tuple(::core::stringify!(#ident)) #(#fields)* .finish())
            }
        }
        Fields::Named(named) if named.named.is_empty() => {
            quote!(formatter.debug_struct(::core::stringify!(#ident)).finish())
        }
        Fields::Named(named) => {
            let fields = named.named.iter().map(|field| {
                let name = field.ident.as_ref().expect("named field");
                let label = name.to_string();
                if uses_data {
                    quote!(.field(#label, &__data.#name))
                } else {
                    quote!(.field(#label, &self.#name))
                }
            });
            if uses_data {
                quote! {
                    {
                        let __data = self.as_data();
                        formatter.debug_struct(::core::stringify!(#ident)) #(#fields)* .finish()
                    }
                }
            } else {
                quote!(formatter.debug_struct(::core::stringify!(#ident)) #(#fields)* .finish())
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn enum_clone_body(ident: &Ident, item: &ItemEnum) -> TokenStream {
    if item.variants.is_empty() {
        return quote!(match *self {});
    }
    let arms = item
        .variants
        .iter()
        .map(|variant| enum_clone_arm(ident, variant));
    quote!(match self { #(#arms,)* })
}

#[requires(true)]
#[ensures(true)]
fn enum_clone_arm(ident: &Ident, variant: &syn::Variant) -> TokenStream {
    let variant_ident = &variant.ident;
    match &variant.fields {
        Fields::Unit => quote!(#ident::#variant_ident => #ident::#variant_ident),
        Fields::Unnamed(fields) => {
            let binds: Vec<_> = (0..fields.unnamed.len())
                .map(|index| format_ident!("__field_{index}"))
                .collect();
            let clones = binds.iter().map(|bind| quote!(#bind.clone()));
            quote!(#ident::#variant_ident(#(#binds),*) => #ident::#variant_ident(#(#clones),*))
        }
        Fields::Named(fields) => {
            let names: Vec<_> = fields
                .named
                .iter()
                .map(|field| field.ident.clone().expect("named field"))
                .collect();
            let pats = names.iter().map(|name| quote!(#name));
            let clones = names.iter().map(|name| quote!(#name: #name.clone()));
            quote!(#ident::#variant_ident { #(#pats,)* } => #ident::#variant_ident { #(#clones,)* })
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn enum_eq_body(ident: &Ident, item: &ItemEnum) -> TokenStream {
    if item.variants.is_empty() {
        return quote!(match *self {});
    }
    let arms = item
        .variants
        .iter()
        .map(|variant| enum_eq_arm(ident, variant));
    let wildcard = (item.variants.len() > 1).then(|| quote!(_ => false));
    quote!(match (self, other) { #(#arms,)* #wildcard })
}

#[requires(true)]
#[ensures(true)]
fn enum_eq_arm(pattern_ty: &Ident, variant: &syn::Variant) -> TokenStream {
    let variant_ident = &variant.ident;
    match &variant.fields {
        Fields::Unit => {
            quote! {
                (#pattern_ty::#variant_ident, #pattern_ty::#variant_ident) => true
            }
        }
        Fields::Unnamed(fields) => {
            let left: Vec<_> = (0..fields.unnamed.len())
                .map(|index| format_ident!("__left_{index}"))
                .collect();
            let right: Vec<_> = (0..fields.unnamed.len())
                .map(|index| format_ident!("__right_{index}"))
                .collect();
            let comparisons = left
                .iter()
                .zip(&right)
                .map(|(left, right)| quote!(#left == #right))
                .collect();
            let body = and_chain(comparisons);
            quote! {
                (
                    #pattern_ty::#variant_ident(#(#left),*),
                    #pattern_ty::#variant_ident(#(#right),*),
                ) => #body
            }
        }
        Fields::Named(fields) => {
            let names: Vec<_> = fields
                .named
                .iter()
                .map(|field| field.ident.clone().expect("named field"))
                .collect();
            let left_pats = names.iter().map(|name| {
                let bind = format_ident!("__left_{name}");
                quote!(#name: #bind)
            });
            let right_pats = names.iter().map(|name| {
                let bind = format_ident!("__right_{name}");
                quote!(#name: #bind)
            });
            let comparisons = names
                .iter()
                .map(|name| {
                    let left = format_ident!("__left_{name}");
                    let right = format_ident!("__right_{name}");
                    quote!(#left == #right)
                })
                .collect();
            let body = and_chain(comparisons);
            quote! {
                (
                    #pattern_ty::#variant_ident { #(#left_pats,)* },
                    #pattern_ty::#variant_ident { #(#right_pats,)* },
                ) => #body
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn enum_debug_body(ident: &Ident, item: &ItemEnum) -> TokenStream {
    if item.variants.is_empty() {
        return quote!(match *self {});
    }
    let arms = item
        .variants
        .iter()
        .map(|variant| enum_debug_arm(ident, variant));
    quote!(match self { #(#arms,)* })
}

#[requires(true)]
#[ensures(true)]
fn enum_debug_arm(pattern_ty: &Ident, variant: &syn::Variant) -> TokenStream {
    let variant_ident = &variant.ident;
    // Derived Debug and the bityzba wrapper both print the variant name alone.
    let label = quote!(::core::stringify!(#variant_ident));
    match &variant.fields {
        Fields::Unit => {
            quote!(#pattern_ty::#variant_ident => formatter.write_str(#label))
        }
        Fields::Unnamed(fields) => {
            let binds: Vec<_> = (0..fields.unnamed.len())
                .map(|index| format_ident!("__field_{index}"))
                .collect();
            let debug_fields = binds.iter().map(|bind| quote!(.field(#bind)));
            quote! {
                #pattern_ty::#variant_ident(#(#binds),*) => {
                    formatter.debug_tuple(#label) #(#debug_fields)* .finish()
                }
            }
        }
        Fields::Named(fields) => {
            let names: Vec<_> = fields
                .named
                .iter()
                .map(|field| field.ident.clone().expect("named field"))
                .collect();
            let pats = names.iter().map(|name| quote!(#name));
            let debug_fields = names.iter().map(|name| {
                let label = name.to_string();
                quote!(.field(#label, #name))
            });
            quote! {
                #pattern_ty::#variant_ident { #(#pats,)* } => {
                    formatter.debug_struct(#label) #(#debug_fields)* .finish()
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn and_chain(parts: Vec<TokenStream>) -> TokenStream {
    let mut parts = parts.into_iter();
    let Some(first) = parts.next() else {
        return quote!(true);
    };
    parts.fold(first, |left, right| quote!((#left) && (#right)))
}

#[requires(true)]
#[ensures(true)]
fn serialize_impl(ident: &Ident, body: &TokenStream) -> TokenStream {
    quote! {
        impl ::serde::Serialize for #ident {
            fn serialize<__S: ::serde::Serializer>(
                &self,
                serializer: __S,
            ) -> ::core::result::Result<__S::Ok, __S::Error> {
                ::jbotci_tree::with_tree_stack(|| #body)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn wrapper_serialize_impl(ident: &Ident) -> TokenStream {
    quote! {
        impl ::serde::Serialize for #ident {
            fn serialize<__S: ::serde::Serializer>(
                &self,
                serializer: __S,
            ) -> ::core::result::Result<__S::Ok, __S::Error> {
                ::serde::Serialize::serialize(self.as_data(), serializer)
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn struct_serialize_body(ident: &Ident, fields: &Fields) -> TokenStream {
    let type_name = ident.to_string();
    match fields {
        Fields::Unit => {
            quote!(::serde::Serializer::serialize_unit_struct(serializer, #type_name))
        }
        Fields::Unnamed(unnamed) if unnamed.unnamed.is_empty() => quote! {
            {
                let __state = ::serde::Serializer::serialize_tuple_struct(serializer, #type_name, 0)?;
                ::serde::ser::SerializeTupleStruct::end(__state)
            }
        },
        Fields::Unnamed(unnamed) if unnamed.unnamed.len() == 1 => quote! {
            ::serde::Serializer::serialize_newtype_struct(serializer, #type_name, &self.0)
        },
        Fields::Unnamed(unnamed) => {
            let len = unnamed.unnamed.len();
            let writes = (0..len).map(|index| {
                let index = syn::Index::from(index);
                quote!(::serde::ser::SerializeTupleStruct::serialize_field(&mut __state, &self.#index)?;)
            });
            quote! {
                {
                    let mut __state = ::serde::Serializer::serialize_tuple_struct(serializer, #type_name, #len)?;
                    #(#writes)*
                    ::serde::ser::SerializeTupleStruct::end(__state)
                }
            }
        }
        Fields::Named(named) if named.named.is_empty() => quote! {
            {
                let __state = ::serde::Serializer::serialize_struct(serializer, #type_name, 0)?;
                ::serde::ser::SerializeStruct::end(__state)
            }
        },
        Fields::Named(named) => {
            let len = named.named.len();
            let writes = named.named.iter().map(|field| {
                let name = field.ident.as_ref().expect("named field");
                let label = name.to_string();
                quote!(::serde::ser::SerializeStruct::serialize_field(&mut __state, #label, &self.#name)?;)
            });
            quote! {
                {
                    let mut __state = ::serde::Serializer::serialize_struct(serializer, #type_name, #len)?;
                    #(#writes)*
                    ::serde::ser::SerializeStruct::end(__state)
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn enum_serialize_body(ident: &Ident, item: &ItemEnum) -> TokenStream {
    if item.variants.is_empty() {
        return quote!(match *self {});
    }
    let enum_name = ident.to_string();
    let arms = item
        .variants
        .iter()
        .enumerate()
        .map(|(variant_index, variant)| {
            let variant_index = u32::try_from(variant_index).expect("variant count fits in u32");
            let variant_ident = &variant.ident;
            let variant_name = variant_ident.to_string();
            match &variant.fields {
                Fields::Unit => quote! {
                    #ident::#variant_ident => ::serde::Serializer::serialize_unit_variant(
                        serializer,
                        #enum_name,
                        #variant_index,
                        #variant_name,
                    )
                },
                Fields::Unnamed(fields) if fields.unnamed.is_empty() => quote! {
                    #ident::#variant_ident() => {
                        let __state = ::serde::Serializer::serialize_tuple_variant(
                            serializer,
                            #enum_name,
                            #variant_index,
                            #variant_name,
                            0,
                        )?;
                        ::serde::ser::SerializeTupleVariant::end(__state)
                    }
                },
                Fields::Unnamed(fields) if fields.unnamed.len() == 1 => quote! {
                    #ident::#variant_ident(__field_0) => ::serde::Serializer::serialize_newtype_variant(
                        serializer,
                        #enum_name,
                        #variant_index,
                        #variant_name,
                        __field_0,
                    )
                },
                Fields::Unnamed(fields) => {
                    let len = fields.unnamed.len();
                    let binds: Vec<_> = (0..len)
                        .map(|index| format_ident!("__field_{index}"))
                        .collect();
                    let writes = binds.iter().map(|bind| {
                        quote!(::serde::ser::SerializeTupleVariant::serialize_field(&mut __state, #bind)?;)
                    });
                    quote! {
                        #ident::#variant_ident(#(#binds),*) => {
                            let mut __state = ::serde::Serializer::serialize_tuple_variant(
                                serializer,
                                #enum_name,
                                #variant_index,
                                #variant_name,
                                #len,
                            )?;
                            #(#writes)*
                            ::serde::ser::SerializeTupleVariant::end(__state)
                        }
                    }
                }
                Fields::Named(fields) if fields.named.is_empty() => quote! {
                    #ident::#variant_ident {} => {
                        let __state = ::serde::Serializer::serialize_struct_variant(
                            serializer,
                            #enum_name,
                            #variant_index,
                            #variant_name,
                            0,
                        )?;
                        ::serde::ser::SerializeStructVariant::end(__state)
                    }
                },
                Fields::Named(fields) => {
                    let len = fields.named.len();
                    let names: Vec<_> = fields
                        .named
                        .iter()
                        .map(|field| field.ident.clone().expect("named field"))
                        .collect();
                    let writes = names.iter().map(|name| {
                        let label = name.to_string();
                        quote!(::serde::ser::SerializeStructVariant::serialize_field(&mut __state, #label, #name)?;)
                    });
                    quote! {
                        #ident::#variant_ident { #(#names,)* } => {
                            let mut __state = ::serde::Serializer::serialize_struct_variant(
                                serializer,
                                #enum_name,
                                #variant_index,
                                #variant_name,
                                #len,
                            )?;
                            #(#writes)*
                            ::serde::ser::SerializeStructVariant::end(__state)
                        }
                    }
                }
            }
        });
    quote!(match self { #(#arms,)* })
}
