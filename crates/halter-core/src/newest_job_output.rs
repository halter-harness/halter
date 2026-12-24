//! Reads back the newest part of what a background job has printed, for a client that shows it.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::tool::job_file::{job_file, not_saved_file, older_job_file};

/// The end of a job's output as its files hold it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewestJobOutput {
    /// The text, which starts with a whole line. Bytes that are no UTF-8 are replaced.
    pub text: String,
    /// Whether the files hold more output before that.
    pub has_more_before: bool,
    /// Why the files hold nothing that the job printed after this, when they stopped taking it.
    pub not_saved_after: Option<String>,
}

/// How many bytes of the output of `job` the session's `outputs` folder holds now. A job that has
/// printed nothing has no file and gives 0.
///
/// # Errors
///
/// Fails when a file is there and cannot be looked at.
pub fn job_output_size(outputs: &Path, job: u32) -> io::Result<u64> {
    let mut size = 0;
    for name in [older_job_file(job), job_file(job)] {
        size += match outputs.join(name).metadata() {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
    }
    Ok(size)
}

/// Reads the last `most` bytes of the saved output of `job` from the session's `outputs` folder. The
/// job may print meanwhile. A job that has printed nothing has no file and gives an empty text.
///
/// # Errors
///
/// Fails when a file is there and cannot be read.
pub fn newest_job_output(outputs: &Path, job: u32, most: u64) -> io::Result<NewestJobOutput> {
    let (newest, mut has_more_before) = end_of(&outputs.join(job_file(job)), most)?;
    let room = most - newest.len() as u64;
    let (mut bytes, more_in_older) = end_of(&outputs.join(older_job_file(job)), room)?;
    has_more_before |= more_in_older;
    bytes.extend(newest);
    if has_more_before {
        // The first line may have lost its start. One that is all there is stays.
        let before_the_last = &bytes[..bytes.len().saturating_sub(1)];
        let line_break = before_the_last.iter().position(|byte| *byte == b'\n');
        bytes.drain(..line_break.map_or(0, |at| at + 1));
    }
    Ok(NewestJobOutput {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        has_more_before,
        not_saved_after: match fs::read_to_string(outputs.join(not_saved_file(job))) {
            Ok(why) => Some(why),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        },
    })
}

/// The last `most` bytes of the file at `path`, and whether it has more before them. Nothing when
/// there is no file.
fn end_of(path: &Path, most: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), false)),
        Err(error) => return Err(error),
    };
    let skipped = file.metadata()?.len().saturating_sub(most);
    file.seek(SeekFrom::Start(skipped))?;
    let mut bytes = Vec::new();
    file.take(most).read_to_end(&mut bytes)?;
    Ok((bytes, skipped > 0))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let folder =
                std::env::temp_dir().join(format!("halter-newest-{}-{name}", std::process::id()));
            fs::create_dir_all(&folder).unwrap();
            Scratch(folder)
        }

        fn newest(&self, most: u64) -> (String, bool) {
            let output = newest_job_output(&self.0, 2, most).unwrap();
            (output.text, output.has_more_before)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_end_of_the_output_is_read_across_both_files_from_a_whole_line_on() {
        let scratch = Scratch::new("both");
        assert_eq!(scratch.newest(9), (String::new(), false));
        assert_eq!(job_output_size(&scratch.0, 2).unwrap(), 0);

        fs::write(scratch.0.join("job-2.txt"), "three\nfour\n").unwrap();
        assert_eq!(scratch.newest(11), ("three\nfour\n".to_owned(), false));
        assert_eq!(scratch.newest(10), ("four\n".to_owned(), true));

        fs::write(scratch.0.join("job-2.old.txt"), "one\ntwo\n").unwrap();
        assert_eq!(job_output_size(&scratch.0, 2).unwrap(), 19);
        let whole = "one\ntwo\nthree\nfour\n".to_owned();
        assert_eq!(scratch.newest(19), (whole, false));
        assert_eq!(scratch.newest(17), ("two\nthree\nfour\n".to_owned(), true));
        assert_eq!(scratch.newest(11), ("four\n".to_owned(), true));
    }

    #[test]
    fn a_long_line_with_no_break_is_shown_from_its_middle() {
        let scratch = Scratch::new("line");
        fs::write(scratch.0.join("job-2.txt"), b"abc\xffdef").unwrap();
        assert_eq!(scratch.newest(4), ("\u{fffd}def".to_owned(), true));
        fs::write(scratch.0.join("job-2.txt"), "abcdefgh\n").unwrap();
        assert_eq!(scratch.newest(4), ("fgh\n".to_owned(), true));
        assert_eq!(scratch.newest(1), ("\n".to_owned(), true));
        assert_eq!(scratch.newest(0), (String::new(), true));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_no_job_that_printed_nothing() {
        let scratch = Scratch::new("unreadable");
        fs::create_dir(scratch.0.join("job-2.not-saved.txt")).unwrap();
        assert!(newest_job_output(&scratch.0, 2, 9).is_err());

        let no_folder = scratch.0.join("file");
        fs::write(&no_folder, "").unwrap();
        assert!(job_output_size(&no_folder, 2).is_err());
        assert!(end_of(&no_folder.join("job-2.txt"), 9).is_err());
    }
}
