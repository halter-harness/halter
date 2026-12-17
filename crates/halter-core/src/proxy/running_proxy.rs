//! A session's proxy running on a thread of its own, so a slow name lookup or a busy tunnel
//! never holds up the session.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::oneshot;

use crate::clock::SystemClock;
use crate::host_rule::HostRule;
use crate::proxy::{MOST_CONNECTIONS, Proxy, system_lookup};

/// How long a stopping proxy waits for its name lookups before it leaves them.
const SHUTDOWN_TIME_LIMIT: Duration = Duration::from_millis(100);

/// The proxy of a running session, listening on a port of the loopback address. Dropping it
/// stops the proxy, closes every connection through it and waits for its thread to end.
#[derive(Debug)]
pub struct RunningProxy {
    port: u16,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl RunningProxy {
    /// Starts a proxy that lets commands through to the hosts `rule` allows, on a free port of
    /// the loopback address.
    ///
    /// # Errors
    ///
    /// Fails when no port can be had or the thread or its runtime cannot start.
    pub fn start(rule: HostRule) -> io::Result<RunningProxy> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        // A tokio listener is made inside its runtime.
        let listener = {
            let _inside = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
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
                // A name lookup runs on a blocking thread and cannot be cut short, so the end
                // of a session does not wait for one to finish.
                runtime.shutdown_timeout(SHUTDOWN_TIME_LIMIT);
            })?;
        Ok(RunningProxy {
            port,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// The port on the loopback address that commands reach the proxy at.
    pub fn port(&self) -> u16 {
        self.port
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
    }
}
