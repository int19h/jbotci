//! Private Use Area escaping for MCP tool results.
//!
//! Zbalermorna letters, and any other text that the CLL or a caller puts in
//! the Unicode Private Use Area (PUA), reach an MCP client as characters that
//! most tokenizers handle badly. A client model often sees them as nothing.
//! Every MCP tool result therefore goes through `escape_private_use_for_mcp`,
//! which writes each PUA codepoint in a form that a model can read. The CLI,
//! the web app and Discord keep the raw characters.

use std::borrow::Cow;
use std::fmt::Write as _;

use bityzba::{invariant, requires};

/// How one piece of MCP tool output is written, chosen from its content type.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum McpContentKind {
    /// Readable text: plain text, Markdown, HTML and diagnostics. Each PUA
    /// codepoint becomes `\u{ED8A}`.
    Text,
    /// A JSON document. Each PUA codepoint becomes the JSON escape `\uED8A`,
    /// or a surrogate pair of escapes above the Basic Multilingual Plane, so
    /// the document stays valid and decodes to the same characters.
    Json,
    /// An image, raster or SVG. It stays unchanged: a raster image is binary
    /// data, and an escape inside SVG text would change the drawing.
    Image,
}

impl McpContentKind {
    #[requires(true)]
    #[ensures(content_type.is_none() -> ret == Self::Text)]
    pub(super) fn of(content_type: Option<&str>) -> Self {
        let Some(media_type) = content_type
            .and_then(|value| value.split(';').next())
            .map(str::trim)
        else {
            return Self::Text;
        };
        if media_type.eq_ignore_ascii_case("application/json") {
            Self::Json
        } else if media_type
            .get(.."image/".len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
        {
            Self::Image
        } else {
            Self::Text
        }
    }
}

/// The Private Use Area: the BMP area U+E000–U+F8FF and the two
/// supplementary planes 15 and 16, without their last two codepoints, which
/// are noncharacters.
#[requires(true)]
#[ensures(ret -> u32::from(ch) >= 0xE000 && !ch.is_ascii())]
pub(super) fn is_private_use(ch: char) -> bool {
    matches!(
        ch,
        '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}'
    )
}

/// The one escape that every MCP tool result passes through.
///
/// Text gets `\u{XXXX}` with uppercase hex digits. JSON gets `\uXXXX` JSON
/// escapes. A character replacement is exact for JSON: JSON allows non-ASCII
/// characters only inside string literals, and no JSON escape sequence
/// contains a raw PUA character, so each raw PUA codepoint sits inside a
/// string and its JSON escape decodes to the same character. Images stay
/// unchanged.
#[requires(true)]
#[ensures(kind == McpContentKind::Image -> matches!(ret, Cow::Borrowed(borrowed) if std::ptr::eq(borrowed, text)))]
#[ensures(ret.len() >= text.len())]
#[expensive_ensures(!text.chars().any(is_private_use) -> ret == text)]
#[expensive_ensures(kind == McpContentKind::Image || !ret.chars().any(is_private_use))]
#[expensive_ensures(
    kind != McpContentKind::Json
        || serde_json::from_str::<serde_json::Value>(text).ok()
            == serde_json::from_str::<serde_json::Value>(&ret).ok(),
    "the escaped JSON parses equal to the input JSON"
)]
pub(super) fn escape_private_use_for_mcp(text: &str, kind: McpContentKind) -> Cow<'_, str> {
    if kind == McpContentKind::Image {
        return Cow::Borrowed(text);
    }
    let Some(first) = text.find(is_private_use) else {
        return Cow::Borrowed(text);
    };
    let mut escaped = String::with_capacity(text.len() + 8);
    escaped.push_str(&text[..first]);
    for ch in text[first..].chars() {
        if !is_private_use(ch) {
            escaped.push(ch);
            continue;
        }
        match kind {
            McpContentKind::Text => {
                write!(escaped, "\\u{{{:X}}}", u32::from(ch)).expect("String writes succeed");
            }
            McpContentKind::Json => {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    write!(escaped, "\\u{unit:04X}").expect("String writes succeed");
                }
            }
            McpContentKind::Image => unreachable!("images return before the scan"),
        }
    }
    Cow::Owned(escaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn content_kinds_follow_the_media_type() {
        assert_eq!(McpContentKind::of(None), McpContentKind::Text);
        for text in [
            "text/plain",
            "text/plain; charset=utf-8",
            "text/markdown; charset=utf-8",
            "text/html; charset=utf-8",
        ] {
            assert_eq!(
                McpContentKind::of(Some(text)),
                McpContentKind::Text,
                "{text}"
            );
        }
        assert_eq!(
            McpContentKind::of(Some("application/json; charset=utf-8")),
            McpContentKind::Json
        );
        for image in ["image/png", "image/svg+xml; charset=utf-8"] {
            assert_eq!(
                McpContentKind::of(Some(image)),
                McpContentKind::Image,
                "{image}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_private_use_area_has_exactly_its_three_ranges() {
        for (ch, expected) in [
            ('\u{D7FF}', false),
            ('\u{E000}', true),
            ('\u{ED8A}', true),
            ('\u{F8FF}', true),
            ('\u{F900}', false),
            ('\u{EFFFF}', false),
            ('\u{F0000}', true),
            ('\u{FFFFD}', true),
            ('\u{FFFFE}', false),
            ('\u{100000}', true),
            ('\u{10FFFD}', true),
            ('\u{10FFFE}', false),
            ('a', false),
        ] {
            assert_eq!(is_private_use(ch), expected, "U+{:04X}", u32::from(ch));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_gets_braced_uppercase_escapes() {
        assert_eq!(
            escape_private_use_for_mcp(
                "mi \u{ED8A}\u{ed80}. \u{F0000} \u{10FFFD}",
                McpContentKind::Text
            ),
            "mi \\u{ED8A}\\u{ED80}. \\u{F0000} \\u{10FFFD}"
        );
        assert!(matches!(
            escape_private_use_for_mcp("mi klama", McpContentKind::Text),
            Cow::Borrowed("mi klama")
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn json_gets_json_escapes_that_parse_back_to_the_raw_characters() {
        let value = serde_json::json!({
            "bmp": "x\u{ED8A}y",
            "plane-15": ["\u{F0000}"],
            "plane-16": {"\u{10FFFD}": "key"},
            "plain": "klama",
        });
        let raw = serde_json::to_string_pretty(&value).unwrap();
        let escaped = escape_private_use_for_mcp(&raw, McpContentKind::Json);
        assert!(escaped.contains(r#""x\uED8Ay""#), "{escaped}");
        assert!(escaped.contains(r#""\uDB80\uDC00""#), "{escaped}");
        assert!(escaped.contains(r#""\uDBFF\uDFFD": "key""#), "{escaped}");
        assert!(!escaped.chars().any(is_private_use));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&escaped).unwrap(),
            value
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn images_stay_unchanged() {
        let svg = "<svg><text>\u{ED8A}</text></svg>";
        assert!(matches!(
            escape_private_use_for_mcp(svg, McpContentKind::Image),
            Cow::Borrowed(text) if text == svg
        ));
    }
}
