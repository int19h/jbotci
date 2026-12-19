//! Pretty Debug output with one indentation prefix per line.
//!
//! The generated implementations use the same fields and constructors as Debug.
//! The writer sends indentation straight to the destination at each line.

use std::fmt::{self, Write};
use std::io;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, expensive_invariant, invariant, requires};
use vec1::Vec1;

#[contract_trait]
pub trait PrettyDebug: fmt::Debug {
    #[requires(true)]
    #[ensures(true)]
    fn fmt_pretty(&self, out: &mut PrettyDebugWriter<'_>) -> fmt::Result;
}

/// Write the same text as `{:#?}` without a formatting string.
///
/// For compact output, use [`CompactDebug`]. For other format flags, use the value's native `Debug`.
#[invariant(true)]
#[allow(missing_debug_implementations)]
pub struct RawDebug<'a, T: ?Sized>(pub &'a T);

/// Write the same text as `{:?}` without a formatting string.
#[invariant(true)]
#[allow(missing_debug_implementations)]
pub struct CompactDebug<'a, T: ?Sized>(pub &'a T);

impl<T: PrettyDebug + ?Sized> RawDebug<'_, T> {
    #[requires(true)]
    #[ensures(true)]
    pub fn write(&self, output: &mut dyn fmt::Write) -> fmt::Result {
        self.0.fmt_pretty(&mut PrettyDebugWriter {
            output,
            indent: String::new(),
            compact: false,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn write_io(&self, output: &mut dyn io::Write) -> io::Result<()> {
        // write_fmt keeps the original I/O error if a write fails.
        write!(output, "{}", IoDebug(self))
    }
}

impl<T: PrettyDebug + ?Sized> CompactDebug<'_, T> {
    #[requires(true)]
    #[ensures(true)]
    pub fn write(&self, output: &mut dyn fmt::Write) -> fmt::Result {
        self.0.fmt_pretty(&mut PrettyDebugWriter {
            output,
            indent: String::new(),
            compact: true,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn write_io(&self, output: &mut dyn io::Write) -> io::Result<()> {
        write!(output, "{}", IoCompactDebug(self))
    }
}

#[invariant(true)]
struct IoCompactDebug<'a, T: ?Sized>(&'a CompactDebug<'a, T>);

impl<T: PrettyDebug + ?Sized> fmt::Display for IoCompactDebug<'_, T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.write(formatter)
    }
}

#[invariant(true)]
struct IoDebug<'a, T: ?Sized>(&'a RawDebug<'a, T>);

impl<T: PrettyDebug + ?Sized> fmt::Display for IoDebug<'_, T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.write(formatter)
    }
}

#[invariant(!name.is_empty())]
#[derive(Debug, Clone, Copy)]
pub struct NamedField<'a> {
    pub name: &'static str,
    pub value: &'a dyn PrettyDebug,
}

#[invariant(true)]
#[allow(missing_debug_implementations)]
pub struct PrettyDebugWriter<'a> {
    output: &'a mut dyn fmt::Write,
    indent: String,
    compact: bool,
}

#[invariant(self.indent.len().is_multiple_of(4))]
#[expensive_invariant(self.indent.bytes().all(|byte| byte == b' '))]
impl PrettyDebugWriter<'_> {
    #[requires(!name.is_empty())]
    #[ensures(true)]
    pub fn record(&mut self, name: &str, fields: &[NamedField<'_>]) -> fmt::Result {
        self.output.write_str(name)?;
        if fields.is_empty() {
            return Ok(());
        }
        self.group(" {", "}", fields.iter(), |out, field| {
            out.output.write_str(field.name)?;
            out.output.write_str(": ")?;
            field.value.fmt_pretty(out)
        })
    }

    #[requires(!name.is_empty() || !values.is_empty())]
    #[ensures(true)]
    pub fn tuple(&mut self, name: &str, values: &[&dyn PrettyDebug]) -> fmt::Result {
        self.output.write_str(name)?;
        if values.is_empty() {
            return Ok(());
        }
        self.group("(", ")", values.iter(), |out, value| value.fmt_pretty(out))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn leaf(&mut self, value: &impl fmt::Debug) -> fmt::Result {
        if self.compact {
            return write!(
                IndentLeaf {
                    output: &mut *self.output,
                    indent: &self.indent,
                    at_line_start: false,
                },
                "{value:?}"
            );
        }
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
    fn group<T>(
        &mut self,
        open: &str,
        close: &str,
        fields: impl Iterator<Item = T>,
        mut write_field: impl FnMut(&mut Self, T) -> fmt::Result,
    ) -> fmt::Result {
        self.output.write_str(open)?;
        let mut fields = fields.peekable();
        if self.compact {
            let record_padding = open == " {";
            if record_padding {
                self.output.write_char(' ')?;
            }
            let mut first = true;
            for field in fields {
                if !first {
                    self.output.write_str(", ")?;
                }
                first = false;
                write_field(self, field)?;
            }
            if record_padding {
                self.output.write_char(' ')?;
            }
            return self.output.write_str(close);
        }
        if fields.peek().is_some() {
            self.output.write_char('\n')?;
            let indent_len = self.indent.len();
            self.indent.push_str("    ");
            let result = fields.try_for_each(|field| {
                self.output.write_str(&self.indent)?;
                write_field(self, field)?;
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
        out.group("[", "]", self.iter(), |out, value| value.fmt_pretty(out))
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

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::{CompactDebug, RawDebug};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compact_debug_matches_native_compact_output() {
        let value = Some(vec![("x".to_owned(), 1usize), ("y\n".to_owned(), 2usize)]);
        let mut actual = String::new();
        CompactDebug(&value)
            .write(&mut actual)
            .expect("compact debug");
        assert_eq!(actual, format!("{value:?}"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raw_debug_still_matches_native_pretty_output() {
        let value = Some(vec![("x".to_owned(), 1usize)]);
        let mut actual = String::new();
        RawDebug(&value).write(&mut actual).expect("pretty debug");
        assert_eq!(actual, format!("{value:#?}"));
    }
}
