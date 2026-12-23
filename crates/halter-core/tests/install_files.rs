//! Finds what to pin for made-up servers installed in a scratch folder.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::install_files::install_files;

/// A scratch folder with a runtime in `bin/node`, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-install-files-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        let scratch = Scratch(path.canonicalize().unwrap());
        scratch.program("bin/node", "made-up runtime");
        scratch
    }

    fn path(&self, inside: &str) -> PathBuf {
        self.0.join(inside)
    }

    fn write(&self, inside: &str, text: &str) -> PathBuf {
        let path = self.path(inside);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn program(&self, inside: &str, text: &str) -> PathBuf {
        let path = self.write(inside, text);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The files found for `command`, with `bin` as the only folder of the search path.
    fn found(&self, command: &[&Path]) -> Vec<PathBuf> {
        let command: Vec<String> = command
            .iter()
            .map(|word| word.to_str().unwrap().to_owned())
            .collect();
        install_files(&command, self.path("bin").as_os_str())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder harms nothing.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_program_on_its_own_is_the_whole_install() {
    let scratch = Scratch::new();
    let program = scratch.program("tools/github-mcp-server", "\u{7f}ELF");
    // Somebody's packages in a folder above have nothing to do with a compiled program.
    fs::create_dir(scratch.path("node_modules")).unwrap();
    assert_eq!(scratch.found(&[&program, Path::new("stdio")]), [program]);
}

#[test]
fn a_command_linked_into_a_packages_folder_brings_every_package_and_the_runtime() {
    let scratch = Scratch::new();
    scratch.program(
        "lib/node_modules/@made-up/server/dist/index.js",
        "#!/usr/bin/env node\nserve()",
    );
    scratch.write("lib/node_modules/@made-up/server/node_modules/x/x.js", "x");
    let command = scratch.path("bin/server");
    symlink(
        "../lib/node_modules/@made-up/server/dist/index.js",
        &command,
    )
    .unwrap();

    assert_eq!(
        scratch.found(&[&command]),
        [
            scratch.path("bin/node"),
            command,
            scratch.path("lib/node_modules")
        ]
    );
}

#[test]
fn the_outermost_packages_folder_is_the_install() {
    let scratch = Scratch::new();
    let inner = scratch.write("app/node_modules/a/node_modules/b/b.js", "b");
    let found = scratch.found(&[&scratch.path("bin/node"), &inner]);
    assert_eq!(
        found,
        [
            scratch.path("app/node_modules"),
            inner,
            scratch.path("bin/node")
        ]
    );
}

#[test]
fn a_script_beside_its_packages_brings_the_folder_that_holds_both() {
    let scratch = Scratch::new();
    let script = scratch.write("server/dist/index.js", "serve()");
    // Build tools write this file beside their output, and it marks no install.
    scratch.write("server/dist/package.json", "{}");
    scratch.write("server/node_modules/x/x.js", "x");
    let found = scratch.found(&[&scratch.path("bin/node"), &script]);
    assert_eq!(
        found,
        [scratch.path("bin/node"), scratch.path("server"), script]
    );
}

#[test]
fn a_script_with_no_packages_brings_its_own_package() {
    let scratch = Scratch::new();
    let script = scratch.write("server/dist/esm/index.js", "serve()");
    // It says how to read the files beside it, and names no package.
    scratch.write("server/dist/esm/package.json", r#"{"type":"module"}"#);
    scratch.write("server/package.json", r#"{"name":"made-up"}"#);
    let found = scratch.found(&[&scratch.path("bin/node"), &script]);
    assert_eq!(
        found,
        [scratch.path("bin/node"), scratch.path("server"), script]
    );
}

#[test]
fn packages_that_node_finds_higher_up_come_too() {
    let scratch = Scratch::new();
    let script = scratch.write("repo/packages/server/dist/index.js", "serve()");
    scratch.write("repo/packages/server/node_modules/own/own.js", "own");
    scratch.write("repo/node_modules/shared/shared.js", "shared");
    let node = scratch.path("bin/node");
    assert_eq!(
        scratch.found(&[&node, &script]),
        [
            node.clone(),
            scratch.path("repo/node_modules"),
            scratch.path("repo/packages/server"),
            script
        ]
    );
    let inside = scratch.path("repo/packages/server/node_modules/own/own.js");
    assert_eq!(
        scratch.found(&[&node, &inside]),
        [
            node,
            scratch.path("repo/node_modules"),
            scratch.path("repo/packages/server/node_modules"),
            inside
        ]
    );
}

#[test]
fn a_folder_above_the_link_to_a_script_is_no_part_of_the_install() {
    let scratch = Scratch::new();
    scratch.write("versions/package.json", r#"{"name":"made-up-manager"}"#);
    let script = scratch.write("versions/22/lib/node_modules/server/index.js", "serve()");
    let command = scratch.path("versions/22/bin/server");
    fs::create_dir_all(command.parent().unwrap()).unwrap();
    symlink(&script, &command).unwrap();
    assert_eq!(
        scratch.found(&[&command]),
        [command, scratch.path("versions/22/lib/node_modules")]
    );
}

#[test]
fn each_name_of_a_program_that_runs_node_scripts_is_known() {
    for runner in ["node", "nodejs", "tsx", "ts-node", "bun", "deno"] {
        let scratch = Scratch::new();
        let script = scratch.program("server/bin/serve", &format!("#!/none/{runner}\nserve()"));
        scratch.write("server/node_modules/x/x.js", "x");
        let mut expected = [
            PathBuf::from(format!("/none/{runner}")),
            scratch.path("server"),
            script.clone(),
        ];
        expected.sort();
        assert_eq!(scratch.found(&[&script]), expected);
    }
}

#[test]
fn a_python_command_brings_its_environment_though_its_runtime_lies_elsewhere() {
    let scratch = Scratch::new();
    scratch.write("environment/pyvenv.cfg", "");
    let runtime = scratch.program("runtime/bin/python3.13", "runtime");
    fs::create_dir_all(scratch.path("environment/bin")).unwrap();
    let python = scratch.path("environment/bin/python");
    symlink(&runtime, &python).unwrap();
    assert_eq!(
        scratch.found(&[&python, Path::new("-m"), Path::new("server")]),
        [scratch.path("environment"), python.clone()]
    );

    // The start script that pip writes names the interpreter by its path.
    let start = scratch.program(
        "environment/bin/server",
        &format!("#!{}\nserve()", python.display()),
    );
    assert_eq!(
        scratch.found(&[&start]),
        [scratch.path("environment"), python, start]
    );
}

#[test]
fn a_program_is_found_behind_the_options_of_env() {
    let scratch = Scratch::new();
    let node = scratch.path("bin/node");
    for options in [
        "node",
        "-S  A=b node --quiet",
        "-Snode --quiet",
        "-SA=b node",
        "-S -u NODE_OPTIONS -C / node",
        "--unset NODE_OPTIONS --chdir / -P /bin node",
    ] {
        let line = format!("#!/usr/bin/env {options}\nserve()");
        let script = scratch.program("server", &line);
        assert_eq!(scratch.found(&[&script]), [node.clone(), script], "{line}");
    }
    let env = scratch.program("bin/env", "env");
    let found = scratch.found(&[&env, Path::new("-i"), Path::new("node"), Path::new("a.js")]);
    assert_eq!(found, [env, node]);
}

#[test]
fn a_program_is_searched_for_in_each_folder_of_the_search_path() {
    let scratch = Scratch::new();
    // Not a program, so the search goes on to the next folder.
    scratch.write("first/node", "");
    let script = scratch.program("server", "#!/usr/bin/env node\nserve()");
    let search_path = std::env::join_paths([scratch.path("first"), scratch.path("bin")]).unwrap();
    let command = [script.to_str().unwrap().to_owned()];
    assert_eq!(
        install_files(&command, &search_path),
        [scratch.path("bin/node"), script.clone()]
    );
    // One that is nowhere is left for the start of the server to report.
    assert_eq!(install_files(&command, OsStr::new("")), [script]);
}

#[test]
fn interpreters_that_name_each_other_end() {
    let scratch = Scratch::new();
    let (one, other) = (scratch.path("one"), scratch.path("other"));
    scratch.program("one", &format!("#!{}\n", other.display()));
    scratch.program("other", &format!("#!{}\n", one.display()));
    assert_eq!(scratch.found(&[&one]), [one, other]);
}

/// An update of the system changes `/bin/sh`, and nobody but an administrator can.
#[test]
fn an_interpreter_that_comes_with_the_system_is_left_out_and_a_program_that_does_is_not() {
    let scratch = Scratch::new();
    let script = scratch.program("hooks/guard", "#!/bin/sh\nexit 0");
    assert_eq!(scratch.found(&[&script]), [script]);
    let shell = Path::new("/bin/sh");
    assert_eq!(scratch.found(&[shell]), [shell]);
}

#[test]
fn an_environment_made_from_the_python_of_the_system_is_added() {
    let scratch = Scratch::new();
    let settings = scratch.write("venv/pyvenv.cfg", "");
    std::fs::create_dir(scratch.path("venv/bin")).unwrap();
    // Any program of the system stands for its Python here.
    let python = scratch.path("venv/bin/python");
    std::os::unix::fs::symlink("/bin/sh", &python).unwrap();
    let script = scratch.program("serve", &format!("#!{}\n", python.display()));
    let environment = settings.parent().unwrap();
    assert_eq!(
        scratch.found(&[&script]),
        [script.as_path(), environment, &python]
    );
}

#[test]
fn only_an_argument_that_names_a_file_by_its_whole_path_is_added() {
    let scratch = Scratch::new();
    let program = scratch.program("server", "");
    let settings = scratch.write("settings.toml", "");
    let found = scratch.found(&[
        &program,
        Path::new("src/lib.rs"),
        &scratch.0,
        &scratch.path("missing"),
        &settings,
    ]);
    assert_eq!(found, [program, settings]);
}

#[test]
fn a_missing_program_is_still_named() {
    let scratch = Scratch::new();
    let missing = scratch.path("gone");
    assert_eq!(scratch.found(&[&missing]), [missing]);
}
