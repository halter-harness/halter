//! Runs async work from code that is not async, before a session's own runtime starts.

/// Runs `work` to its end on a runtime of its own, on this thread, so that every sandbox it
/// starts is tied to a thread that waits for it. Fails when no runtime can be made.
pub(crate) fn wait_here<T>(work: impl Future<Output = T>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    Ok(runtime.block_on(work))
}
