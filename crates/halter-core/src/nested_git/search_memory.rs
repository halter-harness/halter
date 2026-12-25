//! What one search for repositories leaves to the next, so that the next one looks only where
//! something changed.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::folders::{COMMON_FOLDER_FILE, LookedFor, Seen, is_absence, is_git_name, look_down};
use crate::workspace_path::WorkspacePath;

/// What a search saw in the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMemory {
    // Not paths, since one that is no UTF-8 can't be written as JSON.
    leads: Vec<OsString>,
    git_folders: Vec<OsString>,
    named_git: Vec<OsString>,
    led_on_by: Option<OsString>,
    /// How many folders there were at the last search that looked everywhere.
    pub folders: usize,
    /// How many files and folders were in those.
    pub names: usize,
}

/// What changed in the workspace after a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Since {
    /// What that search saw.
    pub seen: SearchMemory,
    /// Every path at which something was made, removed, moved or changed since then, or got other
    /// permissions. A folder among them stands for all that is below it. Changes in the folders of a
    /// `.git` can be missing. No link was among what is there or below it.
    pub changed: Vec<WorkspacePath>,
}

impl SearchMemory {
    pub(super) fn of(seen: &Seen) -> SearchMemory {
        let plain = |paths: &[PathBuf]| paths.iter().map(|path| path.clone().into()).collect();
        SearchMemory {
            leads: plain(&seen.leads),
            git_folders: plain(&seen.git_folders),
            named_git: plain(&seen.named_git),
            led_on_by: seen.led_on_by.clone().map(PathBuf::into_os_string),
            folders: seen.looked_in,
            names: seen.names,
        }
    }
}

impl Since {
    /// What a whole search would see in `workspace` now, or none when only a whole one can tell.
    ///
    /// It looks in every folder that has Git's name, since a change in one is not always told. A link
    /// that is new or was moved can lead an older one elsewhere, so then nobody can say here what
    /// the older ones lead to. Neither can they when one is gone, which this can't see.
    pub(super) fn look_again(&self, workspace: &Path, looked_for: &LookedFor<'_>) -> Option<Seen> {
        let changed = self.changed.iter().map(WorkspacePath::as_path);
        let changed: BTreeSet<PathBuf> = changed.map(|path| workspace.join(path)).collect();
        let named_git = self.seen.named_git.iter().map(PathBuf::from);
        let anew = Anew(changed.iter().cloned().chain(named_git).collect());
        // What is new in a folder can make it a repository.
        let around: BTreeSet<&Path> = changed
            .iter()
            .filter_map(|path| path.parent())
            .filter(|folder| !anew.holds(folder) && !looked_for.is_closed(folder))
            .collect();
        let mut seen = Seen::default();
        for folder in &around {
            seen.look_in(folder, looked_for);
        }
        if !seen.named_git.iter().all(|git| anew.holds(git)) {
            return None;
        }
        // Only a new link counts, and the older ones in these folders did not change.
        seen.links.clear();
        seen.folders = anew.folders(looked_for)?;
        seen.named_git = seen.folders.clone();
        let has_gits_name = |path: &PathBuf| path.file_name().is_some_and(is_git_name);
        seen.named_git.retain(has_gits_name);
        let below = look_down(std::mem::take(&mut seen.folders), looked_for);
        seen.add(below);
        if !seen.links.is_empty() || seen.is_unsure {
            return None;
        }

        let git_folders = self.seen.git_folders.iter().map(PathBuf::from);
        let is_kept = |git: &PathBuf| !anew.holds(git) && !around.contains(git.as_path());
        seen.git_folders.extend(git_folders.filter(is_kept));
        let leads = self.seen.leads.iter().map(PathBuf::from);
        let is_kept = |lead: &PathBuf| {
            let folder = lead.parent();
            !anew.holds(lead) && !folder.is_some_and(|folder| around.contains(folder))
        };
        seen.leads.extend(leads.filter(is_kept));
        let earlier = self.seen.led_on_by.as_ref().map(PathBuf::from);
        if earlier
            .as_ref()
            .is_some_and(|path| !leads_on(path, looked_for))
        {
            // Another one that leads there was not kept.
            return None;
        }
        // What a lead says can change without a word, through a second name of the file.
        let lead = seen.leads.iter().find(|lead| leads_on(lead, looked_for));
        seen.led_on_by = earlier.or_else(|| lead.cloned()).or(seen.led_on_by);
        seen.looked_in = self.seen.folders;
        seen.names = self.seen.names;
        Some(seen)
    }
}

/// Whether what is at `path`, a lead or a link, is still there and leads Git to a folder that is
/// searched only then.
fn leads_on(path: &Path, looked_for: &LookedFor<'_>) -> bool {
    let name = path.file_name();
    let is_lead = name.is_some_and(|name| is_git_name(name) || name == COMMON_FOLDER_FILE);
    fs::symlink_metadata(path).is_ok() && looked_for.leads_on(path, is_lead)
}

/// The paths at which all is looked at anew, with everything below them.
struct Anew(BTreeSet<PathBuf>);

impl Anew {
    /// Whether `path` is one of them or lies below one.
    fn holds(&self, path: &Path) -> bool {
        path.ancestors().any(|around| self.0.contains(around))
    }

    /// Those that are folders now and lie below no other. None when there is a link among them, or
    /// one that can't be looked at.
    fn folders(&self, looked_for: &LookedFor<'_>) -> Option<Vec<PathBuf>> {
        let mut folders = Vec::new();
        for path in &self.0 {
            let lies_below = path.parent().is_some_and(|folder| self.holds(folder));
            if lies_below || looked_for.is_closed(path) {
                continue;
            }
            match fs::symlink_metadata(path) {
                Ok(about) if about.is_symlink() => return None,
                Ok(about) if about.is_dir() => folders.push(path.clone()),
                Ok(_) => {}
                Err(error) if is_absence(&error) => {}
                Err(_) => return None,
            }
        }
        Some(folders)
    }
}
