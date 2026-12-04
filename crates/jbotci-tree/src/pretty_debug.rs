//! Pretty Debug output with one indentation prefix per line.
//!
//! The generated implementations use the same fields and constructors as Debug.
//! The writer sends indentation straight to the destination at each line.

use std::fmt::{self, Write};
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, invariant, requires};
use vec1::Vec1;

use crate::{Chain, Recovered, RecoveredPrefix};

#[contract_trait]
pub trait PrettyDebug: fmt::Debug {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result;
}

/// Use the generated writer for alternate Debug. Keep compact Debug delegated.
#[invariant(true)]
pub struct RawDebug<'a, T: ?Sized>(pub &'a T);

impl<T: PrettyDebug + ?Sized> fmt::Debug for RawDebug<'_, T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if formatter.alternate() {
            self.0.fmt_pretty(&mut PrettyDebugWriter {
                output: formatter,
                indent: String::new(),
            })
        } else {
            fmt::Debug::fmt(self.0, formatter)
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub struct DebugField<'a> {
    pub name: Option<&'static str>,
    pub value: &'a dyn PrettyDebug,
}

#[invariant(true)]
#[allow(missing_debug_implementations)]
pub struct PrettyDebugWriter<'a> {
    output: &'a mut dyn fmt::Write,
    indent: String,
}

impl PrettyDebugWriter<'_> {
    #[requires(!name.is_empty())]
    #[ensures(true)]
    pub fn record(&mut self, name: &str, fields: &[DebugField<'_>]) -> fmt::Result {
        self.output.write_str(name)?;
        if fields.is_empty() {
            return Ok(());
        }
        self.group(" {", "}", fields.iter().copied())
    }

    #[requires(!name.is_empty() || !values.is_empty())]
    #[ensures(true)]
    pub fn tuple(&mut self, name: &str, values: &[&dyn PrettyDebug]) -> fmt::Result {
        self.output.write_str(name)?;
        if values.is_empty() {
            return Ok(());
        }
        self.group(
            "(",
            ")",
            values.iter().map(|&value| DebugField { name: None, value }),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn leaf(&mut self, value: &impl fmt::Debug) -> fmt::Result {
        write!(
            IndentLeaf {
                output: &mut *self.output,
                indent: &self.indent,
                at_line_start: false,
            },
            "{value:#?}"
        )
    }

    #[requires(true)]
    #[ensures(self.indent.len() == old(self.indent.len()))]
    fn group<'value>(
        &mut self,
        open: &str,
        close: &str,
        fields: impl Iterator<Item = DebugField<'value>>,
    ) -> fmt::Result {
        self.output.write_str(open)?;
        let mut fields = fields.peekable();
        if fields.peek().is_some() {
            self.output.write_char('\n')?;
            let indent_len = self.indent.len();
            self.indent.push_str("    ");
            let result = fields.try_for_each(|field| {
                self.output.write_str(&self.indent)?;
                if let Some(name) = field.name {
                    self.output.write_str(name)?;
                    self.output.write_str(": ")?;
                }
                field.value.fmt_pretty(self)?;
                self.output.write_str(",\n")
            });
            self.indent.truncate(indent_len);
            result?;
            self.output.write_str(&self.indent)?;
        }
        self.output.write_str(close)
    }
}

/// Add the current prefix after newlines in a leaf's native Debug text.
#[invariant(true)]
struct IndentLeaf<'a> {
    output: &'a mut dyn fmt::Write,
    indent: &'a str,
    at_line_start: bool,
}

impl fmt::Write for IndentLeaf<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for line in text.split_inclusive('\n') {
            if self.at_line_start {
                self.output.write_str(self.indent)?;
            }
            self.output.write_str(line)?;
            self.at_line_start = line.ends_with('\n');
        }
        Ok(())
    }
}

macro_rules! debug_leaves {
    ($($leaf:ty),+ $(,)?) => {$(
        #[::bityzba::contract_trait]
        impl PrettyDebug for $leaf {
            fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
                out.leaf(&self)
            }
        }
    )+};
}

debug_leaves!(bool, usize, String, str, jbotci_source::SourceSpan);

macro_rules! debug_deref {
    ($($wrapper:ty),+ $(,)?) => {$(
        #[::bityzba::contract_trait]
        impl<T: PrettyDebug + ?Sized> PrettyDebug for $wrapper {
            fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
                (**self).fmt_pretty(out)
            }
        }
    )+};
}

debug_deref!(&T, Box<T>, Arc<T>);

#[::bityzba::contract_trait]
impl<A: PrettyDebug, B: PrettyDebug> PrettyDebug for (A, B) {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        out.tuple("", &[&self.0, &self.1])
    }
}

#[::bityzba::contract_trait]
impl<T: PrettyDebug> PrettyDebug for Option<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        match self {
            Some(value) => out.tuple("Some", &[value]),
            None => out.leaf(&Option::<()>::None),
        }
    }
}

#[::bityzba::contract_trait]
impl<T: PrettyDebug> PrettyDebug for [T] {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        out.group(
            "[",
            "]",
            self.iter().map(|value| DebugField { name: None, value }),
        )
    }
}

#[::bityzba::contract_trait]
impl<T: PrettyDebug> PrettyDebug for Vec<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        self.as_slice().fmt_pretty(out)
    }
}

#[::bityzba::contract_trait]
impl<T: PrettyDebug> PrettyDebug for Vec1<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        self.as_slice().fmt_pretty(out)
    }
}

#[::bityzba::contract_trait]
impl<E: PrettyDebug, Links: PrettyDebug> PrettyDebug for Chain<E, Links> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        out.record(
            "Chain",
            &[
                DebugField {
                    name: Some("first"),
                    value: &self.first,
                },
                DebugField {
                    name: Some("links"),
                    value: &self.links,
                },
            ],
        )
    }
}

#[::bityzba::contract_trait]
impl<T: PrettyDebug, E: PrettyDebug> PrettyDebug for Recovered<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        match self {
            Self::Valid(value) => out.tuple("Valid", &[value]),
            Self::Error(value) => out.tuple("Error", &[value]),
            Self::Prefix(value) => out.tuple("Prefix", &[value]),
        }
    }
}

#[::bityzba::contract_trait]
impl<T: PrettyDebug, E: PrettyDebug> PrettyDebug for RecoveredPrefix<T, E> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result {
        out.record(
            "RecoveredPrefix",
            &[
                DebugField {
                    name: Some("errors"),
                    value: &self.errors,
                },
                DebugField {
                    name: Some("value"),
                    value: &self.value,
                },
            ],
        )
    }
}
