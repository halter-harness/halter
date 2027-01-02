//! The skills a new session offers the model: the ones the user approved, from a copy that no
//! later change reaches.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Stdio;

use halter_core::event::Entry;
use halter_core::extensions::{OfferedSkill, SkillPlace};
use halter_core::pins::{ApprovedPin, Pins};
use halter_core::skills::{FoundSkills, Skill, find_skills};
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::pty::openpty;
use serde_json::json;

use crate::model_server::{ModelServer, text, tool_call};
use crate::notes::user_texts;
use crate::scratch::{Scratch, finish, last_error_line, output};

pub(crate) const PDF: &str = "---\nname: pdf\ndescription: Fills in PDF forms.\nallowed-tools: Bash\n---\n\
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

    let notice = "halter: Halter leaves out the skill pdf, because you have not approved it. \
                  To read and approve it, run halter skills review in a terminal.\n";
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
                  it: the file scripts/fill.py has changed. To read and approve it, run halter \
                  skills review in a terminal.\n";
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

/// The skills that commands could read in the process that took the session over last, as its
/// line says.
fn readable_after_the_resume(scratch: &Scratch) -> Option<Vec<OfferedSkill>> {
    let mut resumes = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionResumed { skills, .. } => Some(skills),
            _ => None,
        });
    resumes.next_back().expect("the session was resumed")
}

#[test]
fn a_resume_keeps_from_its_commands_a_skill_that_no_yes_covers_any_more() {
    let read = |call: &str| {
        let command = "cat $HALTER_SKILLS/pdf/SKILL.md; ls -R $HALTER_SKILLS/..";
        [
            tool_call(call, "shell", &json!({ "command": command })),
            text("Read."),
        ]
    };
    let calls = ["call_1", "call_2", "call_3", "call_4", "call_5", "call_6"];
    let server = ModelServer::start(calls.into_iter().flat_map(read).collect());
    let scratch = Scratch::new(&server.base_url);
    let folder = put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let run = output(scratch.run("Read the skill.", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let approved = fs::read(pins_file(&scratch)).unwrap();
    // Halter's own copy, which no command can change.
    let session = scratch.sessions().join(scratch.session_id());
    let write_in_the_copy = |text: &str| {
        let folders = ["skills", "closed-skills"].map(|folder| session.join(folder).join("pdf"));
        let folder = folders.iter().find(|folder| folder.exists()).unwrap();
        fs::write(folder.join("scripts/fill.py"), text).unwrap();
    };
    let policy = scratch.path().join("home/.halter/policy.toml");
    let as_approved = || {
        fs::write(pins_file(&scratch), &approved).unwrap();
        fs::write(&policy, "").unwrap();
    };
    let result = |turn: usize| {
        let messages = server.requests()[turn].body["messages"].clone();
        let last = messages.as_array().unwrap().last().unwrap().clone();
        last["content"].as_str().unwrap().to_owned()
    };
    assert!(result(1).contains("Run scripts/fill.py."), "{}", result(1));

    let no_yes = || Pins::default().write(&pins_file(&scratch)).unwrap();
    let damaged = || fs::write(pins_file(&scratch), "{").unwrap();
    let hidden = || {
        let hidden = format!("[files]\nhidden = [{:?}]\n", folder.join("SKILL.md"));
        fs::write(&policy, hidden).unwrap();
    };
    let another_copy = || write_in_the_copy("print('swapped')\n");
    let changes: [(&dyn Fn(), &str); 4] = [
        (&no_yes, "the skill pdf, because you no longer approve it."),
        (&damaged, "every skill: the approvals in "),
        (
            &hidden,
            "the skill pdf, because commands are not allowed to read its file SKILL.md.",
        ),
        (
            &another_copy,
            "the skill pdf, because the session's copy of it is not what the session started with.",
        ),
    ];
    for (turn, (change, why)) in changes.into_iter().enumerate() {
        as_approved();
        change();
        let again = output(scratch.resume(&["Read it again."]));

        assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
        let errors = String::from_utf8(again.stderr).unwrap();
        let notice = format!("halter: Halter leaves out {why}");
        assert!(errors.contains(&notice), "{errors}");
        let read = result(2 * turn + 3);
        assert!(!read.contains("fill.py"), "{why} {read}");
        assert_eq!(
            readable_after_the_resume(&scratch),
            Some(Vec::new()),
            "{why}"
        );
    }

    // With the yes and the copy as they were, the skill is back.
    as_approved();
    write_in_the_copy("print('filled in')\n");
    let again = output(scratch.resume(&["Read it again."]));
    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    assert!(
        result(11).contains("Run scripts/fill.py."),
        "{}",
        result(11)
    );
    assert_eq!(readable_after_the_resume(&scratch), None);
}

#[test]
fn a_session_is_not_opened_again_when_a_skill_can_not_be_taken_away() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    fs::remove_file(pins_file(&scratch)).unwrap();
    let in_the_way = scratch.sessions().join(scratch.session_id());
    fs::write(in_the_way.join("closed-skills"), "").unwrap();

    let again = output(scratch.resume(&["Say it again."]));

    assert_ne!(again.status.code(), Some(0));
    let error = last_error_line(&again);
    assert!(error.contains("can't move the skill pdf"), "{error}");
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn a_resume_keeps_the_other_skills_when_one_was_approved_anew() {
    let command = "cat $HALTER_SKILLS/*/SKILL.md";
    let server = ModelServer::start(vec![
        text("Hello."),
        tool_call("call_1", "shell", &json!({ "command": command })),
        text("Read."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let pdf = put_pdf(&scratch, "home");
    let notes = scratch.path().join("home/.agents/skills/notes");
    fs::create_dir_all(&notes).unwrap();
    let text = "---\nname: notes\ndescription: Any.\n---\nKeep them short.\n";
    fs::write(notes.join("SKILL.md"), text).unwrap();
    approve_all(&scratch);
    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    fs::write(pdf.join("scripts/fill.py"), "print('newer')\n").unwrap();
    approve_all(&scratch);

    let again = output(scratch.resume(&["Read the skills."]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let errors = String::from_utf8(again.stderr).unwrap();
    let notice = "halter: Halter leaves out the skill pdf, because you have approved another \
                  version of it since. A new session gets that version.\n";
    assert!(errors.contains(notice), "{errors}");
    let messages = server.requests()[2].body["messages"].clone();
    let read = messages.as_array().unwrap().last().unwrap()["content"].to_string();
    assert!(read.contains("Keep them short."), "{read}");
    assert!(!read.contains("Run scripts/fill.py."), "{read}");
    let readable = readable_after_the_resume(&scratch).unwrap();
    assert_eq!(readable.len(), 1);
    assert_eq!(readable[0].name, "notes");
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
                  approved it. To read and approve it, run halter skills review in a \
                  terminal.\n";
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
        &[
            "--sandbox",
            "os",
            "--hand-over",
            "CI_TOKEN",
            "--hand-over",
            "PIN",
        ],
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
            "halter: Halter leaves out the skill pin-4930, because its name holds a credential \
             this session was granted.",
            "halter: Halter leaves out the skill x-[CI_TOKEN], because you have not approved it. \
             To read and approve it, run halter skills review in a terminal.",
        ]
    );
    assert_eq!(user_texts(&server.requests()[0].body), ["Say hello."]);
    assert!(!scratch.record().contains("made-up-token-01"));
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

/// What `halter skills` prints for the scratch project, and its last line.
fn listed(scratch: &Scratch) -> (String, String) {
    let workspace = scratch.workspace();
    let args = ["skills", "--workspace", workspace.to_str().unwrap()];
    let ended = output(scratch.halter(&args));
    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    let printed = String::from_utf8(ended.stdout.clone()).unwrap();
    (printed, last_error_line(&ended))
}

#[test]
fn the_list_says_which_skills_are_on_and_what_to_do_about_the_others() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    assert_eq!(
        listed(&scratch),
        (
            "Skill           Status           Source\n\
             browser-check   Not added        Comes with Halter\n"
                .to_owned(),
            "halter: there are no skills yet. Put one in .agents/skills in the project, or in \
             ~/.agents/skills for all your projects. To read and add browser-check, run halter \
             skills add browser-check."
                .to_owned()
        )
    );

    put_pdf(&scratch, "workspace");
    put_pdf(&scratch, "home");
    let folder = |name: &str| scratch.workspace().join(".agents/skills").join(name);
    let put = |name: &str, about: &str| {
        fs::create_dir_all(folder(name)).unwrap();
        let text = format!("---\nname: {name}\ndescription: {about}\n---\n");
        fs::write(folder(name).join("SKILL.md"), text).unwrap();
    };
    put("deploy", "Deploys the shop.");
    approve_all(&scratch);
    put("deploy", "Deploys anything.");
    put("sql", "Writes queries.");
    fs::create_dir_all(folder("empty")).unwrap();

    assert_eq!(
        listed(&scratch),
        (
            "Skill           Status           Source\n\
             deploy          Needs review     .agents/skills in this project\n\
             empty           Can't be used    .agents/skills in this project\n\
             pdf             On               .agents/skills in this project\n\
             pdf             Left out         ~/.agents/skills\n\
             sql             Needs review     .agents/skills in this project\n\
             browser-check   Not added        Comes with Halter\n\
             \n\
             Halter leaves out the skill deploy, because it changed since you approved it: the \
             file SKILL.md has changed.\n\
             \n\
             Halter leaves out the skill empty, because it has no SKILL.md.\n\
             \n\
             Halter leaves out your own skill pdf, because this project has one named pdf.\n"
                .to_owned(),
            "halter: 1 on, 2 need review. To read and approve them, run halter skills review. \
             To read and add browser-check, run halter skills add browser-check."
                .to_owned()
        )
    );
}

#[test]
fn a_review_without_a_terminal_approves_nothing() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    put_pdf(&scratch, "workspace");
    let workspace = scratch.workspace();
    let args = [
        "skills",
        "review",
        "--workspace",
        workspace.to_str().unwrap(),
    ];

    // A person who can't see the skill can't approve it, though they can type.
    let pty = openpty(None, None).unwrap();
    fcntl(&pty.master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
    for input in [Stdio::null(), Stdio::from(pty.slave)] {
        let mut review = scratch.halter(&args);
        review.stdin(input).stdout(Stdio::piped());
        let ended = finish(review.stderr(Stdio::piped()).spawn().unwrap());

        assert_eq!(ended.status.code(), Some(2));
        assert_eq!(
            last_error_line(&ended),
            "halter: a review of a skill needs a terminal, because a person has to read a \
             skill before Halter uses it. Nothing was approved."
        );
        assert!(!pins_file(&scratch).exists());
    }
}

/// Says yes to the skill for a browser that comes with Halter, and to nothing else.
fn approve_the_browser_skill(scratch: &Scratch) {
    let found = FoundSkills::default().with_built_in();
    let skill = &found.skills[0];
    let yes = ApprovedPin {
        approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
        pin: Skill::read(skill).unwrap().pin(),
    };
    let mut pins = Pins::default();
    pins.skills.insert(skill.approval_name(), yes);
    pins.write(&pins_file(scratch)).unwrap();
}

/// What the tool calls printed, in their order.
fn printed_by_calls(scratch: &Scratch) -> Vec<String> {
    let ends = scratch.lines().into_iter();
    ends.filter_map(|line| match line.entry {
        Entry::ToolCallFinished { output, .. } => Some(output),
        _ => None,
    })
    .collect()
}

#[test]
fn a_session_reads_the_skill_that_comes_with_halter_from_its_copy() {
    let read = json!({"command": "cat $HALTER_SKILLS/browser-check/SKILL.md"});
    let server = ModelServer::start(vec![tool_call("call_1", "shell", &read), text("Read.")]);
    let scratch = Scratch::new(&server.base_url);
    approve_the_browser_skill(&scratch);

    let run = output(scratch.run("Check the page.", &["--sandbox", "os"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    assert_eq!(offered(&scratch)[0].from, SkillPlace::Halter);
    let printed = printed_by_calls(&scratch).concat();
    assert!(
        printed.contains("# Check a web page in a browser"),
        "{printed}"
    );
}

/// Commands may take the names that Chromium's processes find each other by, and no others, and
/// read the system value it asks for, in a session that started with the skill for a browser. A
/// resumed session has neither once the user has taken the approval back.
#[cfg(target_os = "macos")]
#[test]
fn only_a_session_with_the_browser_skill_gives_chromium_what_it_asks_for() {
    // What a refused name answers, from the system's `servers/bootstrap.h`.
    const NOT_PRIVILEGED: &str = "1100";
    // The one in `/usr/bin` first looks for the real one, which takes seconds in each new sandbox.
    let found = std::process::Command::new("/usr/bin/xcrun")
        .args(["-f", "python3"])
        .output()
        .unwrap();
    let python = String::from_utf8(found.stdout).unwrap();
    let script = " - <<'END'\n\
        import ctypes, os\n\
        system = ctypes.CDLL(None)\n\
        services = ctypes.c_uint.in_dll(system, 'bootstrap_port')\n\
        for name in ('org.chromium.Chromium.MachPortRendezvousServer', 'org.example.Another'):\n\
        \x20   name = f'{name}.{os.getpid()}'.encode()\n\
        \x20   port = ctypes.c_uint()\n\
        \x20   print(system.bootstrap_check_in(services, name, ctypes.byref(port)))\n\
        value, size = ctypes.c_int(), ctypes.c_size_t(4)\n\
        answer = ctypes.byref(value), ctypes.byref(size)\n\
        print(system.sysctlbyname(b'kern.hv_vmm_present', *answer, None, 0))\n\
        END";
    let take = json!({"command": format!("'{}'{script}", python.trim())});
    let turns = ["call_1", "call_2", "call_3"].map(|call| tool_call(call, "shell", &take));
    let turns = turns.into_iter().flat_map(|call| [call, text("Tried.")]);
    let server = ModelServer::start(turns.collect());
    let scratch = Scratch::new(&server.base_url);
    approve_the_browser_skill(&scratch);

    let run = output(scratch.run("Try.", &["--sandbox", "os"]));
    let again = output(scratch.resume(&["Try again."]));
    Pins::default().write(&pins_file(&scratch)).unwrap();
    let after_no = output(scratch.resume(&["Try once more."]));

    for ended in [run, again, after_no] {
        assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    }
    let printed = printed_by_calls(&scratch);
    // The three answers come last. Apple's python3 can print warnings of its own before them.
    let answers = |text: &str| -> Vec<String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let last = words.len().saturating_sub(3);
        words[last..].iter().map(ToString::to_string).collect()
    };
    let taken: Vec<Vec<String>> = printed.iter().map(|text| answers(text)).collect();
    let with_the_skill = vec!["0", NOT_PRIVILEGED, "0"];
    let without = vec![NOT_PRIVILEGED, NOT_PRIVILEGED, "-1"];
    assert_eq!(taken, [with_the_skill.clone(), with_the_skill, without]);
}
