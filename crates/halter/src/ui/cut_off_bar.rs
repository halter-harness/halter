//! The bar the screen shows in place of the writing area while a prompt that was cut off waits
//! for the user to say what happens to it.

use halter_core::approval::Question;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;

use crate::ui::gate_question::{SETTLE, SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::item_lines::{display_width, plain};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::state::seconds_between;
use crate::ui::step_lines::cut;

/// A prompt that was cut off, and what it was doing then.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CutOffPrompt {
    /// The prompt's number in the session.
    pub(crate) number: u32,
    /// When the last line before the cut was written, the nearest the record gets to the cut.
    pub(crate) last_line: Timestamp,
    /// What it was in the middle of, if anything.
    pub(crate) doing: Option<Doing>,
    /// The gate's question it was waiting on, with its call, which is asked again once the
    /// prompt is carried on.
    pub(crate) question: Option<(String, Question)>,
    /// Whether the session is open and takes the user's choice.
    pub(crate) open: bool,
    /// Since when the bar has been in sight with the session open and no text typed at it.
    pub(crate) shown_at: Option<Timestamp>,
    /// Whether the last key was the one that ends the prompt, which ends it when pressed again
    /// after a moment.
    pub(crate) stop_armed: bool,
}

/// What a prompt was in the middle of when it was cut off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doing {
    /// Running this command.
    Command(String),
    /// Editing the file at this path.
    Edit(String),
    /// Waiting for the model to reply.
    ModelCall,
    /// Waiting for the user's answer about this command.
    Question(String),
}

impl CutOffPrompt {
    /// Notes that the bar is drawn at `now`, from which its keys start to settle.
    pub(crate) fn drawn_at(&mut self, now: Timestamp) {
        if self.open {
            self.shown_at.get_or_insert(now);
        }
    }

    /// Whether the key `code` pressed at `now` counts: once the bar has been on the screen a
    /// moment, and for the send key longer, since that key also opens a session.
    pub(crate) fn takes_key_at(&self, code: KeyCode, now: Timestamp) -> bool {
        let wait = if code == KeyCode::Enter {
            SETTLE_AFTER_THE_SAME_KEY
        } else {
            SETTLE
        };
        settled(self.shown_at, wait, now)
    }

    /// What was cut off, when and during what, as a sentence at `now` cut to `width` columns.
    pub(crate) fn said(&self, now: Timestamp, width: usize) -> String {
        let start = format!(
            "Prompt {} was cut off {}",
            self.number,
            time_ago(self.last_line, now)
        );
        // A long command or path is cut on its own, so what stands after it still shows.
        let around = |before: &str, name: &str, after: &str| {
            let room = width.saturating_sub(display_width(&format!("{start}{before}{after}")));
            let name = cut(&one_line(name), room);
            format!("{start}{before}{name}{after}")
        };
        let said = match &self.doing {
            None => format!("{start}."),
            Some(Doing::ModelCall) => format!("{start}, while it waited for the model."),
            Some(Doing::Command(command)) => around(", while `", command, "` was running."),
            Some(Doing::Edit(path)) => around(", while it was editing ", path, "."),
            Some(Doing::Question(command)) => {
                around(", while `", command, "` waited for your answer.")
            }
        };
        cut(&said, width)
    }

    /// The keys that say what happens to the prompt.
    pub(crate) fn keys(&self, names: &KeyNames) -> [KeyHint; 3] {
        [
            KeyHint::new(names.send, "carry on from here"),
            if self.stop_armed {
                KeyHint::new("s", "again to end this prompt")
            } else {
                KeyHint::new("s", "end this prompt and keep its changes")
            },
            KeyHint::new("r", "rewind to an earlier prompt"),
        ]
    }

    /// The same keys in fewer words, for a window that has one row for them.
    pub(crate) fn short_keys(&self, names: &KeyNames) -> [KeyHint; 3] {
        [
            KeyHint::new(names.send, "carry on"),
            KeyHint::new(
                "s",
                if self.stop_armed {
                    "again to end it"
                } else {
                    "end it"
                },
            ),
            KeyHint::new("r", "rewind"),
        ]
    }
}

/// The first line of `text`, made safe to draw, with a mark when more lines follow.
fn one_line(text: &str) -> String {
    let text = plain(text.trim());
    match text.split_once('\n') {
        Some((first, _)) => format!("{first} …"),
        None => text,
    }
}

/// How long before `now` the time `then` was, in its largest whole unit, such as `12 minutes
/// ago`.
pub(crate) fn time_ago(then: Timestamp, now: Timestamp) -> String {
    let minutes = seconds_between(then, now) / 60;
    let (count, unit) = match minutes {
        0 => return "just now".to_owned(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{ending} ago")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::key_names::MAC;

    fn at(time: &str) -> Timestamp {
        time.parse().expect("the made-up time is a time")
    }

    fn cut_off(doing: Option<Doing>) -> CutOffPrompt {
        CutOffPrompt {
            number: 4,
            last_line: at("2026-12-22T14:02:00Z"),
            doing,
            question: None,
            open: true,
            shown_at: None,
            stop_armed: false,
        }
    }

    #[test]
    fn the_bar_asks_for_the_stop_key_a_second_time() {
        let mut bar = cut_off(None);
        bar.stop_armed = true;
        let asks = |hint: &KeyHint| hint.key == "s" && hint.does.starts_with("again to end");
        assert!(bar.keys(&MAC).iter().any(asks));
        assert!(bar.short_keys(&MAC).iter().any(asks));

        bar.stop_armed = false;
        assert!(!bar.keys(&MAC).iter().any(asks));
        assert!(!bar.short_keys(&MAC).iter().any(asks));
    }

    #[test]
    fn the_bar_says_which_prompt_was_cut_off_when_and_during_what() {
        let now = at("2026-12-22T14:14:30Z");
        for (doing, said) in [
            (None, "."),
            (
                Some(Doing::Command("npm test".to_owned())),
                ", while `npm test` was running.",
            ),
            (
                Some(Doing::Command("\ncd web\nnpm test\n".to_owned())),
                ", while `cd web …` was running.",
            ),
            (
                Some(Doing::Edit("src/a\u{1b}.py".to_owned())),
                ", while it was editing src/a\\u{1b}.py.",
            ),
            (Some(Doing::ModelCall), ", while it waited for the model."),
            (
                Some(Doing::Question("npm publish".to_owned())),
                ", while `npm publish` waited for your answer.",
            ),
        ] {
            assert_eq!(
                cut_off(doing).said(now, 90),
                format!("Prompt 4 was cut off 12 minutes ago{said}")
            );
        }
    }

    #[test]
    fn a_long_command_is_cut_to_the_bars_width() {
        let now = at("2026-12-22T14:14:00Z");
        let long = || "x".repeat(200);
        for (doing, ending) in [
            (Doing::Command(long()), "x…` was running."),
            (Doing::Question(long()), "x…` waited for your answer."),
            (Doing::Edit(long()), "x…."),
        ] {
            let said = cut_off(Some(doing)).said(now, 80);
            assert_eq!(said.chars().count(), 80, "{said}");
            assert!(said.ends_with(ending), "{said}");
        }
    }

    #[test]
    fn the_time_since_is_told_in_its_largest_whole_unit() {
        let then = at("2026-12-22T14:00:00Z");
        for (now, words) in [
            ("2026-12-22T13:59:00Z", "just now"),
            ("2026-12-22T14:00:59Z", "just now"),
            ("2026-12-22T14:01:00Z", "1 minute ago"),
            ("2026-12-22T14:59:59Z", "59 minutes ago"),
            ("2026-12-22T15:00:00Z", "1 hour ago"),
            ("2026-12-23T13:59:59Z", "23 hours ago"),
            ("2026-12-23T14:00:00Z", "1 day ago"),
            ("2026-12-25T14:00:00Z", "3 days ago"),
        ] {
            assert_eq!(time_ago(then, at(now)), words, "{now}");
        }
    }

    #[test]
    fn keys_count_a_moment_after_the_bar_shows_with_the_session_open() {
        let mut bar = cut_off(None);
        bar.open = false;
        bar.drawn_at(at("2026-12-22T14:14:00Z"));
        assert!(!bar.takes_key_at(KeyCode::Char('s'), at("2026-12-22T14:20:00Z")));

        bar.open = true;
        bar.drawn_at(at("2026-12-22T14:20:00Z"));
        bar.drawn_at(at("2026-12-22T14:20:01Z"));
        assert!(!bar.takes_key_at(KeyCode::Char('s'), at("2026-12-22T14:20:00.499Z")));
        assert!(bar.takes_key_at(KeyCode::Char('s'), at("2026-12-22T14:20:00.500Z")));
        assert!(!bar.takes_key_at(KeyCode::Enter, at("2026-12-22T14:20:00.999Z")));
        assert!(bar.takes_key_at(KeyCode::Enter, at("2026-12-22T14:20:01Z")));
    }
}
