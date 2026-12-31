//! Starts the process that looks at a push, and reads its answer and the pack that it made.

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nix::fcntl::OFlag;
use serde::de::DeserializeOwned;

use crate::checkpoint_store::store_folder::make_store_folder;
use crate::checkpoint_store::store_jobs::StorePlace;
use crate::clock::Clock;
use crate::push::look::{
    KnownRemote, PACK_FILE, PUSH_MODE, PushAnswer, PushLook, PushQuestion, PushRequest,
    RemoteAnswer,
};
use crate::push::own_repository::MOST_PACK_BYTES;
use crate::tool::shell::entry_process::{NoAnswer, ask_once};

/// How long one look may take. The first push of a large project packs all of it.
const LOOK_LIMIT: Duration = Duration::from_mins(5);

/// Looks at pushes from the repository of one session.
///
/// A look ends within five minutes. Then, and when its future is dropped, everything that it started
/// is killed. Nothing stays in its folder after an answer.
#[derive(Debug, Clone)]
pub struct PushLookJob {
    place: StorePlace,
    git: PathBuf,
    folder: PathBuf,
    workspace: PathBuf,
}

/// What a push would send, and the bytes to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LookedAt {
    /// What the commits hold.
    pub look: PushLook,
    /// The objects that the server lacks, in git's own format.
    pub pack: Vec<u8>,
}

impl PushLookJob {
    /// The looks that run in `place`, which lets them write `folder` alone, with the program `git`.
    pub(crate) fn new(
        place: StorePlace,
        git: PathBuf,
        folder: PathBuf,
        workspace: PathBuf,
    ) -> PushLookJob {
        PushLookJob {
            place,
            git,
            folder,
            workspace,
        }
    }

    /// What the project knows of its remote named `remote`. Fails with the reason as a sentence without
    /// its full stop.
    pub async fn remote(&self, remote: &str, clock: &impl Clock) -> Result<KnownRemote, String> {
        let name = remote.to_owned();
        let answer: RemoteAnswer = self.ask(PushQuestion::Remote { name }, clock).await;
        self.clear().await?;
        answer
    }

    /// Looks at what a push of the local `branch` would send to a server whose branches are at the
    /// commits `on_the_server`. Fails with the reason as a sentence without its full stop.
    pub async fn commits(
        &self,
        branch: &str,
        on_the_server: Vec<String>,
        clock: &impl Clock,
    ) -> Result<LookedAt, String> {
        let about = PushQuestion::Commits {
            branch: branch.to_owned(),
            on_the_server,
        };
        let answer: PushAnswer = self.ask(about, clock).await;
        let pack = self.folder.join(PACK_FILE);
        let looked_at = aside(move || {
            let look = answer?;
            let pack = read_pack(&pack)?;
            Ok(LookedAt { look, pack })
        })
        .await;
        self.clear().await?;
        looked_at
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        about: PushQuestion,
        clock: &impl Clock,
    ) -> Result<T, String> {
        let folder = self.folder.clone();
        aside(move || {
            remove(&folder)?;
            make_store_folder(&folder)
                .map_err(|error| format!("cannot make {}: {error}", folder.display()))
        })
        .await?;
        let request = PushRequest {
            git: self.git.clone(),
            folder: self.folder.clone(),
            workspace: self.workspace.clone(),
            about,
        };
        let mut program = self.place.start(PUSH_MODE)?;
        program.current_dir(&self.folder);
        tokio::select! {
            biased;
            answer = ask_once::<Result<T, String>>(program, &request) => {
                answer.unwrap_or_else(|failure| {
                    let (NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem)) = failure;
                    Err(format!("the look at the project failed: {problem}"))
                })
            }
            () = clock.sleep(LOOK_LIMIT) => Err(format!(
                "looking at the commits took over {} minutes",
                LOOK_LIMIT.as_secs() / 60
            )),
        }
    }

    async fn clear(&self) -> Result<(), String> {
        let folder = self.folder.clone();
        aside(move || remove(&folder)).await
    }
}

/// Does what may take a while on the disk on a thread for that.
async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_else(|error| Err(format!("the look at the commits failed: {error}")))
}

fn remove(folder: &Path) -> Result<(), String> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {error}", folder.display()))
        }
        Ok(()) | Err(_) => Ok(()),
    }
}

/// The bytes of the file `pack`. A link in its place is not followed: the process that wrote it had
/// read what the project holds.
fn read_pack(pack: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::options()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(pack)
        .and_then(|file| file.take(MOST_PACK_BYTES).read_to_end(&mut bytes))
        .map_err(|error| format!("cannot read the packed commits: {error}"))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_can_not_be_removed_is_told_and_a_missing_one_is_fine() {
        let folder = std::env::temp_dir().join(format!("halter-look-job-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let file = folder.join("file");
        fs::write(&file, "").unwrap();
        assert!(remove(&file).unwrap_err().contains("cannot remove"));
        assert_eq!(remove(&folder), Ok(()));
        assert_eq!(remove(&folder), Ok(()));
    }

    #[test]
    fn a_link_in_the_place_of_the_pack_is_not_read() {
        let folder = std::env::temp_dir().join(format!("halter-look-link-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let (pack, link) = (folder.join("pack"), folder.join("link"));
        fs::write(&pack, "PACK").unwrap();
        std::os::unix::fs::symlink(&pack, &link).unwrap();
        assert_eq!(read_pack(&pack).unwrap(), b"PACK");
        assert!(read_pack(&link).is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
