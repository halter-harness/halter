//! The keys of the command that runs now, each with the servers that may receive it.

use std::sync::{Mutex, PoisonError};

use tokio::sync::watch;

use crate::held_key::HeldKey;
use crate::key_server::KeyServer;
use crate::request_target::Target;

/// The keys that the proxy fills in now. The session changes them as commands start and end, and
/// the proxy's thread reads them, so they sit behind a lock that is never held across an await.
#[derive(Debug, Default)]
pub struct KeysInUse {
    now: Mutex<Option<CommandKeys>>,
}

/// Whether a command may push with its keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pushes {
    /// A request of `git push` that carries a stand-in goes to its server as any other does.
    PassedOn,
    /// Such a request is refused, since Halter pushes itself and looks at the commits first.
    Refused,
}

/// One command's keys. Dropping them tells every connection opened for them.
#[derive(Debug)]
struct CommandKeys {
    keys: Vec<(HeldKey, Vec<KeyServer>)>,
    pushes: Pushes,
    running: watch::Sender<()>,
}

/// The keys of one command that one server may receive.
pub(crate) struct KeysForServer {
    pub(crate) keys: Vec<HeldKey>,
    pub(crate) pushes: Pushes,
    running: watch::Receiver<()>,
}

impl KeysInUse {
    /// Starts to fill in `keys`, each for its servers only, for a command that starts now and may use
    /// them for `pushes` or not. The keys of the last command end as with
    /// [`KeysInUse::end_command`].
    pub fn start_command(&self, keys: Vec<(HeldKey, Vec<KeyServer>)>, pushes: Pushes) {
        let (running, _) = watch::channel(());
        self.replace(Some(CommandKeys {
            keys,
            pushes,
            running,
        }));
    }

    /// Stops filling in the command's keys, and closes every connection that was opened for them,
    /// also in the middle of a request. A program that outlives its command can use its stand-in no
    /// more.
    pub fn end_command(&self) {
        self.replace(None);
    }

    fn replace(&self, keys: Option<CommandKeys>) {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = keys;
    }

    /// The keys that `target` may receive from the command that runs now, or none when it may
    /// receive no key.
    pub(crate) fn for_server(&self, target: &Target) -> Option<KeysForServer> {
        let now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        let command = now.as_ref()?;
        let keys: Vec<_> = command
            .keys
            .iter()
            .filter(|(_, servers)| servers.iter().any(|server| server.is(target)))
            .map(|(key, _)| key.clone())
            .collect();
        (!keys.is_empty()).then(|| KeysForServer {
            keys,
            pushes: command.pushes,
            running: command.running.subscribe(),
        })
    }
}

impl KeysForServer {
    /// Waits until the command that the keys were given to has ended.
    pub(crate) async fn command_ended(&self) {
        // Nothing is ever sent. The wait ends when the sender is dropped with the command's keys.
        while self.running.clone().changed().await.is_ok() {}
    }
}
