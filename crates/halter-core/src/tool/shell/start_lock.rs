//! The lock that lets one shell at a time make pipes and start processes.

use std::sync::Mutex;

/// What `STARTING` guards. Nothing else can make one, so a guard of it shows that the lock is held.
pub(crate) struct Starting(());

/// Held while a shell makes its pipes and starts its processes.
///
/// On macOS a new pipe is made first and marked close-on-exec a moment later. A process
/// started by another thread in that moment inherits the pipe, and a long-lived one, such as
/// another command's `sleep`, then holds this command's output open long after it ends. The
/// standard library waits on such a pipe for a process to start, so a start can also never return.
/// Making pipes and starting processes one shell at a time closes that gap between shells. Linux
/// makes a pipe close-on-exec in one step and needs no lock, but it is taken there too: it costs
/// only the time of a spawn, and one rule for both is simpler to trust. In the bubblewrap sandbox
/// the lock also covers working out bubblewrap's arguments, which name the pipes' numbers.
pub(crate) static STARTING: Mutex<Starting> = Mutex::new(Starting(()));
