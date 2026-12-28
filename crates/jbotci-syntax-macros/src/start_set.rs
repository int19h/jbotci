//! First tokens a strict rule can consume, for rules whose failure is a one-token mismatch.
//!
//! A rule with no proven set is left out of the match. The parser then runs that rule as before.

use std::collections::{BTreeMap, BTreeSet};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use bityzba_contract_syntax::unraw;
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Expr, ExprCall, ExprMethodCall, Ident};

use super::{
    AliasRule, ChainExpr, EnumRule, NodeRule, ParserExpr, Rule, TerminalRule, VectorExpr,
    VectorItem, call_name, choice_alternative_exprs, path_expr_last_segment,
};

#[invariant(::Cmavo(name) => !name.is_empty())]
#[invariant(::Selmaho(name) => !name.is_empty())]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Atom {
    Cmavo(String),
    Selmaho(String),
}

#[invariant(::Proven(atoms) => !atoms.is_empty())]
#[derive(Clone, Debug, PartialEq, Eq)]
enum Head {
    /// The rule may succeed without consuming, or a path is not proved.
    Unknown,
    /// Every success consumes one token in this set. Outside the set, failure is a one-token mismatch.
    Proven(BTreeSet<Atom>),
}

#[invariant(true)]
struct Prover<'a> {
    rules: BTreeMap<String, &'a Rule>,
    memo: BTreeMap<String, Head>,
    stack: Vec<String>,
}

impl<'a> Prover<'a> {
    #[requires(true)]
    #[ensures(true)]
    fn new(rules: &'a [Rule]) -> Self {
        let rules = rules
            .iter()
            .map(|rule| (unraw(rule.name()).to_string(), rule))
            .collect();
        Self {
            rules,
            memo: BTreeMap::new(),
            stack: Vec::new(),
        }
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn prove_rule(&mut self, name: &str) -> Head {
        if let Some(head) = self.memo.get(name) {
            return head.clone();
        }
        if self.stack.iter().any(|stacked| stacked == name) {
            // A cycle in the head is not proved. Do not store that miss as the rule's result.
            return new!(Head::Unknown);
        }
        self.stack.push(name.to_owned());
        let head = self.prove_body(name);
        self.stack.pop();
        self.memo.insert(name.to_owned(), head.clone());
        head
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn prove_body(&mut self, name: &str) -> Head {
        let Some(rule) = self.rules.get(name).copied() else {
            return new!(Head::Unknown);
        };
        match rule {
            Rule::Alias(rule) => self.prove_alias(rule),
            Rule::Terminal(rule) => self.prove_terminal(rule),
            Rule::Struct(rule) => self.prove_struct(rule),
            Rule::Enum(rule) => self.prove_enum(rule),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_alias(&mut self, rule: &AliasRule) -> Head {
        self.prove_parser(&rule.parser)
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_terminal(&mut self, rule: &TerminalRule) -> Head {
        self.prove_parser(&rule.parser.parser)
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_struct(&mut self, rule: &NodeRule) -> Head {
        let plan = rule.field_plan();
        let entries = plan.parser_entries();
        match entries.first() {
            Some(entry) => self.prove_parser(&entry.field.parser),
            None => new!(Head::Unknown),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_enum(&mut self, rule: &EnumRule) -> Head {
        // Feature gates stay in the union. A disabled arm fails like a first-token mismatch,
        // or the choice skips it. A token outside every arm is rejected either way.
        let heads = rule
            .branches
            .iter()
            .map(|branch| self.prove_rule(&unraw(&branch.name).to_string()))
            .collect();
        union(heads)
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_parser(&mut self, expr: &ParserExpr) -> Head {
        match expr {
            ParserExpr::Rust(expr) => self.prove_rust(expr),
            ParserExpr::Vector(expr) => self.prove_vector(expr),
            ParserExpr::Chain(expr) => self.prove_chain(expr),
            ParserExpr::Postfix {
                receiver,
                method,
                args,
            } => self.prove_postfix(receiver, method, args),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_vector(&mut self, expr: &VectorExpr) -> Head {
        match expr.items.first() {
            Some(item) => self.prove_vector_item(item),
            None => new!(Head::Unknown),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_vector_item(&mut self, item: &VectorItem) -> Head {
        match item {
            VectorItem::One(expr)
            | VectorItem::Spread(expr)
            | VectorItem::OneOrMore(expr)
            | VectorItem::OneOrMoreSpread(expr) => self.prove_parser(expr),
            VectorItem::ZeroOrMore(_)
            | VectorItem::ZeroOrMoreSpread(_)
            | VectorItem::Assert { .. } => new!(Head::Unknown),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_chain(&mut self, expr: &ChainExpr) -> Head {
        self.prove_parser(&expr.first)
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_postfix(&mut self, receiver: &ParserExpr, method: &Ident, args: &[Expr]) -> Head {
        let name = unraw(method).to_string();
        if let ("preceded_by", [prefix]) = (name.as_str(), args) {
            self.prove_rust(prefix)
        } else if receiver_starts_method(&name, args.len()) {
            self.prove_parser(receiver)
        } else {
            new!(Head::Unknown)
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_rust(&mut self, expr: &Expr) -> Head {
        match expr {
            Expr::Call(call) => self.prove_call(call),
            Expr::MethodCall(method) => self.prove_method(method),
            Expr::Path(path) => self.prove_path(path),
            Expr::Tuple(tuple) => match tuple.elems.first() {
                Some(first) => self.prove_rust(first),
                None => new!(Head::Unknown),
            },
            Expr::Array(array) => match array.elems.first() {
                Some(first) => self.prove_rust(first),
                None => new!(Head::Unknown),
            },
            _ => new!(Head::Unknown),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_path(&mut self, path: &syn::ExprPath) -> Head {
        if path.qself.is_some() || path.path.segments.len() != 1 {
            return new!(Head::Unknown);
        }
        let Some(segment) = path.path.segments.first() else {
            return new!(Head::Unknown);
        };
        let name = unraw(&segment.ident).to_string();
        if self.rules.contains_key(&name) {
            self.prove_rule(&name)
        } else {
            new!(Head::Unknown)
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_call(&mut self, call: &ExprCall) -> Head {
        let Some(function) = call_name(call) else {
            return new!(Head::Unknown);
        };
        if self.rules.contains_key(&function) {
            return self.prove_rule(&function);
        }
        match (function.as_str(), call.args.len()) {
            ("cmavo", 1) => atom_head(|name| new!(Atom::Cmavo(name)), &call.args[0]),
            ("selmaho", 1) => atom_head(|name| new!(Atom::Selmaho(name)), &call.args[0]),
            ("feature", 2) => self.prove_rust(&call.args[1]),
            ("boxed" | "arc", 1) => self.prove_rust(&call.args[0]),
            ("choice", 1) => union(
                choice_alternative_exprs(&call.args[0])
                    .into_iter()
                    .map(|expr| self.prove_rust(expr))
                    .collect(),
            ),
            ("choice", _) => union(call.args.iter().map(|expr| self.prove_rust(expr)).collect()),
            _ => new!(Head::Unknown),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_method(&mut self, method: &ExprMethodCall) -> Head {
        let name = unraw(&method.method).to_string();
        let argc = method.args.len();
        if receiver_starts_method(&name, argc)
            || matches!(
                (name.as_str(), argc),
                ("warn" | "not_next_selmaho" | "followed_by", 1)
            )
        {
            self.prove_rust(&method.receiver)
        } else {
            new!(Head::Unknown)
        }
    }
}

/// Whether both strict generators run the receiver first for this signature.
#[requires(true)]
#[ensures(true)]
fn receiver_starts_method(name: &str, argc: usize) -> bool {
    matches!(
        (name, argc),
        ("ignored" | "wf" | "prohibited_wf", 0)
            | (
                "elidable_terminator"
                    | "recursive_output"
                    | "reject_output"
                    | "map_to"
                    | "ignore_then"
                    | "wf_when",
                1
            )
            | ("project", 3)
    )
}

#[requires(true)]
#[ensures(true)]
fn atom_head(kind: impl FnOnce(String) -> Atom, expr: &Expr) -> Head {
    let Some(name) = path_expr_last_segment(expr) else {
        return new!(Head::Unknown);
    };
    if name.is_empty() {
        return new!(Head::Unknown);
    }
    let mut atoms = BTreeSet::new();
    atoms.insert(kind(name));
    new!(Head::Proven(atoms))
}

#[requires(true)]
#[ensures(true)]
fn union(heads: Vec<Head>) -> Head {
    if heads.is_empty() {
        return new!(Head::Unknown);
    }
    let mut atoms = BTreeSet::new();
    for head in heads {
        match head.into_data() {
            data!(Head::Unknown) => return new!(Head::Unknown),
            data!(Head::Proven(set)) => atoms.extend(set),
        }
    }
    new!(Head::Proven(atoms))
}

#[requires(true)]
#[ensures(true)]
fn atom_tokens(atom: &Atom) -> TokenStream {
    let (kind, name) = match atom.as_data() {
        data!(Atom::Cmavo(name)) => ("Cmavo", name.as_str()),
        data!(Atom::Selmaho(name)) => ("Selmaho", name.as_str()),
    };
    let kind = format_ident!("{kind}");
    let name = Ident::new(name, Span::call_site());
    quote!(#kind(::jbotci_morphology::#kind::#name))
}

/// The match of rule names whose strict bodies have a proved consuming head.
#[requires(true)]
#[ensures(true)]
pub(super) fn expand_start_atoms(rules: &[Rule]) -> TokenStream {
    let mut prover = Prover::new(rules);
    let mut arms = Vec::new();
    let mut names = prover.rules.keys().cloned().collect::<Vec<_>>();
    names.sort();
    for name in names {
        let data!(Head::Proven(atoms)) = prover.prove_rule(&name).into_data() else {
            continue;
        };
        let atoms = atoms.iter().map(atom_tokens);
        arms.push(quote! {
            #name => Some(&[#(generated_runtime::StartAtom::#atoms),*])
        });
    }
    quote! {
        #[bityzba::requires(true)]
        #[bityzba::ensures(true)]
        pub(crate) fn strict_start_atoms(
            name: &str,
        ) -> Option<&'static [generated_runtime::StartAtom]> {
            match name {
                #(#arms,)*
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn method_signatures_match_the_generator() {
        // A known name with an extra argument is unknown in both representations.
        assert_unknown(prove_expr("cmavo(Be).wf(cmavo(Va))"));
        assert_unknown(prove_parser_source("[cmavo(Be)].wf(cmavo(Va))"));
        for signature in [
            "ignored()",
            "wf()",
            "prohibited_wf()",
            "elidable_terminator(Beho)",
            "recursive_output(term)",
            "reject_output(reject)",
            "map_to(term)",
            "ignore_then(cmavo(Va))",
            "wf_when(free)",
            "project(a, b, c)",
        ] {
            assert_cmavo(prove_expr(&format!("cmavo(Be).{signature}")), "Be");
            assert_cmavo(
                prove_parser_source(&format!("[cmavo(Be)].{signature}")),
                "Be",
            );
        }
        assert_cmavo(
            prove_parser_source("[cmavo(Va)].preceded_by(cmavo(Be))"),
            "Be",
        );
        assert_unknown(prove_expr("cmavo(Va).preceded_by(cmavo(Be))"));
        for signature in [
            "warn(ExperimentalConstruct::Marker)",
            "not_next_selmaho(Va)",
            "followed_by(cmavo(Va))",
        ] {
            assert_cmavo(prove_expr(&format!("cmavo(Be).{signature}")), "Be");
            assert_unknown(prove_parser_source(&format!("[cmavo(Be)].{signature}")));
        }
        for signature in ["project(a, b)", "new_method()", "lookahead()"] {
            assert_unknown(prove_expr(&format!("cmavo(Be).{signature}")));
            assert_unknown(prove_parser_source(&format!("[cmavo(Be)].{signature}")));
        }
        assert_unknown(prove_expr("(cmavo(Be))"));
        let inner: Expr = syn::parse_str("cmavo(Be)").expect("cmavo expression");
        let grouped = Expr::Group(syn::ExprGroup {
            attrs: Vec::new(),
            group_token: syn::token::Group::default(),
            expr: Box::new(inner),
        });
        assert_unknown(prove_expr_value(&grouped));
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_expr(source: &str) -> Head {
        let expr: Expr = syn::parse_str(source).expect("expression");
        prove_expr_value(&expr)
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_expr_value(expr: &Expr) -> Head {
        let mut prover = Prover::new(&[]);
        prover.prove_rust(expr)
    }

    #[requires(true)]
    #[ensures(true)]
    fn prove_parser_source(source: &str) -> Head {
        let expr: ParserExpr = syn::parse_str(source).expect("parser expression");
        let mut prover = Prover::new(&[]);
        prover.prove_parser(&expr)
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_unknown(head: Head) {
        let data!(Head::Unknown) = head.into_data() else {
            panic!("expected an unknown head");
        };
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn assert_cmavo(head: Head, name: &str) {
        let data!(Head::Proven(atoms)) = head.into_data() else {
            panic!("expected a proved head for {name}");
        };
        assert_eq!(atoms, BTreeSet::from([new!(Atom::Cmavo(name.to_owned()))]));
    }
}
