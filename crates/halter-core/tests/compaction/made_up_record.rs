//! A made-up record, built line by line, and what a digest makes of it.

use std::collections::BTreeMap;

use halter_core::active_path::active_path;
use halter_core::digest::{DigestNotes, SavedResult, ToDigest, digest};
use halter_core::event::Line;
use halter_core::user_check::check_now;
use serde_json::{Value, json};

pub(crate) const LONG_RUN_RECORD: &str = include_str!("../fixtures/long_run_record.jsonl");

/// A record in a workspace at `/work/shop`, built line by line.
pub(crate) struct Record {
    pub(crate) lines: Vec<Line>,
}

impl Record {
    pub(crate) fn new() -> Record {
        let first = LONG_RUN_RECORD
            .lines()
            .next()
            .expect("the fixture has lines");
        let mut first: Value = serde_json::from_str(first).expect("the line is JSON");
        first["workspace"] = json!("/work/shop");
        Record {
            lines: vec![serde_json::from_value(first).expect("it is a record line")],
        }
    }

    /// Adds a line and gives its number.
    pub(crate) fn add(&mut self, kind: &str, fields: Value) -> u64 {
        self.add_after(kind, fields, self.lines.len() as u64 - 1)
    }

    /// Adds a line that comes after the line `parent` in the conversation, and gives its number.
    pub(crate) fn add_after(&mut self, kind: &str, mut fields: Value, parent: u64) -> u64 {
        let seq = self.lines.len() as u64;
        fields["seq"] = json!(seq);
        fields["parent"] = json!(parent);
        fields["ts"] = json!("2027-01-10T09:00:00.000Z");
        fields["type"] = json!(kind);
        let line = serde_json::from_value(fields).expect("it is a record line");
        self.lines.push(line);
        seq
    }

    pub(crate) fn prompt(&mut self, text: &str) -> u64 {
        self.add("prompt_started", json!({"prompt": 1, "text": text}))
    }

    pub(crate) fn end_prompt(&mut self) -> u64 {
        let usage = json!({"input_tokens": 0, "cache_read_tokens": 0, "cache_write_tokens": 0,
            "output_tokens": 0});
        let totals = json!({"turns": 1, "usage": usage, "cost_usd": 0.0});
        let end = json!({"prompt": 1, "reason": "completed", "prompt_totals": totals,
            "session_totals": totals});
        self.add("prompt_ended", end)
    }

    pub(crate) fn reply(&mut self, stop: &str, blocks: &Value) -> u64 {
        let content = json!({"provider": "openai-compatible", "message": {"role": "assistant"}});
        let reply = json!({"turn": 1, "stop": stop, "blocks": blocks, "usage": null,
            "cost_usd": null, "model": "example-model-1", "provider_content": content});
        self.add("assistant_message", reply)
    }

    pub(crate) fn says(&mut self, text: &str) -> u64 {
        self.reply("end_turn", &json!([{"type": "text", "text": text}]))
    }

    pub(crate) fn asks_for(&mut self, tool: &str, input: &Value) {
        let call = json!([{"type": "tool_call", "id": "call_1", "name": tool, "input": input}]);
        self.reply("tool_use", &call);
    }

    pub(crate) fn starts(&mut self, tool: &str, input: &Value) -> u64 {
        let started = json!({"call_id": "call_1", "name": tool, "input": input,
            "before_sha256": null, "after_sha256": null});
        self.add("tool_call_started", started)
    }

    pub(crate) fn ends(&mut self, status: &str, exit_code: Option<i32>, output: &str) -> u64 {
        let finished = json!({"call_id": "call_1", "status": status, "output": output,
            "exit_code": exit_code, "duration_ms": 5, "bytes_left_out": 0});
        self.add("tool_call_finished", finished)
    }

    /// Runs `command` to its end and gives the call's number.
    pub(crate) fn run(&mut self, command: &str, exit_code: i32, output: &str) -> u64 {
        let input = json!({"command": command});
        self.asks_for("shell", &input);
        let number = self.starts("shell", &input);
        let output = format!("exit code {exit_code}\n{output}");
        self.ends("completed", Some(exit_code), &output);
        number
    }

    pub(crate) fn edit(&mut self, path: &str, status: &str, output: &str) -> u64 {
        let input = json!({"path": path, "old_text": "a", "new_text": "b"});
        self.asks_for("edit", &input);
        let number = self.starts("edit", &input);
        self.ends(status, None, output);
        number
    }

    pub(crate) fn check(&mut self, command: &str, exit_code: i32, output: &str) -> u64 {
        let number = self.add("check_started", json!({"command": command}));
        let output = format!("exit code {exit_code}\n{output}");
        let finished = json!({"status": "completed", "output": output, "exit_code": exit_code,
            "duration_ms": 5, "bytes_left_out": 0});
        self.add("check_finished", finished);
        number
    }

    /// Takes the conversation back to the line `target`, with nothing said about it.
    pub(crate) fn rewind_conversation(&mut self, target: u64) {
        let nothing = json!({"ignored_folders": [], "changed_large_files": [],
            "unreadable_files": [], "nested_repositories": [], "outside_folders": [],
            "more_paths": 0});
        let receipt = json!({"restored": [], "more_restored": 0, "left_alone": [],
            "more_left_alone": 0, "not_tracked": nothing, "repository": null, "outside": [],
            "network_known": true, "calls_without_checkpoint": 0, "files_untouched": null});
        let rewound = json!({"target": target, "kind": "conversation", "receipt": receipt,
            "message": null, "workspace_after": null, "closed_late": false});
        self.add("rewound", rewound);
        let line = self.lines.last_mut().expect("the line was added");
        line.parent = Some(target);
    }

    pub(crate) fn digest(&self, given: &Given) -> String {
        let path = active_path(&self.lines);
        digest(&ToDigest {
            number: 1,
            path: &path,
            after_seq: given.after_seq,
            through_seq: given.through_seq.unwrap_or(self.lines.len() as u64 - 1),
            changed: &given.changed,
            saved: &given.saved,
            check: check_now(&self.lines),
            notes: given.notes,
        })
    }

    /// The digest of all lines, with every result saved and no other fact known.
    pub(crate) fn whole(&self) -> String {
        self.digest(&Given {
            saved: self.all_saved(),
            ..Given::default()
        })
    }

    pub(crate) fn all_saved(&self) -> BTreeMap<u64, SavedResult> {
        self.lines
            .iter()
            .map(|line| (line.seq, SavedResult::Whole))
            .collect()
    }
}

/// What a digest is made with beside the record.
#[derive(Default)]
pub(crate) struct Given {
    pub(crate) after_seq: u64,
    pub(crate) through_seq: Option<u64>,
    pub(crate) changed: BTreeMap<u64, Vec<String>>,
    pub(crate) saved: BTreeMap<u64, SavedResult>,
    pub(crate) notes: Option<DigestNotes<'static>>,
}
