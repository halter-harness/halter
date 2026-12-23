//! What a headless session tells the user before it starts.

use crate::text_log::shown;

/// Prints `warnings` on standard error before the session starts.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_before_the_start(warnings: &[String]) {
    for warning in warnings {
        eprintln!("halter: {}", shown(warning));
    }
}
