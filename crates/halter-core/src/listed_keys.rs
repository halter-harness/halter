//! The credentials that a call to the shell lists, and the servers that the model names for them.

use std::collections::BTreeMap;

use crate::key_server::KeyServer;

/// The most servers that the model may name for the credentials of one call, so that the question
/// about them can be read.
const MOST_SERVERS: usize = 4;

/// The credentials that a call lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ListedKeys {
    /// The variable name of each, in the order the call lists them. One can stand here twice.
    pub(crate) names: Vec<String>,
    /// The servers that the model names, each once, by the credential they are named for.
    proposed: BTreeMap<String, Vec<KeyServer>>,
}

impl ListedKeys {
    /// Reads `entries`, each a credential's name alone or `NAME@host`, where the host is one that
    /// shall receive it.
    ///
    /// # Errors
    ///
    /// Fails with what the model is told when a host is not one exact name or when there are too many.
    pub(crate) fn read(entries: Vec<String>) -> Result<ListedKeys, String> {
        let mut listed = ListedKeys::default();
        let mut servers = 0;
        for entry in entries {
            let Some((name, host)) = entry.split_once('@') else {
                listed.names.push(entry);
                continue;
            };
            let server = KeyServer::read(host).ok_or_else(|| {
                format!(
                    "`{host}` in grants is not one exact host name, with an optional port as in \
                     `NAME@api.example.com:8443`"
                )
            })?;
            let named = listed.proposed.entry(name.to_owned()).or_default();
            if !named.contains(&server) {
                named.push(server);
                servers += 1;
            }
            listed.names.push(name.to_owned());
        }
        if servers > MOST_SERVERS {
            return Err(format!(
                "grants names {servers} servers, and one call may name {MOST_SERVERS} at most"
            ));
        }
        Ok(listed)
    }

    /// The servers that the model names for the credential `name`.
    pub(crate) fn proposed(&self, name: &str) -> &[KeyServer] {
        self.proposed.get(name).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(entries: &[&str]) -> Result<ListedKeys, String> {
        ListedKeys::read(entries.iter().map(|entry| (*entry).to_owned()).collect())
    }

    fn hosts(listed: &ListedKeys, name: &str) -> Vec<String> {
        let servers = listed.proposed(name).iter();
        servers.map(ToString::to_string).collect()
    }

    #[test]
    fn a_server_belongs_to_the_credential_it_is_named_with() {
        let listed = read(&[
            "CI_TOKEN",
            "SHOP_KEY@API.shop.example",
            "SHOP_KEY@api.shop.example.",
            "SHOP_KEY@files.shop.example:8443",
            "OTHER_KEY@other.example",
        ])
        .expect("each entry can be read");
        assert_eq!(
            listed.names,
            ["CI_TOKEN", "SHOP_KEY", "SHOP_KEY", "SHOP_KEY", "OTHER_KEY"]
        );
        assert_eq!(
            hosts(&listed, "SHOP_KEY"),
            ["api.shop.example", "files.shop.example:8443"]
        );
        assert_eq!(hosts(&listed, "OTHER_KEY"), ["other.example"]);
        assert_eq!(hosts(&listed, "CI_TOKEN"), [""; 0]);
    }

    #[test]
    fn what_is_no_exact_host_is_refused() {
        for host in [
            "",
            "*.shop.example",
            "10.0.0.1",
            "https://shop.example",
            "a.example@b.example",
        ] {
            let problem = read(&["CI_TOKEN", &format!("SHOP_KEY@{host}")]).expect_err(host);
            assert!(problem.contains(&format!("`{host}`")), "{problem}");
        }
    }

    #[test]
    fn one_call_names_four_servers_at_most() {
        let four = ["A@a.example", "A@b.example", "B@a.example", "B@b.example"];
        assert!(read(&four).is_ok());
        let again = [&four[..], &["A@a.example"]].concat();
        assert!(read(&again).is_ok());
        let five = [&four[..], &["A@c.example"]].concat();
        assert!(read(&five).is_err());
    }
}
