//! Finds the library that comes with a Python, which it loads from a folder near its program.

use std::fs;
use std::path::{Path, PathBuf};

use crate::install_files::{PYTHON_ENVIRONMENT, is_python, python_environment};
use crate::sandbox::extension_files::system_folders;

/// The file by which Python itself recognises its library.
const LANDMARK: &str = "os.py";

/// The folder in Python's library that holds the packages installed for all its users.
const SHARED_PACKAGES: &str = "site-packages";

/// The program inside a Mac's framework that its `python3` starts in its own place.
const FRAMEWORK_PROGRAM: &str = "Resources/Python.app";

/// What a Python loads from outside the folders of the system.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PythonLibrary {
    /// Its library, and the program its framework has besides.
    pub(crate) folders: Vec<PathBuf>,
    /// The packages in the library that this Python passes over, since it was started as the one
    /// of a virtual environment.
    pub(crate) unused: Option<PathBuf>,
}

/// The library of the Python that `program` starts. None when it is no Python, when it is one of
/// the system's, or when no library lies where one belongs.
pub(crate) fn python_library(program: &Path) -> Option<PythonLibrary> {
    let real = fs::canonicalize(program).ok()?;
    let name = real.file_name()?;
    let install = real.parent()?.parent()?;
    let library = install.join("lib").join(name);
    let is_the_systems = system_folders().any(|folder| install.starts_with(folder));
    if !is_python(name.to_str()?) || is_the_systems || !library.join(LANDMARK).is_file() {
        return None;
    }
    let packages = library.join(SHARED_PACKAGES);
    let framework_program = Some(install.join(FRAMEWORK_PROGRAM)).filter(|app| app.is_dir());
    Some(PythonLibrary {
        folders: std::iter::once(library).chain(framework_program).collect(),
        unused: is_kept_from_shared_packages(program).then_some(packages),
    })
}

/// Whether `program` is the Python of a virtual environment that keeps to its own packages.
fn is_kept_from_shared_packages(program: &Path) -> bool {
    python_environment(program).is_some_and(|environment| {
        let settings = environment.join(PYTHON_ENVIRONMENT);
        let settings = fs::read_to_string(settings).unwrap_or_default();
        settings
            .lines()
            .filter_map(|line| line.split_once('='))
            .any(|(key, value)| {
                key.trim() == "include-system-site-packages" && value.trim() == "false"
            })
    })
}
