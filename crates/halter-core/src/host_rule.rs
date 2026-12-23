//! The proxy's rule for hosts: which ones a command may reach, and at which address.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};

use crate::network_use::HostRefusal;
use crate::public_address::{is_on_a_private_network, is_public, reached_address};
use crate::request_target::{Target, TargetHost, read_host, split_port};

/// The allowed and refused hosts of a session's policy, read once when the proxy starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRule {
    allowed: Vec<HostEntry>,
    /// The hosts allowed only while they lead to public addresses, each as it was written.
    public: Vec<(String, HostEntry)>,
    /// The hosts the user allowed while the session ran.
    allowed_in_session: Vec<HostEntry>,
    refused: Vec<HostEntry>,
}

/// One host of the policy: a name, every name under a domain, or an address, with the port it
/// names, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HostEntry {
    pattern: Pattern,
    port: Option<u16>,
    reach: Reach,
}

/// Which addresses a name an allowed host matches may lead to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// Public addresses only.
    Public,
    /// Also this machine and private networks, since the user wrote this exact name in the
    /// policy. A company's own registry or a service beside the session lives there.
    PrivateNetwork,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pattern {
    /// This host only.
    Exact(TargetHost),
    /// Every name under this domain, and not the domain itself.
    Under(String),
}

/// Why a policy's host cannot be used. The text is never quoted, since a refused value could
/// hold anything.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{key} is not a host name, `*.` and a domain name, or an address, with an optional port \
     from 1 to 65535"
)]
pub struct BadHost {
    /// Which list and entry, such as `allowed_hosts[2]`.
    pub key: String,
}

/// Checks that a policy's host reads as a host, so a mistake stops the session at its start.
pub(crate) fn check_host(text: &str) -> bool {
    HostEntry::read(text).is_some()
}

/// Whether `text` reads as a policy's host and is no address off the public internet. A name
/// passes, since only a lookup says where it leads.
pub(crate) fn is_public_host(text: &str) -> bool {
    HostEntry::read_public(text).is_some()
}

/// Why a host that the user typed can't become a public host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostProblem {
    /// It is no host name and no address, with an optional port.
    NotAHost,
    /// It is every name under a domain, which only the policy file can allow.
    EveryNameUnder,
    /// It is an address off the public internet, which only `allowed_hosts` can allow.
    PrivateAddress,
    /// A refused host of the policy covers it, which wins over every allowed one.
    Refused,
}

/// What keeps `text` from being allowed as one public host where the policy refuses
/// `refused_hosts`, or none. No name is looked up, so one that leads to a private address passes
/// here, and the proxy refuses it.
pub fn host_problem(text: &str, refused_hosts: &[String]) -> Option<HostProblem> {
    let Some(entry) = HostEntry::read(text) else {
        return Some(HostProblem::NotAHost);
    };
    let Pattern::Exact(host) = &entry.pattern else {
        return Some(HostProblem::EveryNameUnder);
    };
    if !is_public_host(text) {
        return Some(HostProblem::PrivateAddress);
    }
    let refused = refused_hosts
        .iter()
        .filter_map(|refused| HostEntry::read(refused))
        .any(|refused| {
            refused.pattern.matches(host) && (refused.port.is_none() || refused.port == entry.port)
        });
    refused.then_some(HostProblem::Refused)
}

impl HostRule {
    /// Reads the allowed and the refused hosts as the policy wrote them.
    pub fn new(allowed_hosts: &[String], refused_hosts: &[String]) -> Result<HostRule, BadHost> {
        Ok(HostRule {
            allowed: read_entries(allowed_hosts, "allowed_hosts")?,
            public: Vec::new(),
            allowed_in_session: Vec::new(),
            refused: read_entries(refused_hosts, "refused_hosts")?,
        })
    }

    /// This rule with `hosts` allowed too, each only while it leads to public addresses. An
    /// entry that is itself an address off the public internet is an error.
    pub fn with_public_hosts(mut self, hosts: &[String]) -> Result<HostRule, BadHost> {
        let entries = read_each(hosts, "public_hosts", HostEntry::read_public)?;
        self.public.extend(hosts.iter().cloned().zip(entries));
        Ok(self)
    }

    /// Allows `host` as `with_public_hosts` does, unless it is allowed so already.
    ///
    /// # Errors
    ///
    /// Fails when `host` does not read as a host, or is an address off the public internet.
    pub(crate) fn allow_public(&mut self, host: &str) -> Result<(), BadHost> {
        let entry = HostEntry::read_public(host).ok_or_else(|| BadHost {
            key: "the public host".to_owned(),
        })?;
        if self.public.iter().all(|(_, allowed)| *allowed != entry) {
            self.public.push((host.to_owned(), entry));
        }
        Ok(())
    }

    /// Takes `host` off the public hosts, however it was written there. What another list allows
    /// stays allowed.
    pub(crate) fn take_away_public(&mut self, host: &str) {
        if let Some(entry) = HostEntry::read_public(host) {
            self.public.retain(|(_, allowed)| *allowed != entry);
        }
    }

    /// The public hosts, as they were written.
    pub(crate) fn public_hosts(&self) -> Vec<String> {
        self.public.iter().map(|(host, _)| host.clone()).collect()
    }

    /// Adds `host`, one host written as a policy's allowed host, to the allowed hosts. A
    /// refused host still wins over it. Every name under a domain, `*.` and the domain, is not
    /// one host, and a name that leads to this machine or a private network is not let through:
    /// only the policy file can allow those.
    ///
    /// # Errors
    ///
    /// Fails when `host` does not read as an allowed host does, or names every name under a
    /// domain.
    pub fn allow(&mut self, host: &str) -> Result<(), BadHost> {
        let bad = || BadHost {
            key: "the host allowed for the session".to_owned(),
        };
        let mut entry = HostEntry::read(host).ok_or_else(bad)?;
        entry.reach = Reach::Public;
        match entry.pattern {
            Pattern::Exact(_) => {}
            Pattern::Under(_) => return Err(bad()),
        }
        if !self.allowed_in_session.contains(&entry) {
            self.allowed_in_session.push(entry);
        }
        Ok(())
    }

    /// Takes back every host that `allow` added.
    pub fn forget_allowed(&mut self) {
        self.allowed_in_session.clear();
    }

    /// Whether a refused host names `target` itself, or the IPv4 address that an IPv6 form of
    /// it reaches. The addresses a name leads to are not looked up, which `check` does.
    pub fn refuses(&self, target: &Target) -> bool {
        let reached = match &target.host {
            TargetHost::Address(address) => TargetHost::Address(reached_address(*address)),
            TargetHost::Name(name) => TargetHost::Name(name.clone()),
        };
        let reached = Target {
            host: reached,
            ..target.clone()
        };
        let named = |entry: &HostEntry| entry.refuses(target) || entry.refuses(&reached);
        self.refused.iter().any(named)
    }

    /// The addresses to connect to for `target`, or why the proxy refuses it.
    ///
    /// A refused host is checked first, then the allowed ones. A name must be on an allowed
    /// port: the target's usual one, unless an allowed host names another. An address is
    /// reached only when an allowed host names that very address, and then it skips the
    /// address check. Every other target is looked up with `lookup`, and is refused when any
    /// of its addresses is not public or is a refused address, so a name cannot lead to a
    /// loopback, private or metadata address. The exception is a name the policy's allowed hosts
    /// name exactly: it may also lead to this machine or a private network, though never to a
    /// link-local or metadata address. The machine's own public addresses are not
    /// known here and are not refused.
    ///
    /// There is at least one address, in the lookup's order, and each was checked. The proxy
    /// connects to one of them without a second lookup.
    pub async fn check<F, Fut>(
        &self,
        target: &Target,
        lookup: F,
    ) -> Result<Vec<SocketAddr>, HostRefusal>
    where
        F: FnOnce(String, u16) -> Fut,
        Fut: Future<Output = io::Result<Vec<IpAddr>>>,
    {
        if self.refuses(target) {
            return Err(HostRefusal::Rule);
        }
        let named: Vec<&HostEntry> = self
            .allowed
            .iter()
            .chain(self.public.iter().map(|(_, entry)| entry))
            .chain(&self.allowed_in_session)
            .filter(|entry| entry.pattern.matches(&target.host))
            .collect();
        let name = match &target.host {
            TargetHost::Address(address) => {
                return if named.iter().any(|entry| entry.allows_port(target)) {
                    Ok(vec![SocketAddr::new(*address, target.port)])
                } else {
                    Err(HostRefusal::BadForm)
                };
            }
            TargetHost::Name(name) => name,
        };
        if named.is_empty() {
            return Err(HostRefusal::NotAllowed);
        }
        if !named.iter().any(|entry| entry.allows_port(target)) {
            return Err(HostRefusal::BadForm);
        }
        let addresses = lookup(name.clone(), target.port)
            .await
            .map_err(|_| HostRefusal::LookupFailed)?;
        if addresses.is_empty() {
            return Err(HostRefusal::LookupFailed);
        }
        let reaches_private_networks = named
            .iter()
            .any(|entry| entry.allows_port(target) && entry.reach == Reach::PrivateNetwork);
        let reachable = |&address: &IpAddr| {
            is_public(address) || (reaches_private_networks && is_on_a_private_network(address))
        };
        if !addresses.iter().all(reachable) {
            return Err(HostRefusal::PrivateAddress);
        }
        let refused_address = |&address: &IpAddr| {
            self.refuses(&Target {
                host: TargetHost::Address(address),
                ..target.clone()
            })
        };
        if addresses.iter().any(refused_address) {
            return Err(HostRefusal::Rule);
        }
        Ok(addresses
            .into_iter()
            .map(|address| SocketAddr::new(address, target.port))
            .collect())
    }
}

fn read_entries(hosts: &[String], list: &str) -> Result<Vec<HostEntry>, BadHost> {
    read_each(hosts, list, HostEntry::read)
}

fn read_each(
    hosts: &[String],
    list: &str,
    read: impl Fn(&str) -> Option<HostEntry>,
) -> Result<Vec<HostEntry>, BadHost> {
    hosts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            read(text).ok_or_else(|| BadHost {
                key: format!("{list}[{index}]"),
            })
        })
        .collect()
}

impl HostEntry {
    fn read(text: &str) -> Option<HostEntry> {
        let (host, port) = split_port(text)?;
        let pattern = match host.strip_prefix("*.") {
            Some(domain) => match read_host(domain)? {
                TargetHost::Name(domain) => Pattern::Under(domain),
                TargetHost::Address(_) => return None,
            },
            None => Pattern::Exact(read_host(host)?),
        };
        let reach = match pattern {
            Pattern::Exact(_) => Reach::PrivateNetwork,
            Pattern::Under(_) => Reach::Public,
        };
        Some(HostEntry {
            pattern,
            port,
            reach,
        })
    }

    /// The entry for a host that may lead to public addresses only, or none when `text` is an
    /// address off the public internet, which no lookup would check.
    fn read_public(text: &str) -> Option<HostEntry> {
        let entry = HostEntry::read(text)?;
        match entry.pattern {
            // `is_public` also judges the IPv4 address an IPv6 form wraps.
            Pattern::Exact(TargetHost::Address(address)) if !is_public(address) => None,
            Pattern::Exact(_) | Pattern::Under(_) => Some(HostEntry {
                reach: Reach::Public,
                ..entry
            }),
        }
    }

    /// A refused host refuses every port, unless it names one.
    fn refuses(&self, target: &Target) -> bool {
        self.pattern.matches(&target.host) && self.port.is_none_or(|port| port == target.port)
    }

    fn allows_port(&self, target: &Target) -> bool {
        self.port.unwrap_or(target.usual_port) == target.port
    }
}

impl Pattern {
    fn matches(&self, host: &TargetHost) -> bool {
        match (self, host) {
            (Pattern::Exact(exact), host) => exact == host,
            (Pattern::Under(domain), TargetHost::Name(name)) => name
                .strip_suffix(domain.as_str())
                .is_some_and(|start| start.len() > 1 && start.ends_with('.')),
            (Pattern::Under(_), TargetHost::Address(_)) => false,
        }
    }
}
