//! Copies text to the system clipboard through the terminal, which works over SSH too.

/// The escape code that asks the terminal to put `text` on the system clipboard (OSC 52).
///
/// The text travels in base64, so nothing in it can end the code early or reach the terminal
/// as a code of its own. A terminal that does not know the code ignores it.
pub(crate) fn copy_code(text: &str) -> String {
    format!("\u{1b}]52;c;{}\u{7}", base64(text.as_bytes()))
}

/// The standard base64 alphabet.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes in standard base64 with `=` padding.
fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let joined = group
            .iter()
            .enumerate()
            .fold(0u32, |joined, (index, byte)| {
                joined | u32::from(*byte) << (16 - 8 * index)
            });
        for place in 0..4 {
            if place <= group.len() {
                let digit = (joined >> (18 - 6 * place)) & 0x3f;
                out.push(char::from(ALPHABET[digit as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_become_padded_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn the_copy_code_carries_the_text_in_base64_between_its_markers() {
        assert_eq!(
            copy_code("dates\u{1b}]0;x\u{7}"),
            "\u{1b}]52;c;ZGF0ZXMbXTA7eAc=\u{7}"
        );
    }
}
