//! The skills that come inside the Halter binary. They are as unapproved as any other at first.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{FoundSkill, SKILL_FILE};
use crate::extensions::SkillPlace;
use crate::pinned_files::FolderFile;

/// The skill that tells the model how to check a web page in a browser.
pub const BROWSER_CHECK: &str = "browser-check";

/// The names of the skills that come with Halter.
pub const BUILT_IN_SKILLS: [&str; 1] = [BROWSER_CHECK];

/// Where the skill `name` that comes with Halter stands in for a folder. Its approval is kept
/// under this. A skill's folder on the disk is an absolute path, so none has the same.
pub(super) fn built_in_folder(name: &str) -> PathBuf {
    PathBuf::from(format!("halter:{name}"))
}

/// Each skill that comes with Halter, as if it had been found in a folder.
pub(super) fn found_built_in() -> impl Iterator<Item = FoundSkill> {
    BUILT_IN_SKILLS.into_iter().map(|name| FoundSkill {
        name: name.to_owned(),
        folder: built_in_folder(name),
        from: SkillPlace::Halter,
    })
}

/// The files of the skill `name` that comes with Halter, or none when no skill of that name does.
pub(super) fn built_in_files(name: &str) -> BTreeMap<String, FolderFile> {
    let text = match name {
        BROWSER_CHECK => include_str!("browser-check/SKILL.md"),
        _ => return BTreeMap::new(),
    };
    let file = FolderFile {
        bytes: text.as_bytes().to_vec(),
        executable: false,
    };
    BTreeMap::from([(SKILL_FILE.to_owned(), file)])
}
