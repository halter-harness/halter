//! Writes session records to a scratch folder and reads them back.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::event::{Entry, Line, OLDEST_SCHEMA_VERSION, SCHEMA_VERSION};
use halter_core::extensions::{Extensions, OfferedSkill, SkillPlace};
use halter_core::manifest::Manifest;
use halter_core::receipt::RewindKind;
use halter_core::record::{Record, RecordError, read_file, read_lines};
use halter_core::skills::waiting_copy;
use jiff::Timestamp;

const FIXTURE: &str = include_str!("fixtures/record.jsonl");
const SESSION: &str = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90";

/// A folder under the system's temporary folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-record-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        Scratch(path)
    }

    fn sessions(&self) -> &Path {
        &self.0
    }

    fn record_file(&self) -> PathBuf {
        self.0.join(SESSION).join("record.jsonl")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A test that failed may not have made the folder, and a drop cannot report an error.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture_lines() -> Vec<Line> {
    FIXTURE
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect()
}

fn manifest() -> Manifest {
    match fixture_lines().remove(0).entry {
        Entry::SessionStarted(manifest) => *manifest,
        other => panic!("fixture line 0 is {other:?}"),
    }
}

fn time(text: &str) -> Timestamp {
    text.parse().expect("the tests write valid times")
}

/// Creates a session and appends fixture lines 1 to `count`, then lets the record go.
fn write_session(scratch: &Scratch, count: usize) -> Vec<Line> {
    let (mut record, first) =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest())
            .expect("a new session in an empty folder can be created");
    let mut written = vec![first];
    for line in fixture_lines().into_iter().skip(1).take(count) {
        let line = record
            .append(line.ts, line.entry)
            .expect("the record takes the line");
        written.push(line);
    }
    written
}

fn add_bytes(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .expect("the record file can be added to");
}

/// A manifest that names one skill.
fn manifest_with_a_skill() -> Manifest {
    let skill = OfferedSkill {
        name: "pdf".to_owned(),
        description: "Fills in PDF forms.".to_owned(),
        from: SkillPlace::Workspace,
        pin_sha256: "0".repeat(64),
    };
    Manifest {
        extensions: Some(Extensions {
            skills: vec![skill],
            ..Extensions::default()
        }),
        ..manifest()
    }
}

#[test]
fn a_new_session_takes_the_copy_of_its_skills_into_its_folder() {
    let scratch = Scratch::new();
    let waiting = waiting_copy(scratch.sessions(), SESSION);
    fs::create_dir_all(waiting.join("pdf")).unwrap();
    fs::write(waiting.join("pdf/SKILL.md"), "Fill in the form.").unwrap();

    let created = Record::create(
        scratch.sessions(),
        time("2027-01-10T09:00:00Z"),
        manifest_with_a_skill(),
    );

    assert!(created.is_ok(), "{:?}", created.err());
    assert!(!waiting.exists());
    let copy = scratch.sessions().join(SESSION).join("skills/pdf/SKILL.md");
    assert_eq!(fs::read_to_string(copy).unwrap(), "Fill in the form.");
}

#[test]
fn a_session_whose_skills_were_never_copied_gets_no_line_0() {
    let scratch = Scratch::new();

    let created = Record::create(
        scratch.sessions(),
        time("2027-01-10T09:00:00Z"),
        manifest_with_a_skill(),
    );

    let error = created.err().unwrap().to_string();
    assert!(error.contains("move the skills to"), "{error}");
    assert!(!scratch.record_file().exists());
}

#[test]
fn lines_read_back_are_the_lines_written() {
    let scratch = Scratch::new();
    let written = write_session(&scratch, 4);

    let reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    assert_eq!(reopened.lines, written);
    assert_eq!(reopened.bytes_cut, 0);
}

#[test]
fn lines_are_chained_by_seq_and_parent() {
    let scratch = Scratch::new();
    let written = write_session(&scratch, 3);
    let chain: Vec<(u64, Option<u64>)> = written.iter().map(|l| (l.seq, l.parent)).collect();
    assert_eq!(chain, [(0, None), (1, Some(0)), (2, Some(1)), (3, Some(2))]);
}

#[test]
fn the_file_holds_the_lines_byte_for_byte() {
    let scratch = Scratch::new();
    write_session(&scratch, fixture_lines().len() - 1);
    let fixture_after_line_0: Vec<&str> = FIXTURE.lines().skip(1).collect();
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let file_after_line_0: Vec<&str> = file.lines().skip(1).collect();
    assert_eq!(file_after_line_0, fixture_after_line_0);
    assert!(file.ends_with('\n'));
}

#[test]
fn a_reopened_record_carries_on_from_the_next_seq() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let entry = fixture_lines().remove(3).entry;
    let line = reopened
        .record
        .append(time("2027-01-10T09:02:00Z"), entry)
        .unwrap();
    assert_eq!((line.seq, line.parent), (3, Some(2)));
    drop(reopened);
    assert_eq!(
        Record::open(scratch.sessions(), SESSION)
            .unwrap()
            .lines
            .len(),
        4
    );
}

#[test]
fn the_time_is_cut_to_the_millisecond() {
    let scratch = Scratch::new();
    let (mut record, _) =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    let entry = fixture_lines().remove(1).entry;
    let line = record
        .append(time("2027-01-10T09:00:01.123987Z"), entry)
        .unwrap();
    assert_eq!(line.ts, time("2027-01-10T09:00:01.123Z"));
}

#[test]
fn a_half_written_last_line_is_cut_off() {
    let scratch = Scratch::new();
    let written = write_session(&scratch, 3);
    let good_len = fs::metadata(scratch.record_file()).unwrap().len();
    let torn = br#"{"seq":4,"parent":3,"ts":"2027-01"#;
    add_bytes(&scratch.record_file(), torn);

    let reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    assert_eq!(reopened.bytes_cut, torn.len() as u64);
    assert_eq!(reopened.lines, written);
    assert_eq!(fs::metadata(scratch.record_file()).unwrap().len(), good_len);
}

#[test]
fn a_last_line_that_is_not_json_at_all_is_cut_off() {
    // A crash can put the end of a write on disk without its start, which leaves a newline
    // after bytes that are not JSON.
    for torn in [&b"{\"seq\":4,\"par\n"[..], b"\0\0\0\0\n", b"\0\0\n{\"seq"] {
        let scratch = Scratch::new();
        let written = write_session(&scratch, 3);
        let before = fs::read(scratch.record_file()).unwrap();
        add_bytes(&scratch.record_file(), torn);

        let reopened = Record::open(scratch.sessions(), SESSION).unwrap();
        assert_eq!(reopened.lines, written);
        assert_eq!(reopened.bytes_cut, torn.len() as u64);
        assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
    }
}

#[test]
fn a_complete_last_line_that_is_json_but_not_a_record_line_is_kept_and_reported() {
    // A line that parses as JSON was written whole. It may come from a newer build, and cutting
    // it could lose a step that really happened.
    let scratch = Scratch::new();
    write_session(&scratch, 3);
    add_bytes(
        &scratch.record_file(),
        b"{\"seq\":4,\"parent\":3,\"ts\":\"2027-01-10T09:00:09.000Z\",\"type\":\"newer_event\"}\n",
    );
    let before = fs::read(scratch.record_file()).unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 4, .. }),
        "got {error}"
    );
    assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
}

#[test]
fn a_bad_line_before_the_last_means_the_record_is_damaged() {
    let scratch = Scratch::new();
    write_session(&scratch, 3);
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let mut lines: Vec<&str> = file.lines().collect();
    lines[2] = "not json";
    fs::write(scratch.record_file(), lines.join("\n") + "\n").unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 2, .. }),
        "got {error}"
    );
}

#[test]
fn a_line_out_of_order_means_the_record_is_damaged() {
    let scratch = Scratch::new();
    write_session(&scratch, 3);
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let mut lines: Vec<&str> = file.lines().collect();
    lines.swap(1, 2);
    fs::write(scratch.record_file(), lines.join("\n") + "\n").unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 1, .. }),
        "got {error}"
    );
}

#[test]
fn a_record_whose_line_0_was_never_finished_is_damaged() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.sessions().join(SESSION)).unwrap();
    fs::write(scratch.record_file(), br#"{"seq":0,"par"#).unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 0, .. }),
        "got {error}"
    );
}

#[test]
fn a_session_folder_with_no_record_file_is_damaged() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.sessions().join(SESSION)).unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 0, .. }),
        "got {error}"
    );
}

#[test]
fn a_record_from_a_format_this_build_does_not_read_is_refused() {
    // A newer one may hold lines this build misreads, and no build migrates one this old.
    for other in [SCHEMA_VERSION + 1, OLDEST_SCHEMA_VERSION - 1] {
        let scratch = Scratch::new();
        write_session(&scratch, 1);
        name_version(&scratch, other);

        let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
        assert!(
            matches!(error, RecordError::OtherFormat { found, .. } if found == u64::from(other)),
            "format {other} gave {error}"
        );
    }
}

/// Changes the record format that line 0 names.
fn name_version(scratch: &Scratch, version: u32) {
    let file =
        fs::read_to_string(scratch.record_file()).expect("the record file can be read and written");
    let changed = file.replacen(
        &format!("\"schema_version\":{SCHEMA_VERSION},"),
        &format!("\"schema_version\":{version},"),
        1,
    );
    assert_ne!(changed, file);
    fs::write(scratch.record_file(), changed).expect("the record file can be read and written");
}

/// The lines of the fixture session that was rewound twice.
fn rewound_lines() -> Vec<Line> {
    include_str!("fixtures/rewound_record.jsonl")
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect()
}

#[test]
fn a_session_an_older_build_started_carries_on_in_its_own_format() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let before = fs::read_to_string(scratch.record_file()).unwrap();
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let next = fixture_lines().remove(3);

    let line = reopened.record.append(next.ts, next.entry).unwrap();

    let expected = format!("{before}{}\n", FIXTURE.lines().nth(3).unwrap());
    assert_eq!(line.seq, 3);
    assert_eq!(fs::read_to_string(scratch.record_file()).unwrap(), expected);
}

#[test]
fn a_session_an_older_build_started_takes_nothing_its_format_has_no_place_for() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let before = fs::read(scratch.record_file()).unwrap();
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    // A call with its two snapshots, a resume that says whether checkpoints are on, and the
    // lines about rewinds and failed snapshots.
    let newer = [4, 5, 13, 14, 18, 19, 29];
    let lines = rewound_lines();

    for at in newer {
        let mut entry = lines[at].entry.clone();
        if let Entry::Rewound { target, .. } = &mut entry {
            *target = 1;
        }
        let error = reopened.record.append(lines[at].ts, entry).unwrap_err();
        assert!(
            matches!(error, RecordError::Unwritable { seq: 3, .. }),
            "line {at} gave {error}"
        );
    }

    assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
}

#[test]
fn a_session_an_older_build_started_takes_a_run_of_the_check_without_its_snapshots() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let lines: Vec<Line> = include_str!("fixtures/long_run_record.jsonl")
        .lines()
        .map(|text| serde_json::from_str(text).unwrap())
        .collect();

    // The run at 23 and 24 has a snapshot on each side, and the one at 2 and 3 has none.
    for at in [23, 24] {
        let error = reopened
            .record
            .append(lines[at].ts, lines[at].entry.clone());
        assert!(
            matches!(error, Err(RecordError::Unwritable { seq: 3, .. })),
            "line {at} gave {error:?}"
        );
    }
    for at in [2, 3] {
        let line = reopened
            .record
            .append(lines[at].ts, lines[at].entry.clone());
        assert_eq!(line.unwrap().entry, lines[at].entry);
    }
}

#[test]
fn a_session_an_older_build_started_takes_a_helper_without_its_snapshots() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let lines: Vec<Line> = include_str!("fixtures/helper_record.jsonl")
        .lines()
        .map(|text| serde_json::from_str(text).unwrap())
        .collect();

    // The inspection at 14 to 16 has a snapshot on each side, and the explorer at 5 and 6 has none.
    for at in [14, 16] {
        let error = reopened
            .record
            .append(lines[at].ts, lines[at].entry.clone());
        assert!(
            matches!(error, Err(RecordError::Unwritable { seq: 3, .. })),
            "line {at} gave {error:?}"
        );
    }
    for at in [5, 6] {
        let line = reopened
            .record
            .append(lines[at].ts, lines[at].entry.clone());
        assert_eq!(line.unwrap().entry, lines[at].entry);
    }
}

#[test]
fn a_session_an_older_build_started_takes_a_job_without_its_snapshots() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let lines: Vec<Line> = include_str!("fixtures/job_record.jsonl")
        .lines()
        .map(|text| serde_json::from_str(text).unwrap())
        .filter(|line: &Line| {
            matches!(
                line.entry,
                Entry::JobStarted { .. } | Entry::JobEnded { .. }
            )
        })
        .collect();

    // Jobs 1 and 2 have a snapshot on each side, and job 3 has none.
    let (with_snapshots, without) = lines.split_at(4);
    for line in with_snapshots {
        let error = reopened.record.append(line.ts, line.entry.clone());
        assert!(
            matches!(error, Err(RecordError::Unwritable { seq: 3, .. })),
            "line {} gave {error:?}",
            line.seq
        );
    }
    for line in &without[..2] {
        let written = reopened.record.append(line.ts, line.entry.clone());
        assert_eq!(written.unwrap().entry, line.entry);
    }
}

// The user's hooks run in a session of any age, so their lines must fit in its record.
#[test]
fn a_session_an_older_build_started_takes_the_line_of_a_hook() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let hook: Line = include_str!("fixtures/extension_record.jsonl")
        .lines()
        .nth(17)
        .map(|text| serde_json::from_str(text).unwrap())
        .unwrap();
    assert!(matches!(hook.entry, Entry::HookFinished { .. }));

    let line = reopened.record.append(hook.ts, hook.entry.clone()).unwrap();
    drop(reopened);

    let again = Record::open(scratch.sessions(), SESSION).unwrap();
    assert_eq!(again.lines.last(), Some(&line));
    assert_eq!(line.entry, hook.entry);
}

#[test]
fn a_late_close_alone_has_no_place_in_an_older_format() {
    let scratch = Scratch::new();
    write_session(&scratch, 2);
    name_version(&scratch, 2);
    let mut reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let mut line = rewound_lines().remove(14);
    let Entry::ToolCallFinished {
        workspace_after, ..
    } = &mut line.entry
    else {
        panic!("line 14 is {:?}", line.entry);
    };
    *workspace_after = None;

    let error = reopened.record.append(line.ts, line.entry).unwrap_err();
    assert!(
        matches!(error, RecordError::Unwritable { seq: 3, .. }),
        "got {error}"
    );
}

/// Writes the rewound fixture's lines again, one by one, into a new record.
fn write_rewound_session(scratch: &Scratch) -> Record {
    let mut lines = rewound_lines().into_iter();
    let Some(Entry::SessionStarted(manifest)) = lines.next().map(|line| line.entry) else {
        panic!("the fixture starts with line 0");
    };
    let (mut record, _) =
        Record::create(scratch.sessions(), time("2027-01-12T09:00:00Z"), *manifest)
            .expect("the record takes the fixture's lines");
    for line in lines {
        record
            .append(line.ts, line.entry)
            .expect("the record takes the fixture's lines");
    }
    record
}

#[test]
fn a_rewind_of_the_conversation_follows_its_target_and_every_other_line_the_one_before() {
    let scratch = Scratch::new();
    drop(write_rewound_session(&scratch));

    // The fixture holds the parents: 8 for the first rewind and 17 for the one that undoes it.
    assert_eq!(
        fs::read_to_string(scratch.record_file()).unwrap(),
        include_str!("fixtures/rewound_record.jsonl")
    );
    let reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    assert_eq!(reopened.lines, rewound_lines());
}

#[test]
fn a_rewind_of_the_files_alone_follows_the_line_before_it() {
    let scratch = Scratch::new();
    let mut record = write_rewound_session(&scratch);
    let mut line = rewound_lines().remove(19);
    let Entry::Rewound { kind, .. } = &mut line.entry else {
        panic!("line 19 is {:?}", line.entry);
    };
    *kind = RewindKind::Files;

    let written = record.append(line.ts, line.entry).unwrap();
    assert_eq!((written.seq, written.parent), (35, Some(34)));
}

#[test]
fn a_rewind_to_a_line_that_is_not_written_yet_is_refused() {
    let scratch = Scratch::new();
    let mut record = write_rewound_session(&scratch);
    let before = fs::read(scratch.record_file()).unwrap();
    // The first rewind's two lines, sent somewhere else.
    let entry = |at: usize, line: u64, kind_of_rewind: RewindKind| {
        let mut entry = rewound_lines().remove(at).entry;
        if let Entry::RewindStarted { target, kind, .. } | Entry::Rewound { target, kind, .. } =
            &mut entry
        {
            *target = line;
            *kind = kind_of_rewind;
        }
        entry
    };
    let now = time("2027-01-12T10:00:00Z");

    for at in [18, 19] {
        for kind in [RewindKind::FilesAndConversation, RewindKind::Files] {
            let error = record.append(now, entry(at, 35, kind)).unwrap_err();
            assert!(
                matches!(error, RecordError::Unwritable { seq: 35, .. }),
                "line {at} as {kind:?} gave {error}"
            );
        }
    }
    assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
    let line = record
        .append(now, entry(19, 34, RewindKind::Conversation))
        .unwrap();
    assert_eq!(line.parent, Some(34));
}

#[test]
fn a_line_with_a_field_this_build_does_not_know_is_refused() {
    // Resuming would drop the field from the history the model sees, so the record is refused.
    let scratch = Scratch::new();
    write_session(&scratch, 4);
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let mut line_4: serde_json::Value = serde_json::from_str(file.lines().nth(4).unwrap()).unwrap();
    line_4["blocks"][0]["from_a_newer_build"] = serde_json::json!(true);
    replace_line(&scratch, 4, &line_4.to_string());
    let before = fs::read(scratch.record_file()).unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(&error, RecordError::UnknownField { line: 4, field, .. } if field == "blocks[0].from_a_newer_build"),
        "got {error}"
    );
    assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
}

#[test]
fn a_line_without_an_optional_field_still_opens() {
    // An older build of the same format may not have written a field that was added later.
    let scratch = Scratch::new();
    write_session(&scratch, 4);
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let mut line_4: serde_json::Value = serde_json::from_str(file.lines().nth(4).unwrap()).unwrap();
    assert!(line_4.as_object_mut().unwrap().remove("cost_usd").is_some());
    replace_line(&scratch, 4, &line_4.to_string());

    let reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    let Entry::AssistantMessage { cost_usd, .. } = &reopened.lines[4].entry else {
        panic!("line 4 is {:?}", reopened.lines[4].entry);
    };
    assert_eq!(*cost_usd, None);
}

#[test]
fn a_session_in_use_cannot_be_opened_a_second_time() {
    let scratch = Scratch::new();
    write_session(&scratch, 1);
    let held = Record::open(scratch.sessions(), SESSION).unwrap();

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(matches!(error, RecordError::InUse { .. }), "got {error}");
    drop(held);
    assert!(Record::open(scratch.sessions(), SESSION).is_ok());
}

#[test]
fn a_new_session_is_held_from_the_moment_it_is_created() {
    let scratch = Scratch::new();
    let (_record, _) =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(matches!(error, RecordError::InUse { .. }), "got {error}");
}

#[test]
fn a_session_id_cannot_be_created_twice() {
    let scratch = Scratch::new();
    write_session(&scratch, 1);
    let error =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest()).unwrap_err();
    assert!(
        matches!(error, RecordError::AlreadyExists { .. }),
        "got {error}"
    );
}

#[test]
fn opening_a_session_that_does_not_exist_is_refused() {
    let scratch = Scratch::new();
    let error = Record::open(scratch.sessions(), "no-such-session").unwrap_err();
    assert!(matches!(error, RecordError::NotFound { .. }), "got {error}");
}

#[test]
fn a_session_id_that_reads_as_a_path_is_refused() {
    let scratch = Scratch::new();
    for id in [
        "",
        "..",
        "../elsewhere",
        "a/b",
        "a\\b",
        "with space",
        "Upper-Case",
    ] {
        let error = Record::open(scratch.sessions(), id).unwrap_err();
        assert!(
            matches!(error, RecordError::BadSessionId(_)),
            "{id:?} gave {error}"
        );

        let mut bad = manifest();
        bad.session_id = id.to_owned();
        let error =
            Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), bad).unwrap_err();
        assert!(
            matches!(error, RecordError::BadSessionId(_)),
            "{id:?} gave {error}"
        );
    }
    assert!(!scratch.sessions().exists());
}

/// Replaces line `index` of the record file with `text`.
fn replace_line(scratch: &Scratch, index: usize, text: &str) {
    let file = fs::read_to_string(scratch.record_file()).expect("the record file exists");
    let mut lines: Vec<&str> = file.lines().collect();
    lines[index] = text;
    fs::write(scratch.record_file(), lines.join("\n") + "\n").expect("the file can be written");
}

#[test]
fn a_damaged_line_is_reported_without_quoting_it() {
    let scratch = Scratch::new();
    write_session(&scratch, 3);
    replace_line(
        &scratch,
        2,
        r#"{"seq":"made-up-secret-value","parent":1,"ts":"2027-01-10T09:00:00.000Z","type":"x"}"#,
    );

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 2, .. }),
        "got {error}"
    );
    assert!(
        error.to_string().contains("not a valid record line"),
        "got {error}"
    );
    assert!(
        !error.to_string().contains("made-up-secret-value"),
        "got {error}"
    );
}

#[test]
fn a_second_session_started_line_means_the_record_is_damaged() {
    let scratch = Scratch::new();
    write_session(&scratch, 3);
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let line_0 = file.lines().next().unwrap().to_owned();
    replace_line(
        &scratch,
        3,
        &line_0.replacen(r#""seq":0,"parent":null"#, r#""seq":3,"parent":2"#, 1),
    );

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 3, .. }),
        "got {error}"
    );
}

#[test]
fn a_parent_that_is_not_an_earlier_line_means_the_record_is_damaged() {
    let scratch = Scratch::new();
    write_session(&scratch, 3);
    let file = fs::read_to_string(scratch.record_file()).unwrap();
    let line_2 = file.lines().nth(2).unwrap().to_owned();
    replace_line(
        &scratch,
        2,
        &line_2.replacen(r#""parent":1"#, r#""parent":2"#, 1),
    );

    let error = Record::open(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 2, .. }),
        "got {error}"
    );
}

#[test]
fn a_record_whose_line_0_names_another_session_is_damaged() {
    let scratch = Scratch::new();
    write_session(&scratch, 1);
    fs::rename(
        scratch.sessions().join(SESSION),
        scratch.sessions().join("copied"),
    )
    .unwrap();

    let error = Record::open(scratch.sessions(), "copied").unwrap_err();
    assert!(
        matches!(error, RecordError::Damaged { line: 0, .. }),
        "got {error}"
    );
}

#[test]
fn session_started_is_refused_after_line_0() {
    let scratch = Scratch::new();
    let (mut record, _) =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    let before = fs::read(scratch.record_file()).unwrap();

    let entry = Entry::SessionStarted(Box::new(manifest()));
    let error = record
        .append(time("2027-01-10T09:00:01Z"), entry)
        .unwrap_err();
    assert!(
        matches!(error, RecordError::Unwritable { seq: 1, .. }),
        "got {error}"
    );
    assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
}

#[test]
fn a_line_with_a_cost_that_is_not_a_number_is_refused_and_the_record_carries_on() {
    let scratch = Scratch::new();
    let (mut record, _) =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    let mut message = fixture_lines().remove(4);
    let Entry::AssistantMessage { cost_usd, .. } = &mut message.entry else {
        panic!("fixture line 4 is {:?}", message.entry);
    };
    *cost_usd = Some(f64::NAN);
    let before = fs::read(scratch.record_file()).unwrap();

    let error = record.append(message.ts, message.entry).unwrap_err();
    assert!(
        matches!(error, RecordError::Unwritable { seq: 1, .. }),
        "got {error}"
    );
    assert_eq!(fs::read(scratch.record_file()).unwrap(), before);

    let next = fixture_lines().remove(1);
    assert_eq!(record.append(next.ts, next.entry).unwrap().seq, 1);
}

#[test]
fn a_manifest_in_another_record_format_is_refused_before_anything_is_made() {
    let scratch = Scratch::new();
    let mut other = manifest();
    other.schema_version = SCHEMA_VERSION + 1;
    let error =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), other).unwrap_err();
    assert!(
        matches!(error, RecordError::Unwritable { seq: 0, .. }),
        "got {error}"
    );
    assert!(!scratch.sessions().exists());
}

#[test]
fn a_summed_cost_reads_back_exactly() {
    let scratch = Scratch::new();
    let (mut record, _) =
        Record::create(scratch.sessions(), time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    let mut message = fixture_lines().remove(4);
    let Entry::AssistantMessage { cost_usd, .. } = &mut message.entry else {
        panic!("fixture line 4 is {:?}", message.entry);
    };
    // Adding prices the way a session does gives a number with all 17 digits in use, which
    // a fast but inexact reading of JSON turns into a neighbouring number.
    let summed = 0.000_045_600_000_000_000_004_f64;
    *cost_usd = Some(summed);

    let written = record.append(message.ts, message.entry).unwrap();
    drop(record);
    let reopened = Record::open(scratch.sessions(), SESSION).unwrap();
    assert_eq!(reopened.lines[1], written);
}

#[test]
fn missing_folders_above_the_sessions_folder_are_created() {
    let scratch = Scratch::new();
    let nested = scratch
        .sessions()
        .join("home")
        .join(".halter")
        .join("sessions");
    Record::create(&nested, time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    assert!(nested.join(SESSION).join("record.jsonl").is_file());
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path)
        .expect("the path exists")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn only_the_owner_can_read_a_session() {
    let scratch = Scratch::new();
    let sessions = scratch
        .sessions()
        .join("home")
        .join(".halter")
        .join("sessions");
    Record::create(&sessions, time("2027-01-10T09:00:00Z"), manifest()).unwrap();
    let folder = sessions.join(SESSION);
    assert_eq!(mode(&scratch.sessions().join("home")), 0o700);
    assert_eq!(mode(&sessions), 0o700);
    assert_eq!(mode(&folder), 0o700);
    assert_eq!(mode(&folder.join("record.jsonl")), 0o600);
    assert_eq!(mode(&folder.join("lock")), 0o600);
}

#[test]
fn a_reader_reads_a_session_another_holder_is_writing() {
    let scratch = Scratch::new();
    let written = write_session(&scratch, 3);
    let held = Record::open(scratch.sessions(), SESSION).unwrap();

    assert_eq!(read_lines(scratch.sessions(), SESSION).unwrap(), written);
    // The reader took no lock, so the holder keeps the session.
    drop(held);
    assert!(Record::open(scratch.sessions(), SESSION).is_ok());
}

#[test]
fn a_reader_passes_over_a_torn_last_line_and_leaves_it_on_disk() {
    for torn in [&br#"{"seq":4,"parent":3,"ts":"2027-01"#[..], b"\0\0\0\0\n"] {
        let scratch = Scratch::new();
        let written = write_session(&scratch, 3);
        add_bytes(&scratch.record_file(), torn);
        let before = fs::read(scratch.record_file()).unwrap();

        assert_eq!(read_lines(scratch.sessions(), SESSION).unwrap(), written);
        assert_eq!(read_file(&scratch.record_file()).unwrap(), written);
        assert_eq!(fs::read(scratch.record_file()).unwrap(), before);
    }
}

#[test]
fn a_reader_refuses_what_opening_refuses() {
    let scratch = Scratch::new();
    let error = read_lines(scratch.sessions(), "no-such-session").unwrap_err();
    assert!(matches!(error, RecordError::NotFound { .. }), "got {error}");
    let error = read_lines(scratch.sessions(), "../outside").unwrap_err();
    assert!(matches!(error, RecordError::BadSessionId(_)), "got {error}");

    write_session(&scratch, 3);
    let mut text = fs::read_to_string(scratch.record_file()).unwrap();
    text = text.replacen("\"turn_started\"", "\"no_such_line\"", 1);
    fs::write(scratch.record_file(), text).unwrap();
    let error = read_lines(scratch.sessions(), SESSION).unwrap_err();
    assert!(matches!(error, RecordError::Damaged { .. }), "got {error}");
}

// A session makes its folder, then its file, then writes line 0, and a reader takes no lock that
// would keep it out of those moments.
#[test]
fn a_reader_finds_a_session_that_has_not_written_line_0_not_started() {
    let scratch = Scratch::new();
    let folder = scratch.sessions().join(SESSION);
    fs::create_dir_all(&folder).unwrap();
    let error = read_lines(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::NotStarted { .. }),
        "got {error}"
    );

    fs::write(scratch.record_file(), br#"{"seq":0,"parent":null,"#).unwrap();
    let error = read_lines(scratch.sessions(), SESSION).unwrap_err();
    assert!(
        matches!(error, RecordError::NotStarted { .. }),
        "got {error}"
    );
}

/// Writes the boundary fixture as a session's record file, byte for byte, and returns its id.
fn write_boundary_session(
    scratch: &Scratch,
    change_line_0: impl FnOnce(&mut serde_json::Value),
) -> &'static str {
    let text = include_str!("fixtures/boundary_record.jsonl");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut line_0: serde_json::Value =
        serde_json::from_str(&lines[0]).expect("the fixture's line 0 is JSON");
    change_line_0(&mut line_0);
    lines[0] = line_0.to_string();
    let session = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d91";
    let folder = scratch.sessions().join(session);
    fs::create_dir_all(&folder).expect("the scratch folder can be written");
    fs::write(folder.join("record.jsonl"), lines.join("\n") + "\n")
        .expect("the scratch folder can be written");
    session
}

#[test]
fn a_record_with_a_boundary_opens_whole() {
    let scratch = Scratch::new();
    let session = write_boundary_session(&scratch, |_| {});

    let reopened = Record::open(scratch.sessions(), session).unwrap();
    assert_eq!(reopened.lines.len(), 19);
    assert_eq!(reopened.bytes_cut, 0);
    let Entry::SessionStarted(manifest) = &reopened.lines[0].entry else {
        panic!("line 0 is {:?}", reopened.lines[0].entry);
    };
    assert!(manifest.boundary.is_some());
}

#[test]
fn an_unknown_field_inside_a_rule_of_the_boundary_is_refused() {
    let scratch = Scratch::new();
    let session = write_boundary_session(&scratch, |line_0| {
        line_0["boundary"]["rules"][0]["applies_to_edits"] = serde_json::json!(true);
    });

    let error = Record::open(scratch.sessions(), session).unwrap_err();
    assert!(
        matches!(&error, RecordError::UnknownField { line: 0, field, .. } if field == "boundary.rules[0].applies_to_edits"),
        "got {error}"
    );
}
