//! Runs async work from code that is not async, before a session's own runtime starts.

/// Runs `work` to its end on a runtime of its own, on this thread, so that every sandbox it
/// starts is tied to a thread that waits for it. What `work` left on the runtime's own threads, such
/// as the reading of a large file, is not waited for. Fails when no runtime can be made.
pub(crate) fn wait_here<T>(work: impl Future<Output = T>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    let ended = runtime.block_on(work);
    runtime.shutdown_background();
    Ok(ended)
}

/// Runs `work`, which keeps its thread busy, on a thread of its own, so that this one can still
/// hear a signal. The thread goes on when this is dropped, since nothing can end it. Fails when
/// `work` panics.
pub(crate) async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (send, done) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        // Nobody listens any more once this was dropped.
        let _ = send.send(work());
    });
    done.await.map_err(|error| error.to_string())
}
