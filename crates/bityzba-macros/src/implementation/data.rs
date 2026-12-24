/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use std::collections::BTreeSet;

use bityzba_contract_syntax::unraw;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::{
    Expr, ExprCall, ExprPath, ExprStruct, FieldValue, Member, Pat, Path, PathSegment, QSelf,
    Result, Token,
};

pub(crate) fn data(input: TokenStream) -> TokenStream {
    expand_data(input).unwrap_or_else(|error| error.to_compile_error())
}

fn expand_data(input: TokenStream) -> Result<TokenStream> {
    if input.is_empty() || Parser::parse2(starts_with_assignment, input.clone())? {
        return data_expression(syn::parse2(input)?);
    }

    let TaggedInput { tagged, tokens } = syn::parse2(input)?;
    if let Ok(mut expression) = syn::parse2::<ExprStruct>(tokens.clone()) {
        rewrite_data_path(&mut expression.path, expression.qself.as_ref(), tagged)?;
        return Ok(expression.into_token_stream());
    }

    if let Ok(mut expression) = syn::parse2::<ExprCall>(tokens.clone())
        && let Expr::Path(path) = expression.func.as_mut()
    {
        rewrite_data_path(&mut path.path, path.qself.as_ref(), tagged)?;
        return Ok(expression.into_token_stream());
    }

    if let Ok(mut expression) = syn::parse2::<ExprPath>(tokens.clone()) {
        rewrite_data_path(&mut expression.path, expression.qself.as_ref(), tagged)?;
        return Ok(expression.into_token_stream());
    }

    let mut pattern = Pat::parse_single.parse2(tokens)?;
    let (path, qself) = match &mut pattern {
        Pat::Struct(pattern) => (&mut pattern.path, pattern.qself.as_ref()),
        Pat::TupleStruct(pattern) => (&mut pattern.path, pattern.qself.as_ref()),
        Pat::Path(pattern) => (&mut pattern.path, pattern.qself.as_ref()),
        _ => {
            return Err(syn::Error::new_spanned(
                pattern,
                "data! pattern aliases support struct, tuple struct, and path patterns",
            ));
        }
    };
    rewrite_data_path(path, qself, tagged)?;
    Ok(pattern.into_token_stream())
}

fn starts_with_assignment(input: ParseStream<'_>) -> Result<bool> {
    let lookahead = input.fork();
    let assignment = lookahead.parse::<Ident>().is_ok()
        && lookahead.peek(Token![:])
        && !lookahead.peek(Token![::]);
    input.parse::<TokenStream>()?;
    Ok(assignment)
}

struct TaggedInput {
    tagged: bool,
    tokens: TokenStream,
}

impl Parse for TaggedInput {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let tagged = input.parse::<Option<Token![struct]>>()?.is_some();
        Ok(Self {
            tagged,
            tokens: input.parse()?,
        })
    }
}

enum ConstructionTarget {
    Struct {
        wrapper: Path,
    },
    Variant {
        wrapper: Path,
        separator: Token![::],
        variant: PathSegment,
    },
    DataSelf {
        path: Path,
    },
}

fn parse_target(mut path: Path, qself: Option<&QSelf>, tagged: bool) -> Result<ConstructionTarget> {
    if let Some(qself) = qself {
        return Err(syn::Error::new(
            qself.lt_token.span,
            "qualified self paths are unsupported in bityzba construction macros",
        ));
    }

    if path
        .segments
        .first()
        .is_some_and(|segment| segment.ident == "Self")
    {
        return Ok(ConstructionTarget::DataSelf { path });
    }

    let ordinary_segments = path
        .segments
        .iter()
        .skip_while(|segment| {
            matches!(
                segment.ident.to_string().as_str(),
                "crate" | "self" | "super"
            )
        })
        .count();
    if ordinary_segments == 0 {
        return Err(syn::Error::new_spanned(
            path,
            "expected a wrapper type path",
        ));
    }
    if tagged || ordinary_segments == 1 {
        return Ok(ConstructionTarget::Struct { wrapper: path });
    }

    let variant = path.segments.pop().expect("variant segment");
    let separator = path.segments.pop_punct().expect("variant separator");
    Ok(ConstructionTarget::Variant {
        wrapper: path,
        separator,
        variant,
    })
}

fn companion_path(mut wrapper: Path) -> Path {
    let ident = &mut wrapper.segments.last_mut().expect("wrapper segment").ident;
    *ident = format_ident!("{}Data", unraw(ident), span = ident.span());
    wrapper
}

fn variant_path(mut wrapper: Path, separator: Token![::], variant: PathSegment) -> Path {
    wrapper.segments.push_punct(separator);
    wrapper.segments.push_value(variant);
    wrapper
}

fn rewrite_data_path(path: &mut Path, qself: Option<&QSelf>, tagged: bool) -> Result<()> {
    *path = match parse_target(path.clone(), qself, tagged)? {
        ConstructionTarget::Struct { wrapper } => companion_path(wrapper),
        ConstructionTarget::Variant {
            wrapper,
            separator,
            variant,
        } => variant_path(companion_path(wrapper), separator, variant),
        ConstructionTarget::DataSelf { path } => path,
    };
    Ok(())
}

fn data_expression(assignments: DataAssignments) -> Result<TokenStream> {
    let setters = setters_for_assignments(assignments.assignments, "data!")?;
    let data = Ident::new("__bityzba_data", Span::mixed_site());
    Ok(quote! { |#data| #data #setters })
}

pub(crate) fn new_value(input: TokenStream) -> TokenStream {
    construct_value(input, ConstructionMode::Panicking)
        .unwrap_or_else(|error| error.to_compile_error())
}

pub(crate) fn try_new_value(input: TokenStream) -> TokenStream {
    construct_value(input, ConstructionMode::Fallible)
        .unwrap_or_else(|error| error.to_compile_error())
}

#[derive(Debug, Clone, Copy)]
enum ConstructionMode {
    Panicking,
    Fallible,
}

impl ConstructionMode {
    fn conversion(self) -> TokenStream {
        match self {
            Self::Panicking => quote!(from_data),
            Self::Fallible => quote!(try_from_data),
        }
    }
    fn constructor(self) -> TokenStream {
        match self {
            Self::Panicking => quote!(__bityzba_construct),
            Self::Fallible => quote!(__bityzba_try_construct),
        }
    }
}

enum Payload {
    Named(syn::token::Brace, Punctuated<FieldValue, Token![,]>),
    Tuple(syn::token::Paren, Punctuated<Expr, Token![,]>),
    Unit,
}

fn construct_value(input: TokenStream, mode: ConstructionMode) -> Result<TokenStream> {
    let TaggedInput { tagged, tokens } = syn::parse2(input)?;
    let (path, qself, payload) = if let Ok(expression) = syn::parse2::<ExprStruct>(tokens.clone()) {
        if let Some(dot2_token) = expression.dot2_token {
            return Err(syn::Error::new_spanned(
                dot2_token,
                "new! and try_new! require an explicit full field list",
            ));
        }
        (
            expression.path,
            expression.qself,
            Payload::Named(expression.brace_token, expression.fields),
        )
    } else if let Ok(expression) = syn::parse2::<ExprCall>(tokens.clone()) {
        let Expr::Path(callee) = *expression.func else {
            return Err(syn::Error::new_spanned(
                expression.func,
                "new! and try_new! tuple construction requires a type or variant path",
            ));
        };
        (
            callee.path,
            callee.qself,
            Payload::Tuple(expression.paren_token, expression.args),
        )
    } else if let Ok(expression) = syn::parse2::<ExprPath>(tokens.clone()) {
        (expression.path, expression.qself, Payload::Unit)
    } else {
        return Err(syn::Error::new_spanned(
            tokens,
            "new! and try_new! expect a struct value or enum variant",
        ));
    };

    match parse_target(path, qself.as_ref(), tagged)? {
        ConstructionTarget::Struct { wrapper } => construct_struct(wrapper, payload, mode),
        ConstructionTarget::DataSelf { path } => {
            if path.segments.len() != 1 {
                return Err(syn::Error::new_spanned(
                    path,
                    "new! and try_new! require a named wrapper path for enum variants",
                ));
            }
            construct_struct(path, payload, mode)
        }
        ConstructionTarget::Variant {
            wrapper,
            separator,
            variant,
        } => {
            let data = variant_path(companion_path(wrapper.clone()), separator, variant);
            let method = mode.conversion();
            let mut value = data.into_token_stream();
            match payload {
                Payload::Named(brace, fields) => {
                    reject_duplicate_field_values(&fields, "new!")?;
                    brace.surround(&mut value, |tokens| fields.to_tokens(tokens));
                }
                Payload::Tuple(paren, args) => {
                    paren.surround(&mut value, |tokens| args.to_tokens(tokens));
                }
                Payload::Unit => {}
            }
            Ok(quote!(#wrapper::#method(#value)))
        }
    }
}

fn construct_struct(
    wrapper: Path,
    payload: Payload,
    mode: ConstructionMode,
) -> Result<TokenStream> {
    match payload {
        Payload::Named(_, fields) => {
            let assignments = assignments_for_field_values(fields, "new!")?;
            let setters = setters_for_assignments(assignments, "new!")?;
            let constructor = mode.constructor();
            let convert = mode.conversion();
            let data = Ident::new("__bityzba_data", Span::mixed_site());
            Ok(quote!(::bityzba::__private::NamedConstructor::#constructor(
                #wrapper::#convert, |#data| #data #setters
            )))
        }
        Payload::Tuple(_, args) => {
            if args.len() != 1 {
                return Err(syn::Error::new_spanned(
                    wrapper,
                    "new! and try_new! tuple struct construction is only supported for single-field newtypes",
                ));
            }
            let constructor = mode.constructor();
            let convert = mode.conversion();
            Ok(quote!(::bityzba::__private::TupleConstructor::#constructor(
                #wrapper::#convert, #args
            )))
        }
        Payload::Unit => Err(syn::Error::new_spanned(
            wrapper,
            "new! and try_new! unit variant construction requires Type::Variant syntax",
        )),
    }
}

fn assignments_for_field_values(
    fields: Punctuated<FieldValue, Token![,]>,
    macro_name: &'static str,
) -> Result<Vec<DataAssignment>> {
    fields
        .into_iter()
        .map(|field| {
            let member = field.member;
            let expr = field.expr;
            let Member::Named(name) = member else {
                return Err(syn::Error::new_spanned(
                    member,
                    format!("{macro_name} struct construction requires named fields"),
                ));
            };
            Ok(DataAssignment { name, value: expr })
        })
        .collect()
}

fn reject_duplicate_field_values(
    fields: &Punctuated<FieldValue, Token![,]>,
    macro_name: &'static str,
) -> Result<()> {
    let mut seen = BTreeSet::new();
    for field in fields {
        let Member::Named(name) = &field.member else {
            continue;
        };
        if !seen.insert(unraw(name).to_string()) {
            return Err(syn::Error::new_spanned(
                name,
                format!("duplicate field in {macro_name} macro"),
            ));
        }
    }
    Ok(())
}

fn setters_for_assignments(
    assignments: Vec<DataAssignment>,
    macro_name: &'static str,
) -> Result<TokenStream> {
    let mut seen = BTreeSet::new();
    let mut setters = TokenStream::new();

    for assignment in assignments {
        let name = assignment.name;
        if !seen.insert(unraw(&name).to_string()) {
            return Err(syn::Error::new_spanned(
                name,
                format!("duplicate field in {macro_name} macro"),
            ));
        }
        let value = assignment.value;
        setters.extend(quote! {
            .#name(#value)
        });
    }

    Ok(setters)
}

struct DataAssignments {
    assignments: Vec<DataAssignment>,
}

impl Parse for DataAssignments {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let punctuated = Punctuated::<DataAssignment, Token![,]>::parse_terminated(input)?;
        Ok(Self {
            assignments: punctuated.into_iter().collect(),
        })
    }
}

struct DataAssignment {
    name: Ident,
    value: Expr,
}

impl Parse for DataAssignment {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        let value = input.parse()?;
        Ok(Self { name, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_keep_their_roots_and_arguments() {
        for (input, expected) in [
            (
                quote!(::outer::Axis::r#gen::<u8>::Move),
                quote!(::outer::Axis::genData::<u8>::Move),
            ),
            (
                quote!(struct Axis::thing::<u8>),
                quote!(Axis::thingData::<u8>),
            ),
            (
                quote!(super::super::T { ref field, .. }),
                quote!(super::super::TData { ref field, .. }),
            ),
            (quote!(self::T(x, ..)), quote!(self::TData(x, ..))),
            (
                quote!(Self::Variant { field, .. }),
                quote!(Self::Variant { field, .. }),
            ),
            (
                quote!(crate::T { field, ..base }),
                quote!(crate::TData { field, ..base }),
            ),
        ] {
            assert_eq!(
                expand_data(input).unwrap().to_string(),
                expected.to_string()
            );
        }
    }

    #[test]
    fn rejects_unsupported_construction_at_the_macro_boundary() {
        for (input, diagnostic) in [
            (quote!(struct Axis::S { x: 1, r#x: 2 }), "duplicate field"),
            (quote!(struct Axis::S { ..old }), "explicit full field list"),
            (quote!(struct Axis::Name(1, 2)), "single-field newtypes"),
            (quote!(Self::V(1)), "named wrapper path"),
        ] {
            for mode in [ConstructionMode::Panicking, ConstructionMode::Fallible] {
                assert!(
                    construct_value(input.clone(), mode)
                        .unwrap_err()
                        .to_string()
                        .contains(diagnostic)
                );
            }
        }
        let input = quote!(<T as Tr>::A { x });
        assert!(
            expand_data(input)
                .unwrap_err()
                .to_string()
                .contains("qualified self")
        );
    }
}
