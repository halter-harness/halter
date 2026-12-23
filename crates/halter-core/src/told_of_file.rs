//! Saves what was made of a file, and says what the model reads of it.

use crate::file_reader::request::{PictureFormat, WrittenPicture};
use crate::grant::Mask;
use crate::picture::SavedPicture;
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
/// the session folder. A picture is saved only for a model that reads pictures, as `reads_pictures`
/// says. The text of a PDF is masked with `mask`, and saved only when it is long.
pub(crate) fn told_of_file(
    viewed: Viewed,
    reads_pictures: Option<bool>,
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
            if let Some(why_not) = not_for_the_model(&asked, &picture, reads_pictures) {
                return Told::why_not(why_not);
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

/// What is said in place of `picture` to a model that may not read it, or none when it does.
fn not_for_the_model(
    asked: &ViewInput,
    picture: &WrittenPicture,
    reads_pictures: Option<bool>,
) -> Option<String> {
    let instead = match reads_pictures {
        Some(true) => return None,
        Some(false) => READS_NO_PICTURES,
        None => MAY_READ_NO_PICTURES,
    };
    let what = match asked.page {
        Some(_) => "a page is shown as a picture".to_owned(),
        None => format!("picture, {}", picture.original),
    };
    Some(format!("{}: {what}. {instead}", asked.named()))
}

fn ending(format: PictureFormat) -> &'static str {
    match format {
        PictureFormat::Png => "png",
        PictureFormat::Jpeg => "jpg",
        PictureFormat::Gif => "gif",
        PictureFormat::WebP => "webp",
    }
}
