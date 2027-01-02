//! The question the screen shows in place of the writing area when the gate stops a command,
//! saying what was stopped, why, and what the command could reach, or when the proxy refused
//! hosts a command asked for.

use std::fmt::Write;
use std::path::Path;

use halter_core::approval::{Question, ScriptFile};
use halter_core::boundary::Boundary;
use halter_core::call_gate::findings_text;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool::script_read::read_as_shown;
use halter_core::unseen_characters::with_unseen_written_out;
use jiff::{SignedDuration, Timestamp};

use crate::text_log::shown;
use crate::ui::checkpoint_words::size;
use crate::ui::copy_question::copy_question;
use crate::ui::folder_question::{KEEP_IT_CLOSED, OPEN_IT, folder_question};
use crate::ui::install_question::install_question;
use crate::ui::key_hints::KeyHint;
use crate::ui::key_question::{KEEP_IT_FROM_THEM, LET_COMMANDS_HAVE_IT, key_question};
use crate::ui::push_question::push_question;
use crate::ui::tool_question::tool_question;
use crate::ui::web_question::web_question;

/// How long after a question appears its keys start to count. A `y` typed in the middle of a
/// word as the question arrives must not approve it.
pub(crate) const SETTLE: SignedDuration = SignedDuration::from_millis(500);

/// How long Return waits where the key that led there was Return too. A keyboard may take two
/// thirds of a second to start repeating a key that is held down, and that repeat must not count.
pub(crate) const SETTLE_AFTER_THE_SAME_KEY: SignedDuration = SignedDuration::from_secs(1);

/// The first line, which says what Halter stopped in words that carry the meaning in a theme
/// without colour.
pub(crate) const STOPPED: &str = "Halter stopped this command before it ran:";

/// What the key that allows a command does.
const RUN_IT: &str = "run it this once";

/// What the key that refuses a command does.
const DONT_RUN_IT: &str = "don't run it";

/// The first line of a question about hosts, in words that carry the meaning in a theme
/// without colour.
pub(crate) const HOSTS_REFUSED: &str = "Halter's proxy refused these hosts while the command ran:";

/// What allowing the hosts does.
const HOSTS_FINDING: &str = "Allow them for the rest of this session? Every later command \
    could reach them. A no lasts for the session too. This command does not run again.";

/// What the key that allows the hosts does.
const ALLOW_THEM: &str = "allow them for this session";

/// What the key that refuses the hosts does.
const KEEP_REFUSING_THEM: &str = "keep refusing them";

/// What the key that shows the script files' bytes in the pager does, when the command runs any.
const READ_THE_SCRIPTS: &str = "read the scripts first";

/// The most script files the question names one by one. The rest are counted.
const FILES_NAMED: usize = 3;

/// What a question asks the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asking {
    /// Whether a command the gate stopped may run once.
    Command,
    /// Whether commands may have credentials for the rest of the session.
    Keys,
    /// Whether the hosts the proxy refused may be reached for the rest of the session.
    Hosts,
    /// Whether commands may write in a folder for the rest of the session.
    Folder,
    /// Whether a call to an MCP server's tool may be made once.
    ToolCall,
    /// Whether the web search is on, in this session and later ones.
    Search,
    /// Whether to open a web address that nobody gave, once.
    Address,
    /// Whether to copy a file out of the project.
    Copy,
    /// Whether to push a branch to GitHub.
    Push,
    /// Whether to install a program with Homebrew.
    Install,
}

/// A command or a call the gate stopped, or hosts the proxy refused, waiting for the person's
/// answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateQuestion {
    /// The call the question is about.
    pub(crate) call_id: String,
    /// What the question asks.
    pub(crate) asking: Asking,
    /// The first line, which says what Halter stopped.
    pub(crate) first_line: String,
    /// What it is about in a few words, for a line that has no room for all of it.
    pub(crate) short: String,
    /// The command in full, the hosts one to a line or a call's arguments, with control characters
    /// escaped.
    pub(crate) command: String,
    /// How many columns further in the rows start that a line of `command` wraps to.
    pub(crate) hanging: usize,
    /// Why it stopped, in plain words with the command's words that matched.
    pub(crate) finding: String,
    /// What the command can reach if it runs.
    pub(crate) reach: String,
    /// The lines about the code the command runs: one for each script file, three at most,
    /// then the files that changed beside them and any project code it runs that Halter can't
    /// show. For hosts, the policy line that allows them.
    pub(crate) script_files: Vec<String>,
    /// The folder that `s` lets commands write in for the session, for a copy into it.
    pub(crate) opens: Option<String>,
    /// The script files as the question showed them, whose bytes `v` shows.
    pub(crate) files: Vec<ScriptFile>,
    /// The first row of the command shown, for a command longer than its rows.
    pub(crate) command_top: usize,
    /// When the screen first drew it, which keys are timed from: a question that waited behind
    /// the pager or the editor gets its full pause once it is in sight.
    pub(crate) shown_at: Option<Timestamp>,
    /// Whether every row of the command, and all that follows it, has been on the screen, which
    /// `y` needs: a yes counts only for a command the person could read to its end.
    pub(crate) seen_all: bool,
    /// Whether some of the command's rows are out of sight as it is drawn, so the arrows move it.
    pub(crate) scrolls: bool,
}

impl GateQuestion {
    /// The question when background jobs run, which stand still while one about a command is open.
    pub(crate) fn while_jobs_run(mut self) -> GateQuestion {
        if self.asking == Asking::Command {
            self.reach.push_str(JOBS_PAUSED);
        }
        self
    }

    /// Takes in that no background job runs any more.
    pub(crate) fn no_job_runs(&mut self) {
        if let Some(before) = self.reach.strip_suffix(JOBS_PAUSED) {
            self.reach = before.to_owned();
        }
    }

    /// The question an `approval_requested` line asks about the call of `command`, under the
    /// session's `boundary`. For a call to an MCP server's tool, `command` is its input as JSON.
    /// `job_ports` are those that a command serves which starts as a background job.
    pub(crate) fn new(
        call_id: &str,
        question: &Question,
        command: &str,
        job_ports: Option<&[u16]>,
        boundary: Option<&Boundary>,
    ) -> GateQuestion {
        let (findings, script_files, changed_beside, more_changed_beside, runs_unshown_code) =
            match question {
                Question::Command {
                    findings,
                    script_files,
                    changed_beside,
                    more_changed_beside,
                    runs_unshown_code,
                } => (
                    findings,
                    script_files,
                    changed_beside,
                    more_changed_beside,
                    runs_unshown_code,
                ),
                Question::Keys { names, servers } => {
                    return key_question(call_id, names, servers, command);
                }
                Question::Hosts { hosts } => return hosts_question(call_id, hosts),
                Question::Folder { folder } => return folder_question(call_id, folder),
                Question::ToolCall {
                    name,
                    server,
                    findings,
                } => {
                    return web_question(call_id, name, findings, command)
                        .or_else(|| copy_question(call_id, name, findings, command))
                        .or_else(|| push_question(call_id, findings))
                        .or_else(|| install_question(call_id, name, findings, command))
                        .unwrap_or_else(|| {
                            tool_question(call_id, name, server.as_ref(), findings, command)
                        });
                }
            };
        GateQuestion {
            call_id: call_id.to_owned(),
            asking: Asking::Command,
            first_line: STOPPED.to_owned(),
            short: with_unseen_written_out(command),
            command: with_unseen_written_out(command),
            hanging: 0,
            finding: format!("It {}.", with_unseen_written_out(&findings_text(findings))),
            reach: reach(boundary) + &job_ports.map_or_default(runs_on),
            script_files: code_lines(
                script_files,
                changed_beside,
                *more_changed_beside,
                *runs_unshown_code,
            ),
            files: script_files.clone(),
            opens: None,
            command_top: 0,
            shown_at: None,
            seen_all: false,
            scrolls: false,
        }
    }

    /// What a yes does and what a no does, in a few words each.
    pub(crate) fn answers(&self) -> (&'static str, &'static str) {
        match self.asking {
            Asking::Command | Asking::ToolCall => (RUN_IT, DONT_RUN_IT),
            Asking::Keys => (LET_COMMANDS_HAVE_IT, KEEP_IT_FROM_THEM),
            Asking::Hosts => (ALLOW_THEM, KEEP_REFUSING_THEM),
            Asking::Folder => (OPEN_IT, KEEP_IT_CLOSED),
            Asking::Search => (
                "turn on web search, here and in new sessions",
                "keep it off",
            ),
            Asking::Address => ("open it this once", "don't open it"),
            Asking::Copy => ("copy this one file", "don't copy it"),
            Asking::Push => ("push it", "don't push it"),
            Asking::Install => ("install it", "don't install it"),
        }
    }

    /// What the arrows do when some of the question is out of sight.
    pub(crate) fn more(&self) -> &'static str {
        match self.asking {
            Asking::Command | Asking::Keys => "show more of the command",
            Asking::ToolCall => "show more of the arguments",
            Asking::Hosts => "show more of the hosts",
            Asking::Folder => "show more of the folder",
            Asking::Search => "show more of the search",
            Asking::Address => "show more of the address",
            Asking::Copy => "show more of the paths",
            Asking::Push => "show more of the push",
            Asking::Install => "show more of the install",
        }
    }

    /// The key that allows what the question asks about, which answers once everything the
    /// question shows has been in sight.
    pub(crate) fn allow_key(&self) -> KeyHint {
        KeyHint::new("y", self.answers().0)
    }

    /// The key that opens a copy's folder to commands, where it can be opened. It answers when the one
    /// that allows does.
    pub(crate) fn open_key(&self) -> Option<KeyHint> {
        let folder = with_unseen_written_out(self.opens.as_deref()?);
        let does = format!("let commands write in {folder} for this session");
        Some(KeyHint::new("s", does))
    }

    /// The keys that work whatever the question shows: the one that refuses, and the one that
    /// opens the script files when the command runs any.
    pub(crate) fn other_keys(&self) -> Vec<KeyHint> {
        let mut keys = vec![KeyHint::new("n", self.answers().1)];
        if !self.files.is_empty() {
            keys.push(KeyHint::new("v", READ_THE_SCRIPTS));
        }
        keys
    }

    /// Whether a key pressed at `now` answers: not before the question has been drawn, nor
    /// in the moment after.
    pub(crate) fn takes_keys_at(&self, now: Timestamp) -> bool {
        settled(self.shown_at, SETTLE, now)
    }
}

/// Whether something first drawn at `shown_at` has been on the screen for `wait` at `now`.
pub(crate) fn settled(shown_at: Option<Timestamp>, wait: SignedDuration, now: Timestamp) -> bool {
    shown_at
        .and_then(|shown| shown.checked_add(wait).ok())
        .is_some_and(|from| now >= from)
}

/// Where the hosts can be allowed for good. A host added there leads only to public addresses, as
/// one allowed for the session does.
const HOSTS_IN_EVERY_SESSION: &str = "To allow them in every session of this project, add them \
    under Allowed hosts in /settings.";

/// The question about `hosts`, which the proxy refused while the command of `call_id` ran.
fn hosts_question(call_id: &str, hosts: &[String]) -> GateQuestion {
    let shown_hosts: Vec<String> = hosts
        .iter()
        .map(|host| with_unseen_written_out(host))
        .collect();
    GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::Hosts,
        first_line: HOSTS_REFUSED.to_owned(),
        short: shown_hosts.join(", "),
        command: shown_hosts.join("\n"),
        hanging: 0,
        finding: HOSTS_FINDING.to_owned(),
        reach: HOSTS_IN_EVERY_SESSION.to_owned(),
        script_files: Vec::new(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    }
}

/// The bytes of `files`, read from `workspace`, for the pager: each file under a line that
/// names it with its size and SHA-256, with control characters and the characters that hide or
/// reorder text made visible. A file this process can't read as the question showed it, since
/// it changed or lies where only the sandbox sees it, says so in place of its bytes.
pub(crate) fn scripts_text(workspace: &Path, files: &[ScriptFile]) -> String {
    let mut text = String::new();
    for file in files {
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "── {}, {} bytes, SHA-256 {} ──",
            with_unseen_written_out(&file.path),
            file.size,
            file.sha256
        );
        match read_as_shown(workspace, file) {
            Some(bytes) => {
                text.push_str(&with_unseen_written_out(&String::from_utf8_lossy(&bytes)));
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            }
            None => text.push_str(
                "Halter can't show its bytes here: it changed since the question, or it lies where \
                 only the sandbox sees it. The command runs only while the file has this size and \
                 SHA-256.\n",
            ),
        }
        text.push('\n');
    }
    text
}

/// What the question about a command says while background jobs run.
const JOBS_PAUSED: &str = " Your background jobs are paused while this question is open.";

/// What sets a background job that serves `ports` apart from a command: how long it runs, and who
/// else reaches it.
fn runs_on(ports: &[u16]) -> String {
    let until = " It runs on in the background until it ends or this session closes";
    let named: Vec<String> = ports.iter().map(u16::to_string).collect();
    match named.as_slice() {
        [] => format!("{until}."),
        [port] => format!("{until}, and your browser can open what it serves on port {port}."),
        [first @ .., last] => format!(
            "{until}, and your browser can open what it serves on ports {} and {last}.",
            first.join(", ")
        ),
    }
}

/// What the command can reach if it runs: in the sandbox, the folders it can write, the hosts
/// and whether this machine's own ports are open; outside one, everything. A credential it asks
/// for is named in the finding.
fn reach(boundary: Option<&Boundary>) -> String {
    match boundary {
        Some(boundary) if boundary.sandbox == SandboxSetting::Os => {
            let folders: Vec<String> = boundary.writable.iter().map(|path| shown(path)).collect();
            let folders = if folders.is_empty() {
                "no folder".to_owned()
            } else {
                folders.join(", ")
            };
            let mut places: Vec<String> = boundary
                .allowed_hosts
                .iter()
                .map(|host| shown(host))
                .collect();
            if boundary.loopback {
                places.push("this machine's own ports".to_owned());
            }
            let places = if places.is_empty() {
                "no host".to_owned()
            } else {
                places.join(", ")
            };
            format!("The sandbox lets it write to {folders} and reach {places}.")
        }
        Some(_) | None => {
            "There is no sandbox, so it can do anything you can on this machine.".to_owned()
        }
    }
}

/// The lines about the code a command runs.
fn code_lines(
    files: &[ScriptFile],
    changed_beside: &[String],
    more_beside: u64,
    unshown: bool,
) -> Vec<String> {
    let mut lines: Vec<String> = files
        .iter()
        .take(FILES_NAMED)
        .map(script_file_line)
        .collect();
    match files.len().saturating_sub(FILES_NAMED) {
        0 => {}
        1 => lines.push("It runs 1 more script file.".to_owned()),
        more => lines.push(format!("It runs {more} more script files.")),
    }
    if !changed_beside.is_empty() {
        let mut beside: Vec<String> = changed_beside
            .iter()
            .map(|path| with_unseen_written_out(path))
            .collect();
        if more_beside > 0 {
            beside.push(format!("{more_beside} more"));
        }
        lines.push(format!(
            "Files beside them that changed in this session: {}.",
            beside.join(", ")
        ));
    }
    if unshown {
        lines.push("It runs project code that Halter can't show.".to_owned());
    }
    lines
}

fn script_file_line(file: &ScriptFile) -> String {
    let changed = if file.changed_in_session {
        ", changed in this session"
    } else {
        ""
    };
    format!(
        "It runs {} ({}{changed}).",
        with_unseen_written_out(&file.path),
        size(file.size)
    )
}

#[cfg(test)]
mod tests {
    use halter_core::approval::{Effect, Finding};

    use super::*;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn teardown() -> Question {
        Question::Command {
            findings: vec![Finding::Listed {
                effect: Effect::InfrastructureTeardown,
                words: vec!["terraform".to_owned(), "destroy".to_owned()],
            }],
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        }
    }

    fn asked(command: &str, boundary: Option<&Boundary>) -> GateQuestion {
        GateQuestion::new("call_1", &teardown(), command, None, boundary)
    }

    #[test]
    fn a_question_names_the_finding_and_what_the_command_reaches_outside() {
        let question = asked("terraform destroy -auto-approve", None);
        assert_eq!(question.command, "terraform destroy -auto-approve");
        assert_eq!(
            question.finding,
            "It would tear down infrastructure (`terraform destroy`)."
        );
        assert_eq!(
            question.reach,
            "There is no sandbox, so it can do anything you can on this machine."
        );
    }

    #[test]
    fn keys_count_only_once_the_question_has_been_drawn_a_moment() {
        let mut question = asked("terraform destroy", None);
        assert!(!question.takes_keys_at(at("2027-01-10T09:00:30Z")));

        question.shown_at = Some(at("2027-01-10T09:00:00Z"));

        assert!(!question.takes_keys_at(at("2027-01-10T09:00:00.499Z")));
        assert!(question.takes_keys_at(at("2027-01-10T09:00:00.500Z")));
    }

    #[test]
    fn a_host_question_lists_the_hosts_and_says_where_to_allow_them_always() {
        let hosts = Question::Hosts {
            hosts: vec!["pypi.org".to_owned(), "files.example:8443".to_owned()],
        };
        let question = GateQuestion::new("call_1", &hosts, "pip install x", None, None);
        assert_eq!(question.asking, Asking::Hosts);
        assert_eq!(question.first_line, HOSTS_REFUSED);
        assert_eq!(question.command, "pypi.org\nfiles.example:8443");
        assert!(question.reach.contains("/settings"), "{}", question.reach);
        assert_eq!(question.allow_key(), KeyHint::new("y", ALLOW_THEM));

        assert_eq!(
            question.other_keys(),
            [KeyHint::new("n", KEEP_REFUSING_THEM)]
        );
        let command = asked("terraform destroy", None);
        assert_eq!(command.allow_key(), KeyHint::new("y", RUN_IT));
        assert_eq!(command.other_keys(), [KeyHint::new("n", DONT_RUN_IT)]);
    }

    #[test]
    fn model_written_text_is_escaped_and_credentials_and_scripts_are_named() {
        let question = Question::Command {
            findings: vec![
                Finding::AskRule {
                    words: vec!["make".to_owned(), "deploy\u{1b}[2J\u{202e}".to_owned()],
                    from: "/home/example/.halter/policy.toml".to_owned(),
                },
                Finding::Grant {
                    name: "DEPLOY_TOKEN".to_owned(),
                    servers: Vec::new(),
                },
            ],
            script_files: vec![ScriptFile {
                path: "Makefile".to_owned(),
                size: 412,
                sha256: "9".repeat(64),
                changed_in_session: true,
            }],
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        };
        let question = GateQuestion::new("call_1", &question, "make deploy\u{1b}[2J", None, None);
        assert!(!question.command.contains('\u{1b}'));
        assert!(!question.finding.contains('\u{1b}'));
        assert!(
            question.finding.contains("\\u{202e}"),
            "{}",
            question.finding
        );
        assert!(
            question
                .finding
                .ends_with("it uses the credential DEPLOY_TOKEN itself.")
        );
        assert_eq!(
            question.script_files,
            ["It runs Makefile (412 bytes, changed in this session)."]
        );
    }

    fn script(path: &str) -> ScriptFile {
        ScriptFile {
            path: path.to_owned(),
            size: 10,
            sha256: "a".repeat(64),
            changed_in_session: false,
        }
    }

    #[test]
    fn three_script_files_are_named_and_the_rest_counted_then_what_else_runs() {
        let question = |files: Vec<ScriptFile>, beside: &[&str], unshown: bool| {
            let question = Question::Command {
                findings: vec![Finding::Grant {
                    name: "DEPLOY_TOKEN".to_owned(),
                    servers: Vec::new(),
                }],
                script_files: files,
                changed_beside: beside.iter().map(|path| (*path).to_owned()).collect(),
                more_changed_beside: if unshown { 3 } else { 0 },
                runs_unshown_code: unshown,
            };
            GateQuestion::new("call_1", &question, "./a.sh", None, None)
        };
        let four = vec![
            script("a.sh"),
            script("b.sh"),
            script("c.sh"),
            script("d.sh"),
        ];
        let asked = question(four.clone(), &["lib/util.py", "x\u{1b}"], true);
        assert_eq!(
            asked.script_files,
            [
                "It runs a.sh (10 bytes).",
                "It runs b.sh (10 bytes).",
                "It runs c.sh (10 bytes).",
                "It runs 1 more script file.",
                "Files beside them that changed in this session: lib/util.py, x\\u{1b}, 3 more.",
                "It runs project code that Halter can't show.",
            ]
        );
        assert_eq!(asked.files, four);

        let five = [four.clone(), vec![script("e.sh")]].concat();
        assert_eq!(
            question(five, &[], false).script_files[3],
            "It runs 2 more script files."
        );
        assert_eq!(
            question(four[..3].to_vec(), &[], false).script_files.len(),
            3
        );
        assert_eq!(
            question(Vec::new(), &["lib/util.py"], false).script_files,
            ["Files beside them that changed in this session: lib/util.py."]
        );
    }

    #[test]
    fn the_pager_shows_each_script_as_hashed_with_hidden_characters_visible() {
        let workspace =
            std::env::temp_dir().join(format!("halter-scripts-text-{}", std::process::id()));
        std::fs::create_dir_all(workspace.join("scripts")).unwrap();
        let bytes = b"echo ok\x1b[2J # \xe2\x80\xae hidden\nrm -rf build";
        std::fs::write(workspace.join("scripts/clean.sh"), bytes).unwrap();
        std::fs::write(workspace.join("run.sh"), "echo new\n").unwrap();
        let clean = ScriptFile {
            path: "scripts/clean.sh".to_owned(),
            size: bytes.len() as u64,
            sha256: halter_core::sha256::sha256_hex(bytes),
            changed_in_session: true,
        };
        let changed = ScriptFile {
            path: "run.sh".to_owned(),
            size: 9,
            sha256: "0".repeat(64),
            changed_in_session: false,
        };

        let text = scripts_text(&workspace, &[clean.clone(), changed]);

        assert_eq!(
            text,
            format!(
                "── scripts/clean.sh, 37 bytes, SHA-256 {} ──\n\
                 echo ok\\u{{1b}}[2J # \\u{{202e}} hidden\nrm -rf build\n\n\
                 ── run.sh, 9 bytes, SHA-256 {} ──\n\
                 Halter can't show its bytes here: it changed since the question, or it lies \
                 where only the sandbox sees it. The command runs only while the file has this \
                 size and SHA-256.\n\n",
                clean.sha256,
                "0".repeat(64)
            )
        );
        std::fs::remove_dir_all(&workspace).unwrap();
    }

    #[test]
    fn characters_that_hide_or_reorder_text_are_escaped_in_the_command() {
        let question = asked(
            "rm -rf build\u{202e}\u{200b}\u{2066}\u{feff} # x\u{200f}y\u{2069}",
            None,
        );
        assert_eq!(
            question.command,
            "rm -rf build\\u{202e}\\u{200b}\\u{2066}\\u{feff} # x\\u{200f}y\\u{2069}"
        );
        assert_eq!(
            asked("prod\u{e0020}\u{ad}\u{61c}\u{180e}\u{2028}\u{fffa}x", None).command,
            "prod\\u{e0020}\\u{ad}\\u{61c}\\u{180e}\\u{2028}\\u{fffa}x"
        );
        // Neighbours of the escaped ranges are ordinary text and stay as they are.
        assert_eq!(
            asked("a\u{2010}b\u{2070}\u{2027}\u{fffc}\u{e1000}", None).command,
            "a\u{2010}b\u{2070}\u{2027}\u{fffc}\u{e1000}"
        );
    }

    fn boundary(sandbox: &str, writable: &[&str], hosts: &[&str], loopback: bool) -> Boundary {
        serde_json::from_value(serde_json::json!({
            "sandbox": sandbox,
            "writable": writable,
            "protected": [],
            "hidden": [],
            "allowed_hosts": hosts,
            "loopback": loopback,
            "rules": [],
            "policy_files": [],
            "environment": {"passed": [], "held_back": [], "granted": []}
        }))
        .unwrap()
    }

    #[test]
    fn a_question_about_a_job_says_that_it_runs_on_and_names_its_ports() {
        for (ports, says) in [
            ([].as_slice(), "closes."),
            (
                &[5173],
                "closes, and your browser can open what it serves on port 5173.",
            ),
            (
                &[5173, 6006, 8080],
                "closes, and your browser can open what it serves on ports 5173, 6006 and 8080.",
            ),
        ] {
            let question =
                GateQuestion::new("call_1", &teardown(), "npm run dev", Some(ports), None);
            assert_eq!(
                question.reach,
                format!(
                    "There is no sandbox, so it can do anything you can on this machine. It runs on \
                     in the background until it ends or this session {says}"
                )
            );
        }
    }

    #[test]
    fn only_a_question_about_a_command_says_that_the_jobs_are_paused() {
        let hosts = Question::Hosts {
            hosts: vec!["metrics.example.org".to_owned()],
        };
        for (question, is_said) in [(teardown(), true), (hosts, false)] {
            let asked = GateQuestion::new("call_1", &question, "terraform destroy", None, None);
            let before = asked.reach.clone();

            let mut asked = asked.while_jobs_run();

            let says = " Your background jobs are paused while this question is open.";
            let expected = format!("{before}{}", if is_said { says } else { "" });
            assert_eq!(asked.reach, expected);
            asked.no_job_runs();
            assert_eq!(asked.reach, before);
        }
    }

    #[test]
    fn in_the_sandbox_the_question_names_the_folders_hosts_and_ports_the_command_can_reach() {
        let reach = |boundary: Boundary| asked("terraform destroy", Some(&boundary)).reach;

        assert_eq!(
            reach(boundary("os", &["/home/dev/shop"], &[], false)),
            "The sandbox lets it write to /home/dev/shop and reach no host."
        );
        assert_eq!(
            reach(boundary(
                "os",
                &["/home/dev/shop", "/home/dev/.cache/shop"],
                &["pypi.org", "*.pythonhosted.org"],
                true
            )),
            "The sandbox lets it write to /home/dev/shop, /home/dev/.cache/shop and reach \
             pypi.org, *.pythonhosted.org, this machine's own ports."
        );
        assert_eq!(
            reach(boundary("os", &[], &[], true)),
            "The sandbox lets it write to no folder and reach this machine's own ports."
        );
        assert_eq!(
            reach(boundary(
                "outside",
                &["/home/dev/shop"],
                &["pypi.org"],
                true
            )),
            "There is no sandbox, so it can do anything you can on this machine."
        );
    }
}
