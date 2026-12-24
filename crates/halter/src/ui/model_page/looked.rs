//! The page that says what Halter looked at to find models, and what it found.

use crate::models_here::{FoundServer, Looked};
use crate::ui::columns::Value;
use crate::ui::item_lines::wrap;
use crate::ui::model_page::{Drawn, column};

/// The narrowest room that has the names beside what was found.
const ROOM_FOR_NAMES: usize = 60;

/// How far down the user is on the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Place {
    /// The line at the top of the window.
    pub(super) top: usize,
    /// Whether the last draw had the page's end in sight.
    pub(super) at_the_end: bool,
}

/// The columns that the names on the left take.
const NAMES: usize = 13;

pub(super) fn draw(looked: &Looked, page: &mut Drawn) {
    page.title("What Halter looked at");
    page.sentence(&format!(
        "It looks at the first start and each time you open /model. Nothing it finds leaves {}.",
        looked.machine
    ));
    page.gap(1);
    let groups = [
        ("API keys", keys(looked)),
        ("Model servers", servers(looked)),
    ];
    if page.room() < ROOM_FOR_NAMES {
        for (name, sentences) in groups {
            page.title(name);
            for sentence in &sentences {
                page.sentence(sentence);
            }
            page.gap(1);
        }
        return;
    }
    let room = page.room().saturating_sub(NAMES + 3);
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for (name, sentences) in groups {
        if !rows.is_empty() {
            rows.push(vec![(String::new(), page.theme.text); 2]);
        }
        let mut name = name;
        for (index, sentence) in sentences.iter().enumerate() {
            let colour = if index == 0 {
                page.theme.text
            } else {
                page.theme.quiet
            };
            for line in wrap(sentence, room) {
                rows.push(vec![(name.to_owned(), page.theme.text), (line, colour)]);
                name = "";
            }
        }
    }
    page.table(&[column("Looked at", 0), column("Found", 0)], &rows, None);
}

/// What there is to say of the keys: first what was found, then where Halter looked.
fn keys(looked: &Looked) -> Vec<String> {
    let mut found = Vec::new();
    match &looked.set[..] {
        [] => {}
        [one] => found.push(format!("{one} is set.")),
        names => found.push(format!("{} are set.", listed(names))),
    }
    if !looked.stored.is_empty() {
        found.push(format!(
            "Halter saved a key for {}.",
            listed(&looked.stored)
        ));
    }
    if found.is_empty() {
        found.push("No key.".to_owned());
    }
    vec![
        found.join(" "),
        format!(
            "Halter checked the environment variables of {} providers. It never opens the \
             credential files of other tools.",
            looked.providers
        ),
    ]
}

/// What there is to say of the servers: those that answered, then the ports where none did.
fn servers(looked: &Looked) -> Vec<String> {
    let found: Vec<String> = looked.servers.iter().map(server).collect();
    let silent: Vec<String> = looked.silent.iter().map(u16::to_string).collect();
    let silent: Vec<&str> = silent.iter().map(String::as_str).collect();
    let nothing_on = match &silent[..] {
        [] => None,
        [port] => Some(format!("No server on port {port}.")),
        ports => Some(format!("No server on ports {}.", listed(ports))),
    };
    let found = (!found.is_empty()).then(|| found.join(" "));
    found.into_iter().chain(nothing_on).collect()
}

fn server(server: &FoundServer) -> String {
    let FoundServer {
        program,
        port,
        usable,
        models,
    } = server;
    let who = program.unwrap_or("A program Halter doesn't know");
    let can = match (models, usable) {
        (0, _) => "It has no models.".to_owned(),
        (1, 1) => "Halter can use its model.".to_owned(),
        (1, _) => "Halter can't use its model.".to_owned(),
        _ => format!("Halter can use {usable} of its {models} models."),
    };
    format!("{who} on localhost:{port}. {can}")
}

/// `names` as a sentence lists them.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_says_how_many_of_its_models_halter_can_use() {
        for (usable, models, says) in [
            (0, 0, "It has no models."),
            (1, 1, "Halter can use its model."),
            (0, 1, "Halter can't use its model."),
            (0, 2, "Halter can use 0 of its 2 models."),
        ] {
            let found = FoundServer {
                program: Some("vLLM"),
                port: 8000,
                usable,
                models,
            };
            assert_eq!(server(&found), format!("vLLM on localhost:8000. {says}"));
        }
    }
}
