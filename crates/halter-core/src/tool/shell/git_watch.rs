//! The watch over the project's Git repositories around one command, taken in the session's sandbox
//! through the halter binary's git watch mode.

use std::future::ready;
use std::mem;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::process::Command;
use tokio::sync::{Mutex, MutexGuard};

use super::entry_process::{NoAnswer, ask_once};
use super::{Ending, Launch, Shell};
use crate::clock::Clock;
use crate::nested_git::known_folders::KnownFolder;
use crate::nested_git::search_memory::{SearchMemory, Since};
use crate::nested_git::serve_watch::{WatchRequest, WatchStep, Watched};
use crate::nested_git::state::Repositories;
use crate::nested_git::{GIT_WATCH_MODE, GitFindings, WatchedPlaces};
use crate::sandbox::seatbelt::SANDBOX_EXEC;
use crate::shared_watch::SharedWatch;
use crate::workspace_path::WorkspacePath;
use crate::workspace_watch::{Changes, WatchReader, WorkspaceWatch};

/// How long one look may take. It takes a second or so in the largest projects.
const LOOK_LIMIT: Duration = Duration::from_secs(60);

/// The fewest folders in a workspace for which it is worth to ask what changed. In a smaller one a
/// look at all of them is as fast: on a Mac it takes 12 ms for each thousand, and the question 30 ms.
const WORTH_ASKING: usize = 4_000;

/// The fewest files and folders for which it is worth to ask what changed, however few folders they
/// lie in. Reading 100,000 names takes as long as reading 12,000 folders with little in them.
const NAMES_WORTH_ASKING: usize = 40_000;

/// How long the watch may take to say what changed. A look everywhere takes less.
const ANSWER_LIMIT: Duration = Duration::from_secs(1);

/// The most changes that a search goes by.
const MOST_CHANGES: usize = 2_000;

const TOO_LONG: &str = "it took too long";

/// What the repositories held before what is not looked after yet.
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedLook {
    /// Before the first command that was not looked after yet, for shells whose commands may run side
    /// by side and change the same places.
    ///
    /// Each of these commands is undone by it. So what one of them planted never counts as there
    /// before another, and neither does what was planted before a look that failed. It is locked
    /// during a look and an undo, so no command starts in the middle of one and no two undo the same
    /// thing.
    before: Arc<Mutex<Option<Arc<Repositories>>>>,
    /// Before the first of the jobs that may run beside the commands. A helper's shells have none,
    /// since what jobs add is looked after by the session's own.
    ///
    /// It counts for every command until no job runs. So nothing that is new since is taken for the
    /// user's, not even in a repository that the jobs can't write: a command can give a job a way
    /// in, as by a second name for a file.
    before_jobs: Arc<std::sync::Mutex<Option<Repositories>>>,
    /// What the last search left for the next one.
    last: Arc<Mutex<LastSearch>>,
}

/// What a search left for the next one, so that it can look only where something changed.
#[derive(Debug, Default)]
struct LastSearch {
    seen: Option<SearchMemory>,
    /// Whether it ended well and still saw nothing to go on from. The next one will not either as
    /// long as the places are the same, so nobody has to listen for it.
    is_no_use: bool,
    /// Every link in the workspace, sorted.
    links: Vec<WorkspacePath>,
    /// Hears of every change since that search began.
    reader: Option<WatchReader>,
    /// The folders with many names that need not be read again while they are as they were.
    known: Vec<KnownFolder>,
}

impl LastSearch {
    /// Keeps what a search that ended well has `seen` for the next one.
    fn leave(&mut self, seen: Option<SearchMemory>) {
        self.is_no_use = seen.is_none();
        self.seen = seen;
    }
}

/// Whether one of `links`, which are sorted, was at `path` or below it.
fn had_a_link(path: &WorkspacePath, links: &[WorkspacePath]) -> bool {
    let inside = [path.as_bytes(), b"/"].concat();
    let first = links.partition_point(|link| link.as_bytes() < inside.as_slice());
    links.binary_search(path).is_ok()
        || links
            .get(first)
            .is_some_and(|link| link.as_bytes().starts_with(&inside))
}

impl SharedLook {
    /// A look from before a job that still runs.
    #[cfg(test)]
    pub(crate) fn before_a_job() -> SharedLook {
        let look = SharedLook::default();
        *look.before_jobs() = Some(Repositories::default());
        look
    }

    /// Whether nothing is still to be looked after: no job runs that may add to the repositories, and
    /// no look or undo failed or is under way.
    pub(crate) fn is_settled(&self) -> bool {
        self.before.try_lock().is_ok_and(|before| before.is_none()) && self.before_jobs().is_none()
    }

    fn before_jobs(&self) -> std::sync::MutexGuard<'_, Option<Repositories>> {
        self.before_jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where to look for repositories, and what is still to be undone there.
#[derive(Debug)]
pub(super) struct GitWatch {
    pub(super) places: WatchedPlaces,
    pub(super) look: SharedLook,
    /// What tells where something changed, if anything does.
    pub(super) watch: Option<SharedWatch>,
}

impl GitWatch {
    /// The watch over the workspace, when the last search found it worth to ask and it watches every
    /// folder. The first call for a large workspace starts it, and it takes a while to get there.
    /// While no search has said how large the workspace is, only one that runs already will do.
    async fn reliable(&self, last: &LastSearch) -> Option<&WorkspaceWatch> {
        let is_worth_it =
            |seen: &SearchMemory| seen.folders >= WORTH_ASKING || seen.names >= NAMES_WORTH_ASKING;
        let watch = self.watch.as_ref()?;
        let watch = match &last.seen {
            None if last.is_no_use => return None,
            None => watch.if_started()?,
            Some(seen) if is_worth_it(seen) => watch.started().ok()?,
            Some(_) => return None,
        };
        tokio::select! {
            biased;
            watching = watch.is_watching() => watching.ok()?,
            () = ready(()) => return None,
        }
        // Who needs to know what was mounted since asks for that too, which takes longer.
        watch.watches_all().then_some(watch)
    }

    /// Gets the next search ready. The place for what it leaves is empty until then, so the one after
    /// a search that failed or was ended looks everywhere.
    async fn prepare_search(&self, clock: &impl Clock) -> Prepared<'_> {
        let mut place = self.look.last.lock().await;
        let mut last = mem::take(&mut *place);
        let watch = self.reliable(&last).await;
        let since = match watch {
            Some(watch) => since_last(watch, &mut last, clock).await,
            None => None,
        };
        // It reads no others again, and what it is sent and sends back stays small so.
        if since.is_some() {
            last.known.retain(KnownFolder::is_in_git);
        }
        if since.is_none() {
            last.reader = match watch {
                // A new one hears of all that changes after the search has begun. While a disk that
                // was mounted later hides something, the search can't see it, and nothing tells when
                // the disk is gone. So the one after such a search looks everywhere too.
                Some(watch) if watch.tells_of_all().await => Some(watch.reader()),
                _ => None,
            };
        }
        Prepared { place, last, since }
    }
}

/// A search that is about to begin.
struct Prepared<'a> {
    /// Where to put what it leaves.
    place: MutexGuard<'a, LastSearch>,
    /// What the last one left and still holds after this one.
    last: LastSearch,
    /// What it can go on from, if anything.
    since: Option<Since>,
}

/// What the next search can go on from: what the `last` one saw, which is taken out of it, and all
/// that its reader heard of since. None when `watch` can't tell, or something could have changed
/// without a word.
async fn since_last(
    watch: &WorkspaceWatch,
    last: &mut LastSearch,
    clock: &impl Clock,
) -> Option<Since> {
    let seen = last.seen.take()?;
    let reader = last.reader.as_ref()?;
    let asked = async { tokio::join!(watch.changes_for(reader, clock), watch.tells_of_all()) };
    let (told, tells_of_all) = tokio::select! {
        biased;
        answers = asked => answers,
        () = clock.sleep(ANSWER_LIMIT) => return None,
    };
    let changed = all_changes(told.ok()?)?;
    // An older link can lead elsewhere once one on its way is gone.
    if changed.iter().any(|path| had_a_link(path, &last.links)) {
        return None;
    }
    // Asked again, since a folder that is new can be one that the system does not watch.
    (tells_of_all && watch.watches_all()).then_some(Since { seen, changed })
}

/// The path of each of `changes`. None when the system lost track of some, or when there are so many
/// that a search everywhere is as fast.
fn all_changes(changes: Changes) -> Option<Vec<WorkspacePath>> {
    let Changes {
        mut changed,
        permissions,
        lost_track,
    } = changes;
    changed.extend(permissions);
    (!lost_track && changed.len() <= MOST_CHANGES).then_some(changed)
}

impl Shell {
    /// Looks at the repositories before a command. None for a shell that watches none.
    ///
    /// Fails with how the command counts as ended, since it must not run then: with what `stop`
    /// gave when that came first, or as could not start when nobody can say what is there,
    /// also after `LOOK_LIMIT`. Other shells that share its look have their turn first.
    pub(crate) async fn look_at_git(
        &self,
        stop: impl Future<Output = Ending>,
        clock: &impl Clock,
    ) -> Result<Option<Arc<Repositories>>, Ending> {
        let Some(watch) = &self.git_watch else {
            return Ok(None);
        };
        let could_not = |why: String| Ending::CouldNotStart(could_not_look(&why));
        let over = async {
            tokio::select! {
                ending = stop => ending,
                () = clock.sleep(LOOK_LIMIT) => could_not(TOO_LONG.to_owned()),
            }
        };
        let looked = self.repositories_before(watch, over, clock).await?;
        looked.map(Some).map_err(could_not)
    }

    /// Whether a look at the repositories in reach ends well within `limit`. It changes nothing.
    pub(crate) async fn can_look_at_git(&self, limit: Duration, clock: &impl Clock) -> bool {
        let Some(watch) = &self.git_watch else {
            return true;
        };
        let asked = self.ask_git_watch(watch, WatchStep::Look, clock.sleep(limit), clock);
        let looked: Result<Result<Repositories, String>, ()> = asked.await;
        matches!(looked, Ok(Ok(_)))
    }

    /// Looks at the repositories before a job starts, and returns the folders of those that it must
    /// not write. What it adds all the same, or to others, is taken away by the undo after a command
    /// that runs beside it, and by [`Shell::undo_of_jobs`].
    ///
    /// Fails with why nobody can say what is there, also after `LOOK_LIMIT`, and then the job must
    /// not start.
    pub(crate) async fn look_before_a_job(
        &self,
        clock: &impl Clock,
    ) -> Result<Vec<PathBuf>, String> {
        let Some(watch) = &self.git_watch else {
            return Ok(Vec::new());
        };
        let asked = self
            .ask_git_watch(watch, WatchStep::Look, clock.sleep(LOOK_LIMIT), clock)
            .await;
        let now: Repositories = asked
            .unwrap_or_else(|()| Err(TOO_LONG.to_owned()))
            .map_err(|why| could_not_look(&why))?;
        let closed = now.to_close_to_a_job();
        // After an undo that failed, what is there now is not what was there before.
        let not_undone = watch.look.before.lock().await.as_deref().cloned();
        let mut before_jobs = watch.look.before_jobs();
        if before_jobs.is_none() {
            *before_jobs = Some(not_undone.unwrap_or(now));
        }
        Ok(closed)
    }

    /// Lets `before` count as there before for the next undo too, after an undo that may have come
    /// too early for something that still writes.
    pub(crate) async fn count_as_before(&self, before: Repositories) {
        if let Some(watch) = &self.git_watch {
            *watch.look.before.lock().await = Some(Arc::new(before));
        }
    }

    /// Takes away what jobs added to the repositories, as the undo after a command does, and what
    /// came after an undo that has to be done again. There is nothing to find when there is no such
    /// undo and no job started since [`Shell::forget_jobs`].
    pub(crate) async fn undo_of_jobs(&self, clock: &impl Clock) -> GitFindings {
        let Some(watch) = &self.git_watch else {
            return GitFindings::default();
        };
        // What another shell's command still holds is for the undo after that one.
        let is_left = |before: &Arc<Repositories>| Arc::strong_count(before) == 1;
        let left_over = watch.look.before.lock().await.as_ref().is_some_and(is_left);
        if !left_over && watch.look.before_jobs().is_none() {
            return GitFindings::default();
        }
        let looked = self.repositories_before(watch, clock.sleep(LOOK_LIMIT), clock);
        match looked.await.unwrap_or_else(|()| Err(TOO_LONG.to_owned())) {
            Ok(before) => self.undo_in_git(before, clock).await,
            Err(why) => GitFindings {
                not_looked: Some(why),
                ..GitFindings::default()
            }
            .shown(&self.mask),
        }
    }

    /// Lets what is there now count as there before the next job. Call it after an undo while no job
    /// runs.
    pub(crate) fn forget_jobs(&self) {
        if let Some(watch) = &self.git_watch {
            *watch.look.before_jobs() = None;
        }
    }

    /// What counts as there before what is not looked after yet, or why nobody can say. When `over`
    /// comes first, what it gave is the error.
    async fn repositories_before<T>(
        &self,
        watch: &GitWatch,
        over: impl Future<Output = T>,
        clock: &impl Clock,
    ) -> Result<Result<Arc<Repositories>, String>, T> {
        let mut over = pin!(over);
        let mut look = tokio::select! {
            biased;
            look = watch.look.before.lock() => look,
            over = &mut over => return Err(over),
        };
        if let Some(before) = &*look {
            return Ok(Ok(Arc::clone(before)));
        }
        let before_jobs = watch.look.before_jobs().clone();
        let before = if let Some(before) = before_jobs {
            Arc::new(before)
        } else {
            match self
                .ask_git_watch(watch, WatchStep::Look, over, clock)
                .await?
            {
                Ok(now) => Arc::new(now),
                Err(why) => return Ok(Err(why)),
            }
        };
        *look = Some(Arc::clone(&before));
        Ok(Ok(before))
    }

    /// Takes away what a command added to the repositories since `before` that could start a
    /// program. Gives up after `LOOK_LIMIT`. The findings say so then, and the undo after the next
    /// command takes that away too.
    pub(crate) async fn undo_in_git(
        &self,
        before: Arc<Repositories>,
        clock: &impl Clock,
    ) -> GitFindings {
        let Some(watch) = &self.git_watch else {
            return GitFindings::default();
        };
        let step = WatchStep::Undo(Repositories::clone(&before));
        let mut over = pin!(clock.sleep(LOOK_LIMIT));
        let turn = tokio::select! {
            biased;
            look = watch.look.before.lock() => Some(look),
            () = &mut over => None,
        };
        let too_long = || Err(TOO_LONG.to_owned());
        let asked = match turn {
            Some(mut look) => {
                let asked = self.ask_git_watch(watch, step, over, clock).await;
                // The other shells whose commands still run hold it too.
                let is_last = Arc::strong_count(&before) == 2;
                if is_last && matches!(asked, Ok(Ok(_))) {
                    *look = None;
                }
                asked.unwrap_or_else(|()| too_long())
            }
            None => too_long(),
        };
        let findings = asked.unwrap_or_else(|why| GitFindings {
            not_looked: Some(why),
            ..GitFindings::default()
        });
        findings.shown(&self.mask)
    }

    /// Has the git watch mode take one `step`, in the sandbox. When `over` comes first, the mode is
    /// ended, and what `over` gave is the error. The search after one that failed or was ended looks
    /// everywhere.
    async fn ask_git_watch<A: DeserializeOwned, T>(
        &self,
        watch: &GitWatch,
        step: WatchStep,
        over: impl Future<Output = T>,
        clock: &impl Clock,
    ) -> Result<Result<A, String>, T> {
        let mut over = pin!(over);
        let prepared = tokio::select! {
            biased;
            prepared = watch.prepare_search(clock) => prepared,
            why = &mut over => return Err(why),
        };
        let Prepared {
            mut place,
            mut last,
            since,
        } = prepared;
        let request = WatchRequest {
            step,
            places: watch.places.clone(),
            since,
            known: mem::take(&mut last.known),
        };
        let ran: Result<Watched<A>, String> = self.run_git_watch(&request, over).await?;
        Ok(ran.map(|watched| {
            last.leave(watched.seen);
            last.known = watched.known;
            if let Some(mut links) = watched.links {
                links.sort();
                last.links = links;
            }
            *place = last;
            watched.answer
        }))
    }

    /// Runs the git watch mode for one request, until `over` comes first.
    async fn run_git_watch<A: DeserializeOwned, T>(
        &self,
        request: &WatchRequest,
        over: impl Future<Output = T>,
    ) -> Result<Result<A, String>, T> {
        let (program, start) = match &self.launch {
            Launch::Plain => return Ok(Err("commands run outside a sandbox".to_owned())),
            Launch::Seatbelt { seatbelt, .. } => {
                let mut program = Command::new(SANDBOX_EXEC);
                program
                    .args(seatbelt.mode_arguments(GIT_WATCH_MODE))
                    .current_dir(&self.workspace);
                (program, None)
            }
            Launch::Bubblewrap { bubblewrap, .. } => match bubblewrap.start_mode(GIT_WATCH_MODE) {
                Ok(start) => {
                    let mut program = Command::new(bubblewrap.program());
                    program.args(start.arguments());
                    (program, Some(start))
                }
                Err(problem) => return Ok(Err(problem)),
            },
        };
        let answered = tokio::select! {
            // Biased, so an answer that is there counts.
            biased;
            answer = ask_once(program, request) => Ok(answer),
            why = over => Err(why),
        };
        if let Some(start) = start {
            start.restore_protected();
        }
        Ok(answered?.map_err(|no_answer| match no_answer {
            NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem) => problem,
        }))
    }
}

/// Whether `why`, the reason that a command or a job could not start, is a look that took too long.
pub(crate) fn is_a_slow_look(why: &str) -> bool {
    why == could_not_look(TOO_LONG)
}

/// Whether what came of the look after a command is that it took too long.
pub(crate) fn was_a_slow_undo(findings: &GitFindings) -> bool {
    findings.not_looked.as_deref() == Some(TOO_LONG)
}

fn could_not_look(why: &str) -> String {
    format!("the project's Git repositories could not be looked at: {why}")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use jiff::Timestamp;

    use super::*;
    use crate::clock::ManualClock;

    fn path(path: &str) -> WorkspacePath {
        WorkspacePath::new(path).expect("the tests use plain paths")
    }

    fn changes(changed: usize) -> Changes {
        Changes {
            changed: (0..changed).map(|file| path(&file.to_string())).collect(),
            permissions: vec![path("opened")],
            lost_track: false,
        }
    }

    #[test]
    fn changes_are_gone_by_only_when_all_are_told() {
        let told = [path("0"), path("opened")];
        assert_eq!(all_changes(changes(1)).as_deref(), Some(&told[..]));
        let lost = Changes {
            lost_track: true,
            ..changes(1)
        };
        assert_eq!(all_changes(lost), None);
        assert!(all_changes(changes(MOST_CHANGES - 1)).is_some());
        assert_eq!(all_changes(changes(MOST_CHANGES)), None);
    }

    /// A workspace with a watch, and what the last search in it left. Its folder goes with it.
    struct Watched {
        scratch: PathBuf,
        watch: GitWatch,
        clock: ManualClock,
    }

    impl Watched {
        fn new(name: &str) -> Watched {
            let folder = format!("git-watch-{name}-{}", std::process::id());
            let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/tmp")
                .join(folder);
            fs::create_dir_all(scratch.join("work")).expect("the build's folder is writable");
            let scratch = scratch.canonicalize().expect("it was just made");
            let watch = GitWatch {
                places: WatchedPlaces::default(),
                look: SharedLook::default(),
                watch: Some(SharedWatch::new(
                    scratch.join("work"),
                    scratch.join("beside"),
                    "run-1".to_owned(),
                )),
            };
            Watched {
                scratch,
                watch,
                clock: ManualClock::new(Timestamp::UNIX_EPOCH),
            }
        }

        fn workspace_watch(&self) -> &WorkspaceWatch {
            let watch = self.watch.watch.as_ref().expect("it has one");
            watch.started().expect("the system watches the folder")
        }

        /// What the next search goes on from, and whether somebody hears of what changes after it.
        /// The search then leaves that it saw `folders` with nothing in them.
        async fn search(&self, folders: usize) -> (Option<Vec<WorkspacePath>>, bool) {
            self.search_that_leaves(Some(seen(folders, 0))).await
        }

        /// As [`Watched::search`], with what the search leaves.
        async fn search_that_leaves(
            &self,
            seen: Option<SearchMemory>,
        ) -> (Option<Vec<WorkspacePath>>, bool) {
            let Prepared {
                mut place,
                mut last,
                since,
            } = self.watch.prepare_search(&self.clock).await;
            let hears = last.reader.is_some();
            last.leave(seen);
            last.links = vec![path("a/link"), path("link")];
            *place = last;
            (since.map(|since| since.changed), hears)
        }
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            // What stays behind lies in the build's own temporary folder.
            let _ = fs::remove_dir_all(&self.scratch);
        }
    }

    fn seen(folders: usize, names: usize) -> SearchMemory {
        let nothing = serde_json::json!({
            "leads": [], "git_folders": [], "named_git": [], "led_on_by": null, "folders": folders,
            "names": names,
        });
        serde_json::from_value(nothing).expect("it has every part")
    }

    #[tokio::test]
    async fn a_search_goes_on_from_the_last_one_in_a_large_workspace_that_is_watched() {
        let watched = Watched::new("large");
        assert_eq!(watched.search(WORTH_ASKING).await, (None, false));
        watched.workspace_watch().is_watching().await.unwrap();
        fs::write(watched.scratch.join("work/early"), "").unwrap();
        // This search looks everywhere, since nobody heard of what changed before.
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        fs::write(watched.scratch.join("work/file"), "").unwrap();
        let (since, hears) = watched.search(WORTH_ASKING).await;
        assert!(since.unwrap().contains(&path("file")));
        assert!(hears);
        // One that failed or was ended leaves nothing, but the next one begins to listen again.
        drop(watched.watch.prepare_search(&watched.clock).await);
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        assert!(watched.search(WORTH_ASKING).await.0.is_some());
    }

    #[tokio::test]
    async fn a_search_looks_everywhere_when_a_link_is_gone() {
        let watched = Watched::new("links");
        watched.workspace_watch().is_watching().await.unwrap();
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        let folder = watched.scratch.join("work/a");
        fs::create_dir(&folder).unwrap();
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        fs::write(folder.join("file"), "").unwrap();
        assert!(watched.search(WORTH_ASKING).await.0.is_some());
    }

    #[tokio::test]
    async fn a_search_of_what_changed_is_told_only_of_known_folders_in_git() {
        let known = |path: &str| -> KnownFolder {
            let stamp = serde_json::json!({"disk": 1, "inode": 2, "changed": [3, 4]});
            let known = serde_json::json!({
                "path": path, "stamp": stamp, "folders": [], "names": 100,
            });
            serde_json::from_value(known).expect("it has every part")
        };
        let both = vec![known("/work/files"), known("/work/.git/objects/00")];
        let watched = Watched::new("known");
        watched.workspace_watch().is_watching().await.unwrap();
        for expected in [&both[..], &both[1..]] {
            watched.watch.look.last.lock().await.known = both.clone();
            let mut prepared = watched.watch.prepare_search(&watched.clock).await;
            assert_eq!(prepared.last.known, expected);
            prepared.last.seen = Some(seen(WORTH_ASKING, 0));
            *prepared.place = prepared.last;
        }
    }

    #[test]
    fn a_link_is_known_at_a_path_and_below_it() {
        let links = ["a-b", "a/link", "a/link-2", "b/c/link"].map(path);
        for had in ["a", "a-b", "a/link", "b", "b/c", "b/c/link"] {
            assert!(had_a_link(&path(had), &links), "{had}");
        }
        for never in ["a/lin", "a/link/below", "a-", "b/c/link-3", "c", "0"] {
            assert!(!had_a_link(&path(never), &links), "{never}");
        }
    }

    #[tokio::test]
    async fn nothing_is_watched_in_a_small_workspace() {
        let watched = Watched::new("small");
        for _ in 0..3 {
            let left = Some(seen(WORTH_ASKING - 1, NAMES_WORTH_ASKING - 1));
            assert_eq!(watched.search_that_leaves(left).await, (None, false));
        }
        assert!(!watched.scratch.join("beside").exists());
        // Nobody asks one that runs for something else either, once the size is known.
        let watched = Watched::new("small-watched");
        watched.workspace_watch().is_watching().await.unwrap();
        for hears in [true, false, false] {
            assert_eq!(watched.search(WORTH_ASKING - 1).await, (None, hears));
        }
    }

    #[tokio::test]
    async fn nobody_listens_for_a_search_that_cannot_go_on_from_the_last_one() {
        let watched = Watched::new("no-use");
        watched.workspace_watch().is_watching().await.unwrap();
        for hears in [true, false, false] {
            assert_eq!(watched.search_that_leaves(None).await, (None, hears));
        }
        // It can again once one leaves something.
        for hears in [false, true] {
            assert_eq!(watched.search(WORTH_ASKING).await, (None, hears));
        }
        assert!(watched.search(WORTH_ASKING).await.0.is_some());
    }

    #[tokio::test]
    async fn a_workspace_with_many_files_in_one_folder_is_watched() {
        let watched = Watched::new("files");
        watched.workspace_watch().is_watching().await.unwrap();
        let left = || Some(seen(1, NAMES_WORTH_ASKING));
        let first = watched.search_that_leaves(left()).await;
        assert_eq!(first, (None, true));
        let (since, _) = watched.search_that_leaves(left()).await;
        assert!(since.is_some());
    }

    #[tokio::test]
    async fn a_search_looks_everywhere_once_the_watch_has_ended() {
        let watched = Watched::new("ended");
        watched.workspace_watch().is_watching().await.unwrap();
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        let moved = watched.scratch.join("moved");
        fs::rename(watched.scratch.join("work"), moved).unwrap();
        assert!(!matches!(watched.search(WORTH_ASKING).await, (Some(_), _)));
        assert_eq!(watched.search(WORTH_ASKING).await, (None, false));
    }

    /// What a search leaves when `watch` hears of what changes after it.
    #[cfg(target_os = "linux")]
    fn heard_by(watch: &WorkspaceWatch) -> LastSearch {
        LastSearch {
            seen: Some(seen(1, 1)),
            reader: Some(watch.reader()),
            ..LastSearch::default()
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_search_looks_everywhere_when_the_watch_cannot_tell_of_all() {
        let watched = Watched::new("not-all");
        let markers = watched.scratch.join("markers");
        fs::create_dir(&markers).unwrap();
        let watch = WorkspaceWatch::start(&watched.scratch.join("work"), &markers).unwrap();
        watch.is_watching().await.unwrap();
        let since = async |watch: &WorkspaceWatch| {
            since_last(watch, &mut heard_by(watch), &watched.clock).await
        };
        assert!(since(&watch).await.is_some());
        watch.miss_a_folder();
        assert_eq!(since(&watch).await, None);
        let mut watch = WorkspaceWatch::start(&watched.scratch.join("work"), &markers).unwrap();
        watch.is_watching().await.unwrap();
        watch.miss_a_mounted_disk();
        assert_eq!(since(&watch).await, None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_search_looks_everywhere_after_a_disk_that_was_mounted_for_a_while() {
        let mut watched = Watched::new("mounted");
        watched.workspace_watch().is_watching().await.unwrap();
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        assert!(watched.search(WORTH_ASKING).await.0.is_some());
        let shared = watched.watch.watch.as_mut().unwrap();
        shared.started_mut().miss_a_mounted_disk();
        assert_eq!(watched.search(WORTH_ASKING).await, (None, false));
        let shared = watched.watch.watch.as_mut().unwrap();
        shared.started_mut().miss_no_disk();
        assert_eq!(watched.search(WORTH_ASKING).await, (None, true));
        assert!(watched.search(WORTH_ASKING).await.0.is_some());
    }

    /// macOS tells of a marker in any folder that is at the path, so this can't be done there.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_search_looks_everywhere_when_the_watch_does_not_answer_in_time() {
        let watched = Watched::new("silent");
        let watch = watched.workspace_watch();
        watch.is_watching().await.unwrap();
        let mut last = heard_by(watch);
        // The marker is made and never told of, since its folder is another one now.
        let markers = watched.scratch.join("beside/markers/run-1");
        fs::rename(&markers, watched.scratch.join("away")).unwrap();
        fs::create_dir(&markers).unwrap();
        let clock = &watched.clock;
        let asked = since_last(watch, &mut last, clock);
        let (since, ()) = tokio::join!(asked, clock.advance_through_sleep(ANSWER_LIMIT));
        assert_eq!(since, None);
    }
}
