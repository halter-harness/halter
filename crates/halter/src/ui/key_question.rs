//! The question about the first use of a credential in a session.

use std::collections::BTreeMap;

use halter_core::unseen_characters::with_unseen_written_out;

use crate::ui::gate_question::{Asking, GateQuestion};

/// How far a yes goes, and what comes after it.
const WHAT_A_YES_DOES: &str = "A yes holds for this session. What each command does with it is still \
    checked, this one too.";

/// What a command holds whose key goes to its servers only, and what else a yes opens.
const WHAT_A_COMMAND_HOLDS: &str = "The command gets a stand-in, and Halter puts the key in on the way \
    to its server. That server opens for commands that get the key. ";

/// What it means that a command gets the key itself.
const WHAT_THE_KEY_ITSELF_MEANS: &str =
    "Every program that the command starts can read the key and send it on. ";

/// The answer that gives commands the credential.
pub(crate) const LET_COMMANDS_HAVE_IT: &str = "let commands use it for this session";

/// The answer that does not.
pub(crate) const KEEP_IT_FROM_THEM: &str = "keep it from them";

/// The question about the credentials `names`, which `command` of `call_id` is the first to need. Each
/// goes to its `servers` only, or to the command itself when it has none.
pub(crate) fn key_question(
    call_id: &str,
    names: &[String],
    servers: &BTreeMap<String, Vec<String>>,
    command: &str,
) -> GateQuestion {
    let (held_back, given): (Vec<_>, Vec<_>) =
        names.iter().partition(|name| servers.contains_key(*name));
    let mut asks: Vec<String> = held_back
        .iter()
        .map(|name| format!("May {} receive {name}?", servers[*name].join(" and ")))
        .collect();
    asks.extend(
        given
            .iter()
            .map(|name| format!("May commands have {name} itself?")),
    );
    let holds = if held_back.is_empty() {
        ""
    } else {
        WHAT_A_COMMAND_HOLDS
    };
    let hands_over = if given.is_empty() {
        ""
    } else {
        WHAT_THE_KEY_ITSELF_MEANS
    };
    let command = with_unseen_written_out(command);
    GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::Keys,
        first_line: "This command is the first to need one of your keys:".to_owned(),
        short: names.join(", "),
        command,
        hanging: 0,
        finding: asks.join(" "),
        reach: format!("{holds}{hands_over}{WHAT_A_YES_DOES}"),
        script_files: Vec::new(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    }
}

#[cfg(test)]
mod tests {
    use halter_core::approval::Question;

    use super::*;

    #[test]
    fn it_names_the_keys_and_the_command_and_says_how_far_a_yes_goes() {
        let asked = Question::Keys {
            names: vec!["SHOP_TOKEN".to_owned(), "CI_TOKEN".to_owned()],
            servers: BTreeMap::new(),
        };
        let question = GateQuestion::new("call_1", &asked, "curl \u{202e}x", None, None);
        assert_eq!(question.command, "curl \\u{202e}x");
        assert_eq!(
            question.finding,
            "May commands have SHOP_TOKEN itself? May commands have CI_TOKEN itself?"
        );
        assert_eq!(
            question.answers(),
            (LET_COMMANDS_HAVE_IT, KEEP_IT_FROM_THEM)
        );
        assert!(
            question.reach.contains("still checked"),
            "{}",
            question.reach
        );
        assert!(
            question.reach.contains("can read the key"),
            "{}",
            question.reach
        );
        assert!(!question.reach.contains("stand-in"), "{}", question.reach);
    }

    #[test]
    fn it_names_the_servers_that_would_receive_a_key() {
        let servers = vec!["api.shop.example".to_owned(), "b.example:8443".to_owned()];
        let asked = Question::Keys {
            names: vec!["CI_TOKEN".to_owned(), "SHOP_TOKEN".to_owned()],
            servers: BTreeMap::from([("SHOP_TOKEN".to_owned(), servers)]),
        };
        let question = GateQuestion::new("call_1", &asked, "make", None, None);
        assert_eq!(
            question.finding,
            "May api.shop.example and b.example:8443 receive SHOP_TOKEN? May commands have CI_TOKEN itself?"
        );
        for said in ["gets a stand-in", "A yes holds for this session"] {
            assert!(question.reach.contains(said), "{}", question.reach);
        }
    }
}
