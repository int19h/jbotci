/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use bityzba_contract_syntax::{
    KnownMacro, known_macro, path_is_ident, unraw, visible_exit_in, visit_evaluated_arguments,
};
use proc_macro2::{Ident, Span, TokenStream};
use quote::ToTokens;
use syn::{
    Attribute, Expr, ExprAsync, ExprCall, ExprClosure, ExprTry, Item, Lifetime, Macro, ReturnType,
    Stmt, Type,
    spanned::Spanned,
    visit_mut::{self as visitor, VisitMut, visit_block_mut, visit_expr_mut},
};

use crate::implementation::{Contract, ContractMode, ContractType, FuncWithContracts};

/// Substitution for `old()` expressions.
#[derive(Debug, Clone)]
pub(crate) struct OldExpr {
    /// Binding for the captured value.
    binding: Ident,
    /// Type witness for a disabled expensive capture.
    marker: Ident,
    /// Expression to be evaluated.
    pub(crate) expr: Expr,
}

/// Extract calls to the pseudo-function `old()` in post-conditions,
/// which evaluates an expression in a context *before* the
/// to-be-checked-function is executed.
pub(crate) fn extract_old_calls(contracts: &mut [Contract]) {
    struct OldExtractor {
        last_id: usize,
        olds: Vec<OldExpr>,
    }

    // if the call is a call to old() then the argument will be
    // returned.
    fn get_old_data(call: &ExprCall) -> Option<Expr> {
        // must have only one argument
        if call.args.len() != 1 {
            return None;
        }

        if let Expr::Path(path) = &*call.func {
            if path.qself.is_none() && path_is_ident(&path.path, "old") {
                Some(call.args[0].clone())
            } else {
                None
            }
        } else {
            None
        }
    }

    impl visitor::VisitMut for OldExtractor {
        fn visit_expr_mut(&mut self, expr: &mut Expr) {
            if let Expr::Call(call) = expr {
                if let Some(mut old_arg) = get_old_data(call) {
                    // if it's a call to old() then add to list of
                    // old expressions and continue to check the
                    // argument.

                    self.visit_expr_mut(&mut old_arg);

                    let id = self.last_id;
                    self.last_id += 1;

                    // The names stay in the macro's own name context, so a user
                    // name cannot collide with them. They point at the `old(...)`
                    // call, so the compiler reports a type error there.
                    let span = Span::mixed_site().located_at(expr.span());
                    let binding = Ident::new(&format!("__contract_old_{id}"), span);
                    let marker = Ident::new(&format!("__contract_old_{id}_marker"), span);

                    *expr = syn::parse_quote!(#binding);
                    self.olds.push(OldExpr {
                        binding,
                        marker,
                        expr: old_arg,
                    });
                } else {
                    // otherwise continue visiting the expression call
                    visitor::visit_expr_call_mut(self, call);
                }
            } else {
                visitor::visit_expr_mut(self, expr);
            }
        }
    }

    let mut last_id = 0;

    for contract in contracts {
        if contract.ty != ContractType::Ensures {
            continue;
        }

        for (assertion, old_exprs) in contract
            .assertions
            .iter_mut()
            .zip(contract.old_assertions.iter_mut())
        {
            let mut extractor = OldExtractor {
                last_id,
                olds: vec![],
            };
            extractor.visit_expr_mut(assertion);
            last_id = extractor.last_id;
            *old_exprs = extractor.olds;
        }
    }
}

fn get_assert_macro(
    ctype: ContractType, // only Pre/Post allowed.
    mode: ContractMode,
    span: Span,
) -> Ident {
    assert!(
        ctype != ContractType::Invariant,
        "expected Invariant to be narrowed down to Pre/Post"
    );
    match mode {
        ContractMode::Always | ContractMode::Expensive => Ident::new("assert", span),
        ContractMode::Test => Ident::new("debug_assert", span),
        ContractMode::Disabled => {
            unreachable!("disabled contracts are removed before code generation")
        }
    }
}

// A statement that binds an `old(...)` value points at the captured
// expression, as before the generated names had their own context. The
// compiler then reports a moved value or a type error at that expression.
fn old_statement_span(old: &OldExpr) -> Span {
    Span::call_site().located_at(old.expr.span())
}

// Keep helper items in their own blocks so their names stay out of user expressions.
fn disabled_old_binding(old: &OldExpr) -> TokenStream {
    let binding = &old.binding;
    let marker = &old.marker;
    quote::quote_spanned! { old_statement_span(old)=>
        let #binding = {
            fn __bityzba_expensive_contract_old_value<T>(
                _: ::core::marker::PhantomData<T>,
            ) -> T {
                ::core::panic!("disabled expensive contract old() value was evaluated")
            }
            __bityzba_expensive_contract_old_value(#marker)
        };
    }
}

fn expensive_old_binding(old: &OldExpr, previous_expensive_olds: &[OldExpr]) -> TokenStream {
    let binding = &old.binding;
    let marker = &old.marker;
    let expr = &old.expr;
    let previous_old_bindings = previous_expensive_olds.iter().map(disabled_old_binding);

    quote::quote_spanned! { old_statement_span(old)=>
        #[cfg(feature = "expensive_contracts")]
        let #binding = #expr;

        #[cfg(not(feature = "expensive_contracts"))]
        #[allow(clippy::redundant_closure)]
        let #marker = if false {
            #(#previous_old_bindings)*
            ({
                fn __bityzba_expensive_contract_old_marker<
                    T,
                    F: ::core::ops::FnOnce() -> T,
                >(
                    _: F,
                ) -> ::core::marker::PhantomData<T> {
                    ::core::marker::PhantomData
                }
                __bityzba_expensive_contract_old_marker
            })(|| #expr)
        } else {
            ::core::marker::PhantomData
        };
    }
}

fn expensive_typecheck(exec_expr: &Expr, old_exprs: &[OldExpr]) -> TokenStream {
    let old_bindings = old_exprs.iter().map(disabled_old_binding);

    quote::quote! {
        #[allow(
            clippy::assertions_on_constants,
            clippy::nonminimal_bool,
            unreachable_code,
            unused_variables
        )]
        {
            if false {
                #(#old_bindings)*
                let _: ::core::primitive::bool = #exec_expr;
            }
        }
    }
}

/// Generate the resulting code for this function by inserting assertions.
pub(crate) fn generate(mut func: FuncWithContracts, docs: Vec<Attribute>) -> TokenStream {
    let func_name = unraw(&func.function.sig.ident).to_string();

    // creates an assertion appropriate for the current mode
    let make_assertion = |mode: ContractMode,
                          ctype: ContractType,
                          display: TokenStream,
                          exec_expr: &Expr,
                          old_exprs: &[OldExpr],
                          desc: &str| {
        let span = display.span();
        let mut result = TokenStream::new();

        let format_args = quote::quote_spanned! { span=>
            ::core::concat!(#desc, ": ", ::core::stringify!(#display))
        };

        let assert_macro = get_assert_macro(ctype, mode, span);
        result.extend(quote::quote_spanned! { span=>
            #[allow(clippy::assertions_on_constants, clippy::nonminimal_bool)] {
                ::core::#assert_macro!(#exec_expr, "{}", #format_args);
            }
        });

        if mode == ContractMode::Test {
            quote::quote_spanned! { span=>
              #[cfg(test)] {
                #result
              }
            }
        } else if mode == ContractMode::Expensive {
            let typecheck = expensive_typecheck(exec_expr, old_exprs);

            quote::quote_spanned! { span=>
              #[cfg(feature = "expensive_contracts")] {
                #result
              }

              #[cfg(not(feature = "expensive_contracts"))] {
                #typecheck
              }
            }
        } else {
            result
        }
    };

    //
    // generate assertion code for pre-conditions
    //

    let pre = func
        .contracts
        .iter()
        .filter(|c| c.ty == ContractType::Requires || c.ty == ContractType::Invariant)
        .flat_map(|c| {
            let contract_type_name = if c.ty == ContractType::Invariant {
                format!("{} (as pre-condition)", c.ty.message_name())
            } else {
                c.ty.message_name().to_string()
            };

            let desc = if let Some(desc) = c.desc.as_ref() {
                format!("{} of {} violated: {}", contract_type_name, func_name, desc)
            } else {
                format!("{} of {} violated", contract_type_name, func_name)
            };

            c.assertions
                .iter()
                .zip(c.streams.iter())
                .map(move |(expr, display)| {
                    let mode = c.mode.final_mode();

                    make_assertion(
                        mode,
                        ContractType::Requires,
                        display.clone(),
                        expr,
                        &[],
                        &desc.clone(),
                    )
                })
        })
        .collect::<TokenStream>();

    //
    // generate assertion code for post-conditions
    //

    let post = func
        .contracts
        .iter()
        .filter(|c| c.ty == ContractType::Ensures || c.ty == ContractType::Invariant)
        .flat_map(|c| {
            let contract_type_name = if c.ty == ContractType::Invariant {
                format!("{} (as post-condition)", c.ty.message_name())
            } else {
                c.ty.message_name().to_string()
            };

            let desc = if let Some(desc) = c.desc.as_ref() {
                format!("{} of {} violated: {}", contract_type_name, func_name, desc)
            } else {
                format!("{} of {} violated", contract_type_name, func_name)
            };

            c.assertions
                .iter()
                .zip(c.streams.iter())
                .zip(c.old_assertions.iter())
                .map(move |((expr, display), old_exprs)| {
                    let mode = c.mode.final_mode();

                    make_assertion(
                        mode,
                        ContractType::Ensures,
                        display.clone(),
                        expr,
                        old_exprs,
                        &desc.clone(),
                    )
                })
        })
        .collect::<TokenStream>();

    //
    // bind "old()" expressions
    //

    let olds = {
        let mut toks = TokenStream::new();
        let mut previous_expensive_olds = Vec::new();

        for contract in &func.contracts {
            let mode = contract.mode.final_mode();

            for old_exprs in &contract.old_assertions {
                for old in old_exprs {
                    if mode == ContractMode::Expensive {
                        toks.extend(expensive_old_binding(old, &previous_expensive_olds));
                        previous_expensive_olds.push(old.clone());
                    } else {
                        let name = &old.binding;
                        let expr = &old.expr;

                        toks.extend(quote::quote_spanned! { old_statement_span(old)=>
                            let #name = #expr;
                        });
                    }
                }
            }
        }

        toks
    };

    // A function without an exit contract has nothing to run after the body, so
    // statements stay as the author wrote them.
    let inner = if func
        .contracts
        .iter()
        .all(|contract| contract.ty == ContractType::Requires)
    {
        let statements = &func.function.block.stmts;
        quote::quote! {
            #pre
            #(#statements)*
        }
    } else {
        let result = Ident::new("ret", Span::call_site());
        let body = bind_result(&func, &result);
        quote::quote! {
            #pre
            #olds
            #body
            #post
            #result
        }
    };
    // Keep the source span on the braces so rustc can report unused items.
    // Contract tokens retain their own spans and macro hygiene.
    let mut new_block = proc_macro2::Group::new(proc_macro2::Delimiter::Brace, inner);
    new_block.set_span(func.function.block.brace_token.span.join());

    // insert documentation attributes

    func.function.attrs.extend(docs);

    // replace the old function body with the new one

    *func.function.block = syn::parse_quote!(#new_block);

    func.function.into_token_stream()
}

/// Bind the result of the body, and send each exit that leaves the function to
/// the end of that binding, where the exit contracts run.
fn bind_result(func: &FuncWithContracts, result: &Ident) -> TokenStream {
    let binding_type = match &func.function.sig.output {
        ReturnType::Type(_, return_type) => {
            let mut return_type = return_type.clone();
            ImplEraser.visit_type_mut(&mut return_type);
            Some(return_type)
        }
        ReturnType::Default => None,
    };
    let label = Lifetime::new("'run", Span::mixed_site());
    let rewrite = |propagation: Propagation| {
        let mut block = func.function.block.clone();
        let mut rewriter = ExitRewriter {
            label: &label,
            return_type: binding_type.as_deref(),
            propagation,
            propagation_found: false,
        };
        visit_block_mut(&mut rewriter, &mut block);
        let annotation = binding_type.as_ref().map(|ty| quote::quote!(: #ty));
        (
            quote::quote!(let #result #annotation = #label: #block;),
            rewriter.propagation_found,
        )
    };

    let (checked, propagation_found) = rewrite(Propagation::Jump);
    let Some(condition) = exit_contracts_condition(func) else {
        return checked;
    };
    if !propagation_found {
        return checked;
    }
    // The exit contracts of this build can be off. Then a `?` has no check to
    // run, and it stays as the author wrote it. The result still needs its
    // name, because the compiler checks the types of the contracts.
    let (unchecked, _) = rewrite(Propagation::Keep);
    quote::quote! {
        #[cfg(#condition)]
        #checked
        #[cfg(not(#condition))]
        #unchecked
    }
}

/// State when an exit contract runs. `None` means always.
fn exit_contracts_condition(func: &FuncWithContracts) -> Option<TokenStream> {
    let has_mode = |mode: ContractMode| {
        func.contracts.iter().any(|contract| {
            contract.ty != ContractType::Requires && contract.mode.final_mode() == mode
        })
    };
    if has_mode(ContractMode::Always) {
        return None;
    }
    let expensive =
        has_mode(ContractMode::Expensive).then(|| quote::quote!(feature = "expensive_contracts",));
    let test = has_mode(ContractMode::Test).then(|| quote::quote!(test,));
    Some(quote::quote!(any(#expensive #test)))
}

/// What the rewrite does with a `?` and with the exits inside macro calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Propagation {
    Jump,
    Keep,
}

/// Turn each exit of the function body into a `break` to the label.
struct ExitRewriter<'body> {
    label: &'body Lifetime,
    return_type: Option<&'body Type>,
    propagation: Propagation,
    propagation_found: bool,
}

impl ExitRewriter<'_> {
    /// Write `operand?` as the compiler does, but leave through the label.
    ///
    /// The operand stays in the scrutinee of a `match`, so its temporaries live
    /// to the end of the statement, as they do with `?`. The parentheses are
    /// necessary because `let ... else` refuses an initializer that ends with a
    /// brace.
    ///
    /// The `match` covers the source text of the whole expression, and it keeps
    /// the context of that text. The compiler then reports an unused value there
    /// and not at the contract attribute.
    fn propagate(&self, exit: &ExprTry) -> Expr {
        let label = self.label;
        let operand = &exit.expr;
        let question = exit.question_token.span;
        let span = Span::mixed_site().located_at(question);
        let keyword = syn::token::Match(exit.span());
        let value = Ident::new("value", span.located_at(exit.span()));
        // The conversion keeps the context of the source text too, so a `From`
        // that records its caller sees the line of the `?`. Its argument has the
        // same context, or the compiler reports a missing `From` at the
        // attribute. No user code is in the scope of this name.
        let residual = Ident::new("__bityzba_residual", question);
        let convert = quote::quote_spanned! { question=>
            ::bityzba::__private::FromResidual::__bityzba_from_residual(#residual)
        };
        let arms = quote::quote_spanned! { span=>
            #[allow(unreachable_code)]
            ::core::ops::ControlFlow::Continue(#value) => #value,
            #[allow(unreachable_code)]
            ::core::ops::ControlFlow::Break(#residual) => break #label #convert,
        };
        let mut arms = proc_macro2::Group::new(proc_macro2::Delimiter::Brace, arms);
        arms.set_span(question);
        let jump = quote::quote_spanned! { span=>
            #keyword ::bityzba::__private::Branch::__bityzba_branch(#operand) #arms
        };
        Expr::Paren(syn::ExprParen {
            attrs: exit.attrs.clone(),
            paren_token: syn::token::Paren(span.located_at(exit.span())),
            expr: Box::new(Expr::Verbatim(jump)),
        })
    }

    /// Catch the `return` of a macro that always returns.
    fn catch_return(&self, attrs: &[Attribute], call: &Macro) -> Expr {
        let label = self.label;
        let return_type = self
            .return_type
            .map_or_else(|| quote::quote!(()), ToTokens::to_token_stream);
        syn::parse_quote!(#(#attrs)* break #label (|| -> #return_type { #call })())
    }

    fn catches(&self, call: &Macro) -> bool {
        self.propagation == Propagation::Jump && known_macro(call) == Some(KnownMacro::Returns)
    }
}

impl VisitMut for ExitRewriter<'_> {
    fn visit_expr_mut(&mut self, node: &mut Expr) {
        visit_expr_mut(self, node);

        match node {
            Expr::Return(exit) => {
                *node = Expr::Break(syn::ExprBreak {
                    attrs: std::mem::take(&mut exit.attrs),
                    break_token: syn::token::Break(exit.return_token.span),
                    label: Some(self.label.clone()),
                    expr: exit.expr.take(),
                });
            }
            Expr::Try(exit) if self.propagation == Propagation::Jump => {
                self.propagation_found = true;
                *node = self.propagate(exit);
            }
            Expr::Macro(call) if self.catches(&call.mac) => {
                self.propagation_found = true;
                *node = self.catch_return(&call.attrs, &call.mac);
            }
            _ => {}
        }
    }

    fn visit_stmt_mut(&mut self, node: &mut Stmt) {
        if let Stmt::Macro(call) = node
            && self.catches(&call.mac)
        {
            self.propagation_found = true;
            *node = Stmt::Expr(
                self.catch_return(&call.attrs, &call.mac),
                Some(Default::default()),
            );
            return;
        }
        visitor::visit_stmt_mut(self, node);
    }

    fn visit_macro_mut(&mut self, call: &mut Macro) {
        if self.propagation == Propagation::Keep
            || known_macro(call) != Some(KnownMacro::RunsArguments)
        {
            return;
        }
        let mut rewritten = false;
        let arguments = visit_evaluated_arguments(call, |argument| {
            if visible_exit_in(argument) {
                rewritten = true;
                self.visit_expr_mut(argument);
            }
        });
        // Input without an exit keeps its exact tokens. The contract scanner
        // reports an exit in input that does not parse.
        if rewritten && let Ok(arguments) = arguments {
            self.propagation_found = true;
            call.tokens = arguments;
        }
    }

    // These own their `?` and their `return`.
    fn visit_expr_closure_mut(&mut self, _node: &mut ExprClosure) {}
    fn visit_expr_async_mut(&mut self, _node: &mut ExprAsync) {}
    fn visit_item_mut(&mut self, _node: &mut Item) {}
}

/// Replace each `impl Trait` with `_`, because a binding cannot name it.
struct ImplEraser;

impl VisitMut for ImplEraser {
    fn visit_type_mut(&mut self, node: &mut Type) {
        if matches!(node, Type::ImplTrait(_)) {
            *node = syn::parse_quote!(_);
        } else {
            visitor::visit_type_mut(self, node);
        }
    }
}
