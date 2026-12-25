//! The watch over a workspace that all go by who want to know what changes in it.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::checkpoint_store::marker_folder::MarkerFolder;
use crate::workspace_watch::{WatchFailure, WorkspaceWatch};

/// The watch over one workspace. Its clones are the same one. It starts when somebody first asks
/// for it, since it costs a look at every folder.
#[derive(Clone)]
pub(crate) struct SharedWatch(Arc<Source>);

struct Source {
    workspace: PathBuf,
    /// Where the folder for its markers goes, and its name there.
    markers: (PathBuf, String),
    /// The watch, and the folder for its markers, which has to be there as long.
    started: OnceLock<Result<(WorkspaceWatch, MarkerFolder), WatchFailure>>,
}

impl SharedWatch {
    /// A watch over `workspace`, an absolute path with no link in it, that has its markers in the
    /// folder `markers`, where no command can write, under the name `program`, which no other
    /// running program uses there.
    pub(crate) fn new(workspace: PathBuf, markers: PathBuf, program: String) -> SharedWatch {
        SharedWatch(Arc::new(Source {
            workspace,
            markers: (markers, program),
            started: OnceLock::new(),
        }))
    }

    /// The watch, which the first call starts.
    pub(crate) fn started(&self) -> Result<&WorkspaceWatch, &WatchFailure> {
        let started = self.0.started.get_or_init(|| {
            let (folder, program) = &self.0.markers;
            let markers = MarkerFolder::make(folder, program);
            let markers = markers.map_err(|error| WatchFailure::Failed {
                problem: format!("the folder for the watch's markers cannot be made: {error}"),
            })?;
            let watch = WorkspaceWatch::start(&self.0.workspace, markers.place())?;
            Ok((watch, markers))
        });
        started.as_ref().map(|(watch, _)| watch)
    }

    /// The watch, when somebody has started it.
    pub(crate) fn if_started(&self) -> Option<&WorkspaceWatch> {
        let started = self.0.started.get()?.as_ref();
        started.ok().map(|(watch, _)| watch)
    }

    /// The folder it watches.
    pub(crate) fn workspace(&self) -> &Path {
        &self.0.workspace
    }
}

#[cfg(all(test, target_os = "linux"))]
impl SharedWatch {
    /// The watch, which has started and has no other owner.
    pub(crate) fn started_mut(&mut self) -> &mut WorkspaceWatch {
        let source = Arc::get_mut(&mut self.0).expect("nobody else has it");
        let started = source.started.get_mut().expect("it has started");
        let (watch, _) = started.as_mut().expect("it watches");
        watch
    }
}

impl fmt::Debug for SharedWatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SharedWatch")
            .field(&self.0.workspace)
            .finish()
    }
}
