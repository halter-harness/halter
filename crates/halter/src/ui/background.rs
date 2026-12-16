//! Asks the terminal for its background colour, so the screen can match a dark or a light one.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::BorrowedFd;
use std::time::Duration;

use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

/// Whether a background is dark or light.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Shade {
    /// Dark, as most terminals start.
    #[default]
    Dark,
    /// Light.
    Light,
}

/// The question for the background colour, then one for the terminal's kind. Nearly every
/// terminal answers the second, and answers in order, so its answer says that no answer about
/// the background is coming.
const QUESTIONS: &[u8] = b"\x1b]11;?\x1b\\\x1b[c";

/// The most bytes read while waiting for the answers. Both fit in well under this.
const MOST_BYTES: usize = 512;

/// Asks the terminal on `output` for its background and reads the answer from `input`, waiting
/// up to `wait` for each piece of it. Returns none when the terminal doesn't say, as one that
/// doesn't know the question, or answers too late, doesn't.
///
/// Keys pressed while the answer is awaited are read with it and lost, so this runs once, as
/// the screen opens. Fails only when the terminal can't be written to or read from.
pub(crate) fn ask(
    input: BorrowedFd,
    output: &mut impl Write,
    wait: Duration,
) -> io::Result<Option<Shade>> {
    output.write_all(QUESTIONS)?;
    output.flush()?;
    // A copy of the descriptor is read without a buffer, so nothing past the answers is taken
    // from the terminal library that reads keys afterwards.
    let mut terminal = File::from(input.try_clone_to_owned()?);
    let mut heard = Vec::new();
    while !kind_answered(&heard) && heard.len() < MOST_BYTES {
        let mut ready = [PollFd::new(input, PollFlags::POLLIN)];
        let timeout = PollTimeout::try_from(wait).unwrap_or(PollTimeout::MAX);
        match poll(&mut ready, timeout) {
            Ok(0) => break,
            Ok(_) => {}
            Err(Errno::EINTR) => continue,
            Err(error) => return Err(error.into()),
        }
        // One byte at a time, so a key typed just after the answers is left for the library.
        let mut piece = [0; 1];
        let read = terminal.read(&mut piece)?;
        if read == 0 {
            break;
        }
        heard.extend_from_slice(&piece[..read]);
    }
    Ok(shade_in(&heard))
}

/// Whether `heard` holds the answer about the terminal's kind: ESC [ ? then digits and
/// semicolons, then c.
fn kind_answered(heard: &[u8]) -> bool {
    heard.windows(3).enumerate().any(|(at, start)| {
        start == b"\x1b[?"
            && heard[at + 3..]
                .iter()
                .find(|byte| !(byte.is_ascii_digit() || **byte == b';'))
                == Some(&b'c')
    })
}

/// The shade of the background colour in `heard`, written as `ESC ] 11 ; rgb:R/G/B` with one
/// to four hex digits for each of red, green and blue.
fn shade_in(heard: &[u8]) -> Option<Shade> {
    let start = heard
        .windows(9)
        .position(|window| window == b"\x1b]11;rgb:")?
        + 9;
    let rest = &heard[start..];
    let end = rest
        .iter()
        .position(|byte| *byte == 0x1b || *byte == 0x07)?;
    let colour = std::str::from_utf8(&rest[..end]).ok()?;
    let mut parts = colour.split('/').map(share);
    let (red, green, blue) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    // Relative luminance of the colour as written, with green counted most, as the eye does.
    let luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    Some(if luminance < 0.5 {
        Shade::Dark
    } else {
        Shade::Light
    })
}

/// One part of the colour, from 0 for none to 1 for all of it.
fn share(digits: &str) -> Option<f64> {
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    let value = u16::from_str_radix(digits, 16).ok()?;
    let most = (1_u32 << (4 * digits.len())) - 1;
    Some(f64::from(value) / f64::from(most))
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;

    use nix::pty::openpty;
    use nix::sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr};

    use super::*;

    #[test]
    fn a_dark_and_a_light_background_are_told_apart() {
        assert_eq!(
            shade_in(b"\x1b]11;rgb:1414/1818/1b1b\x1b\\\x1b[?62;22c"),
            Some(Shade::Dark)
        );
        assert_eq!(
            shade_in(b"\x1b]11;rgb:f3f3/f5f5/f2f2\x07\x1b[?1;2c"),
            Some(Shade::Light)
        );
        assert_eq!(shade_in(b"\x1b]11;rgb:ff/ff/ff\x07"), Some(Shade::Light));
        // Mid grey with little green reads as dark, as it does to the eye.
        assert_eq!(shade_in(b"\x1b]11;rgb:ff/40/ff\x07"), Some(Shade::Dark));
        // Green alone falls just short, and the blue takes it over.
        assert_eq!(shade_in(b"\x1b]11;rgb:00/a1/ff\x07"), Some(Shade::Light));
        assert_eq!(shade_in(b"\x1b]11;rgb:00/a1/00\x07"), Some(Shade::Dark));
    }

    #[test]
    fn an_answer_that_is_missing_or_malformed_says_nothing() {
        assert_eq!(shade_in(b"\x1b[?62;22c"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:ffff/ffff\x07"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:ffff/ffff/ffff/ffff\x07"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:fffff/0/0\x07"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:0000f/0/0\x07"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:/0/0\x07"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:ff/ff/ff"), None);
        assert_eq!(shade_in(b"\x1b]11;rgb:zz/ff/ff\x07"), None);
    }

    #[test]
    fn each_part_is_scaled_by_its_number_of_digits() {
        for all in ["f", "ff", "fff", "ffff"] {
            assert_eq!(share(all), Some(1.0));
        }
        assert_eq!(share("0"), Some(0.0));
        assert_eq!(share("80"), Some(128.0 / 255.0));
    }

    #[test]
    fn the_kinds_answer_ends_the_wait_and_nothing_else_does() {
        assert!(kind_answered(b"\x1b]11;rgb:0/0/0\x07\x1b[?62;22c"));
        assert!(kind_answered(b"\x1b[?6c"));
        assert!(!kind_answered(b"\x1b[?62;22"));
        assert!(!kind_answered(b"\x1b[?62;22x"));
        assert!(!kind_answered(b"\x1b]11;rgb:0/0/0\x07"));
        // A key typed meanwhile is not an answer.
        assert!(!kind_answered(b"x;1c"));
        assert!(!kind_answered(b"\x1b[1c"));
    }

    #[test]
    fn the_terminals_answer_is_read_from_a_raw_terminal() {
        let pty = openpty(None, None).unwrap();
        let mut settings = tcgetattr(&pty.slave).unwrap();
        cfmakeraw(&mut settings);
        tcsetattr(&pty.slave, SetArg::TCSANOW, &settings).unwrap();
        let mut terminal = File::from(pty.master);
        terminal
            .write_all(b"\x1b]11;rgb:f3f3/f5f5/f2f2\x1b\\\x1b[?62;22c")
            .unwrap();
        let mut asked = Vec::new();

        // The answer ends the wait, so the long limit is never reached.
        let shade = ask(pty.slave.as_fd(), &mut asked, Duration::from_secs(60)).unwrap();

        assert_eq!(shade, Some(Shade::Light));
        assert_eq!(asked, QUESTIONS);
    }

    #[test]
    fn a_terminal_that_stays_silent_gets_no_shade() {
        let pty = openpty(None, None).unwrap();
        let mut asked = Vec::new();

        let shade = ask(pty.slave.as_fd(), &mut asked, Duration::ZERO).unwrap();

        assert_eq!(shade, None);
    }
}
