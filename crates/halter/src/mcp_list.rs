//! `halter mcp`: lists the MCP servers of the policy file, and whether each can be used.

use std::sync::Arc;

use halter_core::pins::ApprovedServer;
use halter_core::policy::{ServerPlace, ServerSettings};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::tool_word::ToolWord;
use jiff::tz::TimeZone;

use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::github_sign_in::GitHubServer;
use crate::hosted_servers::hosted_server;
use crate::mcp_pages::word;
use crate::mcp_servers::{LeftOut, is_switched_off, reason, usable, with_credentials};
use crate::page_command::Ending;
use crate::page_lines::{groups_text, or_none};
use crate::pins_file::read_pins;
use crate::policy_file::policy_file;
use crate::review_place::ReviewPlace;
use crate::sandboxed_server::first_changed_file;
use crate::standing::day;

/// The servers as text of `width` columns, and a line that says how many can be used. The files
/// of each approved one are read, which can take seconds for a large install.
pub(crate) async fn list(width: usize) -> Result<Ending, Outcome> {
    let place = ReviewPlace::new(None)?;
    let sandbox = place.sandbox()?;
    let extensions = &place.policy.extensions;
    let pins = read_pins()?;
    if extensions.servers.is_empty() {
        let line = format!("no MCP server is set up in {}", policy_file());
        return Ok((String::new(), Outcome::Shown(line)));
    }
    let credentials = Credentials::of_this_user();
    let mut ready = 0;
    let mut servers = Vec::new();
    for (name, settings) in &extensions.servers {
        let state = match state(
            name,
            settings,
            pins.servers.get(name),
            &place,
            &sandbox,
            &credentials,
        )
        .await
        {
            Ok(approved) => {
                ready += 1;
                approved
            }
            Err(why) => format!("off: {why}"),
        };
        let folders = extensions.projects_with(name);
        let folders: Vec<_> = folders.map(|path| path.display().to_string()).collect();
        let tools = settings.tools.iter();
        let tools: Vec<_> = tools
            .map(|(tool, given)| {
                let approved = pins.servers.get(name);
                let is_unseen = |approved: &ApprovedServer| !approved.pin.tools.contains_key(tool);
                // The model does not get one that is off, seen or not.
                let lacks_a_yes = *given != ToolWord::Off && approved.is_some_and(is_unseen);
                let note = if lacks_a_yes { ", not approved" } else { "" };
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
    let text = groups_text(&title, &servers, width);
    let line = format!("{ready} of {} can be used", servers.len());
    Ok((text, Outcome::Shown(line)))
}

/// When the user approved a server that can be used now, or why it can't be.
async fn state(
    name: &str,
    settings: &ServerSettings,
    approved: Option<&ApprovedServer>,
    place: &ReviewPlace,
    sandbox: &SessionSandbox,
    credentials: &Credentials,
) -> Result<String, String> {
    if is_switched_off(settings) {
        return Err("the policy file switches off all its tools.".to_owned());
    }
    let off = |why| reason(name, &why);
    let approved = usable(settings, approved).map_err(off)?;
    match &settings.place {
        ServerPlace::Local(local) => {
            let install = place.install(
                sandbox,
                name,
                with_credentials(local, credentials).map_err(off)?,
            );
            let install = install.await.map_err(|why| format!("{why}."))?;
            let install = install.with_approved_caches(&approved.pin.files);
            if let Some(change) = first_changed_file(&install, &approved.pin) {
                return Err(off(LeftOut::Changed(change)));
            }
        }
        // It is not asked anything here, so nothing is known of a change to its tools.
        ServerPlace::Hosted { url, token } => {
            hosted_server(url.as_str(), token.as_deref(), &place.policy, credentials)
                .map_err(off)?;
        }
        ServerPlace::GitHub { connection } => {
            GitHubServer::new(connection, Arc::clone(&place.policy), credentials)
                .map_err(|why| off(LeftOut::GitHub(why)))?;
        }
    }
    let day = day(approved.approved_at, &TimeZone::system());
    Ok(format!("approved on {day}"))
}
