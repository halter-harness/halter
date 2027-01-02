//! The system prompt, compiled into the binary so every session a build starts in the same
//! sandbox setting, on the same platform, gets the same text.

use crate::manifest::{Credit, PromptCopy, PromptFacts};
use crate::sandbox::file_rules::WorkspaceAccess;
use crate::sandbox_setting::SandboxSetting;
use crate::sha256::sha256_hex;

/// The prompt's text. It names no folder, date or machine, so it is the same for every session.
const TEXT: &str = include_str!("prompt/system.md");

/// What the base text says of the tools, up to the paragraph after it.
const TWO_TOOLS: &str = "You have two tools.";

/// What it says in a session that has an explorer.
const THREE_TOOLS: &str = "You have three tools.";

/// The end of what the base text says of the tools.
const LAST_TOOL: &str = "or creates a new file.\n";

/// What follows it in a session that has an explorer. A session that is given one after its start
/// has it at the end of its prompt.
pub(crate) const EXPLORE_TEXT: &str = include_str!("prompt/explore.md");

/// The paragraph the prompt gains in the `os` setting, which says what the sandbox stops and
/// what to do when it does. The `outside` setting adds nothing, so its prompt stays the same
/// byte for byte as before the sandbox existed and earlier measurements still compare.
const SANDBOX_TEXT: &str = include_str!("prompt/sandbox.md");

/// The line the paragraph gains on macOS, where the sandbox closes the machine's own ports.
/// On Linux a command has a loopback of its own, so there is nothing to say.
const SANDBOX_MACOS_TEXT: &str = include_str!("prompt/sandbox-macos.md");

/// The paragraph the prompt gains when commits and pull requests credit Halter. The address is that
/// of the bot of Halter's own GitHub App, by which GitHub shows it as a co-author.
const CREDIT_TEXT: &str = include_str!("prompt/credit.md");

/// The line the paragraph gains when commands can get credentials of the user themselves. `{names}`
/// is filled in with their names, joined by ", ".
pub(crate) const GRANTS_TEXT: &str = include_str!("prompt/grants.md");

/// The lines the paragraph gains when commands can get stand-ins for credentials. `{names}` is as in
/// `GRANTS_TEXT`.
pub(crate) const STAND_INS_TEXT: &str = include_str!("prompt/stand-ins.md");

/// The paragraph the prompt gains when the session has the job tool.
const JOBS_TEXT: &str = include_str!("prompt/jobs.md");

/// The lines that paragraph gains on macOS, where a command is told of the ports as it starts.
const JOBS_MACOS_TEXT: &str = include_str!("prompt/jobs-macos.md");

/// The paragraph the prompt gains when the session has tools beyond those the texts before it name.
pub(crate) const ADDED_TOOLS_TEXT: &str = include_str!("prompt/added-tools.md");

/// The paragraph in place of the sandbox paragraph when nothing in the workspace can be
/// changed. It says so first and leaves out the project's folder from where commands write.
pub(crate) const SANDBOX_READ_ONLY_TEXT: &str = include_str!("prompt/sandbox-read-only.md");

/// What the prompt gains on one platform.
#[derive(Debug, Clone, Copy)]
struct PlatformLines {
    /// After the sandbox paragraph.
    sandbox: &'static str,
    /// After the paragraph about the job tool.
    jobs: &'static str,
}

const MACOS_LINES: PlatformLines = PlatformLines {
    sandbox: SANDBOX_MACOS_TEXT,
    jobs: JOBS_MACOS_TEXT,
};

const LINUX_LINES: PlatformLines = PlatformLines {
    sandbox: "",
    jobs: "",
};

/// The lines for the platform this build runs on.
const PLATFORM_LINES: PlatformLines = if cfg!(target_os = "macos") {
    MACOS_LINES
} else {
    LINUX_LINES
};

/// Raised with every change to the base text. A test pins the hash of each version, so the base
/// text cannot change without it. The sandbox paragraph is pinned by its own hashes rather than
/// a version: a session's text is told apart by the version with the sandbox setting and
/// platform line 0 records, and exactly by the hash.
const VERSION: u32 = 2;

/// The system prompt for a session in `sandbox`, which in the `os` setting also tells the model
/// `facts`, with its version and hash, as line 0 stores it. The version is the base text's:
/// the hash tells the settings apart.
pub(crate) fn system_prompt(sandbox: SandboxSetting, facts: &PromptFacts) -> PromptCopy {
    let text = match sandbox {
        SandboxSetting::Os => sandbox_prompt(PLATFORM_LINES, facts),
        SandboxSetting::Outside => TEXT.to_owned(),
    };
    PromptCopy {
        version: VERSION,
        sha256: sha256_hex(text.as_bytes()),
        text,
    }
}

/// The system prompt for a helper with `instructions` in `sandbox`: these, and in the `os` setting
/// what a session is told of the sandbox and `facts` too.
pub(crate) fn helper_prompt(
    instructions: &str,
    sandbox: SandboxSetting,
    facts: &PromptFacts,
) -> PromptCopy {
    let about_sandbox = match sandbox {
        SandboxSetting::Os => format!("\n{}", sandbox_words(PLATFORM_LINES, facts)),
        SandboxSetting::Outside => String::new(),
    };
    let text = format!("{}\n{about_sandbox}", instructions.trim_end());
    PromptCopy {
        version: VERSION,
        sha256: sha256_hex(text.as_bytes()),
        text,
    }
}

/// The prompt in the `os` setting: the base text and what it says of the sandbox.
fn sandbox_prompt(platform: PlatformLines, facts: &PromptFacts) -> String {
    let words = sandbox_words(platform, facts);
    if facts.has_explorer {
        let named = TEXT
            .replace(TWO_TOOLS, THREE_TOOLS)
            .replace(LAST_TOOL, &format!("{LAST_TOOL}{EXPLORE_TEXT}"));
        return format!("{named}{words}");
    }
    format!("{TEXT}{words}")
}

/// What the prompt in the `os` setting says beyond the base text: the sandbox paragraph for a
/// writable or a read-only workspace, the `platform`'s line, the paragraph about crediting Halter
/// where a commit can be made and the user left it on, the lines that name the credentials when
/// there are any, the paragraph about the job tool with the platform's lines when the session has it,
/// and the paragraph about added tools when there are any.
fn sandbox_words(platform: PlatformLines, facts: &PromptFacts) -> String {
    let paragraph = match facts.workspace_access {
        WorkspaceAccess::Writable => SANDBOX_TEXT,
        WorkspaceAccess::ReadOnly => SANDBOX_READ_ONLY_TEXT,
    };
    let credit = match (facts.workspace_access, facts.credit) {
        (WorkspaceAccess::Writable, Credit::Halter) => CREDIT_TEXT,
        (WorkspaceAccess::Writable, Credit::Nobody) | (WorkspaceAccess::ReadOnly, _) => "",
    };
    let naming = |text: &str, names: &[String]| {
        if names.is_empty() {
            String::new()
        } else {
            text.replace("{names}", &names.join(", "))
        }
    };
    let stand_ins = naming(STAND_INS_TEXT, &facts.stood_in_for);
    let grants_line = naming(GRANTS_TEXT, &facts.handed_over);
    let added_tools = if facts.has_added_tools {
        ADDED_TOOLS_TEXT
    } else {
        ""
    };
    let (jobs, platform_jobs) = if facts.has_job_tool {
        (JOBS_TEXT, platform.jobs)
    } else {
        ("", "")
    };
    let platform_line = platform.sandbox;
    format!(
        "{paragraph}{platform_line}{credit}{stand_ins}{grants_line}{jobs}{platform_jobs}{added_tools}"
    )
}

#[cfg(test)]
mod tests {
    use crate::title_request::{TITLE_INSTRUCTIONS, TITLE_LIST_LINE};
    use std::collections::{BTreeMap, BTreeSet};

    use jiff::Timestamp;

    use super::*;
    use crate::active_path::active_path;
    use crate::added_tool::{
        ANSWERED_WITH_NO_TEXT, CUT_OFF_BY_A_STOP, MAY_HAVE_BEEN_DONE, REFUSED_HOLDS_A_CREDENTIAL,
        REFUSED_NOT_SET_UP, SAFE_TO_REPEAT,
    };
    use crate::approval::{Effect, Finding, UnreadableReason};
    use crate::attached_files::{Attached, with_attached};
    use crate::call_gate::{
        CALL_REFUSED_BY_A_STOP, CALL_REFUSED_BY_THE_USER, CALL_REFUSED_WITH_NOBODY_TO_ASK,
        FINDING_PHRASES, REFUSED_BY_A_STOP, REFUSED_BY_RULE, REFUSED_BY_THE_REVIEWER,
        REFUSED_BY_THE_USER, REFUSED_LOSS_NOT_SHOWN, REFUSED_OTHER_SERVER, REFUSED_SCRIPT_CHANGED,
        REFUSED_SCRIPT_NOT_SHOWN, REFUSED_SCRIPTS_UNREAD, REFUSED_SERVER_UNSEEN,
        REFUSED_UNKNOWN_GRANT, REFUSED_WITH_NO_SERVER, REFUSED_WITH_NOBODY_TO_ASK, step_text,
    };
    use crate::called_skill::with_skill;
    use crate::digest::{DigestNotes, SavedResult, ToDigest, digest};
    use crate::earlier_no::REFUSED_BEFORE;
    use crate::event::Line;
    use crate::finish_check::FINISH_CHECK_TEXT;
    use crate::first_key_use::REFUSED_KEY;
    use crate::handover_notes::{KEEP_REQUEST, NOTES_REQUEST};
    use crate::job_texts::{
        CANNOT_BE_PAUSED_TEXT, ENDED_CUT_OFF_TEXT, ENDED_LINE, ENDED_OUTPUT_TEXT,
        MOVED_BEFORE_TEXT, MOVED_LINE, MOVED_REASON, NO_LIMIT_LINE, NOT_PAUSED_TEXT,
        OUTPUT_FROM_BEFORE_LINE, PAUSED_LINE, SEVERAL_STILL_RUNNING_AT_THE_END_TEXT,
        SEVERAL_STILL_RUNNING_TEXT, STILL_RUNNING_AT_THE_END_TEXT, STILL_RUNNING_TEXT,
        UNKNOWN_PORTS_LINE,
    };
    use crate::model::{
        CLEARED_LINE, CLEARED_NOT_SAVED_LINE, CLEARED_PICTURE_LINE, CLEARED_SAVED_LINE,
        MISSING_PICTURE_LINE, PICTURES_OF_CALL_LINE, UNREADABLE_PICTURE_LINE,
    };
    use crate::notes::proposal::{REFUSED_PROPOSAL_AFTER_OUTSIDE_TEXT, REFUSED_PROPOSAL_LIMIT};
    use crate::notes::{NOTES_CLOSE, NOTES_OPEN, Proposal};
    use crate::open_folders::{
        ASKED_WITHOUT_JOBS_LINE, COULD_NOT_OPEN_LINE, KEPT_CLOSED_FOLDER_LINE, OPENED_FOLDER_LINE,
    };
    use crate::project_instructions::{
        INSTRUCTIONS_CLOSE, INSTRUCTIONS_CUT_NOTE, INSTRUCTIONS_OPEN,
    };
    use crate::refused_hosts::{ALLOWED_HOSTS_LINE, HOSTS_REFUSED_BEFORE_LINE, REFUSED_HOSTS_LINE};
    use crate::reply_reminder::{CUT_OFF_REPLY_TEXT, EMPTY_REPLY_TEXT, TYPED_CALL_TEXT};
    use crate::reviewer::{ATTACHED_NAMES, REVIEWER_INSTRUCTIONS};
    use crate::rewind::message::{
        CONVERSATION_TEXT, FILES_AND_CONVERSATION_TEXT, FILES_TEXT, UNFINISHED_TEXT,
    };
    use crate::sandbox::blocked_files::{
        BLOCKED_HIDDEN_LINE, BLOCKED_OUTSIDE_LINE, BLOCKED_READ_ONLY_LINE, MAYBE_BLOCKED_LINE,
    };
    use crate::session_skills::{
        SKILLS_CHANGED_CLOSE, SKILLS_CHANGED_OPEN, SKILLS_NOW_OFF, SKILLS_NOW_ON,
    };
    use crate::skills::{SKILLS_CLOSE, SKILLS_OPEN};
    use crate::tool::error_lines::{ERROR_LINES_LINE, GOES_ON_LINE};
    use crate::tool::output_file::NotSaved;
    use crate::tool::shell::{
        LEFT_OUT_NOT_SAVED_LINE, LEFT_OUT_PART_SAVED_LINE, LEFT_OUT_SAVED_LINE, TURNED_DOWN_LINE,
    };
    use crate::tool::{tool_specs, tool_specs_with_jobs};
    use crate::user_check::check_now;
    use crate::user_check::{
        CHECK_FAILED_TEXT, CHECK_SET_TEXT, CUT_OFF_BEFORE_IT_TEXT, FIRST_RUN_FAILED_TEXT,
        FIRST_RUN_PASSED_TEXT,
    };
    use crate::user_words::user_words;
    use crate::viewed::{
        FILE_CHANGED_LINE, MAY_READ_NO_PICTURES, PAGE_LINE, READS_NO_PICTURES, REGION_LINE,
        TOO_MANY_IN_MESSAGE, TOO_MANY_IN_STEP, VIEW_LINE,
    };
    use crate::web_tools::{
        REFUSED_ADDRESS, REFUSED_PROMPT_LIMIT, REFUSED_SEARCH_KEPT_OFF, REFUSED_SESSION_LIMIT,
        WebTool,
    };

    /// The changelog of the prompt, the tool specs and the left-out lines, newest entry first.
    const CHANGELOG: &str = include_str!("prompt/CHANGELOG.md");

    /// The lines in the middle of an output that is too long.
    fn cut_output_lines() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
        [
            ("Line for output saved whole", LEFT_OUT_SAVED_LINE),
            ("Line for output saved in part", LEFT_OUT_PART_SAVED_LINE),
            ("Line for output not saved", LEFT_OUT_NOT_SAVED_LINE),
            (
                "Line before the error lines of a cut output",
                ERROR_LINES_LINE,
            ),
            ("Line after them", GOES_ON_LINE),
        ]
        .into_iter()
        .map(|(name, text)| (name, text.as_bytes().to_vec()))
    }

    /// The messages after a reply that nothing can be done with.
    fn reply_reminders() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
        [
            ("Message after a reply that was cut off", CUT_OFF_REPLY_TEXT),
            ("Message after an empty reply", EMPTY_REPLY_TEXT),
            ("Message after a call written as text", TYPED_CALL_TEXT),
        ]
        .into_iter()
        .map(|(name, text)| (name, text.as_bytes().to_vec()))
    }

    /// What the model reads that writes the titles.
    fn title_texts() -> [(&'static str, Vec<u8>); 2] {
        [
            ("Instructions for the title of a part", TITLE_INSTRUCTIONS),
            (
                "Line under a list that the task names, for its title",
                TITLE_LIST_LINE,
            ),
        ]
        .map(|(name, text)| (name, text.as_bytes().to_vec()))
    }

    /// The fixed texts the changelog tracks, by the name it gives each, as bytes.
    fn fixed_texts() -> Vec<(&'static str, Vec<u8>)> {
        let mut texts = vec![
            ("System prompt", TEXT.as_bytes().to_vec()),
            (
                "Tool specs",
                serde_json::to_vec(&tool_specs(SandboxSetting::Outside))
                    .expect("the specs convert to JSON"),
            ),
        ];
        texts.extend(cut_output_lines());
        texts.extend([
            (
                "Reason for a full outputs folder",
                NotSaved::SessionLimitReached.reason().as_bytes().to_vec(),
            ),
            (
                "Reason for a nearly full disk",
                NotSaved::DiskNearlyFull.reason().as_bytes().to_vec(),
            ),
            (
                "Reason for a slow disk",
                NotSaved::DiskTooSlow.reason().as_bytes().to_vec(),
            ),
            (
                "Opening line of the project instructions",
                INSTRUCTIONS_OPEN.as_bytes().to_vec(),
            ),
            (
                "Closing line of the project instructions",
                INSTRUCTIONS_CLOSE.as_bytes().to_vec(),
            ),
            (
                "Note for cut project instructions",
                INSTRUCTIONS_CUT_NOTE.as_bytes().to_vec(),
            ),
            ("Line for cleared output", CLEARED_LINE.as_bytes().to_vec()),
            ("Sandbox paragraph", SANDBOX_TEXT.as_bytes().to_vec()),
            (
                "Sandbox line on macOS",
                SANDBOX_MACOS_TEXT.as_bytes().to_vec(),
            ),
            (
                "Paragraph about crediting Halter",
                CREDIT_TEXT.as_bytes().to_vec(),
            ),
            ("Line naming the grants", GRANTS_TEXT.as_bytes().to_vec()),
            (
                "Lines naming the credentials with stand-ins",
                STAND_INS_TEXT.as_bytes().to_vec(),
            ),
            (
                "Sandbox paragraph in a read-only session",
                SANDBOX_READ_ONLY_TEXT.as_bytes().to_vec(),
            ),
            (
                "Tool specs in the sandbox",
                serde_json::to_vec(&tool_specs(SandboxSetting::Os))
                    .expect("the specs convert to JSON"),
            ),
        ]);
        texts.extend(picture_lines());
        texts.extend(own_tool_specs());
        texts.extend(refusal_texts());
        texts.extend([
            (
                "Gate finding phrases, one per line",
                FINDING_PHRASES.join("\n").into_bytes(),
            ),
            (
                "Reviewer instructions",
                REVIEWER_INSTRUCTIONS.as_bytes().to_vec(),
            ),
            (
                "Reviewer step lines, one per finding kind",
                step_lines().join("\n").into_bytes(),
            ),
            (
                "Finish check message",
                FINISH_CHECK_TEXT.as_bytes().to_vec(),
            ),
        ]);
        texts.extend(reply_reminders());
        texts.extend(rewind_messages());
        texts.extend(host_lines());
        texts.extend(folder_lines());
        texts.extend(blocked_file_lines());
        texts.extend(added_tool_texts());
        texts.extend(texts_around_words());
        texts.extend(texts_after_a_compaction());
        texts.extend(job_texts());
        texts.extend(check_texts());
        texts.extend(title_texts());
        texts
    }

    /// The lines about the hosts that a command could or could not reach.
    fn host_lines() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
        [
            ("Line naming refused hosts", REFUSED_HOSTS_LINE),
            ("Line naming hosts the user allowed", ALLOWED_HOSTS_LINE),
            (
                "Line naming hosts the user refused before",
                HOSTS_REFUSED_BEFORE_LINE,
            ),
        ]
        .into_iter()
        .map(|(name, line)| (name, line.as_bytes().to_vec()))
    }

    /// The lines about a folder outside the project that a command could not write in.
    fn folder_lines() -> [(&'static str, Vec<u8>); 4] {
        [
            (
                "Line naming a folder the user opened",
                OPENED_FOLDER_LINE.as_bytes().to_vec(),
            ),
            (
                "Line naming a folder the user opened that Halter can't open",
                COULD_NOT_OPEN_LINE.as_bytes().to_vec(),
            ),
            (
                "Line naming a folder the user kept closed before",
                KEPT_CLOSED_FOLDER_LINE.as_bytes().to_vec(),
            ),
            (
                "Line naming a folder nobody is asked about while a job runs",
                ASKED_WITHOUT_JOBS_LINE.as_bytes().to_vec(),
            ),
        ]
    }

    /// The lines about files that the sandbox closed to a command.
    fn blocked_file_lines() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
        [
            (
                "Line naming a file outside the writable folders",
                BLOCKED_OUTSIDE_LINE,
            ),
            ("Line naming a read-only file", BLOCKED_READ_ONLY_LINE),
            ("Line naming a hidden file", BLOCKED_HIDDEN_LINE),
            (
                "Line for an error that may be the sandbox's",
                MAYBE_BLOCKED_LINE,
            ),
        ]
        .into_iter()
        .map(|(name, text)| (name, text.as_bytes().to_vec()))
    }

    /// The texts of a session with a check of the user's.
    fn check_texts() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
        [
            ("Message about the user's check", CHECK_SET_TEXT),
            (
                "What it says when the first run failed",
                FIRST_RUN_FAILED_TEXT,
            ),
            (
                "What it says when the first run passed",
                FIRST_RUN_PASSED_TEXT,
            ),
            ("Message when the check failed", CHECK_FAILED_TEXT),
            (
                "What it says of jobs that were cut off",
                CUT_OFF_BEFORE_IT_TEXT,
            ),
        ]
        .into_iter()
        .map(|(name, text)| (name, text.as_bytes().to_vec()))
    }

    /// The texts of a session that has the job tool.
    fn job_texts() -> Vec<(&'static str, Vec<u8>)> {
        let specs = serde_json::to_vec(&tool_specs_with_jobs()).expect("the specs convert to JSON");
        let texts = [
            ("Paragraph about the job tool", JOBS_TEXT),
            ("Its lines on macOS", JOBS_MACOS_TEXT),
            ("Line for a job that ended", ENDED_LINE),
            ("What follows when it ended by itself", ENDED_OUTPUT_TEXT),
            ("What follows when it was cut off", ENDED_CUT_OFF_TEXT),
            (
                "Line for the output of a job from before",
                OUTPUT_FROM_BEFORE_LINE,
            ),
            ("Message when a job still runs", STILL_RUNNING_TEXT),
            (
                "Message when several jobs still run",
                SEVERAL_STILL_RUNNING_TEXT,
            ),
            (
                "That message when the session ends with the prompt",
                STILL_RUNNING_AT_THE_END_TEXT,
            ),
            (
                "That message for several jobs",
                SEVERAL_STILL_RUNNING_AT_THE_END_TEXT,
            ),
            ("Line after a time limit about the job tool", NO_LIMIT_LINE),
            ("Line after a command that paused jobs", PAUSED_LINE),
            ("Result when a job could not be paused", NOT_PAUSED_TEXT),
            (
                "Result when nobody can hold a job still",
                CANNOT_BE_PAUSED_TEXT,
            ),
            ("Result when a paused job moved before", MOVED_BEFORE_TEXT),
            ("Reason when a paused job moved", MOVED_REASON),
            ("Line when a paused job moved too late", MOVED_LINE),
            (
                "Line about ports that nobody could look at",
                UNKNOWN_PORTS_LINE,
            ),
        ]
        .map(|(name, text)| (name, text.as_bytes().to_vec()));
        [("Tool specs with the job tool", specs)]
            .into_iter()
            .chain(texts)
            .collect()
    }

    /// What the model is asked before turns leave its view, and what stands in their place for a
    /// made-up session.
    fn texts_after_a_compaction() -> [(&'static str, Vec<u8>); 4] {
        let lines: Vec<Line> = include_str!("../tests/fixtures/long_run_record.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("the fixture holds record lines"))
            .collect();
        let path = active_path(&lines);
        let through_seq = lines.last().expect("the fixture has lines").seq;
        let digest = digest(&ToDigest {
            number: 1,
            path: &path,
            after_seq: 0,
            through_seq,
            changed: &BTreeMap::new(),
            saved: &BTreeMap::from([(11, SavedResult::Whole)]),
            check: check_now(&lines),
            notes: Some(DigestNotes {
                text: "Next: the docs.",
                written_at: through_seq,
                after_outside_text: true,
            }),
        });
        let words = user_words(&path, through_seq, 8, &BTreeSet::from([4]));
        [
            (
                "Request for notes before a compaction",
                NOTES_REQUEST.as_bytes().to_vec(),
            ),
            (
                "What the user asks to keep in those notes",
                KEEP_REQUEST.as_bytes().to_vec(),
            ),
            ("A digest of a made-up session", digest.into_bytes()),
            (
                "The user's words of a made-up session",
                words.text.into_bytes(),
            ),
        ]
    }

    /// The lines about pictures.
    fn picture_lines() -> Vec<(&'static str, Vec<u8>)> {
        [
            ("Line for a cleared picture", CLEARED_PICTURE_LINE),
            ("Line for a missing picture", MISSING_PICTURE_LINE),
            (
                "Line for a picture the model can't read",
                UNREADABLE_PICTURE_LINE,
            ),
            (
                "Line before pictures in a user message",
                PICTURES_OF_CALL_LINE,
            ),
            ("Line for a model that reads no pictures", READS_NO_PICTURES),
            (
                "Line for a model that may read no pictures",
                MAY_READ_NO_PICTURES,
            ),
            (
                "Line for a region of a file that changed",
                FILE_CHANGED_LINE,
            ),
            ("Line under a picture that came with a message", REGION_LINE),
            ("Line above a PDF that came with a message", PAGE_LINE),
            ("Line for one picture too many in a step", TOO_MANY_IN_STEP),
            (
                "Line for one picture too many in a message",
                TOO_MANY_IN_MESSAGE,
            ),
            ("Line for the file of that picture", VIEW_LINE),
        ]
        .map(|(name, text)| (name, text.as_bytes().to_vec()))
        .to_vec()
    }

    /// The texts around what is sent with the user's words.
    fn texts_around_words() -> [(&'static str, Vec<u8>); 11] {
        let file = Attached {
            name: "notes.md".to_owned(),
            uri: "file:///work/notes.md".to_owned(),
            text: Some("Run the tests.".to_owned()),
        };
        [
            (
                "Opening lines of the skills",
                SKILLS_OPEN.as_bytes().to_vec(),
            ),
            (
                "Closing line of the skills",
                SKILLS_CLOSE.as_bytes().to_vec(),
            ),
            (
                "Opening lines of a change of skills",
                SKILLS_CHANGED_OPEN.as_bytes().to_vec(),
            ),
            (
                "Line before the skills that are off now",
                SKILLS_NOW_OFF.as_bytes().to_vec(),
            ),
            (
                "Line before the skills that are on now",
                SKILLS_NOW_ON.as_bytes().to_vec(),
            ),
            (
                "Closing line of a change of skills",
                SKILLS_CHANGED_CLOSE.as_bytes().to_vec(),
            ),
            ("Opening lines of the notes", NOTES_OPEN.as_bytes().to_vec()),
            ("Closing line of the notes", NOTES_CLOSE.as_bytes().to_vec()),
            (
                "What an editor attaches, around a made-up file",
                with_attached("Follow [1].", &[file]).into_bytes(),
            ),
            (
                "A skill the user calls, around made-up instructions",
                with_skill("/pdf fill it in", "pdf", "Run fill.py.").into_bytes(),
            ),
            (
                "Reviewer line before attached names",
                ATTACHED_NAMES.as_bytes().to_vec(),
            ),
        ]
    }

    /// The texts about calls to tools beyond the shell and the edit tool.
    fn added_tool_texts() -> Vec<(&'static str, Vec<u8>)> {
        let texts = [
            (
                "Line for a cleared answer that was saved",
                CLEARED_SAVED_LINE,
            ),
            (
                "Line for a cleared answer that was not saved",
                CLEARED_NOT_SAVED_LINE,
            ),
            (
                "Refusal of a tool call with nobody to ask",
                CALL_REFUSED_WITH_NOBODY_TO_ASK,
            ),
            (
                "Refusal of a tool call by the user",
                CALL_REFUSED_BY_THE_USER,
            ),
            (
                "Refusal of a tool call after a stop",
                CALL_REFUSED_BY_A_STOP,
            ),
            (
                "Refusal of a tool that is no longer set up",
                REFUSED_NOT_SET_UP,
            ),
            (
                "Refusal of a tool call that holds a credential",
                REFUSED_HOLDS_A_CREDENTIAL,
            ),
            ("Refusal of an address that nobody gave", REFUSED_ADDRESS),
            (
                "Refusal once the user keeps the web search off",
                REFUSED_SEARCH_KEPT_OFF,
            ),
            (
                "Refusal of a web call past the prompt's limit",
                REFUSED_PROMPT_LIMIT,
            ),
            (
                "Refusal of a web call past the session's limit",
                REFUSED_SESSION_LIMIT,
            ),
            (
                "Refusal of a note past the session's limit",
                REFUSED_PROPOSAL_LIMIT,
            ),
            (
                "Refusal of a note after text from outside",
                REFUSED_PROPOSAL_AFTER_OUTSIDE_TEXT,
            ),
            ("Line for a call that got no answer", MAY_HAVE_BEEN_DONE),
            ("Line for a call that is safe to repeat", SAFE_TO_REPEAT),
            ("Line for a call cut off by a stop", CUT_OFF_BY_A_STOP),
            ("Line for an answer with no text", ANSWERED_WITH_NO_TEXT),
            ("Paragraph about added tools", ADDED_TOOLS_TEXT),
            ("Lines about the explorer", EXPLORE_TEXT),
            ("Instructions of an explorer", crate::explorer::INSTRUCTIONS),
            ("Instructions of the advisor", crate::advisor::INSTRUCTIONS),
            (
                "Line for a check that failed twice",
                crate::advisor::FAILED_TWICE_TEXT,
            ),
            (
                "Refusal of a fourth question to the advisor",
                crate::advisor::ASKED_TOO_OFTEN,
            ),
        ];
        texts
            .map(|(name, text)| (name, text.as_bytes().to_vec()))
            .into()
    }

    /// The specs of Halter's own tools beyond the shell and the edit tool.
    fn own_tool_specs() -> Vec<(&'static str, Vec<u8>)> {
        let bytes = |specs| serde_json::to_vec(&specs).expect("the specs convert to JSON");
        vec![
            (
                "Specs of the web tools",
                bytes(WebTool::ALL.map(WebTool::spec).to_vec()),
            ),
            (
                "Spec of the tool that proposes a note",
                bytes(vec![Proposal::tool_spec()]),
            ),
            (
                "Spec of the tool that shows a file",
                bytes(vec![crate::view_tool::spec()]),
            ),
            (
                "Spec of the tool that shows a page to the user",
                bytes(vec![crate::show_tool::spec()]),
            ),
            (
                "Spec of the tool that copies a file out",
                bytes(vec![crate::copy_out::tool_spec()]),
            ),
            (
                "Refusal of a copy with nobody to ask",
                crate::copy_out::REFUSED_NOBODY_TO_ASK.as_bytes().to_vec(),
            ),
            (
                "Spec of the tool that pushes a branch",
                bytes(vec![crate::push::push_tool::tool_spec()]),
            ),
            (
                "Spec of the tool that installs a program",
                bytes(vec![crate::brew::tool_spec()]),
            ),
            (
                "Refusal of an install with nobody to ask",
                crate::brew::REFUSED_NOBODY_TO_ASK.as_bytes().to_vec(),
            ),
            (
                "Spec of the tool that runs a command outside",
                bytes(vec![crate::run_outside::tool_spec()]),
            ),
            (
                "Refusal of a command outside that did not fail before",
                crate::run_outside::REFUSED_NOT_TRIED.as_bytes().to_vec(),
            ),
            (
                "Refusal of a command outside that can't be read",
                crate::run_outside::REFUSED_UNREADABLE.as_bytes().to_vec(),
            ),
            (
                "Refusal of a command outside in another mode",
                crate::run_outside::REFUSED_NOT_IN_BYPASS
                    .as_bytes()
                    .to_vec(),
            ),
            (
                "Refusal of a push with nobody to ask",
                crate::push::push_tool::REFUSED_NOBODY_TO_PUSH
                    .as_bytes()
                    .to_vec(),
            ),
            (
                "Spec of the tool that asks an explorer",
                bytes(vec![crate::explorer::spec()]),
            ),
            (
                "Spec of the tool that asks the advisor",
                bytes(vec![crate::advisor::spec()]),
            ),
        ]
    }

    /// The messages after a rewind, by their names in the changelog.
    fn rewind_messages() -> Vec<(&'static str, Vec<u8>)> {
        let messages = [
            (
                "Message after a rewind of files and conversation",
                FILES_AND_CONVERSATION_TEXT,
            ),
            (
                "Message after a rewind of the conversation",
                CONVERSATION_TEXT,
            ),
            ("Message after a rewind of files", FILES_TEXT),
            (
                "Message after a rewind that could not be finished",
                UNFINISHED_TEXT,
            ),
        ];
        messages
            .map(|(name, text)| (name, text.as_bytes().to_vec()))
            .into()
    }

    /// The step each kind of finding names for the reviewer, with `{name}` and `{words}` where
    /// the finding's own words go.
    fn step_lines() -> Vec<String> {
        let words = || vec!["{words}".to_owned()];
        let mut findings = vec![
            Finding::Grant {
                name: "{name}".to_owned(),
                servers: Vec::new(),
            },
            Finding::AskRule {
                words: words(),
                from: "policy.toml".to_owned(),
            },
        ];
        findings.extend(
            [
                Effect::InfrastructureTeardown,
                Effect::ClusterDelete,
                Effect::CloudResourceDelete,
                Effect::DatabaseWipe,
                Effect::RemoteHistoryRewrite,
                Effect::HttpDelete,
                Effect::WorkspaceLoss,
                Effect::LocalHistoryLoss,
            ]
            .map(|effect| Finding::Listed {
                effect,
                words: words(),
            }),
        );
        findings.extend(
            [
                UnreadableReason::DoesNotParse,
                UnreadableReason::TooLong,
                UnreadableReason::TooDeep,
                UnreadableReason::WordNotLiteral,
                UnreadableReason::RunsBuiltText,
                UnreadableReason::WordsByAnotherPath,
            ]
            .map(|reason| Finding::Unreadable { reason }),
        );
        findings.push(Finding::RepeatsCutOff {
            held: vec!["{name}".to_owned()],
            started_at: Timestamp::UNIX_EPOCH,
        });
        findings.iter().filter_map(step_text).collect()
    }

    /// The results of refused calls, as `fixed_texts` lists them.
    fn refusal_texts() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("Refusal by a rule", REFUSED_BY_RULE.as_bytes().to_vec()),
            (
                "Refusal with nobody to ask",
                REFUSED_WITH_NOBODY_TO_ASK.as_bytes().to_vec(),
            ),
            (
                "Refusal by the user",
                REFUSED_BY_THE_USER.as_bytes().to_vec(),
            ),
            (
                "Refusal of a call the user refused before",
                REFUSED_BEFORE.as_bytes().to_vec(),
            ),
            (
                "Refusal by the reviewer",
                REFUSED_BY_THE_REVIEWER.as_bytes().to_vec(),
            ),
            (
                "Refusal of a credential the user kept back",
                REFUSED_KEY.as_bytes().to_vec(),
            ),
            (
                "Refusal of a credential not granted",
                REFUSED_UNKNOWN_GRANT.as_bytes().to_vec(),
            ),
            (
                "Refusal of a credential with no server",
                REFUSED_WITH_NO_SERVER.as_bytes().to_vec(),
            ),
            (
                "Refusal of another server for a credential",
                REFUSED_OTHER_SERVER.as_bytes().to_vec(),
            ),
            (
                "Refusal of a server that only the model named",
                REFUSED_SERVER_UNSEEN.as_bytes().to_vec(),
            ),
            (
                "Line for a certificate that a program turned down",
                TURNED_DOWN_LINE.as_bytes().to_vec(),
            ),
            (
                "Refusal after a stop",
                REFUSED_BY_A_STOP.as_bytes().to_vec(),
            ),
            (
                "Refusal after a script file changed",
                REFUSED_SCRIPT_CHANGED.as_bytes().to_vec(),
            ),
            (
                "Refusal when a script file is not as shown",
                REFUSED_SCRIPT_NOT_SHOWN.as_bytes().to_vec(),
            ),
            (
                "Refusal when script files can't be read",
                REFUSED_SCRIPTS_UNREAD.as_bytes().to_vec(),
            ),
            (
                "Refusal of a loss the question did not show",
                REFUSED_LOSS_NOT_SHOWN.as_bytes().to_vec(),
            ),
        ]
    }

    /// The top entry's heading and its table rows as name, bytes and hash. The tokens column
    /// depends on the model and is filled in by hand, so it is not checked.
    fn top_entry() -> (String, Vec<(String, String, String)>) {
        let mut lines = CHANGELOG
            .lines()
            .skip_while(|line| !line.starts_with("## "));
        let heading = lines.next().expect("the changelog has an entry").to_owned();
        let rows = lines
            .take_while(|line| !line.starts_with("## "))
            .filter(|line| line.starts_with("| ") && !line.starts_with("| Text "))
            .map(|line| {
                let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
                assert_eq!(cells.len(), 4, "a row has four cells: {line}");
                (
                    cells[0].to_owned(),
                    cells[1].to_owned(),
                    cells[3].to_owned(),
                )
            })
            .collect();
        (heading, rows)
    }

    // A change to a tracked text that the changelog does not record would make experiments
    // compare prompts nobody can tell apart, so the top entry has to match the code.
    #[test]
    fn the_changelog_top_entry_matches_the_tracked_texts() {
        let (heading, rows) = top_entry();
        assert!(
            heading.ends_with(&format!("system prompt version {VERSION}")),
            "the top entry names the prompt's version: {heading}"
        );
        let expected: Vec<(String, String, String)> = fixed_texts()
            .into_iter()
            .map(|(name, bytes)| (name.to_owned(), bytes.len().to_string(), sha256_hex(&bytes)))
            .collect();
        assert_eq!(rows, expected);
    }

    // The budget for the fixed part of every request. Raising a limit is a decision, made here.
    #[test]
    fn the_system_prompt_and_the_tool_specs_stay_within_their_limits() {
        let texts = fixed_texts();
        assert!(
            texts[0].1.len() <= 2 * 1024,
            "system prompt is {} bytes",
            texts[0].1.len()
        );
        assert!(
            texts[1].1.len() <= 4 * 1024,
            "tool specs are {} bytes",
            texts[1].1.len()
        );
        let read_only = PromptFacts {
            workspace_access: WorkspaceAccess::ReadOnly,
            has_added_tools: true,
            has_job_tool: true,
            ..PromptFacts::default()
        };
        let writable = PromptFacts {
            workspace_access: WorkspaceAccess::Writable,
            credit: Credit::Halter,
            ..read_only.clone()
        };
        for facts in [read_only, writable] {
            let prompt = sandbox_prompt(MACOS_LINES, &facts);
            assert!(
                prompt.len() <= 2 * 1024 + 512,
                "system prompt in the sandbox is {} bytes",
                prompt.len()
            );
        }
        let mut with_pages = tool_specs_with_jobs();
        with_pages.push(crate::show_tool::spec());
        for specs in [tool_specs(SandboxSetting::Os), with_pages] {
            let specs = serde_json::to_vec(&specs).unwrap();
            assert!(
                specs.len() <= 4 * 1024,
                "tool specs in the sandbox are {} bytes",
                specs.len()
            );
        }
    }

    // A changed prompt changes what the model does, and experiments compare prompts by version.
    // When the text changes, raise VERSION and put the new hash here.
    #[test]
    fn the_text_of_each_version_is_pinned() {
        let prompt = system_prompt(SandboxSetting::Outside, &PromptFacts::default());
        assert_eq!(prompt.version, 2);
        assert_eq!(
            prompt.sha256,
            "f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87"
        );
    }

    // The sandbox's paragraph changes what the model does as much as the base text does.
    #[test]
    fn the_text_in_the_sandbox_is_pinned_on_each_platform() {
        assert_eq!(
            sha256_hex(sandbox_prompt(LINUX_LINES, &PromptFacts::default()).as_bytes()),
            "54eccca34c0d2dc6e26b7cf94110a28ab4e55c87dc0bb8585b33370e57dc3971"
        );
        assert_eq!(
            sha256_hex(sandbox_prompt(MACOS_LINES, &PromptFacts::default()).as_bytes()),
            "52fba387dadab4462013e587e06857c5a5ac97ad6259c155378bd7f93137fdcb"
        );
    }

    #[test]
    fn a_session_in_the_sandbox_gets_the_text_pinned_for_its_platform() {
        let expected = if cfg!(target_os = "macos") {
            "52fba387dadab4462013e587e06857c5a5ac97ad6259c155378bd7f93137fdcb"
        } else {
            "54eccca34c0d2dc6e26b7cf94110a28ab4e55c87dc0bb8585b33370e57dc3971"
        };
        let prompt = system_prompt(SandboxSetting::Os, &PromptFacts::default());
        assert_eq!(prompt.sha256, expected);
        assert_eq!(prompt.sha256, sha256_hex(prompt.text.as_bytes()));
    }

    #[test]
    fn the_prompt_in_the_sandbox_names_the_grants() {
        let facts = PromptFacts {
            handed_over: vec!["CI_TOKEN".to_owned(), "READ_TOKEN".to_owned()],
            stood_in_for: vec!["SHOP_KEY".to_owned()],
            ..PromptFacts::default()
        };
        let prompt = system_prompt(SandboxSetting::Os, &facts);
        assert!(
            prompt.text.ends_with(
                "The user granted these credentials to this session: CI_TOKEN, READ_TOKEN. A \
                 command gets one only when\nits call lists the name in `grants`.\n"
            ),
            "{}",
            prompt.text
        );
        let stand_in = "these credentials of the user: SHOP_KEY. A command gets a\nstand-in";
        assert!(prompt.text.contains(stand_in), "{}", prompt.text);
        assert_eq!(prompt.sha256, sha256_hex(prompt.text.as_bytes()));
        let outside = system_prompt(SandboxSetting::Outside, &facts);
        assert!(!outside.text.contains("CI_TOKEN") && !outside.text.contains("SHOP_KEY"));
    }

    #[test]
    fn the_prompt_credits_halter_only_where_a_commit_can_be_made_and_it_is_on() {
        let on = PromptFacts {
            credit: Credit::Halter,
            ..PromptFacts::default()
        };
        let read_only = PromptFacts {
            workspace_access: WorkspaceAccess::ReadOnly,
            ..on.clone()
        };
        let without = system_prompt(SandboxSetting::Os, &PromptFacts::default()).text;
        assert!(!without.contains("Co-Authored-By"));
        let with = system_prompt(SandboxSetting::Os, &on).text;
        assert_eq!(with, format!("{without}{CREDIT_TEXT}"));
        let nowhere = system_prompt(SandboxSetting::Os, &read_only).text;
        assert!(!nowhere.contains("Co-Authored-By"));
    }

    #[test]
    fn the_prompt_says_there_are_more_tools_only_when_there_are() {
        let facts = PromptFacts {
            has_added_tools: true,
            ..PromptFacts::default()
        };
        let without = system_prompt(SandboxSetting::Os, &PromptFacts::default());
        let with = system_prompt(SandboxSetting::Os, &facts);
        assert_eq!(with.text, format!("{}{ADDED_TOOLS_TEXT}", without.text));
        assert_eq!(with.sha256, sha256_hex(with.text.as_bytes()));
    }

    #[test]
    fn the_prompt_names_the_explorer_among_the_tools_of_a_session_that_has_it() {
        let facts = PromptFacts {
            has_explorer: true,
            ..PromptFacts::default()
        };
        let without = system_prompt(SandboxSetting::Os, &PromptFacts::default()).text;
        let with = system_prompt(SandboxSetting::Os, &facts).text;
        assert!(!without.contains("explore"));
        assert!(with.contains(&format!(
            "`edit` replaces one exact piece of text in a file, or creates a new file.\n{EXPLORE_TEXT}"
        )));
        assert_eq!(
            with.replace(EXPLORE_TEXT, "")
                .replace("three tools", "two tools"),
            without
        );
    }

    #[test]
    fn the_prompt_names_the_job_tool_only_in_a_session_that_has_it() {
        let jobs = PromptFacts {
            has_job_tool: true,
            ..PromptFacts::default()
        };
        let both = PromptFacts {
            has_added_tools: true,
            ..jobs.clone()
        };
        for (platform, lines) in [(LINUX_LINES, ""), (MACOS_LINES, JOBS_MACOS_TEXT)] {
            let without = sandbox_prompt(platform, &PromptFacts::default());
            assert!(!without.contains("job"));
            assert_eq!(
                sandbox_prompt(platform, &jobs),
                format!("{without}{JOBS_TEXT}{lines}")
            );
            assert_eq!(
                sandbox_prompt(platform, &both),
                format!("{without}{JOBS_TEXT}{lines}{ADDED_TOOLS_TEXT}")
            );
        }
    }

    #[test]
    fn a_read_only_session_gets_its_own_paragraph_pinned_for_each_platform() {
        let read_only = PromptFacts {
            workspace_access: WorkspaceAccess::ReadOnly,
            ..PromptFacts::default()
        };
        assert_eq!(
            sha256_hex(sandbox_prompt(LINUX_LINES, &read_only).as_bytes()),
            "2ca60f3d7c0242a88330b3cbd29b012ea5926f8c8b84b14b2038ca0b4e18f6ae"
        );
        assert_eq!(
            sha256_hex(sandbox_prompt(MACOS_LINES, &read_only).as_bytes()),
            "cac0d807553c91799c4d7b180a69cb871f5fc293c7d6c7d7b36628c1c2953805"
        );
        let text = system_prompt(SandboxSetting::Os, &read_only).text;
        assert!(text.contains(SANDBOX_READ_ONLY_TEXT));
        assert!(!text.contains(SANDBOX_TEXT));
        assert!(
            !system_prompt(SandboxSetting::Outside, &read_only)
                .text
                .contains(SANDBOX_READ_ONLY_TEXT)
        );
    }
}
