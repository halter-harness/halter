//! Saves what a compaction takes out of the model's view as files, so that the model can look back.

use std::collections::{BTreeMap, BTreeSet};

use crate::digest::SavedResult;
use crate::event::{Entry, Line};
use crate::past_calls::past_calls;
use crate::tool::output_file::{OUTPUTS_FOLDER, OutputFolder, file_name};
use crate::tool::shell::LEFT_OUT_PART_SAVED_LINE;
use crate::user_words::drops_a_text;

/// What is in the outputs folder of the turns that leave the model's view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedResults {
    /// What is saved of each call's result, by the call's number. A call that is not here has no
    /// file.
    pub results: BTreeMap<u64, SavedResult>,
    /// The numbers of the user's messages that have a file.
    pub messages: BTreeSet<u64>,
}

/// Saves the results of the calls that leave the model's view, which are those with a result after
/// the line `after_seq` and up to `through_seq`, and each of the user's messages up to there that is
/// longer than `most_characters` or came with the text of a file that has no copy.
///
/// Each file is `<number>.txt`, with the text as the record holds it. The full output of a long
/// command has its file already and keeps it. A call that never ran gets none, since the digest says
/// all of it. What can't be saved is left out of the answer, and the rest is saved. Doing it again
/// changes nothing, so a session that stopped part way starts over. It waits for the disk.
pub fn save_results(
    outputs: &OutputFolder,
    path: &[&Line],
    after_seq: u64,
    through_seq: u64,
    most_characters: usize,
) -> SavedResults {
    let calls = past_calls(path);
    let mut saved = SavedResults::default();
    for line in path.iter().filter(|line| line.seq <= through_seq) {
        match &line.entry {
            Entry::PromptStarted { text, attached, .. }
            | Entry::UserMessage { text, attached, .. } => {
                let is_long = text.chars().count() > most_characters;
                let is_needed = is_long || drops_a_text(text, attached);
                if is_needed && is_saved(outputs, line.seq, text) {
                    saved.messages.insert(line.seq);
                }
            }
            Entry::ToolCallFinished {
                output,
                output_file,
                bytes_left_out,
                ..
            } if line.seq > after_seq => {
                let Some(call) = calls.get(&line.seq).filter(|call| call.started) else {
                    continue;
                };
                let number = call.number;
                let name = file_name(number);
                let has_own_file = output_file.as_deref()
                    == Some(format!("{OUTPUTS_FOLDER}/{name}").as_str())
                    && outputs.path().join(&name).is_file();
                let result = if has_own_file {
                    let is_whole = !output.contains(&part_is_in(number));
                    Some(whole_if(is_whole))
                } else {
                    is_saved(outputs, number, output).then(|| whole_if(*bytes_left_out == 0))
                };
                if let Some(result) = result {
                    saved.results.insert(number, result);
                }
            }
            _ => {}
        }
    }
    saved
}

fn is_saved(outputs: &OutputFolder, number: u64, text: &str) -> bool {
    outputs
        .save_once(&file_name(number), text.as_bytes())
        .is_ok()
}

/// How the shown part of an output ends when a limit stopped the saving of the rest.
fn part_is_in(number: u64) -> String {
    let (_, end) = LEFT_OUT_PART_SAVED_LINE
        .split_once("{saved}")
        .unwrap_or_default();
    end.replace("{file}", &file_name(number))
}

fn whole_if(is_whole: bool) -> SavedResult {
    if is_whole {
        SavedResult::Whole
    } else {
        SavedResult::Part
    }
}
