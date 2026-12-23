//! Saves what was made of a file, and says what the model reads of it.

use crate::file_reader::request::{PictureFormat, WrittenPicture};
use crate::grant::Mask;
use crate::picture::SavedPicture;
use crate::picture_clearing::{Held, IN_ONE_STEP};
use crate::sha256::sha256_hex;
use crate::tool::output_file::NotSaved;
use crate::view_input::ViewInput;
use crate::viewed::{
    LONGEST_SHOWN_TEXT, MAY_READ_NO_PICTURES, Made, READS_NO_PICTURES, Viewed, pdf_words,
    picture_words,
};

/// What the model reads of one file, and what was saved for it.
pub(crate) struct Told {
    pub(crate) text: String,
    /// Whether the model gets what it was to see, and not only the reason why it doesn't.
    pub(crate) is_shown: bool,
    /// The saved text of a PDF, as a path inside the session folder.
    pub(crate) text_file: Option<String>,
    /// The picture that goes with the text.
    pub(crate) picture: Option<SavedPicture>,
}

impl Told {
    fn not_saved(asked: &ViewInput, what: &str, problem: &NotSaved) -> Told {
        Told::why_not(format!(
            "{}: the {what} can't be shown, since it was not saved: {}.",
            asked.named(),
            problem.reason()
        ))
    }

    fn why_not(text: String) -> Told {
        Told {
            text,
            is_shown: false,
            text_file: None,
            picture: None,
        }
    }
}

/// Saves what `viewed` holds with `save`, and gives what the model is told of it. One that couldn't
/// be saved is not shown, since the next request is built from what is saved.
///
/// `save` gets the ending of a file's name and its bytes, and returns where it is, as a path inside
/// the session folder. With a `no_picture`, a picture is not saved, and the model reads that instead. The text of a PDF is masked with `mask`, and saved only when it is long.
pub(crate) fn told_of_file(
    viewed: Viewed,
    no_picture: Option<&str>,
    mask: &Mask,
    save: impl FnOnce(&str, &[u8]) -> Result<String, NotSaved>,
) -> Told {
    let Viewed {
        asked,
        source_sha256,
        made,
    } = viewed;
    match made {
        Made::Picture { picture, bytes } => {
            if let Some(instead) = no_picture {
                return Told::why_not(words_without_picture(&asked, &picture, instead));
            }
            let file = match save(ending(picture.format), &bytes) {
                Ok(file) => file,
                Err(problem) => return Told::not_saved(&asked, "picture", &problem),
            };
            Told {
                text: picture_words(&asked, &picture),
                is_shown: true,
                text_file: None,
                picture: Some(SavedPicture {
                    file,
                    sha256: sha256_hex(&bytes),
                    bytes: bytes.len() as u64,
                    format: picture.format,
                    size: picture.size,
                    source_sha256,
                }),
            }
        }
        Made::Text { text, words } => {
            let words = mask.text(&words);
            let (place, text_file) = if words.len() <= LONGEST_SHOWN_TEXT {
                ("The text of every page is below.".to_owned(), None)
            } else {
                match save("txt", words.as_bytes()) {
                    Ok(file) => (
                        format!(
                            "The text of every page is in {}, {} lines.",
                            for_the_model(&file),
                            words.lines().count()
                        ),
                        Some(file),
                    ),
                    Err(problem) => return Told::not_saved(&asked, "text", &problem),
                }
            };
            let place = format!("{place} Each page starts with a line such as === page 7 ===.");
            let mut told = pdf_words(&asked, &text, &place);
            if text_file.is_none() {
                told.push_str("\n\n");
                told.push_str(&words);
            }
            Told {
                text: told,
                is_shown: true,
                text_file,
                picture: None,
            }
        }
    }
}

/// How the model names a saved `file`, a path inside the session folder. It knows the outputs folder
/// by its variable alone.
pub(crate) fn for_the_model(file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    format!("$HALTER_OUTPUTS/{name}")
}

/// Why what `made` holds can't be shown as a picture, or none when it can or is none.
///
/// It can't for a model that may not read it, as `reads_pictures` says. Nor can it once `held`, the
/// pictures that are new in the same step, leaves no room, for which `too_many` is the reason. The
/// first one always has room.
pub(crate) fn why_no_picture(
    made: &Made,
    reads_pictures: Option<bool>,
    held: Held,
    too_many: &'static str,
) -> Option<&'static str> {
    let Made::Picture { bytes, .. } = made else {
        return None;
    };
    let with_this = held.and_one_of(bytes.len() as u64);
    match reads_pictures {
        Some(true) => (held.pictures > 0 && !IN_ONE_STEP.hold(with_this)).then_some(too_many),
        Some(false) => Some(READS_NO_PICTURES),
        None => Some(MAY_READ_NO_PICTURES),
    }
}

/// What is said of `picture` to a model that gets the words `instead` of it.
fn words_without_picture(asked: &ViewInput, picture: &WrittenPicture, instead: &str) -> String {
    let what = match asked.page {
        Some(_) => "a page is shown as a picture".to_owned(),
        None => format!("picture, {}", picture.original),
    };
    format!("{}: {what}. {instead}", asked.named())
}

fn ending(format: PictureFormat) -> &'static str {
    match format {
        PictureFormat::Png => "png",
        PictureFormat::Jpeg => "jpg",
        PictureFormat::Gif => "gif",
        PictureFormat::WebP => "webp",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_reader::request::PixelSize;

    #[test]
    fn the_first_picture_of_a_step_is_shown_however_large_and_the_next_only_with_room() {
        let size = PixelSize {
            width: 8,
            height: 8,
        };
        let picture = |bytes: u64| Made::Picture {
            picture: WrittenPicture {
                format: PictureFormat::Png,
                size,
                original: size,
                is_flawed: false,
            },
            bytes: vec![0; usize::try_from(bytes).unwrap()],
        };
        let none = Held::default();
        let shown = |bytes, held| why_no_picture(&picture(bytes), Some(true), held, "full");

        assert_eq!(shown(IN_ONE_STEP.bytes + 1, none), None);
        let one = none.and_one_of(1);
        assert_eq!(shown(IN_ONE_STEP.bytes - 1, one), None);
        assert_eq!(shown(IN_ONE_STEP.bytes, one), Some("full"));
    }
}
