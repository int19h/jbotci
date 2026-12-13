//! Streaming JSON presentation with a byte limit.
use crate::budget::{ByteLimit, OutputBudget};
use crate::{JsonRenderOptions, OutputError, is_compact_json_scalar, is_constructor_object};
use bityzba::{invariant, requires};
use serde::Serialize;
use serde_json::{Map, Value};
use std::io::{self, Write};

#[invariant(true)]
#[derive(Clone, Copy)]
enum Color {
    Punctuation,
    Constructor,
    Field,
    String,
    Number,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render(
    value: &Value,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    let mut output = OutputBudget::new(limit).writer();
    write_value(&mut output, value, indent, options, compact)
        .map_err(|error| OutputError::from_render_io(error, limit))?;
    Ok(output.into_string().expect("JSON rendering writes UTF-8"))
}

/// Count the JSON string body bytes produced by `serde_json` until `room` is passed.
///
/// The surrounding double quotes are excluded from the returned count.
#[requires(true)]
#[ensures(ret.is_none_or(|len| len <= room))]
pub(crate) fn json_string_body_len_within(text: &str, room: usize) -> Option<usize> {
    let mut sink = crate::styled::CountingSink::limited(room.saturating_add(2));
    serde_json::to_writer(&mut sink, text).ok()?;
    let body = sink.count().checked_sub(2)?;
    (body <= room).then_some(body)
}

#[requires(true)]
#[ensures(true)]
fn colored<W: Write>(
    output: &mut W,
    color: Color,
    enabled: bool,
    write: impl FnOnce(&mut W) -> io::Result<()>,
) -> io::Result<()> {
    if enabled {
        output.write_all(match color {
            Color::Punctuation => b"\x1b[90m",
            Color::Constructor => b"\x1b[94m",
            Color::Field => b"\x1b[32m",
            Color::String => b"\x1b[33m",
            Color::Number => b"\x1b[35m",
        })?;
    }
    write(output)?;
    if enabled {
        output.write_all(b"\x1b[39m")?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn punctuation<W: Write>(
    output: &mut W,
    text: &[u8],
    options: JsonRenderOptions,
) -> io::Result<()> {
    colored(output, Color::Punctuation, options.color, |output| {
        output.write_all(text)
    })
}

#[requires(true)]
#[ensures(true)]
fn key<W: Write>(
    output: &mut W,
    text: &str,
    constructor: bool,
    options: JsonRenderOptions,
) -> io::Result<()> {
    colored(
        output,
        if constructor {
            Color::Constructor
        } else {
            Color::Field
        },
        options.color,
        |output| serde_json::to_writer(output, text).map_err(json_io_error),
    )
}

#[::bityzba::contract_trait]
pub(crate) trait JsonByteWriter: Write {
    #[requires(true)]
    #[ensures(true)]
    fn repeat(&mut self, byte: u8, count: usize) -> io::Result<()>;
}

#[::bityzba::contract_trait]
impl JsonByteWriter for crate::budget::BudgetedWriter {
    #[requires(true)]
    #[ensures(true)]
    fn repeat(&mut self, byte: u8, count: usize) -> io::Result<()> {
        crate::budget::BudgetedWriter::repeat(self, byte, count)
    }
}

#[requires(true)]
#[ensures(true)]
fn pad(output: &mut impl JsonByteWriter, indent: usize) -> io::Result<()> {
    output.repeat(b' ', indent)
}

#[invariant(::Value { .. } => true)]
#[invariant(::ArrayItems { .. } => true)]
#[invariant(::ObjectFields { .. } => true)]
#[invariant(::CloseArray { .. } => true)]
#[invariant(::CloseObject { .. } => true)]
#[invariant(::CloseConstructor => true)]
enum WriteStep<'a> {
    Value {
        value: &'a Value,
        indent: usize,
    },
    ArrayItems {
        rest: std::slice::Iter<'a, Value>,
        next_indent: usize,
        multiline: bool,
        seen: bool,
    },
    ObjectFields {
        rest: serde_json::map::Iter<'a>,
        next_indent: usize,
        multiline: bool,
        constructor_key: bool,
        seen: bool,
    },
    CloseArray {
        indent: usize,
        multiline: bool,
    },
    CloseObject {
        indent: usize,
        multiline: bool,
    },
    CloseConstructor,
}

#[requires(true)]
#[ensures(true)]
fn write_value(
    output: &mut crate::budget::BudgetedWriter,
    value: &Value,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
) -> io::Result<()> {
    let mut steps = vec![WriteStep::Value { value, indent }];
    while let Some(step) = steps.pop() {
        match step {
            WriteStep::Value { value, indent } => match value {
                Value::Array(items) => {
                    if compact && items.is_empty() {
                        output.write_all(b"[]")?;
                        continue;
                    }
                    punctuation(output, b"[", options)?;
                    let multiline = !items.is_empty()
                        && options.indent.spaces() != 0
                        && !(compact && items.iter().all(is_compact_json_scalar));
                    let next_indent = if multiline {
                        indent
                            .checked_add(options.indent.spaces())
                            .ok_or_else(|| io::Error::other("JSON indentation overflow"))?
                    } else {
                        indent
                    };
                    steps.push(WriteStep::CloseArray { indent, multiline });
                    steps.push(WriteStep::ArrayItems {
                        rest: items.iter(),
                        next_indent,
                        multiline,
                        seen: false,
                    });
                }
                Value::Object(fields) if compact && is_constructor_object(fields) => {
                    let (name, payload) = fields.iter().next().expect("one constructor");
                    punctuation(output, b"{", options)?;
                    key(output, name, true, options)?;
                    punctuation(output, b":", options)?;
                    if options.indent.spaces() != 0 {
                        output.write_all(b" ")?;
                    }
                    steps.push(WriteStep::CloseConstructor);
                    match payload {
                        Value::Object(inner_fields) => {
                            open_object(&mut steps, output, inner_fields, indent, options, true)?;
                        }
                        other => {
                            let next_indent = indent
                                .checked_add(options.indent.spaces())
                                .ok_or_else(|| io::Error::other("JSON indentation overflow"))?;
                            steps.push(WriteStep::Value {
                                value: other,
                                indent: next_indent,
                            });
                        }
                    }
                }
                Value::Object(fields) => {
                    open_object(&mut steps, output, fields, indent, options, compact)?;
                }
                scalar => colored(
                    output,
                    if matches!(scalar, Value::String(_)) {
                        Color::String
                    } else {
                        Color::Number
                    },
                    options.color,
                    |output| {
                        scalar
                            .serialize(&mut serde_json::Serializer::new(output))
                            .map_err(json_io_error)
                    },
                )?,
            },
            WriteStep::ArrayItems {
                mut rest,
                next_indent,
                multiline,
                seen,
            } => {
                let Some(value) = rest.next() else {
                    continue;
                };
                if seen {
                    punctuation(output, b",", options)?;
                    if !multiline && compact && options.indent.spaces() != 0 {
                        output.write_all(b" ")?;
                    }
                }
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, next_indent)?;
                }
                steps.push(WriteStep::ArrayItems {
                    rest,
                    next_indent,
                    multiline,
                    seen: true,
                });
                steps.push(WriteStep::Value {
                    value,
                    indent: next_indent,
                });
            }
            WriteStep::ObjectFields {
                mut rest,
                next_indent,
                multiline,
                constructor_key,
                seen,
            } => {
                let Some((name, value)) = rest.next() else {
                    continue;
                };
                if seen {
                    punctuation(output, b",", options)?;
                }
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, next_indent)?;
                }
                key(output, name, constructor_key, options)?;
                punctuation(output, b":", options)?;
                if options.indent.spaces() != 0 {
                    output.write_all(b" ")?;
                }
                steps.push(WriteStep::ObjectFields {
                    rest,
                    next_indent,
                    multiline,
                    constructor_key,
                    seen: true,
                });
                steps.push(WriteStep::Value {
                    value,
                    indent: next_indent,
                });
            }
            WriteStep::CloseArray { indent, multiline } => {
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, indent)?;
                }
                punctuation(output, b"]", options)?;
            }
            WriteStep::CloseObject { indent, multiline } => {
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, indent)?;
                }
                punctuation(output, b"}", options)?;
            }
            WriteStep::CloseConstructor => {
                punctuation(output, b"}", options)?;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn open_object<'a>(
    steps: &mut Vec<WriteStep<'a>>,
    output: &mut crate::budget::BudgetedWriter,
    fields: &'a Map<String, Value>,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
) -> io::Result<()> {
    punctuation(output, b"{", options)?;
    let multiline = !fields.is_empty() && options.indent.spaces() != 0;
    let next_indent = if multiline {
        indent
            .checked_add(options.indent.spaces())
            .ok_or_else(|| io::Error::other("JSON indentation overflow"))?
    } else {
        indent
    };
    steps.push(WriteStep::CloseObject { indent, multiline });
    steps.push(WriteStep::ObjectFields {
        rest: fields.iter(),
        next_indent,
        multiline,
        constructor_key: !compact && is_constructor_object(fields),
        seen: false,
    });
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn json_io_error(error: serde_json::Error) -> io::Error {
    io::Error::new(error.io_error_kind().unwrap_or(io::ErrorKind::Other), error)
}

use crate::json_document::{JsonDocument, JsonHandle, JsonNode};

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub(crate) fn render_document(
    document: &JsonDocument,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    let mut output = OutputBudget::new(limit).writer();
    write_document(&mut output, document, indent, options, compact)
        .map_err(|error| OutputError::from_render_io(error, limit))?;
    Ok(output.into_string().expect("JSON rendering writes UTF-8"))
}

#[invariant(::Value { .. } => true)]
#[invariant(::ArrayItems { .. } => true)]
#[invariant(::ObjectFields { .. } => true)]
#[invariant(::CloseArray { .. } => true)]
#[invariant(::CloseObject { .. } => true)]
#[invariant(::CloseConstructor => true)]
enum DocumentWriteStep {
    Value {
        value: JsonHandle,
        indent: usize,
    },
    ArrayItems {
        array: JsonHandle,
        index: usize,
        next_indent: usize,
        multiline: bool,
        seen: bool,
    },
    ObjectFields {
        object: JsonHandle,
        index: usize,
        next_indent: usize,
        multiline: bool,
        constructor_key: bool,
        seen: bool,
    },
    CloseArray {
        indent: usize,
        multiline: bool,
    },
    CloseObject {
        indent: usize,
        multiline: bool,
    },
    CloseConstructor,
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn write_document(
    output: &mut impl JsonByteWriter,
    document: &JsonDocument,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
) -> io::Result<()> {
    write_document_root(output, document, document.root(), indent, options, compact)
}

#[requires(root.0 < document.nodes.len())]
#[ensures(true)]
pub(crate) fn write_document_root(
    output: &mut impl JsonByteWriter,
    document: &JsonDocument,
    root: JsonHandle,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
) -> io::Result<()> {
    let mut steps = vec![DocumentWriteStep::Value {
        value: root,
        indent,
    }];
    while let Some(step) = steps.pop() {
        match step {
            DocumentWriteStep::Value { value, indent } => match document.node(value) {
                JsonNode::Array(items) => {
                    if compact && items.is_empty() {
                        output.write_all(b"[]")?;
                        continue;
                    }
                    punctuation(output, b"[", options)?;
                    let multiline = !items.is_empty()
                        && options.indent.spaces() != 0
                        && !(compact
                            && items.iter().all(|child| {
                                matches!(
                                    document.node(*child),
                                    JsonNode::Null
                                        | JsonNode::Bool(_)
                                        | JsonNode::Number(_)
                                        | JsonNode::String(_)
                                )
                            }));
                    let next_indent = if multiline {
                        indent
                            .checked_add(options.indent.spaces())
                            .ok_or_else(|| io::Error::other("JSON indentation overflow"))?
                    } else {
                        indent
                    };
                    steps.push(DocumentWriteStep::CloseArray { indent, multiline });
                    steps.push(DocumentWriteStep::ArrayItems {
                        array: value,
                        index: 0,
                        next_indent,
                        multiline,
                        seen: false,
                    });
                }
                JsonNode::Object(fields) if compact && is_constructor_document_object(fields) => {
                    let (name, payload) = &fields[0];
                    punctuation(output, b"{", options)?;
                    key(output, name, true, options)?;
                    punctuation(output, b":", options)?;
                    if options.indent.spaces() != 0 {
                        output.write_all(b" ")?;
                    }
                    steps.push(DocumentWriteStep::CloseConstructor);
                    match document.node(*payload) {
                        JsonNode::Object(_) => {
                            open_document_object(
                                &mut steps, output, document, *payload, indent, options, true,
                            )?;
                        }
                        _ => {
                            let next_indent = indent
                                .checked_add(options.indent.spaces())
                                .ok_or_else(|| io::Error::other("JSON indentation overflow"))?;
                            steps.push(DocumentWriteStep::Value {
                                value: *payload,
                                indent: next_indent,
                            });
                        }
                    }
                }
                JsonNode::Object(_) => {
                    open_document_object(
                        &mut steps, output, document, value, indent, options, compact,
                    )?;
                }
                scalar => colored(
                    output,
                    if matches!(scalar, JsonNode::String(_)) {
                        Color::String
                    } else {
                        Color::Number
                    },
                    options.color,
                    |output| match scalar {
                        JsonNode::Null => output.write_all(b"null"),
                        JsonNode::Bool(value) => {
                            serde_json::to_writer(output, value).map_err(json_io_error)
                        }
                        JsonNode::Number(value) => {
                            serde_json::to_writer(output, value).map_err(json_io_error)
                        }
                        JsonNode::String(value) => {
                            serde_json::to_writer(output, value).map_err(json_io_error)
                        }
                        JsonNode::Array(_) | JsonNode::Object(_) => unreachable!(),
                    },
                )?,
            },
            DocumentWriteStep::ArrayItems {
                array,
                index,
                next_indent,
                multiline,
                seen,
            } => {
                let JsonNode::Array(items) = document.node(array) else {
                    unreachable!()
                };
                let Some(child) = items.get(index) else {
                    continue;
                };
                if seen {
                    punctuation(output, b",", options)?;
                    if !multiline && compact && options.indent.spaces() != 0 {
                        output.write_all(b" ")?;
                    }
                }
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, next_indent)?;
                }
                steps.push(DocumentWriteStep::ArrayItems {
                    array,
                    index: index + 1,
                    next_indent,
                    multiline,
                    seen: true,
                });
                steps.push(DocumentWriteStep::Value {
                    value: *child,
                    indent: next_indent,
                });
            }
            DocumentWriteStep::ObjectFields {
                object,
                index,
                next_indent,
                multiline,
                constructor_key,
                seen,
            } => {
                let JsonNode::Object(fields) = document.node(object) else {
                    unreachable!()
                };
                let Some((name, child)) = fields.get(index) else {
                    continue;
                };
                if seen {
                    punctuation(output, b",", options)?;
                }
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, next_indent)?;
                }
                key(output, name, constructor_key, options)?;
                punctuation(output, b":", options)?;
                if options.indent.spaces() != 0 {
                    output.write_all(b" ")?;
                }
                steps.push(DocumentWriteStep::ObjectFields {
                    object,
                    index: index + 1,
                    next_indent,
                    multiline,
                    constructor_key,
                    seen: true,
                });
                steps.push(DocumentWriteStep::Value {
                    value: *child,
                    indent: next_indent,
                });
            }
            DocumentWriteStep::CloseArray { indent, multiline } => {
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, indent)?;
                }
                punctuation(output, b"]", options)?;
            }
            DocumentWriteStep::CloseObject { indent, multiline } => {
                if multiline {
                    output.write_all(b"\n")?;
                    pad(output, indent)?;
                }
                punctuation(output, b"}", options)?;
            }
            DocumentWriteStep::CloseConstructor => {
                punctuation(output, b"}", options)?;
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn open_document_object(
    steps: &mut Vec<DocumentWriteStep>,
    output: &mut impl JsonByteWriter,
    document: &JsonDocument,
    object: JsonHandle,
    indent: usize,
    options: JsonRenderOptions,
    compact: bool,
) -> io::Result<()> {
    let JsonNode::Object(fields) = document.node(object) else {
        unreachable!()
    };
    punctuation(output, b"{", options)?;
    let multiline = !fields.is_empty() && options.indent.spaces() != 0;
    let next_indent = if multiline {
        indent
            .checked_add(options.indent.spaces())
            .ok_or_else(|| io::Error::other("JSON indentation overflow"))?
    } else {
        indent
    };
    steps.push(DocumentWriteStep::CloseObject { indent, multiline });
    steps.push(DocumentWriteStep::ObjectFields {
        object,
        index: 0,
        next_indent,
        multiline,
        constructor_key: !compact && is_constructor_document_object(fields),
        seen: false,
    });
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn is_constructor_document_object(fields: &[(String, JsonHandle)]) -> bool {
    fields.len() == 1 && fields[0].0.chars().next().is_some_and(char::is_uppercase)
}
