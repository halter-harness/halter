//! Which skills of an earlier session its commands may still read when it is opened again.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use halter_core::extensions::OfferedSkill;
use halter_core::manifest::Manifest;
use halter_core::pins::Pins;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::skills::{SKILLS_FOLDER, Skill, place_of};

use crate::halter_home::{home_folder, pins_path};
use crate::skills_setup::{holds_a_hidden_file, left_out};

/// The folder in the session's own where the copies of skills lie that its commands may not read.
/// Commands see nothing of the session's folder but what is given to them, and this is not.
const CLOSED_FOLDER: &str = "closed-skills";

/// The skills of a session that is opened again.
#[derive(Debug, Default)]
pub(crate) struct ResumedSkills {
    /// The skills that commands can read, when they can't read all the session started with.
    pub(crate) usable: Option<Vec<OfferedSkill>>,
    /// A sentence for the user about each skill that is off.
    pub(crate) notices: Vec<String>,
}

/// Checks each skill that the session of `line_0` started with against what the user approves
/// now, and takes the ones that no yes covers any more out of its commands' reach. One that is
/// approved again comes back. The model was told of them all, and that stays, since the start of a
/// session's requests never changes.
///
/// It moves folders of the session, so the caller holds the session's lock. Fails when a skill
/// can't be taken away.
pub(crate) fn skills_for_a_resume(
    line_0: &Manifest,
    sessions_dir: &Path,
    sandbox: Option<&SessionSandbox>,
) -> Result<ResumedSkills, String> {
    let offered = line_0.extensions.as_ref();
    let offered = offered.map_or(&[][..], |extensions| &extensions.skills);
    // Without a sandbox no skill was offered.
    let Some(sandbox) = sandbox.filter(|_| !offered.is_empty()) else {
        return Ok(ResumedSkills::default());
    };
    let copies = Copies::in_session(&sessions_dir.join(&line_0.session_id));
    // With no home folder for Halter there is no yes either.
    let pins = pins_path().and_then(|path| Pins::read(&path).map_err(|error| error.to_string()));
    let mut usable = Vec::new();
    let mut notices = Vec::new();
    if let Err(error) = &pins {
        notices.push(format!("Halter leaves out every skill: {error}."));
    }
    for skill in offered {
        let moved = |error: io::Error| format!("can't move the skill {}: {error}", skill.name);
        copies.open(&skill.name).map_err(moved)?;
        if let Ok(pins) = &pins {
            let workspace = Path::new(&line_0.workspace);
            match why_off(skill, pins, workspace, &copies.open, |path| {
                sandbox.hides(path)
            }) {
                None => {
                    usable.push(skill.clone());
                    continue;
                }
                Some(why) => notices.push(left_out(std::slice::from_ref(&skill.name), &why)),
            }
        }
        copies.close(&skill.name).map_err(moved)?;
    }
    let granted = sandbox.granted_values();
    Ok(ResumedSkills {
        usable: (usable.len() < offered.len()).then_some(usable),
        // A file can be named after a credential, and a CI log keeps what is printed.
        notices: notices.iter().map(|one| granted.masked(one)).collect(),
    })
}

/// The two folders that hold a session's copies of its skills.
struct Copies {
    /// What commands can read.
    open: PathBuf,
    closed: PathBuf,
}

impl Copies {
    fn in_session(folder: &Path) -> Copies {
        Copies {
            open: folder.join(SKILLS_FOLDER),
            closed: folder.join(CLOSED_FOLDER),
        }
    }

    /// Puts the copy of the skill `name` where commands can read it, if it was closed.
    fn open(&self, name: &str) -> io::Result<()> {
        moved(&self.closed.join(name), &self.open.join(name))
    }

    /// Puts the copy of the skill `name` where commands can't read it.
    fn close(&self, name: &str) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.closed)?;
        moved(&self.open.join(name), &self.closed.join(name))
    }
}

/// Moves a folder, unless it is not there: a copy that is gone can't be read either.
fn moved(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Why commands may not read the session's `copy` of the skill it was `offered`, or none when they
/// may.
fn why_off(
    offered: &OfferedSkill,
    pins: &Pins,
    workspace: &Path,
    copy: &Path,
    is_hidden: impl Fn(&Path) -> bool,
) -> Option<String> {
    let place = place_of(offered, workspace, home_folder().as_deref());
    let approved = place.and_then(|place| {
        let yes = pins.skills.get(&place.approval_name())?;
        Some((place, yes))
    });
    let Some((place, yes)) = approved else {
        return Some("you no longer approve it".to_owned());
    };
    if yes.pin.sha256() != offered.pin_sha256 {
        let why = "you have approved another version of it since. A new session gets that version";
        return Some(why.to_owned());
    }
    match Skill::read_from_copy(offered, copy) {
        Err(error) => Some(error.to_string()),
        // The policy names the files where they came from.
        Ok(skill) => {
            let folder = place.folder;
            holds_a_hidden_file(&Skill { folder, ..skill }, is_hidden)
        }
    }
}
