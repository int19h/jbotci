//! Storage lowering for generated model fields. Parser results retain their
//! declared types; this plan changes both the stored type and its constructor
//! value together, without changing rule calls or recovery checkpoints.

use std::collections::BTreeSet;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, requires};
use bityzba_contract_syntax::unraw;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Expr, GenericArgument, PathArguments, Type, parse_quote};

#[invariant(action.accepts_source(source), "lowering action must match the source type and child positions")]
#[derive(Clone)]
pub(super) struct Containment {
    source: Type,
    action: Action,
}

#[invariant(::Tuple => true)]
#[invariant(::Array => true)]
#[invariant(::Unary => true)]
#[invariant(::Binary => true)]
#[invariant(::SmallVector => true)]
#[derive(Clone)]
enum Action {
    Identity,
    Share,
    Tuple {
        elements: Vec<Containment>,
    },
    Array {
        element: Box<Containment>,
    },
    Unary {
        kind: UnaryWrapper,
        inner: Box<Containment>,
    },
    Binary {
        kind: BinaryWrapper,
        first: Box<Containment>,
        second: Box<Containment>,
    },
    SmallVector {
        nonempty: bool,
        element: Box<Containment>,
        capacity: Box<Expr>,
    },
}

#[invariant(true)]
#[derive(Clone, Copy)]
enum UnaryWrapper {
    Arc,
    Box,
    Option,
    Vec,
    Vec1,
}

#[invariant(true)]
#[derive(Clone, Copy)]
enum BinaryWrapper {
    Chain,
    WithFreeModifiers,
}

impl Action {
    // The complete relation is structural: child plans retain the corresponding
    // parser-result types even when their storage policy changes. Keeping this
    // check at the validated plan boundary also protects constructor lowering.
    #[requires(true)]
    #[ensures(true)]
    fn accepts_source(&self, source: &Type) -> ::core::primitive::bool {
        match (self, source) {
            (Self::Identity | Self::Share, _) => true,
            (Self::Tuple { elements }, Type::Tuple(tuple)) => {
                elements.len() == tuple.elems.len()
                    && elements
                        .iter()
                        .zip(&tuple.elems)
                        .all(|(plan, ty)| plan.source == *ungroup_type(ty))
            }
            (Self::Array { element }, Type::Array(array)) => {
                element.source == *ungroup_type(&array.elem)
            }
            (Self::Unary { kind, inner }, Type::Path(path)) if path.qself.is_none() => {
                let Some(segment) = path.path.segments.last() else {
                    return false;
                };
                let expected = match kind {
                    UnaryWrapper::Arc => "Arc",
                    UnaryWrapper::Box => "Box",
                    UnaryWrapper::Option => "Option",
                    UnaryWrapper::Vec => "Vec",
                    UnaryWrapper::Vec1 => "Vec1",
                };
                let PathArguments::AngleBracketed(args) = &segment.arguments else {
                    return false;
                };
                unraw(&segment.ident) == expected
                    && args.args.len() == 1
                    && matches!(&args.args[0], GenericArgument::Type(ty) if inner.source == *ungroup_type(ty))
            }
            (
                Self::Binary {
                    kind,
                    first,
                    second,
                },
                Type::Path(path),
            ) if path.qself.is_none() => {
                let Some(segment) = path.path.segments.last() else {
                    return false;
                };
                let expected = match kind {
                    BinaryWrapper::Chain => "Chain",
                    BinaryWrapper::WithFreeModifiers => "WithFreeModifiers",
                };
                let PathArguments::AngleBracketed(args) = &segment.arguments else {
                    return false;
                };
                if unraw(&segment.ident) != expected || !(1..=2).contains(&args.args.len()) {
                    return false;
                }
                let first_matches = matches!(&args.args[0], GenericArgument::Type(ty) if first.source == *ungroup_type(ty));
                let second_matches = if args.args.len() == 2 {
                    matches!(&args.args[1], GenericArgument::Type(ty) if second.source == *ungroup_type(ty))
                } else {
                    matches!(kind, BinaryWrapper::WithFreeModifiers)
                        && super::simple_type_ident(&second.source)
                            .is_some_and(|name| unraw(name) == "FreeModifierSyntax")
                };
                first_matches && second_matches
            }
            (
                Self::SmallVector {
                    nonempty,
                    element,
                    capacity,
                },
                Type::Path(path),
            ) if path.qself.is_none() => {
                let Some(segment) = path.path.segments.last() else {
                    return false;
                };
                let PathArguments::AngleBracketed(args) = &segment.arguments else {
                    return false;
                };
                unraw(&segment.ident) == if *nonempty { "SmallVec1" } else { "SmallVec" }
                    && args.args.len() == 1
                    && matches!(&args.args[0], GenericArgument::Type(Type::Array(array)) if element.source == *ungroup_type(&array.elem) && **capacity == array.len)
            }
            _ => false,
        }
    }
}

#[requires(true)]
#[ensures(!matches!(ret, Type::Paren(_) | Type::Group(_)))]
fn ungroup_type(mut ty: &Type) -> &Type {
    loop {
        match ty {
            Type::Paren(paren) => ty = &paren.elem,
            Type::Group(group) => ty = &group.elem,
            _ => return ty,
        }
    }
}

impl Containment {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new(source: &Type, nodes: &BTreeSet<String>) -> Self {
        // Parentheses/grouping do not introduce a storage boundary. Normalize
        // them before planning so they cannot hide a generated node.
        match source {
            Type::Paren(paren) => return Self::new(&paren.elem, nodes),
            Type::Group(group) => return Self::new(&group.elem, nodes),
            _ => {}
        }
        let action = if super::simple_type_ident(source)
            .is_some_and(|name| nodes.contains(&unraw(&name).to_string()))
        {
            Action::Share
        } else {
            match source {
                Type::Tuple(tuple) => Action::Tuple {
                    elements: tuple.elems.iter().map(|ty| Self::new(ty, nodes)).collect(),
                },
                Type::Array(array) => Action::Array {
                    element: Box::new(Self::new(&array.elem, nodes)),
                },
                Type::Path(path) if path.qself.is_none() => {
                    match path.path.segments.last().and_then(|segment| {
                        let PathArguments::AngleBracketed(args) = &segment.arguments else {
                            return None;
                        };
                        let mut args = args.args.iter();
                        let GenericArgument::Type(first) = args.next()? else {
                            return None;
                        };
                        let name = unraw(&segment.ident).to_string();
                        let kind = match name.as_str() {
                            "Arc" => Some(UnaryWrapper::Arc),
                            "Box" => Some(UnaryWrapper::Box),
                            "Option" => Some(UnaryWrapper::Option),
                            "Vec" => Some(UnaryWrapper::Vec),
                            "Vec1" => Some(UnaryWrapper::Vec1),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            if args.next().is_some() {
                                return None;
                            }
                            let mut inner = Self::new(first, nodes);
                            // A direct Arc already shares its node; deeper
                            // containers still need their own node lowering.
                            if matches!(kind, UnaryWrapper::Arc)
                                && matches!(inner.action, Action::Share)
                            {
                                inner = inner.with_data(data! { action: Action::Identity });
                            }
                            return Some(Action::Unary {
                                kind,
                                inner: Box::new(inner),
                            });
                        }
                        if matches!(name.as_str(), "SmallVec" | "SmallVec1") {
                            let Type::Array(array) = first else {
                                return None;
                            };
                            if args.next().is_some() {
                                return None;
                            }
                            return Some(Action::SmallVector {
                                nonempty: name == "SmallVec1",
                                element: Box::new(Self::new(&array.elem, nodes)),
                                capacity: Box::new(array.len.clone()),
                            });
                        }
                        let kind = match name.as_str() {
                            "Chain" => BinaryWrapper::Chain,
                            "WithFreeModifiers" => BinaryWrapper::WithFreeModifiers,
                            _ => return None,
                        };
                        let second = match args.next() {
                            Some(GenericArgument::Type(second)) => Self::new(second, nodes),
                            None if matches!(kind, BinaryWrapper::WithFreeModifiers) => {
                                Self::new(&parse_quote!(FreeModifierSyntax), nodes)
                            }
                            _ => return None,
                        };
                        if args.next().is_some() {
                            return None;
                        }
                        Some(Action::Binary {
                            kind,
                            first: Box::new(Self::new(first, nodes)),
                            second: Box::new(second),
                        })
                    }) {
                        Some(action) => action,
                        None => Action::Identity,
                    }
                }
                _ => Action::Identity,
            }
        };
        Self::from_data(data!(Containment {
            source: source.clone(),
            action,
        }))
    }

    #[requires(true)]
    #[ensures(!ret.changes())]
    #[cfg(test)]
    pub(super) fn identity(source: &Type) -> Self {
        Self::from_data(data!(Containment {
            source: source.clone(),
            action: Action::Identity,
        }))
    }
}

impl ContainmentData {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn changes(&self) -> ::core::primitive::bool {
        match &self.action {
            Action::Identity => false,
            Action::Share => true,
            Action::Tuple { elements } => elements.iter().any(|element| element.changes()),
            Action::Array { element } => element.changes(),
            Action::Unary { inner, .. } => inner.changes(),
            Action::Binary { first, second, .. } => first.changes() || second.changes(),
            Action::SmallVector { element, .. } => element.changes(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn stored_type(&self) -> Type {
        let mut ty = self.source.clone();
        match (&self.action, &mut ty) {
            (Action::Share, _) => parse_quote!(::std::sync::Arc<#ty>),
            (Action::Tuple { elements }, Type::Tuple(tuple)) => {
                tuple.elems = elements
                    .iter()
                    .map(|element| element.stored_type())
                    .collect();
                ty
            }
            (Action::Array { element }, Type::Array(array)) => {
                *array.elem = element.stored_type();
                ty
            }
            (Action::Unary { inner, .. }, Type::Path(path)) => {
                let inner = inner.stored_type();
                path.path
                    .segments
                    .last_mut()
                    .expect("wrapper path")
                    .arguments = PathArguments::AngleBracketed(parse_quote!(<#inner>));
                ty
            }
            (Action::Binary { first, second, .. }, Type::Path(path)) => {
                let first = first.stored_type();
                let second = second.stored_type();
                path.path
                    .segments
                    .last_mut()
                    .expect("wrapper path")
                    .arguments = PathArguments::AngleBracketed(parse_quote!(<#first, #second>));
                ty
            }
            (
                Action::SmallVector {
                    element, capacity, ..
                },
                Type::Path(path),
            ) => {
                let element = element.stored_type();
                let capacity = &**capacity;
                path.path
                    .segments
                    .last_mut()
                    .expect("wrapper path")
                    .arguments =
                    PathArguments::AngleBracketed(parse_quote!(<[#element; #capacity]>));
                ty
            }
            _ => ty,
        }
    }

    /// `free_modifier_wrapper` names the strict or recovered wrapper constructor.
    /// Recovery has already happened; sharing a recovered node therefore wraps
    /// the entire Recovered value, including its prefix/error information.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn lower(
        &self,
        value: TokenStream,
        free_modifier_wrapper: &TokenStream,
    ) -> TokenStream {
        if !self.changes() {
            return value;
        }
        match &self.action {
            Action::Identity => value,
            Action::Share => quote!(::std::sync::Arc::new(#value)),
            Action::Tuple { elements } => {
                let names = (0..elements.len())
                    .map(|i| format_ident!("__contained_{i}"))
                    .collect::<Vec<_>>();
                let values = elements
                    .iter()
                    .zip(&names)
                    .map(|(plan, name)| plan.lower(quote!(#name), free_modifier_wrapper));
                quote!({ let (#(#names,)*) = #value; (#(#values,)*) })
            }
            Action::Array { element } => {
                let mapped = element.lower(quote!(__element), free_modifier_wrapper);
                quote!((#value).map(|__element| #mapped))
            }
            Action::Unary { kind, inner } => {
                let mapped = inner.lower(quote!(__element), free_modifier_wrapper);
                match kind {
                    UnaryWrapper::Arc => quote!({
                        let __element = ::std::sync::Arc::unwrap_or_clone(#value);
                        ::std::sync::Arc::new(#mapped)
                    }),
                    UnaryWrapper::Box => quote!({ let __element = *(#value); Box::new(#mapped) }),
                    UnaryWrapper::Option => quote!((#value).map(|__element| #mapped)),
                    UnaryWrapper::Vec => {
                        quote!((#value).into_iter().map(|__element| #mapped).collect::<Vec<_>>())
                    }
                    UnaryWrapper::Vec1 => quote!((#value).mapped(|__element| #mapped)),
                }
            }
            Action::SmallVector {
                nonempty, element, ..
            } => {
                let mapped = element.lower(quote!(__element), free_modifier_wrapper);
                if *nonempty {
                    quote!(::vec1::smallvec_v1::SmallVec1::try_from_vec(
                        (#value).into_vec().into_iter().map(|__element| #mapped).collect()
                    ).expect("containment lowering preserves nonempty sequences"))
                } else {
                    quote!((#value).into_iter().map(|__element| #mapped).collect::<::smallvec::SmallVec<_>>())
                }
            }
            Action::Binary {
                kind,
                first,
                second,
            } => match kind {
                BinaryWrapper::Chain => {
                    let first = first.lower(quote!(__first), free_modifier_wrapper);
                    let links = second.lower(quote!(__links), free_modifier_wrapper);
                    quote!({
                        let ::jbotci_tree::Chain { first: __first, links: __links } = #value;
                        ::jbotci_tree::Chain { first: #first, links: #links }
                    })
                }
                BinaryWrapper::WithFreeModifiers => {
                    let inner = first.lower(quote!(__value), free_modifier_wrapper);
                    let modifier = second.lower(quote!(__modifier), free_modifier_wrapper);
                    quote!({
                        let #free_modifier_wrapper { value: __value, free_modifiers: __modifiers } = #value;
                        #free_modifier_wrapper {
                            value: #inner,
                            free_modifiers: __modifiers.into_iter().map(|__modifier| #modifier).collect(),
                        }
                    })
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::ToTokens;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn containment_rejects_mismatched_source_and_plan() {
        for (source, action) in [
            (
                parse_quote!(Node),
                Action::Array {
                    element: Box::new(Containment::identity(&parse_quote!(Node))),
                },
            ),
            (
                parse_quote!(Option<Node>),
                Action::Unary {
                    kind: UnaryWrapper::Box,
                    inner: Box::new(Containment::identity(&parse_quote!(Node))),
                },
            ),
            (
                parse_quote!((Node, Token)),
                Action::Tuple {
                    elements: vec![
                        Containment::identity(&parse_quote!(Token)),
                        Containment::identity(&parse_quote!(Node)),
                    ],
                },
            ),
        ] {
            assert!(Containment::try_from_data(data!(Containment { source, action })).is_err());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nonempty_sequence_lowering_uses_cardinality_preserving_map() {
        let plan = Containment::new(
            &parse_quote!(vec1::Vec1<Node>),
            &BTreeSet::from(["Node".to_owned()]),
        );
        assert_eq!(
            plan.stored_type(),
            parse_quote!(vec1::Vec1<::std::sync::Arc<Node>>)
        );
        assert_eq!(
            plan.lower(quote!(input), &quote!(WithFreeModifiers))
                .to_string(),
            quote!((input).mapped(|__element| ::std::sync::Arc::new(__element))).to_string(),
        );
        // Check the collection API's ownership/cardinality guarantee with
        // non-Clone elements as well as the emitted call and stored type above.
        let input = vec1::vec1![
            Box::new(std::sync::Mutex::new(7)),
            Box::new(std::sync::Mutex::new(8))
        ];
        let addresses = input
            .iter()
            .map(|value| &**value as *const std::sync::Mutex<i32>)
            .collect::<Vec<_>>();
        let result = input.mapped(std::sync::Arc::new);
        assert_eq!(result.len(), 2);
        assert_eq!(
            result
                .iter()
                .map(|value| &***value as *const std::sync::Mutex<i32>)
                .collect::<Vec<_>>(),
            addresses
        );
    }

    /// Compile and execute the actual emitted expressions, including recovered
    /// inputs. Token-string comparisons cannot catch constructor/type drift.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lowered_values_compile_and_preserve_contents() {
        let nodes = BTreeSet::from(["Node".to_owned()]);
        let mut checks = Vec::new();
        for (source, input, expected, assertion) in [
            ("Node", "Node(7)", "Arc<Node>", "assert_eq!(result.0, 7);"),
            (
                "Arc<Node>",
                "Arc::new(Node(7))",
                "Arc<Node>",
                "assert_eq!(result.0, 7);",
            ),
            (
                "Box<Node>",
                "Box::new(Node(7))",
                "Box<Arc<Node>>",
                "assert_eq!(result.0, 7);",
            ),
            (
                "Option<Node>",
                "Some(Node(7))",
                "Option<Arc<Node>>",
                "assert_eq!(result.unwrap().0, 7);",
            ),
            (
                "Vec<Node>",
                "vec![Node(7), Node(8)]",
                "Vec<Arc<Node>>",
                "assert_eq!(result.iter().map(|n| n.0).collect::<Vec<_>>(), [7, 8]);",
            ),
            (
                "(u8, Node)",
                "(1u8, Node(7))",
                "(u8, Arc<Node>)",
                "assert_eq!(result.0, 1); assert_eq!(result.1.0, 7);",
            ),
            (
                "[Node; 2]",
                "[Node(7), Node(8)]",
                "[Arc<Node>; 2]",
                "assert_eq!(result.map(|n| n.0), [7, 8]);",
            ),
            (
                "Arc<Option<Node>>",
                "Arc::new(Some(Node(7)))",
                "Arc<Option<Arc<Node>>>",
                "assert_eq!(result.as_ref().as_ref().unwrap().0, 7);",
            ),
            (
                "Arc<Arc<Node>>",
                "Arc::new(Arc::new(Node(7)))",
                "Arc<Arc<Node>>",
                "assert_eq!(result.0, 7);",
            ),
            (
                "WithFreeModifiers<u8, Node>",
                "WithFreeModifiers { value: 1u8, free_modifiers: vec![Node(7)] }",
                "WithFreeModifiers<u8, Arc<Node>>",
                "assert_eq!(result.value, 1); assert_eq!(result.free_modifiers[0].0, 7);",
            ),
            (
                "Node",
                "Recovered::Valid(Node(7))",
                "Arc<Recovered<Node>>",
                "assert_eq!(*result, Recovered::Valid(Node(7)));",
            ),
            (
                "Node",
                "Recovered::<Node>::Error",
                "Arc<Recovered<Node>>",
                "assert_eq!(*result, Recovered::Error);",
            ),
            (
                "WithFreeModifiers<u8, Node>",
                "WithFreeModifiers { value: Recovered::Valid(1u8), free_modifiers: vec![Recovered::Valid(Node(7))] }",
                "WithFreeModifiers<Recovered<u8>, Arc<Recovered<Node>>>",
                "assert_eq!(result.value, Recovered::Valid(1)); assert_eq!(*result.free_modifiers[0], Recovered::Valid(Node(7)));",
            ),
        ] {
            let source = syn::parse_str(source).unwrap();
            let input: syn::Expr = syn::parse_str(input).unwrap();
            let expected: Type = syn::parse_str(expected).unwrap();
            let assertion: TokenStream = assertion.parse().unwrap();
            let lowered =
                Containment::new(&source, &nodes).lower(quote!(input), &quote!(WithFreeModifiers));
            checks
                .push(quote!({ let input = #input; let result: #expected = #lowered; #assertion }));
        }
        let recovered_field_lowered = Containment::new(&parse_quote!(Node), &nodes)
            .lower(quote!(__raw), &quote!(WithFreeModifiers));
        let identity = Containment::new(&parse_quote!(Arc<Node>), &nodes)
            .lower(quote!(original.clone()), &quote!(WithFreeModifiers));
        let shared_container = Containment::new(&parse_quote!(Arc<Option<Node>>), &nodes)
            .lower(quote!(original.clone()), &quote!(WithFreeModifiers));
        let program = quote! {
            use std::sync::Arc;
            #[derive(Clone, Debug, PartialEq)] struct Node(u8);
            #[derive(Clone, Debug, PartialEq)] enum Recovered<T> { Valid(T), Error }
            #[derive(Clone, Debug, PartialEq)] struct RecoveredField<T> { prefix: Vec<u8>, payload: T }
            impl<T> RecoveredField<T> {
                fn map<U>(self, f: impl FnOnce(T) -> U) -> RecoveredField<U> {
                    RecoveredField { prefix: self.prefix, payload: f(self.payload) }
                }
            }
            struct WithFreeModifiers<T, F> { value: T, free_modifiers: Vec<F> }
            fn main() {
                #(#checks)*
                let field = RecoveredField { prefix: vec![3, 4], payload: Recovered::Valid(Node(11)) };
                let lowered_field: RecoveredField<Arc<Recovered<Node>>> =
                    field.map(|__raw| #recovered_field_lowered);
                assert_eq!(lowered_field.prefix, vec![3, 4]);
                assert_eq!(*lowered_field.payload, Recovered::Valid(Node(11)));
                let original = Arc::new(Node(7));
                let result = #identity;
                assert!(Arc::ptr_eq(&original, &result));
                let original = Arc::new(Some(Node(9)));
                let result = #shared_container;
                assert_eq!(original.as_ref().as_ref().unwrap().0, 9);
                assert_eq!(result.as_ref().as_ref().unwrap().0, 9);
            }
        };
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "jbotci-containment-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let source = directory.join("main.rs");
        let binary = directory.join(format!("lowered{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&source, program.to_string()).unwrap();
        let compilation = std::process::Command::new("rustc")
            .arg("--edition=2024")
            .arg("-Cstrip=symbols")
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        let execution = compilation
            .status
            .success()
            .then(|| std::process::Command::new(&binary).output().unwrap());
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(
            compilation.status.success(),
            "{}",
            String::from_utf8_lossy(&compilation.stderr)
        );
        let execution = execution.unwrap();
        assert!(
            execution.status.success(),
            "{}",
            String::from_utf8_lossy(&execution.stderr)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stored_shapes_preserve_wrappers_and_share_each_node() {
        let nodes = BTreeSet::from(["Node".to_owned()]);
        for (source, expected) in [
            ("Node", "::std::sync::Arc<Node>"),
            ("(Node)", "::std::sync::Arc<Node>"),
            ("Arc<(Node)>", "Arc<Node>"),
            ("Option<Node>", "Option<::std::sync::Arc<Node>>"),
            ("Vec<Node>", "Vec<::std::sync::Arc<Node>>"),
            ("Box<Node>", "Box<::std::sync::Arc<Node>>"),
            ("Arc<Node>", "Arc<Node>"),
            ("Arc<Option<Node>>", "Arc<Option<::std::sync::Arc<Node>>>"),
            ("Arc<Arc<Node>>", "Arc<Arc<Node>>"),
            ("(Token, Node)", "(Token, ::std::sync::Arc<Node>)"),
            ("[Node; 3]", "[::std::sync::Arc<Node>; 3]"),
            (
                "SmallVec<[Node; 2]>",
                "SmallVec<[::std::sync::Arc<Node>; 2]>",
            ),
            (
                "WithFreeModifiers<Token, Node>",
                "WithFreeModifiers<Token, ::std::sync::Arc<Node>>",
            ),
        ] {
            let source = syn::parse_str(source).unwrap();
            let expected: Type = syn::parse_str(expected).unwrap();
            assert_eq!(
                Containment::new(&source, &nodes)
                    .stored_type()
                    .to_token_stream()
                    .to_string(),
                expected.to_token_stream().to_string()
            );
        }
    }
}
