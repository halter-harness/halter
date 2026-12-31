//! The programs that build a project or run its tests.

use crate::command_walk::Call;
use crate::wrapper_command::program_name;

/// Programs that run a project's own files by rules of their own, so nobody can tell from the
/// command which files those are.
const RUNNERS: [&str; 40] = [
    "ant",
    "bazel",
    "bun",
    "bundle",
    "cargo",
    "cmake",
    "composer",
    "ctest",
    "dart",
    "deno",
    "docker",
    "dotnet",
    "flutter",
    "go",
    "gradle",
    "gradlew",
    "hatch",
    "jest",
    "just",
    "make",
    "meson",
    "mix",
    "mvn",
    "mvnw",
    "ninja",
    "nox",
    "npm",
    "npx",
    "nx",
    "pnpm",
    "poetry",
    "pre-commit",
    "pytest",
    "rake",
    "sbt",
    "swift",
    "task",
    "tox",
    "uv",
    "yarn",
];

/// The name of the program that `call` starts, or of the module that Python runs for it. Empty when
/// it can't be read.
pub(crate) fn started_program(call: &Call) -> &str {
    let mut words = call.words.iter().map(|word| word.as_deref().unwrap_or(""));
    let program = program_name(words.next().unwrap_or(""));
    match words.next() {
        Some("-m") if program.starts_with("python") => words.next().unwrap_or(""),
        _ => program,
    }
}

/// Whether the program of this name is one of them.
pub(crate) fn is_project_runner(program: &str) -> bool {
    RUNNERS.contains(&program)
}

/// Programs that run tests, by the names that stand in a command whatever starts them.
pub(crate) const TEST_PROGRAMS: [&str; 5] = ["pytest", "py.test", "jest", "jest.js", "vitest"];

/// Programs that start the program named after them, beside Python itself.
pub(crate) const LAUNCHERS: [&str; 14] = [
    "bunx", "coverage", "hatch", "node", "npx", "pdm", "pipenv", "pnpm", "poetry", "rye", "uv",
    "uvx", "xvfb-run", "yarn",
];

/// Words that make a package manager fetch the program named after them, not run it.
pub(crate) const FETCHING_WORDS: [&str; 5] = ["add", "i", "install", "pip", "remove"];

/// How a call runs tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TestRun {
    /// It is a test program, so its summary and its exit code say the same.
    Direct,
    /// It is a build tool that may run tests and other things besides, which can fail when all the
    /// tests passed.
    ByAProject,
}

/// How `call` runs tests, or none when it can't run any.
pub(crate) fn test_run(call: &Call) -> Option<TestRun> {
    let program = started_program(call);
    if TEST_PROGRAMS.contains(&program) {
        return Some(TestRun::Direct);
    }
    let mut words = call.words.iter().skip(1).flatten();
    // `+nightly` picks the toolchain of Cargo.
    let verb = words.clone().find(|word| !word.starts_with(['-', '+']));
    let verb = verb.map_or("", String::as_str);
    let starts_another = LAUNCHERS.contains(&program) || program.starts_with("python");
    match (program, verb) {
        ("cargo", "test" | "t") | ("go", "test") => Some(TestRun::Direct),
        ("cargo", "nextest" | "llvm-cov" | "tarpaulin" | "xtask") => Some(TestRun::ByAProject),
        ("cargo" | "go", _) => None,
        ("docker", verb) if !["compose", "exec", "run"].contains(&verb) => None,
        ("docker", _) if words.clone().any(|word| word == "logs") => None,
        (_, verb) if FETCHING_WORDS.contains(&verb) => None,
        _ if starts_another && words.any(|word| TEST_PROGRAMS.contains(&program_name(word))) => {
            Some(TestRun::Direct)
        }
        _ => is_project_runner(program).then_some(TestRun::ByAProject),
    }
}
