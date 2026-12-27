//! Lists the sessions of a workspace from made-up records.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::record::Record;
use halter_core::session_list::{
    Conversation, SessionList, SessionSummary, Standing, conversations, sessions_of,
};

/// A session of four prompts, rewound after the second and rewound again after the third.
const REWOUND_RECORD: &str = include_str!("fixtures/rewound_record.jsonl");
/// The id and the workspace that record names.
const ITS_ID: &str = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90";
const WORKSPACE: &str = "/home/dev/dates";

/// A sessions folder under the system's temporary folder, removed when the test ends.
struct Sessions(PathBuf);

impl Sessions {
    fn new() -> Sessions {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-session-list-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).expect("the temporary folder is writable");
        Sessions(path)
    }

    /// Writes the record's first `lines` lines as the session `id`, with each of `changes` made
    /// to its text.
    fn write(&self, id: &str, lines: usize, changes: &[(&str, &str)]) {
        let mut text: String = REWOUND_RECORD
            .split_inclusive('\n')
            .take(lines)
            .collect::<String>()
            .replace(ITS_ID, id);
        for (from, to) in changes {
            assert!(text.contains(from), "the record holds {from}");
            text = text.replace(from, to);
        }
        self.write_text(id, &text);
    }

    fn write_text(&self, id: &str, text: &str) {
        let folder = self.0.join(id);
        fs::create_dir(&folder).expect("the session is new");
        fs::write(folder.join("record.jsonl"), text).expect("the folder is writable");
    }

    fn list(&self) -> SessionList {
        sessions_of(&self.0, Path::new(WORKSPACE)).expect("the folder can be read")
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ids(list: &SessionList) -> Vec<&str> {
    list.sessions
        .iter()
        .map(|session| session.session_id.as_str())
        .collect()
}

#[test]
fn each_session_shows_its_latest_prompt_its_count_and_its_cost() {
    let sessions = Sessions::new();
    sessions.write("whole", 35, &[]);
    // Rewound to before prompt 2, so prompt 1 is the latest the conversation holds, while both
    // were paid for.
    sessions.write("rewound", 20, &[]);
    sessions.write("cut-off", 10, &[]);

    let list = sessions.list();

    assert_eq!(list.unreadable, 0);
    let [whole, rewound, cut_off] = &list.sessions[..] else {
        panic!("three sessions are listed: {list:?}");
    };
    assert_eq!(
        whole,
        &SessionSummary {
            session_id: "whole".to_owned(),
            last_used: "2027-01-12T09:14:01Z".parse().unwrap(),
            prompt: "run the tests once more".to_owned(),
            prompts: 4,
            cost_usd: Some(0.003_065),
            standing: Standing::Ended,
        }
    );
    assert_eq!(
        (rewound.prompt.as_str(), rewound.prompts, rewound.standing),
        (
            "make the failing test in tests/test_dates.py pass",
            2,
            Standing::Ended
        )
    );
    assert!(rewound.cost_usd > cut_off.cost_usd);
    assert_eq!(
        (cut_off.prompt.as_str(), cut_off.prompts, cut_off.standing),
        ("also handle leap years", 2, Standing::CutOff)
    );
}

#[test]
fn the_session_used_last_comes_first_whatever_its_id() {
    let sessions = Sessions::new();
    sessions.write("a", 9, &[]);
    sessions.write("b", 35, &[]);
    sessions.write("c", 18, &[]);

    assert_eq!(ids(&sessions.list()), ["b", "c", "a"]);
}

#[test]
fn an_inspection_is_in_no_list_since_nobody_can_carry_it_on() {
    let sessions = Sessions::new();
    sessions.write("work", 9, &[]);
    let of_an_inspection = (r#""mode":"headless""#, r#""mode":"inspection""#);
    sessions.write("inspection", 35, &[of_an_inspection]);

    let list = sessions.list();
    assert_eq!(ids(&list), ["work"]);
    assert_eq!(list.unreadable, 0);
    let found = conversations(&sessions.0, None).unwrap();
    let found: Vec<&str> = found.iter().map(|one| one.session_id.as_str()).collect();
    assert_eq!(found, ["work"]);
}

#[test]
fn a_session_without_prices_has_no_cost() {
    let sessions = Sessions::new();
    let prices = r#","price_usd_per_million_tokens":{"input":0.5,"output":2.0,"cache_read":0.05,"cache_write":0.6}"#;
    sessions.write("free", 1, &[(prices, "")]);
    let started = REWOUND_RECORD.lines().nth(1).unwrap();
    let record = sessions.0.join("free/record.jsonl");
    let first = fs::read_to_string(&record).unwrap();
    fs::write(&record, format!("{first}{started}\n")).unwrap();

    assert_eq!(sessions.list().sessions[0].cost_usd, None);
}

#[test]
fn a_session_that_is_open_elsewhere_is_in_use_and_free_again_after() {
    let sessions = Sessions::new();
    sessions.write("open", 35, &[]);
    let open = Record::open(&sessions.0, "open").unwrap();

    assert_eq!(sessions.list().sessions[0].standing, Standing::InUse);
    drop(open);
    assert_eq!(sessions.list().sessions[0].standing, Standing::Ended);
    // Asking left no lock behind.
    assert!(Record::open(&sessions.0, "open").is_ok());
}

#[test]
fn only_this_workspaces_sessions_with_a_prompt_are_listed() {
    let sessions = Sessions::new();
    sessions.write("ours", 35, &[]);
    sessions.write("other-folder", 35, &[(WORKSPACE, "/home/dev/shop")]);
    sessions.write("no-prompt", 1, &[]);
    // A session that is just starting, and things that are no session.
    fs::create_dir(sessions.0.join("starting")).unwrap();
    sessions.write_text("empty", "");
    sessions.write_text("Not An Id", REWOUND_RECORD);
    fs::write(sessions.0.join("notes.txt"), "made-up notes").unwrap();

    let list = sessions.list();

    assert_eq!(ids(&list), ["ours"]);
    assert_eq!(list.unreadable, 0);
}

#[test]
fn conversations_are_those_of_one_workspace_or_of_every_one() {
    let sessions = Sessions::new();
    sessions.write("ours", 35, &[]);
    sessions.write("other-folder", 9, &[(WORKSPACE, "/home/dev/shop")]);
    sessions.write("no-prompt", 1, &[]);
    sessions.write(
        "newer",
        35,
        &[(r#""schema_version":3"#, r#""schema_version":9"#)],
    );
    let found = |workspace: Option<&str>| conversations(&sessions.0, workspace.map(Path::new));

    let ours = Conversation {
        session_id: "ours".to_owned(),
        workspace: PathBuf::from(WORKSPACE),
        prompt: "run the tests once more".to_owned(),
        last_used: "2027-01-12T09:14:01Z".parse().unwrap(),
    };
    let every_one = found(None).unwrap();
    let ids: Vec<_> = every_one
        .iter()
        .map(|one| one.session_id.as_str())
        .collect();
    assert_eq!(ids, ["ours", "other-folder"]);
    assert_eq!(every_one[0], ours);
    assert_eq!(every_one[1].workspace, Path::new("/home/dev/shop"));
    assert_eq!(found(Some(WORKSPACE)).unwrap(), [ours]);
}

#[test]
fn conversations_are_found_without_a_lock_on_any_session() {
    let sessions = Sessions::new();
    sessions.write("one", 35, &[]);
    let lock = sessions.0.join("one/lock");

    assert_eq!(conversations(&sessions.0, None).unwrap().len(), 1);
    assert!(
        !lock.exists(),
        "a lock would be taken on {}",
        lock.display()
    );
    let _open = Record::open(&sessions.0, "one").unwrap();
    assert!(lock.exists());
}

#[test]
fn records_of_this_workspace_that_cannot_be_read_are_counted() {
    let sessions = Sessions::new();
    sessions.write("ours", 35, &[]);
    let version = [(r#""schema_version":3"#, r#""schema_version":9"#)];
    sessions.write("newer", 35, &version);
    sessions.write(
        "damaged",
        35,
        &[(r#""type":"turn_started""#, r#""type":"no""#)],
    );
    sessions.write(
        "newer-elsewhere",
        35,
        &[version[0], (WORKSPACE, "/home/dev/shop")],
    );

    let list = sessions.list();

    assert_eq!(ids(&list), ["ours"]);
    assert_eq!(list.unreadable, 2);
}

#[test]
fn no_sessions_folder_holds_no_sessions_and_a_file_in_its_place_is_an_error() {
    let sessions = Sessions::new();
    let workspace = Path::new(WORKSPACE);

    let none = sessions_of(&sessions.0.join("missing"), workspace).unwrap();
    assert_eq!((none.sessions.len(), none.unreadable), (0, 0));
    let file = sessions.0.join("file");
    fs::write(&file, "").unwrap();
    assert!(sessions_of(&file, workspace).is_err());
}
