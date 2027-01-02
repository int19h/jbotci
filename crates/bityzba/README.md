# bityzba

`bityzba` is the project-local design-by-contract crate. It re-exports the
proc macros implemented by the internal `bityzba-macros` crate and owns
ordinary support APIs such as the optional source scanner. It is an MPL-2.0
fork of `contracts 0.6.7` with first-class expensive contracts and
valid-by-construction type invariants.

## Disabling Cheap Contracts

Cheap contracts are enabled by default in every build. The additive
`disable_contracts` feature removes the runtime checks emitted by `requires`,
`ensures`, and `invariant`. It also bypasses cheap type-invariant validation in
the generated `new!`, `try_new!`, `from_data`, `try_from_data`, `with_data`,
serde, and related `data!` construction paths while preserving their API and
wrapper types.

This feature is intended for profiling contract cost, not as a normal build
default: code using invariant-bearing types can observe values that violate
their declared cheap invariants. `test_*` contracts retain their existing test
behavior, and the independent `expensive_contracts` feature retains its
existing semantics whether or not `disable_contracts` is enabled.

[bityzba](https://lojban.int19h.org/jbotci/vlacku/bityzba) is a word in the [Lojban](https://lojban.int19h.org/jbotci/cukta/section/section-what-is-lojban) language meaning "␣ ensures ␣ is true with means ␣". 

## Function And Trait Contracts

Use cheap contracts for checks that should run in normal builds:

```rust
use bityzba::{ensures, requires};

#[requires(min <= max)]
#[ensures(min <= ret && ret <= max)]
fn clamp_to_range(value: usize, min: usize, max: usize) -> usize {
    value.clamp(min, max)
}
```

`old(expr)` is available in `ensures` clauses and captures a pre-call value:

```rust
use bityzba::ensures;

#[ensures(*count == old(*count) + 1)]
fn increment(count: &mut usize) {
    *count += 1;
}
```

Contract expressions also support implication with `->`:

```rust
use bityzba::ensures;

#[ensures(name.is_some() -> ret.contains(name.unwrap()))]
fn greeting(name: Option<&str>) -> String {
    name.map_or_else(|| "hello".to_owned(), |name| format!("hello {name}"))
}
```

### Exits

A postcondition and a function invariant run at each exit of the function: at
the end of the body, at a `return`, and at a `?`. A `?` in a contracted function
converts the error, orders its operands, and drops its temporaries as usual.

```rust
use bityzba::ensures;

#[ensures(*depth == old(*depth))]
fn read_nested(depth: &mut usize, text: &str) -> Result<u8, std::num::ParseIntError> {
    *depth += 1;
    let value = text.parse::<u8>();
    *depth -= 1;
    let value = value?;
    Ok(value)
}
```

A closure, an `async` block, and an inner function own their exits. Such an exit
does not leave the contracted function, so its contracts do not run there.

A function without an exit contract keeps its body as you wrote it. The literal
`true` is not a check, so it changes nothing. If all exit contracts of a function
are off in a build, each `?` stays as you wrote it.

The contract macros receive the input of another macro as plain tokens. They
find an exit there only if they know the macro:

- `new!`, `try_new!`, `data!`, `vec!`, `matches!`, `dbg!`, and the format, print,
  panic, and assert macros of the standard library run their arguments in the
  function. Each `?` and `return` in an argument is an exit. `new!`, `try_new!`,
  and `with_data(data! { ... })` set named fields in a closure of their own. A `?`
  there is a compile error, so bind the value first.
- `bail!` always returns. The call is an exit. A `.await` in its arguments does
  not compile in a function with an exit contract. Bind the value first.
- `quote!`, `quote_spanned!`, `parse_quote!`, `parse_quote_spanned!`,
  `stringify!`, and `tree_model!` do not run their input. A `?` there is not an
  exit.

The last name of the path decides, because a macro cannot see where a name comes
from. If your crate defines a macro with one of these names, the contract macros
treat it as the known macro. For example, `log::format!` counts as `format!`.

The contract scanner rejects a `?`, a `return`, or a `bail!` in the input of any
other macro, if the function has an exit contract. Bind the value before the macro. The
scanner also rejects `ensure!` and `ready!` in such a function, because these
macros can return on their own.

These cases stay without a check of the exit contracts:

- A panic ends the function.
- A macro that is not in the lists returns, and its input does not show that.
- The crate does not run the contract scanner, and a macro that is not in the
  lists holds the exit.

### Expensive contracts

Expensive contracts use the same syntax and are enabled only when the consuming
crate enables its `expensive_contracts` feature:

```rust
use bityzba::{contract_trait, expensive_ensures, expensive_requires, ensures};

#[contract_trait]
trait TokenSource {
    #[ensures(!ret.is_empty())]
    #[expensive_ensures(ret.chars().all(|ch| ch.is_ascii()))]
    fn token(&self) -> String;

    #[expensive_requires(expected.iter().all(|value| !value.is_empty()))]
    fn accepts(&self, expected: &[String]) -> bool;
}
```

Apply `#[contract_trait]` to the trait and each implementation. Trait methods
can mix cheap and expensive contracts.

An impl that omits `#[contract_trait]` can replace a default public method. Main has the same
limit. Stable Rust has no way to forbid that override. Bityzba does not support conditional generic
parameters on contract traits, their methods, or invariant-bearing types, nor conditional value
parameters on contract-trait methods.

## Function And Impl Invariants

`#[invariant]` on a function is checked before and after the function body.
`#[invariant]` on an `impl` block is copied to every method that takes `self`.
`#[expensive_invariant]` is the feature-gated version.

```rust,ignore
use bityzba::invariant;

#[invariant(self.len <= self.capacity)]
impl Buffer {
    pub fn push(&mut self, byte: u8) {
        /* ... */
    }
}
```

## Type Invariants

`#[invariant]` on a named-field struct or enum creates a wrapper type and an
unchecked data type named `TypeData`. Values of the wrapper type are valid by
construction. Public `is_valid()` is not the model for invariant-bearing types.
Each struct predicate selects its field form separately. A literal predicate creates no field
aliases. A predicate that contains the keyword `self` uses projection form and also creates no
aliases. Use `self.field` for those field accesses. Every other predicate binds every field by
reference in its own block. A token search includes closures, blocks, and macro arguments, but
`self::MAX` names a module rather than the value. For example, `#[invariant(self.gate > 0)]`
works even when an enclosing constant is named `gate`.

Attribute aliases work on functions, methods, trait methods, and impl blocks. A type invariant must
use the standard attribute names, or the aliased attribute must be the first attribute on the type.
The contract scanner counts only the standard spellings as markers.

For example, after `use bityzba::invariant as valid;`, this struct is rejected because `valid`
follows another invariant:

```rust,ignore
use bityzba::invariant as valid;

#[invariant(x < 100)]
#[valid(x > 0)]
struct S {
    x: u8,
}
```

Use `#[invariant(x > 0)]` for the second predicate, or put `#[valid(x > 0)]` before
`#[invariant(x < 100)]`.

Do not rename a contract attribute to a Rust built-in attribute name or to another bityzba attribute
name. The first form can move the contract to a hidden default method, where an override removes it.
The second form applies the mode of the name instead of the imported attribute. A cheap or expensive
check can then disappear or run in the wrong configuration.

On structs and data-less enums, `#[invariant(true)]` and
`#[expensive_invariant(true)]` are explicit "audited no data invariant" markers
and leave the type unchanged: no wrapper, no `TypeData`, no `new!`, and no
`data!` machinery are generated. Data-carrying enum variants use explicit
variant arms; an audited no-op for a variant is `#[invariant(::Variant =>
true)]`.

```rust
use bityzba::{data, invariant, new, try_new};
use serde::{Deserialize, Serialize};

#[invariant(byte_start <= byte_end, "byte range must be ordered")]
#[invariant(char_start <= char_end, "char range must be ordered")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpan {
    pub byte_start: usize,
    pub byte_end: usize,
    pub char_start: usize,
    pub char_end: usize,
}
```

The macro generates:

- `SourceSpan`, the validated wrapper.
- `SourceSpanData`, the unchecked data shape.
- `SourceSpanInvariantError`.
- `new!(SourceSpan { ... })` and `try_new!(SourceSpan { ... })` for full
  construction.
- `span.with_data(data! { ... })` for whole-value updates.
- `SourceSpan::try_from_data(data)`, `TryFrom<SourceSpanData>`, `as_data()`, and
  `into_data()`.
- Serde implementations that validate during deserialization when the original
  type derived serde traits.

Full construction requires every field exactly once. Missing fields fail at
compile time through builder typestate; duplicate fields are rejected by
`data!`.

```rust,ignore
let span = new!(SourceSpan {
    byte_start: 0,
    byte_end: 4,
    char_start: 0,
    char_end: 4,
});

let fallible_span = try_new!(SourceSpan {
    byte_start: 0,
    byte_end: 4,
    char_start: 0,
    char_end: 4,
})?;
```

`with_data` consumes the old value, applies a partial field set, and
revalidates the whole result. Clone first if the old value must be retained.

```rust,ignore
let longer = span.with_data(data! {
    byte_end: 8,
    char_end: 8,
});
```

`Deref<Target = TypeData>` is implemented for read-only field access:

```rust,ignore
assert_eq!(longer.byte_end, 8);
```

There is no `DerefMut`. Mutate invariant-bearing values through `with_data` or
through explicit data reconstruction followed by `try_from_data` or
`from_data`.

`bityzba` does not generate `Type::new`, so a type can define its own `new`
constructor when construction does useful work beyond invariant validation.
Use `from_data` after explicit checks have proved the invariant, or
`try_from_data` when converting unchecked input directly.

```rust,ignore
#[invariant(start <= end)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Result<Self, SpanError> {
        if start > end {
            return Err(SpanError::Inverted);
        }
        Ok(Self::from_data(data!(Span {
            start: start,
            end: end,
        })))
    }
}
```

Enums use the same construction macros. Named variants use braces, tuple
variants use parentheses, and unit variants use a path:

```rust,ignore
#[invariant(::Node => true)]
#[invariant(::Word => !word.is_empty())]
#[invariant(::Pair(left, right) => !left.is_empty() && *right > 0)]
enum SyntaxValue {
    Node { node: Node },
    Word { word: String },
    Pair(String, usize),
    Null,
}

let value = new!(SyntaxValue::Node { node });
let value = new!(SyntaxValue::Null);
let value = new!(SyntaxValue::Pair(left, right));
```

For a named variant, `::Variant => expr` binds each field by reference.
A boolean literal creates no field bindings. If a constant uses a field name,
use an explicit binding such as `::Variant { value: v, .. } => *v > 0`.
Use `::Variant { .. } => expr` to apply the predicate without field bindings.
Use `::Variant(label, count) => expr` for a tuple variant.

An explicit Rust pattern can limit the check to matching values.
A unit variant can omit its invariant arm. The macro also checks any
whole-enum invariant expression.

For structs with private fields, `new!` expands through generated hidden
builder methods, so construction can be part of the public API without exposing
literal field access. `data!(Type { ... })` does not bypass Rust privacy.

## Pattern Matching

Pattern-match through `as_data()` and `data!` aliases to avoid spelling data
type names in normal code:

```rust,ignore
let data!(SourceSpan { byte_start, byte_end, .. }) = longer.as_data();
assert!(byte_start <= byte_end);
```

Enum variants use the same alias form:

```rust,ignore
match value.as_data() {
    data!(SyntaxValue::Node { node }) => visit(node),
    data!(SyntaxValue::Word { word }) => visit_word(word),
    data!(Example::Pair(left, right)) => visit_pair(left, right),
    _ => {}
}
```

### Qualified paths in 0.4

All three macros use the same path rules. An unmarked path with two or
more names after `crate`, `self`, or `super` names an enum variant.
The last name is the variant. For example, use
`data!(crate::model::Value::Node { node })` for that variant.

When you upgrade, add `struct` before a qualified path to a struct or
a single-field tuple struct. For example, use
`new!(struct crate::model::SourceSpan { byte_start, byte_end })`.
A path with one type name after the root, such as `self::SourceSpan`,
can omit the tag. The macros preserve an initial `::`.

The data companion uses the wrapper name with `Data` appended.
If you import a wrapper as `Alias`, also import its data type as `AliasData`.

### Derive paths

The wrapper supports the bare derives `Debug`, `Default`, `Serialize`,
and `Deserialize`. It also accepts `core::fmt::Debug`, `std::fmt::Debug`,
`core::default::Default`, `std::default::Default`, and the serde derives
from `serde` and `serde_derive`. These paths can start with `::`.
Other paths keep their original derive behavior. Use a listed path to
request the built-in wrapper behavior.

## Data Escape Hatches

`TypeData` exists for serde internals, low-level tests, generated fixtures, and
rare advanced code that must represent unchecked data. Normal construction and
updates should use `new!`, `try_new!`, `with_data`, and the generated
validation APIs. Enum helper constructors should use `new!(Type::Variant {
... })` rather than spelling `TypeData`.

## Contract Scanner

Enable the `contract_scanner` feature from a build script to require explicit
contract decisions during normal development builds:

```toml
[build-dependencies]
bityzba = { workspace = true, features = ["contract_scanner"] }
```

```rust,ignore
use bityzba::{ensures, requires};

#[requires(true)]
#[ensures(true)]
fn main() {
    bityzba::require_contracts().unwrap();
}
```

The scanner checks Rust source files under `src`, `tests`, `benches`, and
`examples`, plus `build.rs` when present. It requires every free function,
inherent method, and trait method to have both a precondition marker
(`requires` or `expensive_requires`) and a postcondition marker (`ensures` or
`expensive_ensures`). It requires every struct and enum to have `invariant` or
`expensive_invariant`, every data-carrying enum variant to have an explicit
variant invariant arm, and every trait to use `contract_trait`. Unit variants
do not require variant arms. The scanner rejects a whole-item `true`
marker beside a real marker of the same kind. Cheap and expensive kinds
are separate. A `::Variant => true` arm stays valid. In a function with an exit
contract, the scanner also rejects a macro call that hides an exit. The section
"Exits" gives the rule.

Diagnostics are intentionally worded for coding agents: they ask for the real
contract to be reasoned through and describe `true` markers as a last resort,
not as the default response. The scanner is syntactic and stable-Rust
compatible. It parses a `tree_model!` body in two positions. One position is
an item, including an item in an inline module. The other position is a
function body: a statement, an expression, or a closure. Macro expansion stays
outside the scanner. The scanner reads other macro calls only for hidden exits. Const, static, and
associated-constant initializers stay uninspected. A contract hidden inside
`cfg_attr` stays uncounted in v1.
