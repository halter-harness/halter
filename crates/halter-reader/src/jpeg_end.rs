//! Tells whether a JPEG goes on to its end. The decoder fills what is missing of one that was cut
//! short with grey, and half a picture would pass for a whole one.

/// The marker that ends a picture, and the one before the packed pixels.
const END: u8 = 0xD9;
const START_OF_SCAN: u8 = 0xDA;

/// Whether `file`, which starts as a JPEG does, holds the marker that ends its picture.
///
/// Each part is stepped over by its own length, since a small preview inside a part has such a
/// marker too.
pub(crate) fn reaches_its_end(file: &[u8]) -> bool {
    // The picture starts with a marker that has no length.
    let mut rest = file.get(2..).unwrap_or_default();
    loop {
        let Some((marker, after)) = next_marker(rest) else {
            return false;
        };
        match marker {
            END => return true,
            // Marks in the packed pixels, and one with no meaning, have no length either.
            0x01 | 0xD0..=0xD8 => rest = after,
            _ => {
                let Some(&[high, low]) = after.first_chunk() else {
                    return false;
                };
                let length = usize::from(u16::from_be_bytes([high, low]));
                let Some(after) = after.get(length..) else {
                    return false;
                };
                rest = after;
                if marker == START_OF_SCAN {
                    rest = after_pixels(rest);
                }
            }
        }
    }
}

/// The next marker and what follows it. Any number of 0xFF bytes may stand before one.
fn next_marker(bytes: &[u8]) -> Option<(u8, &[u8])> {
    let start = bytes.iter().position(|&byte| byte == 0xFF)?;
    let found = bytes[start..].iter().position(|&byte| byte != 0xFF)? + start;
    Some((bytes[found], &bytes[found + 1..]))
}

/// What follows the packed pixels at the start of `bytes`. In them a 0xFF byte is followed by a
/// zero, or by the number of a restart mark.
fn after_pixels(bytes: &[u8]) -> &[u8] {
    let is_marker = |pair: &[u8]| pair[0] == 0xFF && !matches!(pair[1], 0x00 | 0xD0..=0xD7 | 0xFF);
    let end = bytes.windows(2).position(is_marker);
    &bytes[end.unwrap_or(bytes.len())..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pictures_own_end_counts() {
        let preview = b"\xff\xd8\xff\xe1\0\x06\xff\xd8\xff\xd9".as_slice();
        let pixels = b"\xff\xda\0\x04\x01\x02\x11\xff\0\x22\xff\xd3\x33\xff\xff".as_slice();
        let second_scan = b"\xc4\0\x03\x07\xff\xda\0\x02\x44".as_slice();
        let end = b"\xff\xd9 and words after it".as_slice();
        for (parts, whole) in [
            (vec![preview, pixels, second_scan, end], true),
            (vec![preview, pixels, end], true),
            (vec![preview, pixels, second_scan], false),
            (vec![preview, pixels], false),
            (vec![preview], false),
            (vec![&preview[..8]], false),
            (vec![&preview[..5]], false),
            (vec![preview, b"\xff"], false),
            (vec![b"\xff\xd8\xff\x01\xff\xd9"], true),
            // A stray byte before a marker.
            (vec![b"\xff\xd8\x11\xff\xd9"], true),
        ] {
            assert_eq!(reaches_its_end(&parts.concat()), whole, "{parts:?}");
        }
    }
}
