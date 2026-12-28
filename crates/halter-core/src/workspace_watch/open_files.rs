//! Finds the files in a workspace that a program on macOS has open for writing.
//!
//! macOS tells of what was written to a file only when a program closes it, so nothing tells of a
//! server's log while the server runs.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use proc_pidinfo::{
    Pid, ProcFDInfo, ProcFDType, VnodeFdInfo, VnodeFdInfoWithPath, proc_pidfdinfo,
    proc_pidinfo_list,
};
use tokio::sync::Mutex;

use crate::sandbox::process_lists::every_process;
use crate::workspace_path::WorkspacePath;

/// The bit in the flags of an open file that says it may be written to (`FWRITE`).
const MAY_WRITE: u32 = 2;

/// Looks for open files in one workspace.
pub(super) struct OpenFiles {
    workspace: PathBuf,
    /// Held while a look goes on. One can hang on another program's file on a network disk that does
    /// not answer, and the next has to wait for it, so that no more than one ever hangs.
    looking: Arc<Mutex<()>>,
}

impl OpenFiles {
    pub(super) fn new(workspace: &Path) -> OpenFiles {
        OpenFiles {
            workspace: workspace.to_owned(),
            looking: Arc::default(),
        }
    }

    /// The files that a program of this user has open for writing, each once however often it is
    /// open. A file that was removed is not among them, nor one that macOS knows by a name outside
    /// the workspace.
    pub(super) async fn for_writing(&self) -> io::Result<BTreeSet<WorkspacePath>> {
        let first = processes().await?;
        let mut open = self.open_in_any(first.clone()).await?;
        // A program can have handed its files to one that it started during the look, and ended.
        let later = processes().await?.difference(&first).copied().collect();
        open.extend(self.open_in_any(later).await?);
        Ok(open)
    }

    async fn open_in_any(&self, processes: BTreeSet<u32>) -> io::Result<BTreeSet<WorkspacePath>> {
        let turn = Arc::clone(&self.looking).lock_owned().await;
        let workspace = self.workspace.clone();
        let look = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            let open = processes
                .into_iter()
                .flat_map(|process| open_in(Pid(process), &workspace));
            open.collect()
        });
        look.await.map_err(io::Error::other)
    }
}

async fn processes() -> io::Result<BTreeSet<u32>> {
    let processes = every_process().await?.numbers;
    if processes.is_empty() {
        return Err(io::Error::other("the running programs cannot be listed"));
    }
    Ok(processes.into_iter().collect())
}

/// Those that `process` has open. There are none when it ended or belongs to somebody else. A file
/// that it closes meanwhile is told of by the system.
fn open_in(process: Pid, workspace: &Path) -> Vec<WorkspacePath> {
    let open = proc_pidinfo_list::<ProcFDInfo>(process).unwrap_or_default();
    let files = open
        .into_iter()
        .filter(|open| open.fd_type() == Ok(ProcFDType::VNODE));
    let written = files.filter_map(|file| {
        // The path takes longer to find out, and few files are open for writing.
        let about = proc_pidfdinfo::<VnodeFdInfo>(process, file.proc_fd).ok()??;
        if about.pfi.fi_openflags & MAY_WRITE == 0 || about.pvi.vi_stat.vst_nlink == 0 {
            return None;
        }
        let about = proc_pidfdinfo::<VnodeFdInfoWithPath>(process, file.proc_fd).ok()??;
        let path = about.path().ok()?.strip_prefix(workspace).ok()?;
        WorkspacePath::new(path.as_os_str().as_encoded_bytes())
    });
    written.collect()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};

    use super::*;

    #[tokio::test]
    async fn only_a_file_that_is_there_and_open_for_writing_is_found() {
        let folder = fs::canonicalize(std::env::temp_dir()).unwrap();
        let folder = folder.join(format!("halter-open-files-{}", std::process::id()));
        fs::create_dir_all(folder.join("work/src")).unwrap();
        let at = |name: &str| folder.join(name);
        fs::write(at("work/read.txt"), "").unwrap();
        fs::write(at("work/closed.txt"), "").unwrap();
        let open = [
            File::create(at("work/src/log.txt")),
            // Open twice, as when a process that is just being started holds a copy of each open file.
            File::options().append(true).open(at("work/src/log.txt")),
            File::create(at("work/removed.txt")),
            File::create(at("outside.txt")),
            File::open(at("work/read.txt")),
        ];
        let open = open.map(Result::unwrap);
        fs::remove_file(at("work/removed.txt")).unwrap();

        let found = OpenFiles::new(&at("work")).for_writing().await.unwrap();

        drop(open);
        fs::remove_dir_all(&folder).unwrap();
        let log = WorkspacePath::new("src/log.txt").unwrap();
        assert_eq!(found, BTreeSet::from([log]));
    }
}
