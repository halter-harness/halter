//! Plans rewinds of made-up sessions whose snapshots went on top of a copy that was not whole yet,
//! and compares each plan with that of a session that had whole snapshots.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use halter_core::checkpoint_store::changed_files::ToSnapshot;
use halter_core::checkpoint_store::difference::SnapshotPair;
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::snapshot::take_snapshot;
use halter_core::checkpoint_store::sorting::{Coverage, SnapshotLimits};
use halter_core::checkpoint_store::store_git::StoreGit;
use halter_core::checkpoint_store::store_jobs::StoreJobs;
use halter_core::checkpoint_store::workspace_copy::{
    GroupSize, WorkspaceCopy, take_snapshot_on_copy,
};
use halter_core::checkpoint_store::workspace_git::WorkspaceGit;
use halter_core::record::{Record, read_lines};
use halter_core::rewind_plan::{RewindPlan, Stored};
use halter_core::workspace_path::WorkspacePath;

use crate::rewind_plan::{at, begin, end, plan, session, sessions};
use crate::store::{both_places, halter};
use crate::support::{Scratch, clock, within_3_seconds};

const FILES: [&str; 9] = [
    "a/b/one", "a/b/two", "a/one", "a/two", "b/one", "b/two", "c", "d/one", "e/f/one",
];

/// Numbers that look random and are the same each time.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        usize::try_from(self.0 >> 33).expect("31 bits fit") % limit
    }
}

/// What one run of Halter knows of its copy and of what changed.
struct Program {
    name: String,
    copy: WorkspaceCopy,
    changed: BTreeSet<WorkspacePath>,
    /// What changed since the session's last snapshot, once this run has taken one.
    since_last: Option<BTreeSet<WorkspacePath>>,
}

/// One session in a workspace, with a record for each of two ways to take its snapshots.
struct Story<'a> {
    scratch: &'a Scratch,
    jobs: StoreJobs,
    numbers: Numbers,
    /// With whole snapshots.
    whole: Record,
    /// With snapshots on top of a copy.
    on_copy: Record,
    program: Program,
    programs: usize,
    second: i64,
    written: u64,
}

impl<'a> Story<'a> {
    async fn begin(scratch: &'a Scratch, seed: u64) -> Story<'a> {
        let work = scratch.path("work");
        fs::remove_dir_all(work.join(".git")).expect("the workspace is writable");
        let [_, jobs] = both_places(scratch, &find_git().expect("git is installed"), halter());
        let opened = within_3_seconds(jobs.open(&clock())).await;
        opened.expect("the store opens");
        Story {
            whole: session(scratch, "whole", "work"),
            on_copy: session(scratch, "on-copy", "work"),
            program: Story::start(scratch, 0),
            scratch,
            jobs,
            numbers: Numbers(seed),
            programs: 0,
            second: 0,
            written: 0,
        }
    }

    fn coverage() -> Coverage {
        Coverage {
            limits: SnapshotLimits::DEFAULT,
            hidden: Vec::new(),
        }
    }

    fn store(scratch: &Scratch) -> PathBuf {
        scratch.path("home/.halter/checkpoints/work-1")
    }

    fn store_git(&self) -> StoreGit {
        let store = Self::store(self.scratch);
        let lock = File::create(store.join("lock")).expect("the store is writable");
        StoreGit::new(find_git().expect("git is installed"), store, lock)
    }

    fn git(&self) -> WorkspaceGit {
        let git = WorkspaceGit::new(self.store_git(), self.scratch.path("work"));
        git.expect("the ignore files are read")
    }

    fn start(scratch: &Scratch, number: usize) -> Program {
        let name = format!("run-{number}");
        let store = Self::store(scratch);
        let few = GroupSize {
            files: 2,
            bytes: 1_000,
        };
        Program {
            copy: WorkspaceCopy::new(&store, &name, &Self::coverage(), few),
            name,
            changed: BTreeSet::new(),
            since_last: None,
        }
    }

    fn copy_a_group(&mut self) {
        let git = self.git();
        let group = self.program.copy.add_group(&git, at(1_000_000));
        group.expect("a group is copied");
    }

    /// Changes one path, which the watch of the run reports.
    fn change(&mut self) {
        let work = self.scratch.path("work");
        let one = FILES[self.numbers.below(FILES.len())];
        let other = FILES[self.numbers.below(FILES.len())];
        let folder = |file: &str| {
            let folder = work.join(file);
            let folder = folder.parent().expect("a file has a folder").to_owned();
            fs::create_dir_all(folder).expect("the workspace is writable");
        };
        let mut told = vec![one.to_owned()];
        match self.numbers.below(8) {
            0..=3 => {
                folder(one);
                self.written += 1;
                // Some come back to what they held before, and the others are like no other file.
                let contents = match self.numbers.below(5) {
                    old @ 0..=2 => old.to_string(),
                    _ => format!("new {}", self.written),
                };
                fs::write(work.join(one), contents).expect("the workspace is writable");
            }
            4 => drop(fs::remove_file(work.join(one))),
            5 => {
                folder(other);
                if fs::rename(work.join(one), work.join(other)).is_ok() {
                    told.push(other.to_owned());
                }
            }
            6 => {
                let mode = [0o644, 0o755][self.numbers.below(2)];
                drop(fs::set_permissions(
                    work.join(one),
                    fs::Permissions::from_mode(mode),
                ));
            }
            _ => {
                let folder = ["a", "a/b", "b", "e"][self.numbers.below(4)];
                drop(fs::remove_dir_all(work.join(folder)));
                told = vec![folder.to_owned()];
            }
        }
        let told = told
            .iter()
            .map(|path| WorkspacePath::new(path.as_str()).expect("the path is sound"));
        let told: Vec<_> = told.collect();
        self.report(told);
    }

    /// Hears from the watch of the run that something changed at `told`.
    fn report(&mut self, told: Vec<WorkspacePath>) {
        if let Some(since_last) = &mut self.program.since_last {
            since_last.extend(told.iter().cloned());
        }
        self.program.changed.extend(told);
    }

    /// Starts Halter again, or its copy, which then knows nothing.
    fn start_over(&mut self) {
        self.programs += 1;
        self.program = Self::start(self.scratch, self.programs);
    }

    /// Takes a snapshot in both ways, with `wanted` known in the one on the copy.
    fn snapshots(&mut self, wanted: &[WorkspacePath]) -> [String; 2] {
        let on_copy = self.snapshot_on_copy(wanted);
        let (now, coverage) = (at(self.second), Self::coverage());
        let whole = take_snapshot(&self.git(), "whole", &coverage, now, &mut |_| ());
        [whole.expect("the snapshot is taken"), on_copy]
    }

    fn snapshot_on_copy(&mut self, wanted: &[WorkspacePath]) -> String {
        self.second += 1;
        let git = self.git();
        let program = &mut self.program;
        let since_last = program.since_last.as_ref();
        let to_snapshot = ToSnapshot {
            changed: program.changed.iter().cloned().collect(),
            wanted: wanted.to_vec(),
            since_last: since_last.map(|paths| paths.iter().cloned().collect()),
            ..ToSnapshot::default()
        };
        let its = ("on-copy", program.name.as_str());
        let (now, coverage) = (at(self.second), Self::coverage());
        let taken = take_snapshot_on_copy(&git, its, &to_snapshot, &coverage, now, &mut |_| ());
        program.changed.clear();
        program.since_last = Some(BTreeSet::new());
        let taken = taken.expect("the snapshot is taken");
        taken.expect("the copy has begun")
    }

    /// The id of what each file holds in the snapshot `id`, without the files of one letter, which
    /// can hold the same.
    fn held(&self, id: &str) -> BTreeMap<String, String> {
        let mut command = self.store_git().command().expect("the lock can be copied");
        let listed = command.args(["ls-tree", "-r", "-l", id]).output();
        let listed = String::from_utf8(listed.expect("git starts").stdout);
        let listed = listed.expect("every name is plain text");
        let files = listed.lines().filter_map(|line| {
            let (about, path) = line.split_once('\t')?;
            let [_, _, contents, bytes] = about.split_whitespace().collect::<Vec<_>>()[..] else {
                panic!("git prints four words: {line}");
            };
            (bytes != "1").then(|| (path.to_owned(), contents.to_owned()))
        });
        files.collect()
    }

    /// Which of the contents that a [`Step`] writes the store holds under `id`.
    fn contents(&self, id: &str) -> &'static str {
        let mut command = self.store_git().command().expect("the lock can be copied");
        let shown = command.args(["cat-file", "blob", id]).output();
        let shown = shown.expect("git starts").stdout;
        let all = ["one", "two", "three"];
        let its = all
            .into_iter()
            .find(|contents| contents.as_bytes() == shown);
        its.expect("the store holds one of them")
    }

    fn call(&mut self) {
        let wanted = FILES[self.numbers.below(FILES.len())];
        let wanted = [WorkspacePath::new(wanted).expect("the path is sound")];
        let is_edit = self.numbers.below(4) == 0;
        let [whole, on_copy] = self.snapshots(if is_edit { &wanted } else { &[] });
        begin(&mut self.whole, self.second, &whole);
        begin(&mut self.on_copy, self.second, &on_copy);
        for _ in 0..=self.numbers.below(3) {
            self.change();
            if self.numbers.below(3) == 0 {
                self.copy_a_group();
            }
        }
        let [whole, on_copy] = self.snapshots(&[]);
        end(&mut self.whole, self.second, &whole);
        end(&mut self.on_copy, self.second, &on_copy);
    }

    /// The rewind of the session `id` to its beginning, or none when it made no call.
    async fn plan(&self, id: &str, now: &str) -> Option<RewindPlan> {
        let lines = read_lines(&sessions(self.scratch), id).expect("the record reads");
        if lines.len() < 2 {
            return None;
        }
        let planned = plan(&self.jobs, &lines, now, &[]).await;
        Some(planned.expect("it is planned"))
    }

    fn go_on(&mut self) {
        match self.numbers.below(10) {
            0..=4 => self.call(),
            5 => self.change(),
            6..=8 => self.copy_a_group(),
            _ => {
                self.start_over();
                if self.numbers.below(2) == 0 {
                    self.change();
                    self.program.changed.clear();
                }
                self.copy_a_group();
            }
        }
    }
}

#[tokio::test]
async fn what_changed_where_nobody_had_looked_is_told_by_name_across_a_few_snapshots() {
    let scratch = Scratch::new();
    let write = |file: &str| fs::write(scratch.path("work").join(file), "1").unwrap();
    for folder in ["src", "web", "web-2"] {
        fs::create_dir(scratch.path("work").join(folder)).unwrap();
        for file in ["one", "two"] {
            write(&format!("{folder}/{file}"));
        }
    }
    let mut story = Story::begin(&scratch, 0).await;
    story.copy_a_group();
    let first = story.snapshot_on_copy(&[]);
    story.report(vec![WorkspacePath::new("src/one").unwrap()]);
    let changed = story.snapshot_on_copy(&[]);
    let mut last = changed.clone();
    for number in 0..11 {
        // Each has another file, so none is the one before it again.
        let file = format!("top-{number}");
        write(&file);
        story.report(vec![WorkspacePath::new(file.as_str()).unwrap()]);
        last = story.snapshot_on_copy(&[]);
    }
    let pair = |before: &String, after: &String| SnapshotPair {
        before: before.clone(),
        after: after.clone(),
    };
    let pairs = [
        pair(&first, &changed),
        pair(&changed, &changed),
        pair(&changed, &last),
        pair(&first, &last),
    ];
    let compared = within_3_seconds(story.jobs.compare(&pairs, &clock())).await;
    let places = compared.unwrap().into_iter().map(|found| {
        let places = found.unwrap().untold.changed_unknown;
        let places = places.places().iter().map(ToString::to_string);
        places.collect::<Vec<_>>()
    });
    // There are too many snapshots between the last two to look through all of them.
    let expected = [vec!["src/one"], vec![], vec![], vec!["src"]];
    assert_eq!(places.collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn a_change_after_a_snapshot_that_nobody_recorded_is_told_where_the_one_before_had_not_looked()
 {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    for folder in ["src", "web", "web-2"] {
        fs::create_dir(work.join(folder)).unwrap();
        for file in ["one", "two"] {
            fs::write(work.join(folder).join(file), "1").unwrap();
        }
    }
    let mut story = Story::begin(&scratch, 0).await;
    story.copy_a_group();
    let recorded = story.snapshot_on_copy(&[]);
    for _ in 0..4 {
        story.copy_a_group();
    }
    let killed_before_its_line = story.snapshot_on_copy(&[]);
    fs::write(work.join("src/one"), "2").unwrap();
    story.report(vec![WorkspacePath::new("src/one").unwrap()]);
    let next = story.snapshot_on_copy(&[]);
    let pairs = [&killed_before_its_line, &next].map(|after| SnapshotPair {
        before: recorded.clone(),
        after: after.clone(),
    });
    let compared = within_3_seconds(story.jobs.compare(&pairs, &clock())).await;
    let changed = WorkspacePath::new("src/one").unwrap();
    let is_told = compared.unwrap().into_iter().map(|found| {
        let found = found.unwrap();
        found.not_known_before.holds(&changed) && found.untold.changed_unknown.holds(&changed)
    });
    assert_eq!(is_told.collect::<Vec<_>>(), [false, true]);
}

#[tokio::test]
async fn a_large_file_that_changed_is_told_though_the_first_snapshot_had_not_looked_there() {
    let scratch = Scratch::new();
    let mut story = Story::begin(&scratch, 0).await;
    let work = scratch.path("work");
    for name in ["a/large", "b/1", "c/2"] {
        let file = work.join(name);
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(file, "1").unwrap();
    }
    let grow = |bytes| {
        let file = File::options().write(true).open(work.join("a/large"));
        file.unwrap().set_len(bytes).unwrap();
    };
    grow(12_000_000);
    story.copy_a_group();
    for step in [Step::Begin, Step::End, Step::Copy, Step::Copy, Step::Begin] {
        story.step(step);
    }
    grow(13_000_000);
    story.report(vec![WorkspacePath::new("a/large").unwrap()]);
    story.step(Step::End);
    let now = story.snapshot_on_copy(&[]);
    let plan = story.plan("on-copy", &now).await.unwrap();
    assert_eq!(plan.not_tracked.changed_large_files, ["a/large"]);
    assert_eq!(plan.not_tracked.not_known, [""; 0]);
}

/// What a plan does with each path: puts it back in some way, or leaves it alone.
fn answers(plan: &RewindPlan) -> BTreeMap<String, String> {
    let restore = plan.restore.iter();
    let restore = restore.map(|it| (it.path.to_string(), format!("{:?} {:?}", it.now, it.then)));
    let left = plan.left_alone.iter();
    let left = left.map(|(path, _)| (path.to_string(), "left alone".to_owned()));
    restore.chain(left).collect()
}

/// The id of what each file holds once `plan` is done, when they held `now` before.
fn afterwards(plan: &RewindPlan, now: &BTreeMap<String, String>) -> BTreeSet<String> {
    let mut held = now.clone();
    for path in &plan.restore {
        held.remove(&path.path.to_string());
        if let Some(Stored::File { contents, .. }) = &path.then {
            held.insert(path.path.to_string(), contents.clone());
        }
    }
    held.into_values().collect()
}

/// Lets a session go through random changes, as `seed` has it, and checks that each path of the
/// rewind is treated as after whole snapshots or named as not known, and that no contents are lost.
async fn assert_same_or_named(seed: u64) {
    let scratch = Scratch::new();
    let mut story = Story::begin(&scratch, seed).await;
    for _ in 0..8 {
        story.change();
    }
    story.program.changed.clear();
    story.copy_a_group();
    for _ in 0..5 {
        story.go_on();
    }
    let [whole_now, on_copy_now] = story.snapshots(&[]);
    let now_held = story.held(&whole_now);
    let mut plans = Vec::new();
    for (id, now) in [("whole", whole_now), ("on-copy", on_copy_now)] {
        let Some(plan) = story.plan(id, &now).await else {
            return;
        };
        plans.push(plan);
    }
    let removed = plans[1].restore.iter().filter(|path| path.then.is_none());
    let [kept, kept_on_copy] = [0, 1].map(|number| afterwards(&plans[number], &now_held));
    for path in removed {
        let Some(contents) = now_held.get(&path.path.to_string()) else {
            continue;
        };
        assert!(
            kept_on_copy.contains(contents) || !kept.contains(contents),
            "seed {seed}: what {} holds is lost",
            path.path
        );
    }
    let (whole, on_copy) = (answers(&plans[0]), answers(&plans[1]));
    let not_known = &plans[1].not_tracked.not_known;
    let is_named = |path: &str| {
        let path = WorkspacePath::new(path).expect("the path is sound");
        not_known.iter().any(|place| {
            let place = WorkspacePath::new(place.as_str()).expect("the path is sound");
            path == place || path.is_in(&place)
        })
    };
    let paths: BTreeSet<_> = whole.keys().chain(on_copy.keys()).collect();
    for path in paths {
        let (expected, found) = (whole.get(path), on_copy.get(path));
        let is_left = found.is_none_or(|found| found == "left alone");
        assert!(
            expected == found || is_left && (found.is_some() || is_named(path)),
            "seed {seed}: {path} is {found:?} and not {expected:?}, with {not_known:?} not known"
        );
    }
}

#[tokio::test]
async fn one_random_rewind_on_a_copy_is_as_on_whole_snapshots_or_names_what_it_leaves() {
    assert_same_or_named(6).await;
}

#[tokio::test]
async fn another_random_rewind_on_a_copy_is_as_on_whole_snapshots_or_names_what_it_leaves() {
    assert_same_or_named(13).await;
}

#[tokio::test]
async fn a_third_random_rewind_on_a_copy_is_as_on_whole_snapshots_or_names_what_it_leaves() {
    assert_same_or_named(15).await;
}

#[tokio::test]
async fn a_fourth_random_rewind_on_a_copy_is_as_on_whole_snapshots_or_names_what_it_leaves() {
    assert_same_or_named(20).await;
}

/// One thing that happens in a workspace of the files `b/1` and `c/2`, which are the first group to
/// be copied, and the file `a/one`.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// `a/one` gets these contents, and the watch tells of it.
    Write(&'static str),
    /// `a/one` gets these contents while no watch runs.
    WriteUnseen(&'static str),
    /// `a/one` becomes the file `b/new`.
    Move,
    /// A call begins.
    Begin,
    /// A call begins that edits `a/one`, so its snapshot knows it.
    BeginKnowing,
    /// The call ends.
    End,
    /// A snapshot is taken that no record names.
    Snapshot,
    /// The copy has the next group.
    Copy,
    /// The copy begins again, so that it knows nothing.
    StartOver,
}

impl Story<'_> {
    fn step(&mut self, step: Step) {
        let edited = [WorkspacePath::new("a/one").expect("the path is sound")];
        let work = self.scratch.path("work");
        let write = |contents| {
            fs::write(work.join("a/one"), contents).expect("the workspace is writable");
        };
        match step {
            Step::Write(contents) => {
                write(contents);
                self.report(edited.to_vec());
            }
            Step::WriteUnseen(contents) => write(contents),
            Step::Move => {
                let moved = fs::rename(work.join("a/one"), work.join("b/new"));
                moved.expect("the workspace is writable");
                let [old] = edited;
                let new = WorkspacePath::new("b/new").expect("the path is sound");
                self.report(vec![old, new]);
            }
            Step::Begin | Step::BeginKnowing => {
                let knows = matches!(step, Step::BeginKnowing);
                let on_copy = self.snapshot_on_copy(if knows { &edited } else { &[] });
                begin(&mut self.on_copy, self.second, &on_copy);
            }
            Step::End => {
                let on_copy = self.snapshot_on_copy(&[]);
                end(&mut self.on_copy, self.second, &on_copy);
            }
            Step::Snapshot => drop(self.snapshot_on_copy(&[])),
            Step::Copy => self.copy_a_group(),
            Step::StartOver => self.start_over(),
        }
    }
}

/// What the rewind does with `a/one` or `b/new`.
#[derive(Debug, PartialEq)]
enum Answer {
    /// It gets these contents.
    PutBack(&'static str),
    LeftAlone,
    /// It is only named as not known.
    Named,
}

/// Asserts what a rewind to before all calls does in a session of these steps.
async fn assert_answer(steps: &[Step], expected: Answer) {
    let scratch = Scratch::new();
    let mut story = Story::begin(&scratch, 0).await;
    for folder in ["work/a", "work/b", "work/c"] {
        fs::create_dir(scratch.path(folder)).expect("the workspace is writable");
    }
    for (name, contents) in [("b/1", "first"), ("c/2", "second"), ("a/one", "one")] {
        fs::write(scratch.path("work").join(name), contents).expect("it is writable");
    }
    let is_moved = steps.iter().any(|step| matches!(step, Step::Move));
    for step in steps {
        story.step(*step);
    }
    let now = story.snapshot_on_copy(&[]);
    let plan = story.plan("on-copy", &now).await.expect("a call was made");
    let path = if is_moved { "b/new" } else { "a/one" };
    let put_back = plan.restore.iter().find(|it| it.path.to_string() == path);
    let is_left = plan.left_alone.iter().any(|(it, _)| it.to_string() == path);
    let is_named = plan
        .not_tracked
        .not_known
        .iter()
        .any(|it| it == "a" || it == path);
    let found = match put_back.map(|path| &path.then) {
        Some(Some(Stored::File { contents, .. })) => Answer::PutBack(story.contents(contents)),
        Some(then) => panic!("{path} becomes {then:?}"),
        None if is_left => Answer::LeftAlone,
        None => {
            assert!(is_named, "nothing is said of {path}");
            Answer::Named
        }
    };
    assert_eq!(found, expected);
}

#[tokio::test]
async fn a_change_by_a_later_call_is_put_back_where_nobody_had_looked_at_first() {
    use Step::{Begin, Copy, End, Write};
    let steps = [
        Copy,
        Begin,
        End,
        Copy,
        Begin,
        Write("two"),
        End,
        Begin,
        Write("three"),
        End,
    ];
    assert_answer(&steps, Answer::PutBack("one")).await;
}

#[tokio::test]
async fn a_change_by_a_call_before_anyone_had_looked_is_named() {
    use Step::{Begin, Copy, End, Write};
    let steps = [Copy, Begin, Write("two"), End, Copy];
    assert_answer(&steps, Answer::Named).await;
}

#[tokio::test]
async fn a_change_is_put_back_though_its_call_ended_without_knowing_the_file() {
    use Step::{BeginKnowing, Copy, End, StartOver, Write};
    let steps = [Copy, BeginKnowing, Write("two"), StartOver, Copy, End, Copy];
    assert_answer(&steps, Answer::PutBack("one")).await;
}

#[tokio::test]
async fn a_change_is_put_back_though_one_of_the_calls_that_made_it_ended_without_knowing_it() {
    use Step::{Begin, Copy, End, StartOver, Write};
    let steps = [
        Copy,
        Copy,
        Begin,
        Write("two"),
        End,
        Begin,
        StartOver,
        Write("three"),
        Copy,
        End,
        Copy,
        Begin,
        Write("two"),
        End,
    ];
    assert_answer(&steps, Answer::PutBack("one")).await;
}

#[tokio::test]
async fn a_change_by_someone_else_after_a_call_that_lost_the_file_is_left_alone() {
    use Step::{Begin, BeginKnowing, Copy, End, StartOver, Write};
    let steps = [
        Copy,
        BeginKnowing,
        StartOver,
        Copy,
        End,
        Write("two"),
        Begin,
        End,
        Copy,
    ];
    assert_answer(&steps, Answer::LeftAlone).await;
}

#[tokio::test]
async fn a_change_by_someone_else_before_a_snapshot_that_no_record_names_is_left_alone() {
    use Step::{Begin, BeginKnowing, Copy, End, Snapshot, StartOver, Write};
    let steps = [
        Copy,
        BeginKnowing,
        StartOver,
        Copy,
        End,
        Write("two"),
        Snapshot,
        Begin,
        End,
        Copy,
    ];
    assert_answer(&steps, Answer::LeftAlone).await;
}

#[tokio::test]
async fn a_change_by_someone_else_while_halter_does_not_run_is_left_alone() {
    use Step::{Begin, BeginKnowing, Copy, End, StartOver, WriteUnseen};
    let steps = [
        Copy,
        BeginKnowing,
        StartOver,
        Copy,
        End,
        WriteUnseen("two"),
        StartOver,
        Copy,
        Begin,
        End,
        Copy,
    ];
    assert_answer(&steps, Answer::LeftAlone).await;
}

#[tokio::test]
async fn a_change_nobody_saw_is_left_alone_though_a_call_changed_it_back() {
    use Step::{Begin, Copy, End, StartOver, Write, WriteUnseen};
    let steps = [
        Copy,
        Copy,
        Begin,
        Write("two"),
        End,
        StartOver,
        WriteUnseen("three"),
        Copy,
        Begin,
        End,
        Copy,
        Begin,
        Write("two"),
        End,
    ];
    assert_answer(&steps, Answer::LeftAlone).await;
}

#[tokio::test]
async fn a_file_that_a_call_moved_to_where_everything_is_known_is_left_alone() {
    use Step::{Begin, Copy, End, Move};
    let steps = [Copy, Begin, Move, End, Copy];
    assert_answer(&steps, Answer::LeftAlone).await;
}
