use super::private_use::{McpContentKind, escape_private_use_for_mcp};
use crate::{ToolRenderedOutput, ToolStatus};
use base64::display::Base64Display;
use bityzba::{data, invariant, new, requires};
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};

#[invariant(::Output(_) => true)]
#[invariant(::Error { .. } => true)]
#[derive(Debug)]
pub enum ToolPayloadView<'a> {
    Output(&'a ToolRenderedOutput),
    Error {
        message: &'a str,
        code: Option<&'a str>,
    },
}

#[invariant(true)]
struct ToolContent<'a>(&'a ToolPayloadView<'a>);

impl Serialize for ToolPayloadView<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut result = serializer.serialize_map(None)?;
        result.serialize_entry("content", &ToolContent(self))?;
        match self {
            Self::Error { message, code } => {
                result.serialize_entry("isError", &true)?;
                if let Some(code) = code {
                    result.serialize_entry(
                        "structuredContent",
                        &StructuredToolError {
                            error: ToolErrorDetail {
                                code,
                                message: &escape_private_use_for_mcp(message, McpContentKind::Text),
                            },
                        },
                    )?;
                }
            }
            Self::Output(output)
                if matches!(
                    output.status,
                    ToolStatus::Failure | ToolStatus::InvalidInput
                ) =>
            {
                result.serialize_entry("isError", &true)?
            }
            _ => {}
        }
        result.end()
    }
}

#[invariant(::Text { .. } => true)]
#[invariant(::Image { mime_type, .. } => mime_type.starts_with("image/") && *mime_type != "image/svg+xml")]
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ContentItem<'a> {
    Text {
        text: ToolText<'a>,
    },
    Image {
        #[serde(rename = "mimeType")]
        mime_type: &'a str,
        data: EncodedImage<'a>,
    },
}

#[invariant(true)]
struct EncodedImage<'a>(&'a [u8]);
impl Serialize for EncodedImage<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&Base64Display::new(
            self.0,
            &base64::engine::general_purpose::STANDARD,
        ))
    }
}

/// The text of one MCP content item. Every piece is written through
/// `escape_private_use_for_mcp` with the content kind of that piece, so no
/// tool result reaches the client with raw Private Use Area characters.
#[invariant(::Plain(_) => true)]
#[invariant(::Output(output) => !matches!(output.status, ToolStatus::Failure | ToolStatus::InvalidInput))]
#[invariant(::Failure(output) => matches!(output.status, ToolStatus::Failure | ToolStatus::InvalidInput))]
enum ToolText<'a> {
    /// Diagnostics and error messages, which are always text.
    Plain(&'a str),
    /// The standard output of a successful tool, escaped for the content kind
    /// that its content type names.
    Output(&'a ToolRenderedOutput),
    Failure(&'a ToolRenderedOutput),
}
impl Serialize for ToolText<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl std::fmt::Display for ToolText<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = |text| escape_private_use_for_mcp(text, McpContentKind::Text);
        match self.as_data() {
            data!(ToolText::Plain(message)) => formatter.write_str(&text(message)),
            data!(ToolText::Output(output)) => {
                let stdout = output.stdout_text().map_err(|_| std::fmt::Error)?;
                formatter.write_str(&escape_private_use_for_mcp(
                    stdout,
                    McpContentKind::of(output.content_type.as_deref()),
                ))
            }
            data!(ToolText::Failure(output)) => {
                let stdout = output.stdout_text().unwrap_or("");
                if output.stderr.is_empty() && stdout.trim().is_empty() {
                    return write!(formatter, "tool failed with status {:?}", output.status);
                }
                formatter.write_str(&text(&output.stderr))?;
                if !stdout.trim().is_empty() {
                    if !output.stderr.is_empty() && !output.stderr.ends_with('\n') {
                        formatter.write_str("\n")?;
                    }
                    // The diagnostics are text, but the partial output keeps
                    // its own kind, so recovered JSON keeps JSON escapes.
                    formatter.write_str(&escape_private_use_for_mcp(
                        stdout,
                        McpContentKind::of(output.content_type.as_deref()),
                    ))?;
                }
                Ok(())
            }
        }
    }
}

impl Serialize for ToolContent<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(None)?;
        match self.0 {
            ToolPayloadView::Error { message, .. } => {
                sequence.serialize_element(&new!(ContentItem::Text {
                    text: new!(ToolText::Plain(message)),
                }))?
            }
            ToolPayloadView::Output(output)
                if matches!(
                    output.status,
                    ToolStatus::Failure | ToolStatus::InvalidInput
                ) =>
            {
                sequence.serialize_element(&new!(ContentItem::Text {
                    text: new!(ToolText::Failure(output)),
                }))?
            }
            ToolPayloadView::Output(output) => {
                if !output.stderr.is_empty() {
                    sequence.serialize_element(&new!(ContentItem::Text {
                        text: new!(ToolText::Plain(&output.stderr)),
                    }))?;
                }
                if content_type_is_raster_image(output.content_type.as_deref()) {
                    sequence.serialize_element(&new!(ContentItem::Image {
                        mime_type: output
                            .content_type
                            .as_deref()
                            .and_then(|content_type| content_type.split(';').next())
                            .map(str::trim)
                            .unwrap_or("application/octet-stream"),
                        data: EncodedImage(&output.stdout),
                    }))?;
                } else {
                    output.stdout_text().map_err(serde::ser::Error::custom)?;
                    sequence.serialize_element(&new!(ContentItem::Text {
                        text: new!(ToolText::Output(output)),
                    }))?;
                }
            }
        }
        sequence.end()
    }
}

#[requires(true)]
#[ensures(true)]
fn content_type_is_raster_image(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        // SVG is XML text, not a raster image, so it is excluded here and served
        // as text instead (the harnesses we target cannot render SVG images).
        .is_some_and(|value| value.starts_with("image/") && value != "image/svg+xml")
}

#[invariant(true)]
#[derive(Serialize)]
struct StructuredToolError<'a> {
    error: ToolErrorDetail<'a>,
}
#[invariant(true)]
#[derive(Serialize)]
struct ToolErrorDetail<'a> {
    code: &'a str,
    message: &'a str,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_serializer_preserves_image_and_coded_error() {
        let output = ToolRenderedOutput {
            status: ToolStatus::Success,
            stdout: vec![0, 1, 2],
            stderr: String::new(),
            content_type: Some("image/png".into()),
        };
        let image = serde_json::to_value(ToolPayloadView::Output(&output)).unwrap();
        assert_eq!(
            image,
            serde_json::json!({"content":[{"type":"image","mimeType":"image/png","data":"AAEC"}]})
        );
        let error = serde_json::to_value(ToolPayloadView::Error {
            message: "missing",
            code: Some("work_failed"),
        })
        .unwrap();
        assert_eq!(
            error,
            serde_json::json!({"content":[{"type":"text","text":"missing"}],"isError":true,"structuredContent":{"error":{"code":"work_failed","message":"missing"}}})
        );
    }
}
