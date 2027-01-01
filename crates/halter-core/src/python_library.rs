//! Finds the library that comes with a Python, which it loads from a folder near its program, and
//! the folders that its packages have it load modules from besides.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::install_files::{PYTHON_ENVIRONMENT, is_python, python_environment};
use crate::pinned_files::PinnedFiles;
use crate::sandbox::extension_files::system_folders;

/// The file by which Python itself recognises its library.
const LANDMARK: &str = "os.py";

/// The folder in Python's library that holds the packages installed for all its users.
const SHARED_PACKAGES: &str = "site-packages";

/// The same folder in the Python that comes with Debian and its relatives.
const DEBIAN_PACKAGES: &str = "dist-packages";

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

/// The folders outside its packages from which the Python among `programs` loads modules, each with
/// the file that says so. A package installed as a link to its source, as `pip install -e` does,
/// leaves such a file. Python takes the modules `sitecustomize` and `usercustomize` from there
/// before the first line of a script, so what lies there decides what the script does.
///
/// `pinned` is the install of the programs. A folder that is not there yet counts too. One that
/// only code in such a file knows of is not found: Python uses it for the package it is about, when
/// a script asks for that package.
pub(crate) fn added_folders(
    programs: &[PathBuf],
    pinned: &PinnedFiles,
) -> BTreeMap<PathBuf, PathBuf> {
    let pythons: Vec<PathBuf> = programs
        .iter()
        .filter_map(|program| fs::canonicalize(program).ok())
        .filter(|program| {
            let name = program.file_name().and_then(|name| name.to_str());
            name.is_some_and(is_python)
        })
        .collect();
    if pythons.is_empty() {
        return BTreeMap::new();
    }
    // The system's own folders are in no pin.
    let of_the_system = pythons
        .iter()
        .flat_map(|python| system_packages(python))
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|files| files.flatten().map(|file| file.path()));
    let pinned = pinned.entries().keys().map(PathBuf::from);
    let mut added = BTreeMap::new();
    for file in pinned
        .chain(of_the_system)
        .filter(|file| is_path_file(file))
    {
        for folder in folders_named_in(&file) {
            added.insert(folder, file.clone());
        }
    }
    added
}

/// The folders outside its packages from which a Python that is installed in one of `installs` loads
/// modules, as its files there say. An install is the folder of a library or of a virtual environment.
pub(crate) fn folders_added_in(installs: &[PathBuf]) -> Vec<PathBuf> {
    let names_in = |folder: &Path| {
        let found = fs::read_dir(folder).into_iter().flatten().flatten();
        found.map(|entry| entry.path()).collect::<Vec<PathBuf>>()
    };
    let libraries = installs
        .iter()
        .flat_map(|install| names_in(&install.join("lib")));
    installs
        .iter()
        .cloned()
        .chain(libraries)
        .flat_map(|library| names_in(&library.join(SHARED_PACKAGES)))
        .filter(|file| is_path_file(file))
        .flat_map(|file| folders_named_in(&file))
        .collect()
}

/// Where the packages of `python` lie when it comes with the system: beside it, or in the places
/// that Debian gives those of the system and those that an administrator installs.
fn system_packages(python: &Path) -> Vec<PathBuf> {
    let (Some(name), Some(install)) = (python.file_name(), python.ancestors().nth(2)) else {
        return Vec::new();
    };
    if !system_folders().any(|folder| install.starts_with(folder)) {
        return Vec::new();
    }
    let libraries = [
        install.join("lib").join(name),
        install.join("lib/python3"),
        Path::new("/usr/local/lib").join(name),
    ];
    libraries
        .iter()
        .flat_map(|library| {
            [SHARED_PACKAGES, DEBIAN_PACKAGES].map(|packages| library.join(packages))
        })
        .collect()
}

/// Whether Python reads `file` for folders to load modules from.
fn is_path_file(file: &Path) -> bool {
    let is_in_packages = file.parent().is_some_and(|folder| {
        [SHARED_PACKAGES, DEBIAN_PACKAGES]
            .iter()
            .any(|packages| folder.ends_with(packages))
    });
    is_in_packages && file.extension().is_some_and(|ending| ending == "pth")
}

/// The folders that `file` names, one on each line, from the folder it lies in. A line that begins
/// with `import` is code.
fn folders_named_in(file: &Path) -> Vec<PathBuf> {
    let bytes = fs::read(file).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let packages = file.parent().unwrap_or(file);
    let is_code = |line: &str| line.starts_with("import ") || line.starts_with("import\t");
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !is_code(line))
        .map(|line| packages.join(line))
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pinned_files::pin_install;

    #[test]
    fn a_folder_that_a_package_adds_is_found_with_the_file_that_names_it() {
        let folder = std::env::temp_dir().join(format!("halter-added-{}", std::process::id()));
        let packages = folder.join("lib/python3.13/site-packages");
        fs::create_dir_all(&packages).unwrap();
        fs::create_dir_all(folder.join("bin")).unwrap();
        let folder = folder.canonicalize().unwrap();
        let packages = packages.canonicalize().unwrap();
        let write = |file: &str, text: &str| fs::write(folder.join(file), text).unwrap();
        write("bin/python3.13", "");
        write("bin/node", "");
        let lines =
            "\u{feff}/home/kim/shop/src \r\n# /a/note\n\nimport os; os.add('/code')\nimportant\n";
        write("lib/python3.13/site-packages/shop.pth", lines);
        write("lib/python3.13/site-packages/shop.txt", "/no/path/file\n");
        write("lib/python3.13/other.pth", "/not/in/packages\n");
        let pinned = pin_install(std::slice::from_ref(&folder), &[]).unwrap();

        let found = added_folders(&[folder.join("bin/python3.13")], &pinned);
        let without_python = added_folders(&[folder.join("bin/node")], &pinned);

        fs::remove_dir_all(&folder).unwrap();
        let file = packages.join("shop.pth");
        let expected = [
            PathBuf::from("/home/kim/shop/src"),
            packages.join("important"),
        ];
        assert_eq!(found, expected.map(|folder| (folder, file.clone())).into());
        assert_eq!(without_python, BTreeMap::new());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_packages_of_the_systems_python_lie_beside_it_and_in_usr_local() {
        let packages = system_packages(Path::new("/usr/bin/python3.12"));
        for wanted in [
            "/usr/lib/python3.12/site-packages",
            "/usr/lib/python3/dist-packages",
            "/usr/local/lib/python3.12/dist-packages",
        ] {
            assert!(packages.contains(&wanted.into()), "{wanted}");
        }
        assert_eq!(
            system_packages(Path::new("/opt/python/bin/python3.12")),
            [] as [PathBuf; 0]
        );
    }
}
