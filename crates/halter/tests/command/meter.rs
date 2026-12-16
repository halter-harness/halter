//! The meter: its line for each model call in the plain log, and `halter meter` on a session.

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, last_error_line, output};

const TASK: &str = "say hello";

/// Every reply from the stand-in server reports 1,000 input tokens and 50 output tokens, which
/// at the scratch profile's prices is $0.0005 + $0.0001.
const ONE_CALL: &str = "request 1,000  cache 0%  output 50  $0.0006";

#[test]
fn halter_meter_prints_every_call_and_the_totals() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    let first = output(scratch.run(TASK, &["--output", "json"]));
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));
    let again = output(scratch.resume(&["say it again"]));
    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let id = scratch.session_id();
    let sessions = scratch.sessions();

    let shown =
        output(scratch.halter(&["meter", &id, "--session-dir", sessions.to_str().unwrap()]));

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    assert_eq!(
        String::from_utf8(shown.stdout.clone()).unwrap(),
        format!(
            "prompt 1\n\
             turn 1  {ONE_CALL}  session $0.0006\n\
             prompt 2\n\
             turn 1  {ONE_CALL}  session $0.0012\n\
             total  2 calls  request 2,000  output 100  $0.0012  0 cold\n"
        )
    );
    assert_eq!(
        last_error_line(&shown),
        format!("halter: 2 model calls in session {id}")
    );
}

#[test]
fn the_plain_log_after_a_resume_counts_the_session_cost_from_its_start() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    let first = output(scratch.run(TASK, &[]));
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));
    let first_log = String::from_utf8(first.stdout).unwrap();
    assert!(
        first_log.contains(&format!("\nturn 1  {ONE_CALL}  session $0.0006\n")),
        "{first_log}"
    );
    // One meter line for the one call, not one after every line that follows it.
    assert_eq!(first_log.matches(ONE_CALL).count(), 1, "{first_log}");

    let again = output(scratch.resume(&["say it again"]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let log = String::from_utf8(again.stdout).unwrap();
    assert!(
        log.contains(&format!(
            "Hello again.\nturn 1  {ONE_CALL}  session $0.0012\n"
        )),
        "{log}"
    );
}

#[test]
fn halter_meter_on_a_session_that_does_not_exist_cannot_run() {
    let scratch = Scratch::new("http://localhost:9");
    let sessions = scratch.sessions();

    let shown = output(scratch.halter(&[
        "meter",
        "no-such-session",
        "--session-dir",
        sessions.to_str().unwrap(),
    ]));

    assert_eq!(shown.status.code(), Some(2));
    assert!(
        last_error_line(&shown).starts_with("halter: no session at "),
        "{}",
        last_error_line(&shown)
    );
}
