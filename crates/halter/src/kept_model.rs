//! Keeps the model that the user picked for new sessions.

use std::path::Path;

use halter_core::changed_profile::ChangedProfile;
use halter_core::clock::SystemClock;
use halter_core::saved_model::{Saved, save_model};
use tokio::runtime::Handle;

use crate::model_catalog::as_written;

/// Makes the model of `change` the one that the profile at `file` starts new sessions with, or
/// says why it could not. What a catalog filled in stays out of the file, so that new sessions get
/// the newest prices. It waits on `runtime`, so it can't be called from there.
pub(crate) fn keep_for_new_sessions(
    runtime: &Handle,
    change: &ChangedProfile,
    file: &Path,
) -> Result<Saved, String> {
    let written = as_written(&change.settings, change.defaults.as_ref());
    let window = change.settings.model.window_tokens;
    let saved = runtime.block_on(save_model(file, &written, window, &SystemClock));
    saved.map_err(|why| format!("The model holds in this session only, since {why}."))
}
