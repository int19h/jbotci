/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use proc_macro2::{Group, Spacing, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::{Expr, ExprLit, Ident, Lit};

/// Get the name for comparison, display, or use as part of a generated name.
pub fn unraw(ident: &Ident) -> Ident {
    ident.unraw()
}

/// Compare a single-segment path with an identifier name.
pub fn path_is_ident(path: &syn::Path, name: &str) -> bool {
    path.get_ident().is_some_and(|ident| unraw(ident) == name)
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

/// Turn a standalone name into a Rust 2024 identifier at the given span.
pub fn ident_from_name(name: &str, span: Span) -> syn::Result<Ident> {
    // Rust reserves these raw identifier spellings too.
    // https://doc.rust-lang.org/reference/identifiers.html#raw-identifiers
    if matches!(name, "_" | "crate" | "self" | "Self" | "super") {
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

/// Remove raw prefixes from identifiers in a token stream used as a key.
pub fn unraw_tokens(tokens: TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .map(|token| match token {
            TokenTree::Ident(ident) => TokenTree::Ident(unraw(&ident)),
            TokenTree::Group(group) => {
                let mut normalized = Group::new(group.delimiter(), unraw_tokens(group.stream()));
                normalized.set_span(group.span());
                TokenTree::Group(normalized)
            }
            other => other,
        })
        .collect()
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
    fn rust_2024_keyword_identifiers_compile() {
        let mut definitions = TokenStream::new();
        for name in RUST_2024_KEYWORDS {
            let result = ident_from_name(name, Span::call_site());
            if matches!(*name, "_" | "crate" | "self" | "Self" | "super") {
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
        rustc
            .stdin
            .take()
            .expect("rustc source input")
            .write_all(definitions.to_string().as_bytes())
            .expect("write generated definitions");
        let output = rustc.wait_with_output().expect("wait for rustc");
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
