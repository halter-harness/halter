//! What the project tables say about extensions, and what commands may write in the sessions that
//! have one.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::policy::extension_settings::{ExtensionSettings, HookSettings, ServerSwitches};

/// What one project table says that bears on extensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectExtensions {
    /// The project's folder, with `~` expanded.
    pub folder: PathBuf,
    /// The names of the servers it turns on.
    pub on: Vec<String>,
    /// The names of the servers it turns off.
    pub off: Vec<String>,
    /// The hooks it adds.
    pub hooks: Vec<HookSettings>,
    /// The folders outside the workspace that its commands may write.
    pub writable: Vec<PathBuf>,
}

impl ExtensionSettings {
    /// The folder of each project table that turns `server` on, as the file names it.
    pub fn projects_with(&self, server: &str) -> impl Iterator<Item = &Path> {
        let projects = self.projects.iter();
        projects
            .filter(move |project| project.on.iter().any(|name| name == server))
            .map(|project| project.folder.as_path())
    }

    /// The real paths of the folders that commands may write in some session that has `server`:
    /// the projects it is on in, and the writable folders of every table that applies there. One
    /// that does not exist is left out, since nothing lies in it.
    pub fn written_beside(&self, server: &str) -> Vec<PathBuf> {
        let tables = self.projects.iter();
        let tables: Vec<(PathBuf, &ProjectExtensions)> = tables
            .filter_map(|table| Some((fs::canonicalize(&table.folder).ok()?, table)))
            .collect();
        let mut written = Vec::new();
        // The same tables apply in all of a folder, down to the next folder that has one.
        for (folder, _) in &tables {
            let applied = tables.iter().filter(|(above, _)| folder.starts_with(above));
            let mut switches = ServerSwitches::default();
            for (above, table) in applied.clone() {
                switches.add(above, table.on.clone(), table.off.clone());
            }
            if switches.servers_on().contains(server) {
                written.push(folder.clone());
                let writable = applied.flat_map(|(_, table)| &table.writable);
                written.extend(writable.filter_map(|folder| fs::canonicalize(folder).ok()));
            }
        }
        written.sort();
        written.dedup();
        written
    }

    /// The real paths of the folders that commands may write in the session of any project table.
    /// The hooks of the file itself run in all of them.
    pub fn written_beside_hooks(&self) -> Vec<PathBuf> {
        let folders = self
            .projects
            .iter()
            .flat_map(|table| table.writable.iter().chain([&table.folder]));
        let written: BTreeSet<PathBuf> = folders
            .filter_map(|folder| fs::canonicalize(folder).ok())
            .collect();
        written.into_iter().collect()
    }
}
