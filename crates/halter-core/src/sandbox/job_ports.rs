//! The ports that a background job serves on Linux, and the way from the computer and from other
//! sandboxes to them.
//!
//! A job has a network of its own. So Halter listens on the computer's own address, and on one Unix
//! socket for each port, and hands all of these to its program inside the job's sandbox. That
//! passes each connection on to the job's server. Nothing of it is left once the sandbox has ended.
//!
//! A command's sandbox shows a folder with the sockets of the ports that answer. Halter's program
//! inside it listens on the same ports there, and passes each connection on to the socket.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::fs;
use std::future::pending;
use std::io::{self, ErrorKind, IoSlice};
use std::mem::MaybeUninit;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream as StdUnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use tokio::sync::watch;

use crate::clock::Clock;
use crate::proxy::running_proxy::short_path;
use crate::sandbox::own_ports::{MemberPipes, OwnPorts};
use crate::tool::shell::STARTING;

/// How long Halter waits between two looks at who listens on a port on macOS.
const LOOK_PAUSE: Duration = Duration::from_millis(200);

/// How many ports one job may serve.
pub const MOST_PORTS: usize = 4;

/// How many listeners one port has: the Unix socket and the computer's two addresses.
const MOST_LISTENERS: usize = 3;

/// The addresses that a job's port is served at on the computer. No other machine reaches them.
const OWN_ADDRESSES: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::LOCALHOST),
    IpAddr::V6(Ipv6Addr::LOCALHOST),
];

/// Listens on `port` of the computer's own addresses.
///
/// # Errors
///
/// Fails with [`ErrorKind::AddrInUse`] when another program listens there on either of them, and
/// with the system's own error when the port can't be taken for another reason. A computer
/// without IPv6 is none.
fn listen_on(port: u16) -> io::Result<Vec<TcpListener>> {
    let mut listeners = Vec::new();
    for address in OWN_ADDRESSES {
        match TcpListener::bind(SocketAddr::new(address, port)) {
            Ok(listener) => listeners.push(listener),
            Err(error) if address.is_ipv6() && error.kind() != ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }
    }
    Ok(listeners)
}

/// Fails as [`listen_on`] does when a job could not serve `port` now. macOS lets a program take a port
/// of one address that another has of every address, so there [`ports_in_use`] says the rest.
///
/// [`ports_in_use`]: crate::sandbox::own_ports::ports_in_use
pub(crate) fn check_is_free(port: u16) -> io::Result<()> {
    // A process that Halter starts holds a copy of every open file until its program runs. With a
    // copy of this listener the port would be taken when the job wants it, and one from an earlier
    // job would make it look taken now. The lock guards no data.
    let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    listen_on(port).map(drop)
}

/// How Halter learns which ports of a job answer.
#[derive(Debug, Clone)]
pub(crate) enum AnsweringPorts {
    /// Its program in the job's Linux sandbox tells of each change.
    Told(watch::Receiver<BTreeSet<u16>>),
    /// It looks who listens on them, on macOS.
    Looked(Arc<OwnPorts>),
}

impl AnsweringPorts {
    /// Those that answer now. It is none when that can't be found out.
    pub(crate) async fn now(&self, clock: &impl Clock) -> Option<BTreeSet<u16>> {
        match self {
            AnsweringPorts::Told(answering) => Some(answering.borrow().clone()),
            AnsweringPorts::Looked(ports) => ports.answering(clock).await,
        }
    }

    /// Waits until all `count` of them answer at the same time. It never resolves once the job has
    /// ended.
    pub(crate) async fn all(self, count: usize, clock: &impl Clock) {
        match self {
            AnsweringPorts::Told(mut answering) => {
                let all_do = answering.wait_for(|answering| answering.len() == count);
                if all_do.await.is_err() {
                    pending::<()>().await;
                }
            }
            AnsweringPorts::Looked(ports) => {
                let all_do = |found: BTreeSet<u16>| found.len() == count;
                while !ports.answering(clock).await.is_some_and(all_do) {
                    clock.sleep(LOOK_PAUSE).await;
                }
            }
        }
    }
}

/// The folder with the sockets of a session's jobs. It is removed when this is dropped.
///
/// The one that commands see lies in it, and holds the sockets of the ports that answer. A socket
/// waits beside that one until its port does, and while the ports are closed.
#[derive(Debug)]
pub(crate) struct PortFolder(Arc<Sockets>);

/// The sockets of all ports that jobs serve, and which of them commands see.
#[derive(Debug)]
struct Sockets {
    folder: PathBuf,
    seen: Mutex<Seen>,
}

/// Which ports commands may see now.
#[derive(Debug, Default)]
struct Seen {
    /// Whether they see none, whatever answers.
    are_closed: bool,
    answering: BTreeSet<u16>,
}

impl Sockets {
    /// The folder that commands see.
    fn answering(&self) -> PathBuf {
        self.folder.join("answering")
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        // Each change to it is one step, so what a panicking thread left is still sound.
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves the socket of `port` to where commands see it.
    fn show(&self, port: u16) -> io::Result<()> {
        let port = port.to_string();
        fs::rename(self.folder.join(&port), self.answering().join(&port))
    }

    /// Moves the socket of `port` back to where it waits.
    fn hide(&self, port: u16) {
        let port = port.to_string();
        // It fails only when the file is gone, and no command reaches that.
        let _ = fs::rename(self.answering().join(&port), self.folder.join(&port));
    }

    /// Notes whether `port` answers from now on. Commands see it while it does, unless the ports are
    /// closed. Returns whether it answers, which it does not when it can't be shown.
    fn change(&self, port: u16, answers: bool) -> bool {
        let mut seen = self.seen();
        let answers = answers && (seen.are_closed || self.show(port).is_ok());
        if answers {
            seen.answering.insert(port);
        } else if seen.answering.remove(&port) && !seen.are_closed {
            self.hide(port);
        }
        answers
    }

    /// Hides every port from commands, also each that begins to answer.
    fn close(&self) {
        let mut seen = self.seen();
        if !seen.are_closed {
            seen.are_closed = true;
            seen.answering.iter().for_each(|port| self.hide(*port));
        }
    }

    /// Shows commands every port that answers again.
    fn open(&self) {
        let mut seen = self.seen();
        if seen.are_closed {
            seen.are_closed = false;
            for port in &seen.answering {
                // It fails only when the file is gone, and no command reaches that.
                let _ = self.show(*port);
            }
        }
    }

    /// Removes the socket of `port`.
    fn remove(&self, port: u16) {
        self.seen().answering.remove(&port);
        for folder in [&self.answering(), &self.folder] {
            // It is in one of the two.
            let _ = fs::remove_file(folder.join(port.to_string()));
        }
    }
}

impl PortFolder {
    /// Makes the folder at `path` anew, since one that a killed Halter left has sockets that nobody
    /// serves. When that fails, no job can serve a port, which [`PortFolder::listen`] then says.
    pub(crate) fn new(path: PathBuf) -> PortFolder {
        // It fails when none is there, and one that can't be removed shows below.
        let _ = fs::remove_dir_all(&path);
        let folder = PortFolder(Arc::new(Sockets {
            folder: path,
            seen: Mutex::default(),
        }));
        let mut only_this_user = fs::DirBuilder::new();
        only_this_user.recursive(true).mode(0o700);
        // As the comment on this function says.
        let _ = only_this_user.create(folder.answering());
        folder
    }

    /// The folder that commands see.
    pub(crate) fn answering(&self) -> PathBuf {
        self.0.answering()
    }

    /// Shows commands no port until [`PortFolder::open`], also none that begins to answer.
    pub(crate) fn close(&self) {
        self.0.close();
    }

    /// Shows commands every port that answers, now and from then on.
    pub(crate) fn open(&self) {
        self.0.open();
    }

    /// Listens on `ports` for one job.
    ///
    /// # Errors
    ///
    /// Fails, saying which port it is about, when one can't be had. Then none is.
    pub(crate) fn listen(&self, ports: &[u16]) -> io::Result<LedPorts> {
        let (outside, inside) = StdUnixStream::pair()?;
        outside.set_nonblocking(true)?;
        let mut served = ServedPorts {
            sockets: Arc::clone(&self.0),
            ports: Vec::new(),
            told: UnixStream::from_std(outside)?,
            answer: watch::Sender::new(BTreeSet::new()),
        };
        for port in ports {
            let about = |error: io::Error| {
                io::Error::new(error.kind(), format!("port {port} can't be used: {error}"))
            };
            let mut listeners: Vec<OwnedFd> = vec![served.socket(*port).map_err(about)?.into()];
            let own = listen_on(*port).map_err(about)?;
            listeners.extend(own.into_iter().map(OwnedFd::from));
            hand_over(served.told.as_fd(), *port, &listeners).map_err(about)?;
        }
        // No more are coming, which the program inside reads as the end of the list.
        rustix::net::shutdown(served.told.as_fd(), rustix::net::Shutdown::Write)?;
        Ok(LedPorts {
            served,
            inside: inside.into(),
        })
    }
}

impl Drop for PortFolder {
    fn drop(&mut self) {
        // Halter's own folder for temporary things holds what is left, and nobody listens there.
        let _ = fs::remove_dir_all(&self.0.folder);
    }
}

/// The ports of one job that is about to start.
#[derive(Debug)]
pub(crate) enum JobPorts {
    /// In a network of the job's own, on Linux.
    LedThrough(LedPorts),
    /// On the computer's own addresses, on macOS.
    OnTheComputer(Arc<OwnPorts>, MemberPipes),
}

impl JobPorts {
    /// How Halter learns which of them answer.
    pub(crate) fn answering(&self) -> AnsweringPorts {
        match self {
            JobPorts::LedThrough(led) => AnsweringPorts::Told(led.served.answers()),
            JobPorts::OnTheComputer(ports, _) => AnsweringPorts::Looked(Arc::clone(ports)),
        }
    }
}

/// The ports of a job on Linux that is about to start.
#[derive(Debug)]
pub(crate) struct LedPorts {
    /// Halter's side.
    pub(crate) served: ServedPorts,
    /// What Halter's program inside the job's sandbox gets as its standard input. The listeners wait
    /// in it.
    pub(crate) inside: OwnedFd,
}

/// Halter's side of the ports that one job serves. Dropping it closes them to commands. They are
/// free on the computer once the job's sandbox has ended.
#[derive(Debug)]
pub(crate) struct ServedPorts {
    sockets: Arc<Sockets>,
    ports: Vec<u16>,
    /// Where the program inside tells of each change.
    told: UnixStream,
    answer: watch::Sender<BTreeSet<u16>>,
}

impl ServedPorts {
    /// Makes the socket for `port`, which waits until the port answers.
    fn socket(&mut self, port: u16) -> io::Result<UnixListener> {
        let folder = fs::File::open(&self.sockets.folder)?;
        let path = self.sockets.folder.join(port.to_string());
        let listener = UnixListener::bind(short_path(&path, &folder))?;
        self.ports.push(port);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    }

    /// The ports that answer, now and from then on.
    pub(crate) fn answers(&self) -> watch::Receiver<BTreeSet<u16>> {
        self.answer.subscribe()
    }

    /// Shows commands each port once the job's server answers there, and takes it back when that
    /// stops. It never resolves.
    pub(crate) async fn follow(&mut self) -> Infallible {
        let mut change = [0; PortChange::BYTES];
        while self.told.read_exact(&mut change).await.is_ok() {
            let change = PortChange::read(change);
            if self.ports.contains(&change.port) {
                self.show(change);
            }
        }
        // The program inside has ended.
        self.close();
        pending().await
    }

    fn show(&self, change: PortChange) {
        let PortChange { port, answers } = change;
        let answers = self.sockets.change(port, answers);
        self.answer.send_modify(|answer| {
            if answers {
                answer.insert(port);
            } else {
                answer.remove(&port);
            }
        });
    }

    fn close(&mut self) {
        for port in std::mem::take(&mut self.ports) {
            self.sockets.remove(port);
        }
        self.answer.send_modify(BTreeSet::clear);
    }
}

impl Drop for ServedPorts {
    fn drop(&mut self) {
        self.close();
    }
}

/// What the program inside a job's sandbox says when a port begins to answer, or no longer does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortChange {
    /// The port.
    pub port: u16,
    /// Whether the job's server listens there.
    pub answers: bool,
}

impl PortChange {
    /// How many bytes stand for one change.
    pub const BYTES: usize = 3;

    /// The bytes that stand for it.
    pub fn bytes(self) -> [u8; PortChange::BYTES] {
        let [high, low] = self.port.to_be_bytes();
        [high, low, u8::from(self.answers)]
    }

    fn read([high, low, answers]: [u8; PortChange::BYTES]) -> PortChange {
        PortChange {
            port: u16::from_be_bytes([high, low]),
            answers: answers == 1,
        }
    }
}

/// Sends the `listeners` for `port` over `socket`. The system keeps them open while they wait there.
fn hand_over(socket: BorrowedFd<'_>, port: u16, listeners: &[OwnedFd]) -> io::Result<()> {
    let files: Vec<BorrowedFd<'_>> = listeners.iter().map(AsFd::as_fd).collect();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MOST_LISTENERS))];
    let mut attached = SendAncillaryBuffer::new(&mut space);
    if !attached.push(SendAncillaryMessage::ScmRights(&files)) {
        return Err(io::Error::other("it has too many listeners to hand over"));
    }
    let port = port.to_be_bytes();
    sendmsg(
        socket,
        &[IoSlice::new(&port)],
        &mut attached,
        SendFlags::empty(),
    )?;
    Ok(())
}

/// Takes the next port that Halter handed over on `socket`, with its listeners, the Unix socket's
/// first. Gives none after the last one. No program that this process starts inherits a listener.
///
/// # Errors
///
/// Fails when the socket can't be read.
#[cfg(target_os = "linux")]
pub fn take_over(socket: BorrowedFd<'_>) -> io::Result<Option<(u16, Vec<OwnedFd>)>> {
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};

    let mut port = [0; 2];
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MOST_LISTENERS))];
    let mut attached = RecvAncillaryBuffer::new(&mut space);
    let received = recvmsg(
        socket,
        &mut [io::IoSliceMut::new(&mut port)],
        &mut attached,
        RecvFlags::CMSG_CLOEXEC | RecvFlags::WAITALL,
    )?;
    if received.bytes == 0 {
        return Ok(None);
    }
    let listeners = attached.drain().filter_map(|message| match message {
        RecvAncillaryMessage::ScmRights(files) => Some(files),
        _ => None,
    });
    Ok(Some((
        u16::from_be_bytes(port),
        listeners.flatten().collect(),
    )))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io::Write;
    use std::net::TcpStream;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use super::*;
    use crate::sandbox::free_port::port;

    /// A folder for the sockets that no other test uses.
    fn scratch() -> PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-job-ports-{}-{}.ports",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        std::env::temp_dir().join(name)
    }

    fn names(folder: PathBuf) -> Vec<String> {
        let entries = fs::read_dir(folder).expect("the folder is there");
        let mut names: Vec<String> = entries
            .map(|entry| entry.expect("the folder can be read").file_name())
            .map(|name| name.into_string().expect("the name is text"))
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_socket_shows_only_while_its_port_answers() {
        let folder = PortFolder::new(scratch());
        let (first, second) = (port(), port());
        let LedPorts { mut served, inside } = folder.listen(&[first, second]).unwrap();
        let inside = StdUnixStream::from(inside);
        let mut answers = served.answers();
        assert_eq!(names(folder.answering()), [""; 0]);

        let tell = |mut inside: &StdUnixStream, port, answers| {
            let change = PortChange { port, answers };
            inside.write_all(&change.bytes()).unwrap();
        };
        // One that the job did not name changes nothing.
        tell(&inside, 1, true);
        tell(&inside, first, true);
        let shows = async |answers: &mut watch::Receiver<BTreeSet<u16>>, ports: &[u16]| {
            let ports = BTreeSet::from_iter(ports.iter().copied());
            answers.wait_for(|now| *now == ports).await.unwrap();
        };
        let checks = async {
            shows(&mut answers, &[first]).await;
            assert_eq!(names(folder.answering()), [first.to_string()]);
            tell(&inside, first, false);
            shows(&mut answers, &[]).await;
            assert_eq!(names(folder.answering()), [""; 0]);
            tell(&inside, first, true);
            tell(&inside, second, true);
            shows(&mut answers, &[first, second]).await;
            // The program inside ends.
            drop(inside);
            shows(&mut answers, &[]).await;
            assert_eq!(names(folder.0.folder.clone()), ["answering"]);
            assert_eq!(names(folder.answering()), [""; 0]);
        };
        tokio::select! {
            biased;
            never = served.follow() => match never {},
            () = checks => {}
        }
    }

    #[tokio::test]
    async fn no_port_shows_while_they_are_closed_and_each_that_answers_does_after_that() {
        let folder = PortFolder::new(scratch());
        let (first, second) = (port(), port());
        let LedPorts { served, inside: _ } = folder.listen(&[first, second]).unwrap();
        let answers = |port, answers| served.show(PortChange { port, answers });
        let sorted = |mut ports: Vec<u16>| {
            ports.sort_by_key(u16::to_string);
            Vec::from_iter(ports.iter().map(u16::to_string))
        };

        answers(first, true);
        folder.close();
        assert_eq!(names(folder.answering()), [""; 0]);
        answers(second, true);
        assert_eq!(names(folder.answering()), [""; 0]);
        // A start waits for its own ports also while the others are closed.
        assert_eq!(*served.answers().borrow(), BTreeSet::from([first, second]));
        folder.open();
        assert_eq!(names(folder.answering()), sorted(vec![first, second]));

        folder.close();
        answers(first, false);
        folder.open();
        assert_eq!(names(folder.answering()), [second.to_string()]);
        folder.close();
        drop(served);
        folder.open();
        assert_eq!(names(folder.answering()), [""; 0]);
    }

    #[tokio::test]
    async fn the_program_inside_takes_over_every_listener() {
        let folder = PortFolder::new(scratch());
        let ports = [port(), port()];
        let LedPorts { served, inside } = folder.listen(&ports).unwrap();
        let mut taken = Vec::new();
        while let Some((port, listeners)) = take_over(inside.as_fd()).unwrap() {
            let mut listeners = listeners.into_iter();
            let socket = UnixListener::from(listeners.next().unwrap());
            let own = TcpListener::from(listeners.next().unwrap());
            StdUnixStream::connect(folder.0.folder.join(port.to_string())).unwrap();
            socket.accept().unwrap();
            TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            own.accept().unwrap();
            let flags = rustix::io::fcntl_getfd(&own).unwrap();
            assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
            taken.push(port);
        }
        assert_eq!(taken, ports);
        drop(served);
        assert_eq!(names(folder.0.folder.clone()), ["answering"]);
    }

    #[tokio::test]
    async fn no_port_is_kept_when_one_of_them_is_taken() {
        let folder = PortFolder::new(scratch());
        let theirs = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let (free, taken) = (port(), theirs.local_addr().unwrap().port());
        let error = folder.listen(&[free, taken]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AddrInUse);
        assert!(
            error
                .to_string()
                .contains(&format!("port {taken} can't be used"))
        );
        assert_eq!(names(folder.0.folder.clone()), ["answering"]);
        // A process that another test starts just then holds a copy of the listener until its program
        // runs.
        let is_free = async {
            while check_is_free(free).is_err() {
                tokio::task::yield_now().await;
            }
        };
        let limit = Duration::from_secs(3);
        tokio::time::timeout(limit, is_free).await.unwrap();
        assert_eq!(
            check_is_free(taken).map_err(|error| error.kind()),
            Err(ErrorKind::AddrInUse)
        );
    }

    #[test]
    fn a_port_is_looked_at_only_while_halter_starts_no_program() {
        let port = port();
        let started = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let starting = STARTING.lock().unwrap();
            scope.spawn(|| {
                check_is_free(port).unwrap();
                assert!(started.load(Ordering::SeqCst));
            });
            Command::new("true").status().unwrap();
            started.store(true, Ordering::SeqCst);
            drop(starting);
        });
    }

    #[test]
    fn a_folder_that_a_killed_halter_left_is_emptied_and_only_this_user_gets_in() {
        let path = scratch();
        fs::create_dir_all(path.join("answering")).unwrap();
        drop(UnixListener::bind(path.join("answering/5173")).unwrap());
        let folder = PortFolder::new(path.clone());
        assert_eq!(names(folder.answering()), [""; 0]);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        drop(folder);
        assert!(!path.exists());
    }
}
