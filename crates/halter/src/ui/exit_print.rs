//! What Halter prints into the normal terminal once the screen has closed: the conversation as
//! it was on screen, then the session's totals and the command that carries it on.

use std::fmt::Write as _;

use halter_core::event::Totals;
use halter_core::model::Usage;
use jiff::Timestamp;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::ui::ansi_text::ansi_text;
use crate::ui::item_lines::{ItemLook, MARGIN, dollars, duration, token_count};
use crate::ui::layout::{Layout, Spacing};
use crate::ui::short_id::short_id;
use crate::ui::state::{Activity, State};
use crate::ui::theme::Theme;

/// What the exit print needs to know about the session beyond what the screen showed.
pub(crate) struct Session<'a> {
    /// The session's id.
    pub(crate) id: &'a str,
    /// The command that carries the session on, ready to paste into a shell.
    pub(crate) resume_command: &'a str,
}

/// The text to print after the screen closed on a session that had at least one prompt, ending
/// in a line break.
///
/// The conversation is drawn as on screen at `width`, with the same folding, colours and fills,
/// but on the terminal's own background and with ordinary text in the terminal's own colour.
/// Escape codes from the model or a command were made harmless when the lines were built, so
/// the text is safe to write to the terminal.
pub(crate) fn exit_print(
    state: &State,
    session: &Session,
    now: Timestamp,
    width: usize,
    theme: &Theme,
) -> String {
    // The conversation is printed as the screen showed it last, with room to read.
    let layout = Layout {
        view: state.view,
        spacing: Spacing::Roomy,
        picture_hint: None,
        page_key: None,
    };
    let look = ItemLook {
        width,
        layout,
        theme: *theme,
    };
    let mut lines = state.items.printed_lines(Activity::Idle, now, &look);
    lines.push(Line::default());
    lines.extend(summary_lines(state, session, theme));
    state.glyphs.text(ansi_text(&lines, theme))
}

/// What the session took in two sentences, then the command that carries it on.
fn summary_lines(state: &State, session: &Session, theme: &Theme) -> Vec<Line<'static>> {
    let indent = || Span::raw(" ".repeat(MARGIN));
    let faint = Style::new().fg(theme.faint);
    let shown_id = short_id(session.id);
    // Every prompt that ended has left the session's totals, and so has one cut off before, so
    // none means nothing was used.
    let totals = state.session_totals.unwrap_or(Totals {
        turns: 0,
        usage: Usage::default(),
        cost_usd: None,
    });
    vec![
        Line::from(vec![
            indent(),
            Span::raw(format!(
                "Session {shown_id} ran for {}, with {} and {}.",
                duration(state.seconds_run()),
                counted(state.prompt_count() as u64, "prompt"),
                counted(u64::from(totals.turns), "turn"),
            )),
        ]),
        Line::from(vec![indent(), Span::styled(tokens_words(&totals), faint)]),
        Line::from(vec![
            indent(),
            Span::styled("To carry on, run  ", faint),
            Span::raw(session.resume_command.to_owned()),
        ]),
    ]
}

/// The tokens a session used and what they cost, such as `It used 48.2K input tokens (96%
/// cached) and 1.2K output tokens, and cost $0.0041.` The cost is left out when it is not known.
fn tokens_words(totals: &Totals) -> String {
    let usage = &totals.usage;
    let tokens_in = usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
    let mut words = format!("It used {} input tokens", token_count(tokens_in));
    // Writing to a String cannot fail, here and below.
    if tokens_in > 0 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a token count is far below 2^52, where a float stops being exact"
        )]
        let share = usage.cache_read_tokens as f64 / tokens_in as f64;
        let _ = write!(words, " ({:.0}% cached)", share * 100.0);
    }
    let output = token_count(usage.output_tokens);
    let _ = write!(words, " and {output} output tokens");
    if let Some(cost) = totals.cost_usd {
        let _ = write!(words, ", and cost {}", dollars(cost));
    }
    words.push('.');
    words
}

/// A count with its noun, such as `1 prompt` or `3 prompts`.
fn counted(count: u64, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{} {noun}s", grouped(count))
    }
}

/// A number with a comma between each group of three digits, such as `48,210`.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::glyphs::Glyphs;
    use crate::ui::layout::{Heading, View};
    use crate::ui::sample::{prompt_ended, prompt_started, session_started, turn_started};
    use crate::ui::theme::DARK;

    fn ended_session() -> State {
        let mut state = State::new();
        for event in [
            session_started(),
            prompt_started(1, "00:00.000", "fix the failing date test"),
            prompt_ended(2, "00:42.000"),
            prompt_started(3, "10:00.000", "now add a test for leap years"),
            prompt_ended(4, "11:20.000"),
        ] {
            state.take_event(event);
        }
        state.session_totals = Some(Totals {
            turns: 6,
            usage: Usage {
                input_tokens: 1_210,
                cache_read_tokens: 46_000,
                cache_write_tokens: 1_000,
                output_tokens: 1_204,
            },
            cost_usd: Some(0.0041),
        });
        state
    }

    fn without_escapes(text: &str) -> String {
        let mut out = String::new();
        let mut in_escape = false;
        for character in text.chars() {
            match (in_escape, character) {
                (false, '\u{1b}') => in_escape = true,
                (false, other) => out.push(other),
                (true, 'm') => in_escape = false,
                (true, _) => {}
            }
        }
        out
    }

    #[test]
    fn the_summary_adds_up_the_whole_session_and_names_the_command_to_carry_on() {
        let print = exit_print(
            &ended_session(),
            &Session {
                id: "0193f2a1-7c4e-7000-8000-00005e551017",
                resume_command: "halter resume 0193f2a1-7c4e-7000-8000-00005e551017 \"...\"",
            },
            Timestamp::UNIX_EPOCH,
            100,
            &DARK,
        );

        let text = without_escapes(&print);
        let last: Vec<&str> = text.lines().rev().take(3).collect();
        assert_eq!(
            last,
            [
                "   To carry on, run  halter resume 0193f2a1-7c4e-7000-8000-00005e551017 \"...\"",
                "   It used 48.2K input tokens (95% cached) and 1.2K output tokens, \
                 and cost $0.0041.",
                "   Session 5e551017 ran for 2m 2s, with 2 prompts and 6 turns.",
            ]
        );
        assert!(print.ends_with('\n'));
    }

    #[test]
    fn a_prompt_still_cut_off_adds_its_time_to_the_summary() {
        let lines: Vec<halter_core::event::Line> = [
            session_started(),
            prompt_started(1, "00:00.000", "fix the dates"),
            turn_started(2, "00:07.000"),
        ]
        .into_iter()
        .map(|event| match event {
            halter_core::session::Event::Recorded(line) => line,
            other => unreachable!("only recorded lines are made here, not {other:?}"),
        })
        .collect();
        let mut state = State::new();
        state.show_earlier(&lines);
        let session = Session {
            id: "0193f2a1",
            resume_command: "halter --resume 0193f2a1",
        };

        let print = exit_print(&state, &session, Timestamp::UNIX_EPOCH, 100, &DARK);

        let text = without_escapes(&print);
        assert!(
            text.contains("ran for 7s, with 1 prompt and 0 turns."),
            "{text}"
        );
    }

    #[test]
    fn the_conversation_comes_first_as_it_was_on_screen() {
        let state = ended_session();

        let session = Session {
            id: "0193f2a1",
            resume_command: "halter resume 0193f2a1 \"...\"",
        };

        let print = exit_print(&state, &session, Timestamp::UNIX_EPOCH, 100, &DARK);

        let look = ItemLook {
            width: 100,
            layout: Layout {
                view: View::default(),
                spacing: Spacing::Roomy,
                picture_hint: None,
                page_key: None,
            },
            theme: DARK,
        };
        let shown = state
            .items
            .printed_lines(Activity::Idle, Timestamp::UNIX_EPOCH, &look);
        let on_screen: Vec<String> = shown
            .iter()
            .map(|line| line.to_string().trim_end().to_owned())
            .collect();
        let printed: Vec<String> = without_escapes(&print)
            .lines()
            .take(on_screen.len())
            .map(|line| line.trim_end().to_owned())
            .collect();
        assert_eq!(printed, on_screen);
        assert!(
            printed
                .iter()
                .any(|line| line.contains("fix the failing date test"))
        );
    }

    #[test]
    fn a_plain_locale_gets_the_print_in_ascii() {
        let mut state = ended_session();
        state.glyphs = Glyphs::Plain;
        let session = Session {
            id: "0193f2a1",
            resume_command: "halter resume 0193f2a1 \"...\"",
        };

        let print = exit_print(&state, &session, Timestamp::UNIX_EPOCH, 100, &DARK);

        assert!(print.is_ascii(), "{print}");
        assert!(print.contains("Session 0193f2a1 ran for "), "{print}");
    }

    #[test]
    fn an_unknown_cost_and_no_tokens_leave_their_words_out() {
        assert_eq!(
            tokens_words(&Totals {
                turns: 0,
                usage: Usage::default(),
                cost_usd: None
            }),
            "It used 0 input tokens and 0 output tokens."
        );
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(48_210), "48,210");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(counted(1, "turn"), "1 turn");
        assert_eq!(counted(1_000, "turn"), "1,000 turns");
    }

    #[test]
    fn the_print_keeps_the_output_of_a_step_opened_by_itself() {
        let mut state = State::new();
        for event in crate::ui::sample::session_of(2) {
            state.take_event(event);
        }
        let step = state
            .items
            .iter()
            .position(|item| matches!(item, crate::ui::state::Item::Command { .. }))
            .unwrap();
        let session = Session {
            id: "0193f2a1",
            resume_command: "halter resume 0193f2a1",
        };
        let print = |state: &State| {
            without_escapes(&exit_print(
                state,
                &session,
                Timestamp::UNIX_EPOCH,
                100,
                &DARK,
            ))
        };
        assert!(!print(&state).contains("test month_04"));
        state.items.turn(Heading::Part(1), state.view);
        state.items.turn(Heading::Step(step), state.view);
        assert_eq!(print(&state).matches("test month_04").count(), 1);
    }

    #[test]
    fn the_print_follows_the_view_the_screen_showed_last() {
        let mut state = State::new();
        for event in crate::ui::sample::session_of(2) {
            state.take_event(event);
        }
        let session = Session {
            id: "0193f2a1-0000-7000-8000-00005e551017",
            resume_command: "halter resume 0193f2a1 \"...\"",
        };
        let print = |state: &State| {
            without_escapes(&exit_print(
                state,
                &session,
                Timestamp::UNIX_EPOCH,
                100,
                &DARK,
            ))
        };
        let summary = print(&state);
        state.view = View::Full;
        let full = print(&state);

        assert!(!summary.contains("test month_04"), "{summary}");
        assert!(full.contains("test month_04"), "{full}");
    }
}
