//! Reads from a file compiled for macOS what it is and which libraries it loads.

use std::ffi::OsStr;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::pinned_files::open_pinned;

/// How a compiled file for one 64-bit processor begins, on every Mac there is.
const ONE_PROCESSOR: u32 = 0xfeed_facf;

/// How a file begins that holds one such file for each of several processors.
const SEVERAL_PROCESSORS: u32 = 0xcafe_babe;

/// The most processors one file is compiled for. A Java class begins as such a file does, with
/// its version where the number of processors would be, and none has one as low as this.
const MOST_PROCESSORS: u32 = 16;

/// The type of a compiled file that is started. The others are libraries and parts of programs.
const PROGRAM: u32 = 2;

/// The length of what stands before the commands to the loader, and of an entry for a processor.
const HEADER: usize = 32;
const PROCESSOR_ENTRY: usize = 20;

/// The most bytes that commands to the loader take. Those of large programs take a few thousand.
const MOST_COMMAND_BYTES: u32 = 1024 * 1024;

/// The commands to the loader that name a library: one that is needed, one that may be missing,
/// one that is passed on, one that is loaded when it is first used, and one from higher up.
const LOAD_LIBRARY: [u32; 5] = [0xc, 0x8000_0018, 0x8000_001f, 0x20, 0x8000_0023];

/// The command that names a folder in which the loader looks for libraries.
const ADD_LIBRARY_FOLDER: u32 = 0x8000_001c;

/// What a compiled file asks of the loader, for all the processors it is made for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct MachFile {
    /// Whether it is a program, which can be started, and no library.
    pub(crate) is_program: bool,
    /// The libraries it loads, as it names them. A name can begin with `@rpath` and the like.
    pub(crate) libraries: Vec<PathBuf>,
    /// The folders that `@rpath` stands for, as it names them.
    pub(crate) library_folders: Vec<PathBuf>,
}

/// Reads `file`, which a pin has by its real path. None when it was not compiled for macOS, is
/// cut short or cannot be read.
pub(crate) fn read_mach_file(file: &Path) -> Option<MachFile> {
    read(&mut open_pinned(file).ok()?).ok().flatten()
}

fn read(file: &mut (impl Read + Seek)) -> io::Result<Option<MachFile>> {
    let mut start = [0; 8];
    file.read_exact(&mut start)?;
    let mut found = MachFile::default();
    if u32::from_be_bytes([start[0], start[1], start[2], start[3]]) != SEVERAL_PROCESSORS {
        return Ok(read_one(file, 0, &mut found)?.then_some(found));
    }
    let processors = u32::from_be_bytes([start[4], start[5], start[6], start[7]]);
    if processors > MOST_PROCESSORS {
        return Ok(None);
    }
    let mut entries = vec![0; processors as usize * PROCESSOR_ENTRY];
    file.read_exact(&mut entries)?;
    let mut is_compiled = false;
    for entry in entries.as_chunks::<PROCESSOR_ENTRY>().0 {
        // The kind and the version of the processor come first.
        let at = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]);
        is_compiled |= read_one(file, u64::from(at), &mut found)?;
    }
    Ok(is_compiled.then_some(found))
}

/// Adds to `found` what the compiled file for one processor says that begins `at` a place in
/// `file`. False when none begins there.
fn read_one(file: &mut (impl Read + Seek), at: u64, found: &mut MachFile) -> io::Result<bool> {
    file.seek(SeekFrom::Start(at))?;
    let mut header = [0; HEADER];
    file.read_exact(&mut header)?;
    if number(&header, 0) != Some(ONE_PROCESSOR) {
        return Ok(false);
    }
    found.is_program |= number(&header, 12) == Some(PROGRAM);
    let length = number(&header, 20).unwrap_or_default();
    let mut commands = Vec::new();
    file.take(u64::from(length.min(MOST_COMMAND_BYTES)))
        .read_to_end(&mut commands)?;
    let mut rest = commands.as_slice();
    // Each command begins with its kind and its length.
    while let (Some(kind), Some(length)) = (number(rest, 0), number(rest, 4)) {
        let Some((command, after)) = rest.split_at_checked(length as usize) else {
            break;
        };
        if command.is_empty() {
            break;
        }
        if LOAD_LIBRARY.contains(&kind) {
            found.libraries.extend(path_in(command));
        } else if kind == ADD_LIBRARY_FOLDER {
            found.library_folders.extend(path_in(command));
        }
        rest = after;
    }
    Ok(true)
}

/// The path in a command to the loader. Its third number says where in the command it begins,
/// and a zero ends it.
fn path_in(command: &[u8]) -> Option<PathBuf> {
    let begins = number(command, 8)? as usize;
    let path = command.get(begins..)?.split(|byte| *byte == 0).next()?;
    (!path.is_empty()).then(|| OsStr::from_bytes(path).into())
}

/// The number that begins `at` a place in `bytes`, if they are long enough.
fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// A compiled file of the type `kind` that asks nothing of the loader.
    pub(crate) fn compiled(kind: u32) -> Vec<u8> {
        compiled_with(kind, &[], &[])
    }

    /// A compiled file of the type `kind` that loads `libraries` and names `folders` for them.
    pub(crate) fn compiled_with(kind: u32, libraries: &[&str], folders: &[&str]) -> Vec<u8> {
        let mut commands = command(0x19, 8, "segment");
        for (number, library) in libraries.iter().enumerate() {
            let kind = LOAD_LIBRARY[number % LOAD_LIBRARY.len()];
            commands.extend(command(kind, 24, library));
        }
        for folder in folders {
            commands.extend(command(ADD_LIBRARY_FOLDER, 12, folder));
        }
        let length = u32::try_from(commands.len()).unwrap();
        let count = u32::try_from(1 + libraries.len() + folders.len()).unwrap();
        let mut file = numbers(&[ONE_PROCESSOR, 0x0100_000c, 0, kind, count, length, 0, 0]);
        file.extend(commands);
        file
    }

    /// A command to the loader with `text` as far from its start as `at` says.
    fn command(kind: u32, at: usize, text: &str) -> Vec<u8> {
        let length = (at.max(12) + text.len() + 1).next_multiple_of(8);
        let mut command = numbers(&[
            kind,
            u32::try_from(length).unwrap(),
            u32::try_from(at).unwrap(),
        ]);
        command.resize(at.max(12), 1);
        command.extend(text.as_bytes());
        command.resize(length, 0);
        command
    }

    fn numbers(numbers: &[u32]) -> Vec<u8> {
        let numbers = numbers.iter();
        numbers.flat_map(|number| number.to_le_bytes()).collect()
    }

    /// A file that holds each of `inside` for a processor of its own.
    fn for_processors(inside: &[Vec<u8>]) -> Vec<u8> {
        let count = u32::try_from(inside.len()).unwrap();
        let mut file: Vec<u8> = [SEVERAL_PROCESSORS, count]
            .iter()
            .flat_map(|number| number.to_be_bytes())
            .collect();
        let mut at = 512;
        for part in inside {
            let length = u32::try_from(part.len()).unwrap();
            let entry = [0x0100_000c, 0, at, length, 14_u32];
            file.extend(entry.iter().flat_map(|number| number.to_be_bytes()));
            at += length;
        }
        file.resize(512, 0);
        file.extend(inside.concat());
        file
    }

    fn read_bytes(bytes: Vec<u8>) -> Option<MachFile> {
        read(&mut Cursor::new(bytes)).ok().flatten()
    }

    fn is_program(bytes: Vec<u8>) -> bool {
        read_bytes(bytes).unwrap().is_program
    }

    #[test]
    fn a_program_is_told_from_a_library_for_one_processor_and_for_two() {
        assert!(is_program(compiled(2)));
        assert!(is_program(for_processors(&[compiled(2), compiled(2)])));
        for library in [6, 8] {
            assert!(!is_program(compiled(library)));
            let two = [compiled(library), compiled(library)];
            assert!(!is_program(for_processors(&two)));
        }
    }

    #[test]
    fn every_way_to_load_a_library_is_read_with_the_folders_to_look_in() {
        let names = [
            "/a/one",
            "@rpath/two",
            "@loader_path/three",
            "four",
            "/five",
        ];
        let file = compiled_with(2, &names, &["@loader_path/../lib", "/opt/lib"]);
        let read = read_bytes(file).unwrap();
        assert_eq!(read.libraries, names.map(PathBuf::from));
        let folders = ["@loader_path/../lib", "/opt/lib"].map(PathBuf::from);
        assert_eq!(read.library_folders, folders);
    }

    #[test]
    fn a_program_with_a_hundred_libraries_has_each_of_them_read() {
        let names: Vec<String> = (0..100)
            .map(|number| format!("/opt/lib/{number}"))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let read = read_bytes(compiled_with(2, &names, &[])).unwrap();
        assert_eq!(
            read.libraries,
            names.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_libraries_for_each_processor_are_read() {
        let file = for_processors(&[
            compiled_with(2, &["/for/one"], &[]),
            compiled_with(2, &["/for/other"], &["/lib"]),
        ]);
        let read = read_bytes(file).unwrap();
        assert_eq!(
            read.libraries,
            ["/for/one", "/for/other"].map(PathBuf::from)
        );
        assert_eq!(read.library_folders, [PathBuf::from("/lib")]);
    }

    #[test]
    fn a_file_that_is_cut_short_or_was_not_compiled_for_a_mac_is_none() {
        assert_eq!(read_bytes(Vec::new()), None);
        assert_eq!(read_bytes(compiled(2)[..HEADER - 1].to_vec()), None);
        assert_eq!(read_bytes(for_processors(&[])), None);
        let script = b"#!/bin/sh\nexec something that is long enough\n";
        assert_eq!(read_bytes(script.to_vec()), None);
        // A Java class begins as a file for several processors does, with its version next.
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 61];
        class.resize(4_000, 0);
        class[8 + 11] = 200;
        class.splice(200..200, compiled(2));
        assert_eq!(read_bytes(class), None);
    }

    #[test]
    fn a_damaged_command_ends_the_reading_and_what_came_before_it_counts() {
        let whole = compiled_with(2, &["/first", "/second"], &[]);
        let second = whole.len() - 32;
        for (at, damage) in [
            // It is longer than all that is left, or has no length at all.
            (second + 4, 4_000_u32),
            (second + 4, 0),
            // Its text begins outside of it.
            (second + 8, 4_000),
            (second + 8, u32::MAX),
        ] {
            let mut file = whole.clone();
            file[at..at + 4].copy_from_slice(&damage.to_le_bytes());
            let read = read_bytes(file).unwrap();
            assert_eq!(read.libraries, [PathBuf::from("/first")], "{damage}");
        }
        let read = read_bytes(whole[..second + 10].to_vec()).unwrap();
        assert_eq!(read.libraries, [PathBuf::from("/first")]);
    }

    #[test]
    fn a_pipe_in_place_of_the_file_is_none_and_is_not_waited_for() {
        let pipe = std::env::temp_dir().join(format!("halter-mach-pipe-{}", std::process::id()));
        nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let found = read_mach_file(&pipe);
        std::fs::remove_file(&pipe).unwrap();
        assert_eq!(found, None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_of_this_mac_is_read_with_the_libraries_it_loads() {
        let list = read_mach_file(Path::new("/bin/ls")).unwrap();
        assert!(list.is_program);
        let system = Path::new("/usr/lib/libSystem.B.dylib");
        assert!(list.libraries.iter().any(|library| library == system));
        assert_eq!(read_mach_file(Path::new("/etc/hosts")), None);
        assert_eq!(read_mach_file(Path::new("/nonexistent/program")), None);
    }
}
