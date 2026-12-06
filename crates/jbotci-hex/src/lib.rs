//! Strict hexadecimal decoding for digests and signatures.
//!
//! `base16ct` reads the text. A sign, an odd length, and any byte outside the
//! chosen alphabet are rejected. Callers that already accept `A-F` use
//! [`HexAlphabet::Mixed`]. Callers that keep lowercase fixture text use
//! [`HexAlphabet::Lower`].

use std::fmt;

#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures, invariant, requires};

/// Which hexadecimal letters the decoder accepts.
///
/// `Lower` accepts `0-9` and `a-f`. `Mixed` also accepts `A-F`.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexAlphabet {
    Lower,
    Mixed,
}

/// Why hexadecimal text was rejected.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexDecodeError {
    /// The input length is not two hex digits per output byte.
    Length,
    /// A byte is outside the chosen alphabet.
    Encoding,
}

impl fmt::Display for HexDecodeError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            HexDecodeError::Length => "hexadecimal text must contain complete byte pairs",
            HexDecodeError::Encoding => {
                "hexadecimal text contains a character outside the alphabet"
            }
        })
    }
}

impl std::error::Error for HexDecodeError {}

/// Decode `input` into bytes.
///
/// Success returns one byte for each pair of hex digits.
#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|bytes| bytes.len() * 2 == input.len()))]
#[expensive_ensures(ret.is_err() || match alphabet {
    HexAlphabet::Lower => input
        .iter()
        .all(|byte| matches!(*byte, b'0'..=b'9' | b'a'..=b'f')),
    HexAlphabet::Mixed => input.iter().all(|byte| byte.is_ascii_hexdigit()),
})]
pub fn decode_hex(input: &[u8], alphabet: HexAlphabet) -> Result<Vec<u8>, HexDecodeError> {
    let length = base16ct::decoded_len(input)?;
    let mut bytes = vec![0_u8; length];
    decode_into(input, &mut bytes, alphabet)?;
    Ok(bytes)
}

/// Decode `input` into exactly `N` bytes.
#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|bytes| bytes.len() == N && input.len() == N * 2))]
#[expensive_ensures(ret.is_err() || match alphabet {
    HexAlphabet::Lower => input
        .iter()
        .all(|byte| matches!(*byte, b'0'..=b'9' | b'a'..=b'f')),
    HexAlphabet::Mixed => input.iter().all(|byte| byte.is_ascii_hexdigit()),
})]
pub fn decode_hex_array<const N: usize>(
    input: &[u8],
    alphabet: HexAlphabet,
) -> Result<[u8; N], HexDecodeError> {
    // `base16ct` writes a short decode into a longer buffer and returns that
    // short slice. A digest or a signature must fill the whole array.
    if input.len() != N * 2 {
        return Err(HexDecodeError::Length);
    }
    let mut bytes = [0_u8; N];
    let decoded = decode_into(input, &mut bytes, alphabet)?;
    if decoded.len() != N {
        return Err(HexDecodeError::Length);
    }
    Ok(bytes)
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|decoded| decoded.len() * 2 == input.len()))]
fn decode_into<'a>(
    input: &[u8],
    destination: &'a mut [u8],
    alphabet: HexAlphabet,
) -> Result<&'a [u8], HexDecodeError> {
    match alphabet {
        HexAlphabet::Lower => base16ct::lower::decode(input, destination),
        HexAlphabet::Mixed => base16ct::mixed::decode(input, destination),
    }
    .map_err(HexDecodeError::from)
}

impl From<base16ct::Error> for HexDecodeError {
    #[requires(true)]
    #[ensures(true)]
    fn from(error: base16ct::Error) -> Self {
        match error {
            base16ct::Error::InvalidLength => HexDecodeError::Length,
            base16ct::Error::InvalidEncoding => HexDecodeError::Encoding,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    #[requires(text.len() % 2 == 1)]
    #[ensures(true)]
    fn assert_odd_length(text: &str) {
        let bytes = text.as_bytes();
        assert_eq!(
            decode_hex(bytes, HexAlphabet::Lower),
            Err(HexDecodeError::Length),
            "lower length: {text:?}"
        );
        assert_eq!(
            decode_hex(bytes, HexAlphabet::Mixed),
            Err(HexDecodeError::Length),
            "mixed length: {text:?}"
        );
    }

    #[requires(text.len() % 2 == 0 && !text.is_empty())]
    #[ensures(true)]
    fn assert_even_encoding(text: &str) {
        let bytes = text.as_bytes();
        assert_eq!(
            decode_hex(bytes, HexAlphabet::Lower),
            Err(HexDecodeError::Encoding),
            "lower encoding: {text:?}"
        );
        assert_eq!(
            decode_hex(bytes, HexAlphabet::Mixed),
            Err(HexDecodeError::Encoding),
            "mixed encoding: {text:?}"
        );
    }

    #[requires(text.len() == N * 2)]
    #[ensures(true)]
    fn assert_fixed_encoding<const N: usize>(text: &str) {
        let bytes = text.as_bytes();
        assert_eq!(
            decode_hex_array::<N>(bytes, HexAlphabet::Lower),
            Err(HexDecodeError::Encoding),
            "lower fixed encoding: {text:?}"
        );
        assert_eq!(
            decode_hex_array::<N>(bytes, HexAlphabet::Mixed),
            Err(HexDecodeError::Encoding),
            "mixed fixed encoding: {text:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_text_fails_for_both_alphabets() {
        for text in ["a", "abc", "a b", "aa\n", "\t00", "\u{0660}0"] {
            assert_odd_length(text);
        }
        for text in [
            "+a",
            "-a",
            "g0",
            " a",
            "a ",
            "\t0",
            "\n\n",
            "\u{0660}",
            "\u{FF10}\u{FF10}",
            "0\u{FF10}",
        ] {
            assert_even_encoding(text);
        }
        for text in ["+a", "-a", "g0", " a", "a ", "\t0", "\u{0660}"] {
            assert_fixed_encoding::<1>(text);
        }
        assert_fixed_encoding::<2>("0\u{FF10}");
        assert_fixed_encoding::<2>("\n\n\n\n");
        assert_eq!(
            decode_hex_array::<1>(b"a", HexAlphabet::Mixed),
            Err(HexDecodeError::Length)
        );
        assert_eq!(
            decode_hex_array::<1>("\u{FF10}\u{FF10}".as_bytes(), HexAlphabet::Mixed),
            Err(HexDecodeError::Length)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn upper_and_lower_case_decode_to_the_same_bytes_when_mixed() {
        let bytes = vec![0x0a, 0xf0, 0xde, 0xad, 0xbe, 0xef];
        assert_eq!(
            decode_hex(b"0af0deadbeef", HexAlphabet::Lower).unwrap(),
            bytes
        );
        assert_eq!(
            decode_hex(b"0af0deadbeef", HexAlphabet::Mixed).unwrap(),
            bytes
        );
        assert_eq!(
            decode_hex(b"0AF0DEADBEEF", HexAlphabet::Mixed).unwrap(),
            bytes
        );
        assert_eq!(
            decode_hex(b"0aF0deadBEEF", HexAlphabet::Mixed).unwrap(),
            bytes
        );
        assert_eq!(
            decode_hex(b"0AF0DEADBEEF", HexAlphabet::Lower),
            Err(HexDecodeError::Encoding)
        );
        assert_eq!(
            decode_hex(b"0aF0", HexAlphabet::Lower),
            Err(HexDecodeError::Encoding)
        );
        assert_eq!(
            decode_hex_array::<1>(b"0a", HexAlphabet::Mixed).unwrap(),
            [0x0a]
        );
        assert_eq!(
            decode_hex_array::<1>(b"0A", HexAlphabet::Mixed).unwrap(),
            [0x0a]
        );
        assert_eq!(
            decode_hex_array::<1>(b"0a", HexAlphabet::Lower).unwrap(),
            [0x0a]
        );
        assert_eq!(
            decode_hex_array::<1>(b"0A", HexAlphabet::Lower),
            Err(HexDecodeError::Encoding)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn base16ct_errors_keep_their_kind() {
        assert_eq!(
            HexDecodeError::from(base16ct::Error::InvalidLength),
            HexDecodeError::Length
        );
        assert_eq!(
            HexDecodeError::from(base16ct::Error::InvalidEncoding),
            HexDecodeError::Encoding
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_sign_does_not_decode_as_a_digit() {
        assert_eq!(
            decode_hex(b"+a", HexAlphabet::Mixed),
            Err(HexDecodeError::Encoding)
        );
        assert_eq!(
            decode_hex(b"-a", HexAlphabet::Mixed),
            Err(HexDecodeError::Encoding)
        );
        assert_eq!(decode_hex(b"0a", HexAlphabet::Mixed).unwrap(), vec![0x0a]);
        assert_eq!(
            decode_hex(b"00ff10", HexAlphabet::Lower).unwrap(),
            vec![0x00, 0xff, 0x10]
        );
        assert_eq!(
            decode_hex(b"", HexAlphabet::Lower).unwrap(),
            Vec::<u8>::new()
        );
        assert_eq!(
            decode_hex(b"", HexAlphabet::Mixed).unwrap(),
            Vec::<u8>::new()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_fixed_buffer_rejects_the_wrong_length() {
        assert_eq!(
            decode_hex_array::<2>(b"0a", HexAlphabet::Mixed),
            Err(HexDecodeError::Length)
        );
        assert_eq!(
            decode_hex_array::<1>(b"00ff", HexAlphabet::Mixed),
            Err(HexDecodeError::Length)
        );
        assert_eq!(
            decode_hex_array::<1>(b"0a0", HexAlphabet::Mixed),
            Err(HexDecodeError::Length)
        );
        assert_eq!(
            decode_hex_array::<2>(b"00ff", HexAlphabet::Mixed).unwrap(),
            [0x00, 0xff]
        );
        assert_eq!(
            decode_hex_array::<2>(b"00FF", HexAlphabet::Mixed).unwrap(),
            [0x00, 0xff]
        );
    }
}
