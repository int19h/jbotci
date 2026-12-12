# bityzba-macros

`bityzba-macros` is the proc-macro implementation crate for `bityzba`.
Workspace code and downstream users should depend on and import macros from
`bityzba`; this crate is an implementation detail.

# bityzba

`bityzba` is the project-local design-by-contract crate. It is an
MPL-2.0 fork of `contracts 0.6.7` with first-class expensive contracts and
valid-by-construction type invariants.

## Function And Trait Contracts

Use cheap contracts for checks that should run in normal builds:

```rust,ignore
use bityzba::{ensures, requires};

#[requires(min <= max)]
#[ensures(min <= ret && ret <= max)]
fn clamp_to_range(value: usize, min: usize, max: usize) -> usize {
    value.clamp(min, max)
}
```

`old(expr)` is available in `ensures` clauses and captures a pre-call value:

```rust,ignore
use bityzba::ensures;

#[ensures(*count == old(*count) + 1)]
fn increment(count: &mut usize) {
    *count += 1;
}
```

Contract expressions also support implication with `->`:

```rust,ignore
use bityzba::ensures;

#[ensures(name.is_some() -> ret.contains(name.unwrap()))]
fn greeting(name: Option<&str>) -> String {
    name.map_or_else(|| "hello".to_owned(), |name| format!("hello {name}"))
}
```

Expensive contracts use the same syntax and are enabled only when the consuming
crate enables its `expensive_contracts` feature:

```rust,ignore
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

Apply `#[contract_trait]` to both the trait and each trait implementation. Trait
methods can mix cheap and expensive contracts.

Use `#[contract_trait(dispatch = my_trait_routes)]` on a trait to assign its
implementation slots from its declaration. A slot is the hidden method that a
contract wrapper calls. The dispatcher is a macro next to the trait, with the
trait's visibility. Its name must be unique in the crate. Give each impl the
path to the dispatcher, as in `#[contract_trait(dispatch = crate::api::my_trait_routes)]`.
An impl in another crate uses that crate's path, as in
`#[contract_trait(dispatch = upstream::api::my_trait_routes)]`.
Declare each trait member directly when you use a dispatcher.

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

```rust,ignore
use bityzba::{data, invariant, new, try_new};
use serde::{Deserialize, Serialize};

#[invariant(self.byte_start <= self.byte_end, "byte range must be ordered")]
#[invariant(self.char_start <= self.char_end, "char range must be ordered")]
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
#[invariant(self.start <= self.end)]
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
let value = new!(SyntaxValue::Node { node });
let value = new!(SyntaxValue::Null);
let value = new!(Example::Pair(left, right));
```

For a named variant, `::Variant => expr` binds each field by reference.
A boolean literal creates no field bindings. If a constant uses a field name,
use an explicit binding such as `::Variant { value: v, .. } => *v > 0`.
Use `::Variant { .. } => expr` to apply the predicate without field bindings.
Use `::Variant(label, count) => expr` for a tuple variant.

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
