//! Saves the images and other files a tool answered with, and says where, since the model reads
//! only text.

use crate::added_tool::AnsweredFile;
use crate::grant::Mask;
use crate::tool::output_file::OutputFolder;

/// The most files of one answer that are saved. One line of a server can hold thousands of tiny
/// ones.
const MOST_FILES: usize = 20;

/// The most of the kind that is shown. It is the tool's own word.
const LONGEST_KIND: usize = 60;

/// The endings of the kinds of files that tools often answer with. A file of another kind gets
/// `bin`, so that a tool's words never go into a file's name.
const ENDINGS: [(&str, &str); 9] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
    ("image/svg+xml", "svg"),
    ("audio/wav", "wav"),
    ("audio/mpeg", "mp3"),
    ("application/pdf", "pdf"),
    ("application/zip", "zip"),
];

/// Saves `files`, which came with the answer to the call whose `tool_call_started` line has
/// record number `seq`, with every value that `mask` holds replaced. Returns a line about each
/// for the model.
pub(crate) fn save_files(
    folder: &mut OutputFolder,
    mask: &Mask,
    files: &[AnsweredFile],
    seq: u64,
) -> Vec<String> {
    let mut lines: Vec<String> = files
        .iter()
        .take(MOST_FILES)
        .enumerate()
        .map(|(index, file)| {
            let name = format!("{seq}-{}.{}", index + 1, ending(&file.mime_type));
            // Masked before the cut, which could leave part of a value that nothing finds.
            let kind = mask.text(&file.mime_type);
            let kind: String = kind.chars().take(LONGEST_KIND).collect();
            let bytes = file.bytes.len();
            match folder.save_file(&name, &mask.whole(&file.bytes)) {
                Ok(()) => {
                    format!("[A file of {bytes} bytes, {kind}, is in $HALTER_OUTPUTS/{name}]")
                }
                Err(problem) => {
                    format!(
                        "[A file of {bytes} bytes, {kind}, was not saved: {}]",
                        problem.reason()
                    )
                }
            }
        })
        .collect();
    if files.len() > MOST_FILES {
        let more = files.len() - MOST_FILES;
        lines.push(format!(
            "[{more} more files were not saved: one answer gets {MOST_FILES}]"
        ));
    }
    lines
}

fn ending(mime_type: &str) -> &'static str {
    ENDINGS
        .iter()
        .find(|(kind, _)| *kind == mime_type)
        .map_or("bin", |(_, ending)| ending)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::tool::output_file::OutputLimits;

    fn session_folder(name: &str) -> PathBuf {
        let name = format!("halter-answered-files-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn file(kind: &str, size: usize) -> AnsweredFile {
        AnsweredFile {
            mime_type: kind.to_owned(),
            bytes: vec![b'x'; size],
        }
    }

    #[test]
    fn at_most_20_files_of_an_answer_are_saved() {
        let session = session_folder("many");
        let mut folder = OutputFolder::new(&session, OutputLimits::DEFAULT);
        let files = vec![file("image/png", 1); 23];
        let lines = save_files(&mut folder, &Mask::default(), &files, 7);
        assert_eq!(lines.len(), 21);
        assert!(lines[19].ends_with("$HALTER_OUTPUTS/7-20.png]"));
        assert_eq!(
            lines[20],
            "[3 more files were not saved: one answer gets 20]"
        );
        assert_eq!(fs::read_dir(session.join("outputs")).unwrap().count(), 20);
        let all_of_them = save_files(&mut folder, &Mask::default(), &files[..20], 8);
        assert_eq!(all_of_them.len(), 20, "{all_of_them:?}");
        fs::remove_dir_all(session).unwrap();
    }

    #[test]
    fn a_file_over_what_is_left_of_the_sessions_limit_is_not_saved() {
        let session = session_folder("limit");
        let limits = OutputLimits {
            per_session: 10,
            ..OutputLimits::DEFAULT
        };
        let mut folder = OutputFolder::new(&session, limits);
        let long_kind = "k".repeat(100);
        let files = [
            file("application/pdf", 6),
            file(&long_kind, 5),
            file("x", 4),
        ];
        let lines = save_files(&mut folder, &Mask::default(), &files, 7);
        let kind = &long_kind[..60];
        assert_eq!(
            lines,
            [
                "[A file of 6 bytes, application/pdf, is in $HALTER_OUTPUTS/7-1.pdf]".to_owned(),
                format!(
                    "[A file of 5 bytes, {kind}, was not saved: the session's limit for saved \
                     output is reached]"
                ),
                "[A file of 4 bytes, x, is in $HALTER_OUTPUTS/7-3.bin]".to_owned(),
            ]
        );
        assert!(!session.join("outputs/7-2.bin").exists());
        fs::remove_dir_all(session).unwrap();
    }

    #[test]
    fn a_name_that_is_there_already_is_not_written_through() {
        let session = session_folder("taken");
        let taken = session.join("outputs/7-1.bin");
        fs::create_dir_all(session.join("outputs")).unwrap();
        fs::write(&taken, "an earlier output").unwrap();
        let mut folder = OutputFolder::new(&session, OutputLimits::DEFAULT);
        let lines = save_files(&mut folder, &Mask::default(), &[file("x", 4)], 7);
        assert!(lines[0].contains("was not saved: File exists"), "{lines:?}");
        assert_eq!(fs::read_to_string(taken).unwrap(), "an earlier output");
        fs::remove_dir_all(session).unwrap();
    }
}
