//! The settings page's rows for the advisor, a stronger model that the session's model can ask.

use halter_core::advisor::ASK_ADVISOR;
use halter_core::policy::{Policy, PolicyChange};
use halter_core::profile::ModelSettings;
use halter_core::tool_word::ToolWord;

use super::tool_switch::ToolSwitch;
use super::{InForce, OnReturn, Row};
use crate::additions::Addition;
use crate::ui::item_lines::plain;

/// Why a session that runs without the sandbox is given no advisor.
const WHY_NOT_HERE: &str = "This session runs without Halter's sandbox, so it can be given no more \
                            tools. New sessions get it.";

/// The advisor's rows: its switch and its model, which `model` is as far as its profile can be read.
/// While the policy file names no advisor, one row leads to the choice of a model.
pub(super) fn settings_rows(
    policy: &Policy,
    model: Option<&Result<ModelSettings, String>>,
    in_force: &InForce,
) -> Vec<Row> {
    let switch = advisor(policy, in_force);
    let word = in_force.tools.get(ASK_ADVISOR);
    let is_on_here = word.is_some_and(|word| *word != ToolWord::Off);
    match &policy.advisor {
        Some(named) => {
            let profile = named.profile.display().to_string();
            let model = model_row(&profile, model, &switch, in_force);
            vec![switch.settings_row(policy, in_force), model]
        }
        None if is_on_here => vec![switch.settings_row(policy, in_force)],
        None => vec![Row {
            name: switch.row.to_owned(),
            value: "Off".to_owned(),
            about: vec![switch.about.clone(), what_a_pick_does(&switch, in_force)],
            does: "choose the advisor's model".to_owned(),
            then: OnReturn::PickAdvisor,
            more: Vec::new(),
            removes: None,
        }],
    }
}

/// The row of the advisor's model, which the file `profile` holds.
fn model_row(
    profile: &str,
    model: Option<&Result<ModelSettings, String>>,
    switch: &ToolSwitch,
    in_force: &InForce,
) -> Row {
    let (value, about) = match model {
        Some(Ok(model)) => {
            let effort = model.effort.map(|effort| format!(", {}", effort.name()));
            let id = plain(&model.id);
            (
                format!("{id}{}", effort.unwrap_or_default()),
                format!("Set in {profile}."),
            )
        }
        Some(Err(why)) => (
            "Can't be read".to_owned(),
            format!("Halter can't read {profile}: {why}."),
        ),
        None => ("Missing".to_owned(), format!("There is no file {profile}.")),
    };
    Row {
        name: "Advisor model".to_owned(),
        value,
        about: vec![about, what_a_pick_does(switch, in_force)],
        does: "choose the advisor's model".to_owned(),
        then: OnReturn::PickAdvisor,
        more: Vec::new(),
        removes: None,
    }
}

/// What the choice of a model does in the open session, and what it costs.
fn what_a_pick_does(switch: &ToolSwitch, in_force: &InForce) -> String {
    let effect = if in_force.can_ask_the_advisor() {
        "This session asks the new model from the next prompt on. That costs nothing, since the \
         tool in the prompt stays as it is."
            .to_owned()
    } else {
        switch.effect(true, in_force)
    };
    format!("Choosing a model turns the advisor on. {effect}")
}

/// What the page says once the model `id` is the advisor's, and the open session goes by `in_force`.
pub(crate) fn advisor_named(id: &str, in_force: &InForce) -> String {
    let id = plain(id);
    if in_force.is_getting(&Addition::Advisor) {
        format!("{id} is the advisor now, in new sessions and in this one from the next prompt on.")
    } else {
        format!("{id} is the advisor now. {WHY_NOT_HERE}")
    }
}

/// The switch, for the advisor that `policy` names.
pub(super) fn advisor(policy: &Policy, in_force: &InForce) -> ToolSwitch {
    let only_local = policy.only_local.is_on() || in_force.only_local.is_on();
    ToolSwitch {
        tool: ASK_ADVISOR,
        addition: Addition::Advisor,
        row: "Advisor",
        brings: "questions to the advisor",
        lets: "ask the advisor",
        about: "Lets the model ask a stronger one for advice, three times a prompt at most. The \
                advisor's provider gets your messages, what ran and a diff of what changed."
            .to_owned(),
        needs_sandbox: false,
        in_file: policy.advisor.as_ref().is_some_and(|it| it.enabled),
        cannot_be_on: (only_local && in_force.can_ask_the_advisor())
            .then_some("Local only is on, and only a new session looks at where the advisor runs"),
        why_not_here: (!in_force.can_be_given_tools() && !in_force.can_ask_the_advisor())
            .then_some(WHY_NOT_HERE),
        change: PolicyChange::Advisor,
    }
}

#[cfg(test)]
mod tests {
    use halter_core::model::Effort;
    use halter_core::policy::OnlyLocal;
    use halter_core::sandbox_setting::SandboxSetting;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{choose_row, file, in_force, press, text};
    use super::super::{Asked, PolicyFile, SettingsPage, own_tool_switched_here, words_for_a_tool};
    use super::*;

    const ON: &str = "[advisor]\nprofile = \"/srv/advisor.toml\"\n";

    const OFF: &str = "[advisor]\nprofile = \"/srv/advisor.toml\"\nenabled = false\n";

    /// What the page shows of the row for a policy file with `written`, and what Return asks for.
    fn row(written: &str, session: InForce) -> (String, Asked) {
        row_named("Advisor", file(written), session)
    }

    fn row_named(name: &str, file: PolicyFile, session: InForce) -> (String, Asked) {
        let mut page = SettingsPage::new(file, session);
        choose_row(&mut page, name);
        let shown = text(&page);
        let shown: Vec<&str> = shown.split_whitespace().collect();
        (shown.join(" "), press(&mut page, KeyCode::Enter))
    }

    fn outside() -> InForce {
        InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        }
    }

    #[test]
    fn with_no_advisor_named_return_leads_to_the_models() {
        for (session, says) in [
            (in_force(), "This session gets it from the next prompt on"),
            (outside(), "can be given no more tools"),
        ] {
            let (shown, asked) = row("", session);
            assert!(shown.contains("Advisor Off Lets the model"), "{shown}");
            assert!(shown.contains("turns the advisor on."), "{shown}");
            assert!(shown.contains(says), "{shown}");
            assert!(!shown.contains("Advisor model"), "{shown}");
            assert_eq!(asked, Asked::PickAdvisor);
        }
        // One that the policy file no longer names can still be turned off here.
        let (_, asked) = row("", started_with_it());
        let off = PolicyChange::Advisor(false);
        assert!(
            matches!(&asked, Asked::SwitchHere(change) if *change == off),
            "{asked:?}"
        );
    }

    #[test]
    fn the_advisors_model_has_a_row_that_leads_to_another() {
        let mut profile = crate::model_choices::new_profile();
        profile.model.id = "example-advisor".to_owned();
        profile.model.effort = Some(Effort::High);
        for (model, value, says) in [
            (
                Some(Ok(profile.model)),
                "example-advisor, high",
                "Set in /srv/advisor.toml.",
            ),
            (
                Some(Err("it is made up".to_owned())),
                "Can't be read",
                "Halter can't read /srv/advisor.toml: it is made up.",
            ),
            (None, "Missing", "There is no file /srv/advisor.toml."),
        ] {
            let named = PolicyFile {
                advisor: model,
                ..file(ON)
            };
            let (shown, asked) = row_named("Advisor model", named, started_with_it());
            assert!(
                shown.contains(&format!("Advisor model {value} ")),
                "{shown}"
            );
            assert!(shown.contains(says), "{shown}");
            assert!(shown.contains("That costs nothing"), "{shown}");
            assert_eq!(asked, Asked::PickAdvisor);
        }
    }

    #[test]
    fn a_switch_in_the_session_alone_says_what_it_did() {
        let said = own_tool_switched_here(&PolicyChange::Advisor(false), &started_with_it());
        let off = "Questions to the advisor are off in this session now.";
        assert_eq!(said.as_deref(), Some(off));
        let no_tool = PolicyChange::Checkpoints(false);
        assert_eq!(own_tool_switched_here(&no_tool, &in_force()), None);
    }

    #[test]
    fn the_page_says_where_the_picked_model_is_the_advisor() {
        let getting = InForce {
            joining: [Addition::Advisor].into(),
            ..in_force()
        };
        assert_eq!(
            advisor_named("example-advisor", &getting),
            "example-advisor is the advisor now, in new sessions and in this one from the next \
             prompt on."
        );
        let elsewhere = advisor_named("example-advisor", &outside());
        assert!(elsewhere.contains("New sessions get it."), "{elsewhere}");
    }

    fn started_with_it() -> InForce {
        InForce {
            tools: words_for_a_tool(ASK_ADVISOR, true),
            ..in_force()
        }
    }

    #[test]
    fn the_row_names_the_advisor_and_switches_it() {
        for (written, session, value, says, on) in [
            (OFF, in_force(), "Off", "from the next prompt on", true),
            (OFF, outside(), "Off", "can be given no more tools", true),
            (ON, started_with_it(), "On", "refuses every call", false),
        ] {
            let (shown, asked) = row(written, session);
            assert!(
                shown.contains(&format!("Advisor {value} Advisor model")),
                "{shown}"
            );
            assert!(shown.contains(says), "{shown}");
            assert!(
                matches!(&asked, Asked::Change(_, change) if *change == PolicyChange::Advisor(on)),
                "{asked:?}"
            );
        }
    }

    #[test]
    fn a_session_that_waits_for_another_advisor_turns_it_on_only_once_it_is_there() {
        let waits = |on, joins: bool| InForce {
            tools: words_for_a_tool(ASK_ADVISOR, on),
            joining: joins.then_some(Addition::Advisor).into_iter().collect(),
            outdated: [Addition::Advisor].into(),
            ..in_force()
        };
        for (written, session, value, says, turns_on) in [
            (ON, waits(true, true), "On", "refuses every call", false),
            (
                ON,
                waits(false, true),
                "On from the next prompt",
                "refuses every call",
                false,
            ),
            (
                OFF,
                waits(false, false),
                "Off",
                "from the next prompt on",
                true,
            ),
        ] {
            let (shown, asked) = row(written, session);
            let value = format!("Advisor {value} Advisor model");
            assert!(shown.contains(&value), "{shown}");
            assert!(shown.contains(says), "{shown}");
            let change = PolicyChange::Advisor(turns_on);
            assert!(
                matches!(&asked, Asked::Change(_, asked) if *asked == change),
                "{asked:?}"
            );
        }
        let switch = advisor(&Policy::default(), &waits(false, false));
        for said in [
            switch.saved(true, &waits(false, false)),
            switch.switched_here(true, &waits(false, false)),
        ] {
            assert!(said.contains("from the next prompt on"), "{said}");
        }
        let said = switch.switched_here(false, &waits(false, false));
        assert_eq!(
            said,
            "Questions to the advisor are off in this session now."
        );
    }

    #[test]
    fn new_sessions_without_a_sandbox_can_have_an_advisor() {
        let written = format!("sandbox = \"outside\"\n{ON}");
        let (shown, _) = row(&written, started_with_it());
        assert!(!shown.contains("New sessions can't use it"), "{shown}");
    }

    #[test]
    fn an_advisor_that_may_run_elsewhere_cannot_be_turned_on_here() {
        let session = InForce {
            only_local: OnlyLocal {
                by_user: true,
                ..OnlyLocal::default()
            },
            tools: words_for_a_tool(ASK_ADVISOR, false),
            ..in_force()
        };
        let (shown, asked) = row(ON, session);
        assert!(shown.contains("only a new session looks at where the advisor runs"));
        assert_eq!(asked, Asked::Nothing);
        let (_, asked) = row(&format!("[rules]\nlocal_only = true\n{OFF}"), in_force());
        assert!(
            matches!(&asked, Asked::Change(_, PolicyChange::Advisor(true))),
            "{asked:?}"
        );

        let only_local = InForce {
            only_local: OnlyLocal {
                by_user: true,
                ..OnlyLocal::default()
            },
            ..started_with_it()
        };
        let (_, asked) = row(ON, only_local);
        assert!(
            matches!(&asked, Asked::Change(_, PolicyChange::Advisor(false))),
            "{asked:?}"
        );
    }

    #[test]
    fn the_page_says_where_the_model_can_ask_it_now() {
        let there = started_with_it();
        let switch = advisor(&Policy::default(), &there);
        let saved = switch.saved(true, &there);
        assert!(saved.contains("can ask the advisor in this session and in new ones"));
        assert_eq!(
            switch.switched_here(false, &there),
            "Questions to the advisor are off in this session now."
        );
    }
}
