//! Finds the libraries that a Mac's compiled programs load from folders the user can change.
//!
//! Homebrew's Node loads some forty of them, each from a folder of its own. All of them run
//! inside the program, so they are pinned and shown as the program itself is.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::mach_file::{MachFile, read_mach_file};
use crate::pinned_files::{PinnedEntry, PinnedFiles};
use crate::sandbox::extension_files::system_folders;

/// The folder in which Homebrew keeps each version of what it installs.
const HOMEBREW_VERSIONS: &str = "Cellar";

/// What OpenSSL reads when it starts and when it checks a certificate. Node ends with an error
/// when it can't read the first.
const OPENSSL_FILES: [&str; 2] = ["openssl.cnf", "cert.pem"];

/// The libraries that the compiled files among `pinned` load, those that these load in turn, and
/// the settings that OpenSSL reads if it is one of them. What `pinned` holds is left out, and so
/// is what lies in the system's folders.
///
/// Each is given by the path the loader looks it up at, which often leads through links. A name
/// that could stand for files in several places gives each that is there. A library that is
/// nowhere is left out: it may be one the program can do without.
pub(crate) fn linked_libraries(pinned: &PinnedFiles) -> BTreeSet<PathBuf> {
    let compiled: Vec<(PathBuf, MachFile)> = pinned
        .entries()
        .iter()
        .filter(|(_, entry)| matches!(entry, PinnedEntry::File(_)))
        .filter_map(|(path, _)| {
            let path = PathBuf::from(path);
            let file = read_mach_file(&path)?;
            Some((path, file))
        })
        .collect();
    let program_folders: Vec<PathBuf> = compiled
        .iter()
        .filter(|(_, file)| file.is_program)
        .filter_map(|(path, _)| path.parent().map(Path::to_owned))
        .collect();
    let mut search = Search {
        pinned,
        system: system_folders().collect(),
        program_folders,
        found: BTreeSet::new(),
        searched: BTreeMap::new(),
        waiting: Vec::new(),
    };
    // A library is also looked for in the folders that the program which loads it names.
    let of_programs: Vec<PathBuf> = compiled
        .iter()
        .filter(|(_, file)| file.is_program)
        .flat_map(|(path, file)| search.library_folders(path, file))
        .collect();
    for (path, _) in &compiled {
        search.read_with(path.clone(), &of_programs);
    }
    while let Some((library, folders)) = search.waiting.pop() {
        search.add_openssl_files(&library);
        if let Some(file) = read_mach_file(&library) {
            search.add_libraries_of(&library, &file, &folders);
        }
    }
    search.found
}

struct Search<'a> {
    pinned: &'a PinnedFiles,
    system: Vec<&'static Path>,
    /// What `@executable_path` can stand for.
    program_folders: Vec<PathBuf>,
    found: BTreeSet<PathBuf>,
    /// Each compiled file met so far by its real path, with the folders for `@rpath` that those
    /// which led to it name.
    searched: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    /// The ones among them still to be read, or to be read again with more folders.
    waiting: Vec<(PathBuf, Vec<PathBuf>)>,
}

impl Search<'_> {
    /// Adds the libraries that `file`, which lies at the real path `path`, loads. `folders` are
    /// those that the files which load it name for `@rpath`.
    fn add_libraries_of(&mut self, path: &Path, file: &MachFile, folders: &[PathBuf]) {
        let mut folders = folders.to_vec();
        folders.extend(self.library_folders(path, file));
        folders.sort();
        folders.dedup();
        for library in &file.libraries {
            for place in self.places(library, path, &folders) {
                self.add(&place, &folders);
            }
        }
    }

    /// The folders that `@rpath` stands for in `file` at `path`.
    fn library_folders(&self, path: &Path, file: &MachFile) -> Vec<PathBuf> {
        file.library_folders
            .iter()
            .flat_map(|folder| self.places(folder, path, &[]))
            .collect()
    }

    /// Where the loader looks for `name`, which the file at `loader` has in it.
    fn places(&self, name: &Path, loader: &Path, folders: &[PathBuf]) -> Vec<PathBuf> {
        if let Ok(inside) = name.strip_prefix("@rpath") {
            return folders.iter().map(|folder| folder.join(inside)).collect();
        }
        if let Ok(inside) = name.strip_prefix("@executable_path") {
            let folders = self.program_folders.iter();
            return folders.map(|folder| folder.join(inside)).collect();
        }
        if let Ok(inside) = name.strip_prefix("@loader_path") {
            let folder = loader.parent().into_iter();
            return folder.map(|folder| folder.join(inside)).collect();
        }
        // The loader takes a name without a folder from the folder the program was started in,
        // which is one of the sandbox's own.
        name.is_absolute()
            .then(|| name.to_owned())
            .into_iter()
            .collect()
    }

    /// Adds the library at `place`, unless it is pinned, is one of the system's or is not there.
    /// A file that was not compiled for a Mac is no library, whatever a program says: the page of
    /// a review names no library, so one that a program had asked for could be a secret.
    fn add(&mut self, place: &Path, folders: &[PathBuf]) {
        let Some(named) = without_steps_up(place) else {
            return;
        };
        let Ok(real) = named.canonicalize() else {
            return;
        };
        let is_known = named
            .to_str()
            .is_some_and(|named| self.pinned.entries().contains_key(named));
        let is_of_the_system = self.system.iter().any(|folder| real.starts_with(folder));
        if is_of_the_system || read_mach_file(&real).is_none() {
            return;
        }
        if !is_known {
            self.found.insert(named);
        }
        self.read_with(real, folders);
    }

    /// Has the file at the real path `file` read with `folders` for `@rpath`, besides those it was
    /// read with before. A library can be led to from several places, and only one of them may
    /// name the folder that holds the next.
    fn read_with(&mut self, file: PathBuf, folders: &[PathBuf]) {
        let is_new = !self.searched.contains_key(&file);
        let known = self.searched.entry(file.clone()).or_default();
        let before = known.len();
        known.extend(folders.iter().cloned());
        if is_new || known.len() > before {
            self.waiting.push((file, known.iter().cloned().collect()));
        }
    }

    /// Adds the settings of OpenSSL when `library` is a part of it. Homebrew keeps them in a
    /// folder that all versions share, and the Python of python.org in its own. A file that is a
    /// link out of there may lead to anything, and is left out.
    fn add_openssl_files(&mut self, library: &Path) {
        let is_openssl = library
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b"libcrypto."));
        let Some(install) = library
            .parent()
            .and_then(Path::parent)
            .filter(|_| is_openssl)
        else {
            return;
        };
        let (around, settings) = homebrew_settings(install)
            .unwrap_or_else(|| (install.to_owned(), install.join("etc/openssl")));
        for file in OPENSSL_FILES {
            let file = settings.join(file);
            let real = file.canonicalize();
            if real.is_ok_and(|real| real.starts_with(&around) && real.is_file()) {
                self.found.insert(file);
            }
        }
    }
}

/// Homebrew's own folder, and the folder in it with the settings of what it installed in
/// `install`, which is `Cellar/NAME/VERSION` there. None for what it did not install.
fn homebrew_settings(install: &Path) -> Option<(PathBuf, PathBuf)> {
    let formula = install.parent()?;
    let versions = formula.parent()?;
    let homebrew = versions.parent()?;
    versions.ends_with(HOMEBREW_VERSIONS).then(|| {
        let settings = homebrew.join("etc");
        let settings = settings.join(formula.file_name().unwrap_or_default());
        (homebrew.to_owned(), settings)
    })
}

/// `file` with its folder's real path when a step in it leads up again, as `../lib` does. None
/// when that folder is not there.
fn without_steps_up(file: &Path) -> Option<PathBuf> {
    let leads_up = file
        .components()
        .any(|part| part == std::path::Component::ParentDir);
    if !leads_up {
        return Some(file.components().collect());
    }
    let folder = file.parent()?.canonicalize().ok()?;
    Some(folder.join(file.file_name()?))
}
