//! Where skills are looked for: the project's own folder and the user's.

use std::collections::btree_map::{BTreeMap, Entry};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::extensions::SkillPlace;

/// The folder that holds skills, in a project and in the user's home folder.
const FOLDERS: [&str; 2] = [".agents", "skills"];

/// A folder that should hold a skill. Nothing in it was read yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSkill {
    /// The folder's name, which may be anything.
    pub name: String,
    /// The folder.
    pub folder: PathBuf,
    /// Which of the two places it is in.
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
    /// In the order of their names, at most one of each name.
    pub skills: Vec<FoundSkill>,
    /// The user's own that the project has one of the same name for, which is in `skills`.
    pub replaced: Vec<FoundSkill>,
    /// The folders that could not be looked through, with why.
    pub unreadable: Vec<(PathBuf, io::Error)>,
}

/// Looks for skills in `.agents/skills/` of `workspace`, and of `home` when there is one.
///
/// In the project neither `.agents` nor `skills` may be a link: a repository could lead Halter
/// to any folder with one. The user's own may be links, since nobody else puts them there. A
/// folder that does not exist holds no skills.
pub fn find_skills(workspace: &Path, home: Option<&Path>) -> FoundSkills {
    let mut found = FoundSkills::default();
    let mut by_name = BTreeMap::new();
    let project = project_folder(workspace);
    let own = home.map(|home| home.join(FOLDERS[0]).join(FOLDERS[1]));
    // In a session in the home folder itself, the two are one.
    let own = own.filter(|own| *own != workspace.join(FOLDERS[0]).join(FOLDERS[1]));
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
                for (name, folder) in folders {
                    let skill = FoundSkill {
                        name: name.clone(),
                        folder,
                        from,
                    };
                    match by_name.entry(name) {
                        Entry::Occupied(_) => found.replaced.push(skill),
                        Entry::Vacant(free) => {
                            free.insert(skill);
                        }
                    }
                }
            }
            Err(problem) => found.unreadable.push(problem),
        }
    }
    found.replaced.sort_by(|a, b| a.name.cmp(&b.name));
    found.skills = by_name.into_values().collect();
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
