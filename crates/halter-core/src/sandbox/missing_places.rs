//! Keeps a program outside the sandbox from making the project's own rules, or a file that the user
//! froze, where they are missing.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::sandbox::stand_in::{HeldStandIns, STAND_IN_FOLDERS, StandInLock, make_stand_in_folder};

/// The places in a workspace that stay empty, or as they are once the user has put something there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingPlaces {
    workspace: PathBuf,
    /// Sorted, so that one comes after the folder it lies in.
    places: Vec<PathBuf>,
    /// None when there is no place to close.
    lock: Option<StandInLock>,
}

/// Some [`MissingPlaces`], closed for one program.
///
/// Dropped without a call to [`ClosedPlaces::open_again`], they stay closed until Halter ends, since
/// nobody waited for the program.
#[derive(Debug, Default)]
pub(crate) struct ClosedPlaces {
    /// What bubblewrap is told of them.
    pub(crate) arguments: Vec<OsString>,
    held: Option<HeldStandIns>,
}

/// How one place is closed.
#[derive(Debug, PartialEq, Eq)]
enum Closing {
    /// What is there is bound so that nothing can change it.
    There(PathBuf),
    /// Nothing can be made here. It is the place itself, or the first folder on the way that is missing.
    Missing(PathBuf),
}

impl MissingPlaces {
    /// Those at `places` in `workspace`, for a Halter whose home is `halter_home`. Both paths are real
    /// ones, with no link on the way.
    pub(crate) fn new(
        halter_home: &Path,
        workspace: &Path,
        mut places: Vec<PathBuf>,
    ) -> MissingPlaces {
        places.sort();
        MissingPlaces {
            workspace: workspace.to_owned(),
            lock: (!places.is_empty()).then(|| StandInLock::new(halter_home, workspace)),
            places,
        }
    }

    /// The places, each after the folder it lies in.
    pub(crate) fn places(&self) -> &[PathBuf] {
        &self.places
    }

    /// Closes the places for one program that bubblewrap starts. Fails when an empty file or folder that
    /// stands in for one can't be made or noted, and then nothing is left behind.
    pub(crate) fn close(&self) -> io::Result<ClosedPlaces> {
        let Some(lock) = &self.lock else {
            return Ok(ClosedPlaces::default());
        };
        let held = lock.hold()?;
        let closings = self.closings();
        let made = closings.iter().filter_map(|closing| match closing {
            Closing::Missing(path) => Some(path.clone()),
            Closing::There(_) => None,
        });
        let held = held.list(&made.collect::<Vec<_>>())?;
        let mut arguments = Vec::new();
        for closing in &closings {
            let (source, place) = match closing {
                Closing::There(path) => (path.as_path(), path),
                Closing::Missing(path) if self.is_a_folder(path) => {
                    if let Err(error) = make_stand_in_folder(path) {
                        held.remove();
                        return Err(error);
                    }
                    (path.as_path(), path)
                }
                Closing::Missing(path) => (Path::new("/dev/null"), path),
            };
            arguments.extend(["--ro-bind".into(), source.into(), place.into()]);
        }
        Ok(ClosedPlaces {
            arguments,
            held: Some(held),
        })
    }

    /// Each place, or the first folder on the way to it that is missing now. Nothing can be made at a place
    /// while these stay as they are.
    pub(crate) fn first_missing(&self) -> Vec<PathBuf> {
        let paths = self.closings().into_iter().map(|closing| match closing {
            Closing::There(path) | Closing::Missing(path) => path,
        });
        paths.collect()
    }

    /// How each place is closed now. One inside another that is closed already needs nothing.
    fn closings(&self) -> Vec<Closing> {
        let mut closings: Vec<Closing> = Vec::new();
        for place in &self.places {
            let closing = self.closing(place);
            let (Closing::There(path) | Closing::Missing(path)) = &closing;
            let is_closed = closings.iter().any(|earlier| {
                let (Closing::There(around) | Closing::Missing(around)) = earlier;
                path.starts_with(around)
            });
            if !is_closed {
                closings.push(closing);
            }
        }
        closings
    }

    fn closing(&self, place: &Path) -> Closing {
        let inside = place.strip_prefix(&self.workspace).unwrap_or(place);
        let mut path = self.workspace.clone();
        for part in inside {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Err(_) => return Closing::Missing(path),
                // Nothing lies in a file, so the place can't be made while it stays.
                Ok(metadata) if !metadata.is_dir() => return Closing::There(path),
                Ok(_) => {}
            }
        }
        Closing::There(path)
    }

    /// Whether an empty folder stands in for `path`, and not an empty file.
    fn is_a_folder(&self, path: &Path) -> bool {
        STAND_IN_FOLDERS
            .iter()
            .any(|name| path == self.workspace.join(name))
    }
}

impl ClosedPlaces {
    /// Removes what stood in for the places. Call it once the program and all it started have ended.
    pub(crate) fn open_again(self) {
        if let Some(held) = self.held {
            held.remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up workspace beside a home of Halter.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let name = format!("halter-missing-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().canonicalize().unwrap().join(name);
            fs::create_dir_all(folder.join("work")).unwrap();
            Scratch(folder)
        }

        fn places(&self, places: &[&str]) -> MissingPlaces {
            let work = self.0.join("work");
            let places = places.iter().map(|place| work.join(place)).collect();
            MissingPlaces::new(&self.0.join("halter"), &work, places)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn a_place_is_closed_at_its_first_missing_part_and_once() {
        let scratch = Scratch::new("first");
        let work = scratch.0.join("work");
        fs::create_dir(work.join("config")).unwrap();
        fs::write(work.join("file"), "").unwrap();
        let places = ["new/b", "new/a", "config/pins", "file/under"];
        assert_eq!(
            scratch.places(&places).closings(),
            [
                Closing::Missing(work.join("config/pins")),
                Closing::There(work.join("file")),
                Closing::Missing(work.join("new")),
            ]
        );
        let first = scratch.places(&places).first_missing();
        assert_eq!(
            first,
            ["config/pins", "file", "new"].map(|name| work.join(name))
        );
        // What lies in a folder that is closed needs nothing of its own.
        let closed = scratch.places(&["config", "config/pins"]).closings();
        assert_eq!(closed, [Closing::There(work.join("config"))]);
    }

    #[test]
    fn the_projects_rules_are_closed_by_an_empty_folder_that_goes_again() {
        let scratch = Scratch::new("folder");
        let places = scratch.places(&[".halter", "pins"]);
        let rules = scratch.0.join("work/.halter");
        let closed = places.close().unwrap();
        assert!(rules.is_dir());
        let pins = scratch.0.join("work/pins");
        let expected = ["--ro-bind".as_ref(), rules.as_os_str(), rules.as_os_str()];
        assert_eq!(closed.arguments[..3], expected);
        let expected = ["--ro-bind".as_ref(), "/dev/null".as_ref(), pins.as_os_str()];
        assert_eq!(closed.arguments[3..], expected);
        closed.open_again();
        assert!(!rules.exists());
    }

    #[test]
    fn places_that_can_not_be_closed_leave_nothing_behind() {
        let scratch = Scratch::new("fails");
        let places = scratch.places(&[".halter"]);
        // The lock can't be made where a file stands in its way.
        fs::write(scratch.0.join("halter"), "").unwrap();
        places.close().unwrap_err();
        assert!(!scratch.0.join("work/.halter").exists());
        assert_eq!(scratch.places(&[]).close().unwrap().arguments, [""; 0]);
    }
}
