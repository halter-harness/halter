//! The question about letting commands write in a folder outside the project.

use halter_core::unseen_characters::with_unseen_written_out;

use crate::ui::gate_question::{Asking, GateQuestion};

/// The first line, which says what happened.
const COULD_NOT_WRITE: &str = "A command could not write in this folder:";

/// What a yes covers.
const FOR_THE_SESSION: &str = "Let commands write there for the rest of this session?";

/// What a yes risks.
const WHAT_THEY_CAN_DO: &str = "They can then also change and delete the files in it and below it, \
    and a rewind does not bring those back.";

/// The answer that opens the folder.
pub(crate) const OPEN_IT: &str = "open it for this session";

/// The answer that does not.
pub(crate) const KEEP_IT_CLOSED: &str = "keep it closed";

/// The question about `folder`, in which the command of `call_id` could not write.
pub(crate) fn folder_question(call_id: &str, folder: &str) -> GateQuestion {
    let folder = with_unseen_written_out(folder).replace('\n', "\\n");
    GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::Folder,
        first_line: COULD_NOT_WRITE.to_owned(),
        short: folder.clone(),
        command: folder,
        hanging: 0,
        finding: FOR_THE_SESSION.to_owned(),
        reach: WHAT_THEY_CAN_DO.to_owned(),
        script_files: Vec::new(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    }
}

#[cfg(test)]
mod tests {
    use halter_core::approval::Question;

    use super::*;

    #[test]
    fn it_names_the_folder_with_nothing_hidden_and_says_how_far_a_yes_goes() {
        let asked = Question::Folder {
            folder: "/home/user/Desk\u{202e}top\nx".to_owned(),
        };
        let question = GateQuestion::new("call_1", &asked, "make", None, None);
        assert_eq!(question.command, "/home/user/Desk\\u{202e}top\\nx");
        assert_eq!(question.asking, Asking::Folder);
        assert_eq!(question.answers(), (OPEN_IT, KEEP_IT_CLOSED));
        assert!(question.reach.contains("delete the files in it"));
    }
}
