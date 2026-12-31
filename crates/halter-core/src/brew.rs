//! The tool that installs one program with Homebrew, once the user said yes.
//!
//! An install writes outside the project and reaches the network, so it can't run where commands do.
//! Halter starts Homebrew itself, in one form that the model can put nothing but a name into, and
//! behind the thin wall where Homebrew works there. On a Mac it doesn't: it puts what a package runs
//! in a sandbox of its own, and macOS starts none inside another.

use std::ffi::{OsStr, OsString};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use crate::clock::Clock;
use crate::sandbox::changeable_link::links_on_the_way;
use crate::sandbox::file_rules::resolved;
use crate::sandbox::thin_wall::ThinWall;
use crate::tool::ToolSpec;
use crate::tool_word::ToolWord;

/// The name the model calls the tool by.
pub const BREW_INSTALL: &str = "brew_install";

/// How long an install may take. A few packages are built on the machine.
const CALL_LIMIT: Duration = Duration::from_mins(30);

/// How long Homebrew may take to say what it would install.
pub(crate) const PLAN_LIMIT: Duration = Duration::from_mins(2);

/// The most rows of a plan that a person is asked to read.
const MOST_ROWS: usize = 400;

/// Where Homebrew keeps files in the user's home folder that change what it does: code that it has
/// compiled, and settings. The first is for Linux, the second for a Mac.
const IN_HOME: [&str; 3] = [".cache/Homebrew", "Library/Caches/Homebrew", ".homebrew"];

/// Where Homebrew's own installer puts it.
pub const USUAL_PLACE: &str = if cfg!(target_os = "linux") {
    "/home/linuxbrew/.linuxbrew/bin/brew"
} else if cfg!(target_arch = "aarch64") {
    "/opt/homebrew/bin/brew"
} else {
    "/usr/local/bin/brew"
};

/// Where Homebrew's sandbox lets the programs of a package write on a Mac, beside Homebrew's own
/// folders.
const OPEN_TO_PACKAGES: [&str; 3] = ["/private/tmp", "/private/var/tmp", "/private/var/folders"];

/// As `OPEN_TO_PACKAGES`, in the user's home folder.
const OPEN_IN_HOME: [&str; 3] = [
    "Library/Caches",
    "Library/Developer",
    "Library/Logs/Homebrew",
];

/// Has Homebrew change nothing but what it was asked for: no update of itself, no newer version of what
/// is there, no clean-up. It asks nothing either, since nobody could answer.
const SETTINGS: [(&str, &str); 6] = [
    ("HOMEBREW_NO_AUTO_UPDATE", "1"),
    ("HOMEBREW_NO_INSTALL_UPGRADE", "1"),
    ("HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK", "1"),
    ("HOMEBREW_NO_INSTALL_CLEANUP", "1"),
    ("HOMEBREW_NO_ASK", "1"),
    ("HOMEBREW_NO_ENV_HINTS", "1"),
];

/// The user's variables that Homebrew gets: who they are and how to reach the network. It still reads
/// the settings that they keep in Homebrew's own files.
const PASSED_ON: [&str; 12] = [
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

/// The result of a call in a session where nobody can be asked about it.
pub(crate) const REFUSED_NOBODY_TO_ASK: &str = "Halter refused this call: only the user can say \
    yes to an install, and nobody answers questions in this session. Nothing was installed. Go on \
    without the program, or tell the user what you need.";

/// An install as the model asks for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrewInput {
    /// The package's name in Homebrew's main list, such as `ripgrep`.
    pub formula: String,
}

impl BrewInput {
    /// What `input` asks for, or what is wrong with it.
    pub fn read(input: &Value) -> Result<BrewInput, String> {
        let asked = BrewInput::deserialize(input).map_err(|error| error.to_string())?;
        let name = &asked.formula;
        let is_of_a_name = |byte: u8| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"@+._-".contains(&byte)
        };
        let is_a_name = name.len() <= 100
            && name.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
            && name.bytes().all(is_of_a_name)
            // Homebrew would read a file of that name.
            && Path::new(name).extension().is_none_or(|ending| ending != "rb");
        if is_a_name {
            Ok(asked)
        } else {
            Err(format!(
                "`formula` is {name:?}, and it has to be the plain name of one package in Homebrew's \
                 main list, such as ripgrep"
            ))
        }
    }

    /// The name that leads to the main list alone, whatever other lists the user added.
    fn in_the_main_list(&self) -> String {
        format!("homebrew/core/{}", self.formula)
    }
}

/// What the model is told of the tool.
pub(crate) fn tool_spec() -> ToolSpec {
    let mut input_schema = json!({
        "type": "object",
        "properties": {
            "formula": {
                "type": "string",
                "description": "The name of one formula in Homebrew's main list, such as ripgrep."
            }
        },
        "required": ["formula"],
        "additionalProperties": false
    });
    // A request's hash covers the bytes of the specs, so their fields have one order.
    input_schema.sort_all_objects();
    ToolSpec {
        name: BREW_INSTALL.to_owned(),
        description: "Install one program on the user's machine with Homebrew. `brew install` in the \
            shell fails, since commands can't write outside the project. Use this when the task needs \
            a program that is missing. The user is asked first. It installs what the program needs \
            too, and upgrades nothing that is there."
            .to_owned(),
        input_schema,
    }
}

/// The most bytes of what Homebrew prints that are held in memory.
const MOST_HELD: usize = 1024 * 1024;

/// The most characters of a failed plan that the model reads.
const LONGEST_FAILURE: usize = 4000;

/// A Homebrew on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Homebrew {
    program: PathBuf,
    folders: Vec<PathBuf>,
    home: PathBuf,
}

impl Homebrew {
    /// The Homebrew whose program is called `program`, which is `bin/brew` in the folder that it
    /// installs in and whose user has the home folder `home`, or none when there is none.
    pub fn at(program: &Path, home: &Path) -> Option<Homebrew> {
        let around = |file: &Path| file.parent().and_then(Path::parent).map(Path::to_owned);
        // It finds its folder by the name it is started with, so a link at the end is kept.
        let prefix = around(program)?.canonicalize().ok()?;
        let program = prefix.join("bin/brew");
        let file = program.canonicalize().ok()?;
        let mut folders = vec![prefix, around(&file)?];
        folders.extend(IN_HOME.iter().map(|name| resolved(&home.join(name))));
        file.is_file().then(|| Homebrew {
            program,
            folders,
            home: resolved(home),
        })
    }

    /// Whether Homebrew's own sandbox on a Mac may let a package that is installed change what is at
    /// `place` or lead the way to it elsewhere.
    pub fn may_let_packages_change(&self, place: &Path) -> bool {
        let in_home = OPEN_IN_HOME.iter().map(|name| self.home.join(name));
        let elsewhere = OPEN_TO_PACKAGES.iter().map(PathBuf::from);
        let open: Vec<PathBuf> = in_home
            .chain(elsewhere)
            .chain(self.folders.iter().cloned())
            .collect();
        let real = resolved(place);
        let ways = links_on_the_way(place).into_iter().chain([real]);
        ways.into_iter()
            .any(|way| open.iter().any(|open| is_one_inside_the_other(open, &way)))
    }

    /// The folder that it installs in, the one of its own code and those in the user's home. Who can write
    /// in one of them can change what it does.
    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }
}

/// Homebrew as a session starts it.
#[derive(Debug)]
pub struct Brew<C> {
    homebrew: Homebrew,
    wall: Option<ThinWall>,
    environment: Vec<(OsString, OsString)>,
    clock: C,
}

/// What a run of Homebrew printed.
#[derive(Debug, Default)]
struct Printed {
    /// The end of it, or all.
    held: Vec<u8>,
    is_cut: bool,
}

impl Printed {
    fn push(&mut self, bytes: &[u8]) {
        self.held.extend_from_slice(bytes);
        if self.held.len() > MOST_HELD {
            self.held.drain(..self.held.len() - MOST_HELD / 2);
            self.is_cut = true;
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.held).trim().to_owned()
    }
}

/// How a run of Homebrew ended.
enum Ran {
    Ended { is_success: bool, printed: Printed },
    NotStarted(String),
    Stopped(&'static str),
}

impl<C: Clock + Debug + 'static> Brew<C> {
    /// The one that starts `homebrew` with what it needs of the variables `current`, behind `wall`. On a
    /// Mac there is none, and Homebrew's own sandbox keeps packages from changing Halter's folders.
    pub fn new(
        homebrew: Homebrew,
        wall: Option<ThinWall>,
        current: &[(OsString, OsString)],
        clock: C,
    ) -> Brew<C> {
        let passed_on = current
            .iter()
            .filter(|(name, _)| PASSED_ON.iter().any(|passed| OsStr::new(passed) == name));
        let settings = SETTINGS
            .iter()
            .chain(&[("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")]);
        let settings = settings.map(|(name, value)| (OsString::from(name), OsString::from(value)));
        Brew {
            homebrew,
            wall,
            environment: passed_on.cloned().chain(settings).collect(),
            clock,
        }
    }

    /// The tool for a session that installs with this Homebrew.
    pub fn tool(self) -> AddedTool {
        AddedTool {
            spec: tool_spec(),
            server: None,
            own: Some(OwnTool::BrewInstall),
            word: ToolWord::Ask,
            writes_workspace: false,
            limit: CALL_LIMIT,
            runner: ToolRunner::Install(Arc::new(self)),
        }
    }

    /// Runs `brew install` with `more` for what is `asked`, until it ends, `limit` has passed or `stop`
    /// has resolved. Everything it started ends with it.
    async fn install(
        &self,
        more: &[&str],
        asked: &BrewInput,
        limit: Duration,
        stop: StopCall<'_>,
    ) -> Ran {
        let program = &self.homebrew.program;
        let command = match &self.wall {
            Some(wall) => wall.command(program),
            None => std::process::Command::new(program),
        };
        let mut command = tokio::process::Command::from(command);
        command
            .args(["install", "--formula"])
            .args(more)
            .arg(asked.in_the_main_list())
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            // The project could hold a file that a program picks up from where it starts.
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        tokio::select! {
            biased;
            ran = printed_by(command) => ran,
            () = stop => Ran::Stopped("The user stopped this call."),
            () = self.clock.sleep(limit) => Ran::Stopped("Homebrew took too long."),
        }
    }
}

/// The process group of a Homebrew that runs. All of it is killed when this is dropped.
struct EndsWithTheCall(u32);

impl Drop for EndsWithTheCall {
    fn drop(&mut self) {
        if let Ok(group) = i32::try_from(self.0) {
            // It fails only when nothing is left in the group.
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
        }
    }
}

/// Runs `command`, which leads a process group, to its end and holds what it prints.
async fn printed_by(mut command: tokio::process::Command) -> Ran {
    let not_started = |error| Ran::NotStarted(format!("Homebrew could not be started: {error}."));
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return not_started(error),
    };
    let mut group = child.id().map(EndsWithTheCall);
    let (mut output, mut errors) = (child.stdout.take(), child.stderr.take());
    let (mut from_output, mut from_errors) = ([0; 8192], [0; 8192]);
    let mut printed = Printed::default();
    while output.is_some() || errors.is_some() {
        tokio::select! {
            read = read_some(&mut output, &mut from_output) => printed.push(&from_output[..read]),
            read = read_some(&mut errors, &mut from_errors) => printed.push(&from_errors[..read]),
        }
    }
    let ended = child.wait().await;
    // Its number may belong to somebody else from now on.
    if let Some(group) = group.take() {
        std::mem::forget(group);
    }
    match ended {
        Ok(status) => Ran::Ended {
            is_success: status.success(),
            printed,
        },
        Err(error) => not_started(error),
    }
}

/// Reads the next bytes of `pipe` into `space` and says how many. A pipe at its end is taken away,
/// and one that is gone never has any.
async fn read_some(pipe: &mut Option<impl AsyncRead + Unpin>, space: &mut [u8]) -> usize {
    let Some(open) = pipe else {
        return std::future::pending().await;
    };
    // A pipe that can't be read any more has nothing left to say.
    let read = open.read(space).await.unwrap_or(0);
    if read == 0 {
        *pipe = None;
    }
    read
}

/// Installs programs, after saying what an install would bring.
///
/// The session relies on this:
/// - A plan changes nothing but Homebrew's own notes of what there is.
/// - A plan ends within its limit, and dropping its future ends it.
pub trait PlanInstall: RunTool {
    /// What an install of what is `asked` would bring, in Homebrew's words, one package to a row, or why
    /// there is nothing to ask about, as a sentence for the model.
    fn plan<'a>(&'a self, asked: &'a BrewInput, limit: Duration) -> Planning<'a>;

    /// The folders of the program that installs. Nobody but the user may write in them.
    fn folders(&self) -> &[PathBuf];
}

/// A plan under way.
pub type Planning<'a> =
    std::pin::Pin<Box<dyn Future<Output = Result<Vec<String>, String>> + Send + 'a>>;

impl<C: Clock + Debug + 'static> PlanInstall for Brew<C> {
    fn folders(&self) -> &[PathBuf] {
        self.homebrew.folders()
    }

    fn plan<'a>(&'a self, asked: &'a BrewInput, limit: Duration) -> Planning<'a> {
        Box::pin(async move {
            let never = Box::pin(std::future::pending());
            match self.install(&["--dry-run"], asked, limit, never).await {
                Ran::Ended {
                    is_success: true,
                    printed,
                } if !printed.is_cut => read_plan(&printed.text()),
                Ran::Ended { printed, .. } => Err(format!(
                    "Nothing was installed. Homebrew gave no plan for it:\n{}",
                    its_end(&printed.text())
                )),
                Ran::NotStarted(why) => Err(why),
                Ran::Stopped(why) => Err(format!("Nothing was installed. {why}")),
            }
        })
    }
}

impl<C: Clock + Debug + 'static> RunTool for Brew<C> {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let ending = match BrewInput::read(input) {
                Err(why) => CallEnding::NotSent { why },
                Ok(asked) => match self.install(&[], &asked, limit, stop).await {
                    Ran::Ended {
                        is_success,
                        printed,
                    } => CallEnding::Answered {
                        text: printed.text(),
                        is_error: !is_success,
                    },
                    Ran::NotStarted(why) => CallEnding::NotSent { why },
                    Ran::Stopped(why) => CallEnding::NoAnswer {
                        why: format!("{why} Part of it may be installed."),
                    },
                },
            };
            ToolAnswer {
                ending,
                files: Vec::new(),
                // What Homebrew prints holds words from the package.
                outside_text: true,
                addresses: Vec::new(),
                network: None,
            }
        })
    }
}

/// Whether one of the two places lies in the other or is it.
fn is_one_inside_the_other(one: &Path, other: &Path) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

/// The end of `printed`, where Homebrew says what went wrong.
fn its_end(printed: &str) -> &str {
    let cut = printed.char_indices().rev().nth(LONGEST_FAILURE - 1);
    cut.map_or(printed, |(at, _)| &printed[at..])
}

/// The rows of the plan that Homebrew `printed`, or why there is nothing to ask about.
fn read_plan(printed: &str) -> Result<Vec<String>, String> {
    let mut rows = Vec::new();
    let mut is_in_the_plan = false;
    for line in printed.lines() {
        if let Some(heading) = line.strip_prefix("==> ") {
            is_in_the_plan = heading.starts_with("Would ") || heading.contains("from source");
            if heading.starts_with("Would upgrade") {
                return Err(format!(
                    "Nothing was installed: Homebrew would also change programs that are there. Tell the \
                     user, who can run it themselves.\n{}",
                    its_end(printed)
                ));
            }
        }
        if is_in_the_plan && !line.trim().is_empty() {
            rows.push(line.trim().trim_start_matches("==> ").to_owned());
        }
    }
    if rows.is_empty() {
        return Err(format!(
            "Nothing was installed. Homebrew has nothing to do:\n{}",
            its_end(printed)
        ));
    }
    if rows.len() > MOST_ROWS {
        return Err(
            "Nothing was installed: it would bring more than a person can check. Tell the user, \
                    who can run it themselves."
                .to_owned(),
        );
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_install_names_one_package_of_the_main_list() {
        let read = |name: &str| BrewInput::read(&json!({ "formula": name }));
        for name in ["ripgrep", "python@3.13", "gtk+3", "7zip", "a_b-c"] {
            let asked = read(name).unwrap();
            assert_eq!(asked.in_the_main_list(), format!("homebrew/core/{name}"));
        }
        for name in [
            "",
            "-v",
            "--cask",
            "a b",
            "sam/tools/ripgrep",
            "../ripgrep",
            "./x.rb",
            "x.rb",
            "https://files.example/x",
            "Ripgrep",
            "rip\ngrep",
        ] {
            assert!(read(name).is_err(), "{name:?}");
        }
        let two = json!({"formula": "ripgrep", "options": "--HEAD"});
        assert!(BrewInput::read(&two).is_err());
    }

    #[test]
    fn a_package_may_change_only_what_homebrews_sandbox_opens_on_a_mac() {
        let homebrew = Homebrew {
            program: "/opt/homebrew/bin/brew".into(),
            folders: vec!["/opt/homebrew".into()],
            home: "/Users/sam".into(),
        };
        for (place, may) in [
            ("/Users/sam/.halter", false),
            ("/Users/sam/work/policy.toml", false),
            ("/opt/homebrew/var/halter", true),
            ("/opt", true),
            ("/private/tmp/halter", true),
            ("/private/var/folders/ab/cd/T/sessions", true),
            ("/Users/sam/Library/Caches/halter", true),
            ("/Users/sam/Library/Application Support/halter", false),
        ] {
            let place = Path::new(place);
            assert_eq!(homebrew.may_let_packages_change(place), may, "{place:?}");
        }
    }

    #[test]
    fn a_package_may_change_what_a_link_in_its_reach_leads_to() {
        let folder = std::env::temp_dir().join(format!("halter-brew-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let folder = {
            std::fs::create_dir_all(folder.join("prefix")).unwrap();
            std::fs::create_dir_all(folder.join("home/.halter")).unwrap();
            folder.canonicalize().unwrap()
        };
        let link = folder.join("prefix/halter");
        std::os::unix::fs::symlink(folder.join("home/.halter"), &link).unwrap();
        let homebrew = Homebrew {
            program: folder.join("prefix/bin/brew"),
            folders: vec![folder.join("prefix")],
            home: folder.join("home"),
        };
        // A Mac's temporary folder is itself open to packages.
        if cfg!(target_os = "linux") {
            assert!(!homebrew.may_let_packages_change(&folder.join("home/.halter")));
        }
        assert!(homebrew.may_let_packages_change(&link));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_plan_is_what_homebrew_says_it_would_install() {
        let printed = "==> Fetching downloads for: ripgrep\n✔︎ Bottle Manifest\n\
            ==> Would install 1 formula:\nripgrep 15.1.0 (2MB)\n\
            ==> Would install 1 dependency for ripgrep:\npcre2 10.47\n\n\
            ==> Caveats\nSet a variable.\n";
        assert_eq!(
            read_plan(printed).unwrap(),
            [
                "Would install 1 formula:",
                "ripgrep 15.1.0 (2MB)",
                "Would install 1 dependency for ripgrep:",
                "pcre2 10.47"
            ]
        );
    }

    #[test]
    fn a_plan_that_changes_what_is_there_or_brings_nothing_is_not_asked_about() {
        let upgrades = "==> Would install 1 formula:\nx 1\n==> Would upgrade 1 dependency for x:\n\
            y 1 -> 2\n";
        let why = read_plan(upgrades).unwrap_err();
        assert!(why.contains("change programs that are there"), "{why}");
        let nothing = "Warning: x 1 is already installed and up-to-date.";
        let why = read_plan(nothing).unwrap_err();
        assert!(
            why.contains("nothing to do") && why.contains("already installed"),
            "{why}"
        );
    }

    #[test]
    fn what_is_printed_without_end_is_held_by_its_last_part() {
        let mut printed = Printed::default();
        for _ in 0..3 {
            printed.push(&vec![b'a'; MOST_HELD / 2]);
        }
        printed.push(b"the end");
        assert!(printed.is_cut && printed.held.len() <= MOST_HELD);
        assert!(printed.text().ends_with("athe end"));
        assert_eq!(its_end(&printed.text()).len(), LONGEST_FAILURE);
        assert_eq!(its_end("short"), "short");
    }

    #[test]
    fn a_plan_that_is_too_long_to_read_is_not_asked_about() {
        let plan = |packages: usize| {
            format!(
                "==> Would install dependencies for x:\n{}",
                "lib 1\n".repeat(packages)
            )
        };
        assert_eq!(read_plan(&plan(MOST_ROWS - 1)).unwrap().len(), MOST_ROWS);
        let why = read_plan(&plan(MOST_ROWS)).unwrap_err();
        assert!(why.contains("more than a person can check"), "{why}");
    }
}
