//! Tells whether a file is a program compiled for macOS, from the way it begins.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::pinned_files::open_pinned;

/// How a compiled file for one 64-bit processor begins, on every Mac there is.
const ONE_PROCESSOR: u32 = 0xfeed_facf;

/// How a file begins that holds one such file for each of several processors.
const SEVERAL_PROCESSORS: u32 = 0xcafe_babe;

/// The type of a compiled file that is started. The others are libraries and parts of programs.
const PROGRAM: u32 = 2;

/// Whether `file`, which a pin has by its real path, is a program compiled for macOS. A library is
/// none, and neither is a file that cannot be read.
pub(crate) fn is_mach_program(file: &Path) -> bool {
    open_pinned(file).is_ok_and(|mut file| has_program_type(&mut file).unwrap_or(false))
}

/// Fails when the file ends before its type is told.
fn has_program_type(file: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut start = [0; 4];
    file.read_exact(&mut start)?;
    let mut at = 0;
    if u32::from_be_bytes(start) == SEVERAL_PROCESSORS {
        // The first processor's entry follows the number of processors. It holds the kind and the
        // version of the processor, and then where its file begins.
        file.seek(SeekFrom::Start(16))?;
        file.read_exact(&mut start)?;
        at = u64::from(u32::from_be_bytes(start));
    }
    file.seek(SeekFrom::Start(at))?;
    // The kind and the version of the processor lie between the first number and the type.
    let mut header = [0; 16];
    file.read_exact(&mut header)?;
    let number = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    Ok(number(0) == ONE_PROCESSOR && number(12) == PROGRAM)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// The start of a compiled file of the type `kind`.
    pub(crate) fn compiled(kind: u32) -> Vec<u8> {
        [0xfeed_facf_u32, 0x0100_000c, 0, kind]
            .iter()
            .flat_map(|number| number.to_le_bytes())
            .collect()
    }

    /// A file that holds `inside` for each of two processors.
    fn for_two_processors(inside: &[u8]) -> Vec<u8> {
        let mut file: Vec<u8> = [0xcafe_babe_u32, 2, 0x0100_000c, 0, 64]
            .iter()
            .flat_map(|number| number.to_be_bytes())
            .collect();
        file.resize(64, 0);
        file.extend_from_slice(inside);
        file
    }

    fn is_program(bytes: Vec<u8>) -> bool {
        has_program_type(&mut Cursor::new(bytes)).unwrap_or(false)
    }

    #[test]
    fn a_program_is_told_from_a_library_for_one_processor_and_for_two() {
        assert!(is_program(compiled(2)));
        assert!(is_program(for_two_processors(&compiled(2))));
        for library in [6, 8] {
            assert!(!is_program(compiled(library)));
            assert!(!is_program(for_two_processors(&compiled(library))));
        }
    }

    #[test]
    fn a_file_that_is_cut_short_or_was_not_compiled_for_a_mac_is_no_program() {
        assert!(!is_program(Vec::new()));
        assert!(!is_program(compiled(2)[..15].to_vec()));
        assert!(!is_program(for_two_processors(&[])));
        assert!(!is_program(b"#!/bin/sh\nexec something\n".to_vec()));
        // A Java class begins as a file for several processors does, with its version next.
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 61];
        class.resize(200, 1);
        assert!(!is_program(class));
    }

    #[test]
    fn a_pipe_in_place_of_the_file_is_no_program_and_is_not_waited_for() {
        let pipe = std::env::temp_dir().join(format!("halter-mach-pipe-{}", std::process::id()));
        nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let found = is_mach_program(&pipe);
        std::fs::remove_file(&pipe).unwrap();
        assert!(!found);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_of_this_mac_is_one() {
        assert!(is_mach_program(Path::new("/bin/ls")));
        assert!(!is_mach_program(Path::new("/etc/hosts")));
        assert!(!is_mach_program(Path::new("/nonexistent/program")));
    }
}
