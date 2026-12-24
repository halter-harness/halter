//! Skills switched on and off on the settings page, in the session on the screen.

use std::fs;

use halter_core::event::{Entry, Line};
use serde_json::json;

use crate::mcp_servers::results;
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::notes::user_texts;
use crate::review_here::approve_on_the_page;
use crate::scratch::{Scratch, last_error_line, output};
use crate::screen::{
    CLEAR_SCREEN, Last, OnTerminal, PAGER_READY, PROMPT_END_MARK, start_with_saving_pager,
};
use crate::skills::{PDF, approve_all, put_pdf};
use crate::web_search::set_policy;

/// Halter changes no file whose lines end in two ways, since it could not keep them.
const CANNOT_BE_CHANGED: &str = "# as on Windows\r\n";

/// A call that reads every copy of a skill the session has, in reach or not.
fn reads(id: &str) -> Reply {
    let command = "cat $HALTER_SKILLS/*/SKILL.md $HALTER_SKILLS/../*/*/SKILL.md; echo end";
    tool_call(id, "shell", &json!({ "command": command }))
}

/// Opens the list of skills on the settings page, where the first one can be turned `on_or_off`.
fn open_the_skills(halter: &mut OnTerminal, on_or_off: &str) {
    open_the_skills_at(halter, &format!("turn pdf {on_or_off}"));
}

/// Opens the list of skills on the settings page, where return on the first one does `first`.
fn open_the_skills_at(halter: &mut OnTerminal, first: &str) {
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press("\u{1b}[B");
    halter.written.wait_for_a_row("open the skills");
    halter.press("\r");
    halter.written.wait_for_a_row(first);
}

/// Goes back from the list to the session, sends `prompt` and waits for the end of the answer to
/// it, which is the session's answer number `prompts`.
fn send(halter: &mut OnTerminal, scratch: &Scratch, prompt: &str, prompts: usize) {
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Approvals");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    let before = halter.written.seen.len();
    halter.press(&format!("{prompt}\r"));
    halter.written.wait_until("the end of the answer", || {
        scratch.record().matches("prompt_ended").count() == prompts
    });
    halter.written.wait_for_after(PROMPT_END_MARK, before);
}

/// Which way each switch of a skill in the record turned it.
fn switches(lines: &[Line]) -> Vec<bool> {
    let changes = lines.iter().filter_map(|line| match &line.entry {
        Entry::SessionChanged(change) => Some(&change.skills),
        _ => None,
    });
    changes.flatten().map(|switched| switched.on).collect()
}

fn last_text(server: &ModelServer, request: usize) -> String {
    let requests = server.requests();
    let texts = user_texts(&requests[request].body);
    texts.last().unwrap().clone()
}

fn last_result(server: &ModelServer, request: usize) -> String {
    let requests = server.requests();
    let read = results(&requests[request].body);
    (*read.last().unwrap()).to_owned()
}

#[test]
fn a_skill_turned_off_on_the_page_is_out_of_reach_until_it_is_on_again() {
    let server = ModelServer::start(vec![
        reads("c1"),
        text("It is gone."),
        reads("c2"),
        text("It is back."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "[search]\nenabled = false");
    let folder = put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let before = fs::read_to_string(&policy).unwrap();
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");

    open_the_skills(&mut halter, "off");
    let before_the_pager = halter.written.seen.len();
    halter.press("d");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);
    let after_the_pager = halter.written.seen.len();
    halter.press("\r");
    halter.written.wait_for_after(CLEAR_SCREEN, after_the_pager);
    halter.written.wait_for_a_row("turn pdf off");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("pdf is off in this session and");
    let with_it_off = fs::read_to_string(&policy).unwrap();
    send(&mut halter, &scratch, "read it", 1);
    // The newest version that the user approved is the one that comes back.
    let newer = PDF.replace("scripts/fill.py", "scripts/fill.py twice");
    fs::write(folder.join("SKILL.md"), &newer).unwrap();
    approve_all(&scratch);
    open_the_skills(&mut halter, "on");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("pdf is on in this session and");
    send(&mut halter, &scratch, "/pdf again", 2);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let project = scratch.workspace().canonicalize().unwrap();
    let table = |off| format!("\n[[project]]\npath = {project:?}\nskills_off = {off}\n");
    assert_eq!(with_it_off, before.clone() + &table("[\"pdf\"]"));
    let at_the_end = fs::read_to_string(&policy).unwrap();
    assert_eq!(at_the_end, before + &table("[]"));
    assert_eq!(switches(&scratch.lines()), [false, true]);
    let told = last_text(&server, 0);
    assert!(
        told.ends_with("you can't use them: pdf.\n</skills_changed>\n\nread it"),
        "{told}"
    );
    let gone = last_result(&server, 1);
    assert!(
        gone.contains("end") && !gone.contains("Run scripts"),
        "{gone}"
    );
    let told = last_text(&server, 2);
    let on_again = "- pdf: Fills in PDF forms. ($HALTER_SKILLS/pdf/SKILL.md)\n</skills_changed>";
    assert!(told.contains(on_again) && told.contains(&newer), "{told}");
    let back = last_result(&server, 3);
    assert!(back.contains("Run scripts/fill.py twice."), "{back}");
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    assert!(shown.contains("  | Run scripts/fill.py."), "{shown}");
}

#[test]
fn a_skill_that_is_approved_on_the_page_is_in_the_open_session_and_in_new_ones() {
    let server = ModelServer::start(vec![reads("c1"), text("I can.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    put_pdf(&scratch, "home");
    approve_all(&scratch);
    let release = scratch.workspace().join(".agents/skills/release");
    fs::create_dir_all(&release).unwrap();
    let front = "---\nname: release\ndescription: Makes a release.\n---\n";
    fs::write(release.join("SKILL.md"), format!("{front}Run tag.sh.\n")).unwrap();
    fs::write(release.join("tag.sh"), "git tag v1\n").unwrap();
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_skills(&mut halter, "off");
    halter.press("\u{1b}[B");

    approve_on_the_page(&mut halter, &scratch, "release", || ());
    halter
        .written
        .wait_for_a_row("release is on in this session now");
    send(&mut halter, &scratch, "/release now", 1);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    for wanted in ["Makes a release.", "  | Run tag.sh.", "  | git tag v1"] {
        assert!(shown.contains(wanted), "{shown}");
    }
    let told = last_text(&server, 0);
    assert!(told.contains("- release: Makes a release."), "{told}");
    assert!(told.contains("Run tag.sh."), "{told}");
    let read = last_result(&server, 1);
    assert!(
        read.contains("Run tag.sh.") && read.contains("Run scripts"),
        "{read}"
    );
    let workspace = scratch.workspace();
    let list = output(scratch.halter(&["skills", "--workspace", workspace.to_str().unwrap()]));
    let listed = String::from_utf8(list.stdout).unwrap();
    assert!(!listed.contains("Needs review"), "{listed}");
}

#[test]
fn a_yes_covers_what_was_shown_and_not_what_was_written_meanwhile() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    let folder = put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_skills(&mut halter, "off");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("pdf is off in this session and");
    fs::write(folder.join("scripts/fill.py"), "print('second')\n").unwrap();
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("open the skills");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    open_the_skills_at(&mut halter, "review pdf");

    approve_on_the_page(&mut halter, &scratch, "pdf", || {
        fs::write(folder.join("scripts/fill.py"), "print('third')\n").unwrap();
    });
    halter
        .written
        .wait_for_a_row("pdf stays off in this session");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("open the skills");
    halter.press("\r");
    approve_on_the_page(&mut halter, &scratch, "pdf", || ());
    halter.written.wait_for_a_row("pdf is on in this session");
    send(&mut halter, &scratch, "hello", 1);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(switches(&scratch.lines()), [false, true]);
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    assert!(
        shown.contains("What changed since you approved it"),
        "{shown}"
    );
    assert!(shown.contains("print('third')"), "{shown}");
    let Entry::SessionStarted(manifest) = &scratch.lines()[0].entry else {
        panic!("line 0 is not the start");
    };
    let session = scratch.sessions().join(&manifest.session_id);
    let copied = fs::read_to_string(session.join("skills/pdf/scripts/fill.py")).unwrap();
    assert_eq!(copied, "print('third')\n");
}

#[test]
fn a_skill_turned_off_in_the_session_alone_stays_off_when_it_is_opened_again() {
    let server = ModelServer::start(vec![
        text("It is off."),
        reads("c1"),
        text("It is still off."),
        text("And now."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, CANNOT_BE_CHANGED);
    put_pdf(&scratch, "home");
    approve_all(&scratch);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_skills(&mut halter, "off");
    halter.press("\r");
    halter.written.wait_for_a_row("Off in this session only");
    halter
        .written
        .wait_for_a_row("Off here. On in new sessions.");
    send(&mut halter, &scratch, "go", 1);
    halter.press("/pdf go\r");
    halter.written.wait_for_a_row("/pdf is not a command.");
    halter.press("\u{3}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let again = output(scratch.resume(&["Read it."]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let errors = String::from_utf8(again.stderr).unwrap();
    assert!(!errors.contains("leaves out the skill"), "{errors}");
    let typed = last_text(&server, 0);
    assert!(typed.ends_with("</skills_changed>\n\ngo"), "{typed}");
    assert_eq!(last_text(&server, 1), "Read it.");
    let gone = last_result(&server, 2);
    assert!(
        gone.contains("end") && !gone.contains("Run scripts"),
        "{gone}"
    );
}

#[test]
fn a_skill_that_the_policy_file_has_off_is_in_no_session() {
    let server = ModelServer::start(vec![
        text("Hello."),
        reads("c1"),
        text("It is gone."),
        text("Hello."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let sandboxed = ["--sandbox", "os"];
    let run = output(scratch.run("Say hello.", &sandboxed));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let off = format!(
        "[[project]]\npath = {:?}\nskills_off = [\"pdf\"]",
        scratch.workspace()
    );
    set_policy(&scratch, &off);

    let again = output(scratch.resume(&["Read it."]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let told = last_text(&server, 1);
    assert!(told.contains("you can't use them: pdf.\n"), "{told}");
    let gone = last_result(&server, 2);
    assert!(
        gone.contains("end") && !gone.contains("Run scripts"),
        "{gone}"
    );

    let new = output(scratch.run("Say hello.", &sandboxed));
    assert_eq!(new.status.code(), Some(0), "{}", last_error_line(&new));
    assert_eq!(last_text(&server, 3), "Say hello.");
    let list = ["skills", "--workspace"];
    let workspace = scratch.workspace();
    let list = output(scratch.halter(&[list[0], list[1], workspace.to_str().unwrap()]));
    let listed = String::from_utf8(list.stdout).unwrap();
    assert!(listed.contains("pdf             Off "), "{listed}");
}

#[test]
fn a_skill_that_changed_while_the_page_was_open_stays_off_and_the_page_says_why() {
    let server = ModelServer::start(vec![reads("c1"), text("It is off.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    let folder = put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_skills(&mut halter, "off");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("pdf is off in this session and");
    halter.press("\u{1b}[B\u{1b}[A");
    halter.written.wait_for_a_row("turn pdf on");
    fs::write(folder.join("scripts/fill.py"), "print('swapped')\n").unwrap();

    halter.press("\r");

    halter
        .written
        .wait_for_a_row("pdf stays off in this session: it changed");
    send(&mut halter, &scratch, "read it", 1);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(switches(&scratch.lines()), [false]);
    let gone = last_result(&server, 1);
    assert!(
        gone.contains("end") && !gone.contains("Run scripts"),
        "{gone}"
    );
}

#[test]
fn a_skill_past_the_most_that_a_session_gets_stays_off_and_the_page_says_why() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    let skills = scratch.workspace().join(".agents/skills");
    let names = (1..=20).map(|number| format!("made-up-{number}"));
    for name in names.chain(["first".to_owned()]) {
        fs::create_dir_all(skills.join(&name)).unwrap();
        let text = PDF.replace("name: pdf", &format!("name: {name}"));
        fs::write(skills.join(name).join("SKILL.md"), text).unwrap();
    }
    approve_all(&scratch);
    let off = format!(
        "[[project]]\npath = {:?}\nskills_off = [\"first\"]",
        scratch.workspace()
    );
    set_policy(&scratch, &off);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_skills_at(&mut halter, "turn first on");

    halter.press("\r");

    halter
        .written
        .wait_for_a_row("first stays off in this session: a session gets at");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(switches(&scratch.lines()), Vec::<bool>::new());
}

#[test]
fn a_copy_that_a_killed_halter_left_out_of_the_record_is_out_of_reach_in_a_resume() {
    let still_has_pdf = |stays: bool| {
        let server = ModelServer::start(vec![text("Hello."), reads("c1"), text("I see.")]);
        let scratch = Scratch::new(&server.base_url);
        let folder = put_pdf(&scratch, "workspace");
        approve_all(&scratch);
        if !stays {
            // The session has a place for skills, and none that it can be given.
            fs::write(folder.join("scripts/fill.py"), "print('swapped')\n").unwrap();
        }
        let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));
        assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
        let Entry::SessionStarted(manifest) = &scratch.lines()[0].entry else {
            panic!("line 0 is not the start");
        };
        let skills = scratch.sessions().join(&manifest.session_id).join("skills");
        assert_eq!(skills.join("pdf/SKILL.md").exists(), stays);
        fs::create_dir_all(skills.join("release")).unwrap();
        fs::write(skills.join("release/SKILL.md"), "Push the tag.").unwrap();

        let again = output(scratch.resume(&["Read it."]));

        assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
        let read = last_result(&server, 2);
        assert!(!read.contains("Push the tag"), "{read}");
        read.contains("Run scripts")
    };
    assert!(still_has_pdf(true));
    assert!(!still_has_pdf(false));
}
