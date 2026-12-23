/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use std::collections::{BTreeMap, BTreeSet};

use bityzba_contract_syntax::{
    GenericArgumentStyle, StandardDerive, generic_arguments, path_is_ident,
    reject_conditional_generics, standard_derive, unraw,
};
use proc_macro2::{Spacing, TokenStream, TokenTree};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::{
    Attribute, Expr, Fields, FieldsNamed, FieldsUnnamed, GenericParam, Generics, Ident, ItemEnum,
    ItemStruct, Path, Type, TypePath, Variant, Visibility, parse::Parser, spanned::Spanned, visit,
    visit::Visit,
};

use crate::implementation::{Contract, ContractMode, ContractType, names::FreshNames, parse};

pub(crate) fn invariant_struct(
    mode: ContractMode,
    attr: TokenStream,
    mut item: ItemStruct,
) -> TokenStream {
    let contracts = collect_type_invariants(mode, attr, &mut item.attrs);
    let option_errors = collect_type_option_errors(&mut item.attrs);
    if contracts_are_true_marker(&contracts) {
        return quote! {
            #(#option_errors)*
            #item
        };
    }

    if let Err(error) = reject_conditional_generics(&item.generics) {
        return error.to_compile_error();
    }

    match &item.fields {
        Fields::Named(fields) => {
            generate_struct(contracts, option_errors, item.clone(), fields.clone())
        }
        Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
            generate_tuple_newtype_struct(contracts, option_errors, item.clone(), fields.clone())
        }
        _ => syn::Error::new_spanned(
            item.ident,
            "type-level #[invariant] currently supports structs with named fields or a single unnamed newtype field",
        )
        .to_compile_error(),
    }
}

pub(crate) fn invariant_enum(
    mode: ContractMode,
    attr: TokenStream,
    mut item: ItemEnum,
) -> TokenStream {
    let contracts = collect_enum_type_invariants(mode, attr, &mut item.attrs);
    let option_errors = collect_type_option_errors(&mut item.attrs);
    if enum_contracts_are_true_marker(&contracts) {
        let shape = TypeShape::new(
            &item.ident,
            &item.vis,
            &item.generics,
            &item.attrs,
            item.to_token_stream(),
        );
        let contract_errors = &contracts.errors;
        let (_, variant_errors) = enum_variant_invariant_expression(
            &shape.data_ident,
            item.variants.iter(),
            &contracts.variant_arms,
        );
        if variant_errors.is_empty() {
            return quote! {
                #(#option_errors)*
                #(#contract_errors)*
                #item
            };
        }
        return quote! {
            #(#option_errors)*
            #(#contract_errors)*
            #(#variant_errors)*
            #item
        };
    }

    if let Err(error) = reject_conditional_generics(&item.generics) {
        return error.to_compile_error();
    }

    generate_enum(contracts, option_errors, item)
}

fn generate_struct(
    contracts: Vec<Contract>,
    option_errors: Vec<TokenStream>,
    item: ItemStruct,
    fields: FieldsNamed,
) -> TokenStream {
    let shape = TypeShape::new(
        &item.ident,
        &item.vis,
        &item.generics,
        &item.attrs,
        item.to_token_stream(),
    );
    let generics = &item.generics;
    let data_attrs = shape.data_attrs(item.attrs.clone());
    let data_ident = shape.data_ident.clone();
    let wrapper_ident = shape.wrapper_ident.clone();
    let wrapper_name = unraw(&wrapper_ident).to_string();
    let error_ident = shape.error_ident.clone();
    let mut names = shape.names.clone();
    let builder_ident = names.take("__BityzbaBuilder");
    let update_builder_ident = names.take("__BityzbaUpdate");
    let builder_unset_ident = names.take("__BityzbaUnset");
    let builder_set_ident = names.take("__BityzbaSet");
    let marker = names.take("__bityzba_state");
    let from_data = names.take("__bityzba_update");
    let build = names.take("__bityzba_build");
    let closure = names.take("__BityzbaClosure");
    let data_vis = shape.data_vis.clone();
    let wrapper_vis = shape.wrapper_vis.clone();
    let field_idents = fields
        .named
        .iter()
        .map(|field| field.ident.clone().expect("named field"))
        .collect::<Vec<_>>();
    let field_types = fields
        .named
        .iter()
        .map(|field| field.ty.clone())
        .collect::<Vec<_>>();
    let data_fields = fields.named.iter().collect::<Vec<_>>();
    let state_idents = field_idents
        .iter()
        .map(|_| names.take("__BityzbaState"))
        .collect::<Vec<_>>();
    let type_args = generic_arguments(generics, GenericArgumentStyle::TypePath);
    let all_unset_states = field_idents
        .iter()
        .map(|_| quote! { #builder_unset_ident })
        .collect::<Vec<_>>();
    let all_set_states = field_idents
        .iter()
        .map(|_| quote! { #builder_set_ident })
        .collect::<Vec<_>>();
    let full_builder_generics = generics_with_state_params(generics, &state_idents);
    let full_builder_where_clause = &full_builder_generics.where_clause;
    let all_unset_builder_ty = type_with_args(
        &builder_ident,
        type_args
            .iter()
            .cloned()
            .chain(all_unset_states.iter().cloned())
            .collect(),
    );
    let all_set_builder_ty = type_with_args(
        &builder_ident,
        type_args
            .iter()
            .cloned()
            .chain(all_set_states.iter().cloned())
            .collect(),
    );
    let setter_impls = field_idents
        .iter()
        .zip(field_types.iter())
        .enumerate()
        .map(|(index, (field_ident, field_type))| {
            let other_state_idents = state_idents
                .iter()
                .enumerate()
                .filter_map(|(state_index, state_ident)| {
                    (state_index != index).then_some(state_ident.clone())
                })
                .collect::<Vec<_>>();
            let other_field_idents = field_idents
                .iter()
                .enumerate()
                .filter_map(|(field_index, other_field_ident)| {
                    (field_index != index).then_some(other_field_ident.clone())
                })
                .collect::<Vec<_>>();
            let setter_generics = generics_with_state_params(generics, &other_state_idents);
            let (setter_impl_generics, _, setter_where_clause) = setter_generics.split_for_impl();
            let input_states = state_idents
                .iter()
                .enumerate()
                .map(|(state_index, state_ident)| {
                    if state_index == index {
                        quote! { #builder_unset_ident }
                    } else {
                        quote! { #state_ident }
                    }
                })
                .collect::<Vec<_>>();
            let output_states = state_idents
                .iter()
                .enumerate()
                .map(|(state_index, state_ident)| {
                    if state_index == index {
                        quote! { #builder_set_ident }
                    } else {
                        quote! { #state_ident }
                    }
                })
                .collect::<Vec<_>>();
            let input_ty = type_with_args(
                &builder_ident,
                type_args
                    .iter()
                    .cloned()
                    .chain(input_states.iter().cloned())
                    .collect(),
            );
            let output_ty = type_with_args(
                &builder_ident,
                type_args
                    .iter()
                    .cloned()
                    .chain(output_states.iter().cloned())
                    .collect(),
            );
            quote! {
                impl #setter_impl_generics #input_ty #setter_where_clause {
                    pub fn #field_ident(self, __bityzba_value: #field_type) -> #output_ty {
                        #builder_ident {
                            #field_ident: ::std::option::Option::Some(__bityzba_value),
                            #(
                                #other_field_idents: self.#other_field_idents,
                            )*
                            #marker: ::std::marker::PhantomData,
                        }
                    }
                }
            }
        })
        .collect::<Vec<_>>();
    let wrapper_attrs = shape.wrapper_attrs();
    let debug_impl = shape.struct_debug_impl(&field_idents, &field_types);
    let serialize_impl = shape.serialize_impl();
    let deserialize_impl = shape.deserialize_impl();
    let default_impl = shape.default_impl();
    let invariant_expr = struct_invariant_expression(&contracts, &data_ident, &field_idents);
    let invariant_docs = invariant_docs(&contracts);
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let ty_generics = type_generic_arguments(generics);

    // The wrapper represents the source type for the unused-item lint.
    let wrapper = quote_spanned! { item.span() =>
        #(#wrapper_attrs)*
        #wrapper_vis struct #wrapper_ident #generics (#data_ident #ty_generics) #where_clause;
    };

    quote! {
        #(#option_errors)*

        #(#data_attrs)*
        #data_vis struct #data_ident #generics #where_clause {
            #(#data_fields,)*
        }

        #wrapper

        #[derive(::core::fmt::Debug, ::core::clone::Clone, ::core::cmp::PartialEq, ::core::cmp::Eq)]
        #wrapper_vis struct #error_ident {
            message: ::std::string::String,
        }

        impl #error_ident {
            fn __bityzba_invariant_violation() -> Self {
                Self {
                    message: ::std::format!("type invariant violated for `{}`: {}", #wrapper_name, #invariant_docs),
                }
            }
        }

        impl ::std::fmt::Display for #error_ident {
            fn fmt(&self, __bityzba_f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                __bityzba_f.write_str(&self.message)
            }
        }

        impl ::std::error::Error for #error_ident {}

        const _: () = {
        #[doc(hidden)]
        #wrapper_vis struct #builder_unset_ident;

        #[doc(hidden)]
        #wrapper_vis struct #builder_set_ident;

        #[doc(hidden)]
        #wrapper_vis struct #builder_ident #full_builder_generics #full_builder_where_clause {
            #(#field_idents: ::std::option::Option<#field_types>,)*
            #marker: ::std::marker::PhantomData<(#(#state_idents,)*)>,
        }

        #(#setter_impls)*

        impl #impl_generics ::bityzba::__private::NamedConstructor for #wrapper_ident #ty_generics #where_clause {
            type Data = #data_ident #ty_generics;
            type Empty = #all_unset_builder_ty;
            type Full = #all_set_builder_ty;

            fn __bityzba_start() -> Self::Empty {
                #builder_ident {
                    #(#field_idents: ::std::option::Option::None,)*
                    #marker: ::std::marker::PhantomData,
                }
            }

            fn __bityzba_finish(__bityzba_builder: Self::Full) -> Self::Data {
                #data_ident {
                    #(
                        #field_idents: __bityzba_builder.#field_idents.expect("typestate builder guarantees every field is set"),
                    )*
                }
            }
        }

        #[doc(hidden)]
        #wrapper_vis struct #update_builder_ident #generics #where_clause {
            #(#field_idents: ::std::option::Option<#field_types>,)*
        }

        impl #impl_generics #update_builder_ident #ty_generics #where_clause {
            fn #from_data(__bityzba_data: #data_ident #ty_generics) -> Self {
                Self {
                    #(#field_idents: ::std::option::Option::Some(__bityzba_data.#field_idents),)*
                }
            }

            #(
                pub fn #field_idents(mut self, __bityzba_value: #field_types) -> Self {
                    self.#field_idents = ::std::option::Option::Some(__bityzba_value);
                    self
                }
            )*

            fn #build(self) -> #data_ident #ty_generics {
                #data_ident {
                    #(
                        #field_idents: self.#field_idents.expect("update builder starts with every field set"),
                    )*
                }
            }
        }

        impl #impl_generics #wrapper_ident #ty_generics #where_clause {
            pub fn with_data<#closure>(self, __bityzba_data: #closure) -> Self
            where
                #closure: ::std::ops::FnOnce(#update_builder_ident #ty_generics) -> #update_builder_ident #ty_generics,
            {
                Self::from_data(#update_builder_ident::#build(__bityzba_data(#update_builder_ident::#from_data(self.0))))
            }
        }
        };

        impl #impl_generics #wrapper_ident #ty_generics #where_clause {
            pub fn try_from_data(__bityzba_data: #data_ident #ty_generics) -> ::std::result::Result<Self, #error_ident> {
                let __bityzba_value = Self(__bityzba_data);
                if ::bityzba::__private::Invariant::__bityzba_holds(&__bityzba_value) {
                    ::std::result::Result::Ok(__bityzba_value)
                } else {
                    ::std::result::Result::Err(#error_ident::__bityzba_invariant_violation())
                }
            }

            pub fn from_data(__bityzba_data: #data_ident #ty_generics) -> Self {
                Self::try_from_data(__bityzba_data)
                    .expect("data value must satisfy type invariant")
            }

            pub fn as_data(&self) -> &#data_ident #ty_generics {
                &self.0
            }

            pub fn into_data(self) -> #data_ident #ty_generics {
                self.0
            }

        }

        impl #impl_generics ::bityzba::__private::Invariant for #wrapper_ident #ty_generics #where_clause {
            fn __bityzba_holds(&self) -> ::core::primitive::bool {
                {
                    #invariant_expr
                }
            }
        }

        impl #impl_generics ::std::convert::TryFrom<#data_ident #ty_generics> for #wrapper_ident #ty_generics #where_clause {
            type Error = #error_ident;

            fn try_from(__bityzba_data: #data_ident #ty_generics) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from_data(__bityzba_data)
            }
        }

        impl #impl_generics ::std::ops::Deref for #wrapper_ident #ty_generics #where_clause {
            type Target = #data_ident #ty_generics;

            fn deref(&self) -> &Self::Target {
                self.as_data()
            }
        }

        #debug_impl
        #serialize_impl
        #deserialize_impl
        #default_impl
    }
}

fn generate_tuple_newtype_struct(
    contracts: Vec<Contract>,
    option_errors: Vec<TokenStream>,
    item: ItemStruct,
    fields: FieldsUnnamed,
) -> TokenStream {
    let shape = TypeShape::new(
        &item.ident,
        &item.vis,
        &item.generics,
        &item.attrs,
        item.to_token_stream(),
    );
    let generics = &item.generics;
    let data_attrs = shape.data_attrs(item.attrs.clone());
    let data_ident = shape.data_ident.clone();
    let wrapper_ident = shape.wrapper_ident.clone();
    let wrapper_name = unraw(&wrapper_ident).to_string();
    let error_ident = shape.error_ident.clone();
    let data_vis = shape.data_vis.clone();
    let wrapper_vis = shape.wrapper_vis.clone();
    let data_field = fields
        .unnamed
        .first()
        .expect("caller checked single tuple field")
        .clone();
    let field_type = data_field.ty.clone();
    let closure = shape.names.clone().take("__BityzbaClosure");
    let wrapper_attrs = shape.wrapper_attrs();
    let debug_impl = shape.tuple_struct_debug_impl(&field_type);
    let serialize_impl = shape.serialize_impl();
    let deserialize_impl = shape.deserialize_impl();
    let default_impl = shape.default_impl();
    let invariant_expr = invariant_expression(&contracts, quote! { true });
    let invariant_docs = invariant_docs(&contracts);
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let ty_generics = type_generic_arguments(generics);

    // The wrapper represents the source type for the unused-item lint.
    let wrapper = quote_spanned! { item.span() =>
        #(#wrapper_attrs)*
        #wrapper_vis struct #wrapper_ident #generics (#data_ident #ty_generics) #where_clause;
    };

    quote! {
        #(#option_errors)*

        #(#data_attrs)*
        #data_vis struct #data_ident #generics (#data_field) #where_clause;

        #wrapper

        #[derive(::core::fmt::Debug, ::core::clone::Clone, ::core::cmp::PartialEq, ::core::cmp::Eq)]
        #wrapper_vis struct #error_ident {
            message: ::std::string::String,
        }

        impl #error_ident {
            fn __bityzba_invariant_violation() -> Self {
                Self {
                    message: ::std::format!("type invariant violated for `{}`: {}", #wrapper_name, #invariant_docs),
                }
            }
        }

        impl ::std::fmt::Display for #error_ident {
            fn fmt(&self, __bityzba_f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                __bityzba_f.write_str(&self.message)
            }
        }

        impl ::std::error::Error for #error_ident {}

        impl #impl_generics ::bityzba::__private::TupleConstructor for #wrapper_ident #ty_generics #where_clause {
            type Data = #data_ident #ty_generics;
            type Field = #field_type;

            fn __bityzba_field_data(__bityzba_value: Self::Field) -> Self::Data {
                #data_ident(__bityzba_value)
            }
        }

        impl #impl_generics #wrapper_ident #ty_generics #where_clause {
            pub fn try_from_data(__bityzba_data: #data_ident #ty_generics) -> ::std::result::Result<Self, #error_ident> {
                let __bityzba_value = Self(__bityzba_data);
                if ::bityzba::__private::Invariant::__bityzba_holds(&__bityzba_value) {
                    ::std::result::Result::Ok(__bityzba_value)
                } else {
                    ::std::result::Result::Err(#error_ident::__bityzba_invariant_violation())
                }
            }

            pub fn from_data(__bityzba_data: #data_ident #ty_generics) -> Self {
                Self::try_from_data(__bityzba_data)
                    .expect("data value must satisfy type invariant")
            }

            pub fn with_data<#closure>(self, __bityzba_data: #closure) -> Self
            where
                #closure: ::std::ops::FnOnce(#data_ident #ty_generics) -> #data_ident #ty_generics,
            {
                Self::from_data(__bityzba_data(self.0))
            }

            pub fn as_data(&self) -> &#data_ident #ty_generics {
                &self.0
            }

            pub fn into_data(self) -> #data_ident #ty_generics {
                self.0
            }

        }

        impl #impl_generics ::bityzba::__private::Invariant for #wrapper_ident #ty_generics #where_clause {
            fn __bityzba_holds(&self) -> ::core::primitive::bool {
                #invariant_expr
            }
        }

        impl #impl_generics ::std::convert::TryFrom<#data_ident #ty_generics> for #wrapper_ident #ty_generics #where_clause {
            type Error = #error_ident;

            fn try_from(__bityzba_data: #data_ident #ty_generics) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from_data(__bityzba_data)
            }
        }

        impl #impl_generics ::std::ops::Deref for #wrapper_ident #ty_generics #where_clause {
            type Target = #data_ident #ty_generics;

            fn deref(&self) -> &Self::Target {
                self.as_data()
            }
        }

        impl #impl_generics ::std::ops::Deref for #data_ident #ty_generics #where_clause {
            type Target = #field_type;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        #debug_impl
        #serialize_impl
        #deserialize_impl
        #default_impl
    }
}

fn generate_enum(
    contracts: EnumTypeInvariants,
    option_errors: Vec<TokenStream>,
    item: ItemEnum,
) -> TokenStream {
    let shape = TypeShape::new(
        &item.ident,
        &item.vis,
        &item.generics,
        &item.attrs,
        item.to_token_stream(),
    );
    let data_attrs = shape.data_attrs(item.attrs.clone());
    let data_ident = shape.data_ident.clone();
    let wrapper_ident = shape.wrapper_ident.clone();
    let wrapper_name = unraw(&wrapper_ident).to_string();
    let error_ident = shape.error_ident.clone();
    let data_vis = shape.data_vis.clone();
    let wrapper_vis = shape.wrapper_vis.clone();
    let source_span = item.span();
    let variants = item.variants;
    let wrapper_attrs = shape.wrapper_attrs();
    let debug_impl = shape.enum_debug_impl(variants.iter());
    let serialize_impl = shape.serialize_impl();
    let deserialize_impl = shape.deserialize_impl();
    let default_impl = shape.default_impl();
    let contract_errors = &contracts.errors;
    let (variant_invariant_expr, variant_errors) =
        enum_variant_invariant_expression(&data_ident, variants.iter(), &contracts.variant_arms);
    let invariant_expr = invariant_expression(&contracts.type_contracts, variant_invariant_expr);
    let invariant_docs = enum_invariant_docs(&contracts);
    let generics = &item.generics;
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let ty_generics = type_generic_arguments(generics);

    // The wrapper represents the source type for the unused-item lint.
    let wrapper = quote_spanned! { source_span =>
        #(#wrapper_attrs)*
        #wrapper_vis struct #wrapper_ident #generics (#data_ident #ty_generics) #where_clause;
    };

    quote! {
        #(#option_errors)*
        #(#contract_errors)*
        #(#variant_errors)*

        #(#data_attrs)*
        #data_vis enum #data_ident #generics #where_clause {
            #variants
        }

        #wrapper

        #[derive(::core::fmt::Debug, ::core::clone::Clone, ::core::cmp::PartialEq, ::core::cmp::Eq)]
        #wrapper_vis struct #error_ident {
            message: ::std::string::String,
        }

        impl #error_ident {
            fn __bityzba_invariant_violation() -> Self {
                Self {
                    message: ::std::format!("type invariant violated for `{}`: {}", #wrapper_name, #invariant_docs),
                }
            }
        }

        impl ::std::fmt::Display for #error_ident {
            fn fmt(&self, __bityzba_f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                __bityzba_f.write_str(&self.message)
            }
        }

        impl ::std::error::Error for #error_ident {}

        impl #impl_generics #wrapper_ident #ty_generics #where_clause {
            pub fn try_from_data(__bityzba_data: #data_ident #ty_generics) -> ::std::result::Result<Self, #error_ident> {
                let __bityzba_value = Self(__bityzba_data);
                if ::bityzba::__private::Invariant::__bityzba_holds(&__bityzba_value) {
                    ::std::result::Result::Ok(__bityzba_value)
                } else {
                    ::std::result::Result::Err(#error_ident::__bityzba_invariant_violation())
                }
            }

            pub fn from_data(__bityzba_data: #data_ident #ty_generics) -> Self {
                Self::try_from_data(__bityzba_data)
                    .expect("data value must satisfy type invariant")
            }

            pub fn as_data(&self) -> &#data_ident #ty_generics {
                &self.0
            }

            pub fn into_data(self) -> #data_ident #ty_generics {
                self.0
            }

        }

        impl #impl_generics ::bityzba::__private::Invariant for #wrapper_ident #ty_generics #where_clause {
            fn __bityzba_holds(&self) -> ::core::primitive::bool {
                #invariant_expr
            }
        }

        impl #impl_generics ::std::convert::TryFrom<#data_ident #ty_generics> for #wrapper_ident #ty_generics #where_clause {
            type Error = #error_ident;

            fn try_from(__bityzba_data: #data_ident #ty_generics) -> ::std::result::Result<Self, Self::Error> {
                Self::try_from_data(__bityzba_data)
            }
        }

        impl #impl_generics ::std::ops::Deref for #wrapper_ident #ty_generics #where_clause {
            type Target = #data_ident #ty_generics;

            fn deref(&self) -> &Self::Target {
                self.as_data()
            }
        }

        #debug_impl
        #serialize_impl
        #deserialize_impl
        #default_impl
    }
}

fn collect_type_option_errors(attrs: &mut Vec<Attribute>) -> Vec<TokenStream> {
    let mut errors = Vec::new();
    let mut retained = Vec::new();

    for attr in std::mem::take(attrs) {
        if path_is_ident(attr.path(), "bityzba") {
            if let Err(error) = attr.parse_nested_meta(|meta| {
                if path_is_ident(&meta.path, "no_new") {
                    Err(meta.error(
                        "`#[bityzba(no_new)]` is obsolete; bityzba no longer generates `Type::new`",
                    ))
                } else {
                    Err(meta.error("unsupported bityzba type option"))
                }
            }) {
                errors.push(error.to_compile_error());
            }
        } else {
            retained.push(attr);
        }
    }

    *attrs = retained;
    errors
}

fn collect_type_invariants(
    initial_mode: ContractMode,
    initial_attr: TokenStream,
    attrs: &mut Vec<Attribute>,
) -> Vec<Contract> {
    let mut contracts = vec![Contract::from_toks(
        ContractType::Invariant,
        initial_mode,
        initial_attr,
    )];

    let mut retained = Vec::new();
    for attr in std::mem::take(attrs) {
        if let Some((ContractType::Invariant, mode)) = ContractType::from_attribute(&attr) {
            if let syn::Meta::List(list) = &attr.meta {
                contracts.push(Contract::from_toks(
                    ContractType::Invariant,
                    mode,
                    list.tokens.clone(),
                ));
            }
        } else {
            retained.push(attr);
        }
    }
    *attrs = retained;
    contracts
}

fn collect_enum_type_invariants(
    initial_mode: ContractMode,
    initial_attr: TokenStream,
    attrs: &mut Vec<Attribute>,
) -> EnumTypeInvariants {
    let mut contracts = EnumTypeInvariants::default();
    collect_enum_type_invariant_tokens(initial_mode, initial_attr, &mut contracts);

    let mut retained = Vec::new();
    for attr in std::mem::take(attrs) {
        if let Some((ContractType::Invariant, mode)) = ContractType::from_attribute(&attr) {
            if let syn::Meta::List(list) = &attr.meta {
                collect_enum_type_invariant_tokens(mode, list.tokens.clone(), &mut contracts);
            }
        } else {
            retained.push(attr);
        }
    }
    *attrs = retained;
    contracts
}

fn collect_enum_type_invariant_tokens(
    mode: ContractMode,
    tokens: TokenStream,
    contracts: &mut EnumTypeInvariants,
) {
    let segments = parse::parse_attribute_segments(tokens.clone());
    if segments
        .iter()
        .any(|segment| parse_enum_variant_invariant(mode, segment.clone()).is_some())
    {
        let mut index = 0;
        while let Some(segment) = segments.get(index) {
            let segment = if segments
                .get(index + 1)
                .is_some_and(bityzba_contract_syntax::is_string_literal_segment)
            {
                let description = &segments[index + 1];
                index += 2;
                quote! { #segment, #description }
            } else {
                index += 1;
                segment.clone()
            };
            match parse_enum_variant_invariant(mode, segment.clone()) {
                Some(Ok(variant_arm)) => contracts.variant_arms.push(variant_arm),
                Some(Err(error)) => contracts.errors.push(error.to_compile_error()),
                None => contracts.type_contracts.push(Contract::from_toks(
                    ContractType::Invariant,
                    mode,
                    segment,
                )),
            }
        }
    } else {
        contracts
            .type_contracts
            .push(Contract::from_toks(ContractType::Invariant, mode, tokens));
    }
}

fn invariant_expression(contracts: &[Contract], extra_check: TokenStream) -> TokenStream {
    let checks = contracts
        .iter()
        .flat_map(|contract| {
            let mode = contract.mode.final_mode();
            contract.assertions.iter().map(move |expr| {
                if mode == ContractMode::Expensive {
                    quote! { (!::core::cfg!(feature = "expensive_contracts") || (#expr)) }
                } else if mode == ContractMode::Disabled {
                    quote! { true }
                } else {
                    quote! { (#expr) }
                }
            })
        })
        .collect::<Vec<_>>();
    quote! { true #(&& #checks)* && (#extra_check) }
}

fn predicate_is_projection(expr: &Expr) -> bool {
    fn contains_self(tokens: TokenStream) -> bool {
        let mut tokens = tokens.into_iter();
        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Ident(ident) if ident == "self" => {
                    let mut remaining = tokens.clone();
                    let followed_by_path_separator = matches!(
                        (remaining.next(), remaining.next()),
                        (Some(TokenTree::Punct(first)), Some(TokenTree::Punct(second)))
                            if first.as_char() == ':'
                                && first.spacing() == Spacing::Joint
                                && second.as_char() == ':'
                    );
                    if !followed_by_path_separator {
                        return true;
                    }
                }
                TokenTree::Group(group) => {
                    if contains_self(group.stream()) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    contains_self(expr.to_token_stream())
}

fn struct_invariant_expression(
    contracts: &[Contract],
    data_ident: &Ident,
    field_idents: &[Ident],
) -> TokenStream {
    let checks = contracts
        .iter()
        .flat_map(|contract| {
            let mode = contract.mode.final_mode();
            contract.assertions.iter().map(move |expr| {
                let check = if matches!(expr, Expr::Lit(_)) || predicate_is_projection(expr) {
                    quote!(#expr)
                } else {
                    quote!({
                        let #data_ident { #(#field_idents: #field_idents @ _,)* } = self.as_data();
                        let _ = (#(&#field_idents,)*);
                        (#expr)
                    })
                };
                if mode == ContractMode::Expensive {
                    quote! { (!::core::cfg!(feature = "expensive_contracts") || (#check)) }
                } else if mode == ContractMode::Disabled {
                    quote! { true }
                } else {
                    quote! { (#check) }
                }
            })
        })
        .collect::<Vec<_>>();
    quote! { true #(&& #checks)* }
}

fn invariant_docs(contracts: &[Contract]) -> String {
    contracts
        .iter()
        .flat_map(|contract| {
            let mut docs = contract
                .streams
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            if let Some(desc) = &contract.desc {
                docs.push(desc.clone());
            }
            docs
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn enum_invariant_docs(contracts: &EnumTypeInvariants) -> String {
    contracts
        .type_contracts
        .iter()
        .flat_map(|contract| {
            let mut docs = contract
                .streams
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            if let Some(desc) = &contract.desc {
                docs.push(desc.clone());
            }
            docs
        })
        .chain(
            contracts
                .variant_arms
                .iter()
                .map(|variant_arm| variant_arm.display.to_string()),
        )
        .collect::<Vec<_>>()
        .join(", ")
}

fn contracts_are_true_marker(contracts: &[Contract]) -> bool {
    contracts.iter().all(|contract| {
        !contract.assertions.is_empty()
            && contract
                .assertions
                .iter()
                .all(bityzba_contract_syntax::expr_is_true_literal)
    })
}

fn enum_contracts_are_true_marker(contracts: &EnumTypeInvariants) -> bool {
    contracts.errors.is_empty()
        && contracts_are_true_marker(&contracts.type_contracts)
        && contracts
            .variant_arms
            .iter()
            .all(|variant_arm| bityzba_contract_syntax::expr_is_true_literal(&variant_arm.expr))
}

fn enum_variant_invariant_expression<'a>(
    data_ident: &Ident,
    variants: impl Iterator<Item = &'a Variant>,
    variant_arms: &[EnumVariantInvariant],
) -> (TokenStream, Vec<TokenStream>) {
    let variants_by_name = variants
        .map(|variant| (unraw(&variant.ident).to_string(), variant))
        .collect::<BTreeMap<_, _>>();
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    let mut checks = Vec::new();

    for variant_arm in variant_arms {
        let variant_name = unraw(&variant_arm.variant_ident).to_string();
        if !seen.insert(variant_name.clone()) {
            errors.push(
                syn::Error::new_spanned(
                    &variant_arm.variant_ident,
                    format!("duplicate invariant for enum variant `{variant_name}`"),
                )
                .to_compile_error(),
            );
            continue;
        }

        let Some(variant) = variants_by_name.get(&variant_name) else {
            errors.push(
                syn::Error::new_spanned(
                    &variant_arm.variant_ident,
                    format!("unknown enum variant `{variant_name}` in invariant"),
                )
                .to_compile_error(),
            );
            continue;
        };

        let expr = &variant_arm.expr;
        let (pattern, use_bound_fields) =
            match enum_variant_invariant_pattern(data_ident, variant, variant_arm) {
                Ok(pattern) => pattern,
                Err(error) => {
                    errors.push(error.to_compile_error());
                    continue;
                }
            };
        let check = quote! {
            {
                match self.as_data() {
                    #pattern => {
                        #use_bound_fields
                        (#expr)
                    }
                    _ => true,
                }
            }
        };

        if variant_arm.mode.final_mode() == ContractMode::Expensive {
            checks.push(quote! { (!::core::cfg!(feature = "expensive_contracts") || (#check)) });
        } else if variant_arm.mode.final_mode() == ContractMode::Disabled {
            checks.push(quote! { true });
        } else {
            checks.push(quote! { (#check) });
        }
    }

    for (variant_name, variant) in &variants_by_name {
        // The whole arm is missing, so no attribute token exists to point at.
        // The variant in the declaration is the best location. The suggested
        // arm must compile as written: a tuple variant needs a tuple pattern.
        let variant_ident = &variant.ident;
        let suggested_pattern = match &variant.fields {
            Fields::Unit => continue,
            Fields::Named(_) => format!("{variant_ident}"),
            Fields::Unnamed(_) => format!("{variant_ident}(..)"),
        };
        if !seen.contains(variant_name) {
            errors.push(
                syn::Error::new_spanned(
                    &variant.ident,
                    format!(
                        "missing invariant for data-carrying enum variant `{variant_name}`; add `#[invariant(::{suggested_pattern} => true)]` if the variant data already expresses the invariant"
                    ),
                )
                .to_compile_error(),
            );
        }
    }

    (quote! { true #(&& #checks)* }, errors)
}

fn enum_variant_invariant_pattern(
    data_ident: &Ident,
    variant: &Variant,
    variant_arm: &EnumVariantInvariant,
) -> syn::Result<(TokenStream, TokenStream)> {
    let variant_ident = &variant.ident;
    let tail = &variant_arm.tail;
    let expr = &variant_arm.expr;
    // rustc reports a pattern that does not fit the variant (for example
    // E0532) at the span of the variant path. Place every token of that path
    // at the variant name in the attribute arm, so the error points at the arm
    // and not at the first `#[invariant]` attribute (the call site) or at the
    // declaration. `located_at` keeps each identifier's own hygiene, so name
    // resolution does not change.
    let arm_span = variant_arm.variant_ident.span();
    let mut path_data_ident = data_ident.clone();
    path_data_ident.set_span(data_ident.span().located_at(arm_span));
    let mut path_variant_ident = variant_ident.clone();
    path_variant_ident.set_span(variant_ident.span().located_at(arm_span));
    let variant_path = quote_spanned!(arm_span=> #path_data_ident::#path_variant_ident);
    if tail.is_empty() {
        return match &variant.fields {
            Fields::Named(_) if matches!(expr, Expr::Lit(_)) => {
                Ok((quote!(#variant_path { .. }), TokenStream::new()))
            }
            Fields::Named(fields) => {
                let field_idents = fields
                    .named
                    .iter()
                    .map(|field| field.ident.clone().expect("named field"))
                    .collect::<Vec<_>>();
                Ok((
                    // Force a binding even if an unqualified field name refers to
                    // an enclosing constant. Rust diagnoses illegal shadowing.
                    quote! { #variant_path { #(#field_idents: #field_idents @ _,)* } },
                    quote! { let _ = (#(&#field_idents,)*); },
                ))
            }
            // The pattern is missing from the attribute arm, so point at the
            // variant name in the arm, not at the valid declaration.
            Fields::Unnamed(_) => Err(syn::Error::new_spanned(
                &variant_arm.variant_ident,
                format!(
                    "tuple variant invariant requires an explicit tuple pattern, such as `::{variant_ident}(..)`"
                ),
            )),
            Fields::Unit => Ok((variant_path, quote! {})),
        };
    }

    let pattern_tokens = quote! { #variant_path #tail };
    syn::Pat::parse_single
        .parse2(pattern_tokens.clone())
        .map(|_| (pattern_tokens, quote! {}))
}

fn parse_enum_variant_invariant(
    mode: ContractMode,
    segment: TokenStream,
) -> Option<syn::Result<EnumVariantInvariant>> {
    let parsed = match bityzba_contract_syntax::parse_variant_invariant_segment(segment.clone())? {
        Ok(parsed) => parsed,
        Err(error) => return Some(Err(error)),
    };

    let (assertions, _, _) = parse::parse_attributes(parsed.expr);
    if assertions.len() != 1 {
        return Some(Err(syn::Error::new_spanned(
            segment,
            "enum variant invariant requires exactly one expression after `=>`",
        )));
    }

    Some(Ok(EnumVariantInvariant {
        mode,
        variant_ident: parsed.variant_ident,
        tail: parsed.tail,
        expr: assertions
            .into_iter()
            .next()
            .expect("length was checked above"),
        display: segment,
    }))
}

#[derive(Default)]
struct EnumTypeInvariants {
    type_contracts: Vec<Contract>,
    variant_arms: Vec<EnumVariantInvariant>,
    errors: Vec<TokenStream>,
}

struct EnumVariantInvariant {
    mode: ContractMode,
    variant_ident: Ident,
    tail: TokenStream,
    expr: Expr,
    display: TokenStream,
}

fn type_generic_arguments(generics: &Generics) -> TokenStream {
    let arguments = generic_arguments(generics, GenericArgumentStyle::TypePath);
    if arguments.is_empty() {
        TokenStream::new()
    } else {
        quote!(<#(#arguments),*>)
    }
}

fn generics_with_state_params(generics: &Generics, state_idents: &[Ident]) -> Generics {
    let mut generics = generics.clone();
    for param in &mut generics.params {
        match param {
            GenericParam::Type(param) => {
                param.default = None;
            }
            GenericParam::Const(param) => {
                param.default = None;
            }
            GenericParam::Lifetime(_) => {}
        }
    }
    for state_ident in state_idents {
        generics.params.push(syn::parse_quote!(#state_ident));
    }
    generics
}

fn type_with_args(ident: &Ident, args: Vec<TokenStream>) -> TokenStream {
    if args.is_empty() {
        quote! { #ident }
    } else {
        quote! { #ident < #(#args),* > }
    }
}

fn type_mentions_type_param(field_type: &Type, type_params: &BTreeSet<String>) -> bool {
    struct TypeParamVisitor<'params> {
        type_params: &'params BTreeSet<String>,
        found: bool,
    }

    impl<'ast> Visit<'ast> for TypeParamVisitor<'_> {
        fn visit_type_path(&mut self, type_path: &'ast TypePath) {
            if type_path.qself.is_none()
                && type_path.path.segments.first().is_some_and(|segment| {
                    self.type_params
                        .contains(&unraw(&segment.ident).to_string())
                })
            {
                self.found = true;
                return;
            }
            visit::visit_type_path(self, type_path);
        }
    }

    let mut visitor = TypeParamVisitor {
        type_params,
        found: false,
    };
    visitor.visit_type(field_type);
    visitor.found
}

struct TypeShape {
    wrapper_ident: Ident,
    data_ident: Ident,
    error_ident: Ident,
    names: FreshNames,
    wrapper_vis: Visibility,
    data_vis: Visibility,
    generics: Generics,
    derive_traits: Vec<Path>,
    derives_debug: bool,
    derives_serialize: bool,
    derives_deserialize: bool,
    derives_default: bool,
    wrapper_item_attrs: Vec<Attribute>,
}

impl TypeShape {
    fn new(
        ident: &Ident,
        vis: &Visibility,
        generics: &Generics,
        attrs: &[Attribute],
        source: TokenStream,
    ) -> Self {
        let mut derive_traits = Vec::new();
        let mut derives_debug = false;
        let mut derives_serialize = false;
        let mut derives_deserialize = false;
        let mut derives_default = false;
        let mut wrapper_item_attrs = Vec::new();

        for attr in attrs {
            // The wrapper keeps the caller's spelling of the type name, so it
            // also needs the caller's `allow`, for example for a lowercase enum.
            if path_is_ident(attr.path(), "doc") || path_is_ident(attr.path(), "allow") {
                wrapper_item_attrs.push(attr.clone());
            }
            if !path_is_ident(attr.path(), "derive") {
                continue;
            }
            let _ = attr.parse_nested_meta(|meta| {
                match standard_derive(&meta.path) {
                    Some(StandardDerive::Debug) => derives_debug = true,
                    Some(StandardDerive::Serialize) => derives_serialize = true,
                    Some(StandardDerive::Deserialize) => derives_deserialize = true,
                    Some(StandardDerive::Default) => derives_default = true,
                    None => derive_traits.push(meta.path),
                }
                Ok(())
            });
        }

        let name = unraw(ident);
        Self {
            wrapper_ident: ident.clone(),
            data_ident: format_ident!("{name}Data"),
            error_ident: format_ident!("{name}InvariantError"),
            names: FreshNames::new(source),
            wrapper_vis: vis.clone(),
            data_vis: vis.clone(),
            generics: generics.clone(),
            derive_traits,
            derives_debug,
            derives_serialize,
            derives_deserialize,
            derives_default,
            wrapper_item_attrs,
        }
    }

    fn wrapper_attrs(&self) -> Vec<Attribute> {
        let mut attrs = self.wrapper_item_attrs.clone();
        if !self.derive_traits.is_empty() {
            let traits = &self.derive_traits;
            attrs.push(syn::parse_quote!(#[derive(::bityzba::__TypeInvariant)]));
            attrs.push(syn::parse_quote!(#[bityzba_wrapper]));
            attrs.push(syn::parse_quote!(#[derive(#(#traits),*)]));
        }
        attrs
    }

    fn data_attrs(&self, mut attrs: Vec<Attribute>) -> Vec<Attribute> {
        if self.derive_traits.is_empty() {
            return attrs;
        }
        let wrapper = &self.wrapper_ident;
        let mut with_metadata = vec![
            syn::parse_quote!(#[derive(::bityzba::__TypeInvariant)]),
            syn::parse_quote!(#[bityzba_data_for(#wrapper)]),
        ];
        with_metadata.append(&mut attrs);
        with_metadata
    }

    fn struct_debug_impl(&self, field_idents: &[Ident], field_types: &[syn::Type]) -> TokenStream {
        if !self.derives_debug {
            return TokenStream::new();
        }
        let wrapper_ident = &self.wrapper_ident;
        let name = unraw(wrapper_ident).to_string();
        let field_names = field_idents.iter().map(|ident| unraw(ident).to_string());
        let mut generics = self.generics.clone();
        let ty_generics = type_generic_arguments(&self.generics);
        let where_clause = generics.make_where_clause();
        for field_type in self.generic_debug_bounds(field_types.iter()) {
            where_clause
                .predicates
                .push(syn::parse_quote!(#field_type: ::std::fmt::Debug));
        }
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        quote! {
            impl #impl_generics ::std::fmt::Debug for #wrapper_ident #ty_generics #where_clause {
                fn fmt(&self, __bityzba_formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                    let __bityzba_data = self.as_data();
                    let mut __bityzba_debug = __bityzba_formatter.debug_struct(#name);
                    #(
                        __bityzba_debug.field(#field_names, &__bityzba_data.#field_idents);
                    )*
                    __bityzba_debug.finish()
                }
            }
        }
    }

    fn tuple_struct_debug_impl(&self, field_type: &Type) -> TokenStream {
        if !self.derives_debug {
            return TokenStream::new();
        }
        let wrapper_ident = &self.wrapper_ident;
        let name = unraw(wrapper_ident).to_string();
        let mut generics = self.generics.clone();
        let ty_generics = type_generic_arguments(&self.generics);
        let where_clause = generics.make_where_clause();
        for field_type in self.generic_debug_bounds(std::iter::once(field_type)) {
            where_clause
                .predicates
                .push(syn::parse_quote!(#field_type: ::std::fmt::Debug));
        }
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        quote! {
            impl #impl_generics ::std::fmt::Debug for #wrapper_ident #ty_generics #where_clause {
                fn fmt(&self, __bityzba_formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                    __bityzba_formatter
                        .debug_tuple(#name)
                        .field(&self.as_data().0)
                        .finish()
                }
            }
        }
    }

    fn enum_debug_impl<'variant>(
        &self,
        variants: impl Iterator<Item = &'variant Variant>,
    ) -> TokenStream {
        if !self.derives_debug {
            return TokenStream::new();
        }
        let wrapper_ident = &self.wrapper_ident;
        let data_ident = &self.data_ident;
        let mut generics = self.generics.clone();
        let ty_generics = type_generic_arguments(&self.generics);
        let formatter = Ident::new("__bityzba_formatter", proc_macro2::Span::mixed_site());
        let debug = Ident::new("__bityzba_debug", proc_macro2::Span::mixed_site());
        let mut arms = Vec::new();
        let mut field_types = Vec::new();
        for variant in variants {
            let variant_ident = &variant.ident;
            let variant_name = unraw(variant_ident).to_string();
            match &variant.fields {
                Fields::Unit => {
                    arms.push(quote! {
                        #data_ident::#variant_ident => #formatter.write_str(#variant_name)
                    });
                }
                Fields::Unnamed(fields) => {
                    let binding_idents = (0..fields.unnamed.len())
                        .map(|index| format_ident!("__bityzba_debug_field_{index}"))
                        .collect::<Vec<_>>();
                    field_types.extend(fields.unnamed.iter().map(|field| field.ty.clone()));
                    arms.push(quote! {
                        #data_ident::#variant_ident(#(#binding_idents,)*) => {
                            let mut #debug = #formatter.debug_tuple(#variant_name);
                            #(
                                #debug.field(#binding_idents);
                            )*
                            #debug.finish()
                        }
                    });
                }
                Fields::Named(fields) => {
                    let field_idents = fields
                        .named
                        .iter()
                        .map(|field| field.ident.clone().expect("named field"))
                        .collect::<Vec<_>>();
                    let bindings = (0..field_idents.len())
                        .map(|index| format_ident!("__bityzba_debug_field_{index}"))
                        .collect::<Vec<_>>();
                    let field_names = field_idents.iter().map(|ident| unraw(ident).to_string());
                    field_types.extend(fields.named.iter().map(|field| field.ty.clone()));
                    arms.push(quote! {
                        #data_ident::#variant_ident { #(#field_idents: #bindings,)* } => {
                            let mut #debug = #formatter.debug_struct(#variant_name);
                            #(
                                #debug.field(#field_names, #bindings);
                            )*
                            #debug.finish()
                        }
                    });
                }
            }
        }
        let where_clause = generics.make_where_clause();
        for field_type in self.generic_debug_bounds(field_types.iter()) {
            where_clause
                .predicates
                .push(syn::parse_quote!(#field_type: ::std::fmt::Debug));
        }
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        quote! {
            impl #impl_generics ::std::fmt::Debug for #wrapper_ident #ty_generics #where_clause {
                fn fmt(&self, #formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                    match self.as_data() {
                        #(#arms,)*
                    }
                }
            }
        }
    }

    fn generic_debug_bounds<'ty>(&self, field_types: impl Iterator<Item = &'ty Type>) -> Vec<Type> {
        let type_params = self
            .generics
            .params
            .iter()
            .filter_map(|param| match param {
                GenericParam::Type(param) => Some(unraw(&param.ident).to_string()),
                GenericParam::Lifetime(_) | GenericParam::Const(_) => None,
            })
            .collect::<BTreeSet<_>>();
        field_types
            .filter(|field_type| type_mentions_type_param(field_type, &type_params))
            .cloned()
            .collect()
    }

    fn serialize_impl(&self) -> TokenStream {
        if !self.derives_serialize {
            return TokenStream::new();
        }
        let wrapper_ident = &self.wrapper_ident;
        let data_ident = &self.data_ident;
        let mut generics = self.generics.clone();
        let ty_generics = type_generic_arguments(&self.generics);
        generics
            .make_where_clause()
            .predicates
            .push(syn::parse_quote!(#data_ident #ty_generics: ::serde::Serialize));
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        let serializer = self.names.clone().take("__BityzbaSerializer");
        quote! {
            impl #impl_generics ::serde::Serialize for #wrapper_ident #ty_generics #where_clause
            {
                fn serialize<#serializer>(&self, __bityzba_serializer: #serializer) -> ::std::result::Result<#serializer::Ok, #serializer::Error>
                where
                    #serializer: ::serde::Serializer,
                {
                    ::serde::Serialize::serialize(self.as_data(), __bityzba_serializer)
                }
            }
        }
    }

    fn deserialize_impl(&self) -> TokenStream {
        if !self.derives_deserialize {
            return TokenStream::new();
        }
        let wrapper_ident = &self.wrapper_ident;
        let data_ident = &self.data_ident;
        let mut impl_generics_source = self.generics.clone();
        let mut names = self.names.clone();
        let lifetime_name = names.take("__bityzba_de");
        let lifetime = syn::Lifetime::new(&format!("'{lifetime_name}"), lifetime_name.span());
        let deserializer = names.take("__BityzbaDeserializer");
        impl_generics_source
            .params
            .insert(0, syn::parse_quote!(#lifetime));
        let ty_generics = type_generic_arguments(&self.generics);
        impl_generics_source
            .make_where_clause()
            .predicates
            .push(syn::parse_quote!(#data_ident #ty_generics: ::serde::Deserialize<#lifetime>));
        let (impl_generics, _, where_clause) = impl_generics_source.split_for_impl();
        quote! {
            impl #impl_generics ::serde::Deserialize<#lifetime> for #wrapper_ident #ty_generics #where_clause
            {
                fn deserialize<#deserializer>(__bityzba_deserializer: #deserializer) -> ::std::result::Result<Self, #deserializer::Error>
                where
                    #deserializer: ::serde::Deserializer<#lifetime>,
                {
                    let __bityzba_data = <#data_ident #ty_generics as ::serde::Deserialize<#lifetime>>::deserialize(__bityzba_deserializer)?;
                    Self::try_from_data(__bityzba_data).map_err(::serde::de::Error::custom)
                }
            }
        }
    }

    fn default_impl(&self) -> TokenStream {
        if !self.derives_default {
            return TokenStream::new();
        }
        let wrapper_ident = &self.wrapper_ident;
        let data_ident = &self.data_ident;
        let mut generics = self.generics.clone();
        let ty_generics = type_generic_arguments(&self.generics);
        generics
            .make_where_clause()
            .predicates
            .push(syn::parse_quote!(#data_ident #ty_generics: ::std::default::Default));
        let (impl_generics, _, where_clause) = generics.split_for_impl();
        quote! {
            impl #impl_generics ::std::default::Default for #wrapper_ident #ty_generics #where_clause
            {
                fn default() -> Self {
                    Self::try_from_data(<#data_ident #ty_generics as ::std::default::Default>::default())
                        .expect("default data value must satisfy type invariant")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn self_search_accepts_only_projection_tokens() {
        assert!(predicate_is_projection(&parse_quote!(self.gate)));
        assert!(predicate_is_projection(&parse_quote!(
            self.values.iter().all(|value| *value > self.gate)
        )));
        assert!(predicate_is_projection(&parse_quote!({
            let value = 1;
            self.gate > value
        })));
        assert!(predicate_is_projection(&parse_quote!(matches!(
            self.state,
            1 | 2
        ))));
        assert!(!predicate_is_projection(&parse_quote!(Self)));
        assert!(!predicate_is_projection(&parse_quote!(myself)));
        assert!(predicate_is_projection(&parse_quote!(
            positive!(self: gate)
        )));
        assert!(predicate_is_projection(&parse_quote!(positive!(
            self, gate
        ))));
        assert!(!predicate_is_projection(&parse_quote!(self::MAX)));
        assert!(!predicate_is_projection(&parse_quote!("self")));
    }

    #[test]
    fn projection_predicates_emit_no_field_aliases() {
        let initial = quote!(self.values.iter().all(|value| *value > self.gate));
        let item = parse_quote! {
            #[invariant({ let value = 1; self.gate > value })]
            #[invariant(match self.state { value => value > 0 })]
            #[invariant(if let Some(value) = self.optional { value > 0 } else { false })]
            #[invariant(self.values.iter().all(|value| {
                for inner in &self.values {
                    if *inner == 0 {
                        return false;
                    }
                }
                true
            }))]
            struct S {
                gate: u8,
                values: Vec<u8>,
                value: u8,
                state: u8,
                optional: Option<u8>,
            }
        };

        let generated = invariant_struct(ContractMode::Always, initial, item).to_string();
        assert!(!generated.contains("@ _"), "{generated}");
    }
}
