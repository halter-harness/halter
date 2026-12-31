//! The tool that copies one finished file out of the project, once the user said yes.
//!
//! Halter makes the copy itself, so commands get no way to write the folder. The bytes are read where
//! the session's commands run, so a link leads no further than it would for a command.

use std::fmt::{Debug, Write as _};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use nix::errno::Errno;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use crate::approval::{Decision, Question};
use crate::clock::Clock;
use crate::event::{Entry, Line};
use crate::resume::ResumeDecision;
use crate::sandbox::file_rules::FileRules;
use crate::sandbox::outside_folder::UserFolders;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sha256::sha256_hex;
use crate::tool::ToolSpec;
use crate::tool::file_read::FileRequest;
use crate::tool::output_file::{OutputFolder, OutputLimits};
use crate::tool::shell::Shell;
use crate::tool_word::ToolWord;
use crate::unseen_characters::first_unseen;

/// The name the model calls the tool by.
pub const COPY_OUT: &str = "copy_out";

/// How long one copy may take. The folder can lie on a slow disk or on another machine.
const CALL_LIMIT: Duration = Duration::from_secs(60);

/// The rights of a new copy, less what the user's own settings take away. A copy is never a program,
/// whatever the file is in the project.
const RIGHTS: u32 = 0o666;

/// The result of a call in a session where nobody can be asked about it.
pub(crate) const REFUSED_NOBODY_TO_ASK: &str = "Halter refused this call: only the user can say \
    yes to a copy outside the project, and nobody answers questions in this session. Nothing was \
    copied. Leave the file in the project and tell the user where it is.";

/// A copy as the model asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyInput {
    /// The file, from the workspace on or absolute.
    pub from: String,
    /// The new file, absolute or after `~/`.
    pub to: String,
}

impl CopyInput {
    /// What `input` asks for, or what is wrong with it.
    pub fn read(input: &Value) -> Result<CopyInput, String> {
        CopyInput::deserialize(input).map_err(|error| error.to_string())
    }
}

/// What the model is told of the tool.
pub(crate) fn tool_spec() -> ToolSpec {
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "from": { "type": "string", "description": "The file in the project." },
            "to": {
                "type": "string",
                "description": "The new file's full path with its name, such as \
                    ~/Desktop/report.pdf. Its folder must exist."
            }
        },
        "required": ["from", "to"],
        "additionalProperties": false
    });
    // A request's hash covers the bytes of the specs, so their fields have one order.
    input_schema.sort_all_objects();
    ToolSpec {
        name: COPY_OUT.to_owned(),
        description: "Copy one finished file from the project to a folder that commands can't \
            write, such as the user's Desktop. Use it when the user wants the file there. The user \
            is asked first. It never replaces a file."
            .to_owned(),
        input_schema,
    }
}

/// The tool for a session in `workspace` whose commands run in `sandbox`.
pub fn copy_tool<C: Clock + Debug + 'static>(
    sandbox: &SessionSandbox,
    workspace: &Path,
    session_folder: &Path,
    clock: C,
) -> AddedTool {
    let outputs = OutputFolder::new(session_folder, OutputLimits::DEFAULT);
    AddedTool {
        spec: tool_spec(),
        server: None,
        own: Some(OwnTool::CopyOut),
        word: ToolWord::Ask,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Tool(Arc::new(FileCopier {
            files: sandbox.file_shell(workspace.to_path_buf(), outputs),
            places: sandbox.copy_places(),
            workspace: workspace.to_path_buf(),
            clock,
        })),
    }
}

/// Where a session's files may be copied to.
#[derive(Debug, Clone)]
pub(crate) struct CopyPlaces {
    pub(crate) rules: FileRules,
    pub(crate) folders: UserFolders,
}

impl CopyPlaces {
    /// Fails as [`CopyPlaces::target`] does when no copy can be made at `to`, and otherwise returns
    /// its folder when the user could open that one to commands instead. It looks away from the
    /// thread that the session runs on, since the disk may be slow or gone.
    pub(crate) async fn look(self, to: String) -> Result<Option<String>, String> {
        let look = move || {
            let path = self.target(&to)?;
            let folder = self.folders.to_open_for(&path, &self.rules);
            Ok(folder.map(|folder| folder.to_string_lossy().into_owned()))
        };
        tokio::task::spawn_blocking(look)
            .await
            .unwrap_or_else(|error| Err(format!("Looking at the folder failed: {error}.")))
    }

    /// Where the copy that `to` names would be. Fails with the reason as a sentence for the model when
    /// no copy can be made there: when there is something already, or when the way there goes through
    /// a link.
    fn target(&self, to: &str) -> Result<PathBuf, String> {
        // The user reads the path before the yes, so all of it has to show.
        if let Some(character) = first_unseen(to) {
            return Err(format!(
                "`to` holds the character U+{:04X}, which does not show on a screen.",
                u32::from(character)
            ));
        }
        let path = match to.strip_prefix("~/") {
            Some(below) => self.folders.home.join(below),
            None => PathBuf::from(to),
        };
        // A second `/` after `~/` would start again at the top of the disk.
        if !path.is_absolute()
            || to.contains("//")
            || path.components().any(|part| part == Component::ParentDir)
        {
            return Err(format!(
                "`to` is {to}, and it has to be a full path with no `..` and no `//` in it."
            ));
        }
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(format!("{to} names no file."));
        };
        // What a hidden folder holds is not to be told, so this comes before any look at the disk.
        if self.rules.hides_by_name(&path) {
            return Err(never(folder, &"it is hidden from commands"));
        }
        if to.ends_with('/') || path.is_dir() {
            return Err(format!(
                "{to} is a folder. Put the new file's name after it."
            ));
        }
        if name.as_encoded_bytes().starts_with(b".") {
            return Err(format!(
                "{to} has a dot in front of its name, as files with settings do, and Halter copies \
                 nothing there."
            ));
        }
        // A command could put a link in the place of a folder between two looks at it, so nothing on
        // the way as it is named may be in their reach either.
        let in_reach = self.rules.place_commands_reach(folder).is_some();
        let real = folder
            .canonicalize()
            .map_err(|error| format!("Its folder {} can't be used: {error}.", folder.display()))?;
        if self.rules.is_written_by_commands(&real) {
            return Err(format!(
                "Commands can write {} themselves. Copy the file with the shell.",
                folder.display()
            ));
        }
        if let Some(why) = self.folders.never_offers(&real, &self.rules) {
            return Err(never(folder, &why));
        }
        // The user says yes to the folder they read, so that has to be the one the copy goes to.
        // A Mac takes one name in several spellings, so the names alone can't show that.
        if in_reach || goes_through_a_link(folder) {
            return Err(format!(
                "The folder {} is really {}. Name that one, so that the user sees where the copy goes.",
                folder.display(),
                real.display()
            ));
        }
        let target = real.join(name);
        // A link that leads nowhere is there too.
        if target.symlink_metadata().is_ok() {
            return Err(format!(
                "There is a file at {to} already, and Halter never replaces one. Take another name."
            ));
        }
        Ok(target)
    }
}

/// Whether `folder`, or a folder on the way to it, is a link.
fn goes_through_a_link(folder: &Path) -> bool {
    folder.ancestors().any(Path::is_symlink)
}

/// Why nothing is copied into `folder`.
fn never(folder: &Path, why: &dyn std::fmt::Display) -> String {
    format!(
        "Halter copies nothing into {}, since {why}. Take another folder, or leave the file in the \
         project and tell the user where it is.",
        folder.display()
    )
}

/// Makes the copies of one session.
#[derive(Debug)]
struct FileCopier<C> {
    files: Shell,
    places: CopyPlaces,
    workspace: PathBuf,
    clock: C,
}

impl<C: Clock + Debug> RunTool for FileCopier<C> {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let ending = match CopyInput::read(input) {
                Err(problem) => CallEnding::NotSent { why: problem },
                Ok(asked) => self.copied(asked, limit, stop).await,
            };
            ToolAnswer {
                ending,
                files: Vec::new(),
                outside_text: false,
                addresses: Vec::new(),
                network: None,
            }
        })
    }
}

impl<C: Clock> FileCopier<C> {
    async fn copied(&self, asked: CopyInput, limit: Duration, stop: StopCall<'_>) -> CallEnding {
        let not_sent = |why: String| CallEnding::NotSent { why };
        let CopyInput { from, to } = asked;
        let request = FileRequest {
            workspace: self.workspace.clone(),
            path: PathBuf::from(&from),
        };
        let mut over = pin!(async {
            tokio::select! {
                () = stop => "the user stopped this call".to_owned(),
                () = self.clock.sleep(limit) => {
                    format!("it took more than {} seconds", limit.as_secs())
                }
            }
        });
        let reading = self.files.read_file(request, over.as_mut(), &self.clock);
        let bytes = match reading.await {
            Err(over) => return not_sent(format!("Nothing was copied: {over}.")),
            Ok(Err(problem)) => return not_sent(unread(&from, &problem)),
            Ok(Ok(bytes)) => bytes,
        };
        let size = bytes.len();
        let places = self.places.clone();
        let place = to.clone();
        let writing = tokio::task::spawn_blocking(move || {
            // The folder may have changed while the question was open.
            let target = places.target(&place)?;
            write_new(&target, &bytes)
                .map(|left| (target, left))
                .map_err(|why| format!("{place} was not written: {why}."))
        });
        let written = tokio::select! {
            biased;
            written = writing => written,
            why = over => return CallEnding::NoAnswer {
                why: format!(
                    "Halter stopped waiting for the copy, since {why}. It may still appear at {to}."
                ),
            },
        };
        match written {
            Ok(Ok((target, left))) => CallEnding::Answered {
                text: done(&from, &target, size, left.as_deref()),
                is_error: false,
            },
            Ok(Err(why)) => not_sent(why),
            Err(error) => CallEnding::NoAnswer {
                why: format!("Copying stopped part way: {error}."),
            },
        }
    }
}

/// What the model reads of a file that could not be read for this `problem`.
pub(crate) fn unread(from: &str, problem: &str) -> String {
    format!("{from} can't be copied: {problem}.")
}

/// What the model reads of a copy that was made, with the part of it that was `left` beside it.
fn done(from: &str, target: &Path, size: usize, left: Option<&Path>) -> String {
    let mut text = format!("Copied {from} to {} ({size} bytes).", target.display());
    if let Some(part) = left {
        let _ = write!(
            text,
            " A second copy is left at {}, which could not be removed.",
            part.display()
        );
    }
    text
}

/// How many parts of copies to one place can lie there, each left by a Halter that was killed.
const MOST_PARTS: u32 = 100;

/// Writes `bytes` to a new file at `target`. Fails with the reason when there is anything at `target`,
/// a link too, and leaves nothing new there then. The bytes are written to a file beside it first, so
/// a copy that was cut off never looks like a finished one. Returns that file when the copy was made
/// and it could not be removed. On a disk that can't give a file a second name, as many USB disks
/// can't, a copy cut off at the very end can leave an empty file at `target`.
fn write_new(target: &Path, bytes: &[u8]) -> Result<Option<PathBuf>, String> {
    let (part, file) = new_part(target).map_err(|error| error.to_string())?;
    write_part(file, bytes)
        .and_then(|()| put_in_place(&part, target))
        .map_err(|error| match fs::remove_file(&part) {
            Err(left) if left.kind() != ErrorKind::NotFound => {
                format!("{error}, and a part of it is left at {}", part.display())
            }
            Ok(()) | Err(_) => error.to_string(),
        })
}

/// A new, empty file beside `target`. One that is there already is never taken or removed, since a copy
/// that Halter stopped waiting for may still be writing it.
fn new_part(target: &Path) -> io::Result<(PathBuf, File)> {
    let name = sha256_hex(target.as_os_str().as_encoded_bytes());
    let mut tries = (0..MOST_PARTS).map(|number| {
        let part = target.with_file_name(format!(".halter-copy-{}-{number}", &name[..16]));
        let file = File::options()
            .write(true)
            .create_new(true)
            .mode(RIGHTS)
            .open(&part)?;
        Ok((part, file))
    });
    let is_taken = |made: &io::Result<_>| {
        made.as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::AlreadyExists)
    };
    tries
        .find(|made| !is_taken(made))
        .unwrap_or_else(|| Err(ErrorKind::AlreadyExists.into()))
}

/// Writes `bytes` to the new `file` and waits until the disk has them.
fn write_part(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all().or_else(|error| {
        if says_no_flush_exists(&error) {
            Ok(())
        } else {
            Err(error)
        }
    })
}

/// Whether `error` says that the disk has no such thing as a flush, as many network shares do. The
/// bytes are written then all the same.
fn says_no_flush_exists(error: &io::Error) -> bool {
    let no_flush = [
        Errno::ENOTSUP,
        Errno::EOPNOTSUPP,
        Errno::EINVAL,
        Errno::ENOTTY,
    ];
    let number = error.raw_os_error().map(Errno::from_raw);
    number.is_some_and(|number| no_flush.contains(&number))
}

/// Gives the finished file `part` the name `target`, which nothing may have. Returns `part` when the file
/// kept that name too.
fn put_in_place(part: &Path, target: &Path) -> io::Result<Option<PathBuf>> {
    // A second name is only given where nothing is, and the file is whole from its first moment there.
    match fs::hard_link(part, target) {
        // The copy is made, whatever becomes of its other name.
        Ok(()) => Ok(fs::remove_file(part).err().map(|_| part.to_path_buf())),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(error),
        Err(_) => rename_to_new(part, target).map(|()| None),
    }
}

/// Does the same on a disk where a file has only one name. An empty file takes the name first, since
/// a rename would replace what is there.
fn rename_to_new(part: &Path, target: &Path) -> io::Result<()> {
    File::options().write(true).create_new(true).open(target)?;
    fs::rename(part, target).inspect_err(|_| {
        // The reason the name could not be given is what the model needs to know.
        let _ = fs::remove_file(target);
    })
}

/// Whether a copy that the session's record `lines` holds still waits to be made after the user's yes:
/// with `decision`, given as the stopped session goes on, or with one from before it stopped. The
/// session needs the tool then, even when nobody can be asked any more.
pub fn allows_an_open_copy(lines: &[Line], decision: Option<&ResumeDecision>) -> bool {
    let waits_allowed = |id: &str, after: &[Line]| {
        let mut said = decision
            .filter(|given| given.call_id == id)
            .map(|given| given.decision);
        for line in after {
            match &line.entry {
                Entry::ApprovalDecided {
                    call_id, decision, ..
                } if call_id == id => said = Some(*decision),
                Entry::ToolCallStarted { call_id, .. }
                | Entry::ToolCallFinished { call_id, .. }
                    if call_id == id =>
                {
                    return false;
                }
                _ => {}
            }
        }
        said == Some(Decision::Allowed)
    };
    (1..).zip(lines).any(|(next, line)| match &line.entry {
        Entry::ApprovalRequested {
            call_id,
            question: Question::ToolCall { name, .. },
            ..
        } => name == COPY_OUT && waits_allowed(call_id, &lines[next..]),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::DecidedBy;
    use crate::event::ToolStatus;
    use crate::session::finished;

    #[test]
    fn a_disk_with_no_flush_is_told_from_one_that_failed() {
        let says_so = |number: Errno| says_no_flush_exists(&io::Error::from(number));
        assert!(says_so(Errno::ENOTSUP));
        assert!(says_so(Errno::EINVAL));
        assert!(!says_so(Errno::EIO));
        assert!(!says_so(Errno::ENOSPC));
    }

    #[test]
    fn a_folder_that_a_command_could_swap_for_a_link_gets_no_copy() {
        use crate::sandbox::file_rules::WorkspaceAccess;
        use std::os::unix::fs::symlink;
        let scratch = std::env::temp_dir().join(format!("halter-copy-swap-{}", std::process::id()));
        for folder in ["work", "other/tests", "Desktop"] {
            fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let home = scratch.canonicalize().unwrap();
        symlink(home.join("other"), home.join("work/out")).unwrap();
        let rules = FileRules {
            workspace: home.join("work"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
            pages: None,
        };
        let folders = UserFolders::new(&home, None, &[]);
        let places = CopyPlaces { rules, folders };
        assert_eq!(
            places.target("~/Desktop/a.py"),
            Ok(home.join("Desktop/a.py"))
        );
        for reached in ["~/work/out/a.py", "~/work/out/tests/a.py"] {
            let why = places.target(reached).unwrap_err();
            assert!(why.contains(" is really "), "{why}");
        }
        fs::remove_dir_all(&home).unwrap();
    }

    fn part_of(target: &Path, number: u32) -> PathBuf {
        let name = &sha256_hex(target.as_os_str().as_encoded_bytes())[..16];
        target.with_file_name(format!(".halter-copy-{name}-{number}"))
    }

    #[test]
    fn a_part_that_another_copy_may_still_write_is_left_alone() {
        let folder = std::env::temp_dir().join(format!("halter-copy-part-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let target = folder.join("report.pdf");
        fs::write(part_of(&target, 0), "half of it").unwrap();

        assert_eq!(write_new(&target, b"whole"), Ok(None));
        let again = write_new(&target, b"another");

        assert!(again.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"whole");
        assert_eq!(fs::read(part_of(&target, 0)).unwrap(), b"half of it");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_made_copy_names_the_second_one_that_stayed() {
        let target = Path::new("/home/sam/Desktop/report.pdf");
        let alone = done("report.pdf", target, 5, None);
        assert_eq!(
            alone,
            "Copied report.pdf to /home/sam/Desktop/report.pdf (5 bytes)."
        );
        let part = Path::new("/home/sam/Desktop/.part");
        let text = done("report.pdf", target, 5, Some(part));
        assert!(text.starts_with(&alone), "{text}");
        assert!(text.contains("left at /home/sam/Desktop/.part"), "{text}");
    }

    #[test]
    fn a_disk_with_one_name_for_a_file_gets_it_moved_and_nothing_replaced() {
        let folder = std::env::temp_dir().join(format!("halter-copy-moves-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (part, target) = (folder.join("part"), folder.join("report.pdf"));
        fs::write(&part, "whole").unwrap();
        rename_to_new(&part, &target).unwrap();
        fs::write(&part, "another").unwrap();

        let again = rename_to_new(&part, &target).unwrap_err();

        assert_eq!(again.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&target).unwrap(), b"whole");
        assert_eq!(fs::read(&part).unwrap(), b"another");
        // A part that is gone leaves no empty file in the place of the copy.
        assert!(rename_to_new(&folder.join("gone"), &folder.join("new.pdf")).is_err());
        assert!(!folder.join("new.pdf").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_failed_copy_names_a_part_only_when_one_is_left() {
        let folder = std::env::temp_dir().join(format!("halter-copy-fails-{}", std::process::id()));
        let target = folder.join("report.pdf");
        // The folder is gone.
        let why = write_new(&target, b"whole").unwrap_err();
        assert!(!why.contains("a part of it"), "{why}");
        // Every name that a part can have is taken.
        fs::create_dir_all(&folder).unwrap();
        for number in 0..MOST_PARTS {
            fs::write(part_of(&target, number), "").unwrap();
        }
        let why = write_new(&target, b"whole").unwrap_err();
        assert!(!why.contains("a part of it"), "{why}");
        assert!(!target.exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_copy_waits_from_the_yes_until_it_begins_or_ends() {
        let asked = |name: &str| Entry::ApprovalRequested {
            call_id: "call_1".to_owned(),
            input_sha256: "a".repeat(64),
            question: Question::ToolCall {
                name: name.to_owned(),
                server: None,
                findings: Vec::new(),
            },
        };
        let said = |call_id: &str, decision| Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by: DecidedBy::Person,
            waited_ms: 5,
            editor: None,
        };
        let begun = || {
            let entry = json!({
                "type": "tool_call_started",
                "call_id": "call_1",
                "name": COPY_OUT,
                "input": {},
                "before_sha256": null,
                "after_sha256": null
            });
            serde_json::from_value::<Entry>(entry).unwrap()
        };
        let waits = |entries: Vec<Entry>, given: Option<(&str, Decision)>| {
            let lines: Vec<Line> = (0..)
                .zip(entries)
                .map(|(seq, entry): (u64, _)| Line {
                    seq,
                    parent: seq.checked_sub(1),
                    ts: "2027-01-10T09:00:00Z".parse().unwrap(),
                    entry,
                })
                .collect();
            let given = given.map(|(call_id, decision)| ResumeDecision {
                call_id: call_id.to_owned(),
                decision,
            });
            allows_an_open_copy(&lines, given.as_ref())
        };
        let (yes, no) = (Decision::Allowed, Decision::Refused);
        let copy = || asked(COPY_OUT);

        assert!(waits(vec![copy()], Some(("call_1", yes))));
        assert!(waits(vec![copy(), said("call_1", yes)], None));
        // An earlier call of another reply can have had the same id.
        let again = vec![copy(), said("call_1", yes), begun(), copy()];
        assert!(waits(again, Some(("call_1", yes))));

        assert!(!waits(vec![copy()], None));
        assert!(!waits(vec![copy()], Some(("call_1", no))));
        assert!(!waits(vec![copy()], Some(("call_2", yes))));
        assert!(!waits(vec![copy(), said("call_1", no)], None));
        assert!(!waits(vec![copy(), said("call_2", yes)], None));
        assert!(!waits(vec![copy(), said("call_1", yes), begun()], None));
        let ended = finished("call_1".to_owned(), ToolStatus::Failed, String::new());
        assert!(!waits(vec![copy(), said("call_1", yes), ended], None));
        assert!(!waits(vec![asked("other"), said("call_1", yes)], None));
    }
}
