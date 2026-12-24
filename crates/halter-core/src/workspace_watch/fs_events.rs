//! Hears from macOS what changes in a workspace.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nix::mount::MntFlags;
use nix::sys::statfs::statfs;
use notify::event::{Event, EventKind, ModifyKind};
use notify::{Config, FsEventWatcher, PathOp, Watcher as _};

use crate::workspace_path::WorkspacePath;
use crate::workspace_watch::mounted_inside::mounted_inside;
use crate::workspace_watch::reports::Reports;
use crate::workspace_watch::{WORKSPACE_GONE, can_look_into};

/// How much longer to wait for changes on another disk than the markers are on, since macOS keeps
/// the order of the changes of one disk only. A change is usually told of within 10 milliseconds.
const OTHER_DISK_WAIT: Duration = Duration::from_millis(100);

/// The stream of events, with a thread of its own. Dropping it ends both.
pub(super) struct Watcher {
    _events: FsEventWatcher,
    /// How long after a marker an earlier change can still be told of.
    pub(super) lag: Duration,
}

impl Watcher {
    /// Every folder is watched when it returns.
    pub(super) fn start(
        workspace: &Path,
        markers: &Path,
        reports: &Arc<Reports>,
    ) -> io::Result<Watcher> {
        if !statfs(workspace)?.flags().contains(MntFlags::MNT_LOCAL) {
            return Err(io::Error::other(
                "it is on another machine's disk, which can change without this machine knowing",
            ));
        }
        let inside = mounted_inside(workspace)?;
        let is_on_other_disk = !inside.is_empty()
            || statfs(workspace)?.filesystem_id() != statfs(markers)?.filesystem_id();
        let remote = inside.into_iter().filter(|disk| !disk.is_local);
        reports.cannot_watch(remote.map(|disk| disk.at).collect(), false);
        let told = Told {
            workspace: workspace.to_owned(),
            is_open: AtomicBool::new(can_look_into(workspace)),
            markers: markers.to_owned(),
            reports: Arc::clone(reports),
        };
        let events = FsEventWatcher::new(
            move |event: notify::Result<Event>| match event {
                Ok(event) => told.take_in(&event),
                Err(error) => told.reports.failed(cannot_go_on(&error)),
            },
            Config::default(),
        );
        let mut events = events.map_err(io::Error::other)?;
        // Both at once, since a second one alone would start the stream of events again.
        let both = [markers, workspace].map(PathOp::watch_recursive);
        let watched = events.update_paths(both.into());
        watched.map_err(io::Error::other)?;
        reports.is_watching();
        Ok(Watcher {
            _events: events,
            lag: if is_on_other_disk {
                OTHER_DISK_WAIT
            } else {
                Duration::ZERO
            },
        })
    }
}

/// What the events are about, and who hears of them.
struct Told {
    workspace: PathBuf,
    /// Whether this user may look into the workspace itself.
    is_open: AtomicBool,
    markers: PathBuf,
    reports: Arc<Reports>,
}

impl Told {
    fn take_in(&self, event: &Event) {
        for place in &event.paths {
            if event.need_rescan() {
                self.lost_track_at(place);
            } else if let Ok(name) = place.strip_prefix(&self.markers) {
                self.reports.marker(name.as_os_str());
            } else if *place == self.workspace {
                self.workspace_changed(event);
            } else if let Some(path) = self.path_of(place) {
                self.changed(place, path, event.kind);
            }
        }
    }

    fn workspace_changed(&self, event: &Event) {
        let is_open = can_look_into(&self.workspace);
        if event.info() == Some("root changed") {
            self.reports.failed(WORKSPACE_GONE.to_owned());
        } else if self.is_open.swap(is_open, Ordering::Relaxed) != is_open
            // It was away for a moment, and what was done to it there is not told.
            || matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)))
        {
            self.reports.lost_track(&self.markers, || ());
        }
    }

    fn changed(&self, place: &Path, path: WorkspacePath, kind: EventKind) {
        if lies_deep_in_git(&path) {
            return;
        }
        let is_metadata = matches!(kind, EventKind::Modify(ModifyKind::Metadata(_)));
        if is_metadata && fs::symlink_metadata(place).is_ok_and(|about| about.is_dir()) {
            self.reports.permissions(path);
        } else {
            self.reports.changed(path);
        }
    }

    /// macOS dropped events of what is below `place`.
    fn lost_track_at(&self, place: &Path) {
        match self.path_of(place) {
            // The markers are elsewhere, so none of theirs was dropped.
            Some(path) => self.reports.changed(path),
            None => self.reports.lost_track(&self.markers, || ()),
        }
    }

    fn path_of(&self, place: &Path) -> Option<WorkspacePath> {
        let path = place.strip_prefix(&self.workspace).ok()?;
        WorkspacePath::new(path.as_os_str().as_encoded_bytes())
    }
}

/// Whether `path` lies in a folder of a `.git`.
pub(super) fn lies_deep_in_git(path: &WorkspacePath) -> bool {
    path.parts()
        .position(|part| part == ".git")
        .is_some_and(|git| path.parts().count() > git + 2)
}

fn cannot_go_on(error: &notify::Error) -> String {
    format!("the system's events cannot be read: {error}")
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use notify::event::{CreateKind, Flag, MetadataKind, RenameMode};

    use super::*;
    use crate::workspace_watch::Changes;

    fn told() -> Told {
        Told {
            workspace: PathBuf::from("/made-up/work"),
            is_open: AtomicBool::new(false),
            markers: PathBuf::from("/made-up/markers"),
            reports: Arc::default(),
        }
    }

    fn event(kind: EventKind, place: &str) -> Event {
        Event::new(kind).add_path(PathBuf::from(place))
    }

    fn paths(paths: &[&str]) -> Vec<WorkspacePath> {
        let paths = paths.iter().map(|path| WorkspacePath::new(*path).unwrap());
        paths.collect()
    }

    #[test]
    fn dropped_events_below_a_folder_are_a_change_of_that_folder() {
        let told = told();
        let dropped = event(EventKind::Other, "/made-up/work/src").set_flag(Flag::Rescan);

        told.take_in(&dropped);

        let expected = Changes {
            changed: paths(&["src"]),
            ..Changes::default()
        };
        assert_eq!(told.reports.take(), expected);
    }

    #[test]
    fn dropped_events_of_the_whole_workspace_or_more_can_be_about_anything() {
        for place in ["/made-up/work", "/made-up", "/"] {
            let told = told();

            told.take_in(&event(EventKind::Other, place).set_flag(Flag::Rescan));

            let expected = Changes {
                lost_track: true,
                ..Changes::default()
            };
            assert_eq!(told.reports.take(), expected, "{place}");
        }
    }

    #[test]
    fn a_marker_whose_event_was_dropped_counts_as_told() {
        let markers = std::env::temp_dir();
        let markers = markers.join(format!("halter-fs-events-{}", std::process::id()));
        fs::create_dir(&markers).unwrap();
        fs::write(markers.join("12"), "").unwrap();
        let told = Told {
            markers: markers.clone(),
            ..told()
        };

        told.take_in(&event(EventKind::Other, "/").set_flag(Flag::Rescan));

        fs::remove_dir_all(&markers).unwrap();
        let is_told = told.reports.until(|progress| progress.last_marker == 12);
        let mut context = Context::from_waker(Waker::noop());
        assert_eq!(pin!(is_told).poll(&mut context), Poll::Ready(Ok(())));
    }

    #[test]
    fn a_marker_is_not_told_early_when_events_elsewhere_are_dropped() {
        let markers = std::env::temp_dir();
        let markers = markers.join(format!("halter-fs-events-early-{}", std::process::id()));
        fs::create_dir(&markers).unwrap();
        fs::write(markers.join("12"), "").unwrap();
        let told = Told {
            markers: markers.clone(),
            ..told()
        };

        told.take_in(&event(EventKind::Other, "/made-up/work/src").set_flag(Flag::Rescan));

        fs::remove_dir_all(&markers).unwrap();
        let is_told = told.reports.until(|progress| progress.last_marker == 12);
        let mut context = Context::from_waker(Waker::noop());
        assert!(pin!(is_told).poll(&mut context).is_pending());
    }

    #[test]
    fn anything_can_have_changed_in_a_workspace_that_was_away() {
        let told = told();
        let kind = EventKind::Modify(ModifyKind::Name(RenameMode::Any));

        told.take_in(&event(kind, "/made-up/work"));

        assert!(told.reports.take().lost_track);
    }

    #[test]
    fn a_change_of_what_is_no_folder_any_more_is_no_change_of_permissions() {
        let told = told();
        let kind = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));

        told.take_in(&event(kind, "/made-up/work/file.txt"));

        assert_eq!(told.reports.take().changed, paths(&["file.txt"]));
    }

    #[test]
    fn a_change_beside_the_workspace_is_not_told() {
        let told = told();
        let kind = EventKind::Create(CreateKind::File);
        for place in ["/made-up/work", "/made-up/work-2/file.txt"] {
            told.take_in(&event(kind, place));
        }
        assert_eq!(told.reports.take(), Changes::default());
    }
}
