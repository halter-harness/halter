//! Where skills are looked for: the project's own folder, the user's and Halter itself.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::built_in::{built_in_folder, found_built_in};
use crate::extensions::{OfferedSkill, SkillPlace};

/// The folder that holds skills, in a project and in the user's home folder.
const FOLDERS: [&str; 2] = [".agents", "skills"];

/// A folder that should hold a skill, or one that comes with Halter. Nothing in it was read yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSkill {
    /// The folder's name, which may be anything.
    pub name: String,
    /// The folder, or `halter:` and the name for one that comes with Halter.
    pub folder: PathBuf,
    /// Which place it is in.
    pub from: SkillPlace,
}

impl FoundSkill {
    /// The name its approval is kept under in `Pins::skills`: the path of its folder, so the same
    /// name in two projects is two skills.
    pub fn approval_name(&self) -> String {
        self.folder.to_string_lossy().into_owned()
    }
}

/// The skills there are for a session in a project.
#[derive(Debug, Default)]
pub struct FoundSkills {
    /// In the order of their names. Where more than one place has a name, the project's
    /// comes first, then the user's own. What comes with Halter is last of all.
    pub skills: Vec<FoundSkill>,
    /// The folders that could not be looked through, with why.
    pub unreadable: Vec<(PathBuf, io::Error)>,
}

impl FoundSkills {
    /// These, and after them the skills that come with Halter.
    #[must_use]
    pub fn with_built_in(mut self) -> FoundSkills {
        self.skills.extend(found_built_in());
        self
    }
}

/// Where the skill that was `offered` to a session in `workspace` came from, with the same `home`.
/// None when it is the user's own and there is no `home` now. Nothing is read, so it may be gone.
pub fn place_of(
    offered: &OfferedSkill,
    workspace: &Path,
    home: Option<&Path>,
) -> Option<FoundSkill> {
    let name = &offered.name;
    let folder = match offered.from {
        SkillPlace::Workspace => skills_in(workspace).join(name),
        SkillPlace::Home => skills_in(home?).join(name),
        SkillPlace::Halter => built_in_folder(name),
    };
    Some(FoundSkill {
        name: name.clone(),
        folder,
        from: offered.from,
    })
}

fn skills_in(folder: &Path) -> PathBuf {
    folder.join(FOLDERS[0]).join(FOLDERS[1])
}

/// Looks for skills in `.agents/skills/` of `workspace`, and of `home` when there is one.
///
/// In the project neither `.agents` nor `skills` may be a link: a repository could lead Halter
/// to any folder with one. The user's own may be links, since nobody else puts them there. When
/// both lead to one folder, as in a session in the home folder, its skills are the user's own. A
/// folder that does not exist holds no skills.
pub fn find_skills(workspace: &Path, home: Option<&Path>) -> FoundSkills {
    let mut found = FoundSkills::default();
    let own = home.map(skills_in);
    let real_own = own.as_ref().and_then(|own| own.canonicalize().ok());
    let is_own = real_own.is_some() && skills_in(workspace).canonicalize().ok() == real_own;
    let project = if is_own {
        Ok(None)
    } else {
        project_folder(workspace)
    };
    let places = [
        (SkillPlace::Workspace, project),
        (SkillPlace::Home, Ok(own)),
    ];
    for (from, place) in places {
        let folders = match place {
            Ok(None) => continue,
            Ok(Some(folder)) => folders_in(&folder).map_err(|error| (folder, error)),
            Err(problem) => Err(problem),
        };
        match folders {
            Ok(folders) => {
                let skills =
                    folders
                        .into_iter()
                        .map(|(name, folder)| FoundSkill { name, folder, from });
                found.skills.extend(skills);
            }
            Err(problem) => found.unreadable.push(problem),
        }
    }
    // The sort keeps equal names in the order they were found, the project's first.
    found.skills.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The project's folder of skills, with no link on the way to it, or none when there is none.
fn project_folder(workspace: &Path) -> Result<Option<PathBuf>, (PathBuf, io::Error)> {
    let mut folder = workspace.to_path_buf();
    for name in FOLDERS {
        folder.push(name);
        match folder.symlink_metadata() {
            Ok(found) if found.is_symlink() => {
                let error = io::Error::other("it is a link, which could lead anywhere");
                return Err((folder, error));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err((folder, error)),
        }
    }
    Ok(Some(folder))
}

/// Each folder in `folder`, with its name. A link counts as one, so that it is refused as a skill
/// and not passed over in silence. Files are no skills, nor are names that start with a dot or
/// are not text.
fn folders_in(folder: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let listed = match fs::read_dir(folder) {
        Ok(listed) => listed,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut folders = Vec::new();
    for entry in listed {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            continue;
        }
        match entry.file_name().into_string() {
            // A folder such as `.git` is not meant as a skill.
            Ok(name) if !name.starts_with('.') => folders.push((name, entry.path())),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(folders)
}
