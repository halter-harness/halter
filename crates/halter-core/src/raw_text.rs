//! Writes bytes that may not be text, such as a file's name, as text that reads back the same.

use std::fmt::Write;

use serde::{Deserialize, Deserializer, Serializer};

/// `bytes` as text on one line. Ordinary characters stand for themselves. A backslash, a control
/// character and a byte that is not UTF-8 are written as `\x` and two hexadecimal digits.
pub(crate) fn escape(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for character in chunk.valid().chars() {
            if character == '\\' || character.is_control() {
                push_escaped(&mut text, character.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                text.push(character);
            }
        }
        push_escaped(&mut text, chunk.invalid());
    }
    text
}

fn push_escaped(text: &mut String, bytes: &[u8]) {
    for byte in bytes {
        write!(text, "\\x{byte:02x}").expect("writing to a string cannot fail");
    }
}

/// The bytes `escape` wrote as `text`, or none when `text` holds a backslash that starts no
/// escape.
pub(crate) fn unescape(text: &str) -> Option<Vec<u8>> {
    let mut pieces = text.split('\\');
    let mut bytes = pieces.next()?.as_bytes().to_vec();
    for piece in pieces {
        let digits = piece.strip_prefix('x')?.get(..2)?;
        // Parsing alone would take a sign.
        if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
        bytes.extend_from_slice(&piece.as_bytes()[3..]);
    }
    Some(bytes)
}

/// Writes bytes as escaped text, for a field marked `#[serde(with = "raw_text")]`.
pub(crate) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&escape(bytes))
}

/// Reads back what `serialize` wrote.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    unescape(&text).ok_or_else(|| serde::de::Error::custom("the text holds a broken escape"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_string_reads_back_the_same() {
        let all: Vec<u8> = (0..=255).collect();
        for bytes in [
            &b""[..],
            b"src/dates.py",
            "caf\u{e9}/\u{4e2d}".as_bytes(),
            b"two\nlines\x7f",
            b"back\\slash\\x41",
            b"not \xff\xfe text\xc3",
            &all,
        ] {
            assert_eq!(unescape(&escape(bytes)).as_deref(), Some(bytes));
        }
    }

    #[test]
    fn only_what_could_mislead_is_escaped() {
        assert_eq!(escape("a b/caf\u{e9}".as_bytes()), "a b/caf\u{e9}");
        assert_eq!(escape(b"a\nb\\\xff\x1b"), "a\\x0ab\\x5c\\xff\\x1b");
        assert_eq!(escape("\u{85}".as_bytes()), "\\xc2\\x85");
    }

    #[test]
    fn a_broken_escape_is_refused() {
        for text in ["\\", "\\n", "\\x", "\\x4", "\\xg0", "\\x+1", "\\x4\u{e9}"] {
            assert_eq!(unescape(text), None, "{text:?}");
        }
    }
}
