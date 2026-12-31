//! The two repositories that a push is looked at through, both in a folder of Halter's own.
//!
//! One shows the objects of the project's repository and has none of its settings, hooks and
//! replaced commits. The other holds only what was copied there, each object under the id that git
//! worked out from its bytes. An object that lies about its id in the project never gets there.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::store_git::{StoreGit, output_of};

/// The most bytes that a push may send.
pub(crate) const MOST_PACK_BYTES: u64 = 100 * 1024 * 1024;

/// The settings beside those of every git on a store. A graph file of the project could name other
/// parents for a commit than the commit does.
const SETTINGS: [(&str, &str); 1] = [("core.commitGraph", "false")];

/// A repository in Halter's folder.
#[derive(Debug)]
pub(crate) struct OwnRepository {
    git: StoreGit,
}

impl OwnRepository {
    /// Makes an empty repository in `folder`, which is not there yet, for the git at `program`. It
    /// finds objects in the folder `shown` besides, when there is one.
    pub(crate) fn make(
        program: &Path,
        folder: &Path,
        shown: Option<&Path>,
    ) -> Result<OwnRepository, String> {
        let failed = |error: io::Error| format!("cannot make {}: {error}", folder.display());
        fs::create_dir(folder).map_err(failed)?;
        let own = OwnRepository {
            git: StoreGit::reading(program.to_owned(), folder.to_owned()),
        };
        own.run(
            "making a repository",
            &["init", "--quiet", "--bare", "--template="],
            "",
        )?;
        if let Some(objects) = shown {
            // Git reads one folder from each line.
            let mut line = objects.as_os_str().as_bytes().to_vec();
            if line.contains(&b'\n') || line.starts_with(b"\"") || line.starts_with(b"#") {
                return Err(format!(
                    "the name of {} can't be given to git",
                    objects.display()
                ));
            }
            line.push(b'\n');
            let info = folder.join("objects/info");
            fs::create_dir_all(&info)
                .and_then(|()| fs::write(info.join("alternates"), line))
                .map_err(failed)?;
        }
        Ok(own)
    }

    /// Has the history end at the commits that the lines of `ends` name, as in a clone that never got
    /// their parents.
    pub(crate) fn end_history_at(&self, ends: &str) -> Result<(), String> {
        let file = self.git.store().join("shallow");
        fs::write(&file, ends).map_err(|error| format!("cannot write {}: {error}", file.display()))
    }

    pub(crate) fn reader(&self) -> Result<ObjectReader<'_>, String> {
        ObjectReader::start(&self.git).map_err(|failure| failure.to_string())
    }

    /// What git printed for `arguments`, with `input` on its standard input.
    pub(crate) fn run(
        &self,
        job: &str,
        arguments: &[&str],
        input: &str,
    ) -> Result<Vec<u8>, String> {
        // From a file, since git may print before it has read all of its input.
        let given = self.git.store().join("input");
        let command = fs::write(&given, input).and_then(|()| {
            let mut command = self.command(arguments)?;
            command.stdin(File::open(&given)?);
            Ok(command)
        });
        output_of(job, command).map_err(|error| error.to_string())
    }

    /// What git printed for `arguments` about the repository of the user's whose git folder is `other`.
    /// Its settings count here, so ask only for what starts no program by them.
    pub(crate) fn run_in(&self, other: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
        let command = self.command(arguments).map(|mut command| {
            command.env("GIT_DIR", other);
            command
        });
        output_of("reading the project's branches", command).map_err(|error| error.to_string())
    }

    /// Writes the pack of what the lines of `wanted` name, in the way `git rev-list` reads them, to
    /// the file `pack`. Fails once it is over `most` bytes.
    pub(crate) fn write_pack(&self, wanted: &str, pack: &Path, most: u64) -> Result<(), String> {
        self.pack(&[], wanted, pack, most)
    }

    /// Does the same for the commits alone, without their files.
    pub(crate) fn write_pack_of_commits(
        &self,
        wanted: &str,
        pack: &Path,
        most: u64,
    ) -> Result<(), String> {
        self.pack(&["--filter=tree:0"], wanted, pack, most)
    }

    fn pack(&self, more: &[&str], wanted: &str, pack: &Path, most: u64) -> Result<(), String> {
        let failed = |error: io::Error| format!("packing the commits failed: {error}");
        let fixed = [
            "pack-objects",
            "--revs",
            "--stdout",
            "--quiet",
            "--delta-base-offset",
        ];
        let arguments: Vec<&str> = fixed.iter().chain(more).copied().collect();
        let given = self.git.store().join("input");
        fs::write(&given, wanted).map_err(failed)?;
        let mut git = self
            .command(&arguments)
            .and_then(|mut command| {
                command
                    .stdin(File::open(&given)?)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
            })
            .map_err(failed)?;
        let written = git.stdout.take().map_or(Ok(0), |packed| {
            io::copy(&mut packed.take(most + 1), &mut File::create(pack)?)
        });
        let written = match written {
            Ok(written) if written <= most => Ok(()),
            Ok(_) => Err(format!(
                "the commits are over {} MB, more than Halter pushes",
                most / (1024 * 1024)
            )),
            Err(error) => Err(failed(error)),
        };
        if written.is_err() {
            // One that has ended already can't be killed, and that is fine.
            let _ = git.kill();
        }
        let ended = git.wait_with_output().map_err(failed)?;
        written?;
        if !ended.status.success() {
            let said = String::from_utf8_lossy(&ended.stderr);
            return Err(format!("packing the commits failed: {}", said.trim()));
        }
        Ok(())
    }

    /// Takes in every object of the file `pack`, each under the id that its bytes give.
    pub(crate) fn take_in(&self, pack: &Path) -> Result<(), String> {
        let command = File::open(pack).and_then(|pack| {
            let mut command = self.command(&["index-pack", "--stdin"])?;
            command.stdin(pack);
            Ok(command)
        });
        output_of("reading the packed commits", command)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Keeps `bytes` as an object of this `kind`, when they are the one with `id`.
    pub(crate) fn keep(&self, id: &str, kind: &str, bytes: &[u8]) -> Result<(), String> {
        let failed = |error: io::Error| format!("keeping {id} failed: {error}");
        let given = self.git.store().join("input");
        File::create(&given)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(failed)?;
        // An old object may break rules that git got later, and the server has it all the same.
        let arguments = ["hash-object", "--literally", "-t", kind, "-w", "--stdin"];
        let command = File::open(&given).and_then(|given| {
            let mut command = self.command(&arguments)?;
            command.stdin(given);
            Ok(command)
        });
        let named = output_of("reading an object", command).map_err(|error| error.to_string())?;
        if named.trim_ascii() == id.as_bytes() {
            return Ok(());
        }
        Err(format!("the object {id} of the project is damaged"))
    }

    fn command(&self, arguments: &[&str]) -> io::Result<Command> {
        let settings = SETTINGS.map(|(name, value)| (name, value.as_ref()));
        let mut command = self.git.command_with_settings(&settings)?;
        command
            .args(arguments)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            // An object that is missing is not fetched, which could start a program.
            .env("GIT_NO_LAZY_FETCH", "1");
        Ok(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::git_program::find_git;

    #[test]
    fn a_folder_whose_name_git_would_read_otherwise_is_refused() {
        let scratch =
            std::env::temp_dir().join(format!("halter-own-repository-{}", std::process::id()));
        fs::create_dir(&scratch).unwrap();
        let git = find_git().expect("git is installed");
        let make = |at: usize, shown: &str| {
            let folder = scratch.join(at.to_string());
            OwnRepository::make(&git, &folder, Some(Path::new(shown))).map(|_| ())
        };
        assert_eq!(make(0, "/no-such/objects"), Ok(()));
        for (at, shown) in ["/a\n/b", "\"a\"", "#a"].into_iter().enumerate() {
            let refused = make(at + 1, shown).unwrap_err();
            assert!(refused.contains("can't be given to git"), "{refused}");
        }
        fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_pack_may_be_as_large_as_the_limit_and_no_larger() {
        let scratch = std::env::temp_dir().join(format!("halter-own-pack-{}", std::process::id()));
        fs::create_dir(&scratch).unwrap();
        let git = find_git().expect("git is installed");
        let own = OwnRepository::make(&git, &scratch.join("own"), None).unwrap();
        let printed = own.run("test", &["hash-object", "-w", "--stdin"], "a shop");
        let wanted = String::from_utf8(printed.unwrap()).unwrap();
        let pack = scratch.join("pack");
        own.write_pack(&wanted, &pack, u64::from(u16::MAX)).unwrap();
        let size = fs::metadata(&pack).unwrap().len();
        assert_eq!(own.write_pack(&wanted, &pack, size), Ok(()));
        let refused = own.write_pack(&wanted, &pack, size - 1).unwrap_err();
        assert!(refused.contains("more than Halter pushes"), "{refused}");
        fs::remove_dir_all(&scratch).unwrap();
    }
}
