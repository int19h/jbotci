/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

//! The exits that a function body takes inside macro calls.
//!
//! The contract macros rewrite each `return` and `?` of a function with an exit
//! contract, so that the exit contracts run. They receive the input of an inner
//! macro call as plain tokens. This module states which macro calls the rewrite
//! can enter. The contract scanner reports the exits in all the others.

use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{
    Block, Expr, ExprAsync, ExprClosure, ExprReturn, ExprTry, Item, Macro, Pat, Path, Token,
};

use crate::unraw;

/// What a macro with a known name does with the control flow of its caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KnownMacro {
    /// Runs its arguments in the calling function.
    RunsArguments,
    /// Always leaves the calling function.
    Returns,
    /// Leaves the calling function or continues.
    MayReturn,
    /// Does not run its input in the calling function.
    KeepsInput,
}

/// The only list of macro names. The rewrite and the scanner both read it.
const KNOWN_MACROS: &[(KnownMacro, &[&str])] = &[
    // The construction macros of bityzba and the macros of the standard library
    // that evaluate their arguments in place. A `?` or a `return` in an argument
    // leaves the calling function, so the rewrite enters the arguments.
    (
        KnownMacro::RunsArguments,
        &[
            "new",
            "try_new",
            "data",
            "assert",
            "assert_eq",
            "assert_ne",
            "debug_assert",
            "debug_assert_eq",
            "debug_assert_ne",
            "dbg",
            "eprint",
            "eprintln",
            "format",
            "format_args",
            "matches",
            "panic",
            "print",
            "println",
            "todo",
            "unimplemented",
            "unreachable",
            "vec",
            "write",
            "writeln",
        ],
    ),
    // The expansion is one `return`, which the rewrite catches with a closure.
    (KnownMacro::Returns, &["bail"]),
    // The expansion holds a `return` on one path only, so a closure cannot
    // stand for the call. The scanner reports these macros.
    (KnownMacro::MayReturn, &["ensure", "ready"]),
    // The input is a template, or a list of items that the scanner reads on its
    // own. A `?` or a `return` in it is not an exit of the calling function.
    (
        KnownMacro::KeepsInput,
        &[
            "parse_quote",
            "parse_quote_spanned",
            "quote",
            "quote_spanned",
            "stringify",
            "tree_model",
        ],
    ),
];

/// Find a macro in the list by the last name of its path.
pub fn known_macro(call: &Macro) -> Option<KnownMacro> {
    let name = macro_name(call);
    KNOWN_MACROS
        .iter()
        .find(|(_, names)| names.contains(&name.as_str()))
        .map(|(known, _)| *known)
}

fn macro_name(call: &Macro) -> String {
    call.path
        .segments
        .last()
        .map(|segment| unraw(&segment.ident).to_string())
        .unwrap_or_default()
}

/// Call `visit` for each expression that a `RunsArguments` macro evaluates, and
/// return the macro input with the expressions that `visit` left.
pub fn visit_evaluated_arguments(
    call: &Macro,
    mut visit: impl FnMut(&mut Expr),
) -> syn::Result<TokenStream> {
    let parser = |input: ParseStream<'_>| match macro_name(call).as_str() {
        "matches" => matches_arguments(input, &mut visit),
        "new" | "try_new" | "data" => construction_arguments(input, &mut visit),
        "vec" => vec_arguments(input, &mut visit),
        _ => list_arguments(input, &mut visit),
    };
    parser.parse2(call.tokens.clone())
}

fn list_arguments(
    input: ParseStream<'_>,
    visit: &mut impl FnMut(&mut Expr),
) -> syn::Result<TokenStream> {
    let mut arguments = Punctuated::<Expr, Token![,]>::parse_terminated(input)?;
    arguments.iter_mut().for_each(visit);
    Ok(arguments.into_token_stream())
}

/// The struct form and the `field: value` form of these macros put their fields
/// in a closure. An exit there belongs to the closure, so this function leaves
/// both forms alone.
fn construction_arguments(
    input: ParseStream<'_>,
    visit: &mut impl FnMut(&mut Expr),
) -> syn::Result<TokenStream> {
    if input.peek(Ident::peek_any) && input.peek2(Token![:]) && !input.peek2(Token![::]) {
        return input.parse();
    }
    let tag = input.parse::<Option<Token![struct]>>()?;
    let mut value = input.parse::<Expr>()?;
    let in_closure = matches!(&value, Expr::Struct(value)
        if tag.is_some() || construction_path_names(&value.path) == 1);
    if !in_closure {
        visit(&mut value);
    }
    Ok(quote!(#tag #value))
}

/// Count the names of a construction path after `crate`, `self`, and `super`.
///
/// Two or more names in an untagged path name an enum variant.
pub fn construction_path_names(path: &Path) -> usize {
    path.segments
        .iter()
        .skip_while(|segment| {
            ["crate", "self", "super"]
                .iter()
                .any(|root| segment.ident == root)
        })
        .count()
}

fn vec_arguments(
    input: ParseStream<'_>,
    visit: &mut impl FnMut(&mut Expr),
) -> syn::Result<TokenStream> {
    let lookahead = input.fork();
    if lookahead.parse::<Expr>().is_err() || !lookahead.peek(Token![;]) {
        return list_arguments(input, visit);
    }
    let mut value = input.parse::<Expr>()?;
    let semicolon = input.parse::<Token![;]>()?;
    let mut length = input.parse::<Expr>()?;
    visit(&mut value);
    visit(&mut length);
    Ok(quote!(#value #semicolon #length))
}

fn matches_arguments(
    input: ParseStream<'_>,
    visit: &mut impl FnMut(&mut Expr),
) -> syn::Result<TokenStream> {
    let mut value = input.parse::<Expr>()?;
    visit(&mut value);
    let comma = input.parse::<Token![,]>()?;
    let pattern = Pat::parse_multi_with_leading_vert(input)?;
    let guard = if let Some(keyword) = input.parse::<Option<Token![if]>>()? {
        let mut condition = input.parse::<Expr>()?;
        visit(&mut condition);
        quote!(#keyword #condition)
    } else {
        TokenStream::new()
    };
    let trailing = input.parse::<Option<Token![,]>>()?;
    Ok(quote!(#value #comma #pattern #guard #trailing))
}

/// Tell if an expression holds an exit of the function that contains it.
///
/// An exit in a macro call counts only if the rewrite can enter that call.
pub fn visible_exit_in(expression: &Expr) -> bool {
    let mut finder = VisibleExit { found: false };
    finder.visit_expr(expression);
    finder.found
}

struct VisibleExit {
    found: bool,
}

impl<'ast> Visit<'ast> for VisibleExit {
    fn visit_expr_try(&mut self, _exit: &'ast ExprTry) {
        self.found = true;
    }

    fn visit_expr_return(&mut self, _exit: &'ast ExprReturn) {
        self.found = true;
    }

    fn visit_macro(&mut self, call: &'ast Macro) {
        match known_macro(call) {
            Some(KnownMacro::Returns) => self.found = true,
            Some(KnownMacro::RunsArguments) => {
                // Input that does not parse holds no visible exit.
                let _ = visit_evaluated_arguments(call, |argument| self.visit_expr(argument));
            }
            Some(KnownMacro::MayReturn | KnownMacro::KeepsInput) | None => {}
        }
    }

    // These own their `?` and their `return`.
    fn visit_expr_closure(&mut self, _closure: &'ast ExprClosure) {}
    fn visit_expr_async(&mut self, _block: &'ast ExprAsync) {}
    fn visit_item(&mut self, _item: &'ast Item) {}
}

/// A macro call with an exit that the rewrite cannot see.
#[derive(Debug)]
pub struct HiddenExit {
    pub macro_name: String,
    pub span: Span,
    /// The macro itself returns. Its input does not show that.
    pub macro_returns: bool,
}

/// List the exits of a function body that the rewrite cannot see.
pub fn hidden_exits(body: &Block) -> Vec<HiddenExit> {
    let mut finder = HiddenExits { found: Vec::new() };
    finder.visit_block(body);
    finder.found
}

struct HiddenExits {
    found: Vec<HiddenExit>,
}

impl<'ast> Visit<'ast> for HiddenExits {
    fn visit_macro(&mut self, call: &'ast Macro) {
        let known = known_macro(call);
        let hidden = match known {
            // `bail!` evaluates its arguments in the closure of the rewrite. A
            // `?` there leaves the closure, and the closure stands for the exit.
            Some(KnownMacro::Returns | KnownMacro::KeepsInput) => false,
            Some(KnownMacro::MayReturn) => true,
            Some(KnownMacro::RunsArguments) => {
                visit_evaluated_arguments(call, |argument| self.visit_expr(argument)).is_err()
                    && tokens_show_exit(call.tokens.clone())
            }
            None => {
                // Read expressions when possible, because a closure or an async
                // block in them owns its exits.
                match Punctuated::<Expr, Token![,]>::parse_terminated.parse2(call.tokens.clone()) {
                    Ok(arguments) => {
                        arguments
                            .iter()
                            .for_each(|argument| self.visit_expr(argument));
                        arguments.iter().any(visible_exit_in)
                    }
                    Err(_) => tokens_show_exit(call.tokens.clone()),
                }
            }
        };
        if hidden {
            self.found.push(HiddenExit {
                macro_name: macro_name(call),
                span: call
                    .path
                    .segments
                    .last()
                    .map_or_else(Span::call_site, |segment| segment.ident.span()),
                macro_returns: known == Some(KnownMacro::MayReturn),
            });
        }
    }

    fn visit_expr_closure(&mut self, _closure: &'ast ExprClosure) {}
    fn visit_expr_async(&mut self, _block: &'ast ExprAsync) {}
    fn visit_item(&mut self, _item: &'ast Item) {}
}

/// Tell if tokens without a known grammar hold a `return`, or a `?` after an
/// operand. A `?` in another position is not an operator, as in `?Sized`.
fn tokens_show_exit(tokens: TokenStream) -> bool {
    let mut after_operand = false;
    tokens.into_iter().any(|token| {
        let (shows_exit, is_operand) = match &token {
            TokenTree::Ident(ident) => (ident == "return", true),
            TokenTree::Literal(_) => (false, true),
            TokenTree::Group(group) => (tokens_show_exit(group.stream()), true),
            TokenTree::Punct(punct) if punct.as_char() == '?' => (after_operand, after_operand),
            TokenTree::Punct(_) => (false, false),
        };
        after_operand = is_operand;
        shows_exit
    })
}
