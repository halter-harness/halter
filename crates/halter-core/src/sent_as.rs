//! What the model will get of each file that goes with a message, as a screen says it before the
//! message is sent.

use crate::picked_file::PickedFile;
use crate::picture_clearing::{Held, IN_ONE_STEP};
use crate::viewed::Made;

/// What the model gets of a file that goes with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentAs {
    /// The picture.
    Picture,
    /// The text of a PDF.
    Text,
    /// The path of a picture alone.
    Path(NoPicture),
}

/// Why the model gets no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPicture {
    /// It reads none.
    ReadsNone,
    /// Nobody has said whether it reads any.
    NobodySaid,
    /// It gets as many already as one message or one step may bring.
    TooMany,
}

/// What the model will get of each of `files`, in the order in which they go with one message, as
/// long as they can be saved. `reads_pictures` says whether it reads pictures, or is none when nobody
/// said.
pub fn sent_as(files: &[&PickedFile], reads_pictures: Option<bool>) -> Vec<SentAs> {
    let mut held = Held::default();
    let mut sent = Vec::new();
    for file in files {
        sent.push(
            match (&file.made, no_picture(&file.made, reads_pictures, held)) {
                (Made::Text { .. }, _) => SentAs::Text,
                (Made::Picture { .. }, Some(why)) => SentAs::Path(why),
                (Made::Picture { bytes, .. }, None) => {
                    held = held.and_one_of(bytes.len() as u64);
                    SentAs::Picture
                }
            },
        );
    }
    sent
}

/// Why what `made` holds can't be shown as a picture, or none when it can or is none.
///
/// It can't for a model that may not read it, as `reads_pictures` says. Nor can it once `held`, the
/// pictures that are new in the same step or message, leaves no room. The first one always has room.
pub(crate) fn no_picture(
    made: &Made,
    reads_pictures: Option<bool>,
    held: Held,
) -> Option<NoPicture> {
    let Made::Picture { bytes, .. } = made else {
        return None;
    };
    let with_this = held.and_one_of(bytes.len() as u64);
    match reads_pictures {
        Some(true) => {
            (held.pictures > 0 && !IN_ONE_STEP.hold(with_this)).then_some(NoPicture::TooMany)
        }
        Some(false) => Some(NoPicture::ReadsNone),
        None => Some(NoPicture::NobodySaid),
    }
}
