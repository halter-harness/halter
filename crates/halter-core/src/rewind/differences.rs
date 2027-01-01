//! Reads what a rewind would change in each file, for a person to look at before it is done.

use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoint_store::stored_contents::StoredContents;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::grant::Mask;
use crate::rewind::restoring::contents_id;
use crate::rewind::{NAMED_PATHS, PlannedFiles};
use crate::rewind_plan::{PathToRestore, Stored};

/// The most bytes a file may hold for its text to be told.
const MOST_FILE_BYTES: usize = 1024 * 1024;

/// How much text is told in all. The file that goes past it is the last one.
const MOST_TEXT_BYTES: usize = 8 * MOST_FILE_BYTES;

/// How much is read in all, text or not, since a session does nothing else meanwhile. The file
/// that goes past it is the last one.
const MOST_READ_BYTES: usize = 64 * MOST_FILE_BYTES;

/// What a rewind would change in the files it puts back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDifferences {
    /// The first of the files, sorted by path, as in the receipt.
    pub files: Vec<FileDifference>,
    /// How many more files the rewind would put back.
    pub more: u64,
}

/// One file as it is and as a rewind would leave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDifference {
    /// The path, as the receipt names it.
    pub path: String,
    /// What is there now, or none when nothing is.
    pub now: Option<HeldFile>,
    /// What would be there, or none when nothing would.
    pub then: Option<HeldFile>,
}

/// A file or a link with what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldFile {
    /// A file.
    File {
        /// Its permission bits.
        mode: u32,
        /// What it holds.
        contents: FileContents,
    },
    /// A symbolic link.
    Link {
        /// Where it leads, or none when the store no longer has that.
        target: Option<String>,
    },
}

/// What a file holds, as far as a person can read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileContents {
    /// This text.
    Text(String),
    /// So many bytes that are not UTF-8 text.
    NotText {
        /// How many there are.
        bytes: usize,
    },
    /// More bytes than are told.
    TooLong {
        /// How many there are.
        bytes: usize,
    },
    /// Something the store no longer has.
    Gone,
}

/// What the plan in `files` would change in each file it puts back, up to a limit. A credential
/// that `mask` knows is hidden in all of it.
pub(crate) async fn differences(
    PlannedFiles { plan, jobs }: &PlannedFiles,
    mask: &Mask,
    clock: &impl Clock,
) -> Result<FileDifferences, CheckpointFailure> {
    differences_at(&plan.restore, jobs, mask, clock).await
}

/// What `paths` hold now and held then, as [`differences`] tells it of a plan.
pub(super) async fn differences_at(
    paths: &[PathToRestore],
    jobs: &StoreJobs,
    mask: &Mask,
    clock: &impl Clock,
) -> Result<FileDifferences, CheckpointFailure> {
    let all = paths.len();
    let mut paths: Vec<(String, &PathToRestore)> = paths
        .iter()
        .map(|path| (mask.text(&path.path.to_string()), path))
        .collect();
    if paths.is_empty() {
        return Ok(FileDifferences::default());
    }
    paths.sort_by(|(a, _), (b, _)| a.cmp(b));
    paths.truncate(NAMED_PATHS);
    let contents = paths
        .iter()
        .flat_map(|(_, path)| [&path.now, &path.then])
        .filter_map(|stored| stored.as_ref().map(contents_id))
        .collect();
    let mut contents = jobs.read(contents, clock).await?;

    let mut files = Vec::new();
    let (mut text, mut read) = (0, 0);
    for (name, path) in paths {
        if text > MOST_TEXT_BYTES || read > MOST_READ_BYTES {
            break;
        }
        let now = held(path.now.as_ref(), &mut contents, mask, clock).await?;
        let then = held(path.then.as_ref(), &mut contents, mask, clock).await?;
        for held in [&now, &then].into_iter().flatten() {
            text += text_bytes(held);
            read += read_bytes(held);
        }
        files.push(FileDifference {
            path: name,
            now,
            then,
        });
    }
    let more = (all - files.len()) as u64;
    Ok(FileDifferences { files, more })
}

/// What `stored` holds, which is the next of `contents`.
async fn held(
    stored: Option<&Stored>,
    contents: &mut StoredContents,
    mask: &Mask,
    clock: &impl Clock,
) -> Result<Option<HeldFile>, CheckpointFailure> {
    let Some(stored) = stored else {
        return Ok(None);
    };
    let bytes = contents.next(clock).await?;
    Ok(Some(match stored {
        Stored::File { mode, .. } => HeldFile::File {
            mode: *mode,
            contents: bytes.map_or(FileContents::Gone, |bytes| readable(bytes, mask)),
        },
        Stored::Link { .. } => HeldFile::Link {
            target: bytes.map(|bytes| mask.text(&String::from_utf8_lossy(&bytes))),
        },
    }))
}

pub(super) fn readable(bytes: Vec<u8>, mask: &Mask) -> FileContents {
    let length = bytes.len();
    if length > MOST_FILE_BYTES {
        return FileContents::TooLong { bytes: length };
    }
    match String::from_utf8(bytes) {
        Ok(text) => FileContents::Text(mask.text(&text)),
        Err(_) => FileContents::NotText { bytes: length },
    }
}

impl FileDifference {
    /// The same with each credential that `mask` knows hidden in all of it.
    pub(super) fn hidden_by(self, mask: &Mask) -> FileDifference {
        let hidden = |held: HeldFile| match held {
            HeldFile::File {
                mode,
                contents: FileContents::Text(text),
            } => HeldFile::File {
                mode,
                contents: FileContents::Text(mask.text(&text)),
            },
            HeldFile::File {
                mode,
                contents:
                    contents @ (FileContents::NotText { .. }
                    | FileContents::TooLong { .. }
                    | FileContents::Gone),
            } => HeldFile::File { mode, contents },
            HeldFile::Link { target } => HeldFile::Link {
                target: target.map(|target| mask.text(&target)),
            },
        };
        FileDifference {
            path: mask.text(&self.path),
            now: self.now.map(hidden),
            then: self.then.map(hidden),
        }
    }
}

/// How many bytes of text `held` tells.
fn text_bytes(held: &HeldFile) -> usize {
    match held {
        HeldFile::File {
            contents: FileContents::Text(text),
            ..
        } => text.len(),
        HeldFile::File { .. } | HeldFile::Link { .. } => 0,
    }
}

/// How many bytes were read to tell of `held`.
fn read_bytes(held: &HeldFile) -> usize {
    match held {
        HeldFile::File { contents, .. } => match contents {
            FileContents::Text(text) => text.len(),
            FileContents::NotText { bytes } | FileContents::TooLong { bytes } => *bytes,
            FileContents::Gone => 0,
        },
        HeldFile::Link { target } => target.as_ref().map_or(0, String::len),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::checkpoint_store::serve_job::StorePaths;
    use crate::checkpoint_store::store_jobs::StorePlace;
    use crate::clock::ManualClock;
    use crate::grant::mask_for;
    use crate::rewind_plan::RewindPlan;
    use crate::workspace_path::WorkspacePath;

    /// A store whose contents a test writes, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        /// A store that answers with each of these contents in turn, or that it has none.
        fn holding(name: &str, contents: &[Option<&[u8]>]) -> Scratch {
            let folder = std::env::temp_dir()
                .join(format!("halter-differences-{}-{name}", std::process::id()));
            fs::create_dir_all(&folder).unwrap();
            let mut answer = Vec::new();
            for held in contents {
                match held {
                    Some(bytes) => {
                        answer.extend(format!("{{\"bytes\":{}}}\n", bytes.len()).bytes());
                        answer.extend_from_slice(bytes);
                    }
                    None => answer.extend(b"\"missing\"\n"),
                }
            }
            fs::write(folder.join("contents"), answer).unwrap();
            Scratch(folder)
        }

        async fn differences(
            &self,
            restore: Vec<PathToRestore>,
            mask: &Mask,
        ) -> Result<FileDifferences, CheckpointFailure> {
            let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/stored_contents_stand_in.sh");
            let paths = StorePaths {
                git: "/nowhere/git".into(),
                store: self.0.clone(),
                workspace: "/nowhere/workspace".into(),
            };
            let files = PlannedFiles {
                plan: RewindPlan {
                    restore,
                    ..RewindPlan::default()
                },
                jobs: StoreJobs::new(StorePlace::Outside(entry), paths),
            };
            let clock = ManualClock::new(jiff::Timestamp::UNIX_EPOCH);
            differences(&files, mask, &clock).await
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A drop cannot report an error, and what is left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn file(mode: u32) -> Stored {
        let contents = "1".repeat(40);
        Stored::File { contents, mode }
    }

    fn path(
        name: &str,
        now: impl Into<Option<Stored>>,
        then: impl Into<Option<Stored>>,
    ) -> PathToRestore {
        PathToRestore {
            beside_jobs: Vec::new(),
            path: WorkspacePath::new(name).unwrap(),
            now: now.into(),
            then: then.into(),
            stays: Vec::new(),
        }
    }

    fn text(mode: u32, text: &str) -> HeldFile {
        let contents = FileContents::Text(text.to_owned());
        HeldFile::File { mode, contents }
    }

    fn unreadable(contents: FileContents) -> HeldFile {
        let mode = 0o644;
        HeldFile::File { mode, contents }
    }

    #[tokio::test]
    async fn each_file_comes_with_its_text_now_and_then_sorted_by_path() {
        let scratch = Scratch::holding(
            "sorted",
            &[
                Some(b"new\n"),
                Some(b"old\n"),
                Some(b"made\n"),
                Some(b"a/b"),
            ],
        );
        let link = Stored::Link {
            target: "2".repeat(40),
        };
        let restore = vec![
            path("c", None, link),
            path("b", file(0o755), None),
            path("a", file(0o644), file(0o600)),
        ];

        let told = scratch
            .differences(restore, &Mask::default())
            .await
            .unwrap();

        let wanted = [
            ("a", Some(text(0o644, "new\n")), Some(text(0o600, "old\n"))),
            ("b", Some(text(0o755, "made\n")), None),
            (
                "c",
                None,
                Some(HeldFile::Link {
                    target: Some("a/b".to_owned()),
                }),
            ),
        ]
        .map(|(path, now, then)| FileDifference {
            path: path.to_owned(),
            now,
            then,
        });
        assert_eq!(told.files, wanted);
        assert_eq!(told.more, 0);
    }

    #[tokio::test]
    async fn contents_no_person_can_read_are_only_counted() {
        let longest = vec![b'a'; 1 << 20];
        let longer = vec![b'a'; (1 << 20) + 1];
        let held = [Some(&b"\xff\x00"[..]), Some(&longer), None, Some(&longest)];
        let scratch = Scratch::holding("unread", &held);
        let restore = vec![
            path("a", file(0o644), file(0o644)),
            path("b", file(0o644), file(0o644)),
        ];

        let told = scratch
            .differences(restore, &Mask::default())
            .await
            .unwrap();

        let [a, b] = &told.files[..] else {
            panic!("two files were asked for: {}", told.files.len());
        };
        assert_eq!(a.now, Some(unreadable(FileContents::NotText { bytes: 2 })));
        let bytes = longer.len();
        assert_eq!(a.then, Some(unreadable(FileContents::TooLong { bytes })));
        assert_eq!(b.now, Some(unreadable(FileContents::Gone)));
        assert!(matches!(
            &b.then,
            Some(HeldFile::File { contents: FileContents::Text(text), .. })
                if text.len() == longest.len()
        ));
    }

    #[tokio::test]
    async fn files_after_so_much_text_and_after_the_first_500_are_only_counted() {
        let long = vec![b'a'; MOST_FILE_BYTES];
        let scratch = Scratch::holding("much", &[Some(&long[..]); 10]);
        let made = |count: usize| {
            (0..count)
                .map(|number| path(&format!("{number:03}"), file(0o644), None))
                .collect()
        };

        // Eight files hold as much as is told, and the ninth goes past it.
        let told = scratch
            .differences(made(10), &Mask::default())
            .await
            .unwrap();
        assert_eq!((told.files.len(), told.more), (9, 1));

        let scratch = Scratch::holding("many", &[Some(&b"a"[..]); 500]);
        let told = scratch
            .differences(made(502), &Mask::default())
            .await
            .unwrap();
        assert_eq!((told.files.len(), told.more), (500, 2));
    }

    #[tokio::test]
    async fn files_after_so_many_bytes_that_are_not_text_are_only_counted() {
        let picture = vec![0xff; 16 * MOST_FILE_BYTES];
        let scratch = Scratch::holding("pictures", &[Some(&picture[..]); 6]);
        let restore = (0..6)
            .map(|number| path(&number.to_string(), file(0o644), None))
            .collect();

        // Four files hold as much as is read, and the fifth goes past it.
        let told = scratch
            .differences(restore, &Mask::default())
            .await
            .unwrap();

        assert_eq!((told.files.len(), told.more), (5, 1));
    }

    #[tokio::test]
    async fn a_granted_credential_is_hidden_in_names_texts_and_link_targets() {
        let token = "made-up-token-0123456789";
        let held = format!("token = {token}\n");
        let scratch = Scratch::holding("masked", &[Some(held.as_bytes()), Some(token.as_bytes())]);
        let link = Stored::Link {
            target: "2".repeat(40),
        };
        let names = ["CI_TOKEN".to_owned()];
        let environment = [("CI_TOKEN".into(), token.into())];
        let mask = mask_for(&names, &environment);

        let restore = vec![path(&format!("{token}/x"), file(0o644), link)];
        let told = scratch.differences(restore, &mask).await.unwrap();

        assert_eq!(told.files.len(), 1);
        assert!(!format!("{told:?}").contains(token), "{told:?}");
        assert!(matches!(
            &told.files[0].now,
            Some(HeldFile::File { contents: FileContents::Text(text), .. })
                if text.starts_with("token = ")
        ));
    }

    #[tokio::test]
    async fn a_store_that_cannot_be_read_fails_and_an_empty_plan_reads_nothing() {
        let scratch = Scratch::holding("failed", &[]);
        let restore = vec![path("a", file(0o644), None)];
        assert!(
            scratch
                .differences(restore, &Mask::default())
                .await
                .is_err()
        );
        assert_eq!(
            scratch.differences(Vec::new(), &Mask::default()).await,
            Ok(FileDifferences::default())
        );
    }
}
