//! A session's proxy running on a thread of its own, so a slow name lookup or a busy tunnel
//! never holds up the session.

use std::fs;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::runtime::Runtime;
use tokio::sync::oneshot;

use crate::clock::SystemClock;
use crate::host_rule::{BadHost, HostRule};
use crate::network_log::NetworkLog;
use crate::network_use::NetworkUse;
use crate::proxy::certificates::{CertificateAuthority, TrustedServers};
use crate::proxy::keys_in_use::KeysInUse;
use crate::proxy::listener::ProxyListener;
use crate::proxy::opened_tunnel::TunnelOpener;
use crate::proxy::password::ProxyPassword;
use crate::proxy::public_hosts::PublicHosts;
use crate::proxy::{MOST_CONNECTIONS, Proxy, system_lookup};

/// How long a stopping proxy waits for its name lookups before it leaves them.
const SHUTDOWN_TIME_LIMIT: Duration = Duration::from_millis(100);

/// The proxy of a running session, listening on a port of the loopback address or on a Unix
/// socket. Dropping it stops the proxy, closes every connection through it and waits for its
/// thread to end.
#[derive(Debug)]
pub struct RunningProxy {
    log: Arc<NetworkLog>,
    rule: Arc<RwLock<HostRule>>,
    opener: Arc<OnceLock<TunnelOpener>>,
    socket: Option<MadeSocket>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl RunningProxy {
    /// Starts a proxy that lets commands through to the hosts `rule` allows, on a free port of
    /// the loopback address, and returns it with the port.
    ///
    /// # Errors
    ///
    /// Fails when no port can be had or the thread or its runtime cannot start.
    pub fn on_port(rule: HostRule) -> io::Result<(RunningProxy, u16)> {
        RunningProxy::listening_on_port(shared(rule), None)
    }

    /// As `on_port`, for the one server that is given `password`. A client that does not send it
    /// reaches no host. Every program of every user on the machine can connect to the port.
    ///
    /// # Errors
    ///
    /// Fails when `on_port` does.
    pub fn on_port_with_password(
        rule: HostRule,
        password: ProxyPassword,
    ) -> io::Result<(RunningProxy, u16)> {
        RunningProxy::listening_on_port(shared(rule), Some(password))
    }

    /// Another proxy under the rule of this one, on a free port of its own. It counts the hosts it
    /// lets through and turns away by itself. A host that is allowed later for one of the two is
    /// allowed for both.
    pub(crate) fn another_on_port(&self) -> io::Result<(RunningProxy, u16)> {
        RunningProxy::listening_on_port(Arc::clone(&self.rule), None)
    }

    /// As `another_on_port`, on a Unix socket made at `socket` as `at_socket` makes one.
    pub(crate) fn another_at_socket(&self, socket: &Path) -> io::Result<RunningProxy> {
        RunningProxy::listening_at(Arc::clone(&self.rule), None, socket)
    }

    fn listening_on_port(
        rule: Arc<RwLock<HostRule>>,
        password: Option<ProxyPassword>,
    ) -> io::Result<(RunningProxy, u16)> {
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let runtime = runtime()?;
        let listener = {
            let _inside = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let log = Arc::new(NetworkLog::default());
        let mut proxy = Proxy::sharing(
            rule,
            SystemClock,
            system_lookup,
            MOST_CONNECTIONS,
            Arc::clone(&log),
        );
        if let Some(password) = password {
            proxy = proxy.asking_for(password);
        }
        let (rule, opener) = (proxy.rule(), proxy.opener());
        let (stop, thread) = serve_on_thread(runtime, proxy, listener)?;
        let proxy = RunningProxy {
            log,
            rule,
            opener,
            socket: None,
            stop: Some(stop),
            thread: Some(thread),
        };
        Ok((proxy, port))
    }

    /// Starts a proxy that lets commands through to the hosts `rule` allows, listening on a
    /// Unix socket made at `socket`, which only this user can connect to. A socket left there
    /// by a proxy that was killed is replaced. The socket is removed when the proxy is dropped,
    /// unless something else has taken its place by then.
    ///
    /// # Errors
    ///
    /// Fails when a proxy still answers at `socket`, as when another Halter process runs the
    /// same session, when something other than a socket is there, or when the socket cannot be
    /// made or the thread or its runtime cannot start.
    pub fn at_socket(rule: HostRule, socket: &Path) -> io::Result<RunningProxy> {
        RunningProxy::listening_at(shared(rule), None, socket)
    }

    /// As `at_socket`, for the one server that is given `password`. A client that does not send
    /// it reaches no host.
    ///
    /// # Errors
    ///
    /// Fails when `at_socket` does.
    pub fn at_socket_with_password(
        rule: HostRule,
        password: ProxyPassword,
        socket: &Path,
    ) -> io::Result<RunningProxy> {
        RunningProxy::listening_at(shared(rule), Some(password), socket)
    }

    fn listening_at(
        rule: Arc<RwLock<HostRule>>,
        password: Option<ProxyPassword>,
        socket: &Path,
    ) -> io::Result<RunningProxy> {
        let folder = socket.parent().unwrap_or(Path::new("/"));
        let folder = fs::File::open(folder)?;
        let short = short_path(socket, &folder);
        if fs::symlink_metadata(socket).is_ok_and(|found| found.file_type().is_socket()) {
            if std::os::unix::net::UnixStream::connect(&short).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("a proxy is already running at {}", socket.display()),
                ));
            }
            fs::remove_file(socket)?;
        }
        let listener = std::os::unix::net::UnixListener::bind(&short)?;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
        let made = fs::symlink_metadata(socket)?;
        listener.set_nonblocking(true)?;
        let runtime = runtime()?;
        let listener = {
            let _inside = runtime.enter();
            tokio::net::UnixListener::from_std(listener)?
        };
        let log = Arc::new(NetworkLog::default());
        let mut proxy = Proxy::sharing(
            rule,
            SystemClock,
            system_lookup,
            MOST_CONNECTIONS,
            Arc::clone(&log),
        );
        if let Some(password) = password {
            proxy = proxy.asking_for(password);
        }
        let (rule, opener) = (proxy.rule(), proxy.opener());
        let (stop, thread) = serve_on_thread(runtime, proxy, listener)?;
        Ok(RunningProxy {
            log,
            rule,
            opener,
            socket: Some(MadeSocket {
                path: socket.to_owned(),
                device: made.dev(),
                inode: made.ino(),
            }),
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

fn shared(rule: HostRule) -> Arc<RwLock<HostRule>> {
    Arc::new(RwLock::new(rule))
}

/// The socket a proxy made, and which file it is, so that only that file is removed.
#[derive(Debug)]
struct MadeSocket {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl MadeSocket {
    /// Removes the socket if it is still the one this proxy made.
    fn remove(&self) {
        let still_ours = fs::symlink_metadata(&self.path)
            .is_ok_and(|found| found.dev() == self.device && found.ino() == self.inode);
        if still_ours {
            // A socket left behind is replaced when the next proxy starts at the same path.
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A short path to `socket` through `folder`, the open folder that holds it. A socket's path
/// must fit in about 100 bytes, and Halter's home may lie deeper than that; the path through
/// this process's open file for the folder is short wherever the folder is.
#[cfg(target_os = "linux")]
pub(crate) fn short_path(socket: &Path, folder: &fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    // A path with no file name gives the folder's own path, which then fails to bind.
    let name = socket.file_name().unwrap_or_default();
    PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd())).join(name)
}

/// `socket` itself: only Linux gives an open folder a path of its own.
#[cfg(not(target_os = "linux"))]
pub(crate) fn short_path(socket: &Path, _folder: &fs::File) -> PathBuf {
    socket.to_owned()
}

fn runtime() -> io::Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Serves `listener` on a thread of its own until the returned sender is used or dropped.
fn serve_on_thread<L, F>(
    runtime: Runtime,
    proxy: Proxy<SystemClock, L>,
    listener: impl ProxyListener + 'static,
) -> io::Result<(oneshot::Sender<()>, JoinHandle<()>)>
where
    L: Fn(String, u16) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = io::Result<Vec<IpAddr>>> + Send + 'static,
{
    let (stop, stopped) = oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("halter-proxy".to_owned())
        .spawn(move || {
            runtime.block_on(async move {
                // A dropped sender stops the proxy as a sent stop does.
                let stop = async {
                    let _ = stopped.await;
                };
                proxy.serve(listener, stop).await;
            });
            // A name lookup runs on a blocking thread and cannot be cut short, so the end of a
            // session does not wait for one to finish.
            runtime.shutdown_timeout(SHUTDOWN_TIME_LIMIT);
        })?;
    Ok((stop, thread))
}

impl RunningProxy {
    /// Starts counting the hosts for a new command. A request still being answered for the
    /// last command is left out of the new count.
    pub fn start_command(&self) {
        self.log.start_command();
    }

    /// The hosts this proxy let through and turned away for the command now counted. The
    /// count is empty afterwards.
    pub fn take_network_use(&self) -> NetworkUse {
        self.log.take()
    }

    /// The hosts seen for the command now counted, for somebody who looks while it runs.
    pub(crate) fn log(&self) -> Arc<NetworkLog> {
        Arc::clone(&self.log)
    }

    /// Lets later requests through to `host`, written as a policy's allowed host, for the
    /// rest of the session. A refused host of the policy still wins over it.
    ///
    /// # Errors
    ///
    /// Fails when `host` does not read as an allowed host does.
    pub fn allow_host(&self, host: &str) -> Result<(), BadHost> {
        self.rule
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .allow(host)
    }

    /// Fills in the keys of commands from now on, as [`Proxy::filling_in`] says, and returns where a
    /// command's keys go. Called once for a proxy. Proxies that share its rule fill in none.
    pub(crate) fn fill_in_keys(
        &self,
        authority: CertificateAuthority,
        trusted: TrustedServers,
    ) -> Arc<KeysInUse> {
        let keys = Arc::new(KeysInUse::default());
        let opener = TunnelOpener {
            keys: Arc::clone(&keys),
            authority: Arc::new(authority),
            trusted,
        };
        let first = self.opener.set(opener);
        assert!(first.is_ok(), "a session sets up its keys once");
        keys
    }

    /// The public hosts of the rule, to change while the proxy runs.
    pub(crate) fn public_hosts(&self) -> PublicHosts {
        PublicHosts::of(Arc::clone(&self.rule))
    }

    /// Lets later requests through to the hosts in `recorded` and to no other that `allow_host`
    /// let through. A host that the user took back stays refused. A request already under way
    /// goes on.
    pub fn allow_only_hosts(&self, recorded: &[String]) {
        self.rule
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .allow_only(recorded);
    }
}

impl Drop for RunningProxy {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            // The thread may have ended already, and then there is nothing to stop.
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            // A panic on the proxy's thread is a bug that has already been printed; the
            // session is ending either way.
            let _ = thread.join();
        }
        if let Some(socket) = self.socket.take() {
            socket.remove();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "halter-running-proxy-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("the temporary folder is writable");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn rule() -> HostRule {
        HostRule::new(&[], &[]).expect("an empty rule is valid")
    }

    #[test]
    fn a_socket_left_by_a_killed_proxy_is_replaced() {
        let scratch = Scratch::new();
        let socket = scratch.0.join("s1.proxy");
        drop(UnixListener::bind(&socket).unwrap());
        let _proxy = RunningProxy::at_socket(rule(), &socket).unwrap();
        assert!(UnixStream::connect(&socket).is_ok());
    }

    #[test]
    fn a_proxy_that_still_answers_is_left_running() {
        let scratch = Scratch::new();
        let socket = scratch.0.join("s1.proxy");
        let _first = RunningProxy::at_socket(rule(), &socket).unwrap();
        let second = RunningProxy::at_socket(rule(), &socket);
        assert_eq!(second.unwrap_err().kind(), io::ErrorKind::AddrInUse);
        assert!(UnixStream::connect(&socket).is_ok());
    }

    #[test]
    fn a_file_that_is_not_a_socket_is_kept() {
        let scratch = Scratch::new();
        let socket = scratch.0.join("s1.proxy");
        fs::write(&socket, "made-up notes").unwrap();
        assert!(RunningProxy::at_socket(rule(), &socket).is_err());
        assert_eq!(fs::read_to_string(&socket).unwrap(), "made-up notes");
    }

    #[test]
    fn two_proxies_under_one_rule_count_apart_and_open_a_host_together() {
        let scratch = Scratch::new();
        let first = RunningProxy::at_socket(rule(), &scratch.0.join("s1.proxy")).unwrap();
        let socket = scratch.0.join("s1.job-1.proxy");
        let second = first.another_at_socket(&socket).unwrap();
        let mut client = UnixStream::connect(&socket).unwrap();
        client
            .write_all(b"CONNECT uploads.example:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        assert_eq!(second.take_network_use().refused.len(), 1);
        assert_eq!(first.take_network_use(), NetworkUse::default());

        first.allow_host("uploads.example").unwrap();
        let allowed = second.public_hosts().allowed_in_session();
        assert_eq!(allowed, ["uploads.example"]);
    }

    #[test]
    fn only_this_user_can_connect() {
        let scratch = Scratch::new();
        let socket = scratch.0.join("s1.proxy");
        let _proxy = RunningProxy::at_socket(rule(), &socket).unwrap();
        let mode = fs::metadata(&socket).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_socket_deeper_than_a_socket_path_allows_still_listens() {
        let scratch = Scratch::new();
        let folder = scratch.0.join("a-folder-name-long-enough".repeat(5));
        fs::create_dir_all(&folder).unwrap();
        let socket = folder.join("s1.proxy");
        assert!(socket.as_os_str().len() > 108);
        let _proxy = RunningProxy::at_socket(rule(), &socket).unwrap();
        let open = fs::File::open(&folder).unwrap();
        assert!(UnixStream::connect(short_path(&socket, &open)).is_ok());
    }

    #[test]
    fn a_dropped_proxy_leaves_a_socket_that_took_its_place() {
        let scratch = Scratch::new();
        let socket = scratch.0.join("s1.proxy");
        let proxy = RunningProxy::at_socket(rule(), &socket).unwrap();
        fs::remove_file(&socket).unwrap();
        let _other = UnixListener::bind(&socket).unwrap();
        drop(proxy);
        assert!(UnixStream::connect(&socket).is_ok());
    }

    #[test]
    fn a_dropped_proxy_removes_its_socket() {
        let scratch = Scratch::new();
        let socket = scratch.0.join("s1.proxy");
        drop(RunningProxy::at_socket(rule(), &socket).unwrap());
        assert!(fs::symlink_metadata(&socket).is_err());
    }
}
