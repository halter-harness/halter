//! A session's proxy running on a thread of its own, so a slow name lookup or a busy tunnel
//! never holds up the session.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::runtime::Runtime;
use tokio::sync::oneshot;

use crate::clock::SystemClock;
use crate::host_rule::HostRule;
use crate::proxy::listener::ProxyListener;
use crate::proxy::{MOST_CONNECTIONS, Proxy, system_lookup};

/// How long a stopping proxy waits for its name lookups before it leaves them.
const SHUTDOWN_TIME_LIMIT: Duration = Duration::from_millis(100);

/// The proxy of a running session, listening on a port of the loopback address or on a Unix
/// socket. Dropping it stops the proxy, closes every connection through it and waits for its
/// thread to end.
#[derive(Debug)]
pub struct RunningProxy {
    socket: Option<PathBuf>,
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
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let runtime = runtime()?;
        let listener = {
            let _inside = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let (stop, thread) = serve_on_thread(runtime, rule, listener)?;
        let proxy = RunningProxy {
            socket: None,
            stop: Some(stop),
            thread: Some(thread),
        };
        Ok((proxy, port))
    }

    /// Starts a proxy that lets commands through to the hosts `rule` allows, listening on a
    /// Unix socket made at `socket`, which only this user can connect to. A socket left there
    /// by a proxy that was killed is replaced. The socket is removed when the proxy is dropped.
    ///
    /// # Errors
    ///
    /// Fails when the socket cannot be made or the thread or its runtime cannot start.
    pub fn at_socket(rule: HostRule, socket: &Path) -> io::Result<RunningProxy> {
        if fs::symlink_metadata(socket).is_ok_and(|found| found.file_type().is_socket()) {
            fs::remove_file(socket)?;
        }
        let listener = std::os::unix::net::UnixListener::bind(socket)?;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        let runtime = runtime()?;
        let listener = {
            let _inside = runtime.enter();
            tokio::net::UnixListener::from_std(listener)?
        };
        let (stop, thread) = serve_on_thread(runtime, rule, listener)?;
        Ok(RunningProxy {
            socket: Some(socket.to_owned()),
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

fn runtime() -> io::Result<Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Serves `listener` on a thread of its own until the returned sender is used or dropped.
fn serve_on_thread(
    runtime: Runtime,
    rule: HostRule,
    listener: impl ProxyListener,
) -> io::Result<(oneshot::Sender<()>, JoinHandle<()>)> {
    let (stop, stopped) = oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("halter-proxy".to_owned())
        .spawn(move || {
            runtime.block_on(async move {
                let proxy = Proxy::new(rule, SystemClock, system_lookup, MOST_CONNECTIONS);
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
            // A socket left behind is replaced when the next proxy starts at the same path.
            let _ = fs::remove_file(socket);
        }
    }
}
