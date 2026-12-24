//! SHA-256 hashes, written the way the record stores them.

use std::io::{self, Read};

use sha2::{Digest, Sha256};

/// The SHA-256 of `bytes` as 64 lowercase hex digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The SHA-256 of everything `reader` gives, as 64 lowercase hex digits, with the number of
/// bytes it gave. Fails as the first read that fails.
pub(crate) fn sha256_hex_read(mut reader: impl Read) -> io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut size: u64 = 0;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hasher.update(&buffer[..read]);
        size = size.saturating_add(read as u64);
    }
    Ok((hex(&hasher.finalize()), size))
}

/// Whether `text` is a SHA-256 the way the record stores them.
pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|it| matches!(it, b'0'..=b'9' | b'a'..=b'f'))
}

/// `digest` as lowercase hex digits.
pub fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(2 * digest.len());
    for byte in digest {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_published_test_vector() {
        // The "abc" vector from FIPS 180-2, appendix B.1.
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// Gives one error of `kind`, then `bytes`.
    struct FailsOnce {
        kind: Option<io::ErrorKind>,
        bytes: &'static [u8],
    }

    impl Read for FailsOnce {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if let Some(kind) = self.kind.take() {
                return Err(io::Error::from(kind));
            }
            let read = self.bytes.len().min(buffer.len());
            buffer[..read].copy_from_slice(&self.bytes[..read]);
            self.bytes = &self.bytes[read..];
            Ok(read)
        }
    }

    #[test]
    fn an_interrupted_read_is_tried_again_and_any_other_failure_is_returned() {
        let interrupted = FailsOnce {
            kind: Some(io::ErrorKind::Interrupted),
            bytes: b"abc",
        };
        assert_eq!(
            sha256_hex_read(interrupted).unwrap(),
            (sha256_hex(b"abc"), 3)
        );
        let denied = FailsOnce {
            kind: Some(io::ErrorKind::PermissionDenied),
            bytes: b"abc",
        };
        assert_eq!(
            sha256_hex_read(denied).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn a_read_hash_matches_the_hash_of_the_same_bytes() {
        let bytes: Vec<u8> = (0..200_000_u32).map(|n| (n % 251) as u8).collect();
        let (hash, size) = sha256_hex_read(bytes.as_slice()).unwrap();
        assert_eq!(hash, sha256_hex(&bytes));
        assert_eq!(size, 200_000);
    }
}
