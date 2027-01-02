//! The keys of the command that runs now, each with the servers that may receive it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fmt, mem};

use tokio::sync::{mpsc, watch};

use crate::clock::Clock;
use crate::held_key::HeldKey;
use crate::key_reach::NamedBy;
use crate::key_server::KeyServer;
use crate::network_use::KeyRequests;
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

/// One key that the proxy fills in, and where.
#[derive(Debug, Clone)]
pub struct KeyInUse {
    /// The key and its stand-in.
    pub key: HeldKey,
    /// The servers that may receive it. The command reaches them while it runs, also when no rule
    /// for hosts allows them, unless one refuses them.
    pub servers: Vec<KeyServer>,
    /// Who named the servers. One that the user named may be in a private network.
    pub named_by: NamedBy,
}

/// A server to which no key went because a program did not accept Halter's certificate for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnedDown {
    /// The name of the server.
    pub server: String,
    /// The names of the keys that the server would have received.
    pub keys: Vec<String>,
}

/// What the proxy saw of one command's keys.
#[derive(Default, PartialEq, Eq)]
pub struct KeysEnded {
    /// The servers whose certificate a program of the command turned down, each once.
    pub turned_down: Vec<TurnedDown>,
    /// The requests that went to the keys' servers. Their paths are as the command wrote them, with
    /// what follows a `?`, so a secret can stand in them.
    pub requests: Vec<KeyRequests>,
}

// A path can hold a secret, so `Debug` leaves the requests out and says how many kinds there are.
impl fmt::Debug for KeysEnded {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeysEnded")
            .field("turned_down", &self.turned_down)
            .field("requests", &self.requests.len())
            .finish()
    }
}

/// How long a program that ended may have left the proxy with its answer to a certificate unread.
const LAST_HANDSHAKES: Duration = Duration::from_millis(500);

/// One command's keys. Dropping them tells every connection opened for them.
#[derive(Debug)]
struct CommandKeys {
    keys: Vec<KeyInUse>,
    pushes: Pushes,
    /// What the proxy saw so far. None once it has been told, and then no request goes out any more.
    seen: Arc<Mutex<Option<KeysEnded>>>,
    running: watch::Sender<()>,
    handshakes: Handshakes,
}

/// Tells when the connections that were opened for a command's keys have all agreed on their
/// encryption or given up. Each holds a copy of the sender until then, and nothing is ever sent.
#[derive(Debug)]
struct Handshakes {
    each_holds: mpsc::Sender<()>,
    all_let_go: mpsc::Receiver<()>,
}

/// Held by a connection until it has agreed on its encryption.
#[derive(Debug)]
pub(crate) struct Handshake(
    #[expect(dead_code, reason = "dropping it is its use")] mpsc::Sender<()>,
);

/// A command whose keys are filled in no more.
#[derive(Debug)]
pub struct EndedCommand {
    seen: Arc<Mutex<Option<KeysEnded>>>,
    handshakes: mpsc::Receiver<()>,
}

impl EndedCommand {
    /// What the proxy saw of the command's keys.
    ///
    /// A program can end before the proxy has read its last answer to a certificate, so this waits by
    /// `clock` until the connections under way have shown theirs, for half a second at most.
    pub async fn seen(mut self, clock: &impl Clock) -> KeysEnded {
        tokio::select! {
            biased;
            _ = self.handshakes.recv() => {}
            () = clock.sleep(LAST_HANDSHAKES) => {}
        }
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.take().unwrap_or_default()
    }
}

/// The methods that the record names. A command can write any word as one.
const USUAL_METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// How many paths are kept for one server and method.
const PATHS_KEPT: usize = 20;

/// `target` up to its `?`.
pub(crate) fn without_query(target: &str) -> &str {
    target.split_once('?').map_or(target, |(path, _)| path)
}

/// A request that was noted when it went to its server.
pub(crate) struct NotedRequest {
    seen: Arc<Mutex<Option<KeysEnded>>>,
    index: usize,
}

impl NotedRequest {
    /// Notes the status code that the server answered with.
    pub(crate) fn answered(self, status: u16) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        // The list is gone when the command ended in between.
        if let Some(noted) = seen
            .as_mut()
            .and_then(|seen| seen.requests.get_mut(self.index))
            && !noted.statuses.contains(&status)
        {
            noted.statuses.push(status);
        }
    }
}

/// The keys of one command that one server may receive.
pub(crate) struct KeysForServer {
    pub(crate) keys: Vec<HeldKey>,
    pub(crate) pushes: Pushes,
    /// Whether the user named the server for one of them, so that it may be in a private network.
    pub(crate) named_by_user: bool,
    /// Gone once the connection has agreed on its encryption.
    pub(crate) handshake: Option<Handshake>,
    seen: Arc<Mutex<Option<KeysEnded>>>,
    running: watch::Receiver<()>,
}

impl KeysInUse {
    /// Starts to fill in `keys`, each for its servers only, for a command that starts now and may use
    /// them for `pushes` or not. The keys of the last command end as with
    /// [`KeysInUse::end_command`].
    pub fn start_command(&self, keys: Vec<KeyInUse>, pushes: Pushes) {
        let (running, _) = watch::channel(());
        self.replace(Some(CommandKeys {
            keys,
            pushes,
            seen: Arc::new(Mutex::new(Some(KeysEnded::default()))),
            running,
            handshakes: {
                let (each_holds, all_let_go) = mpsc::channel(1);
                Handshakes {
                    each_holds,
                    all_let_go,
                }
            },
        }));
    }

    /// Stops filling in the command's keys, and closes every connection that was opened for them,
    /// also in the middle of a request. A program that outlives its command can use its stand-in no
    /// more.
    ///
    /// Returns the command, unless none was running.
    pub fn end_command(&self) -> Option<EndedCommand> {
        self.replace(None).map(|ended| EndedCommand {
            seen: ended.seen,
            handshakes: ended.handshakes.all_let_go,
        })
    }

    fn replace(&self, keys: Option<CommandKeys>) -> Option<CommandKeys> {
        mem::replace(
            &mut *self.now.lock().unwrap_or_else(PoisonError::into_inner),
            keys,
        )
    }

    /// The keys that `target` may receive from the command that runs now, or none when it may
    /// receive no key.
    pub(crate) fn for_server(&self, target: &Target) -> Option<KeysForServer> {
        let now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        let command = now.as_ref()?;
        let receives = |used: &&KeyInUse| used.servers.iter().any(|server| server.is(target));
        let used: Vec<&KeyInUse> = command.keys.iter().filter(receives).collect();
        let keys: Vec<_> = used.iter().map(|used| used.key.clone()).collect();
        (!keys.is_empty()).then(|| KeysForServer {
            keys,
            pushes: command.pushes,
            named_by_user: used.iter().any(|used| used.named_by == NamedBy::Policy),
            handshake: Some(Handshake(command.handshakes.each_holds.clone())),
            seen: Arc::clone(&command.seen),
            running: command.running.subscribe(),
        })
    }
}

impl KeysForServer {
    /// Notes that a program of the command did not accept Halter's certificate for `server`.
    pub(crate) fn note_turned_down(&self, server: &str) {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(seen) = seen.as_mut() else {
            return;
        };
        let noted = &mut seen.turned_down;
        if noted.iter().all(|turned_down| turned_down.server != server) {
            let names = self.keys.iter().map(|key| key.name().to_owned());
            noted.push(TurnedDown {
                server: server.to_owned(),
                keys: names.collect(),
            });
        }
    }

    /// Notes that a request with `method` for `target`, a path with its query, goes to `server` now.
    /// Its answer is noted with what this returns. None when it is too late to note it, and then the
    /// request must not go out.
    pub(crate) fn note_request(
        &self,
        server: &str,
        method: &str,
        target: &str,
    ) -> Option<NotedRequest> {
        let method = USUAL_METHODS
            .iter()
            .find(|usual| **usual == method)
            .unwrap_or(&"other");
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = seen.as_mut()?;
        let found = seen
            .requests
            .iter()
            .position(|noted| noted.server == server && noted.method == *method);
        let index = found.unwrap_or_else(|| {
            seen.requests.push(KeyRequests {
                server: server.to_owned(),
                method: (*method).to_owned(),
                requests: 0,
                statuses: Vec::new(),
                paths: Vec::new(),
            });
            seen.requests.len() - 1
        });
        let noted = &mut seen.requests[index];
        noted.requests = noted.requests.saturating_add(1);
        let path = without_query(target);
        if noted.paths.len() < PATHS_KEPT
            && noted.paths.iter().all(|known| without_query(known) != path)
        {
            noted.paths.push(target.to_owned());
        }
        Some(NotedRequest {
            seen: Arc::clone(&self.seen),
            index,
        })
    }

    /// Waits until the command that the keys were given to has ended.
    pub(crate) async fn command_ended(&self) {
        // Nothing is ever sent. The wait ends when the sender is dropped with the command's keys.
        while self.running.clone().changed().await.is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;
    use crate::held_key::LoginHeader;
    use crate::request_target::connect_target;

    #[tokio::test]
    async fn a_request_that_the_record_would_miss_must_not_go_out() {
        let sevens = |wanted: &mut [u8]| {
            wanted.fill(7);
            Ok(())
        };
        let made_up = "sHop-k3Y-aB4cD5eF6gH7iJ8k";
        let key = HeldKey::new("SHOP_KEY", made_up, LoginHeader::AnyUsual, sevens);
        let in_use = KeysInUse::default();
        in_use.start_command(
            vec![KeyInUse {
                key: key.expect("the key can have a stand-in"),
                servers: vec![KeyServer::read("api.shop.example").expect("the server is valid")],
                named_by: NamedBy::Policy,
            }],
            Pushes::Refused,
        );
        let target = connect_target("api.shop.example:443").expect("the target is valid");
        let mut keys = in_use.for_server(&target).expect("it is the key's server");
        keys.handshake = None;
        let ended = in_use.end_command().expect("the command was running");

        let in_time = keys.note_request("api.shop.example", "GET", "/orders/made-up-secret");
        assert!(in_time.is_some());
        let shown = format!("{ended:?}");
        assert!(!shown.contains("made-up-secret"), "{shown}");
        let clock = ManualClock::new(jiff::Timestamp::UNIX_EPOCH);
        assert_eq!(ended.seen(&clock).await.requests.len(), 1);
        let too_late = keys.note_request("api.shop.example", "DELETE", "/orders/7");
        assert!(too_late.is_none());
    }
}
