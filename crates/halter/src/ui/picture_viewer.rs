//! Opens a picture that the model got in the user's own viewer.

use std::path::Path;

use halter_core::picture::SavedPicture;

use crate::ui::desktop_opener::{DesktopOpener, open_with};

/// Opens pictures in the viewer the user chose for them, when a program can open here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureViewer(pub(crate) DesktopOpener);

impl PictureViewer {
    /// Whether there is one.
    pub(crate) fn is_here(self) -> bool {
        self.0.0.is_some()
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
        let Some(command) = self.0.0 else {
            return Err(format!("Halter can't open a viewer here. {is_at}"));
        };
        if open_with(command, &place).await {
            Ok(())
        } else {
            Err(format!("{command} didn't open the picture. {is_at}"))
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

    #[tokio::test]
    async fn the_program_gets_the_path_of_an_unchanged_picture() {
        let (session, picture) = Session::with("opens", PNG);
        // `test` with one word succeeds, and `ls` only for a file that is there.
        let opened = PictureViewer(DesktopOpener(Some("ls")))
            .open(&session.0, &picture)
            .await;
        assert_eq!(opened, Ok(()));

        let place = session.0.join("4-1.png");
        for (viewer, said) in [
            (Some("false"), "false didn't open the picture"),
            (Some("halter-no-such-program"), "didn't open the picture"),
            (None, "Halter can't open a viewer here"),
        ] {
            let name = viewer;
            let viewer = PictureViewer(DesktopOpener(name));
            assert_eq!(viewer.is_here(), name.is_some());
            let why = viewer.open(&session.0, &picture).await.unwrap_err();
            assert!(why.contains(said), "{why}");
            assert!(why.ends_with(place.to_str().unwrap()), "{why}");
        }
    }

    #[tokio::test]
    async fn what_is_no_longer_the_picture_halter_saved_is_not_opened() {
        let (session, picture) = Session::with("changed", PNG);
        let place = session.0.join("4-1.png");
        fs::write(&place, b"\x89PNG\r\n\x1a\nchanged").unwrap();
        let viewer = PictureViewer(DesktopOpener(Some("ls")));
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
