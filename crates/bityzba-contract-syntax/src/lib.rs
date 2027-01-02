/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

mod exits;

pub use exits::{
    HiddenExit, KnownMacro, construction_path_names, hidden_exits, known_macro, visible_exit_in,
    visit_evaluated_arguments,
};

use proc_macro2::{Delimiter, Group, Spacing, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::{Attribute, Expr, ExprLit, FnArg, GenericParam, Generics, Ident, Lit, Signature};

/// Get the name for comparison, display, or use as part of a generated name.
pub fn unraw(ident: &Ident) -> Ident {
    ident.unraw()
}

/// Compare a single-segment path with an identifier name.
pub fn path_is_ident(path: &syn::Path, name: &str) -> bool {
    path.get_ident().is_some_and(|ident| unraw(ident) == name)
}

/// Derive paths for which bityzba supplies the wrapper implementation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StandardDerive {
    Debug,
    Default,
    Serialize,
    Deserialize,
}

/// Recognize only bare names and the documented standard paths.
pub fn standard_derive(path: &syn::Path) -> Option<StandardDerive> {
    use StandardDerive::{Debug, Default, Deserialize, Serialize};
    use syn::PathArguments::None as NoArguments;

    let mut segments = path.segments.iter();
    let first = segments.next()?;
    let second = segments.next();
    let third = segments.next();

    if segments.next().is_some()
        || path
            .segments
            .iter()
            .any(|segment| !matches!(segment.arguments, NoArguments))
    {
        return None;
    }

    let first = unraw(&first.ident);
    let second = second.map(|segment| unraw(&segment.ident));
    let third = third.map(|segment| unraw(&segment.ident));

    match (second, third) {
        (None, None) if path.leading_colon.is_none() => match first.to_string().as_str() {
            "Debug" => Some(Debug),
            "Default" => Some(Default),
            "Serialize" => Some(Serialize),
            "Deserialize" => Some(Deserialize),
            _ => None,
        },
        (Some(module), Some(name)) if first == "core" || first == "std" => {
            match (module.to_string().as_str(), name.to_string().as_str()) {
                ("fmt", "Debug") => Some(Debug),
                ("default", "Default") => Some(Default),
                _ => None,
            }
        }
        (Some(name), None) if first == "serde" || first == "serde_derive" => {
            match name.to_string().as_str() {
                "Serialize" => Some(Serialize),
                "Deserialize" => Some(Deserialize),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Select the generic arguments that a generated path needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GenericArgumentStyle {
    /// Keep every declared lifetime on a type path.
    TypePath,
    /// Let a function or method call infer its declared lifetimes.
    MethodCall,
}

/// Emit generic arguments without changing their parameter kinds.
pub fn generic_arguments(generics: &Generics, style: GenericArgumentStyle) -> Vec<TokenStream> {
    generics
        .params
        .iter()
        .filter_map(|param| match param {
            GenericParam::Lifetime(param) if style == GenericArgumentStyle::TypePath => {
                Some(param.lifetime.to_token_stream())
            }
            GenericParam::Lifetime(_) => None,
            GenericParam::Type(param) => Some(param.ident.to_token_stream()),
            GenericParam::Const(param) => {
                let ident = &param.ident;
                Some(quote!({ #ident }))
            }
        })
        .collect()
}

fn reject_conditional_parameter(attrs: &[Attribute], name: &str) -> syn::Result<()> {
    if let Some(attr) = attrs
        .iter()
        .find(|attr| path_is_ident(attr.path(), "cfg") || path_is_ident(attr.path(), "cfg_attr"))
    {
        return Err(syn::Error::new_spanned(
            attr,
            format!("bityzba does not support conditional parameters on this item: `{name}`"),
        ));
    }
    Ok(())
}

/// Reject generic parameters whose conditions can change generated forwarding lists.
pub fn reject_conditional_generics(generics: &Generics) -> syn::Result<()> {
    for param in &generics.params {
        let name = match param {
            GenericParam::Lifetime(param) => param.lifetime.to_string(),
            GenericParam::Type(param) => param.ident.to_string(),
            GenericParam::Const(param) => param.ident.to_string(),
        };
        let attrs = match param {
            GenericParam::Lifetime(param) => &param.attrs,
            GenericParam::Type(param) => &param.attrs,
            GenericParam::Const(param) => &param.attrs,
        };
        reject_conditional_parameter(attrs, &name)?;
    }
    Ok(())
}

/// Reject method parameters whose conditions can change generated forwarding lists.
pub fn reject_conditional_signature(signature: &Signature) -> syn::Result<()> {
    reject_conditional_generics(&signature.generics)?;
    for input in &signature.inputs {
        match input {
            FnArg::Receiver(receiver) => {
                reject_conditional_parameter(&receiver.attrs, "self")?;
            }
            FnArg::Typed(parameter) => {
                let name = parameter.pat.to_token_stream().to_string();
                reject_conditional_parameter(&parameter.attrs, &name)?;
            }
        }
    }
    Ok(())
}

/// Get the name of a bare attribute or an attribute qualified by `bityzba`.
pub fn bityzba_attribute_name(path: &syn::Path) -> Option<Ident> {
    let mut segments = path.segments.iter();
    let first = segments.next()?;
    let second = segments.next();
    if segments.next().is_some() {
        return None;
    }

    match second {
        None => Some(unraw(&first.ident)),
        Some(name) if unraw(&first.ident) == "bityzba" => Some(unraw(&name.ident)),
        Some(_) => None,
    }
}

// Rust 2024 strict and reserved keywords.
// https://doc.rust-lang.org/reference/keywords.html
const RUST_2024_KEYWORDS: &[&str] = &[
    "_", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "gen",
    "macro", "override", "priv", "try", "typeof", "unsized", "virtual", "yield",
];

// Rust also reserves these raw spellings.
// https://doc.rust-lang.org/reference/identifiers.html#raw-identifiers
const FORBIDDEN_RAW_NAMES: &[&str] = &["_", "crate", "self", "Self", "super"];

/// Turn a standalone name into a Rust 2024 identifier at the given span.
pub fn ident_from_name(name: &str, span: Span) -> syn::Result<Ident> {
    if FORBIDDEN_RAW_NAMES.contains(&name) {
        return Err(syn::Error::new(
            span,
            format!("cannot generate an identifier named `{name}` because Rust reserves it"),
        ));
    }
    if RUST_2024_KEYWORDS.contains(&name) {
        Ok(Ident::new_raw(name, span))
    } else {
        let mut ident = Ident::parse_any.parse_str(name).map_err(|_| {
            syn::Error::new(
                span,
                format!("`{name}` is not a valid generated identifier"),
            )
        })?;
        ident.set_span(span);
        Ok(ident)
    }
}

/// Spell Rust tokens for comparison. Keep raw keywords and opaque macro inputs.
pub fn token_key(tokens: TokenStream) -> String {
    normalize_tokens(tokens).to_string()
}

fn normalize_tokens(tokens: TokenStream) -> TokenStream {
    let mut input = tokens.clone().into_iter().peekable();
    let mut output = TokenStream::new();
    let mut after_apostrophe = false;
    while let Some(token) = input.next() {
        let mut macro_name = false;
        let mut macro_rules = false;
        let token = match token {
            TokenTree::Ident(ident) => {
                let spelling = ident.to_string();
                if spelling == "macro" {
                    return tokens;
                }
                let raw_name = spelling.strip_prefix("r#");
                let keyword = RUST_2024_KEYWORDS.contains(&raw_name.unwrap_or(&spelling));
                macro_name = !after_apostrophe && (raw_name.is_some() || !keyword);
                macro_rules = spelling == "macro_rules";
                if raw_name.is_some() && !keyword {
                    TokenTree::Ident(unraw(&ident))
                } else {
                    TokenTree::Ident(ident)
                }
            }
            TokenTree::Group(group) => {
                // A forwarded macro path can be in a group with no delimiter.
                macro_name = group.delimiter() == Delimiter::None
                    && matches!(input.peek(), Some(TokenTree::Punct(bang)) if bang.as_char() == '!')
                    && syn::parse2::<syn::Path>(group.stream()).is_ok();
                let mut normalized =
                    Group::new(group.delimiter(), normalize_tokens(group.stream()));
                normalized.set_span(group.span());
                TokenTree::Group(normalized)
            }
            TokenTree::Punct(punct)
                if punct.as_char() == '#'
                    && (matches!(input.peek(), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket)
                        || matches!(input.peek(), Some(TokenTree::Punct(bang)) if bang.as_char() == '!')) =>
            {
                // An attribute macro can inspect the item it annotates.
                return tokens;
            }
            other => other,
        };
        after_apostrophe = matches!(&token, TokenTree::Punct(punct) if punct.as_char() == '\'' && punct.spacing() == Spacing::Joint);
        output.extend([token]);
        if macro_name
            && matches!(input.peek(), Some(TokenTree::Punct(bang)) if bang.as_char() == '!')
        {
            output.extend(input.next());
            if macro_rules && matches!(input.peek(), Some(TokenTree::Ident(_))) {
                output.extend(input.next());
            }
            // Macro matchers and expansions can inspect raw identifier spelling.
            if matches!(input.peek(), Some(TokenTree::Group(_))) {
                output.extend(input.next());
            }
        }
    }
    output
}

/// Parsed token shape for `::Variant => expr` invariant arms.
#[derive(Debug, Clone)]
pub struct VariantInvariantSyntax {
    pub variant_ident: Ident,
    pub tail: TokenStream,
    pub expr: TokenStream,
}

/// Split a contract attribute payload at top-level commas.
pub fn attribute_segments(tokens: TokenStream) -> Vec<TokenStream> {
    let mut segments = Vec::new();
    let mut segment = Vec::new();
    for token in tokens {
        match token {
            TokenTree::Punct(punct)
                if punct.as_char() == ',' && punct.spacing() == Spacing::Alone =>
            {
                if !segment.is_empty() {
                    segments.push(segment.into_iter().collect());
                    segment = Vec::new();
                }
            }
            token => segment.push(token),
        }
    }
    if !segment.is_empty() {
        segments.push(segment.into_iter().collect());
    }
    segments
}

/// Split contract predicates and discard the optional trailing description.
pub fn predicate_segments(tokens: TokenStream) -> Vec<TokenStream> {
    let mut segments = attribute_segments(tokens);
    if segments.last().is_some_and(is_string_literal_segment) {
        segments.pop();
    }
    segments
}

pub fn contract_attribute_is_true_marker(tokens: TokenStream) -> bool {
    let segments = predicate_segments(tokens);
    !segments.is_empty() && segments.into_iter().all(segment_is_true_marker)
}

pub fn segment_is_true_marker(segment: TokenStream) -> bool {
    if let Some(parsed) = parse_variant_invariant_segment(segment.clone()) {
        let Ok(parsed) = parsed else {
            return false;
        };
        return contract_attribute_is_true_marker(parsed.expr);
    }
    syn::parse2::<Expr>(segment).is_ok_and(|expr| expr_is_true_literal(&expr))
}

pub fn expr_is_true_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Lit(ExprLit {
            lit: Lit::Bool(lit),
            ..
        }) if lit.value
    )
}

pub fn is_string_literal_segment(segment: &TokenStream) -> bool {
    syn::parse2::<Expr>(segment.clone()).is_ok_and(|expr| {
        matches!(
            expr,
            Expr::Lit(ExprLit {
                lit: Lit::Str(_),
                ..
            })
        )
    })
}

pub fn parse_variant_invariant_segment(
    segment: TokenStream,
) -> Option<syn::Result<VariantInvariantSyntax>> {
    let tokens = segment.clone().into_iter().collect::<Vec<_>>();
    if !starts_with_double_colon(&tokens) {
        return None;
    }
    let Some(arrow_index) = top_level_fat_arrow_index(&tokens) else {
        return Some(Err(syn::Error::new_spanned(
            segment,
            "enum variant invariant requires `=>`",
        )));
    };

    let Some(TokenTree::Ident(variant_ident)) = tokens.get(2) else {
        return Some(Err(syn::Error::new_spanned(
            segment,
            "enum variant invariant must start with `::Variant`",
        )));
    };

    let tail = tokens[3..arrow_index]
        .iter()
        .cloned()
        .collect::<TokenStream>();
    let expr = tokens[arrow_index + 2..]
        .iter()
        .cloned()
        .collect::<TokenStream>();
    if expr.is_empty() {
        return Some(Err(syn::Error::new_spanned(
            segment,
            "enum variant invariant requires an expression after `=>`",
        )));
    }

    Some(Ok(VariantInvariantSyntax {
        variant_ident: variant_ident.clone(),
        tail,
        expr,
    }))
}

fn starts_with_double_colon(tokens: &[TokenTree]) -> bool {
    matches!(
        (tokens.first(), tokens.get(1)),
        (Some(TokenTree::Punct(first)), Some(TokenTree::Punct(second)))
            if first.as_char() == ':'
                && first.spacing() == Spacing::Joint
                && second.as_char() == ':'
    )
}

fn top_level_fat_arrow_index(tokens: &[TokenTree]) -> Option<usize> {
    tokens.windows(2).position(|window| {
        matches!(
            (&window[0], &window[1]),
            (TokenTree::Punct(first), TokenTree::Punct(second))
                if first.as_char() == '='
                    && first.spacing() == Spacing::Joint
                    && second.as_char() == '>'
        )
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use super::*;
    use quote::quote;

    #[test]
    fn token_keys_normalize_ordinary_names() {
        assert_eq!(token_key(quote!(Vec<r#Name>)), token_key(quote!(Vec<Name>)));
        assert_eq!(
            token_key(quote!({
                return !(r#name);
            })),
            token_key(quote!({
                return !(name);
            })),
        );
        assert_eq!(
            token_key(quote!(r#value!(r#name))),
            token_key(quote!(value!(r#name))),
        );
    }

    #[test]
    fn token_keys_preserve_keywords_and_macro_inputs() {
        let forwarded = Group::new(Delimiter::None, quote!(module::value));
        for (left, right) in [
            (quote!(Flag<{ true }>), quote!(Flag<{ r#true }>)),
            (quote!(Flag<{ false }>), quote!(Flag<{ r#false }>)),
            (quote!(value!(name)), quote!(value!(r#name))),
            (quote!(path::value![(name)]), quote!(path::value![(r#name)])),
            (quote!(value! {name}), quote!(value! {r#name})),
            (quote!(#forwarded!(name)), quote!(#forwarded!(r#name))),
            (
                quote! { macro_rules! value { (name) => {} } },
                quote! { macro_rules! value { (r#name) => {} } },
            ),
            (
                quote!({
                    #[inspect]
                    const VALUE: bool = name;
                    VALUE
                }),
                quote!({
                    #[inspect]
                    const VALUE: bool = r#name;
                    VALUE
                }),
            ),
            (
                quote!(
                    {
                        #![inspect]
                        name
                    }
                ),
                quote!(
                    {
                        #![inspect]
                        r#name
                    }
                ),
            ),
            (
                quote! { macro value(name) {} },
                quote! { macro value(r#name) {} },
            ),
        ] {
            assert_ne!(token_key(left), token_key(right));
        }
    }

    #[test]
    fn bityzba_attribute_paths_accept_only_bare_and_bityzba_names() {
        for path in [
            quote!(invariant),
            quote!(r#invariant),
            quote!(bityzba::invariant),
            quote!(bityzba::r#invariant),
            quote!(::r#bityzba::r#invariant),
        ] {
            let path = syn::parse2(path).unwrap();
            assert_eq!(bityzba_attribute_name(&path).unwrap(), "invariant");
        }
        for path in [
            quote!(other::r#invariant),
            quote!(other::bityzba::invariant),
            quote!(bityzba::other::invariant),
        ] {
            let path = syn::parse2(path).unwrap();
            assert!(bityzba_attribute_name(&path).is_none());
        }
    }

    #[test]
    fn generic_arguments_keep_parameter_kinds() {
        let generics: Generics = syn::parse_quote!(<'a, T, const N: usize>);
        let type_arguments = generic_arguments(&generics, GenericArgumentStyle::TypePath);
        assert_eq!(
            quote!(<#(#type_arguments),*>).to_string(),
            quote!(<'a, T, { N }>).to_string()
        );

        let method_arguments = generic_arguments(&generics, GenericArgumentStyle::MethodCall);
        assert_eq!(
            quote!(::<#(#method_arguments),*>).to_string(),
            quote!(::<T, { N }>).to_string()
        );

        let lifetimes: Generics = syn::parse_quote!(<'a>);
        assert!(generic_arguments(&lifetimes, GenericArgumentStyle::MethodCall).is_empty());
    }

    #[test]
    fn conditional_parameters_are_rejected_by_name() {
        let generics: Generics = syn::parse_quote!(<T, #[cfg(any())] const N: usize>);
        let error = reject_conditional_generics(&generics).expect_err("conditional const");
        assert!(error.to_string().contains("`N`"));
        assert!(
            error
                .to_string()
                .contains("bityzba does not support conditional parameters on this item")
        );

        let signature: Signature = syn::parse_quote!(fn read(#[cfg(any())] value: u8));
        let error = reject_conditional_signature(&signature).expect_err("conditional value");
        assert!(error.to_string().contains("`value`"));

        let signature: Signature =
            syn::parse_quote!(fn read<#[cfg_attr(all(), cfg(any()))] T>(&self));
        let error = reject_conditional_signature(&signature).expect_err("conditional type");
        assert!(error.to_string().contains("`T`"));

        let generics: Generics = syn::parse_quote!(
            <#[allow(non_upper_case_globals)] #[cfg(any())] const N: usize>
        );
        let error = reject_conditional_generics(&generics).expect_err("conditional const");
        assert!(error.to_string().contains("`N`"));

        let signature: Signature = syn::parse_quote!(
            fn show(#[allow(unused_variables)] #[cfg_attr(all(), cfg(any()))] middle: u8)
        );
        let error = reject_conditional_signature(&signature).expect_err("conditional value");
        assert!(error.to_string().contains("`middle`"));
    }

    #[test]
    fn unconditional_parameters_are_accepted() {
        let generics: Generics = syn::parse_quote!(<'a, T, const N: usize>);
        assert!(reject_conditional_generics(&generics).is_ok());
        let signature: Signature = syn::parse_quote!(fn read<'a, T>(&'a self, value: T));
        assert!(reject_conditional_signature(&signature).is_ok());
    }

    #[test]
    fn rust_2024_keyword_identifiers_compile() {
        let mut definitions = TokenStream::new();
        for name in RUST_2024_KEYWORDS {
            let result = ident_from_name(name, Span::call_site());
            if FORBIDDEN_RAW_NAMES.contains(name) {
                let error = result.expect_err("Rust reserves this raw spelling too");
                assert_eq!(
                    error.to_string(),
                    format!(
                        "cannot generate an identifier named `{name}` because Rust reserves it"
                    )
                );
            } else {
                let ident = result.expect("Rust accepts this raw spelling");
                assert_eq!(unraw(&ident), *name);
                definitions.extend(quote!(pub fn #ident() {}));
            }
        }
        assert_eq!(
            ident_from_name("union", Span::call_site()).unwrap(),
            "union"
        );
        let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--emit=metadata=-",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start rustc");
        let written = rustc
            .stdin
            .take()
            .expect("rustc source input")
            .write_all(definitions.to_string().as_bytes());
        let output = rustc.wait_with_output().expect("wait for rustc");
        written.expect("write generated definitions");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn true_marker_allows_trailing_description() {
        assert!(contract_attribute_is_true_marker(quote!(
            true,
            "raw wire marker"
        )));
    }

    #[test]
    fn true_marker_allows_variant_arm_with_description() {
        assert!(contract_attribute_is_true_marker(
            quote!(::Compact(_) => true, "raw wire marker")
        ));
    }

    #[test]
    fn true_marker_rejects_non_true_predicate() {
        assert!(!contract_attribute_is_true_marker(quote!(value > 0)));
        assert!(!contract_attribute_is_true_marker(
            quote!(::Compact(value) => value > 0)
        ));
    }

    #[test]
    fn parses_variant_invariant_shape() {
        let parsed = parse_variant_invariant_segment(quote!(::Pair(left, right) => *right > 0))
            .expect("variant arm")
            .expect("valid shape");

        assert_eq!(parsed.variant_ident.to_string(), "Pair");
        assert_eq!(parsed.tail.to_string(), "(left , right)");
        assert_eq!(parsed.expr.to_string(), "* right > 0");
    }

    #[test]
    fn variant_parse_errors_have_non_empty_diagnostics() {
        for segment in [quote!(::Pair), quote!(:: => value > 0), quote!(::Pair =>)] {
            let error = parse_variant_invariant_segment(segment)
                .expect("variant arm")
                .expect_err("invalid variant invariant shape");
            assert!(!error.to_string().is_empty());
        }
    }
}

#[cfg(test)]
mod derive_tests {
    use super::{StandardDerive::*, standard_derive};
    use syn::parse_quote;

    #[test]
    fn matches_the_full_path() {
        for (path, expected) in [
            (parse_quote!(Debug), Some(Debug)),
            (parse_quote!(::core::fmt::Debug), Some(Debug)),
            (parse_quote!(std::fmt::Debug), Some(Debug)),
            (parse_quote!(::core::default::Default), Some(Default)),
            (parse_quote!(std::default::Default), Some(Default)),
            (parse_quote!(::serde::Serialize), Some(Serialize)),
            (parse_quote!(serde_derive::Deserialize), Some(Deserialize)),
            (parse_quote!(foreign::Debug), None),
            (parse_quote!(serde_derive::foreign::Serialize), None),
            (parse_quote!(::Debug), None),
        ] {
            assert_eq!(standard_derive(&path), expected);
        }
    }
}
