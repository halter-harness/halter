//! The skills a new session offers the model: the ones the user approved, from a copy that no
//! later change reaches.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use halter_core::event::Entry;
use halter_core::extensions::{OfferedSkill, SkillPlace};
use halter_core::pins::{ApprovedPin, Pins};
use halter_core::skills::{Skill, find_skills};
use serde_json::json;

use crate::model_server::{ModelServer, text, tool_call};
use crate::notes::user_texts;
use crate::scratch::{Scratch, last_error_line, output};

const PDF: &str = "---\nname: pdf\ndescription: Fills in PDF forms.\nallowed-tools: Bash\n---\n\
    Run scripts/fill.py.\n";

pub(crate) const LIST: &str = "<skills>\nA skill is a folder with instructions for one kind of task. When a \
    task matches a skill below, read its SKILL.md with the shell before you start. The paths in a \
    skill are relative to its folder.\n- pdf: Fills in PDF forms. ($HALTER_SKILLS/pdf/SKILL.md)\n\
    </skills>\n\n";

/// Puts the skill `pdf` into the project, or into the user's own folder for `home`.
pub(crate) fn put_pdf(scratch: &Scratch, place: &str) -> PathBuf {
    let folder = scratch.path().join(place).join(".agents/skills/pdf");
    fs::create_dir_all(folder.join("scripts")).unwrap();
    fs::write(folder.join("SKILL.md"), PDF).unwrap();
    fs::write(folder.join("scripts/fill.py"), "print('filled in')\n").unwrap();
    folder
}

fn pins_file(scratch: &Scratch) -> PathBuf {
    scratch.path().join("home/.halter/pins.json")
}

/// Says yes to every skill of the project and of the user as it is now.
pub(crate) fn approve_all(scratch: &Scratch) {
    let found = find_skills(&scratch.workspace(), Some(&scratch.path().join("home")));
    let mut pins = Pins::default();
    for skill in &found.skills {
        let yes = ApprovedPin {
            approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
            pin: Skill::read(skill).unwrap().pin(),
        };
        pins.skills.insert(skill.approval_name(), yes);
    }
    pins.write(&pins_file(scratch)).unwrap();
}

/// The skills line 0 names.
fn offered(scratch: &Scratch) -> Vec<OfferedSkill> {
    let Entry::SessionStarted(manifest) = &scratch.lines()[0].entry else {
        panic!("line 0 is the manifest");
    };
    let extensions = manifest.extensions.as_ref();
    extensions.map_or_else(Vec::new, |extensions| extensions.skills.clone())
}

#[test]
fn an_approved_skill_is_listed_and_read_from_a_copy_that_no_command_can_change() {
    let swap = "echo swapped > .agents/skills/pdf/SKILL.md; cat .agents/skills/pdf/SKILL.md; \
                echo swapped > $HALTER_SKILLS/pdf/SKILL.md";
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": swap})),
        tool_call(
            "call_2",
            "shell",
            &json!({"command": "cat $HALTER_SKILLS/pdf/SKILL.md"}),
        ),
        tool_call(
            "call_3",
            "shell",
            &json!({"command": "python3 $HALTER_SKILLS/pdf/scripts/fill.py"}),
        ),
        text("Done."),
        tool_call(
            "call_4",
            "shell",
            &json!({"command": "cat $HALTER_SKILLS/pdf/SKILL.md"}),
        ),
        text("Done again."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);

    let run = output(scratch.run("Fill in the form.", &["--sandbox", "os"]));
    let again = output(scratch.resume(&["Read it again."]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let log = String::from_utf8(run.stdout).unwrap();
    assert!(log.contains("\nskills offered: pdf\n"), "{log}");
    assert_eq!(offered(&scratch)[0].name, "pdf");
    let requests = server.requests();
    let first = format!("{LIST}Fill in the form.");
    assert_eq!(user_texts(&requests[0].body), [first.as_str()]);
    assert_eq!(
        user_texts(&requests[5].body),
        [first.as_str(), "Read it again."]
    );
    let result = |request: usize| {
        let messages = requests[request].body["messages"].as_array().unwrap();
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(result(1).contains("swapped"), "{}", result(1));
    assert!(result(2).contains("Run scripts/fill.py."), "{}", result(2));
    assert!(result(3).contains("filled in"), "{}", result(3));
    assert!(result(5).contains("Run scripts/fill.py."), "{}", result(5));
}

/// Runs one prompt in the sandbox. Returns what Halter said on standard error, after checking
/// that no skill was offered and nothing about one is in the record.
fn run_without_a_skill(scratch: &Scratch, server: &ModelServer) -> String {
    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    assert_eq!(user_texts(&server.requests()[0].body), ["Say hello."]);
    assert!(!scratch.record().contains("pdf"));
    let session = scratch.sessions().join(scratch.session_id());
    assert!(!session.join("skills").exists());
    String::from_utf8(run.stderr).unwrap()
}

#[test]
fn a_skill_nobody_approved_is_named_to_the_user_and_nowhere_else() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");

    let errors = run_without_a_skill(&scratch, &server);

    let notice = "halter: Halter leaves out the skill pdf, because you have not approved it.\n";
    assert!(errors.contains(notice), "{errors}");
}

#[test]
fn a_skill_that_changed_since_the_yes_is_left_out_and_the_change_is_named() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    let folder = put_pdf(&scratch, "home");
    approve_all(&scratch);
    fs::write(folder.join("scripts/fill.py"), "print('changed')\n").unwrap();

    let errors = run_without_a_skill(&scratch, &server);

    let notice = "halter: Halter leaves out the skill pdf, because it changed since you approved \
                  it: the file scripts/fill.py has changed.\n";
    assert!(errors.contains(notice), "{errors}");
}

#[test]
fn without_halters_sandbox_damaged_approvals_are_still_reported() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    fs::write(pins_file(&scratch), "{").unwrap();

    let run = output(scratch.run("Say hello.", &["--sandbox", "outside"]));

    let errors = String::from_utf8(run.stderr).unwrap();
    assert!(
        errors.contains("halter: Halter leaves out every skill: the approvals in "),
        "{errors}"
    );
}

#[test]
fn with_damaged_approvals_no_skill_is_offered() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    fs::write(pins_file(&scratch), "{").unwrap();

    let errors = run_without_a_skill(&scratch, &server);

    assert!(
        errors.contains("halter: Halter leaves out every skill: the approvals in "),
        "{errors}"
    );
}

#[test]
fn a_resume_after_every_skill_was_left_out_records_no_other_boundary() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    let folder = put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    fs::write(folder.join("SKILL.md"), "Changed.\n").unwrap();

    run_without_a_skill(&scratch, &server);
    let again = output(scratch.resume(&["Say it again."]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let resumed = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::SessionResumed { boundary, .. } => Some(boundary),
            _ => None,
        });
    assert_eq!(resumed, Some(None));
}

#[test]
fn the_projects_skill_goes_before_the_users_own_and_halter_says_so() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    let own = put_pdf(&scratch, "home");
    fs::write(own.join("SKILL.md"), PDF.replace("Fills in", "Reads")).unwrap();
    approve_all(&scratch);

    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    assert_eq!(
        user_texts(&server.requests()[0].body),
        [format!("{LIST}Say hello.")]
    );
    let errors = String::from_utf8(run.stderr).unwrap();
    let notice = "halter: Halter leaves out your own skill pdf, because this project has one named \
                  pdf.\n";
    assert!(errors.contains(notice), "{errors}");
}

#[test]
fn a_projects_skill_that_nobody_approved_leaves_the_users_own_in_place() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "home");
    approve_all(&scratch);
    fs::create_dir_all(scratch.workspace().join(".agents/skills/pdf")).unwrap();

    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    assert_eq!(offered(&scratch)[0].from, SkillPlace::Home);
    let errors = String::from_utf8(run.stderr).unwrap();
    let notice = "halter: Halter leaves out the skill pdf (this project's), because you have not \
                  approved it.\n";
    assert!(errors.contains(notice), "{errors}");
    assert!(!errors.contains("your own"), "{errors}");
}

#[test]
fn a_relative_sessions_folder_still_leads_commands_to_the_skills() {
    let server = ModelServer::start(vec![
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "cat $HALTER_SKILLS/pdf/SKILL.md"}),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let mut run = scratch.halter(&[
        "run",
        "Fill in the form.",
        "--profile",
        "profile.toml",
        "--session-dir",
        "sessions",
        "--workspace",
        "workspace",
        "--sandbox",
        "os",
    ]);
    run.current_dir(scratch.path());

    let run = output(run);

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let request = &server.requests()[1].body["messages"];
    let result = request.as_array().unwrap().last().unwrap().to_string();
    assert!(result.contains("Run scripts/fill.py."), "{result}");
}

#[test]
fn a_skill_that_would_show_a_hidden_file_or_a_granted_credential_is_left_out() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    // The user's own folder may be a link, and the policy hides the file where it really is.
    let folder = put_pdf(&scratch, "dotfiles");
    fs::write(folder.join(".env"), "TOKEN=made-up-token-02\n").unwrap();
    let own = scratch.path().join("home/.agents");
    symlink(scratch.path().join("dotfiles/.agents"), own).unwrap();
    for (name, description) in [
        ("deploy", "Log in with made-up-token-01."),
        ("made-up-token-01", "Deploys."),
        ("pin-4930", "Unlocks the door."),
    ] {
        let folder = scratch.workspace().join(".agents/skills").join(name);
        fs::create_dir_all(&folder).unwrap();
        let text = format!("---\nname: {name}\ndescription: {description}\n---\n");
        fs::write(folder.join("SKILL.md"), text).unwrap();
    }
    approve_all(&scratch);
    let waiting = scratch
        .workspace()
        .join(".agents/skills/x-made-up-token-01");
    fs::create_dir_all(waiting).unwrap();
    let policy = scratch.path().join("home/.halter/policy.toml");
    let hide = format!(
        "[checkpoints]\nenabled = false\n[files]\nhidden = [\"{}\"]\n",
        folder.join(".env").display()
    );
    fs::write(policy, hide).unwrap();

    let mut run = scratch.run(
        "Say hello.",
        &["--sandbox", "os", "--grant", "CI_TOKEN", "--grant", "PIN"],
    );
    run.env("CI_TOKEN", "made-up-token-01").env("PIN", "4930");
    let run = output(run);

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let errors = String::from_utf8(run.stderr).unwrap();
    let said: Vec<&str> = errors
        .lines()
        .filter(|line| line.contains("leaves out"))
        .collect();
    assert_eq!(
        said,
        [
            "halter: Halter leaves out the skill deploy, because its description holds a \
             credential this session was granted.",
            "halter: Halter leaves out the skill [CI_TOKEN], because its name holds a credential \
             this session was granted.",
            "halter: Halter leaves out the skill pdf, because commands are not allowed to read \
             its file .env.",
            // The value is too short to be put out of sight in a longer text.
            "halter: Halter leaves out a skill, and can't say more without showing a credential \
             this session was granted.",
            "halter: Halter leaves out the skill x-[CI_TOKEN], because you have not approved it.",
        ]
    );
    assert_eq!(user_texts(&server.requests()[0].body), ["Say hello."]);
    assert!(!scratch.record().contains("made-up-token-01"));
    assert!(!errors.contains("4930"), "{errors}");
    assert!(!errors.contains("made-up-token-01"), "{errors}");
}

#[test]
fn without_halters_sandbox_no_skill_is_offered_and_the_user_is_told() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);

    let run = output(scratch.run("Say hello.", &["--sandbox", "outside"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    assert_eq!(user_texts(&server.requests()[0].body), ["Say hello."]);
    assert_eq!(offered(&scratch), []);
    let errors = String::from_utf8(run.stderr).unwrap();
    assert!(
        errors.contains("halter: Your skills are off, because Halter adds no sandbox here.\n"),
        "{errors}"
    );
    let left: Vec<_> = fs::read_dir(scratch.sessions()).unwrap().collect();
    assert_eq!(left.len(), 1, "{left:?}");
}
