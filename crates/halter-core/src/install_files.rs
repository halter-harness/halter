//! Finds which files and folders make up a program somebody installed, from the command that
//! starts it.
//!
//! A script is a small part of what runs: it loads its packages from the folder it was installed
//! in, and an interpreter runs it. All of these are pinned, so an update to any is found.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The folder npm and its relatives put packages in.
const NODE_PACKAGES: &str = "node_modules";

/// The file that marks a Node package's own folder.
const NODE_MANIFEST: &str = "package.json";

/// The file that marks a Python virtual environment.
const PYTHON_ENVIRONMENT: &str = "pyvenv.cfg";

/// The endings of a script that Node or one of its relatives runs.
const NODE_ENDINGS: [&str; 6] = ["js", "mjs", "cjs", "ts", "mts", "cts"];

/// The programs that run such scripts.
const NODE_PROGRAMS: [&str; 3] = ["node", "bun", "deno"];

/// The most of a script's first line that is read to find its interpreter. Linux reads 256
/// bytes of it, and macOS 512.
const LONGEST_FIRST_LINE: u64 = 512;

/// How many interpreters are followed from one script to the next. Linux follows 4.
const MOST_INTERPRETERS: usize = 4;

/// The files and folders to pin for a program started with `command`, whose first word is an
/// absolute path. `search_path` is the `PATH` the program will run with.
///
/// They are the program, each argument that is the absolute path of a file, and the interpreter
/// that a script's first line names. Around each of them comes the whole install, when it has
/// one: the outermost `node_modules` folder the file lies in, else the Python virtual environment
/// around it, else, for a script Node runs, the nearest folder above it that holds a
/// `node_modules` folder or, with none, a `package.json`.
///
/// A program that a script starts by itself, such as one a shell script names, is not found. Nor
/// is what a program loads from the system's own folders. A path that does not exist is returned
/// too, so that pinning it fails with its name.
pub fn install_files(command: &[String], search_path: &OsStr) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    let mut words = command.iter().map(PathBuf::from);
    if let Some(program) = words.next() {
        add_with_install(&program, &mut found);
        let mut script = program;
        for _ in 0..MOST_INTERPRETERS {
            let Some(interpreter) = interpreter(&script, search_path) else {
                break;
            };
            add_with_install(&interpreter, &mut found);
            script = interpreter;
        }
    }
    for argument in words.filter(|word| word.is_absolute() && word.is_file()) {
        add_with_install(&argument, &mut found);
    }
    found.into_iter().collect()
}

/// Adds `file` and the install around it. A link can lie in one install and lead into another,
/// as a virtual environment's `python` does, so both ends are looked at.
fn add_with_install(file: &Path, found: &mut BTreeSet<PathBuf>) {
    found.extend(install_around(file));
    // A file that cannot be resolved fails later, when it is pinned.
    if let Ok(real) = fs::canonicalize(file) {
        found.extend(install_around(&real));
    }
    found.insert(file.to_owned());
}

/// The folder of the install `file` belongs to, or none when nothing marks one.
fn install_around(file: &Path) -> Option<PathBuf> {
    let above = || file.ancestors().skip(1);
    let packages = above()
        .filter(|folder| folder.file_name() == Some(OsStr::new(NODE_PACKAGES)))
        .last();
    let environment = || above().find(|folder| folder.join(PYTHON_ENVIRONMENT).is_file());
    let node_folder = || {
        if !is_run_by_node(file) {
            return None;
        }
        above()
            .find(|folder| folder.join(NODE_PACKAGES).is_dir())
            .or_else(|| above().find(|folder| folder.join(NODE_MANIFEST).is_file()))
    };
    packages
        .or_else(environment)
        .or_else(node_folder)
        .map(Path::to_owned)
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
/// A program that `env` looks up is searched for in `search_path`.
fn interpreter(script: &Path, search_path: &OsStr) -> Option<PathBuf> {
    let words = first_line_words(script);
    let named = PathBuf::from(OsStr::from_bytes(words.first()?));
    if named.file_name() != Some(OsStr::new("env")) {
        return Some(named);
    }
    // `env -S node --flag` and `env NAME=value node` both name the program after those words.
    let program = words[1..]
        .iter()
        .find(|word| !word.starts_with(b"-") && !word.contains(&b'='))?;
    let program = Path::new(OsStr::from_bytes(program));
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
