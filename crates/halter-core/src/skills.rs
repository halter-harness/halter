//! Skills: folders of instructions that the model reads when a task needs them.
//!
//! The format is the one at <https://agentskills.io/specification>. A skill can come with any
//! repository, so nothing in one is believed before the user said yes to its exact content, and
//! nothing in one grants anything: its `allowed-tools` line is not read.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::extensions::{OfferedSkill, SkillPlace};
use crate::pinned_files::{FolderFile, PinError, pin_contents, read_folder};
use crate::pins::Pin;
use crate::unseen_characters::first_unseen;

mod built_in;
mod skill_folders;

pub use built_in::{BROWSER_CHECK, BUILT_IN_SKILLS};
pub use skill_folders::{FoundSkill, FoundSkills, find_skills, place_of};

/// The most skills the model is told of.
pub const MOST_SKILLS_LISTED: usize = 20;

/// The most bytes the lines about the skills may take together.
pub const MOST_SKILL_LIST_BYTES: usize = 8 * 1024;

/// The variable that tells a command where the session's copy of the skills is.
pub const SKILLS_VARIABLE: &str = "HALTER_SKILLS";

/// The folder inside a session's own that holds its copy of the skills.
pub const SKILLS_FOLDER: &str = "skills";

/// The file every skill has.
pub const SKILL_FILE: &str = "SKILL.md";

/// The most characters a skill's name may have.
const MOST_NAME_CHARACTERS: usize = 64;

/// The most characters a skill's description may have.
const MOST_DESCRIPTION_CHARACTERS: usize = 1024;

/// The most bytes the front part of a skill's file may take.
const MOST_FRONT_BYTES: usize = 16 * 1024;

/// The lines that open the list of skills, after the project instructions.
pub(crate) const SKILLS_OPEN: &str = "<skills>\nA skill is a folder with instructions for one kind \
    of task. When a task matches a skill below, read its SKILL.md with the shell before you \
    start. The paths in a skill are relative to its folder.\n";

/// The line that closes the list, followed by the blank line before what comes next.
pub(crate) const SKILLS_CLOSE: &str = "</skills>\n\n";

/// A skill that was read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// Its name, which is also its folder's name.
    pub name: String,
    /// What its author says it is for, on one line.
    pub description: String,
    /// The whole text of its `SKILL.md`.
    pub instructions: String,
    /// Where it was found.
    pub from: SkillPlace,
    /// The folder it was read from.
    pub folder: PathBuf,
    /// Every file in its folder, by its path there.
    pub files: BTreeMap<String, FolderFile>,
}

/// Why a folder is no skill that Halter can use.
#[derive(Debug, thiserror::Error)]
pub enum SkillError {
    /// The folder holds something it may not, or can't be read.
    #[error(transparent)]
    Folder(#[from] PinError),
    /// There is no `SKILL.md` in it.
    #[error("it has no {SKILL_FILE}")]
    NoSkillFile,
    /// Its `SKILL.md` is not text.
    #[error("its {SKILL_FILE} is not UTF-8 text")]
    NotText,
    /// Its `SKILL.md` does not start with a front part between two lines of three dashes.
    #[error("its {SKILL_FILE} does not start with a name and a description between two --- lines")]
    NoFrontPart,
    /// The front part is longer than any real one.
    #[error("the part between the --- lines of its {SKILL_FILE} is longer than 16 KiB")]
    LongFrontPart,
    /// The front part is not the YAML it should be.
    #[error("the part between the --- lines of its {SKILL_FILE} can't be read: {0}")]
    BadFrontPart(String),
    /// Its name could not be typed as a command, or be a folder's name everywhere.
    #[error(
        "its name may have 1 to {MOST_NAME_CHARACTERS} lowercase letters, digits and single \
         hyphens between them"
    )]
    BadName,
    /// Its folder is called something else.
    #[error("it calls itself {name}, and its folder has another name")]
    OtherName {
        /// The name in its `SKILL.md`, which has only letters, digits and hyphens.
        name: String,
    },
    /// Nothing says what it is for.
    #[error("its description is empty")]
    NoDescription,
    /// Its description is longer than the format allows.
    #[error("its description has {0} characters, and the most is {MOST_DESCRIPTION_CHARACTERS}")]
    LongDescription(usize),
    /// Its description holds a character that a screen does not show or that changes the order
    /// of the others, so a person can't see what the model would read.
    #[error(
        "its description holds the character U+{:04X}, which does not show on a screen",
        u32::from(*.0)
    )]
    UnseenCharacter(char),
    /// The session's copy of it holds something else than the session started with.
    #[error("the session's copy of it is not what the session started with")]
    NotAsOffered,
}

/// What Halter reads of the front part. Other fields, `allowed-tools` among them, are left alone.
#[derive(Deserialize)]
struct FrontPart {
    name: String,
    description: String,
}

impl Skill {
    /// Reads all of the skill that was `found`, so what is pinned and what is copied are the same
    /// bytes. Fails when the folder holds a link or anything else that is no regular file, past
    /// 200 files and folders or 5 MiB, and when its `SKILL.md` is not as the format has it.
    pub fn read(found: &FoundSkill) -> Result<Skill, SkillError> {
        let files = match found.from {
            SkillPlace::Workspace | SkillPlace::Home => read_folder(&found.folder)?,
            SkillPlace::Halter => built_in::built_in_files(&found.name),
        };
        Skill::of_files(found, files)
    }

    /// The skill that was `found`, made of these `files`.
    fn of_files(
        found: &FoundSkill,
        files: BTreeMap<String, FolderFile>,
    ) -> Result<Skill, SkillError> {
        let file = files.get(SKILL_FILE).ok_or(SkillError::NoSkillFile)?;
        let text = std::str::from_utf8(&file.bytes).map_err(|_| SkillError::NotText)?;
        let FrontPart { name, description } = front_part(text)?;
        if !is_skill_name(&name) {
            return Err(SkillError::BadName);
        }
        if name != found.name {
            return Err(SkillError::OtherName { name });
        }
        Ok(Skill {
            description: one_line(&description)?,
            instructions: text.to_owned(),
            name,
            from: found.from,
            folder: found.folder.clone(),
            files,
        })
    }

    /// Reads the skill that a session was `offered` from the session's `copy` of its skills. Fails
    /// as [`Skill::read`] does, and when the copy is not what the session was offered.
    pub fn read_from_copy(offered: &OfferedSkill, copy: &Path) -> Result<Skill, SkillError> {
        let found = FoundSkill {
            name: offered.name.clone(),
            folder: copy.join(&offered.name),
            from: offered.from,
        };
        let files = read_folder(&found.folder)?;
        let skill = Skill::of_files(&found, files)?;
        if skill.offered() == *offered {
            Ok(skill)
        } else {
            Err(SkillError::NotAsOffered)
        }
    }

    /// The first of its files that `is_hidden` says commands may not read. The copy would show it
    /// to them.
    pub fn first_hidden(&self, is_hidden: impl Fn(&Path) -> bool) -> Option<&str> {
        let mut paths = self.files.keys();
        paths
            .find(|path| is_hidden(&self.folder.join(path)))
            .map(String::as_str)
    }

    /// The pin of its exact content.
    pub fn pin(&self) -> Pin {
        Pin {
            files: pin_contents(&self.files),
            ..Pin::default()
        }
    }

    /// The skill as line 0 has it when the model is told of it.
    pub fn offered(&self) -> OfferedSkill {
        OfferedSkill {
            name: self.name.clone(),
            description: self.description.clone(),
            from: self.from,
            pin_sha256: self.pin().sha256(),
        }
    }
}

/// Reads the YAML between the first line, which is three dashes, and the next such line.
fn front_part(text: &str) -> Result<FrontPart, SkillError> {
    let mut lines = text.split_inclusive('\n');
    let is_dashes = |line: &str| line.trim_end() == "---";
    let first = lines.next().unwrap_or_default();
    if !is_dashes(first) {
        return Err(SkillError::NoFrontPart);
    }
    let mut length = 0;
    loop {
        let line = lines.next().ok_or(SkillError::NoFrontPart)?;
        if is_dashes(line) {
            break;
        }
        length += line.len();
        if length > MOST_FRONT_BYTES {
            return Err(SkillError::LongFrontPart);
        }
    }
    let front = &text[first.len()..first.len() + length];
    let options = serde_saphyr::options! {
        // The error is shown to the user, and the file can say anything.
        with_snippet: false,
        budget: serde_saphyr::budget! {
            max_documents: 1,
            max_depth: 16,
            max_nodes: 2_000,
            max_events: 8_000,
            max_anchors: 0,
            max_aliases: 0,
        },
    };
    serde_saphyr::from_str_with_options(front, options)
        .map_err(|error| SkillError::BadFrontPart(error.to_string()))
}

/// Whether the format allows `name`.
fn is_skill_name(name: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    name.len() <= MOST_NAME_CHARACTERS && name.split('-').all(is_part)
}

/// The description with each run of space and line breaks as one space, or why it can't be used.
fn one_line(description: &str) -> Result<String, SkillError> {
    let characters = description.trim().chars().count();
    if characters > MOST_DESCRIPTION_CHARACTERS {
        return Err(SkillError::LongDescription(characters));
    }
    let words: Vec<&str> = description.split_whitespace().collect();
    let line = words.join(" ");
    if line.is_empty() {
        return Err(SkillError::NoDescription);
    }
    match first_unseen(&line) {
        Some(character) => Err(SkillError::UnseenCharacter(character)),
        None => Ok(line),
    }
}

/// The line that tells the model of a skill, and where to read it.
pub(crate) fn list_line(name: &str, description: &str) -> String {
    format!("- {name}: {description} (${SKILLS_VARIABLE}/{name}/{SKILL_FILE})\n")
}

/// How many of the skills with these names and descriptions, which are in the order the model is
/// told of them, have a place in the list: those before the first that would pass
/// [`MOST_SKILLS_LISTED`] or [`MOST_SKILL_LIST_BYTES`].
pub fn fitting_in_the_list<'a>(skills: impl Iterator<Item = (&'a str, &'a str)>) -> usize {
    let mut bytes = 0;
    skills
        .take(MOST_SKILLS_LISTED)
        .take_while(|(name, description)| {
            bytes += list_line(name, description).len();
            bytes <= MOST_SKILL_LIST_BYTES
        })
        .count()
}

/// The list of skills the model gets before the first prompt, or none when there is none.
pub(crate) fn block(skills: &[OfferedSkill]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut text = SKILLS_OPEN.to_owned();
    for skill in skills {
        // Writing to a String cannot fail.
        let _ = text.write_str(&list_line(&skill.name, &skill.description));
    }
    text.push_str(SKILLS_CLOSE);
    Some(text)
}

/// Where the copy of a session's skills waits until the session has a folder of its own.
pub fn waiting_copy(sessions_dir: &Path, session_id: &str) -> PathBuf {
    // No session id holds a dot, so no session has this folder.
    sessions_dir.join(format!("{session_id}.{SKILLS_FOLDER}"))
}

/// Writes `skills` into the new folder `copy`, each in a folder of its name, readable by the user
/// alone. Every file and folder in it is flushed to the disk. After a failure nothing of the copy is left, as far as the system lets it be removed.
pub fn copy_skills(skills: &[Skill], copy: &Path) -> io::Result<()> {
    write_copy(skills, copy).inspect_err(|_| {
        // The first failure is the one to report.
        let _ = fs::remove_dir_all(copy);
    })
}

fn write_copy(skills: &[Skill], copy: &Path) -> io::Result<()> {
    let private = |recursive| {
        let mut builder = DirBuilder::new();
        builder.recursive(recursive).mode(0o700);
        builder
    };
    if let Some(above) = copy.parent() {
        private(true).create(above)?;
    }
    private(false).create(copy)?;
    let mut folders = BTreeSet::from([copy.to_owned()]);
    for skill in skills {
        for (path, file) in &skill.files {
            let path = copy.join(&skill.name).join(path);
            let folder = path.parent().expect("a file in a skill has a folder");
            private(true).create(folder)?;
            let mut written = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(if file.executable { 0o700 } else { 0o600 })
                .open(&path)?;
            written.write_all(&file.bytes)?;
            flush(&written)?;
            let inside = folder.ancestors().take_while(|above| *above != copy);
            folders.extend(inside.map(Path::to_owned));
        }
    }
    folders
        .iter()
        .try_for_each(|folder| flush(&File::open(folder)?))
}

/// Hands what was written to the disk. On a Mac the disk may still hold it in its own memory: the
/// flush of the record's first line, which follows, empties that for all the files at once, where
/// doing so for each would take seconds.
fn flush(file: &File) -> io::Result<()> {
    Ok(nix::unistd::fsync(file)?)
}
