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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A new folder for one test.
    fn folder(name: &str) -> PathBuf {
        let folder = format!("halter-scripts-{}-{name}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// What the pager gets for a hook whose program has these bytes.
    fn text_of(name: &str, bytes: &[u8]) -> String {
        let folder = folder(name);
        let path = folder.join("guard");
        fs::write(&path, bytes).unwrap();
        let text = scripts_text(&[path.display().to_string()]);
        fs::remove_dir_all(&folder).unwrap();
        text
    }

    #[test]
    fn each_file_that_the_command_names_is_shown_under_its_path_and_size() {
        let folder = folder("two");
        let of = |name: &str| folder.join(name).display().to_string();
        fs::write(folder.join("guard.py"), "print(1)\n").unwrap();
        fs::write(folder.join("rules.txt"), "no deploys").unwrap();
        let command = [
            of("guard.py"),
            "relative.txt".to_owned(),
            folder.display().to_string(),
            of("rules.txt"),
            of("missing.txt"),
        ];

        let text = scripts_text(&command);

        let (guard, rules) = (of("guard.py"), of("rules.txt"));
        let shown = format!(
            "── {guard}, 9 bytes ──\nprint(1)\n\n\n── {rules}, 10 bytes ──\nno deploys\n\n\
             ── {} ──\nHalter can't read it: ",
            of("missing.txt")
        );
        assert!(text.starts_with(&shown), "{text}");
        assert_eq!(text.matches("──").count(), 6, "{text}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn characters_that_would_hide_what_a_script_does_are_written_out() {
        let text = text_of("unseen", "exit 0\u{1b}[2K\u{202e}\n".as_bytes());
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert!(!text.contains('\u{202e}'), "{text:?}");
        assert!(text.contains("\\u{202e}"), "{text:?}");
    }

    #[test]
    fn a_file_that_is_no_text_or_too_long_says_so() {
        for (name, bytes) in [("zero", &b"\x7fELF\0"[..]), ("bytes", &[0xff, 0xfe])] {
            let text = text_of(name, bytes);
            assert!(text.contains("compiled program or not UTF-8"), "{text}");
        }
        let most = usize::try_from(MOST_BYTES).unwrap();
        let text = text_of("most", &vec![b'a'; most]);
        assert!(text.contains("1048576 bytes ──\naaa"), "it is shown");
        let text = text_of("more", &vec![b'a'; most + 1]);
        assert!(
            text.contains("It has 1048577 bytes, too many to show here."),
            "it is not shown"
        );
    }

    #[test]
    fn what_is_no_regular_file_is_not_opened() {
        let text = scripts_text(&["/dev/null".to_owned()]);
        assert_eq!(text, "── /dev/null ──\nIt is no regular file.\n\n");
    }
}
