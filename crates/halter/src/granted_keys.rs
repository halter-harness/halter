//! The flags that name the credentials which commands may ask for.

use clap::Args;
use halter_core::manifest::Manifest;

use crate::exit::Outcome;

/// The credentials of one start of Halter.
#[derive(Args, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GrantedKeys {
    /// Let a command whose call lists the credential in the variable NAME use it, in the `os`
    /// setting. The command gets a stand-in, and Halter puts the key itself into the login header
    /// of requests to the key's servers. Give it once per credential
    #[arg(long = "grant", value_name = "NAME")]
    pub(crate) grant: Vec<String>,
    /// Give a command whose call lists the credential in the variable NAME the key itself, in the
    /// `os` setting. For one that can't have a stand-in, such as a database password. Give it once
    /// per credential
    #[arg(long = "hand-over", value_name = "NAME")]
    pub(crate) hand_over: Vec<String>,
}

impl GrantedKeys {
    /// The names of all of them.
    pub(crate) fn names(&self) -> Vec<String> {
        self.grant.iter().chain(&self.hand_over).cloned().collect()
    }

    /// Those that the session of `manifest` began with.
    pub(crate) fn at_start(manifest: &Manifest) -> GrantedKeys {
        let Some(boundary) = &manifest.boundary else {
            return GrantedKeys::default();
        };
        let environment = &boundary.environment;
        let granted = environment.granted.iter().cloned();
        let (hand_over, grant) = granted.partition(|name| environment.handed_over.contains(name));
        GrantedKeys { grant, hand_over }
    }

    /// Those that the session of `manifest` began with and gave its commands the same way, which are
    /// all it may have.
    pub(crate) fn also_in(&self, manifest: &Manifest) -> GrantedKeys {
        let at_start = GrantedKeys::at_start(manifest);
        let both = |now: &[String], then: &[String]| {
            let both = now.iter().filter(|name| then.contains(name));
            both.cloned().collect()
        };
        GrantedKeys {
            grant: both(&self.grant, &at_start.grant),
            hand_over: both(&self.hand_over, &at_start.hand_over),
        }
    }

    /// Fails when one is named by both flags, since a command gets either the key or a stand-in.
    pub(crate) fn refuse_both_ways(&self) -> Result<(), Outcome> {
        match self.grant.iter().find(|name| self.hand_over.contains(name)) {
            Some(name) => Err(Outcome::CannotRun(format!(
                "--grant {name} gives commands a stand-in and --hand-over {name} the key itself; \
                 leave one of the two out"
            ))),
            None => Ok(()),
        }
    }
}
