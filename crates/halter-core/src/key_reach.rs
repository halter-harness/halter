//! Which servers a key belongs to, and who said so: the user's policy, Halter's short list or the
//! model.

use std::collections::BTreeMap;

use crate::held_key::LoginHeader;
use crate::key_server::KeyServer;

/// The keys of well-known services by the variable that usually holds each, with the servers that
/// take it and the one header they take it in. A variable that is used for a service which many run
/// themselves stays out, since its server differs.
const KNOWN_KEYS: [(&str, &[&str], &str); 9] = [
    ("GITHUB_TOKEN", &GITHUB, "Authorization"),
    ("GH_TOKEN", &GITHUB, "Authorization"),
    ("NPM_TOKEN", &["registry.npmjs.org"], "Authorization"),
    ("UV_PUBLISH_TOKEN", &["upload.pypi.org"], "Authorization"),
    ("HF_TOKEN", &HUGGING_FACE, "Authorization"),
    ("OPENAI_API_KEY", &["api.openai.com"], "Authorization"),
    ("ANTHROPIC_API_KEY", &["api.anthropic.com"], "X-Api-Key"),
    (
        "CLOUDFLARE_API_TOKEN",
        &["api.cloudflare.com"],
        "Authorization",
    ),
    ("VERCEL_TOKEN", &["api.vercel.com"], "Authorization"),
];

/// GitHub's servers for its API, for Git and for the files of a release.
const GITHUB: [&str; 3] = ["api.github.com", "github.com", "uploads.github.com"];

/// Hugging Face's servers for its files and API, and for the models that it runs.
const HUGGING_FACE: [&str; 2] = ["huggingface.co", "router.huggingface.co"];

/// What the user's policy file says about one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRule {
    /// The servers that may receive it, at least one.
    pub servers: Vec<KeyServer>,
    /// Where in a request it may stand.
    pub header: LoginHeader,
}

/// Who named the servers of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedBy {
    /// The user, in their policy file.
    Policy,
    /// Halter's own list of well-known services.
    Halter,
    /// The model, in the call that asks for the key. It may have been fooled, so the key goes there
    /// only after the user's yes.
    Model,
}

/// The servers that one key may go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyReach {
    /// The servers, at least one.
    pub servers: Vec<KeyServer>,
    /// Where in a request the key may stand.
    pub header: LoginHeader,
    /// Who named the servers.
    pub named_by: NamedBy,
}

/// Why a key has no servers that it may go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoKeyReach {
    /// Neither the policy, nor Halter's list, nor the model names one.
    NotNamed,
    /// The model named a server beside those that the policy or Halter's list gives.
    AlreadyNamed {
        /// The servers that they give.
        servers: Vec<KeyServer>,
    },
}

/// The servers of the key in the variable `name`: those of `rules`, which come from the user's policy
/// file, or else those of Halter's list, or else those that the model `proposed`.
///
/// # Errors
///
/// Fails when nobody names a server. Fails too when the model proposed one for a key that `rules` or
/// the list covers and that is not among theirs, so that no wording of a question can bring the key
/// there.
pub fn reach_of(
    name: &str,
    rules: &BTreeMap<String, KeyRule>,
    proposed: &[KeyServer],
) -> Result<KeyReach, NoKeyReach> {
    let from_policy = rules.get(name).map(|rule| KeyReach {
        servers: rule.servers.clone(),
        header: rule.header.clone(),
        named_by: NamedBy::Policy,
    });
    if let Some(reach) = from_policy.or_else(|| known_reach(name)) {
        return if proposed.iter().all(|server| reach.servers.contains(server)) {
            Ok(reach)
        } else {
            Err(NoKeyReach::AlreadyNamed {
                servers: reach.servers,
            })
        };
    }
    if proposed.is_empty() {
        return Err(NoKeyReach::NotNamed);
    }
    Ok(KeyReach {
        servers: proposed.to_vec(),
        header: LoginHeader::AnyUsual,
        named_by: NamedBy::Model,
    })
}

/// What Halter's list says about the key in the variable `name`.
fn known_reach(name: &str) -> Option<KeyReach> {
    let (_, servers, header) = KNOWN_KEYS.iter().find(|(known, _, _)| *known == name)?;
    Some(KeyReach {
        servers: servers
            .iter()
            .filter_map(|server| KeyServer::read(server))
            .collect(),
        header: LoginHeader::Named((*header).to_owned()),
        named_by: NamedBy::Halter,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servers(names: &[&str]) -> Vec<KeyServer> {
        names
            .iter()
            .map(|name| KeyServer::read(name).expect("the server is valid"))
            .collect()
    }

    fn rules(name: &str, hosts: &[&str]) -> BTreeMap<String, KeyRule> {
        let rule = KeyRule {
            servers: servers(hosts),
            header: LoginHeader::Named("X-Shop-Key".to_owned()),
        };
        BTreeMap::from([(name.to_owned(), rule)])
    }

    #[test]
    fn the_policy_comes_before_halters_list_and_the_list_before_the_model() {
        let own = rules("NPM_TOKEN", &["npm.shop.example"]);
        let reach = reach_of("NPM_TOKEN", &own, &[]).expect("the policy names a server");
        assert_eq!(reach.servers, servers(&["npm.shop.example"]));
        assert_eq!(reach.header, LoginHeader::Named("X-Shop-Key".to_owned()));
        assert_eq!(reach.named_by, NamedBy::Policy);

        let none = BTreeMap::new();
        let reach = reach_of("NPM_TOKEN", &none, &[]).expect("the list names a server");
        assert_eq!(reach.servers, servers(&["registry.npmjs.org"]));
        assert_eq!(reach.named_by, NamedBy::Halter);

        let proposed = servers(&["api.shop.example", "files.shop.example:8443"]);
        let reach = reach_of("SHOP_KEY", &none, &proposed).expect("the model names servers");
        assert_eq!(reach.servers, proposed);
        assert_eq!(reach.header, LoginHeader::AnyUsual);
        assert_eq!(reach.named_by, NamedBy::Model);

        assert_eq!(reach_of("SHOP_KEY", &none, &[]), Err(NoKeyReach::NotNamed));
    }

    #[test]
    fn the_model_adds_no_server_to_a_key_that_has_some() {
        let own = rules("SHOP_KEY", &["api.shop.example"]);
        for (name, known, other) in [
            ("SHOP_KEY", "api.shop.example", "api.shop.example:8443"),
            ("NPM_TOKEN", "registry.npmjs.org", "registry.npmjs.example"),
        ] {
            let refused = Err(NoKeyReach::AlreadyNamed {
                servers: servers(&[known]),
            });
            assert_eq!(reach_of(name, &own, &servers(&[other])), refused);
            assert_eq!(reach_of(name, &own, &servers(&[known, other])), refused);
            let reach = reach_of(name, &own, &servers(&[known])).expect("it is one of them");
            assert_eq!(reach.servers, servers(&[known]));
            assert_ne!(reach.named_by, NamedBy::Model);
        }
    }

    #[test]
    fn each_well_known_key_goes_to_every_server_of_its_line() {
        for (name, hosts, header) in KNOWN_KEYS {
            let reach = known_reach(name).expect("the list has it");
            assert_eq!(reach.servers, servers(hosts), "{name}");
            assert_eq!(reach.header, LoginHeader::Named(header.to_owned()));
        }
        let github = known_reach("GITHUB_TOKEN").expect("the list has it");
        assert_eq!(
            github.servers,
            servers(&["api.github.com", "github.com", "uploads.github.com"])
        );
        assert_eq!(known_reach("GITHUB_TOKENS"), None);
    }
}
