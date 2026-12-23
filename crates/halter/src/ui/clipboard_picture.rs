//! Takes a picture from the system clipboard, with the program that each system has for that.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::tool::file_read::LARGEST_FILE;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

use crate::ui::clipboard::is_over_ssh;
use crate::ui::dropped_files::full_path;
use crate::ui::foreground::OUTSIDE_ANY_PROJECT;

/// How long the program may take. One takes under half a second for a large screenshot.
const LIMIT: Duration = Duration::from_secs(5);

/// Prints the path of the file that was copied in the Finder, or else the picture in hex. The Finder
/// puts the icon of a copied file on the clipboard too, so the file comes first.
const MACS_SCRIPT: &str = "\
if (clipboard info for «class furl») is not {} then
    return POSIX path of (the clipboard as «class furl»)
end if
the clipboard as «class PNGf»";

/// What starts the picture in the answer of a Mac's `osascript`, before its bytes in hex.
const HEX_STARTS_AFTER: &[u8] = b"PNGf";

/// What was on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OnClipboard {
    /// The bytes of a PNG.
    Picture(Vec<u8>),
    /// A file that was copied, by its full path.
    File(PathBuf),
}

/// How this machine's clipboard is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clipboard {
    /// Nowhere: the clipboard is on the machine that the user came from over SSH.
    OverSsh,
    /// Nowhere: this machine has no desktop, so no clipboard.
    Missing,
    /// The output of this program is the picture.
    Bytes(&'static [&'static str]),
    /// The output of this program is the path of a copied file, or it holds the picture in hex, as in
    /// `«data PNGf89504E47»`.
    PathOrHex(&'static [&'static str]),
}

/// Why no picture came from the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoPicture {
    /// It is on the machine that the user came from over SSH.
    OverSsh,
    /// There is no clipboard here.
    NoClipboard,
    /// This program, which reads it, isn't installed.
    NotInstalled(&'static str),
    /// It holds something else, or nothing.
    HoldsNone,
    /// The program gave no answer in time.
    TooSlow,
    /// It is larger than the largest file that Halter reads.
    TooLarge,
}

impl NoPicture {
    /// What the user is told.
    pub(crate) fn said(self) -> String {
        match self {
            NoPicture::OverSsh => {
                "A picture can't come through the terminal over SSH. Copy it to this machine, then \
                 add it with @."
                    .to_owned()
            }
            NoPicture::NoClipboard => {
                "This machine has no clipboard. Add a picture with @.".to_owned()
            }
            NoPicture::NotInstalled(program) => format!(
                "Halter reads pictures from the clipboard with {program}, which isn't installed."
            ),
            NoPicture::HoldsNone => "The clipboard has no picture.".to_owned(),
            NoPicture::TooSlow => {
                "The clipboard gave no answer in 5 seconds. Press it again to try once more."
                    .to_owned()
            }
            NoPicture::TooLarge => {
                "The picture on the clipboard is larger than 50 MB, so Halter doesn't take it."
                    .to_owned()
            }
        }
    }
}

impl Clipboard {
    /// Those of this machine, from the operating system `os`, as `std::env::consts::OS` names it, and
    /// the environment that `variable` reads.
    pub(crate) fn for_this_machine(
        os: &str,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Clipboard {
        let set = |name: &str| variable(name).is_some_and(|value| !value.is_empty());
        match os {
            _ if is_over_ssh(&variable) => Clipboard::OverSsh,
            "macos" => Clipboard::PathOrHex(&["osascript", "-e", MACS_SCRIPT]),
            _ if set("WAYLAND_DISPLAY") => {
                Clipboard::Bytes(&["wl-paste", "--no-newline", "--type", "image/png"])
            }
            _ if set("DISPLAY") => {
                Clipboard::Bytes(&["xclip", "-selection", "clipboard", "-t", "image/png", "-o"])
            }
            _ => Clipboard::Missing,
        }
    }

    /// The picture or the copied file on the clipboard. The program that reads it is stopped when it takes
    /// longer than `clock` allows, and when the future is dropped.
    pub(crate) async fn take(self, clock: &impl Clock) -> Result<OnClipboard, NoPicture> {
        let (command, limit) = match self {
            Clipboard::OverSsh => return Err(NoPicture::OverSsh),
            Clipboard::Missing => return Err(NoPicture::NoClipboard),
            Clipboard::Bytes(command) => (command, LARGEST_FILE),
            Clipboard::PathOrHex(command) => (command, 2 * LARGEST_FILE + 64),
        };
        let output = output_of(command, limit, clock).await?;
        let picture = match self {
            Clipboard::PathOrHex(_) => {
                if let Some(path) = path_in(&output) {
                    return Ok(OnClipboard::File(path));
                }
                bytes_of(&output)
            }
            Clipboard::Bytes(_) | Clipboard::OverSsh | Clipboard::Missing => Some(output),
        };
        picture
            .filter(|picture| !picture.is_empty())
            .map(OnClipboard::Picture)
            .ok_or(NoPicture::HoldsNone)
    }
}

/// What `command` prints, up to `limit` bytes. One that fails found no picture.
async fn output_of(
    command: &[&'static str],
    limit: u64,
    clock: &impl Clock,
) -> Result<Vec<u8>, NoPicture> {
    let Some((program, arguments)) = command.split_first() else {
        return Err(NoPicture::NoClipboard);
    };
    // It starts outside the workspace, so no file of the project can steer it.
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(OUTSIDE_ANY_PROJECT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| NoPicture::NotInstalled(program))?;
    let read = tokio::select! {
        biased;
        read = read_to_the_end(&mut child, limit) => read,
        () = clock.sleep(LIMIT) => Err(NoPicture::TooSlow),
    };
    if read.is_err() {
        // One that has ended by itself can't be stopped, and needs nothing more.
        let _ = child.kill().await;
    }
    read
}

async fn read_to_the_end(child: &mut Child, limit: u64) -> Result<Vec<u8>, NoPicture> {
    let mut output = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let read = stdout.take(limit + 1).read_to_end(&mut output).await;
        read.map_err(|_| NoPicture::HoldsNone)?;
    }
    if output.len() as u64 > limit {
        return Err(NoPicture::TooLarge);
    }
    match child.wait().await {
        Ok(ended) if ended.success() => Ok(output),
        Ok(_) | Err(_) => Err(NoPicture::HoldsNone),
    }
}

/// The full path that `answer` is, without the line break that ends it.
fn path_in(answer: &[u8]) -> Option<PathBuf> {
    let line = answer.strip_suffix(b"\n").unwrap_or(answer);
    full_path(OsStr::from_bytes(line).to_str()?)
}

/// The bytes that `answer` holds in hex, or none when it is no answer with a PNG.
fn bytes_of(answer: &[u8]) -> Option<Vec<u8>> {
    let starts = answer
        .windows(HEX_STARTS_AFTER.len())
        .position(|here| here == HEX_STARTS_AFTER)?;
    let digit = |letter: &u8| char::from(*letter).to_digit(16);
    let digits: Vec<u32> = answer[starts + HEX_STARTS_AFTER.len()..]
        .iter()
        .map_while(digit)
        .collect();
    let pair = |pair: &[u32]| match pair {
        [high, low] => u8::try_from(high * 16 + low).ok(),
        _ => None,
    };
    digits.chunks(2).map(pair).collect()
}

#[cfg(test)]
mod tests {
    use halter_core::clock::ManualClock;

    use super::*;

    fn machine(os: &str, variables: &[(&str, &str)]) -> Clipboard {
        Clipboard::for_this_machine(os, |name| {
            let found = variables.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        })
    }

    fn program(pictures: Clipboard) -> Option<&'static str> {
        match pictures {
            Clipboard::Bytes(command) | Clipboard::PathOrHex(command) => Some(command[0]),
            Clipboard::OverSsh | Clipboard::Missing => None,
        }
    }

    fn clock() -> ManualClock {
        ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap())
    }

    #[test]
    fn each_machine_has_its_own_program_and_none_over_ssh() {
        assert_eq!(program(machine("macos", &[])), Some("osascript"));
        let wayland = [("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")];
        assert_eq!(program(machine("linux", &wayland)), Some("wl-paste"));
        let x11 = [("DISPLAY", ":0")];
        assert_eq!(program(machine("linux", &x11)), Some("xclip"));
        let none = machine("linux", &[("DISPLAY", "")]);
        assert_eq!(none, Clipboard::Missing);
        for ssh in ["SSH_CONNECTION", "SSH_TTY"] {
            let pictures = machine("macos", &[(ssh, "here")]);
            assert_eq!(pictures, Clipboard::OverSsh);
        }
    }

    #[tokio::test]
    async fn a_picture_comes_as_its_bytes_or_in_hex() {
        let png = OnClipboard::Picture(b"\x89PNG".to_vec());
        let bytes = Clipboard::Bytes(&["printf", "\\211PNG"]);
        assert_eq!(bytes.take(&clock()).await, Ok(png.clone()));
        let hex = Clipboard::PathOrHex(&["printf", "«data PNGf89504e47»\\n"]);
        assert_eq!(hex.take(&clock()).await, Ok(png.clone()));
    }

    #[tokio::test]
    async fn a_copied_file_comes_as_its_path() {
        let copied = Clipboard::PathOrHex(&["printf", "/Users/ada/my chart.png\\n"]);
        let path = PathBuf::from("/Users/ada/my chart.png");
        assert_eq!(copied.take(&clock()).await, Ok(OnClipboard::File(path)));
        // Where the program gives nothing but a picture, its bytes are never read as a path.
        let bytes = Clipboard::Bytes(&["printf", "/Users/ada"]);
        let taken = OnClipboard::Picture(b"/Users/ada".to_vec());
        assert_eq!(bytes.take(&clock()).await, Ok(taken));
    }

    #[tokio::test]
    async fn a_picture_in_hex_may_take_twice_the_largest_file_and_its_frame() {
        // Neither holds a picture. Only the second is refused before anyone looks.
        let most = Clipboard::PathOrHex(&["head", "-c", "104857664", "/dev/zero"]);
        assert_eq!(most.take(&clock()).await, Err(NoPicture::HoldsNone));
        let more = Clipboard::PathOrHex(&["head", "-c", "104857665", "/dev/zero"]);
        assert_eq!(more.take(&clock()).await, Err(NoPicture::TooLarge));
    }

    #[tokio::test]
    async fn a_clipboard_without_a_picture_says_so() {
        for none in [
            Clipboard::Bytes(&["false"]),
            Clipboard::Bytes(&["true"]),
            Clipboard::Bytes(&["sh", "-c", "printf half; exit 1"]),
            Clipboard::PathOrHex(&["printf", "only words"]),
            Clipboard::PathOrHex(&["printf", "«data PNGf895»"]),
        ] {
            let taken = none.take(&clock()).await;
            assert_eq!(taken, Err(NoPicture::HoldsNone), "{none:?}");
        }
    }

    #[tokio::test]
    async fn no_program_starts_where_there_is_no_clipboard() {
        let over_ssh = Clipboard::OverSsh.take(&clock()).await;
        assert_eq!(over_ssh, Err(NoPicture::OverSsh));
        let nowhere = Clipboard::Missing.take(&clock()).await;
        assert_eq!(nowhere, Err(NoPicture::NoClipboard));
        let missing = Clipboard::Bytes(&["halter-no-such-program"]);
        assert_eq!(
            missing.take(&clock()).await,
            Err(NoPicture::NotInstalled("halter-no-such-program"))
        );
    }

    #[tokio::test]
    async fn a_program_that_gives_no_answer_in_time_is_stopped() {
        let clock = clock();
        let stuck = Clipboard::Bytes(&["sleep", "600"]);

        let (taken, ()) = tokio::join!(
            stuck.take(&clock),
            clock.advance_through_sleep(Duration::from_secs(5))
        );

        assert_eq!(taken, Err(NoPicture::TooSlow));
    }

    #[tokio::test]
    async fn output_past_the_limit_is_no_picture() {
        let four = ["printf", "1234"];
        assert_eq!(output_of(&four, 4, &clock()).await, Ok(b"1234".to_vec()));
        let endless = ["yes"];
        assert_eq!(
            output_of(&endless, 4, &clock()).await,
            Err(NoPicture::TooLarge)
        );
    }
}
