//! `halter mcp`: lists the MCP servers of the policy file, and whether each can be used.

use halter_core::pins::{ApprovedServer, Pins};
use halter_core::policy::ServerSettings;
use jiff::tz::TimeZone;

use crate::exit::Outcome;
use crate::halter_home::pins_path;
use crate::mcp_pages::{or_none, servers_text, word};
use crate::mcp_review::{day, policy_file};
use crate::mcp_servers::{LeftOut, is_switched_off, reason, usable};
use crate::review_sandbox::ReviewSandbox;
use crate::sandboxed_server::first_changed_file;

/// The servers as text of `width` columns, and a line that says how many can be used. The files
/// of each approved one are read, which can take seconds for a large install.
pub(crate) fn list(width: usize) -> Result<(String, Outcome), Outcome> {
    let place = ReviewSandbox::new()?;
    let extensions = &place.policy.extensions;
    let pins = pins_path().map_err(Outcome::CannotRun)?;
    let pins = Pins::read(&pins).map_err(|error| Outcome::CannotRun(error.to_string()))?;
    if extensions.servers.is_empty() {
        let line = format!("no MCP server is set up in {}", policy_file());
        return Ok((String::new(), Outcome::Shown(line)));
    }
    let mut ready = 0;
    let mut servers = Vec::new();
    for (name, settings) in &extensions.servers {
        let state = match state(name, settings, pins.servers.get(name), &place) {
            Ok(approved) => {
                ready += 1;
                approved
            }
            Err(why) => format!("off: {why}"),
        };
        let folders = extensions.server_folders.get(name).into_iter().flatten();
        let folders: Vec<_> = folders.map(|path| path.display().to_string()).collect();
        let tools = settings.tools.iter();
        let tools: Vec<_> = tools
            .map(|(tool, given)| {
                let is_approved = pins
                    .servers
                    .get(name)
                    .is_none_or(|approved| approved.pin.tools.contains_key(tool));
                let note = if is_approved { "" } else { ", not approved" };
                format!("{} {tool}{note}", word(*given))
            })
            .collect();
        let facts = vec![
            ("State", state),
            ("Projects", or_none(&folders)),
            ("Tools", or_none(&tools)),
        ];
        servers.push((name.clone(), facts));
    }
    let title = format!("The MCP servers in {}", policy_file());
    let text = servers_text(&title, &servers, width);
    let line = format!("{ready} of {} can be used", servers.len());
    Ok((text, Outcome::Shown(line)))
}

/// When the user approved a server that can be used now, or why it can't be.
fn state(
    name: &str,
    settings: &ServerSettings,
    approved: Option<&ApprovedServer>,
    place: &ReviewSandbox,
) -> Result<String, String> {
    if is_switched_off(settings) {
        return Err("the policy file switches off all its tools.".to_owned());
    }
    let (local, approved) = usable(settings, approved).map_err(|why| reason(name, &why))?;
    let install = place.install(local).map_err(|error| format!("{error}."))?;
    if let Some(change) = first_changed_file(&install, &approved.pin) {
        return Err(reason(name, &LeftOut::Changed(change)));
    }
    let day = day(approved.approved_at, &TimeZone::system());
    Ok(format!("approved on {day}"))
}
