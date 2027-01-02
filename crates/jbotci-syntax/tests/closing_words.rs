//! A recovery keeps the words that still close a construct from before the error (#931).
#![recursion_limit = "1024"]

use std::sync::atomic::Ordering;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use jbotci_dialect::parse_dialect_definition;
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{
    MorphologyOptions, segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_syntax::{
    ParseOptions, RecoveredSyntaxParse, SyntaxError, SyntaxRecoveryItem, Token,
    generated_model::{self, recovered},
    parse_syntax_tree_recovered_with_source_and_options, parse_syntax_tree_with_source_and_options,
    syntax_tokens,
};
use jbotci_tree::{FieldRef, RecoveryItemState, TreeVisitor};

/// A word of the recovered text that fills a field of its construct.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Closer {
    byte_start: usize,
    node: &'static str,
    field: &'static str,
}

/// A text with the tree, the errors, and the closing words that recovery gives for it.
#[invariant(true)]
struct Row {
    shape: &'static str,
    text: &'static str,
    /// The words in brackets for each node with two or more parts. `‼…‼` is a skipped range, and
    /// `∅` is an item for missing material.
    tree: &'static str,
    /// The code and the bytes of each error.
    errors: &'static [(&'static str, usize, usize)],
    /// The error of each skipped range and each missing item, in the order of the text.
    items: &'static [usize],
    closers: &'static [Closer],
}

/// What a recovered tree says about its text.
#[invariant(true)]
#[derive(Debug, Default)]
struct Projection<'text> {
    text: &'text str,
    parts: Vec<String>,
    /// For each open node, the number of parts before it.
    part_starts: Vec<usize>,
    /// For each open node, its name and the field that the walk reads.
    fields: Vec<(&'static str, Option<&'static str>)>,
    items: Vec<usize>,
    closers: Vec<Closer>,
    /// All the words, valid and skipped, in the order of the tree.
    words: Vec<Token>,
}

impl Projection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn source_text(&self, token: &Token) -> String {
        let spans = token.source_spans();
        let start = spans.first().expect("a word has a span").byte_start;
        let end = spans.last().expect("a word has a span").byte_end;
        self.text[start..end].to_owned()
    }
}

impl<'tree> TreeVisitor<'tree> for Projection<'_> {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        self.part_starts.push(self.parts.len());
        self.fields.push((node.constructor_name(), None));
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        self.fields.pop();
        let start = self.part_starts.pop().expect("the node is open");
        if self.parts.len() > start + 1 {
            let parts = self.parts.split_off(start);
            self.parts.push(format!("({})", parts.join(" ")));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        self.fields.last_mut().expect("the node is open").1 = field.declared_name();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        self.parts.push(self.source_text(token));
        let closes = token.cmavo().is_some_and(|cmavo| {
            matches!(
                cmavo,
                jbotci_morphology::Cmavo::Foi | jbotci_morphology::Cmavo::Fihau
            ) || generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS
                .iter()
                .any(|terminator| terminator.cmavo == cmavo)
        });
        if closes {
            let (node, field) = *self.fields.last().expect("the node is open");
            self.closers.push(Closer {
                byte_start: token.source_spans()[0].byte_start,
                node,
                field: field.expect("the field has a name"),
            });
        }
        self.words.push(token.clone());
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
        self.items
            .push(item.recovery_error_index().expect("an item has an error"));
        match item.skipped_tokens() {
            Some(tokens) => {
                let words = tokens
                    .iter()
                    .map(|token| self.source_text(token))
                    .collect::<Vec<_>>();
                self.parts.push(format!("‼{}‼", words.join(" ")));
                self.words.extend(tokens.iter().cloned());
            }
            None => self.parts.push("∅".to_owned()),
        }
    }
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn words_and_options(
    text: &str,
    dialect: Option<&str>,
) -> (Vec<jbotci_morphology::WordLike>, ParseOptions) {
    let mut morphology = MorphologyOptions::default();
    let mut options = ParseOptions::default();
    if let Some(dialect) = dialect {
        let definition = parse_dialect_definition(dialect).expect("a valid dialect");
        morphology = morphology
            .try_with_dialect_definition(&definition)
            .expect("a dialect with morphology options");
        options = options.with_dialect_definition(&definition);
    }
    let words = segment_words_with_modifiers_with_options_and_source_id(text, &morphology, None)
        .expect("valid morphology");
    (words, options)
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn recover<'text>(
    text: &'text str,
    dialect: Option<&str>,
) -> (RecoveredSyntaxParse, Projection<'text>) {
    let (words, options) = words_and_options(text, dialect);
    recover_words(text, &words, &options)
}

/// Recover `text`, and make sure that its tree has each word one time, in order.
#[requires(!words.is_empty())]
#[ensures(ret.0.errors.len() > 0)]
fn recover_words<'text>(
    text: &'text str,
    words: &[jbotci_morphology::WordLike],
    options: &ParseOptions,
) -> (RecoveredSyntaxParse, Projection<'text>) {
    let strict = parse_syntax_tree_with_source_and_options(words, text, options)
        .expect_err("the text has an error");
    let parse = parse_syntax_tree_recovered_with_source_and_options(words, text, options)
        .expect("recovery returns a tree");
    assert_eq!(parse.errors.first(), Some(&strict), "{text}");
    let mut projection = Projection {
        text,
        ..Projection::default()
    };
    recovered::TreeNode::visit_in_order(parse.parse_tree.as_ref(), &mut projection);
    assert_eq!(
        projection.words,
        syntax_tokens(words).expect("prepared tokens"),
        "{text}"
    );
    (parse, projection)
}

#[requires(true)]
#[ensures(true)]
fn error_ranges(errors: &[SyntaxError]) -> Vec<(&str, usize, usize)> {
    errors
        .iter()
        .map(|error| match error {
            SyntaxError::Parse {
                kind,
                byte_start,
                byte_end,
                ..
            } => (kind.code(), *byte_start, *byte_end),
            error => panic!("{error:?} is not a parse error"),
        })
        .collect()
}

/// Texts whose first error comes before a word that closes an open construct, and controls.
const ROWS: &[Row] = &[
    Row {
        shape: "outer KU",
        text: "le nu ma ku",
        tree: "(le (nu (ma ∅)) ku)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 9,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "direct",
        text: "cusku lu se se li'u",
        tree: "(cusku (lu (se se ∅) li'u))",
        errors: &[("syntax.unexpected-cmavo", 15, 19)],
        items: &[0],
        closers: &[Closer {
            byte_start: 15,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "two returns",
        text: "lu mi sei se se'u li'u",
        tree: "(lu (mi (sei (se ∅) se'u)) li'u)",
        errors: &[("syntax.unexpected-cmavo", 13, 17)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 13,
                node: "SeiFreeModifierSyntax",
                field: "sehu",
            },
            Closer {
                byte_start: 18,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
        ],
    },
    Row {
        shape: "later, followed by FA",
        text: "mi cusku lu mi klama le li'u fa do",
        tree: "(mi (cusku (lu (mi klama) ‼le‼ li'u) (fa do)))",
        errors: &[("syntax.unexpected-cmavo", 24, 28)],
        items: &[0],
        closers: &[Closer {
            byte_start: 24,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "KEI then KU",
        text: "le nu ma kei ku",
        tree: "(le (nu (ma ∅) kei) ku)",
        errors: &[("syntax.unexpected-cmavo", 9, 12)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 9,
                node: "AbstractionTanruUnitSyntax",
                field: "kei",
            },
            Closer {
                byte_start: 13,
                node: "DescriptorWithGadriSumtiSyntax",
                field: "ku",
            },
        ],
    },
    Row {
        shape: "three owners",
        text: "mi cusku lu le nu ma kei ku li'u",
        tree: "(mi (cusku (lu (le (nu (ma ∅) kei) ku) li'u)))",
        errors: &[("syntax.unexpected-cmavo", 21, 24)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 21,
                node: "AbstractionTanruUnitSyntax",
                field: "kei",
            },
            Closer {
                byte_start: 25,
                node: "DescriptorWithGadriSumtiSyntax",
                field: "ku",
            },
            Closer {
                byte_start: 28,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
        ],
    },
    Row {
        shape: "same closer twice",
        text: "lu lu se se li'u li'u",
        tree: "(lu (lu (se se ∅) li'u) li'u)",
        errors: &[("syntax.unexpected-cmavo", 12, 16)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 12,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
            Closer {
                byte_start: 17,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
        ],
    },
    Row {
        shape: "unowned KU",
        text: "lu se se ku li'u",
        tree: "(lu (se se ‼ku‼) li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 12,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "nothing open for KU",
        text: "mi cu ku",
        tree: "(mi cu ‼ku‼ ∅)",
        errors: &[("syntax.unexpected-cmavo", 6, 8)],
        items: &[0, 0],
        closers: &[],
    },
    Row {
        shape: "ZO then real end",
        text: "lu se se zo li'u li'u",
        tree: "(lu (se se ‼zo li'u‼) li'u)",
        errors: &[("syntax.unexpected-quote", 9, 16)],
        items: &[0],
        closers: &[Closer {
            byte_start: 17,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "only ZO",
        text: "lu se se zo li'u",
        tree: "(lu (se se ‼zo li'u‼))",
        errors: &[("syntax.unexpected-quote", 9, 16)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "quoted KU",
        text: "le nu ma zo ku ku",
        tree: "(le (nu (ma zo ku ∅)) ku)",
        errors: &[("syntax.unexpected-cmavo", 15, 17)],
        items: &[0],
        closers: &[Closer {
            byte_start: 15,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "LOhU",
        text: "lu se se lo'u li'u le'u li'u",
        tree: "(lu (se se ‼lo'u li'u le'u‼) li'u)",
        errors: &[("syntax.unexpected-quote", 9, 23)],
        items: &[0],
        closers: &[Closer {
            byte_start: 24,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "BU",
        text: "lu se se li'u bu li'u",
        tree: "(lu (se se (li'u bu ∅)) li'u)",
        errors: &[("syntax.unexpected-cmavo", 17, 21)],
        items: &[0],
        closers: &[Closer {
            byte_start: 17,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "different inner pair",
        text: "lu se se lo broda ku li'u",
        tree: "(lu (se se ‼lo broda ku‼) li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 21,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "strict LU in skip",
        text: "lu se se lu broda li'u",
        tree: "(lu (se se ‼lu broda li'u‼))",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "protect inner KU",
        text: "le nu ma gi lo broda ku",
        tree: "(le (nu (ma ‼gi lo broda ku‼)))",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "second KU free",
        text: "le nu ma gi lo broda ku ku",
        tree: "(le (nu (ma ‼gi lo broda ku‼)) ku)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 24,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "later error",
        text: "lu mi klama le li'u .i do ku",
        tree: "((lu (mi klama) ‼le‼ li'u) (i (do ‼ku‼)))",
        errors: &[
            ("syntax.unexpected-cmavo", 15, 19),
            ("syntax.unexpected-cmavo", 26, 28),
        ],
        items: &[0, 1],
        closers: &[Closer {
            byte_start: 15,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "joined, two errors",
        text: "lu mi klama le li'u .e lu do klama le li'u",
        tree: "((lu (mi klama) ‼le‼ li'u) (e (lu (do (klama (le ∅))) li'u)))",
        errors: &[
            ("syntax.unexpected-cmavo", 15, 19),
            ("syntax.unexpected-cmavo", 38, 42),
        ],
        items: &[0, 1],
        closers: &[
            Closer {
                byte_start: 15,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
            Closer {
                byte_start: 38,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
        ],
    },
    Row {
        shape: "repeated statements",
        text: "mi cusku lu mi klama le li'u fa do .i mi cusku lu mi klama le li'u fa do",
        tree: "((mi (cusku (lu (mi klama) ‼le‼ li'u) (fa do))) (i (mi (cusku (lu (mi klama) ‼le‼ li'u) (fa do)))))",
        errors: &[
            ("syntax.unexpected-cmavo", 24, 28),
            ("syntax.unexpected-cmavo", 62, 66),
        ],
        items: &[0, 1],
        closers: &[
            Closer {
                byte_start: 24,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
            Closer {
                byte_start: 62,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
        ],
    },
    Row {
        shape: "nested free modifiers",
        text: "to'i lu mi sei se se'u li'u toi",
        tree: "(to'i (lu (mi (sei (se ∅) se'u)) li'u) toi)",
        errors: &[("syntax.unexpected-cmavo", 18, 22)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 18,
                node: "SeiFreeModifierSyntax",
                field: "sehu",
            },
            Closer {
                byte_start: 23,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
            Closer {
                byte_start: 28,
                node: "ParentheticalTextSyntax",
                field: "toi",
            },
        ],
    },
    Row {
        shape: "already elided, miss",
        text: "to mi se toi",
        tree: "((to mi) (se ‼toi‼ ∅))",
        errors: &[("syntax.unexpected-cmavo", 9, 12)],
        items: &[0, 0],
        closers: &[],
    },
    Row {
        shape: "KUhO",
        text: "mi poi se ku'o klama",
        tree: "((mi (poi (se ∅) ku'o)) klama)",
        errors: &[("syntax.unexpected-cmavo", 10, 14)],
        items: &[0],
        closers: &[Closer {
            byte_start: 10,
            node: "RestrictiveBridiRelativeClauseSyntax",
            field: "kuho",
        }],
    },
    Row {
        shape: "GEhU",
        text: "mi pe le se ge'u klama",
        tree: "((mi (pe (le (se ∅)) ge'u)) klama)",
        errors: &[("syntax.unexpected-cmavo", 12, 16)],
        items: &[0],
        closers: &[Closer {
            byte_start: 12,
            node: "SumtiAssociationRelativeClauseSyntax",
            field: "gehu",
        }],
    },
    Row {
        shape: "BEhO",
        text: "mi klama be le se be'o",
        tree: "(mi (klama (be (le (se ∅)) be'o)))",
        errors: &[("syntax.unexpected-cmavo", 18, 22)],
        items: &[0],
        closers: &[Closer {
            byte_start: 18,
            node: "LinkargsSyntax",
            field: "beho",
        }],
    },
    Row {
        shape: "TEhU and LOhO",
        text: "li ni'e se te'u lo'o",
        tree: "(li (ni'e (se ∅) te'u) lo'o)",
        errors: &[("syntax.unexpected-cmavo", 11, 15)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 11,
                node: "SelbriMeksoOperandSyntax",
                field: "tehu",
            },
            Closer {
                byte_start: 16,
                node: "NumberSumtiSyntax",
                field: "loho",
            },
        ],
    },
    Row {
        shape: "MEhU",
        text: "mi me le se me'u",
        tree: "(mi (me (le (se ∅)) me'u))",
        errors: &[("syntax.unexpected-cmavo", 12, 16)],
        items: &[0],
        closers: &[Closer {
            byte_start: 12,
            node: "SumtiSelbriTanruUnitSyntax",
            field: "mehu",
        }],
    },
    Row {
        shape: "KEhE",
        text: "mi ke se ke'e",
        tree: "(mi (ke (se ∅) ke'e))",
        errors: &[("syntax.unexpected-cmavo", 9, 13)],
        items: &[0],
        closers: &[Closer {
            byte_start: 9,
            node: "GroupedTanruUnitSyntax",
            field: "kehe",
        }],
    },
    Row {
        shape: "TUhU",
        text: "tu'e mi se tu'u",
        tree: "(tu'e (mi (se ∅)) tu'u)",
        errors: &[("syntax.unexpected-cmavo", 11, 15)],
        items: &[0],
        closers: &[Closer {
            byte_start: 11,
            node: "TextGroupStatementSyntax",
            field: "tuhu",
        }],
    },
    Row {
        shape: "DOhU",
        text: "doi se do'u",
        tree: "(doi (se ∅) do'u)",
        errors: &[("syntax.unexpected-cmavo", 7, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 7,
            node: "VocativeFreeModifierSyntax",
            field: "dohu",
        }],
    },
    Row {
        shape: "FEhU",
        text: "mi klama fi'o se fe'u do",
        tree: "(mi (klama ((fi'o (se ∅) fe'u) do)))",
        errors: &[("syntax.unexpected-cmavo", 17, 21)],
        items: &[0],
        closers: &[Closer {
            byte_start: 17,
            node: "FihoTenseSyntax",
            field: "fehu",
        }],
    },
    Row {
        shape: "LUhU",
        text: "la'e le se lu'u",
        tree: "(la'e (le (se ∅)) lu'u)",
        errors: &[("syntax.unexpected-cmavo", 11, 15)],
        items: &[0],
        closers: &[Closer {
            byte_start: 11,
            node: "LaheSumtiSyntax",
            field: "luhu",
        }],
    },
    Row {
        shape: "NUhU",
        text: "nu'i mi le se nu'u klama",
        tree: "((nu'i mi (le (se ∅)) nu'u) klama)",
        errors: &[("syntax.unexpected-cmavo", 14, 18)],
        items: &[0],
        closers: &[Closer {
            byte_start: 14,
            node: "NuhiTermsetSyntax",
            field: "nuhu",
        }],
    },
    Row {
        shape: "VAU",
        text: "mi klama le se vau",
        tree: "(mi (klama (le (se ∅)) vau))",
        errors: &[("syntax.unexpected-cmavo", 15, 18)],
        items: &[0],
        closers: &[Closer {
            byte_start: 15,
            node: "SelbriSimpleBridiTailSyntax",
            field: "vau",
        }],
    },
    Row {
        shape: "KUhAU",
        text: "lo'oi mi se ku'au",
        tree: "(lo'oi (mi (se ∅)) ku'au)",
        errors: &[("syntax.unexpected-cmavo", 12, 17)],
        items: &[0],
        closers: &[Closer {
            byte_start: 12,
            node: "BridiDescriptionSumtiSyntax",
            field: "kuhau",
        }],
    },
    Row {
        shape: "required FIhAU",
        text: "fi'oi mi se fi'au klama",
        tree: "((fi'oi (mi (se ∅)) fi'au) klama)",
        errors: &[("syntax.unexpected-cmavo", 12, 17)],
        items: &[0],
        closers: &[Closer {
            byte_start: 12,
            node: "FihoiProposalAdverbialTermSyntax",
            field: "fihau",
        }],
    },
    Row {
        shape: "indicator",
        text: "le nu ma ku ui",
        tree: "(le (nu (ma ∅)) ku ui)",
        errors: &[("syntax.unexpected-cmavo", 9, 14)],
        items: &[0],
        closers: &[Closer {
            byte_start: 9,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "one owner, two ends",
        text: "lu se se li'u li'u",
        tree: "(lu (se se ‼li'u‼) li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 13)],
        items: &[0],
        closers: &[Closer {
            byte_start: 14,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "VEhO",
        text: "li vei ni'e se ve'o lo'o",
        tree: "(li (vei (ni'e (se ∅)) ve'o) lo'o)",
        errors: &[("syntax.unexpected-cmavo", 15, 19)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 15,
                node: "ParenthesizedMeksoOperandSyntax",
                field: "veho",
            },
            Closer {
                byte_start: 20,
                node: "NumberSumtiSyntax",
                field: "loho",
            },
        ],
    },
    Row {
        shape: "KUhE",
        text: "li pe'o su'i ni'e se ku'e lo'o",
        tree: "(li (pe'o su'i (ni'e (se ∅)) ku'e) lo'o)",
        errors: &[("syntax.unexpected-cmavo", 21, 25)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 21,
                node: "ForethoughtCallMeksoSyntax",
                field: "kuhe",
            },
            Closer {
                byte_start: 26,
                node: "NumberSumtiSyntax",
                field: "loho",
            },
        ],
    },
    Row {
        shape: "KUhOI",
        text: "mi broda no'oi se ku'oi",
        tree: "(mi (broda (no'oi (se ∅) ku'oi)))",
        errors: &[("syntax.unexpected-cmavo", 18, 23)],
        items: &[0],
        closers: &[Closer {
            byte_start: 18,
            node: "ExpSelbriRelativeClauseSyntax",
            field: "kuhoi",
        }],
    },
    Row {
        shape: "BOI",
        text: "li pa lau boi lo'o",
        tree: "(li ((pa (lau ∅)) boi) lo'o)",
        errors: &[("syntax.unexpected-cmavo", 10, 13)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 10,
                node: "PaRunQuantifierSyntax",
                field: "boi",
            },
            Closer {
                byte_start: 14,
                node: "NumberSumtiSyntax",
                field: "loho",
            },
        ],
    },
    Row {
        shape: "required FOI already kept",
        text: "li pa tei foi boi lo'o",
        tree: "(li ((pa (tei ∅ foi)) boi) lo'o)",
        errors: &[("syntax.unexpected-cmavo", 10, 13)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 10,
                node: "TeiLerfuWordSyntax",
                field: "foi",
            },
            Closer {
                byte_start: 14,
                node: "PaRunQuantifierSyntax",
                field: "boi",
            },
            Closer {
                byte_start: 18,
                node: "NumberSumtiSyntax",
                field: "loho",
            },
        ],
    },
    Row {
        shape: "joined descriptions",
        text: "le nu ma ku .e le broda ku",
        tree: "((le (nu (ma ∅)) ku) (e (le broda ku)))",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 9,
                node: "DescriptorWithGadriSumtiSyntax",
                field: "ku",
            },
            Closer {
                byte_start: 24,
                node: "DescriptorWithGadriSumtiSyntax",
                field: "ku",
            },
        ],
    },
    Row {
        shape: "nested LU and LO",
        text: "lu se se lu lo broda ku li'u li'u",
        tree: "(lu (se se ‼lu lo broda ku li'u‼) li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 29,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "KU inside skipped LU",
        text: "le nu ma gi lu lo broda ku li'u",
        tree: "(le (nu (ma ‼gi lu lo broda ku li'u‼)))",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "two strict descriptions",
        text: "le nu ma gi lo broda ku .e lo brode ku",
        tree: "(le (nu (ma ‼gi lo broda ku e lo brode ku‼)))",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "TOI",
        text: "to se se toi",
        tree: "(to (se se ∅) toi)",
        errors: &[("syntax.unexpected-cmavo", 9, 12)],
        items: &[0],
        closers: &[Closer {
            byte_start: 9,
            node: "ParentheticalTextSyntax",
            field: "toi",
        }],
    },
    Row {
        shape: "BEI and GIhA",
        text: "mi klama be mi bei le se be'o gi'e broda",
        tree: "(mi ((klama (be mi (bei (le (se ∅))) be'o)) (gi'e broda)))",
        errors: &[("syntax.unexpected-cmavo", 25, 29)],
        items: &[0],
        closers: &[Closer {
            byte_start: 25,
            node: "LinkargsSyntax",
            field: "beho",
        }],
    },
    Row {
        shape: "emphasis",
        text: "lu se se ba'e li'u",
        tree: "(lu (se se ∅) ba'e li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 18)],
        items: &[0],
        closers: &[Closer {
            byte_start: 9,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "skip before KU",
        text: "le nu ma gi ku mo kau",
        tree: "((le (nu (ma ‼gi‼)) ku) mo kau)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 12,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "quoted end after LE",
        text: "mi cusku lu mi klama le zo li'u li'u fa do",
        tree: "(mi (cusku (lu (mi klama) ‼le zo li'u‼ li'u) (fa do)))",
        errors: &[("syntax.unexpected-cmavo", 32, 36)],
        items: &[0],
        closers: &[Closer {
            byte_start: 32,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "ZOI",
        text: "lu se se zoi gy. li'u .gy. li'u",
        tree: "(lu (se se ‼zoi gy. li'u .gy‼) li'u)",
        errors: &[("syntax.unexpected-quote", 9, 25)],
        items: &[0],
        closers: &[Closer {
            byte_start: 27,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "outer despite missing SEhU",
        text: "lu mi sei se li'u",
        tree: "(lu (mi (sei (se ∅))) li'u)",
        errors: &[("syntax.unexpected-cmavo", 13, 17)],
        items: &[0],
        closers: &[Closer {
            byte_start: 13,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "stray then two ends",
        text: "lu mi sei se ku se'u li'u",
        tree: "(lu (mi (sei (se ‼ku‼) se'u)) li'u)",
        errors: &[("syntax.unexpected-cmavo", 13, 15)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 16,
                node: "SeiFreeModifierSyntax",
                field: "sehu",
            },
            Closer {
                byte_start: 21,
                node: "TextQuoteSyntax",
                field: "lihu",
            },
        ],
    },
    Row {
        shape: "ambiguous inner LU",
        text: "lu se se lu le li'u",
        tree: "(lu (se se ‼lu le‼) li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 15,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "ambiguous join",
        text: "le nu ma ku .e le nu ma ku",
        tree: "(le (nu (ma ‼ku e le nu ma‼)) ku)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 24,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "ZEI",
        text: "lu se se gi li'u zei broda li'u",
        tree: "(lu (se se ‼gi li'u zei broda‼) li'u)",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[Closer {
            byte_start: 27,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "Fixed term",
        text: "le nu ma gi na ku",
        tree: "(le (nu (ma ‼gi na ku‼)))",
        errors: &[("syntax.unexpected-cmavo", 9, 11)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "Multiple BEI",
        text: "mi klama be mi bei do bei le se be'o",
        tree: "(mi (klama (be mi (bei do) (bei (le (se ∅))) be'o)))",
        errors: &[("syntax.unexpected-cmavo", 32, 36)],
        items: &[0],
        closers: &[Closer {
            byte_start: 32,
            node: "LinkargsSyntax",
            field: "beho",
        }],
    },
    Row {
        shape: "First NUhU, collapse",
        text: "nu'i ge mi le se nu'u gi do ti nu'u klama",
        tree: "‼nu'i ge mi le se nu'u gi do ti nu'u klama‼",
        errors: &[("syntax.unexpected-cmavo", 17, 21)],
        items: &[0],
        closers: &[],
    },
    Row {
        shape: "Second NUhU",
        text: "nu'i ge mi ti nu'u gi do le se nu'u klama",
        tree: "((nu'i ge mi ti nu'u (gi do (le (se ∅)) nu'u)) klama)",
        errors: &[("syntax.unexpected-cmavo", 31, 35)],
        items: &[0],
        closers: &[
            Closer {
                byte_start: 14,
                node: "ForethoughtTermsetSyntax",
                field: "nuhu",
            },
            Closer {
                byte_start: 31,
                node: "ForethoughtTermsetBranchSyntax",
                field: "nuhu",
            },
        ],
    },
    Row {
        shape: "corpus text 10426",
        text: "lenumakumokau",
        tree: "((le (nu (ma ∅)) ku) mokau)",
        errors: &[("syntax.unexpected-cmavo", 6, 8)],
        items: &[0],
        closers: &[Closer {
            byte_start: 6,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "corpus text 8828, the predicate after KU",
        text: "doi cein. gau la zmitav. rodo po le vi ku cu fanva",
        tree: "((doi cein) ((gau (la zmitav)) ((ro do) (po (le (vi ∅) ku))) cu fanva))",
        errors: &[("syntax.unexpected-cmavo", 39, 41)],
        items: &[0],
        closers: &[Closer {
            byte_start: 39,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
    Row {
        shape: "corpus text 2707, a skip that starts before the error",
        text: "i lu e'a klama sei la noltrunau cusku li'u i la mapypre cu sutra",
        tree: "(i ((lu e'a klama ‼sei la noltrunau cusku‼ li'u) (i ((la mapypre) cu sutra))))",
        errors: &[("syntax.unexpected-cmavo", 38, 42)],
        items: &[0],
        closers: &[Closer {
            byte_start: 38,
            node: "TextQuoteSyntax",
            field: "lihu",
        }],
    },
    Row {
        shape: "corpus text 2978, a known loss",
        text: "mi troci le nu bapli le za'i le kagni poi ponse le skami pe la duramater ku ku ku le nu cpacu la paitn",
        tree: "(mi (troci (le (nu bapli) ‼le za'i le kagni poi ponse le skami pe la duramater ku ku‼ ku) (le (nu (cpacu (la paitn))))))",
        errors: &[("syntax.unexpected-cmavo", 79, 81)],
        items: &[0],
        closers: &[Closer {
            byte_start: 79,
            node: "DescriptorWithGadriSumtiSyntax",
            field: "ku",
        }],
    },
];

#[test]
#[requires(true)]
#[ensures(true)]
fn a_recovery_keeps_the_words_that_close_an_open_construct() {
    for row in ROWS {
        let (parse, projection) = recover(row.text, None);
        let name = row.shape;
        assert_eq!(projection.parts.join(" "), row.tree, "{name}");
        assert_eq!(error_ranges(&parse.errors), row.errors, "{name}");
        assert_eq!(projection.items, row.items, "{name}");
        assert_eq!(projection.closers, row.closers, "{name}");
    }
}

/// Only the dialect `lahe-mex` lets `la'e` qualify a whole expression. Without it, `la'e pa` is
/// complete before the error, and no open construct can end with `lu'u`.
#[test]
#[requires(true)]
#[ensures(true)]
fn the_dialect_decides_which_construct_a_word_can_close() {
    let text = "li la'e pa su'i ni'e se lu'u lo'o";
    let (_, baseline) = recover(text, None);
    assert_eq!(
        baseline.parts,
        ["(li ((la'e pa) (su'i (ni'e (se ‼lu'u‼)))) lo'o)"]
    );
    let (_, extended) = recover(text, Some("(+lahe-mex)"));
    assert_eq!(
        extended.parts,
        ["(li (la'e (pa (su'i (ni'e (se ∅)))) lu'u) lo'o)"]
    );
    assert_eq!(extended.closers[0].node, "ExpLaheMexOperandSyntax");
}

/// A shorter skip cannot pass the limit of errors for each statement. With a limit of one error,
/// only the skip to the next statement is possible, and the `li'u` inside it stays skipped.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_shorter_skip_obeys_the_limit_of_errors_for_each_statement() {
    let text = "lu mi ku do li'u i mi klama";
    let (words, mut options) = words_and_options(text, None);
    for (limit, tree) in [
        (1, "((lu mi) ‼ku do li'u‼ (i (mi klama)))"),
        (2, "((lu mi ‼ku do‼ li'u) (i (mi klama)))"),
    ] {
        options.recovery_error_policy = options
            .recovery_error_policy
            .with_per_statement_limit(limit);
        let (_, projection) = recover_words(text, &words, &options);
        assert_eq!(projection.parts, [tree], "{limit}");
    }
}

/// Recovery stops when the token says so, also while it looks for closing words. A stop gives no
/// tree, so the longer skip never shows up as a result. The search for closing words comes last,
/// so the distances from the last check grow from one.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_stop_gives_no_tree_with_a_longer_skip() {
    let text = "le nu ma ku";
    let (words, options) = words_and_options(text, None);
    let recover = |token: &CancellationToken| {
        let options = options.clone().with_cancellation(token);
        parse_syntax_tree_recovered_with_source_and_options(&words, text, &options)
    };
    let (token, checks) = CancellationToken::counting();
    let complete = recover(&token).expect("recovery returns a tree");
    let checks = checks.load(Ordering::Relaxed);

    // No check comes after the last one, so a stop there is too late.
    let late = recover(&CancellationToken::trip_after_checks(checks)).expect("a complete tree");
    assert_eq!(late.parse_tree, complete.parse_tree);

    let distances = std::iter::successors(Some(1), |distance| Some(distance * 2));
    for distance in distances.take_while(|distance| *distance < checks) {
        let error = recover(&CancellationToken::trip_after_checks(checks - distance))
            .expect_err("the next check reports the stop");
        assert!(matches!(error, SyntaxError::Interrupted), "{error:?}");
    }
}
