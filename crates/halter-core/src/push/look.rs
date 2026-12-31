//! Looks at the commits of a push, in the process that Halter starts for it, and packs them.
//!
//! The process runs in the session's sandbox and has no network. It reads the project as a command
//! may, and writes nothing but the folder it is given.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::object_reader::{ObjectReader, is_object_id};
use crate::checkpoint_store::user_repository::{GitFolders, git_folders, repository_top};
use crate::push::ci_files::{is_ci_file, may_hold_ci_files};
use crate::push::key_search::{key_file, key_in};
use crate::push::own_repository::{MOST_PACK_BYTES, OwnRepository};

/// The name of the halter binary's mode that looks at a push.
pub const PUSH_MODE: &str = "push-entry";

/// The file in Halter's folder that holds the pack to send.
pub const PACK_FILE: &str = "commits.pack";

/// The largest file that is searched for keys.
const MOST_SEARCHED_BYTES: u64 = 20 * 1024 * 1024;

/// The most titles of commits that are told.
const MOST_TITLES: usize = 5;

/// The most places that are told of one kind. The user has to read them.
const MOST_PLACES: usize = 20;

/// Why nothing is pushed from a clone whose oldest commit the server may lack.
const SHALLOW: &str = "the clone lacks the older commits of this branch, so GitHub may not get all it \
    needs. The user can run `git fetch --unshallow` first";

/// The start of a file that Git LFS keeps elsewhere.
const LFS_POINTER: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// What to look at, as JSON on the process's standard input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRequest {
    /// The git program.
    pub git: PathBuf,
    /// A folder of Halter's own, which no earlier look has used.
    pub folder: PathBuf,
    /// The workspace, which lies in the project's repository.
    pub workspace: PathBuf,
    /// What it is about.
    pub about: PushQuestion,
}

/// What is asked about the project's repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "question", rename_all = "snake_case")]
pub enum PushQuestion {
    /// What the repository knows of the remote with this name.
    Remote {
        /// Such as `origin`.
        name: String,
    },
    /// What a push of a branch would send.
    Commits {
        /// The local branch, such as `feature-x`.
        branch: String,
        /// The commits that the server's branches are at. What they hold is not sent.
        on_the_server: Vec<String>,
    },
}

/// The answer to a [`PushQuestion::Remote`], as JSON on the process's standard output.
pub type RemoteAnswer = Result<KnownRemote, String>;

/// What a repository knows of one of its remotes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownRemote {
    /// Where a push to it goes.
    pub address: String,
    /// The commit that each of its branches was at when git last looked. A command can write it, so
    /// only the server can say whether it has them.
    pub last_seen: BTreeMap<String, String>,
}

/// The answer to a [`PushQuestion::Commits`], as JSON on the process's standard output.
pub type PushAnswer = Result<PushLook, String>;

/// What a push would send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushLook {
    /// The commit that the branch is at.
    pub commit: String,
    /// How many commits the server does not have.
    pub commits: u32,
    /// The first lines of the newest of them.
    pub titles: Vec<String>,
    /// The commits that they build on, which are left out of the pack since the server has them. It is
    /// the branch's own commit when nothing is new.
    pub built_on: Vec<String>,
    /// The files that a CI server goes by and that one of them has in a form that no commit they build
    /// on has, and those that the newest has no longer.
    pub ci_files: Vec<String>,
    /// Where something looks like a password or a key.
    pub may_hold_keys: Vec<KeyPlace>,
    /// The files that are too large to search for keys.
    pub not_searched: Vec<String>,
    /// How many files only point at contents that Git LFS keeps elsewhere.
    pub lfs_pointers: u32,
    /// How many places the lists above leave out.
    pub left_out: LeftOut,
}

/// How many places were found beside those that a list names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LeftOut {
    /// Of the files that a CI server goes by.
    pub ci_files: u32,
    /// Of the places where something looks like a password or a key.
    pub may_hold_keys: u32,
    /// Of the files that are too large to search.
    pub not_searched: u32,
}

/// A place where something looks like a password or a key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyPlace {
    /// The file, or the commit whose message it is.
    pub place: String,
    /// What it looks like, such as `a GitHub token`.
    pub what: String,
}

/// A commit's parts that count here.
struct Commit {
    tree: String,
    parents: Vec<String>,
    title: String,
}

/// A file or a folder in a tree.
struct TreeEntry {
    is_folder: bool,
    /// Whether it is a commit of another repository, whose files stay there.
    is_commit: bool,
    name: String,
    id: String,
}

/// Packs the commits of the asked branch that the server does not have into [`PACK_FILE`], and says
/// what they hold. Fails with the reason as a sentence without its full stop.
///
/// Everything that it says comes from objects whose ids were worked out from their bytes, and the
/// pack holds the same ones. A project that hides something in a wrong object makes this fail.
pub fn look_at_push(
    request: &PushRequest,
    branch: &str,
    on_the_server: &[String],
) -> Result<PushLook, String> {
    let folders = folders_of(request)?;
    let objects = folders.shared.join("objects");
    let commit = commit_of_branch(request, &folders.own, branch)?;
    let project = OwnRepository::make(
        &request.git,
        &request.folder.join("project"),
        Some(&objects),
    )?;
    // A clone that git cut off says so in this file, and most repositories have none.
    let ends = fs::read_to_string(folders.shared.join("shallow")).unwrap_or_default();
    if !ends.is_empty() {
        project.end_history_at(&ends)?;
    }
    let copied = OwnRepository::make(&request.git, &request.folder.join("copied"), None)?;
    let known = known_here(&project, on_the_server)?;
    let mut wanted = format!("{commit}\n");
    for id in &known {
        wanted.extend(["^", id, "\n"]);
    }
    let pack = request.folder.join(PACK_FILE);
    project.write_pack(&wanted, &pack, MOST_PACK_BYTES)?;
    if !known.contains(&commit) {
        copied.take_in(&pack)?;
    }
    let mut sources = Sources {
        project: project.reader()?,
        copied: copied.reader()?,
        keeps: &copied,
    };
    let walked = walk(&mut sources, &commit, &ends)?;
    let unproven: BTreeSet<_> = walked.built_on.difference(&known).cloned().collect();
    if !unproven.is_empty() {
        let proof = OwnRepository::make(&request.git, &request.folder.join("server"), None)?;
        prove_on_the_server(&project, &proof, &known, unproven, &request.folder)?;
    }
    let mut ci_files = changed_ci_files(&mut sources, &walked)?;
    let paths = paths_of_files(&mut sources, walked.trees)?;
    let mut found = searched(&copied, &mut sources, &paths)?;
    found.keys.sort_by(|one, other| one.place.cmp(&other.place));
    found.too_large.sort();
    let left_out = LeftOut {
        ci_files: cut(&mut ci_files),
        may_hold_keys: cut(&mut found.keys),
        not_searched: cut(&mut found.too_large),
    };
    Ok(PushLook {
        commit,
        commits: u32::try_from(walked.commits).unwrap_or(u32::MAX),
        titles: walked.titles,
        built_on: walked.built_on.into_iter().collect(),
        ci_files,
        may_hold_keys: found.keys,
        not_searched: found.too_large,
        lfs_pointers: found.lfs_pointers,
        left_out,
    })
}

/// Cuts `list` to what a person can read, and says how many entries went.
fn cut<T>(list: &mut Vec<T>) -> u32 {
    let gone = list.len().saturating_sub(MOST_PLACES);
    list.truncate(MOST_PLACES);
    u32::try_from(gone).unwrap_or(u32::MAX)
}

/// What the project's repository knows of its remote named `remote`. Fails with the reason as a
/// sentence without its full stop.
pub fn look_at_remote(request: &PushRequest, remote: &str) -> Result<KnownRemote, String> {
    let folders = folders_of(request)?;
    let reading = OwnRepository::make(&request.git, &request.folder.join("settings"), None)?;
    // Git goes by the `insteadOf` settings of the project here. Those of the user are left out, so an
    // address that only they make one of GitHub is none.
    let asked = ["remote", "get-url", "--push", "--all", "--", remote];
    // It fails when there is no such remote.
    let printed = reading.run_in(&folders.own, &asked).unwrap_or_default();
    let printed = String::from_utf8_lossy(&printed);
    let addresses: Vec<&str> = printed.lines().collect();
    match &addresses[..] {
        [address] => Ok(KnownRemote {
            address: (*address).to_owned(),
            last_seen: last_seen(&reading, &folders.own, remote)?,
        }),
        [] => Err(format!("the project has no remote named {remote}")),
        _ => Err(format!(
            "the remote {remote} pushes to more than one address"
        )),
    }
}

/// The commits that the branches of `remote` were at when git last looked, by the repository whose git
/// folder is `own`.
fn last_seen(
    reading: &OwnRepository,
    own: &Path,
    remote: &str,
) -> Result<BTreeMap<String, String>, String> {
    let kept_in = format!("refs/remotes/{remote}/");
    let format = "--format=%(objectname) %(refname)";
    let printed = reading.run_in(own, &["for-each-ref", format, &kept_in])?;
    let printed = String::from_utf8_lossy(&printed);
    let branches = printed.lines().filter_map(|line| {
        let (commit, name) = line.split_once(' ')?;
        let branch = name.strip_prefix(&kept_in)?;
        // This one is another name for the server's main branch.
        (branch != "HEAD").then(|| (branch.to_owned(), commit.to_owned()))
    });
    Ok(branches.collect())
}

fn folders_of(request: &PushRequest) -> Result<GitFolders, String> {
    repository_top(&request.workspace)
        .map(git_folders)
        .ok_or_else(|| "the project is in no Git repository".to_owned())
}

/// The commit that `branch` is at in the project's repository, whose git folder is `own`.
fn commit_of_branch(request: &PushRequest, own: &Path, branch: &str) -> Result<String, String> {
    let there_is_none = || format!("the project has no branch {branch}");
    let reading = request.folder.join("branches");
    let printed = OwnRepository::make(&request.git, &reading, None)?
        .run_in(
            own,
            &[
                "show-ref",
                "--verify",
                "--hash",
                &format!("refs/heads/{branch}"),
            ],
        )
        .map_err(|_| there_is_none())?;
    let id = String::from_utf8_lossy(&printed).trim().to_owned();
    if id.len() == 64 {
        return Err("the project's repository uses SHA-256, which GitHub doesn't take".to_owned());
    }
    is_object_id(&id).then_some(id).ok_or_else(there_is_none)
}

/// Those of the server's commits `ids` that the project has too.
fn known_here(project: &OwnRepository, ids: &[String]) -> Result<BTreeSet<String>, String> {
    let ids = ids.iter().filter(|id| id.len() == 40 && is_object_id(id));
    let asked: String = ids.flat_map(|id| [id, "\n"]).collect();
    let printed = project.run(
        "looking for the server's commits",
        &["cat-file", "--batch-check=%(objectname) %(objecttype)"],
        &asked,
    )?;
    let printed = String::from_utf8_lossy(&printed);
    let commits = printed
        .lines()
        .filter_map(|line| line.strip_suffix(" commit"));
    Ok(commits.map(str::to_owned).collect())
}

/// Checks that the commits `unproven`, which the pack leaves out, are below those that are `known` to be
/// on the server. The project's git left them out by the parents that the project's objects name, and a
/// wrong object, or a wrong end of the history, names others.
///
/// The empty repository `proof` gets the commits between, each under the id that its bytes give.
fn prove_on_the_server(
    project: &OwnRepository,
    proof: &OwnRepository,
    known: &BTreeSet<String>,
    mut unproven: BTreeSet<String>,
    folder: &Path,
) -> Result<(), String> {
    let mut wanted: String = known.iter().flat_map(|id| [id, "\n"]).collect();
    let mut arguments = vec!["merge-base", "--octopus"];
    arguments.extend(unproven.iter().map(String::as_str));
    // It fails when they share no commit. Then the whole history is read.
    let oldest = project.run("looking for the oldest commit", &arguments, "");
    let oldest = oldest.map(|printed| String::from_utf8_lossy(&printed).trim().to_owned());
    if let Ok(oldest) = oldest.as_deref()
        && is_object_id(oldest)
    {
        // Nothing below it is needed.
        wanted.extend(["^", oldest, "^@\n"]);
    }
    let pack = folder.join("server.pack");
    project.write_pack_of_commits(&wanted, &pack, MOST_PACK_BYTES)?;
    proof.take_in(&pack)?;
    let mut reader = proof.reader()?;
    let mut ahead: Vec<String> = known.iter().cloned().collect();
    let mut seen = known.clone();
    while let Some(id) = ahead.pop() {
        let read = reader.read(&id).map_err(|failure| failure.to_string())?;
        let Some(bytes) = read else { continue };
        for parent in read_commit(&id, &bytes)?.parents {
            unproven.remove(&parent);
            if seen.insert(parent.clone()) {
                ahead.push(parent);
            }
        }
        if unproven.is_empty() {
            return Ok(());
        }
    }
    let missing = unproven.first().map_or("", String::as_str);
    Err(format!(
        "the branch builds on {missing}, and that commit is below no branch on GitHub that the \
         project knows"
    ))
}

/// Where objects are read: from the copy, or from the project once their id was found to be right.
struct Sources<'a> {
    project: ObjectReader<'a>,
    copied: ObjectReader<'a>,
    keeps: &'a OwnRepository,
}

impl Sources<'_> {
    /// The object `id` of the copy, or none when the push does not send it.
    fn sent(&mut self, id: &str) -> Result<Option<Vec<u8>>, String> {
        self.copied.read(id).map_err(|failure| failure.to_string())
    }

    /// The object `id`, which is of this `kind`, whether the push sends it or not.
    fn proven(&mut self, id: &str, kind: &str) -> Result<Vec<u8>, String> {
        if let Some(bytes) = self.sent(id)? {
            return Ok(bytes);
        }
        let read = self
            .project
            .read(id)
            .map_err(|failure| failure.to_string())?;
        let bytes = read.ok_or_else(|| format!("the project has no object {id}"))?;
        self.keeps.keep(id, kind, &bytes)?;
        Ok(bytes)
    }
}

/// The commits that a push sends.
struct Walked {
    commits: usize,
    titles: Vec<String>,
    built_on: BTreeSet<String>,
    /// The top folder of each commit, the newest first.
    trees: Vec<String>,
}

/// Goes from `newest` to its parents as long as the push sends them. The project's clone has no
/// parents of the commits that the lines of `ends` name.
fn walk(sources: &mut Sources<'_>, newest: &str, ends: &str) -> Result<Walked, String> {
    let ends: BTreeSet<&str> = ends.lines().collect();
    let mut walked = Walked {
        commits: 0,
        titles: Vec::new(),
        built_on: BTreeSet::new(),
        trees: Vec::new(),
    };
    let mut seen = BTreeSet::from([newest.to_owned()]);
    let mut ahead = VecDeque::from([newest.to_owned()]);
    while let Some(id) = ahead.pop_front() {
        let Some(bytes) = sources.sent(&id)? else {
            walked.built_on.insert(id);
            continue;
        };
        let commit = read_commit(&id, &bytes)?;
        if ends.contains(&*id) && !commit.parents.is_empty() {
            return Err(SHALLOW.to_owned());
        }
        walked.commits += 1;
        walked.trees.push(commit.tree);
        if walked.titles.len() < MOST_TITLES {
            walked.titles.push(commit.title);
        }
        let parents = commit.parents.into_iter();
        ahead.extend(parents.filter(|parent| seen.insert(parent.clone())));
    }
    Ok(walked)
}

fn read_commit(id: &str, bytes: &[u8]) -> Result<Commit, String> {
    let text = String::from_utf8_lossy(bytes);
    let (head, message) = text.split_once("\n\n").unwrap_or((&text, ""));
    let named = |name: &'static str| {
        head.lines()
            .take_while(|line| !line.starts_with("author "))
            .filter_map(move |line| line.strip_prefix(name))
            .map(str::to_owned)
    };
    Ok(Commit {
        tree: named("tree ")
            .next()
            .ok_or_else(|| format!("{id} is no commit"))?,
        parents: named("parent ").collect(),
        title: message.lines().next().unwrap_or_default().to_owned(),
    })
}

/// What a search of a push found.
#[derive(Default)]
struct Searched {
    keys: Vec<KeyPlace>,
    too_large: Vec<String>,
    lfs_pointers: u32,
}

/// Every path at which a file lies in one of the `trees`, by the id of what is in it. It goes only into
/// folders that the push sends, since the server has all of the others.
fn paths_of_files(
    sources: &mut Sources<'_>,
    trees: Vec<String>,
) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut paths: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut folders: Vec<_> = trees.into_iter().map(|id| (String::new(), id)).collect();
    let mut seen = BTreeSet::new();
    while let Some((folder, id)) = folders.pop() {
        if !seen.insert((folder.clone(), id.clone())) {
            continue;
        }
        let Some(bytes) = sources.sent(&id)? else {
            continue;
        };
        for entry in read_tree(&id, &bytes)? {
            let path = format!("{folder}{}", entry.name);
            if entry.is_folder {
                folders.push((format!("{path}/"), entry.id));
            } else if !entry.is_commit {
                paths.entry(entry.id).or_default().insert(path);
            }
        }
    }
    Ok(paths)
}

/// Searches every object that the push sends, which are all that `copied` holds now. The files lie at
/// `paths`.
fn searched(
    copied: &OwnRepository,
    sources: &mut Sources<'_>,
    paths: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Searched, String> {
    let format = "--batch-check=%(objectname) %(objecttype) %(objectsize)";
    let list = "listing the packed files";
    let objects = copied.run(list, &["cat-file", "--batch-all-objects", format], "")?;
    let mut found = Searched::default();
    for line in String::from_utf8_lossy(&objects).lines() {
        let [id, kind, size] = line.split(' ').collect::<Vec<_>>()[..] else {
            return Err(format!("git listed {line:?}"));
        };
        let places: Vec<String> = match kind {
            "blob" => match paths.get(id) {
                Some(paths) => paths.iter().cloned().collect(),
                None => vec![format!("a file with the id {id}")],
            },
            "commit" => vec![format!("the message of commit {}", &id[..7.min(id.len())])],
            _ => continue,
        };
        let is_searched = size
            .parse()
            .is_ok_and(|size: u64| size <= MOST_SEARCHED_BYTES);
        let mut what = None;
        if is_searched {
            let bytes = sources.sent(id)?.unwrap_or_default();
            found.lfs_pointers += u32::from(kind == "blob" && bytes.starts_with(LFS_POINTER));
            what = key_in(&bytes);
        } else {
            found.too_large.extend(places.clone());
        }
        for place in places {
            // A file can lie at several paths, and one of the names can say what it is.
            let by_name = || (kind == "blob").then(|| key_file(&place)).flatten();
            if let Some(what) = what.or_else(by_name) {
                let what = what.to_owned();
                found.keys.push(KeyPlace { place, what });
            }
        }
    }
    Ok(found)
}

/// The files that a CI server goes by and that a commit of the push has in a form that none of those it
/// is built on has, and those that all of these have and the newest has not.
///
/// An older commit counts too, although the newest may have the old form again. Once it is on the
/// server, a branch that starts at it builds on it and changes nothing.
fn changed_ci_files(sources: &mut Sources<'_>, walked: &Walked) -> Result<Vec<String>, String> {
    let mut before = Vec::new();
    for id in &walked.built_on {
        let commit = read_commit(id, &sources.proven(id, "commit")?)?;
        before.push(ci_files_of(sources, &commit.tree, &mut BTreeSet::new())?);
    }
    let mut changed = BTreeSet::new();
    if let Some(newest) = walked.trees.first() {
        let now = ci_files_of(sources, newest, &mut BTreeSet::new())?;
        let gone = before.first().into_iter().flat_map(BTreeMap::keys);
        let gone = gone.filter(|path| {
            !now.contains_key(*path) && before.iter().all(|files| files.contains_key(*path))
        });
        changed.extend(gone.cloned());
    }
    // Most commits have the same folders as the one before them, and those are read once.
    let mut read = BTreeSet::new();
    for tree in &walked.trees {
        let files = ci_files_of(sources, tree, &mut read)?;
        let is_new =
            |path: &str, id: &String| !before.iter().any(|files| files.get(path) == Some(id));
        let new = files.into_iter().filter(|(path, id)| is_new(path, id));
        changed.extend(new.map(|(path, _)| path));
    }
    Ok(changed.into_iter().collect())
}

/// The files below `tree`, the top folder of a commit, that a CI server goes by, with the ids of their
/// contents. It leaves out what is in a folder that was `read` already, and adds those it reads.
fn ci_files_of(
    sources: &mut Sources<'_>,
    tree: &str,
    read: &mut BTreeSet<(String, String)>,
) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    let mut folders = vec![(String::new(), tree.to_owned())];
    while let Some((folder, id)) = folders.pop() {
        if !read.insert((folder.clone(), id.clone())) {
            continue;
        }
        for entry in read_tree(&id, &sources.proven(&id, "tree")?)? {
            let path = format!("{folder}{}", entry.name);
            if entry.is_folder && may_hold_ci_files(&path) {
                folders.push((format!("{path}/"), entry.id));
            } else if !entry.is_folder && is_ci_file(&path) {
                files.insert(path, entry.id);
            }
        }
    }
    Ok(files)
}

/// The entries of the tree `id`: each a mode, a name and the 20 bytes of an id.
fn read_tree(id: &str, bytes: &[u8]) -> Result<Vec<TreeEntry>, String> {
    let broken = || format!("the tree {id} can't be read");
    let mut entries = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let end = rest.iter().position(|&byte| byte == 0).ok_or_else(broken)?;
        let about = String::from_utf8_lossy(&rest[..end]);
        let (mode, name) = about.split_once(' ').ok_or_else(broken)?;
        // Git reads the mode as a number, so one with a zero in front says the same.
        let mode = u32::from_str_radix(mode, 8).map_err(|_| broken())?;
        let kind_of_entry = mode & 0o170_000;
        let of_the_entry = rest.get(end + 1..end + 21).ok_or_else(broken)?;
        entries.push(TreeEntry {
            is_folder: kind_of_entry == 0o040_000,
            is_commit: kind_of_entry == 0o160_000,
            name: name.to_owned(),
            id: crate::sha256::hex(of_the_entry),
        });
        rest = &rest[end + 21..];
    }
    Ok(entries)
}
