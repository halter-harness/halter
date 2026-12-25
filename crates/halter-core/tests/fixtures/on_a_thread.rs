//! Runs what blocks a thread, such as opening a named pipe, beside a test that waits for it.

use std::time::Duration;

use tokio::sync::oneshot;

/// Runs `work` on a thread of its own and gives what it returns, or an error when it panics.
///
/// A test that stops waiting fails at once, and the thread is left. On tokio's own threads for
/// blocking work the test would never end, since its runtime waits for them.
pub(crate) fn on_a_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> oneshot::Receiver<T> {
    let (sender, receiver) = oneshot::channel();
    // Nobody hears the result when the test no longer waits.
    std::thread::spawn(move || sender.send(work()));
    receiver
}

#[test]
fn a_test_ends_though_the_work_it_gave_up_on_does_not() {
    let (_open, never) = std::sync::mpsc::channel::<()>();
    let (ends, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        let runtime = runtime.expect("the runtime starts");
        runtime.block_on(async { drop(on_a_thread(move || never.recv())) });
        drop(runtime);
        ends.send(())
    });
    assert_eq!(ended.recv_timeout(Duration::from_secs(3)), Ok(()));
}
