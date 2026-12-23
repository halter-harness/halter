//! Waits until everything in a bubblewrap sandbox has ended.

use std::pin::pin;

use tokio::net::unix::pipe::Receiver;

use crate::clock::Clock;
use crate::tool::shell::GRACE;
use crate::tool::shell::bubblewrap_run::read_all;

/// Waits, at most `GRACE`, until bubblewrap's first process inside has ended, once bubblewrap
/// itself has. bubblewrap wrote that process's id to `info`.
///
/// bubblewrap can exit as soon as the halter binary inside has, and the kernel then ends
/// the rest of the sandbox a moment later. Until it has, a process inside could still write
/// a protected path. The first process ends last, so its end means nothing is left.
pub(crate) async fn wait_until_gone(info: &mut Receiver, clock: &impl Clock) {
    let info = read_all(info, clock).await;
    let Some(pid) = first_process(&info) else {
        return;
    };
    let mut bound = pin!(clock.sleep(GRACE));
    tokio::select! {
        watched = until_ended(pid) => {
            // A process that could not be watched may still be running, so the whole
            // bound is waited out instead.
            if !watched {
                bound.await;
            }
        }
        () = &mut bound => {}
    }
}

/// The process id of bubblewrap's first process inside, from the JSON it wrote on the info
/// pipe. None when bubblewrap wrote nothing, which happens when it failed before the sandbox
/// was made.
fn first_process(info: &str) -> Option<i32> {
    let info: serde_json::Value = serde_json::from_str(info).ok()?;
    i32::try_from(info.get("child-pid")?.as_i64()?).ok()
}

/// Returns true once the process `pid` has ended, or at once when it has already gone. Returns
/// false when it cannot be watched, or has not ended within `GRACE`.
#[cfg(target_os = "linux")]
async fn until_ended(pid: i32) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::Errno;
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    let Some(pid) = Pid::from_raw(pid) else {
        return false;
    };
    let pidfd = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(pidfd) => pidfd,
        Err(Errno::SRCH) => return true,
        Err(_) => return false,
    };
    // The wait runs on a thread of its own, with its own bound, so a process id that the
    // kernel gave to another process meanwhile costs at most `GRACE` and never leaves a thread
    // waiting.
    let waited = tokio::task::spawn_blocking(move || {
        let Ok(bound) = Timespec::try_from(GRACE) else {
            return false;
        };
        let mut watch = [PollFd::new(&pidfd, PollFlags::IN)];
        // A pidfd turns readable when its process ends.
        matches!(poll(&mut watch, Some(&bound)), Ok(ready) if ready > 0)
    });
    waited.await.unwrap_or(false)
}

/// bubblewrap runs only on Linux, so there is never a process to wait for elsewhere.
#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unused_async,
    reason = "it stands in for the Linux version, which the caller awaits"
)]
async fn until_ended(_pid: i32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_process_is_read_from_bubblewraps_info() {
        let info = "{\n    \"child-pid\": 4242,\n    \"pid-namespace\": 4026532303\n}\n";
        assert_eq!(first_process(info), Some(4242));
    }

    #[test]
    fn info_without_a_process_id_names_none() {
        for info in [
            "",
            "{",
            "{}",
            "{\"child-pid\": \"4242\"}",
            "{\"child-pid\": 99999999999}",
        ] {
            assert_eq!(first_process(info), None, "{info}");
        }
    }
}
