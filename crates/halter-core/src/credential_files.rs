//! Finds the files in a workspace whose names usually mean they hold credentials.
//!
//! The search goes by name and never reads a file, so a token in a file it does not know by
//! name is not found. What it finds is named to the user before the session starts and listed
//! in line 0; the user's policy can hide those files from commands.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How many files and folders the search looks at before it stops, so a workspace holding a
/// large dependency tree does not hold the session's start up.
pub const MOST_ENTRIES_SEARCHED: usize = 20_000;

/// The names that are credential files whatever folder they are in.
const NAMES: &[&str] = &[
    ".env",
    ".npmrc",
    ".netrc",
    ".pypirc",
    ".git-credentials",
    "credentials.json",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
];

/// The endings that make a name a credential file.
const ENDINGS: &[&str] = &[".pem", ".key", ".tfvars"];

/// The last parts of a `.env` variant that mark a template checked in for others to copy, with
/// no values, as in `.env.example` or `.env.local.example`.
const ENV_TEMPLATES: &[&str] = &["example", "sample", "template", "dist"];

/// Folders that hold installed packages rather than the project's own files. A credential file
/// in one belongs to a package, and a search through one would spend its limit there.
const PACKAGE_FOLDERS: &[&str] = &[
    "node_modules",
    ".venv",
    "venv",
    "site-packages",
    "__pycache__",
];

/// The credential files found in a workspace, as line 0 lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CredentialFiles {
    /// Each file's path relative to the workspace, sorted.
    pub found: Vec<String>,
    /// Whether the search stopped at its limit before it had looked everywhere, so other
    /// credential files may be there too.
    pub search_stopped: bool,
}

/// Searches `workspace` for credential files, looking at no more than `most_entries` files and
/// folders. The search goes a level at a time, so the files nearest the top are looked at
/// before a deep tree uses up the limit. The `.git` folder and folders of installed packages
/// are passed over, links are named but never followed, and a folder that cannot be read is
/// passed over.
pub fn find(workspace: &Path, most_entries: usize) -> CredentialFiles {
    let mut found = Vec::new();
    let mut searched = 0;
    let mut folders: VecDeque<PathBuf> = VecDeque::from([workspace.to_owned()]);
    while let Some(folder) = folders.pop_front() {
        for entry in sorted_entries(&folder) {
            if searched == most_entries {
                found.sort();
                return CredentialFiles {
                    found,
                    search_stopped: true,
                };
            }
            searched += 1;
            let path = folder.join(&entry.name);
            if entry.is_folder {
                if entry.name != ".git" && !PACKAGE_FOLDERS.contains(&entry.name.as_str()) {
                    folders.push_back(path);
                }
            } else if holds_credentials(&entry.name)
                && let Ok(inside) = path.strip_prefix(workspace)
            {
                found.push(inside.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    CredentialFiles {
        found,
        search_stopped: false,
    }
}

/// One entry of a folder: its name, and whether it is a folder of its own rather than a link.
struct Entry {
    name: String,
    is_folder: bool,
}

/// The entries of `folder` sorted by name, so two searches of the same tree stop at the same
/// place. A name that is not text cannot be one of the known names and is left out.
fn sorted_entries(folder: &Path) -> Vec<Entry> {
    let Ok(listed) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = listed
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            // The entry's own type: a link to a folder is not a folder here, so the search
            // never leaves the workspace or goes round a loop.
            let is_folder = entry.file_type().ok()?.is_dir();
            Some(Entry { name, is_folder })
        })
        .collect();
    entries.sort_by(|one, two| one.name.cmp(&two.name));
    entries
}

/// Whether a file called `name` usually holds credentials.
pub(crate) fn holds_credentials(name: &str) -> bool {
    if NAMES.contains(&name) {
        return true;
    }
    if let Some(variant) = name.strip_prefix(".env.") {
        let last_part = variant.rsplit('.').next().unwrap_or(variant);
        return !ENV_TEMPLATES.contains(&last_part);
    }
    ENDINGS
        .iter()
        .any(|ending| name.len() > ending.len() && name.ends_with(ending))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_names_hold_credentials() {
        for name in [
            ".env",
            ".env.local",
            ".env.production",
            ".env.example.local",
            "server.pem",
            "tls.key",
            "prod.tfvars",
            "id_rsa",
            "id_ed25519",
            "credentials.json",
            ".npmrc",
            ".netrc",
        ] {
            assert!(holds_credentials(name), "{name}");
        }
    }

    #[test]
    fn a_look_alike_is_passed_over() {
        for name in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            ".env.local.example",
            ".env.production.template",
            "environment.py",
            "env",
            "id_rsa.pub",
            "keys.md",
            "server.pem.txt",
            ".pem",
            "credentials.json.example",
            "monkey",
        ] {
            assert!(!holds_credentials(name), "{name}");
        }
    }
}
