#[requires(true)]
#[requires(value > 0)]
#[ensures(ret > 0)]
fn redundant_requires(value: u32) -> u32 {
    value
}

#[requires(value > 0)]
#[requires(true)]
#[ensures(ret > 0)]
fn redundant_requires_after(value: u32) -> u32 {
    value
}

#[requires(true, "no extra precondition")]
#[requires(value > 0)]
#[ensures(true)]
fn redundant_requires_with_note(value: u32) -> u32 {
    value
}

#[requires(value > 0)]
#[ensures(true)]
#[ensures(ret > 0)]
fn redundant_ensures(value: u32) -> u32 {
    value
}

#[expensive_requires(true)]
#[expensive_requires(value > 0)]
#[ensures(true)]
fn redundant_expensive_requires(value: u32) -> u32 {
    value
}

#[requires(true)]
#[expensive_ensures(true)]
#[expensive_ensures(ret > 0)]
fn redundant_expensive_ensures(value: u32) -> u32 {
    value
}

#[bityzba::requires(true)]
#[requires(value > 0)]
#[ensures(true)]
fn redundant_qualified_requires(value: u32) -> u32 {
    value
}

#[requires(true)]
#[expensive_requires(value > 0)]
#[ensures(true)]
fn cheap_true_beside_expensive_requires(value: u32) -> u32 {
    value
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret > 0)]
fn cheap_true_beside_expensive_ensures(value: u32) -> u32 {
    value
}

#[requires(true)]
#[ensures(true)]
fn sole_true_markers(value: u32) -> u32 {
    value
}

#[requires(value > 0)]
#[requires(value < 10)]
#[ensures(ret > 0)]
#[ensures(ret < 10)]
fn two_real_markers(value: u32) -> u32 {
    value
}

#[requires(true)]
#[ensures(true)]
fn outer_with_nested() {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn nested_redundant(value: u32) -> u32 {
        value
    }
    let _ = nested_redundant(1);
}

#[contract_trait]
trait r#RedundantTrait {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn trait_method(&self, value: u32) -> u32;
}

struct Holder;

impl Holder {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn inherent_method(&self, value: u32) -> u32 {
        value
    }
}

#[contract_trait]
impl RedundantTrait for Holder {
    #[requires(true)]
    #[requires(value > 0)]
    #[ensures(ret > 0)]
    fn r#trait_method(&self, value: u32) -> u32 {
        value
    }
}

#[requires(true)]
#[requires(value > 0)]
enum RedundantEnum {
    Empty,
}

#[invariant(true)]
struct ParserStatePattern {
    value: u32,
    flag: bool,
}

#[expensive_invariant(true, "memo keys stay private")]
#[expensive_invariant(self.value > 0)]
#[expensive_invariant(self.flag || self.value > 0)]
impl r#ParserStatePattern {}

#[invariant(true)]
#[invariant(::Real(value) => value > 0)]
#[invariant(::Empty => true)]
enum RedundantGlobalEnum {
    Real(u32),
    Empty,
}

#[invariant(true)]
#[invariant(::Valid(_) => true)]
#[invariant(::Error(_) => true)]
enum RedundantAllTrueGlobal {
    Valid(u32),
    Error(u32),
}

#[bityzba::invariant(true)]
#[invariant(::Item(value) => value > 0)]
enum QualifiedGlobalEnum {
    Item(u32),
}

#[invariant(::Real(value) => value > 0)]
#[invariant(::Empty => true)]
enum MixedArms {
    Real(u32),
    Empty,
}

#[invariant(::Left(_) => true)]
#[invariant(::Right(_) => true)]
enum AllTrueArms {
    Left(u32),
    Right(u32),
}

#[invariant(true)]
#[expensive_invariant(value > 0)]
struct CheapTrueBesideExpensiveInvariant {
    value: u32,
}

#[expensive_invariant(true)]
#[invariant(value > 0)]
struct ExpensiveTrueBesideCheapInvariant {
    value: u32,
}

#[invariant(true)]
#[expensive_invariant(self.value > 0)]
impl CheapTrueImpl {}

// A sole true marker inside `tree_model!` is the whole contract, so it stays.
tree_model! {
    #[invariant(true)]
    struct MacroSoleTrue {
        value: u32,
    }
}

// A derive between the whole-item true marker and the variant arms must still
// be rejected. This item is invisible unless `tree_model!` bodies are scanned.
crate::tree_model! {
    #![tree_recovered]
    #[invariant(true)]
    #[derive(Debug)]
    #[invariant(::Child(_) => true)]
    #[invariant(::Named => true)]
    enum MacroChoice {
        Child(u32),
        Named { value: u32 },
    }
}

// `macro_rules!` bodies are not expanded. The scanner must not report this
// redundant pair; a lexical inventory of macro material still sees it.
macro_rules! hidden_labels {
    () => {
        #[invariant(true)]
        #[invariant(::WordKind => kind_is_recorded())]
        enum HiddenLabel {
            WordKind { kind: u32 },
        }
    };
}

#[invariant(true)]
#[invariant(value > 0)]
struct r#RedundantStruct {
    value: u32,
}
