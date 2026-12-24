//! Takes the header of a model file apart, one value after the other.

use super::ModelFileError;

/// The most that is read of a header. The largest known ones, with a word list of some hundred
/// thousand entries, take about 30 MB.
pub const MOST_HEADER_BYTES: usize = 64 * 1024 * 1024;

/// The start of a model file, and how far it has been read.
pub(super) struct HeaderBytes<'a> {
    start: &'a [u8],
    file_bytes: u64,
    position: usize,
}

/// One value of the header's list of facts. Only the kinds Halter uses are kept.
pub(super) enum Fact<'a> {
    Number(u64),
    Text(&'a [u8]),
    List(List<'a>),
    Other,
}

/// A list of values of one kind, still as the file has it.
#[derive(Clone, Copy)]
pub(super) struct List<'a> {
    kind: u32,
    bytes: &'a [u8],
}

impl<'a> List<'a> {
    /// The text at `index`, or none when the list is shorter or holds no texts.
    pub(super) fn text_at(&self, index: u64) -> Option<&'a [u8]> {
        if self.kind != TEXT {
            return None;
        }
        let mut texts = HeaderBytes::new(self.bytes, self.bytes.len() as u64);
        for _ in 0..index {
            texts.text().ok()?;
        }
        texts.text().ok()
    }

    /// The whole number at `index`, or none when there is none. A yes counts as 1 and a no as 0.
    pub(super) fn number_at(&self, index: u64) -> Option<u64> {
        let size = usize::try_from(size_of_number(self.kind).ok()?).ok()?;
        let bytes = self
            .bytes
            .chunks_exact(size)
            .nth(usize::try_from(index).ok()?)?;
        if self.kind == BOOL {
            return bytes.first().map(|byte| u64::from(*byte != 0));
        }
        whole_number(self.kind, bytes)
    }
}

impl<'a> HeaderBytes<'a> {
    pub(super) fn new(start: &'a [u8], file_bytes: u64) -> HeaderBytes<'a> {
        HeaderBytes {
            start,
            file_bytes,
            position: 0,
        }
    }

    /// How many bytes have been read.
    pub(super) fn position(&self) -> u64 {
        self.position as u64
    }

    /// The next `length` bytes. A length that the file claims is compared with the limits before
    /// anything is read, so a made-up one costs nothing.
    pub(super) fn take(&mut self, length: u64) -> Result<&'a [u8], ModelFileError> {
        let end = self
            .position()
            .checked_add(length)
            .ok_or(ModelFileError::HeaderTooLarge)?;
        if end > self.file_bytes {
            return Err(ModelFileError::Broken("the file ends inside its header"));
        }
        let end = usize::try_from(end)
            .ok()
            .filter(|end| *end <= MOST_HEADER_BYTES)
            .ok_or(ModelFileError::HeaderTooLarge)?;
        let taken = self
            .start
            .get(self.position..end)
            .ok_or(ModelFileError::NeedsMore)?;
        self.position = end;
        Ok(taken)
    }

    /// The next whole number of four bytes.
    pub(super) fn u32(&mut self) -> Result<u32, ModelFileError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// The next whole number of eight bytes.
    pub(super) fn u64(&mut self) -> Result<u64, ModelFileError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn array<const LENGTH: usize>(&mut self) -> Result<[u8; LENGTH], ModelFileError> {
        let bytes = self.take(LENGTH as u64)?;
        Ok(bytes.try_into().expect("take gives as many as asked for"))
    }

    /// The next text, which has its length in front.
    pub(super) fn text(&mut self) -> Result<&'a [u8], ModelFileError> {
        let length = self.u64()?;
        self.take(length)
    }

    /// The next text, where only a name can stand. Some versions of llama.cpp end a name at a zero
    /// byte, so one that goes on after it would be another name to them than to Halter.
    pub(super) fn name(&mut self) -> Result<&'a str, ModelFileError> {
        std::str::from_utf8(self.text()?)
            .ok()
            .filter(|name| !name.contains('\0'))
            .ok_or(ModelFileError::Broken("a name in its header isn't text"))
    }

    /// The next value, with its kind in front.
    pub(super) fn fact(&mut self) -> Result<Fact<'a>, ModelFileError> {
        match self.u32()? {
            LIST => Ok(Fact::List(self.list()?)),
            TEXT => Ok(Fact::Text(self.text()?)),
            kind => {
                let bytes = self.take(size_of_number(kind)?)?;
                Ok(whole_number(kind, bytes).map_or(Fact::Other, Fact::Number))
            }
        }
    }

    fn list(&mut self) -> Result<List<'a>, ModelFileError> {
        let kind = self.u32()?;
        let count = self.u64()?;
        let start = self.position;
        if kind == TEXT {
            for _ in 0..count {
                self.text()?;
            }
        } else {
            let bytes = count.checked_mul(size_of_number(kind)?);
            self.take(bytes.ok_or(ModelFileError::HeaderTooLarge)?)?;
        }
        let bytes = &self.start[start..self.position];
        Ok(List { kind, bytes })
    }
}

const BOOL: u32 = 7;
const TEXT: u32 = 8;
const LIST: u32 = 9;

fn size_of_number(kind: u32) -> Result<u64, ModelFileError> {
    match kind {
        // u8, i8 and bool.
        0 | 1 | 7 => Ok(1),
        // u16 and i16.
        2 | 3 => Ok(2),
        // u32, i32 and f32.
        4..=6 => Ok(4),
        // u64, i64 and f64.
        10..=12 => Ok(8),
        _ => Err(ModelFileError::Broken(
            "its header has a kind of value that doesn't exist",
        )),
    }
}

/// The value of a whole number that isn't negative.
fn whole_number(kind: u32, bytes: &[u8]) -> Option<u64> {
    // f32, bool and f64 are no whole numbers.
    if matches!(kind, 6 | 7 | 12) {
        return None;
    }
    let is_signed = matches!(kind, 1 | 3 | 5 | 11);
    if is_signed && bytes.last().is_some_and(|last| *last >= 0x80) {
        return None;
    }
    let mut wide = [0; 8];
    wide.get_mut(..bytes.len())?.copy_from_slice(bytes);
    Some(u64::from_le_bytes(wide))
}
