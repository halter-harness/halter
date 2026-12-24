//! The list of the calls an agent made, for the inspector of its work.

use crate::cut_text::last_lines;
use crate::digest::{called, end, set_in};
use crate::event::Line;
use crate::past_calls::{PastCall, past_calls};

/// How many characters of a command or of another call's input the list holds.
const CALL_CHARACTERS: usize = 400;

/// How many lines of a call's output it holds, and how many characters of them.
const OUTPUT_LINES: usize = 3;
const OUTPUT_CHARACTERS: usize = 600;

/// The most bytes of the list. At 4 bytes for a token, as every estimate here counts, that is 15,000
/// tokens.
const MOST_BYTES: usize = 60_000;

/// The calls that ran on `path`, oldest first, each with how it ended and the end of what it printed.
/// When there are too many, the oldest are left out and a line says how many.
pub(crate) fn what_ran(path: &[&Line]) -> String {
    let calls = past_calls(path);
    let items: Vec<String> = calls
        .values()
        .filter(|call| call.started)
        .map(item)
        .collect();
    let mut room = MOST_BYTES;
    let kept = items.iter().rev().take_while(|item| {
        let fits = item.len() <= room;
        room = room.saturating_sub(item.len());
        fits
    });
    let left_out = items.len() - kept.count();
    let list = items[left_out..].concat();
    match left_out {
        0 if list.is_empty() => "It ran nothing.".to_owned(),
        0 => list,
        1 => format!("1 earlier call is left out.\n{list}"),
        count => format!("{count} earlier calls are left out.\n{list}"),
    }
}

/// One call: what was called, how it ended unless it just worked, and the end of its output.
fn item(call: &PastCall<'_>) -> String {
    let (called, _) = called(call.block, CALL_CHARACTERS);
    let end = end(call).map_or_else(String::new, |end| format!(" → {end}"));
    // The first line of a command's output says how it ended.
    let output = match call.output.split_once('\n') {
        Some((_, rest)) if call.is_command() => rest,
        Some(_) | None if call.is_command() => "",
        Some(_) | None => call.output,
    };
    let output = last_lines(output, OUTPUT_LINES, OUTPUT_CHARACTERS).join("\n");
    let outside = if call.outside_text && !output.is_empty() {
        "    (a stranger can have written this)\n"
    } else {
        ""
    };
    format!("$ {called}{end}\n{outside}{}", set_in(&output))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::event::Entry;

    /// The lines of one reply that ran each of `calls`: its name, its input and its result line's
    /// status, exit code and output.
    fn lines(calls: &[(&str, serde_json::Value, &str, Option<i32>, &str)]) -> Vec<Line> {
        let blocks: Vec<_> = calls
            .iter()
            .enumerate()
            .map(|(id, (name, input, ..))| {
                json!({"type": "tool_call", "id": id.to_string(), "name": name, "input": input})
            })
            .collect();
        let mut entries = vec![
            json!({"type": "assistant_message", "turn": 1, "stop": "tool_use",
            "blocks": blocks, "model": "m",
            "provider_content": {"provider": "openai-compatible", "message": null}}),
        ];
        for (id, (name, input, status, exit_code, output)) in calls.iter().enumerate() {
            let id = id.to_string();
            entries.push(
                json!({"type": "tool_call_started", "call_id": id, "name": name,
                "input": input}),
            );
            entries.push(
                json!({"type": "tool_call_finished", "call_id": id, "status": status,
                "output": output, "exit_code": exit_code, "bytes_left_out": 0}),
            );
        }
        let line = |(seq, entry)| Line {
            seq,
            parent: None,
            ts: jiff::Timestamp::UNIX_EPOCH,
            entry: serde_json::from_value::<Entry>(entry).expect("the line is valid"),
        };
        (1..).zip(entries).map(line).collect()
    }

    fn list(calls: &[(&str, serde_json::Value, &str, Option<i32>, &str)]) -> String {
        what_ran(&lines(calls).iter().collect::<Vec<_>>())
    }

    #[test]
    fn each_call_has_its_end_and_the_last_lines_it_printed() {
        let make = json!({"command": "make test"});
        let edit = json!({"path": "a.py", "old_text": "x", "new_text": "y"});
        let list = list(&[
            (
                "shell",
                make.clone(),
                "completed",
                Some(0),
                "exit code 0\n1\n2\n\n3\n4\n",
            ),
            (
                "shell",
                make.clone(),
                "completed",
                Some(2),
                "exit code 2\nbad\n",
            ),
            ("shell", make, "completed", Some(0), "exit code 0"),
            ("edit", edit, "failed", None, "old_text is not in a.py"),
        ]);
        let expected = "$ make test\n    2\n    3\n    4\n\
             $ make test → exit 2\n    bad\n\
             $ make test\n\
             $ edit \"a.py\" → failed\n    old_text is not in a.py\n";
        assert_eq!(list, expected);
        assert_eq!(what_ran(&[]), "It ran nothing.");
    }

    #[test]
    fn text_from_outside_is_marked_as_that() {
        let input = json!({"query": "dates"});
        let mut lines = lines(&[("web_search", input, "completed", None, "one page\nfound it")]);
        if let Entry::ToolCallFinished { outside_text, .. } = &mut lines[2].entry {
            *outside_text = true;
        }
        let list = what_ran(&lines.iter().collect::<Vec<_>>());
        let expected = "    (a stranger can have written this)\n    one page\n    found it\n";
        assert!(list.ends_with(expected), "{list}");
    }

    #[test]
    fn a_long_command_keeps_400_characters() {
        let command = format!("echo {}", "x".repeat(1000));
        let input = json!({"command": command});
        let list = list(&[("shell", input, "completed", Some(0), "exit code 0")]);
        assert_eq!(list.trim_end().chars().count(), "$ ".len() + 400);
    }

    #[test]
    fn the_oldest_calls_are_left_out_of_a_list_with_no_room_for_all() {
        let input = |number: usize| json!({"command": format!("{number:0>400}")});
        // One item is 2 characters, the command and a line end, so 148 of them fit.
        let calls: Vec<_> = (1..=149)
            .map(|number| ("shell", input(number), "completed", Some(0), "exit code 0"))
            .collect();
        assert_eq!(list(&calls[1..]).len(), 148 * 403);
        let text = list(&calls);
        let start = format!("1 earlier call is left out.\n$ {:0>400}\n", 2);
        assert!(text.starts_with(&start), "{}", &text[..500]);
        let twice = [calls.clone(), calls].concat();
        assert!(list(&twice).starts_with("150 earlier calls are left out.\n"));
    }
}
