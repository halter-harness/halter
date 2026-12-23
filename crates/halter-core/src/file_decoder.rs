//! Turns the bytes of a stranger's file into what a model is shown, in the process that can reach
//! nothing.

use std::path::{Path, PathBuf};

use tokio::sync::OnceCell;

use crate::clock::Clock;
use crate::file_reader::request::{FileKind, ReaderReply, ReaderRequest, Region, Unreadable};
use crate::file_reader::{Answer, FileReader, ReadFailure, ReaderCheckError};
use crate::grant::Mask;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::unseen_characters::with_unseen_written_out;
use crate::viewed::Made;

/// The longest reason a decoder gives that is shown, in characters.
const LONGEST_REASON: usize = 300;

/// Decodes the files of one session.
#[derive(Debug)]
pub(crate) struct FileDecoder {
    reader: FileReader,
    /// Set once the reader's sandbox was seen to hold.
    checked: OnceCell<()>,
    /// Hides the credentials the session was granted.
    mask: Mask,
    session_folder: PathBuf,
}

/// Why nothing was made of a file.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NotDecoded {
    /// The reader was not seen to be safe, so it got nothing.
    #[error("it was not opened, since {0}")]
    NotChecked(#[from] ReaderCheckError),
    /// The reader gave no answer.
    #[error(transparent)]
    NotRead(#[from] ReadFailure),
    /// The reader can't show it.
    #[error("{0}")]
    Unreadable(Unreadable),
    /// A part of a PDF was asked for, and no page.
    #[error("a region of a PDF needs page as well")]
    RegionOfNoPage,
    /// The reader answered something that was not asked.
    #[error("the process that reads files answered another question")]
    AnotherAnswer,
}

impl FileDecoder {
    /// A decoder in a sandbox of its own, for the session in `session_folder` that runs in
    /// `sandbox`.
    pub(crate) fn sandboxed(sandbox: &SessionSandbox, session_folder: &Path) -> FileDecoder {
        FileDecoder {
            reader: sandbox.file_reader().clone(),
            checked: OnceCell::new(),
            mask: sandbox.mask().clone(),
            session_folder: session_folder.to_path_buf(),
        }
    }

    /// A decoder in a container that is the boundary, where the halter binary is at `entry`. No
    /// credential is granted there, and there is no sandbox to check.
    pub(crate) fn outside(entry: &Path, session_folder: &Path) -> FileDecoder {
        FileDecoder {
            reader: FileReader::outside(entry.to_path_buf()),
            checked: OnceCell::new_with(Some(())),
            mask: Mask::default(),
            session_folder: session_folder.to_path_buf(),
        }
    }

    /// Makes a picture or the text of a PDF of `file`: all of it, its `page` or the `region` of
    /// either.
    ///
    /// The reader's sandbox is checked before the first file, and again when it was not seen to
    /// hold. Dropping the future stops the reader.
    pub(crate) async fn decode(
        &self,
        page: Option<u32>,
        region: Option<Region>,
        file: &[u8],
        clock: &impl Clock,
    ) -> Result<Made, NotDecoded> {
        self.checked
            .get_or_try_init(|| self.reader.check(&self.session_folder, clock))
            .await?;
        let request = match page {
            Some(page) => ReaderRequest::PdfPage { page, region },
            None => ReaderRequest::Picture { region },
        };
        let answer = self.reader.read(&request, file, clock).await?;
        let is_whole_pdf = answer.reply
            == ReaderReply::Unreadable {
                reason: Unreadable::NotAPicture {
                    kind: FileKind::Pdf,
                },
            };
        match (is_whole_pdf, region) {
            (true, Some(_)) => Err(NotDecoded::RegionOfNoPage),
            (true, None) => made_from(self.reader.read_pdf_text(file, clock).await?),
            (false, _) => made_from(answer),
        }
    }

    /// `reason` in one line of what a screen shows, cut when it is long. A file can have written
    /// it.
    pub(crate) fn cleaned(&self, reason: &str) -> String {
        cleaned(&self.mask, reason)
    }
}

/// What the reader's `answer` holds, or why it holds nothing to show.
fn made_from(answer: Answer) -> Result<Made, NotDecoded> {
    match answer.reply {
        ReaderReply::Picture { picture } => Ok(Made::Picture {
            picture,
            bytes: answer.contents,
        }),
        ReaderReply::PdfText { text } => match String::from_utf8(answer.contents) {
            Ok(words) => Ok(Made::Text { text, words }),
            Err(_) => Err(NotDecoded::AnotherAnswer),
        },
        ReaderReply::Unreadable { reason } => Err(NotDecoded::Unreadable(reason)),
        ReaderReply::Identified { .. } | ReaderReply::GotOut { .. } => {
            Err(NotDecoded::AnotherAnswer)
        }
    }
}

fn cleaned(mask: &Mask, reason: &str) -> String {
    // Masked before the cut, which could leave part of a value that nothing finds.
    let masked = mask.text(reason);
    let line = masked.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown: String = with_unseen_written_out(&line)
        .chars()
        .take(LONGEST_REASON)
        .collect();
    shown.trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grant::mask_for;

    #[test]
    fn a_credential_at_the_cut_of_a_long_reason_leaves_nothing_of_itself() {
        let token = "made-up-token-0123456789";
        let mask = mask_for(
            &["CI_TOKEN".to_owned()],
            &[("CI_TOKEN".into(), token.into())],
        );
        let start = "x".repeat(LONGEST_REASON - 10);
        let reason = cleaned(&mask, &format!("{start}{token} and more"));
        assert_eq!(reason.chars().count(), LONGEST_REASON);
        assert!(!reason.contains("made-up"), "{reason}");
    }
}
