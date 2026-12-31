//! What becomes of digests once all of them take too much room.

use std::collections::{BTreeMap, BTreeSet};

use halter_core::compacted_line::compacted_line;
use halter_core::compaction::{Compaction, Due, due_before_turn};
use halter_core::event::{CompactionCause, Entry};
use halter_core::saved_results::SavedResults;
use serde_json::json;

use crate::made_up_record::Record;

impl Record {
    fn notes(&mut self, text: &str) {
        let notes = json!({"model": "example-model-1", "text": text, "usage": null,
            "cost_usd": null, "failure": null});
        self.add("notes_written", notes);
    }

    /// Takes everything so far out of the model's view in a session that is kept under `limit`
    /// tokens. Gives the new digest, and the older ones that were shortened by their lines.
    fn compact_all(
        &mut self,
        limit: u64,
        changed: &BTreeMap<u64, Vec<String>>,
    ) -> (String, BTreeMap<u64, String>) {
        let through = |line: &Entry| match line {
            Entry::Compacted { through_seq, .. } => Some(*through_seq),
            _ => None,
        };
        let before = self
            .lines
            .iter()
            .rev()
            .find_map(|line| through(&line.entry));
        self.compact_due(
            &Compaction {
                because: CompactionCause::Limit,
                limit,
                after_seq: before.unwrap_or(0),
                through_seq: self.lines.len() as u64 - 1,
                tokens_before: 9,
                bytes_removed: 9,
            },
            changed,
        )
    }

    fn compact_due(
        &mut self,
        due: &Compaction,
        changed: &BTreeMap<u64, Vec<String>>,
    ) -> (String, BTreeMap<u64, String>) {
        let saved = SavedResults {
            results: self.all_saved(),
            messages: BTreeSet::new(),
        };
        let entry = compacted_line(&self.lines, due, changed, &saved);
        let mut line = serde_json::to_value(&entry).expect("a line converts to JSON");
        let digest = line["digest"].as_str().expect("it is a text").to_owned();
        let kind = line["type"].take();
        self.add(kind.as_str().expect("it is a text"), line);
        let Entry::Compacted { shortened, .. } = entry else {
            panic!("it is another line");
        };
        let shortened = shortened.into_iter().map(|one| (one.seq, one.digest));
        (digest, shortened.collect())
    }
}

/// A limit under which nothing is shortened.
const NO_HURRY: u64 = 1_000_000;

const ONLY_ENDINGS: &str = r#"Digest 1, shortened. Halter wrote this from its record of #1 to #218. The turns themselves are gone from view. Each result of a call that ran is a file: $HALTER_OUTPUTS/<number>.txt

What ran
Not listed: 60 calls that worked, with no file known to have changed.
What you said in between is left out, and so is what the calls that failed answered.
#210 make test && rm -r out → exit 2
    changed "out/log"
#214 crm__add {"name":"Ada"} → ok
#216 the user's check `make test` → exit 1

Files that calls that worked have changed
"a, b.py": #183
"src/dates.py": #183, #186, #189, #192, #195, #198, #201, #204, #207

Where things stood at #218
3 files changed: "a, b.py", "out/log", "src/dates.py"
Not known: what 61 calls changed, since there was no snapshot
Last run failed: #210

The model's notes on these turns are left out.
"#;

/// A stretch of work with everything that a digest lists, and what its calls changed.
fn work(record: &mut Record) -> BTreeMap<u64, Vec<String>> {
    let mut changed = BTreeMap::new();
    record.prompt("Count whole days.");
    for file in 0..60 {
        record.run(
            &format!("cat {} | grep {file}", "dates.py ".repeat(9)),
            0,
            "",
        );
    }
    let formats = record.run("make format", 0, "");
    changed.insert(
        formats,
        vec!["src/dates.py".to_owned(), "a, b.py".to_owned()],
    );
    for _ in 0..8 {
        record.edit("/work/shop/src/dates.py", "completed", "edited");
    }
    let fails = record.run("make test && rm -r out", 2, "one\ntwo");
    changed.insert(fails, vec!["out/log".to_owned()]);
    record.says(&"Whole days are meant. ".repeat(60));
    record.asks_for("crm__add", &json!({"name": "Ada"}));
    record.starts("crm__add", &json!({"name": "Ada"}));
    record.ends("completed", None, "added");
    record.check("make test", 1, "days is 3");
    record.notes(&"Next: docs. ".repeat(240));
    changed
}

#[test]
fn an_older_digest_loses_first_what_a_later_turn_needs_least() {
    let shortened_at = |limit: u64| {
        let mut record = Record::new();
        let changed = work(&mut record);
        record.compact_all(NO_HURRY, &changed);
        record.says("Done.");
        let (_, mut shortened) = record.compact_all(limit, &BTreeMap::new());
        shortened.pop_first().map(|(_, digest)| digest)
    };
    let mut texts: Vec<String> = (1..200)
        .rev()
        .filter_map(|tenth| shortened_at(tenth * 100))
        .collect();
    texts.dedup();
    let holds = |text: &String| {
        [
            "\n#3 cat ",
            "    Next: docs.",
            "\n#186 edit ",
            "    Whole days are meant.",
            "Where things stood",
        ]
        .map(|part| text.contains(part))
    };
    let expected = [
        [false, true, true, true, true],
        [false, false, true, true, true],
        [false, false, false, true, true],
        [false, false, false, false, true],
        [false; 5],
    ];
    assert_eq!(texts.iter().map(holds).collect::<Vec<_>>(), expected);
    assert_eq!(texts[3], ONLY_ENDINGS);
    assert_eq!(
        texts[4],
        "Digest 1, shortened to this line: #1 to #218, 71 calls, of which 1 did not work.\n"
    );
}

#[test]
fn a_digest_that_was_shortened_when_it_was_new_is_read_back_whole() {
    let compacted_at = |limit: u64| {
        let mut record = Record::new();
        let changed = work(&mut record);
        let (digest, _) = record.compact_all(limit, &changed);
        record.says("Done.");
        (digest, record)
    };
    let mut first: Vec<(String, u64)> = (1..200)
        .rev()
        .map(|tenth| (compacted_at(tenth * 100).0, tenth * 100))
        .collect();
    first.dedup_by(|one, other| one.0 == other.0);
    let line = first.pop().expect("the lowest limits give one line").0;
    assert!(line.contains("shortened to this line"), "{line}");
    assert_eq!(first.len(), 5, "the whole digest and four shorter ones");
    for (digest, limit) in first {
        let reached = (1..200).any(|tenth| {
            let (_, mut record) = compacted_at(limit);
            let (_, mut shortened) = record.compact_all(tenth * 100, &BTreeMap::new());
            let now = shortened.pop_first();
            now.map_or_else(|| digest.clone(), |(_, digest)| digest) == ONLY_ENDINGS
        });
        assert!(reached, "{digest}");
    }
}

#[test]
fn a_shortened_digest_does_not_promise_files_that_were_never_written() {
    const EACH: &str = "Each result of a call that ran is a file";
    const NOT_EVERY: &str = "Not every result could be saved. One that was is a file";
    for (lacks_one, says, not) in [(false, EACH, NOT_EVERY), (true, NOT_EVERY, EACH)] {
        // Shortened later, and shortened as soon as it was written.
        for limit in [NO_HURRY, 8_000] {
            let mut record = Record::new();
            let changed = work(&mut record);
            if lacks_one {
                record.unsaved.insert(6);
            }
            let (own, _) = record.compact_all(limit, &changed);
            record.says("Done.");
            let (_, shortened) = record.compact_all(3_000, &BTreeMap::new());
            let digest = text_of(&shortened, 1).expect("it is shortened");
            assert!(digest.contains(says) && !digest.contains(not), "{digest}");
            if limit == NO_HURRY {
                assert!(own.contains(EACH), "{own}");
                assert_eq!(own.contains("    its result is not saved\n"), lacks_one);
            } else {
                assert!(own.contains(says) && !own.contains(not), "{own}");
            }
        }
    }
}

/// Digests of 3,000 bytes and a little more, each of ten commands and the notes `notes`, all but the
/// last with nothing shortened. The last one is written under `limit`.
fn digests(count: usize, notes: &str, limit: u64) -> (Vec<String>, BTreeMap<u64, String>) {
    let mut record = Record::new();
    let mut written = Vec::new();
    let mut shortened = BTreeMap::new();
    for number in 1..=count {
        record.prompt("Go on.");
        for _ in 0..10 {
            record.run(&"cat dates.py ".repeat(8), 0, "");
        }
        record.notes(notes);
        let limit = if number == count { limit } else { NO_HURRY };
        let (digest, shorter) = record.compact_all(limit, &BTreeMap::new());
        written.push(digest);
        shortened = shorter;
    }
    (written, shortened)
}

#[test]
fn digests_that_take_a_fifth_of_the_limit_stay_as_they_are() {
    let (whole, _) = digests(3, "Next: docs.", NO_HURRY);
    // A token counts as four bytes, so a fifth of the limit is 4/5 of it in bytes.
    let bytes: usize = whole.iter().map(String::len).sum();
    let limit = (bytes as u64 * 5).div_ceil(4);
    let (written, shortened) = digests(3, "Next: docs.", limit);
    assert_eq!((written, shortened), (whole, BTreeMap::new()));
    let (_, shortened) = digests(3, "Next: docs.", limit - 2);
    assert_eq!(shortened.len(), 2);
}

/// The text among `shortened` of the digest with this number.
fn text_of(shortened: &BTreeMap<u64, String>, number: usize) -> Option<&String> {
    let start = format!("Digest {number}, shortened");
    shortened.values().find(|digest| digest.starts_with(&start))
}

#[test]
fn every_older_digest_goes_one_step_before_the_oldest_goes_the_next() {
    let notes = "Next: docs. ".repeat(80);
    let (whole, _) = digests(4, &notes, NO_HURRY);
    let bytes: usize = whole.iter().map(String::len).sum();
    let steps = |digest: Option<&String>| {
        let digest = digest?;
        if digest.contains("    Next: docs.") {
            Some("without calls")
        } else if digest.contains("to this line") {
            Some("one line")
        } else {
            Some("without notes")
        }
    };
    let mut seen = Vec::new();
    // The lower the limit, the more has to go.
    for limit in (bytes / 40..bytes / 4 * 5).rev().step_by(100) {
        let (_, shortened) = digests(4, &notes, limit as u64);
        let now = [1, 2, 3].map(|number| steps(text_of(&shortened, number)));
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    let [calls, notes, line] = ["without calls", "without notes", "one line"].map(Some);
    let expected = [
        [notes, notes, calls],
        [notes, notes, notes],
        [line, notes, notes],
        [line, line, notes],
        [line, line, line],
    ];
    assert_eq!(seen, expected);
}

#[test]
fn the_newest_digest_is_shortened_last_and_keeps_its_notes_longer() {
    let notes = "Next: docs. ".repeat(80);
    let newest_at = |fifth: u64| {
        let (written, shortened) = digests(2, &notes, fifth * 5 / 4);
        let oldest = text_of(&shortened, 1).is_some_and(|digest| digest.contains("to this line"));
        (written[1].clone(), oldest)
    };
    let (whole, _) = digests(2, &notes, NO_HURRY);
    // Room for the newest one and for one line, which is less than a tenth.
    assert_eq!(
        newest_at(whole[1].len() as u64 + 100),
        (whole[1].clone(), true)
    );
    let (without_calls, oldest_is_a_line) = newest_at(whole[1].len() as u64 - 100);
    assert!(oldest_is_a_line);
    assert!(
        without_calls.starts_with("Digest 2, shortened. "),
        "{without_calls}"
    );
    assert!(!without_calls.contains("cat dates.py"), "{without_calls}");
    assert!(without_calls.contains("    Next: docs."), "{without_calls}");
    let (without_notes, _) = newest_at(without_calls.len() as u64 - 100);
    assert!(
        without_notes.contains("notes on these turns are left out"),
        "{without_notes}"
    );
    let (line, _) = newest_at(100);
    assert!(
        line.starts_with("Digest 2, shortened to this line: "),
        "{line}"
    );
}

#[test]
fn a_digest_that_lists_no_call_any_more_is_read_back_and_only_loses_its_notes() {
    let now_at = |limit: u64| {
        let mut record = Record::new();
        record.prompt("Look around.");
        for file in 0..40 {
            record.run(&format!("cat {} | grep {file}", "a.py ".repeat(9)), 0, "");
        }
        record.notes(&"Next: docs. ".repeat(80));
        let (digest, _) = record.compact_all(2_000, &BTreeMap::new());
        assert!(!digest.contains("\n#"), "{digest}");
        assert!(digest.contains("Next: docs."), "{digest}");
        record.says("Done.");
        let (_, mut shortened) = record.compact_all(limit, &BTreeMap::new());
        shortened.pop_first().map(|(_, digest)| digest)
    };
    let without_notes = (1..40)
        .filter_map(|tenth| now_at(tenth * 100))
        .find(|digest| digest.contains("notes on these turns are left out"));
    let digest = without_notes.expect("the notes go before the rest");
    assert!(digest.contains("Not listed: 40 calls"), "{digest}");
}

#[test]
fn a_digest_says_nothing_of_calls_it_does_not_list_when_it_lists_them_all() {
    let mut record = Record::new();
    record.prompt("Rename it.");
    for _ in 0..4 {
        record.edit("/work/shop/src/dates.py", "completed", "edited");
    }
    record.notes(&"Next: docs. ".repeat(400));
    record.compact_all(NO_HURRY, &BTreeMap::new());
    record.says("Done.");
    let (_, mut shortened) = record.compact_all(5_000, &BTreeMap::new());
    let digest = shortened.pop_first().expect("it is over its share").1;
    assert!(digest.contains("#3 edit"), "{digest}");
    assert!(!digest.contains("Not listed"), "{digest}");
}

#[test]
fn a_background_job_stays_on_the_list_when_the_calls_about_it_go() {
    let mut record = Record::new();
    record.prompt("Build it.");
    let start = json!({"action": "start", "command": "make all"});
    record.asks_for("job", &start);
    record.starts("job", &start);
    let started = json!({"job": 1, "call_id": "call_1", "command": "make all", "ports": [],
        "output_file": "outputs/job-1.txt"});
    let job = record.add("job_started", started);
    record.ends("completed", None, "Job 1 (make all) is running.");
    record.notes(&"Next: docs. ".repeat(400));
    record.compact_all(NO_HURRY, &BTreeMap::new());
    record.says("Done.");
    let (_, mut shortened) = record.compact_all(5_000, &BTreeMap::new());
    let digest = shortened.pop_first().expect("it is over its share").1;
    assert!(
        digest.contains(&format!("#{job} job 1 started: make all")),
        "{digest}"
    );
    assert!(digest.contains("Not listed: 1 call"), "{digest}");
    assert!(!digest.contains("#3 job"), "{digest}");
}

#[test]
fn a_look_at_a_file_or_the_web_is_only_counted_and_what_reached_outside_stays() {
    let mut record = Record::new();
    record.prompt("Look it up.");
    for (tool, input) in [
        ("view", json!({"path": "src/dates.py"})),
        ("web_search", json!({"query": "whole days"})),
        ("web_fetch", json!({"address": "https://example.com/days"})),
        ("crm__add", json!({"name": "Ada"})),
        ("run_outside", json!({"command": "./deploy.sh"})),
    ] {
        record.asks_for(tool, &input);
        record.starts(tool, &input);
        let exit_code = (tool == "run_outside").then_some(0);
        record.ends("completed", exit_code, "fine");
    }
    record.notes(&"Next: docs. ".repeat(400));
    record.compact_all(NO_HURRY, &BTreeMap::new());
    record.says("Done.");
    let (_, mut shortened) = record.compact_all(5_000, &BTreeMap::new());
    let digest = shortened.pop_first().expect("it is over its share").1;
    assert!(digest.contains("Not listed: 3 calls"), "{digest}");
    assert!(digest.contains(r#"crm__add {"name":"Ada"}"#), "{digest}");
    assert!(digest.contains("./deploy.sh"), "{digest}");
}

#[test]
fn a_digest_in_another_form_is_whole_or_one_line() {
    let mut seen = BTreeSet::new();
    for limit in (100..2_000).step_by(100) {
        let mut record = Record::new();
        record.prompt("Go on.");
        record.run("ls", 0, "");
        let through = record.lines.len() as u64 - 1;
        let other = format!("Digest 1. Another form.\n{}\n", "words ".repeat(200));
        record.compact(through, &other, "");
        record.says("Done.");
        let (_, mut shortened) = record.compact_all(limit, &BTreeMap::new());
        seen.insert(shortened.pop_first().map(|(_, digest)| digest));
    }
    let line = "Digest 1, shortened to this line: #1 to #4, 1 call, of which 0 did not work.\n";
    assert_eq!(seen, [None, Some(line.to_owned())].into());
}

#[test]
fn a_call_that_ends_the_digest_before_is_not_counted_in_the_next_one_too() {
    let mut record = Record::new();
    record.prompt("Go on.");
    record.run("ls", 0, "");
    record.compact_all(NO_HURRY, &BTreeMap::new());
    record.run("ls src", 0, "");
    record.compact_all(NO_HURRY, &BTreeMap::new());
    record.says("Done.");
    let (_, mut shortened) = record.compact_all(100, &BTreeMap::new());
    let second = shortened.pop_last().map(|(_, digest)| digest);
    let line = "Digest 2, shortened to this line: #5 to #8, 1 call, of which 0 did not work.\n";
    assert_eq!(second.as_deref(), Some(line));
}

#[test]
fn a_digest_that_no_step_makes_shorter_is_not_written_again() {
    let mut record = Record::new();
    record.prompt("Go on.");
    record.run("ls", 0, "");
    let through = record.lines.len() as u64 - 1;
    record.compact(through, "Digest 1. Tiny.\n", "");
    record.says("Done.");
    let (_, shortened) = record.compact_all(100, &BTreeMap::new());
    assert_eq!(shortened, BTreeMap::new());
}

#[test]
fn files_that_the_list_only_counted_stay_counted_when_calls_are_grouped() {
    let mut record = Record::new();
    record.prompt("Go on.");
    let mut changed = BTreeMap::new();
    for _ in 0..15 {
        let number = record.run("make format", 0, "");
        let files = (10..31).map(|file| format!("src/part{file}.py"));
        changed.insert(number, files.collect());
    }
    record.compact_all(NO_HURRY, &changed);
    record.says("Done.");
    let (_, shortened) = record.compact_all(7_500, &BTreeMap::new());
    let digest = text_of(&shortened, 1).expect("it is shortened");
    let numbers: Vec<String> = (1..16).map(|call| format!("#{}", call * 3)).collect();
    let numbers = format!("{}\n", numbers.join(", "));
    assert!(
        digest.contains(&format!("\n\"src/part10.py\": {numbers}")),
        "{digest}"
    );
    assert!(
        digest.contains(&format!("\nFiles that are not named here: {numbers}")),
        "{digest}"
    );
    assert!(!digest.contains("make format"), "{digest}");
}

/// Runs 1,000 turns that each add about 2,400 tokens, in a session that is kept under `limit`.
/// Gives how many compactions there were.
fn thousand_turns(limit: u64) -> usize {
    let table = json!({"on": true, "limit_tokens": limit});
    let mut record = Record::with_profile(Some(1_000_000), &table);
    let mut changed = BTreeMap::new();
    let mut compactions = 0;
    let output = "x".repeat(9_300);
    for turn in 0..1_000 {
        if turn % 100 == 0 {
            record.prompt("Go on with the next part.");
        }
        record.starts_turn();
        let number = match turn % 10 {
            0 => {
                record.says(&"I looked at how days are counted. ".repeat(20));
                record.edit(
                    &format!("/work/shop/src/part{}.py", turn % 70),
                    "completed",
                    &output,
                )
            }
            3 => record.run(&format!("make test-{turn}"), 2, &output),
            7 => record.run("make format", 0, &output),
            _ => record.run(&format!("grep -rn days src | head -{turn}"), 0, &output),
        };
        let files = if turn % 10 == 7 {
            vec!["src/dates.py".to_owned()]
        } else {
            Vec::new()
        };
        changed.insert(number, files);

        let Some(due) = due_before_turn(&record.lines) else {
            continue;
        };
        let Due::Compact(due) = due else {
            panic!("turn {turn} ends the prompt: {due:?}");
        };
        record.notes(&"Days are whole. ".repeat(100));
        record.compact_due(&due, &changed);
        compactions += 1;
        // The request after it is under the limit, so the next turn runs first.
        assert_eq!(due_before_turn(&record.lines), None, "turn {turn}");
        let mut digests: BTreeMap<u64, usize> = BTreeMap::new();
        for line in &record.lines {
            if let Entry::Compacted {
                digest, shortened, ..
            } = &line.entry
            {
                digests.extend(shortened.iter().map(|one| (one.seq, one.digest.len())));
                digests.insert(line.seq, digest.len());
            }
        }
        let bytes: usize = digests.values().sum();
        assert!(
            bytes as u64 <= limit * 4 / 5,
            "turn {turn}: {bytes} bytes of digests"
        );
    }
    compactions
}

#[test]
fn digests_stay_under_a_fifth_of_40_000_tokens_for_a_thousand_turns() {
    assert_eq!(thousand_turns(40_000), 91);
}

#[test]
fn digests_stay_under_a_fifth_of_51_200_tokens_for_a_thousand_turns() {
    assert_eq!(thousand_turns(51_200), 70);
}

#[test]
fn digests_stay_under_a_fifth_of_102_400_tokens_for_a_thousand_turns() {
    assert_eq!(thousand_turns(102_400), 32);
}

#[test]
fn digests_stay_under_a_fifth_of_400_000_tokens_for_a_thousand_turns() {
    assert_eq!(thousand_turns(400_000), 6);
}
