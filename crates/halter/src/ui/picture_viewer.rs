//! Opens a picture that the model got in the user's own viewer.

use std::path::Path;
use std::process::Stdio;

use halter_core::picture::SavedPicture;
use tokio::process::Command;

use crate::ui::clipboard::is_over_ssh;
use crate::ui::foreground::OUTSIDE_ANY_PROJECT;

/// The program that opens a file in the viewer the user chose for its kind, when one can run here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureViewer(Option<&'static str>);

impl PictureViewer {
    /// The one of this machine, from the operating system `os`, as `std::env::consts::OS` names it,
    /// and the environment that `variable` reads. Over SSH a viewer would open where nobody sees it.
    pub(crate) fn for_this_machine(
        os: &str,
        variable: impl Fn(&str) -> Option<String>,
    ) -> PictureViewer {
        let set = |name: &str| variable(name).is_some_and(|value| !value.is_empty());
        PictureViewer(match os {
            _ if is_over_ssh(&variable) => None,
            "macos" => Some("open"),
            _ if set("WAYLAND_DISPLAY") || set("DISPLAY") => Some("xdg-open"),
            _ => None,
        })
    }

    /// Whether there is one.
    pub(crate) fn is_here(self) -> bool {
        self.0.is_some()
    }

    /// Opens `picture` of the session in `session_folder`, and waits until the program has ended,
    /// which some do only once the user closes the viewer. Dropping the future leaves the viewer open.
    ///
    /// Only the unchanged copy that Halter's reader wrote is opened, since a viewer runs outside the
    /// sandbox. Returns what the user is told when it does not open.
    pub(crate) async fn open(
        self,
        session_folder: &Path,
        picture: &SavedPicture,
    ) -> Result<(), String> {
        let (folder, saved) = (session_folder.to_path_buf(), picture.clone());
        let is_intact = tokio::task::spawn_blocking(move || saved.is_intact(&folder)).await;
        if !is_intact.unwrap_or(false) {
            return Err(
                "Halter doesn't open this picture, since its saved copy is gone or has changed."
                    .to_owned(),
            );
        }
        let place = session_folder.join(&picture.file);
        let is_at = format!("The picture is at {}", place.display());
        let Some(program) = self.0 else {
            return Err(format!("Halter can't open a viewer here. {is_at}"));
        };
        // Like the pager, it starts outside the workspace. A process group of its own keeps the
        // terminal's signals from it.
        let ended = Command::new(program)
            .arg(&place)
            .current_dir(OUTSIDE_ANY_PROJECT)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .status()
            .await;
        match ended {
            Ok(status) if status.success() => Ok(()),
            Ok(_) | Err(_) => Err(format!("{program} didn't open the picture. {is_at}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use halter_core::file_reader::request::{PictureFormat, PixelSize};
    use halter_core::sha256::sha256_hex;

    use super::*;

    /// A session folder with one picture in it, which is removed at the end.
    struct Session(PathBuf);

    impl Session {
        fn with(name: &str, bytes: &[u8]) -> (Session, SavedPicture) {
            let of_this_test = format!("halter-viewer-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(of_this_test);
            fs::create_dir(&folder).expect("a new folder");
            fs::write(folder.join("4-1.png"), bytes).expect("the folder can be written to");
            let size = PixelSize {
                width: 2,
                height: 1,
            };
            let picture = SavedPicture {
                file: "4-1.png".to_owned(),
                sha256: sha256_hex(bytes),
                bytes: bytes.len() as u64,
                format: PictureFormat::Png,
                size,
                source_sha256: String::new(),
            };
            (Session(folder), picture)
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // Nothing depends on a folder that stays behind.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade up";

    #[test]
    fn each_machine_has_its_own_program_where_the_user_can_see_it() {
        let machine = |os: &str, set: &'static str| {
            let variable = |name: &str| (name == set).then(|| "here".to_owned());
            PictureViewer::for_this_machine(os, variable).0
        };
        assert_eq!(machine("macos", ""), Some("open"));
        assert_eq!(machine("linux", "DISPLAY"), Some("xdg-open"));
        assert_eq!(machine("linux", "WAYLAND_DISPLAY"), Some("xdg-open"));
        assert_eq!(machine("linux", ""), None);
        assert_eq!(machine("macos", "SSH_TTY"), None);
    }

    #[tokio::test]
    async fn the_program_gets_the_path_of_an_unchanged_picture() {
        let (session, picture) = Session::with("opens", PNG);
        // `test` with one word succeeds, and `ls` only for a file that is there.
        let opened = PictureViewer(Some("ls")).open(&session.0, &picture).await;
        assert_eq!(opened, Ok(()));

        let place = session.0.join("4-1.png");
        for (viewer, said) in [
            (Some("false"), "false didn't open the picture"),
            (Some("halter-no-such-program"), "didn't open the picture"),
            (None, "Halter can't open a viewer here"),
        ] {
            let why = PictureViewer(viewer).open(&session.0, &picture).await;
            let why = why.unwrap_err();
            assert!(why.contains(said), "{why}");
            assert!(why.ends_with(place.to_str().unwrap()), "{why}");
        }
    }

    #[tokio::test]
    async fn what_is_no_longer_the_picture_halter_saved_is_not_opened() {
        let (session, picture) = Session::with("changed", PNG);
        let place = session.0.join("4-1.png");
        fs::write(&place, b"\x89PNG\r\n\x1a\nchanged").unwrap();
        let viewer = PictureViewer(Some("ls"));
        let changed = viewer.open(&session.0, &picture).await.unwrap_err();
        assert!(changed.contains("gone or has changed"), "{changed}");

        fs::write(session.0.join("other.png"), PNG).unwrap();
        fs::remove_file(&place).unwrap();
        std::os::unix::fs::symlink(session.0.join("other.png"), &place).unwrap();
        assert!(viewer.open(&session.0, &picture).await.is_err(), "a link");

        let (session, no_picture) = Session::with("kind", b"%PDF-1.7 made up");
        let opened = viewer.open(&session.0, &no_picture).await;
        assert!(opened.is_err(), "another kind of file");
    }
}
