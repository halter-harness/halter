//! Finds which files and folders make up a program somebody installed, from the command that
//! starts it.
//!
//! A script is a small part of what runs: it loads its packages from the folder it was installed
//! in, and an interpreter runs it. All of these are pinned, so an update to any is found. What
//! comes with the system is not.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::sandbox::changeable_link::links_on_the_way;
use crate::sandbox::extension_files::system_folders;

/// The folder npm and its relatives put packages in.
pub(crate) const NODE_PACKAGES: &str = "node_modules";

/// The file that marks a Node package's own folder.
const NODE_MANIFEST: &str = "package.json";

/// The file that marks a Python virtual environment, and holds its settings.
pub(crate) const PYTHON_ENVIRONMENT: &str = "pyvenv.cfg";

/// The endings of a script that Node or one of its relatives runs.
const NODE_ENDINGS: [&str; 6] = ["js", "mjs", "cjs", "ts", "mts", "cts"];

/// The programs that run such scripts.
const NODE_PROGRAMS: [&str; 6] = ["node", "nodejs", "tsx", "ts-node", "bun", "deno"];

/// The options of `env` that take the next word as their value.
const ENV_OPTIONS_WITH_VALUE: [&[u8]; 5] = [b"-u", b"--unset", b"-C", b"--chdir", b"-P"];

/// The most of a script's first line that is read to find its interpreter. Linux reads 256
/// bytes of it, and macOS 512.
const LONGEST_FIRST_LINE: u64 = 512;

/// How many interpreters are followed from one script to the next. Linux follows 4.
const MOST_INTERPRETERS: usize = 4;

/// The files and folders to pin for a program started with `command`, whose first word is an
/// absolute path. `search_path` is the `PATH` the program will run with.
///
/// They are the program, each argument that is the absolute path of a file, and the interpreter
/// that `env` or a script's first line names, unless it is one of the system's own. Each of them
/// brings the install around it:
///
/// - The Python virtual environment it lies in.
/// - The outermost `node_modules` folder it lies in. A script outside of one that Node runs
///   brings the nearest folder above it that holds a `node_modules` folder or, with none, a
///   `package.json` that names a package.
/// - For both of these, each `node_modules` folder higher up, since Node looks there too.
///
/// What a program loads from anywhere else is not found: a second program it starts, a Python
/// package installed as a link to its source, a folder it is given as an argument. A path that
/// does not exist is returned too, so that pinning it fails with its name.
pub fn install_files(command: &[String], search_path: &OsStr) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    for (index, program) in programs(command, search_path).iter().enumerate() {
        if index == 0 || !is_the_systems(program) {
            add_with_install(program, &mut found);
        }
    }
    for argument in command.iter().skip(1).map(Path::new) {
        if argument.is_absolute() && argument.is_file() {
            add_with_install(argument, &mut found);
        }
    }
    found.into_iter().collect()
}

/// Whether `program` comes with the system, as `/bin/bash` does. Only an administrator can change
/// such a program, and each update of the system does. What people install themselves goes to
/// `/usr/local`. A name of the user's own that leads to one, as the `python` of a virtual
/// environment does, is no part of the system.
fn is_the_systems(program: &Path) -> bool {
    let is_there = |path: &Path| {
        system_folders().any(|folder| path.starts_with(folder)) && !path.starts_with("/usr/local")
    };
    is_there(program)
        && links_on_the_way(program).iter().all(|link| is_there(link))
        && fs::canonicalize(program).is_ok_and(|real| is_there(&real))
}

/// Whether the program `file` is Node, one of its relatives or Python, by its name or the name of
/// the file it leads to: the link `python3` may lead to `python3.13`, and any other name to
/// either.
pub(crate) fn is_node_or_python(file: &Path) -> bool {
    let real = fs::canonicalize(file).ok();
    [Some(file), real.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(|file| file.file_name()?.to_str())
        .any(|name| NODE_PROGRAMS.contains(&name) || is_python(name))
}

/// Whether `name` is one of Python's: `python` or `pypy` with a version, such as `python3.13`.
/// The build without a global lock is called `python3.13t`, the one without a terminal `pythonw`,
/// and the program inside a Mac's framework `Python`.
pub(crate) fn is_python(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["python", "pypy"]
        .iter()
        .filter_map(|python| name.strip_prefix(python))
        .map(|rest| rest.trim_end_matches(['t', 'w']))
        .any(|version| version.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// The program that `command` starts, the one that `env` starts for it, and the interpreters that
/// run it.
pub(crate) fn programs(command: &[String], search_path: &OsStr) -> Vec<PathBuf> {
    let Some(program) = command.first().map(PathBuf::from) else {
        return Vec::new();
    };
    let words: Vec<&[u8]> = command.iter().map(String::as_bytes).collect();
    let next = run_by_env(&words, search_path).or_else(|| interpreter(&program, search_path));
    let interpreters = std::iter::successors(next, |program| interpreter(program, search_path));
    std::iter::once(program)
        .chain(interpreters.take(MOST_INTERPRETERS))
        .collect()
}

/// Adds `file` and the install around it.
fn add_with_install(file: &Path, found: &mut BTreeSet<PathBuf>) {
    found.insert(file.to_owned());
    // The `python` of a virtual environment is a link that leads out of it, and Python goes by
    // where the link lies.
    found.extend(python_environment(file));
    // A file that cannot be resolved fails later, when it is pinned.
    if let Ok(real) = fs::canonicalize(file) {
        found.extend(python_environment(&real));
        // Node goes by where a link leads.
        found.extend(node_install(&real));
    }
}

/// The virtual environment that `file` lies in.
pub(crate) fn python_environment(file: &Path) -> Option<PathBuf> {
    folders_above(file)
        .find(|folder| folder.join(PYTHON_ENVIRONMENT).is_file())
        .map(Path::to_owned)
}

/// The folders Node may load packages from for `file`, or none when it is no part of an install
/// of Node packages.
fn node_install(file: &Path) -> Vec<PathBuf> {
    let around = folders_above(file)
        .filter(|folder| folder.file_name() == Some(OsStr::new(NODE_PACKAGES)))
        .last();
    let holder = || {
        folders_above(file)
            .find(|folder| folder.join(NODE_PACKAGES).is_dir())
            .or_else(|| folders_above(file).find(|folder| names_a_package(folder)))
    };
    let Some(install) = around.or_else(|| holder().filter(|_| is_run_by_node(file))) else {
        return Vec::new();
    };
    let higher_up = folders_above(install)
        .map(|folder| folder.join(NODE_PACKAGES))
        .filter(|packages| packages != install && packages.is_dir());
    std::iter::once(install.to_owned())
        .chain(higher_up)
        .collect()
}

/// Whether `folder` is the top of a Node package. Build tools write a `package.json` beside their
/// output too, and that one has no name in it.
fn names_a_package(folder: &Path) -> bool {
    let manifest = folder.join(NODE_MANIFEST);
    manifest.is_file()
        && fs::read(manifest)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|manifest| manifest["name"].is_string())
}

fn folders_above(file: &Path) -> impl Iterator<Item = &Path> {
    file.ancestors().skip(1)
}

/// Whether Node or one of its relatives runs `file`, by its ending or its first line.
fn is_run_by_node(file: &Path) -> bool {
    let ending = file.extension().and_then(OsStr::to_str);
    ending.is_some_and(|ending| NODE_ENDINGS.contains(&ending))
        || first_line_words(file).iter().any(|word| {
            Path::new(OsStr::from_bytes(word))
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| NODE_PROGRAMS.contains(&name))
        })
}

/// The program that the first line of `script` names after `#!`, or none when it is no script.
fn interpreter(script: &Path, search_path: &OsStr) -> Option<PathBuf> {
    let line = first_line_words(script);
    let words: Vec<&[u8]> = line.iter().map(Vec::as_slice).collect();
    let named = PathBuf::from(OsStr::from_bytes(words.first()?));
    if is_env(&named) {
        return run_by_env(&words, search_path);
    }
    Some(named)
}

fn is_env(program: &Path) -> bool {
    program.file_name() == Some(OsStr::new("env"))
}

/// The program that `env` starts for the command `words`, looked up in `search_path`. None when
/// the command is not one of `env`, or its program is nowhere.
fn run_by_env(words: &[&[u8]], search_path: &OsStr) -> Option<PathBuf> {
    let (first, rest) = words.split_first()?;
    if !is_env(Path::new(OsStr::from_bytes(first))) {
        return None;
    }
    let mut rest = rest.iter().copied();
    let program = loop {
        let word = rest.next()?;
        if ENV_OPTIONS_WITH_VALUE.contains(&word) {
            rest.next();
            continue;
        }
        // `-S` may have the first word it is given right behind it.
        let word = word.strip_prefix(b"-S").unwrap_or(word);
        if !(word.is_empty() || word.starts_with(b"-") || word.contains(&b'=')) {
            break Path::new(OsStr::from_bytes(word));
        }
    };
    program_in(search_path, program)
}

/// The file that a shell would start for `program`, a name without a `/`, looked up in the folders
/// of `search_path`, which is written as `PATH` is. None when no folder has it.
pub fn program_in(search_path: &OsStr, program: &Path) -> Option<PathBuf> {
    std::env::split_paths(search_path)
        .map(|folder| folder.join(program))
        .find(|file| is_program(file))
}

fn is_program(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
}

/// The words of a script's first line after `#!`, or none for a file that does not begin so or
/// cannot be read.
fn first_line_words(file: &Path) -> Vec<Vec<u8>> {
    let mut start = Vec::new();
    // Only a regular file is opened: opening a pipe would wait for its other end.
    if !file.is_file()
        || File::open(file)
            .and_then(|file| file.take(LONGEST_FIRST_LINE).read_to_end(&mut start))
            .is_err()
    {
        return Vec::new();
    }
    let Some(rest) = start.strip_prefix(b"#!") else {
        return Vec::new();
    };
    let line = rest.split(|&byte| byte == b'\n').next().unwrap_or_default();
    line.split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}
