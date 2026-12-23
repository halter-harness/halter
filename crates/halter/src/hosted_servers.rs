//! The way to a server at an address: its key from the environment, and the hosts the user refuses.

use halter_core::policy::{Policy, PolicyRule};
use halter_mcp::HostedServer;

use crate::mcp_servers::{CredentialProblem, LeftOut, credential_problem};

/// The server at `url`, which gets the key in the variable `token` when it names one. Nothing is
/// sent yet.
pub(crate) fn hosted_server(
    url: &str,
    token: Option<&str>,
    policy: &Policy,
) -> Result<HostedServer, LeftOut> {
    let key = token.map(key_in).transpose().map_err(LeftOut::Credential)?;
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

/// The key in the variable `name`, which can be sent in a request and hidden in what comes back.
pub(crate) fn key_in(name: &str) -> Result<String, CredentialProblem> {
    let value = std::env::var_os(name).unwrap_or_default();
    if let Some(problem) = credential_problem(name, &value) {
        return Err(problem);
    }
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
