//! Copies text to the system clipboard: through the terminal, which works over SSH too, and
//! through the machine's own clipboard program, for a terminal that ignores the first way.

use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use super::foreground::OUTSIDE_ANY_PROJECT;

/// How long the clipboard program may take. One takes a few milliseconds; one that takes
/// longer, such as one waiting on a display that is gone, is stopped so the screen goes on.
const TOOL_WAIT: Duration = Duration::from_secs(2);

/// The escape code that asks the terminal to put `text` on the system clipboard (OSC 52).
///
/// The text travels in base64, so nothing in it can end the code early or reach the terminal
/// as a code of its own. A terminal that does not know the code ignores it.
pub(crate) fn copy_code(text: &str) -> String {
    format!("\u{1b}]52;c;{}\u{7}", base64(text.as_bytes()))
}

/// Whether the user came to this machine over SSH, so its clipboard and its windows are not the ones
/// they see. `variable` reads the environment.
pub(crate) fn is_over_ssh(variable: impl Fn(&str) -> Option<String>) -> bool {
    let set = |name: &str| variable(name).is_some_and(|value| !value.is_empty());
    set("SSH_CONNECTION") || set("SSH_TTY")
}

/// Where Halter's copies go besides the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clipboard {
    /// The program that puts what it reads on the system clipboard, with its arguments, when
    /// one can run here.
    tool: Option<Vec<String>>,
    /// Whether the terminal is one known to ignore the copy code, as Apple's Terminal does.
    terminal_ignores_copy_code: bool,
    /// How long the program may take before it is stopped and counted as having failed.
    wait: Duration,
}

/// Where a copy got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copied {
    /// The clipboard program took it.
    ToTheClipboard,
    /// It went to the terminal as the copy code, which most terminals put on the clipboard.
    ToTheTerminal,
    /// Neither: there was no clipboard program that worked, and the terminal ignores the code.
    Nowhere,
}

impl Clipboard {
    /// The clipboard of this machine, from the operating system `os` (as `std::env::consts::OS`
    /// names it) and the environment `variable` reads. Over SSH the machine's clipboard is not
    /// the user's, so only the terminal is used there.
    pub(crate) fn for_this_machine(
        os: &str,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Clipboard {
        let set = |name: &str| variable(name).is_some_and(|value| !value.is_empty());
        let tool: Option<&[&str]> = match os {
            _ if is_over_ssh(&variable) => None,
            "macos" => Some(&["pbcopy"]),
            _ if set("WAYLAND_DISPLAY") => Some(&["wl-copy"]),
            _ if set("DISPLAY") => Some(&["xclip", "-selection", "clipboard"]),
            _ => None,
        };
        Clipboard {
            tool: tool.map(|words| words.iter().map(|word| (*word).to_owned()).collect()),
            terminal_ignores_copy_code: variable("TERM_PROGRAM").as_deref()
                == Some("Apple_Terminal"),
            wait: TOOL_WAIT,
        }
    }

    /// Copies `text`: sends the copy code to the terminal on `out`, then hands the text to the
    /// clipboard program, and waits for it to end, stopping it if it takes too long. Says where
    /// the copy got to. Fails only when the terminal can't be written to.
    pub(crate) fn copy(&self, text: &str, out: &mut impl Write) -> io::Result<Copied> {
        out.write_all(copy_code(text).as_bytes())?;
        out.flush()?;
        if self
            .tool
            .as_deref()
            .is_some_and(|tool| run_tool(tool, text, self.wait))
        {
            return Ok(Copied::ToTheClipboard);
        }
        Ok(if self.terminal_ignores_copy_code {
            Copied::Nowhere
        } else {
            Copied::ToTheTerminal
        })
    }
}

/// Runs the clipboard program `tool` with `text` as its input, and says whether it took it
/// within `wait`. A program that is missing, fails or takes longer took nothing, and one that
/// takes longer is killed and waited for, so nothing is left running.
fn run_tool(tool: &[String], text: &str, wait: Duration) -> bool {
    let Some((program, arguments)) = tool.split_first() else {
        return false;
    };
    // Like the pager, it starts outside the workspace, so no project file can steer it.
    let Ok(mut child) = Command::new(program)
        .args(arguments)
        .current_dir(OUTSIDE_ANY_PROJECT)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let pid = child.id();
    let input = child.stdin.take();
    let text = text.to_owned();
    let (finished, outcome) = mpsc::channel();
    // Writing and waiting happen on a thread of their own, as either can block on a program
    // that stops reading, and this one keeps the time.
    let waiter = thread::spawn(move || {
        // Writing ends when the input is dropped, so the program sees the end of its input.
        let written = input.is_some_and(|mut input| input.write_all(text.as_bytes()).is_ok());
        let ended = child.wait().is_ok_and(|status| status.success());
        // The receiver is gone only once the time ran out, and then the answer is not needed.
        let _ = finished.send(written && ended);
    });
    let answer = outcome.recv_timeout(wait).ok();
    if answer.is_none()
        && let Ok(pid) = i32::try_from(pid)
    {
        // A program that ended just now can't be signalled, and needs nothing more.
        let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
    }
    // The waiter ends once the program has, which a kill makes at once.
    let joined = waiter.join().is_ok();
    answer.unwrap_or(false) && joined
}

/// The standard base64 alphabet.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes in standard base64 with `=` padding.
fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let joined = group
            .iter()
            .enumerate()
            .fold(0u32, |joined, (index, byte)| {
                joined | u32::from(*byte) << (16 - 8 * index)
            });
        for place in 0..4 {
            if place <= group.len() {
                let digit = (joined >> (18 - 6 * place)) & 0x3f;
                out.push(char::from(ALPHABET[digit as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(os: &str, variables: &[(&str, &str)]) -> Clipboard {
        Clipboard::for_this_machine(os, |name| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn each_machine_gets_its_own_clipboard_program_and_none_over_ssh() {
        assert_eq!(machine("macos", &[]).tool, Some(owned(&["pbcopy"])));
        assert_eq!(
            machine("linux", &[("WAYLAND_DISPLAY", "wayland-0")]).tool,
            Some(owned(&["wl-copy"]))
        );
        assert_eq!(
            machine("linux", &[("DISPLAY", ":0")]).tool,
            Some(owned(&["xclip", "-selection", "clipboard"]))
        );
        assert_eq!(machine("linux", &[("DISPLAY", "")]).tool, None);
        assert_eq!(
            machine("macos", &[("SSH_CONNECTION", "10.0.0.1 1 10.0.0.2 22")]).tool,
            None
        );
        assert_eq!(machine("macos", &[("SSH_TTY", "/dev/ttys001")]).tool, None);
        assert!(machine("macos", &[("TERM_PROGRAM", "Apple_Terminal")]).terminal_ignores_copy_code);
        assert!(!machine("macos", &[("TERM_PROGRAM", "iTerm.app")]).terminal_ignores_copy_code);
    }

    #[test]
    fn a_copy_goes_to_the_terminal_and_to_the_clipboard_program() {
        let file = std::env::temp_dir().join(format!("halter-clipboard-{}", std::process::id()));
        let clipboard = Clipboard {
            tool: Some(owned(&[
                "sh",
                "-c",
                &format!("cat > '{}'; pwd >> '{}'", file.display(), file.display()),
            ])),
            terminal_ignores_copy_code: true,
            wait: Duration::from_secs(60),
        };
        let mut out = Vec::new();

        let copied = clipboard.copy("cargo test", &mut out).unwrap();

        assert_eq!(copied, Copied::ToTheClipboard);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "cargo test/\n");
        assert_eq!(out, copy_code("cargo test").into_bytes());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn without_a_working_program_the_copy_rests_on_the_terminal() {
        let mut out = Vec::new();
        for program in [
            Some(owned(&["false"])),
            Some(owned(&["halter-no-such-program"])),
            None,
        ] {
            let mut clipboard = Clipboard {
                tool: program,
                terminal_ignores_copy_code: false,
                wait: Duration::from_secs(60),
            };
            assert_eq!(
                clipboard.copy("x", &mut out).unwrap(),
                Copied::ToTheTerminal
            );
            clipboard.terminal_ignores_copy_code = true;
            assert_eq!(clipboard.copy("x", &mut out).unwrap(), Copied::Nowhere);
        }
    }

    #[test]
    fn a_program_that_takes_too_long_is_stopped_and_took_nothing() {
        let clipboard = Clipboard {
            tool: Some(owned(&["sh", "-c", "exec sleep 30"])),
            terminal_ignores_copy_code: true,
            wait: Duration::ZERO,
        };
        let mut out = Vec::new();

        assert_eq!(clipboard.copy("x", &mut out).unwrap(), Copied::Nowhere);
    }

    #[test]
    fn bytes_become_padded_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn the_copy_code_carries_the_text_in_base64_between_its_markers() {
        assert_eq!(
            copy_code("dates\u{1b}]0;x\u{7}"),
            "\u{1b}]52;c;ZGF0ZXMbXTA7eAc=\u{7}"
        );
    }
}
