//! A server that somebody else runs, at an address from the user's settings, and the rules for
//! reaching it.

use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use std::{fmt, io};

use halter_core::grant::GrantedValues;
use halter_core::host_rule::{BadHost, HostRule};
use halter_core::network_use::HostRefusal;
use halter_core::public_address::{is_on_a_private_network, is_public};
use halter_core::request_target::{Target, TargetHost, connect_target};
use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::redirect::Policy;
use thiserror::Error;

/// What stands in place of the key in what a server says.
const KEY_NAME: &str = "the server's key";

/// How long a connection may take to open.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);

/// Why a hosted server can't be used as it is set up. No text holds the key.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HostedServerError {
    /// The address is not one a request can be sent to safely.
    #[error("its address must start with https:// and name a host, and no user or password")]
    Address,
    /// The address is written as a number that Halter never connects to.
    #[error("Halter doesn't connect to {0}, a link-local or cloud metadata address")]
    AddressRefused(IpAddr),
    /// The key has a character that no header can carry.
    #[error("its key holds a character that can't be sent, such as a line break")]
    Key,
    /// The user's settings refuse the host.
    #[error("refused_hosts in the policy file refuses {0}")]
    HostRefused(String),
    /// A refused host can't be read.
    #[error(transparent)]
    BadHost(#[from] BadHost),
    /// The system's certificates or proxy settings can't be used.
    #[error("the connection can't be set up: {0}")]
    Setup(String),
}

/// An MCP server that is reached over HTTPS.
///
/// Requests go to its one address and a redirect is never followed. The host's name is looked up
/// for each new connection, and Halter connects only to the addresses it has checked: none that
/// `refused_hosts` names, and no link-local or cloud metadata address. A private network is
/// allowed, since the user wrote the address down. When the system sends HTTPS through a proxy,
/// that proxy looks the name up instead.
///
/// The address may also start with `http://` when it is a loopback address, because nothing sent
/// there leaves the machine.
#[derive(Clone)]
pub struct HostedServer {
    pub(crate) url: Url,
    /// Sends the key with every request.
    pub(crate) http: reqwest::Client,
    key: GrantedValues,
}

impl fmt::Debug for HostedServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = formatter.debug_struct("HostedServer");
        // The rest of an address can hold a key too.
        shown.field("origin", &self.url.origin().ascii_serialization());
        shown.finish_non_exhaustive()
    }
}

impl HostedServer {
    /// The server at `url`, which gets `key` as a bearer token when there is one. Nothing is
    /// sent yet.
    pub fn new(
        url: &str,
        key: Option<&str>,
        refused_hosts: &[String],
    ) -> Result<HostedServer, HostedServerError> {
        let url = Url::parse(url).map_err(|_| HostedServerError::Address)?;
        let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
            return Err(HostedServerError::Address);
        };
        // The HTTP client would send a user name in place of the key.
        if !url.username().is_empty() || url.password().is_some() {
            return Err(HostedServerError::Address);
        }
        let authority = format!("{host}:{port}");
        let target = connect_target(&authority).map_err(|_| HostedServerError::Address)?;
        let is_loopback_address = match target.host {
            // A name's addresses are checked when it is looked up, which never happens to these.
            TargetHost::Address(address)
                if !is_public(address) && !is_on_a_private_network(address) =>
            {
                return Err(HostedServerError::AddressRefused(address));
            }
            TargetHost::Address(address) => address.is_loopback(),
            TargetHost::Name(_) => false,
        };
        match url.scheme() {
            "https" => {}
            "http" if is_loopback_address => {}
            _ => return Err(HostedServerError::Address),
        }
        let rule = HostRule::new(&[authority], refused_hosts)?;
        if rule.refuses(&target) {
            return Err(HostedServerError::HostRefused(host.to_owned()));
        }
        let mut http = reqwest::Client::builder()
            .connect_timeout(CONNECT_LIMIT)
            // A server may close a kept connection just as the next request is on its way there,
            // as when it starts again. Nobody could then tell whether a call had reached it.
            .pool_max_idle_per_host(0)
            // A request can reach the server and still fail, and a call is never sent twice.
            .retry(reqwest::retry::never())
            // A redirect would carry the arguments of a call to wherever it points.
            .redirect(Policy::none())
            .user_agent(concat!("halter/", env!("CARGO_PKG_VERSION")))
            .default_headers(key_header(key)?)
            .dns_resolver(CheckedNames {
                host: host.to_owned(),
                target,
                rule,
            });
        let is_localhost = host == "localhost" || host.ends_with(".localhost");
        if is_loopback_address || is_localhost {
            // A proxy elsewhere would look for the server on its own machine.
            http = http.no_proxy();
        }
        let http = http
            .build()
            .map_err(|error| HostedServerError::Setup(error.to_string()))?;
        let key = key.map(|key| (KEY_NAME.into(), key.trim().into()));
        let key = GrantedValues::new(&[KEY_NAME.to_owned()], key.as_slice());
        Ok(HostedServer { url, http, key })
    }

    /// Gets a small JSON response from this exact address, without exposing HTTP diagnostics.
    pub async fn get_json(&self) -> Result<(u16, serde_json::Value), HostedServerError> {
        read_json(self.http.get(self.url.clone())).await
    }

    /// Posts a form to this exact address. Returns only the status and a bounded JSON response.
    pub async fn post_form(
        &self,
        fields: &[(&str, &str)],
    ) -> Result<(u16, serde_json::Value), HostedServerError> {
        let form = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields.iter().copied())
            .finish();
        let request = self
            .http
            .post(self.url.clone())
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form);
        read_json(request).await
    }

    /// `said`, which came from the server, with `[the server's key]` in place of the key. A key
    /// under [`SHORTEST_MASKED`] characters stays, since it would match ordinary text.
    ///
    /// [`SHORTEST_MASKED`]: halter_core::grant::SHORTEST_MASKED
    pub(crate) fn without_key(&self, said: &str) -> String {
        self.key.masked(said)
    }
}

async fn read_json(
    request: reqwest::RequestBuilder,
) -> Result<(u16, serde_json::Value), HostedServerError> {
    let failed = || HostedServerError::Setup("the service did not return a usable answer".into());
    let mut reply = request
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(CONNECT_LIMIT)
        .send()
        .await
        .map_err(|_| failed())?;
    let status = reply.status();
    let mut bytes = Vec::new();
    while let Some(part) = reply.chunk().await.map_err(|_| failed())? {
        if bytes.len().saturating_add(part.len()) > 32 * 1024 {
            return Err(failed());
        }
        bytes.extend_from_slice(&part);
    }
    let json = match serde_json::from_slice(&bytes) {
        Ok(json) => json,
        Err(_) if !status.is_success() => serde_json::Value::Null,
        Err(_) => return Err(failed()),
    };
    Ok((status.as_u16(), json))
}

/// The header that carries `key`, marked so that it never shows in `Debug` output.
fn key_header(key: Option<&str>) -> Result<HeaderMap, HostedServerError> {
    let mut headers = HeaderMap::new();
    if let Some(key) = key {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", key.trim()))
            .map_err(|_| HostedServerError::Key)?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
    }
    Ok(headers)
}

/// The server's name leads to an address that Halter does not connect to.
#[derive(Debug, Error)]
#[error("the server's name leads to an address that is refused")]
struct RefusedAddress;

/// Whether `error` came about because the server's address is refused.
pub(crate) fn is_refused_address(error: &(dyn Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(current) = cause {
        if current.is::<RefusedAddress>() {
            return true;
        }
        cause = current.source();
    }
    false
}

/// Looks the server's name up and gives only addresses that were checked.
struct CheckedNames {
    /// The server's host, written as the HTTP client asks for it.
    host: String,
    target: Target,
    rule: HostRule,
}

impl Resolve for CheckedNames {
    fn resolve(&self, name: Name) -> Resolving {
        // The only other name the client asks for is that of the system's own proxy.
        if name.as_str() != self.host {
            return Box::pin(async move {
                let addresses = look_up(name.as_str().to_owned(), 0).await?;
                Ok(all_of(
                    addresses.into_iter().map(|address| (address, 0).into()),
                ))
            });
        }
        let rule = self.rule.clone();
        let target = self.target.clone();
        Box::pin(async move {
            match rule.check(&target, look_up).await {
                Ok(addresses) => Ok(all_of(addresses.into_iter())),
                Err(HostRefusal::LookupFailed) => {
                    Err(io::Error::other("the name was not found").into())
                }
                Err(
                    HostRefusal::Rule
                    | HostRefusal::PrivateAddress
                    | HostRefusal::NotAllowed
                    | HostRefusal::BadForm,
                ) => Err(RefusedAddress.into()),
            }
        })
    }
}

fn all_of(addresses: impl Iterator<Item = SocketAddr> + Send + 'static) -> Addrs {
    Box::new(addresses)
}

async fn look_up(name: String, port: u16) -> io::Result<Vec<IpAddr>> {
    let found = tokio::net::lookup_host((name, port)).await?;
    Ok(found.map(|address| address.ip()).collect())
}
