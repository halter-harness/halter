//! The question about copying a file out of the project.

use halter_core::approval::Finding;
use halter_core::copy_out::{COPY_OUT, CopyInput};
use halter_core::unseen_characters::with_unseen_written_out;

use crate::ui::gate_question::{Asking, GateQuestion};

/// The first line, which says what Halter would do.
const COPIES: &str = "Halter wants to copy a file out of the project:";

/// What a yes covers.
const ONE_FILE: &str = "Commands can't write there, so Halter would copy this one file. It never \
    replaces a file.";

/// What stays as it is after a yes.
pub(crate) const WHAT_STAYS: &str = "The folder stays closed to commands, and the copy is not made \
    executable. A rewind does not take it back.";

/// As [`WHAT_STAYS`], where a key opens the folder instead, with what that key risks.
const WHAT_STAYS_OR_OPENS: &str = "The copy is not made executable, and a rewind does not take it \
    back. After s, commands can also change and delete the files there.";

/// The question about the call `call_id` to the tool `name`, or none when it is about another tool.
/// `input` is what the model gives it, as JSON.
pub(crate) fn copy_question(
    call_id: &str,
    name: &str,
    findings: &[Finding],
    input: &str,
) -> Option<GateQuestion> {
    if name != COPY_OUT {
        return None;
    }
    let CopyInput { from, to } = serde_json::from_str(input).ok()?;
    let line = |text: &str| with_unseen_written_out(text).replace('\n', "\\n");
    let (from, to) = (line(&from), line(&to));
    let opens = findings.iter().find_map(|finding| match finding {
        Finding::CopiesOut { opens } => opens.clone(),
        _ => None,
    });
    let reach = match opens {
        Some(_) => WHAT_STAYS_OR_OPENS,
        None => WHAT_STAYS,
    };
    Some(GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::Copy,
        first_line: COPIES.to_owned(),
        short: format!("{from} to {to}"),
        command: format!("{from}\nto {to}"),
        hanging: 0,
        finding: ONE_FILE.to_owned(),
        reach: reach.to_owned(),
        script_files: Vec::new(),
        files: Vec::new(),
        opens,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_names_the_file_and_the_place_with_nothing_hidden() {
        let input = r#"{"from": "out/report.pdf", "to": "~/Desktop/re\u202eport\n.pdf"}"#;
        let question = copy_question("call_1", COPY_OUT, &[], input).unwrap();
        assert_eq!(
            question.command,
            "out/report.pdf\nto ~/Desktop/re\\u{202e}port\\n.pdf"
        );
        assert_eq!(question.answers(), ("copy this one file", "don't copy it"));
        assert_eq!(copy_question("call_1", "files__copy", &[], input), None);
    }
}
