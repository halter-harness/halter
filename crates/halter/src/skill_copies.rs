//! A session's own copies of the skills it was given, in its commands' reach or out of it.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::slice;

use halter_core::skills::{SKILLS_FOLDER, Skill, copy_skills};

/// The folder in the session's own where the copies of skills lie that its commands may not read.
/// Commands see nothing of the session's folder but what is given to them, and this is not.
const CLOSED_FOLDER: &str = "closed-skills";

/// The folder beside it where a new copy is written. A command that runs meanwhile sees all of a
/// skill or nothing.
const COMING_FOLDER: &str = "coming-skill";

/// The folders that hold a session's copies of its skills.
#[derive(Debug, Clone)]
pub(crate) struct Copies {
    /// What commands can read.
    open: PathBuf,
    closed: PathBuf,
    coming: PathBuf,
}

impl Copies {
    /// Those in `folder`, which is the session's own.
    pub(crate) fn in_session(folder: &Path) -> Copies {
        Copies {
            open: folder.join(SKILLS_FOLDER),
            closed: folder.join(CLOSED_FOLDER),
            coming: folder.join(COMING_FOLDER),
        }
    }

    /// The folder that commands can read.
    pub(crate) fn in_reach(&self) -> &Path {
        &self.open
    }

    /// Puts the copy of the skill `name` where commands can read it, if it was closed.
    pub(crate) fn open(&self, name: &str) -> io::Result<()> {
        moved(&self.closed.join(name), &self.open.join(name))
    }

    /// Puts the copy of the skill `name` where commands can't read it.
    pub(crate) fn close(&self, name: &str) -> io::Result<()> {
        private_folder(&self.closed)?;
        moved(&self.open.join(name), &self.closed.join(name))
    }

    /// Puts every copy that commands can read where they can't, but for those of the skills in
    /// `names`.
    pub(crate) fn close_all_but(&self, names: &[&str]) -> io::Result<()> {
        let open = match fs::read_dir(&self.open) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            open => open?,
        };
        for copy in open {
            let name = copy?.file_name();
            if !names.iter().any(|kept| name == *kept) {
                private_folder(&self.closed)?;
                let closed = self.closed.join(&name);
                removed(&closed)?;
                moved(&self.open.join(&name), &closed)?;
            }
        }
        Ok(())
    }

    /// Writes a copy of `skill` where commands can read it, in place of any copy of that name. After
    /// a failure commands read either the copy from before or none.
    pub(crate) fn put(&self, skill: &Skill) -> io::Result<()> {
        // Left over only if a Halter was killed while it wrote one.
        removed(&self.coming)?;
        copy_skills(slice::from_ref(skill), &self.coming)?;
        private_folder(&self.open)?;
        let open = self.open.join(&skill.name);
        removed(&self.closed.join(&skill.name))?;
        removed(&open)?;
        fs::rename(self.coming.join(&skill.name), open)?;
        fs::remove_dir(&self.coming)
    }
}

fn private_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Moves a folder, unless it is not there: a copy that is gone can't be read either.
fn moved(from: &Path, to: &Path) -> io::Result<()> {
    unless_missing(fs::rename(from, to))
}

/// Removes a folder, unless it is not there.
fn removed(folder: &Path) -> io::Result<()> {
    unless_missing(fs::remove_dir_all(folder))
}

fn unless_missing(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use halter_core::extensions::SkillPlace;
    use halter_core::skills::FoundSkill;

    use super::*;

    #[test]
    fn a_copy_moves_out_of_reach_and_back_and_a_new_one_takes_its_place() {
        let scratch = std::env::temp_dir().join(format!("halter-copies-{}", std::process::id()));
        let source = scratch.join("project/pdf");
        let read = |words: &str, more: Option<&str>| {
            // Not there the first time.
            let _ = fs::remove_dir_all(&source);
            fs::create_dir_all(&source).unwrap();
            let front = "---\nname: pdf\ndescription: Any.\n---\n";
            fs::write(source.join("SKILL.md"), format!("{front}{words}")).unwrap();
            if let Some(name) = more {
                fs::write(source.join(name), words).unwrap();
            }
            Skill::read(&FoundSkill {
                name: "pdf".to_owned(),
                folder: source.clone(),
                from: SkillPlace::Home,
            })
            .unwrap()
        };
        let session = scratch.join("session");
        let copies = Copies::in_session(&session);
        let in_reach = || fs::read_to_string(copies.in_reach().join("pdf/SKILL.md"));

        copies.close("pdf").unwrap();
        copies.put(&read("The first.", Some("old.py"))).unwrap();
        assert!(in_reach().unwrap().ends_with("The first."));
        copies.close("pdf").unwrap();
        assert!(in_reach().is_err());
        copies.open("pdf").unwrap();
        assert!(in_reach().unwrap().ends_with("The first."));

        // One that a killed Halter left half written is in nobody's way.
        fs::create_dir_all(session.join(COMING_FOLDER).join("pdf")).unwrap();
        copies.close("pdf").unwrap();
        for words in ["The second.", "The third."] {
            copies.put(&read(words, None)).unwrap();
            assert!(in_reach().unwrap().ends_with(words));
        }
        assert!(!copies.in_reach().join("pdf/old.py").exists());
        assert!(!session.join(COMING_FOLDER).exists());
        copies.close("pdf").unwrap();
        assert!(in_reach().is_err());
        copies.open("pdf").unwrap();
        assert!(in_reach().unwrap().ends_with("The third."));

        copies.close_all_but(&["notes", "pdf"]).unwrap();
        assert!(in_reach().unwrap().ends_with("The third."));
        // As after a Halter that was killed while it took an older copy's place.
        fs::create_dir_all(session.join(CLOSED_FOLDER).join("pdf/old")).unwrap();
        copies.close_all_but(&["notes"]).unwrap();
        assert!(in_reach().is_err());
        copies.open("pdf").unwrap();
        assert!(in_reach().unwrap().ends_with("The third."));

        fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_copy_that_stays_in_reach_is_a_failure_and_one_that_is_not_there_is_none() {
        let scratch = std::env::temp_dir().join(format!("halter-stays-{}", std::process::id()));
        let copies = Copies::in_session(&scratch);
        copies.close_all_but(&[]).unwrap();

        // Something of the same name is in the way.
        for folder in [SKILLS_FOLDER, CLOSED_FOLDER] {
            fs::create_dir_all(scratch.join(folder).join("pdf/scripts")).unwrap();
        }
        copies.close("pdf").unwrap_err();
        assert!(copies.in_reach().join("pdf").exists());

        fs::remove_dir_all(copies.in_reach()).unwrap();
        fs::write(copies.in_reach(), "").unwrap();
        copies.close_all_but(&[]).unwrap_err();
        fs::remove_dir_all(&scratch).unwrap();
    }
}
