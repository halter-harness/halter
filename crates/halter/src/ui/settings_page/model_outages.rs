//! The settings page's choice of how long a session waits for a model that can't be reached.

use halter_core::duration_words::duration;
use halter_core::policy::{Policy, PolicyChange};

use super::{InForce, OnReturn, Row, Sheet, marked_as_current};

/// The waits offered, in minutes.
const MINUTES_OFFERED: [u32; 5] = [0, 15, 60, 180, 480];

/// The row that opens the choices.
pub(super) fn settings_row(policy: &Policy, in_force: &InForce) -> Row {
    let (here, new) = (in_force.wait_for_model.minutes, policy.wait_for_model());
    let later = match new {
        same if same == here => String::new(),
        0 => ". New sessions don't wait.".to_owned(),
        other => format!(". New sessions wait {}.", words(other)),
    };
    Row {
        name: "Model outages".to_owned(),
        value: match here {
            0 => format!("Don't wait{later}"),
            here => format!("Wait {}{later}", words(here)),
        },
        about: vec![
            "How long a prompt waits for a model that is down, overloaded or out of reach before \
             it ends. The wait counts against the prompt's time limit, and Esc stops it."
                .to_owned(),
        ],
        does: "choose how long to wait".to_owned(),
        then: OnReturn::Open(Sheet::WaitForModel),
        more: Vec::new(),
        removes: None,
    }
}

/// The choices, with the `current` one among them.
pub(super) fn choices(current: u32) -> Vec<Row> {
    let mut offered = MINUTES_OFFERED.to_vec();
    if !offered.contains(&current) {
        offered.push(current);
        offered.sort_unstable();
    }
    let row = |minutes: u32| {
        let (name, about, does) = match minutes {
            0 => (
                "Don't wait".to_owned(),
                "The prompt ends after five failed tries, which take about 15 seconds.".to_owned(),
                "end the prompt at once".to_owned(),
            ),
            _ => (
                words(minutes),
                format!(
                    "Halter tries again for up to {}, with waits that grow to 5 minutes. After \
                     that the prompt ends, and your next one carries on from there.",
                    words(minutes)
                ),
                format!("wait up to {}", words(minutes)),
            ),
        };
        Row {
            name,
            value: minutes.to_string(),
            about: vec![about],
            does,
            then: if minutes == current {
                OnReturn::Stay
            } else {
                OnReturn::Change(PolicyChange::WaitForModel(minutes))
            },
            more: Vec::new(),
            removes: None,
        }
    };
    offered
        .into_iter()
        .map(row)
        .map(marked_as_current)
        .collect()
}

fn words(minutes: u32) -> String {
    duration(u64::from(minutes) * 60)
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, SettingsPage, WaitForModel, saved};
    use super::*;

    fn row(minutes: &str, here: u32) -> String {
        let policy = file(minutes).policy.unwrap();
        let in_force = InForce {
            wait_for_model: WaitForModel {
                minutes: here,
                is_a_flag: false,
            },
            ..in_force()
        };
        settings_row(&policy, &in_force).value
    }

    #[test]
    fn the_row_says_what_holds_here_and_in_new_sessions() {
        for (minutes, here, said) in [
            ("", 60, "Wait 1h"),
            ("", 0, "Don't wait. New sessions wait 1h."),
            (
                "wait_for_model_minutes = 15\n",
                60,
                "Wait 1h. New sessions wait 15m.",
            ),
            (
                "wait_for_model_minutes = 0\n",
                60,
                "Wait 1h. New sessions don't wait.",
            ),
            ("wait_for_model_minutes = 0\n", 0, "Don't wait"),
        ] {
            assert_eq!(row(minutes, here), said);
        }
    }

    #[test]
    fn the_first_choice_is_no_wait_at_all() {
        let first = &choices(60)[0];
        assert_eq!(first.name, "Don't wait");
        assert_eq!(first.does, "end the prompt at once");
    }

    #[test]
    fn another_wait_is_chosen_from_the_list_and_ones_own_is_on_it() {
        let own = file("wait_for_model_minutes = 45\n");
        let mut page = SettingsPage::new(own, in_force());
        while !text(&page).contains("How long a prompt waits for a model") {
            assert_eq!(press(&mut page, KeyCode::Down), Asked::Nothing);
        }
        assert_eq!(press(&mut page, KeyCode::Enter), Asked::Nothing);
        let shown = text(&page);
        assert!(shown.contains("How long to wait for a model"), "{shown}");
        assert!(shown.contains("45m"), "{shown}");

        let up = press_all(&mut page, &[KeyCode::Up; 6]);
        assert_eq!(up, Asked::Nothing);
        let asked = press(&mut page, KeyCode::Enter);
        assert!(matches!(
            asked,
            Asked::Change(_, PolicyChange::WaitForModel(0))
        ));
    }

    #[test]
    fn a_flag_wins_over_what_was_saved() {
        let policy = file("wait_for_model_minutes = 15\n").policy.unwrap();
        let change = PolicyChange::WaitForModel(15);
        let flag = InForce {
            wait_for_model: WaitForModel {
                minutes: 15,
                is_a_flag: true,
            },
            ..in_force()
        };
        assert!(saved(&change, &policy, &flag).contains("--wait-for-model-minutes"));
        assert!(!saved(&change, &policy, &in_force()).contains("--wait"));
    }
}
