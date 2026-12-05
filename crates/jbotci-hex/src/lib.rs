//! Strict hexadecimal decoding for digests and signatures.
//!
//! `base16ct` reads the text. A sign, an odd length, and any byte outside the
//! chosen alphabet are rejected. Callers that already accept `A-F` use
//! [`HexAlphabet::Mixed`]. Callers that keep lowercase fixture text use
//! [`HexAlphabet::Lower`].

use std::fmt;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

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
#[ensures(ret.as_ref().is_ok_and(|bytes| {
    bytes.len() * 2 == input.len()
        && match alphabet {
            HexAlphabet::Lower => input
                .iter()
                .all(|byte| matches!(*byte, b'0'..=b'9' | b'a'..=b'f')),
            HexAlphabet::Mixed => input.iter().all(|byte| byte.is_ascii_hexdigit()),
        }
}) || ret.is_err())]
#[ensures(input.len() % 2 == 0 || ret.is_err())]
pub fn decode_hex(input: &[u8], alphabet: HexAlphabet) -> Result<Vec<u8>, HexDecodeError> {
    let length = base16ct::decoded_len(input).map_err(|error| map_error(&error))?;
    let mut bytes = vec![0_u8; length];
    decode_into(input, &mut bytes, alphabet)?;
    Ok(bytes)
}

/// Decode `input` into exactly `N` bytes.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|bytes| {
    bytes.len() == N
        && input.len() == N * 2
        && match alphabet {
            HexAlphabet::Lower => input
                .iter()
                .all(|byte| matches!(*byte, b'0'..=b'9' | b'a'..=b'f')),
            HexAlphabet::Mixed => input.iter().all(|byte| byte.is_ascii_hexdigit()),
        }
}) || ret.is_err())]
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
#[ensures(ret.as_ref().is_ok_and(|decoded| decoded.len() * 2 == input.len()) || ret.is_err())]
fn decode_into<'a>(
    input: &[u8],
    destination: &'a mut [u8],
    alphabet: HexAlphabet,
) -> Result<&'a [u8], HexDecodeError> {
    match alphabet {
        HexAlphabet::Lower => base16ct::lower::decode(input, destination),
        HexAlphabet::Mixed => base16ct::mixed::decode(input, destination),
    }
    .map_err(|error| map_error(&error))
}

#[requires(true)]
#[ensures(match (error, ret) {
    (base16ct::Error::InvalidLength, HexDecodeError::Length) => true,
    (base16ct::Error::InvalidEncoding, HexDecodeError::Encoding) => true,
    _ => false,
})]
fn map_error(error: &base16ct::Error) -> HexDecodeError {
    match error {
        base16ct::Error::InvalidLength => HexDecodeError::Length,
        base16ct::Error::InvalidEncoding => HexDecodeError::Encoding,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    /// Text that is not hexadecimal in either alphabet.
    const REJECTED: &[&str] = &[
        "+a",
        "-a",
        "a",
        "abc",
        "g0",
        " a",
        "a ",
        "a b",
        "aa\n",
        "\t00",
        "\u{0660}0",
        "\u{FF10}\u{FF10}",
    ];

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_text_fails_for_both_alphabets() {
        for text in REJECTED {
            assert!(
                decode_hex(text.as_bytes(), HexAlphabet::Lower).is_err(),
                "lower accepted {text:?}"
            );
            assert!(
                decode_hex(text.as_bytes(), HexAlphabet::Mixed).is_err(),
                "mixed accepted {text:?}"
            );
        }
        assert!(decode_hex_array::<1>(b"+a", HexAlphabet::Mixed).is_err());
        assert!(decode_hex_array::<1>(b"-a", HexAlphabet::Mixed).is_err());
        assert!(decode_hex_array::<1>(b"g0", HexAlphabet::Lower).is_err());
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
        assert!(decode_hex(b"0AF0DEADBEEF", HexAlphabet::Lower).is_err());
        assert!(decode_hex(b"0aF0", HexAlphabet::Lower).is_err());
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
        assert!(decode_hex_array::<1>(b"0A", HexAlphabet::Lower).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_sign_does_not_decode_as_a_digit() {
        assert!(decode_hex(b"+a", HexAlphabet::Mixed).is_err());
        assert!(decode_hex(b"-a", HexAlphabet::Mixed).is_err());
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
        assert!(decode_hex_array::<2>(b"0a", HexAlphabet::Mixed).is_err());
        assert!(decode_hex_array::<1>(b"00ff", HexAlphabet::Mixed).is_err());
        assert!(decode_hex_array::<1>(b"0a0", HexAlphabet::Mixed).is_err());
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
