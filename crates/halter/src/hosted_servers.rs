//! The way to a server at an address: its key, and the hosts the user refuses.

use halter_core::key_store::KeyStore;
use halter_core::policy::{Policy, PolicyRule};
use halter_mcp::HostedServer;

use crate::mcp_servers::{CredentialProblem, LeftOut, usable_credential};

/// The server at `url`, which gets the key in the variable `token` when it names one, or else the one
/// `stored` under that name. Nothing is sent yet.
pub(crate) fn hosted_server(
    url: &str,
    token: Option<&str>,
    policy: &Policy,
    stored: Option<&KeyStore>,
) -> Result<HostedServer, LeftOut> {
    let key = token
        .map(|name| key_in(name, stored))
        .transpose()
        .map_err(LeftOut::Credential)?;
    let server = HostedServer::new(url, key.as_deref(), &refused_hosts(policy));
    server.map_err(LeftOut::Address)
}

/// The hosts that the user or the project refuses.
pub(crate) fn refused_hosts(policy: &Policy) -> Vec<String> {
    let rules = policy.rules.iter();
    let hosts = rules.filter_map(|sourced| match &sourced.rule {
        PolicyRule::RefusedHost(host) => Some(host.clone()),
        PolicyRule::Frozen(_) | PolicyRule::Refuse(_) | PolicyRule::Ask(_) => None,
    });
    hosts.collect()
}

/// The key in the variable `name`, or else the one `stored` under that name, which can be sent in a
/// request and hidden in what comes back.
pub(crate) fn key_in(name: &str, stored: Option<&KeyStore>) -> Result<String, CredentialProblem> {
    let value = usable_credential(name, stored)?;
    let sendable = |c: char| c == ' ' || c.is_ascii_graphic();
    let key = value.into_string().ok();
    let key = key.filter(|key| key.chars().all(sendable));
    let key = key.ok_or_else(|| CredentialProblem::NotSendable(name.to_owned()))?;
    // The server would get it without the space, and what hides it looks for it with the space.
    if key.trim() != key {
        return Err(CredentialProblem::OuterSpace(name.to_owned()));
    }
    Ok(key)
}
