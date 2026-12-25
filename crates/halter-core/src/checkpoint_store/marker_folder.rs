//! The folder in the store in which a running program keeps the markers of its watch.

use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use jiff::{SignedDuration, Timestamp};

/// Where in the store these folders are, each named by its program's id.
const MARKERS_FOLDER: &str = "markers";

/// How old a folder is at least when a sweep takes it for one that was left behind. A program
/// that has just made its folder may not have locked it yet.
const NEW_FOR: SignedDuration = SignedDuration::from_hours(1);

/// One program's folder. It goes when this is dropped.
#[derive(Debug)]
pub(crate) struct MarkerFolder {
    place: PathBuf,
    /// Keeps the lock that tells others that the program still runs, however long it has been idle.
    _locked: File,
}

impl MarkerFolder {
    /// Makes the folder of the program `program` in the store in the folder `store`. It is empty, also
    /// when it was there.
    pub(crate) fn make(store: &Path, program: &str) -> io::Result<MarkerFolder> {
        let place = store.join(MARKERS_FOLDER).join(program);
        fs::create_dir_all(&place)?;
        let locked = File::open(&place)?;
        locked.try_lock()?;
        // A program that was killed can have left one, and the watch would take it for its own.
        for marker in fs::read_dir(&place)? {
            fs::remove_file(marker?.path())?;
        }
        Ok(MarkerFolder {
            place,
            _locked: locked,
        })
    }

    pub(crate) fn place(&self) -> &Path {
        &self.place
    }
}

impl Drop for MarkerFolder {
    fn drop(&mut self) {
        // One that stays is removed by a sweep.
        let _ = fs::remove_dir_all(&self.place);
    }
}

/// Removes the folders in the store in the folder `store` whose programs are gone.
///
/// One that cannot be removed only takes up room, so it stays without a word.
pub(crate) fn remove_left_behind(store: &Path, now: Timestamp) -> io::Result<()> {
    let folders = match fs::read_dir(store.join(MARKERS_FOLDER)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        folders => folders?,
    };
    for folder in folders {
        let place = folder?.path();
        let is_old = |place: &Path| {
            let made = Timestamp::try_from(fs::metadata(place).ok()?.modified().ok()?).ok()?;
            Some(now.duration_since(made) > NEW_FOR)
        };
        let is_unlocked = |place: &Path| Some(File::open(place).ok()?.try_lock().is_ok());
        if is_old(&place) == Some(true) && is_unlocked(&place) == Some(true) {
            let _ = fs::remove_dir_all(place);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_folders_of_programs_that_are_gone_are_removed() {
        let store = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("marker-folders-{}", std::process::id()));
        fs::create_dir_all(&store).expect("the scratch folder is writable");
        let now = Timestamp::now();
        let day = SignedDuration::from_hours(24);
        // There is none yet.
        remove_left_behind(&store, now).unwrap();
        fs::write(store.join("markers"), "").unwrap();
        assert!(remove_left_behind(&store, now).is_err());
        fs::remove_file(store.join("markers")).unwrap();

        let idle = MarkerFolder::make(&store, "idle").unwrap();
        assert!(MarkerFolder::make(&store, "idle").is_err());
        let folder = store.join("markers");
        fs::create_dir(folder.join("gone")).unwrap();
        fs::write(folder.join("gone/marker"), "").unwrap();
        fs::write(folder.join("file"), "").unwrap();
        fs::create_dir(folder.join("again")).unwrap();
        fs::write(folder.join("again/marker"), "").unwrap();
        let again = MarkerFolder::make(&store, "again").unwrap();
        assert_eq!(fs::read_dir(again.place()).unwrap().count(), 0);
        drop(again);
        let names = || {
            let entries = fs::read_dir(&folder).unwrap();
            let mut names: Vec<_> = entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        remove_left_behind(&store, now).unwrap();
        assert_eq!(names(), ["file", "gone", "idle"]);
        remove_left_behind(&store, now + day).unwrap();
        assert_eq!(names(), ["file", "idle"]);
        assert_eq!(idle.place(), folder.join("idle"));
        drop(idle);
        assert_eq!(names(), ["file"]);
        fs::remove_dir_all(&store).unwrap();
    }
}
