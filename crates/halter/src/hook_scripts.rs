//! The files that a hook's command names, as text for the pager.

use std::fmt::Write;
use std::fs;
use std::path::Path;

use halter_core::unseen_characters::with_unseen_written_out;

/// The most bytes of a script that the pager is given.
const MOST_BYTES: u64 = 1024 * 1024;

/// Each file that `command` names by its whole path, as it is now, under a line with its path and
/// its size. Control characters and the characters that hide or reorder text are made visible. A
/// file that can't be shown says why in place of its text.
pub(crate) fn scripts_text(command: &[String]) -> String {
    let files = command.iter().map(Path::new).filter(|path| {
        let is_folder = fs::metadata(path).is_ok_and(|file| file.is_dir());
        path.is_absolute() && !is_folder
    });
    let mut text = String::new();
    for path in files {
        let shown = with_unseen_written_out(&path.display().to_string());
        // Writing to a String cannot fail.
        let _ = match script(path) {
            Ok(script) => writeln!(text, "── {shown}, {} bytes ──\n{script}\n", script.len()),
            Err(why) => writeln!(text, "── {shown} ──\n{why}\n"),
        };
    }
    text
}

fn script(path: &Path) -> Result<String, String> {
    let file = fs::metadata(path).map_err(|error| format!("Halter can't read it: {error}."))?;
    if !file.is_file() {
        return Err("It is no regular file.".to_owned());
    }
    if file.len() > MOST_BYTES {
        return Err(format!(
            "It has {} bytes, too many to show here.",
            file.len()
        ));
    }
    let bytes = fs::read(path).map_err(|error| format!("Halter can't read it: {error}."))?;
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(with_unseen_written_out(&text)),
        Ok(_) | Err(_) => Err("It is a compiled program or not UTF-8 text.".to_owned()),
    }
}
