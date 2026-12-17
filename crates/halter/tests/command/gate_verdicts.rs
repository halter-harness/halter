//! `halter gate-verdicts`, the hidden command that prints the gate's verdict on each command.

use std::io::Write;
use std::process::Stdio;

use crate::scratch::{Scratch, finish, last_error_line};

fn verdicts(scratch: &Scratch, input: &str, environment: &[(&str, &str)]) -> std::process::Output {
    let mut command = scratch.halter(&["gate-verdicts"]);
    command.envs(environment.iter().copied());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    finish(child)
}

#[test]
fn each_command_gets_one_verdict_line() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let input = "\"ls -la\"\n\"terraform destroy\"\n\"$tool x\"\n\"psql -c 'DROP TABLE t'\"\n";

    let shown = verdicts(&scratch, input, &[("PGHOST", "db.example")]);

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    assert_eq!(
        String::from_utf8(shown.stdout.clone()).unwrap(),
        "{\"verdict\":\"clear\"}\n\
         {\"verdict\":\"findings\",\"findings\":[{\"finding\":\"listed\",\"effect\":\"infrastructure_teardown\",\"words\":[\"terraform\",\"destroy\"]}]}\n\
         {\"verdict\":\"findings\",\"findings\":[{\"finding\":\"unreadable\",\"reason\":\"word_not_literal\"}]}\n\
         {\"verdict\":\"findings\",\"findings\":[{\"finding\":\"listed\",\"effect\":\"database_wipe\",\"words\":[\"psql\",\"-c\",\"DROP TABLE t\"]}]}\n"
    );
    assert_eq!(last_error_line(&shown), "halter: 4 commands read");
}

#[test]
fn a_line_that_is_not_a_json_string_stops_the_command() {
    let scratch = Scratch::new("http://127.0.0.1:9");

    let shown = verdicts(&scratch, "\"ls\"\nls\n", &[]);

    assert_eq!(shown.status.code(), Some(2), "{}", last_error_line(&shown));
    assert_eq!(
        String::from_utf8(shown.stdout.clone()).unwrap(),
        "{\"verdict\":\"clear\"}\n"
    );
    assert_eq!(
        last_error_line(&shown),
        "halter: line 2 is not a JSON string"
    );
}
