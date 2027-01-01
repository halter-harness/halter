//! Which sessions get the tool that shows the user a document as a page.

use std::path::Path;
use std::sync::Arc;

use halter_core::added_tool::AddedTool;
use halter_core::clock::SystemClock;
use halter_core::manifest::Manifest;
use halter_core::person_at::PersonAt;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::show_tool::{is_offered, show_tool};

use crate::ui::page_browser::PageBrowser;

/// The tool for a new session in `session_folder` whose commands start in `workspace`. Only a session
/// with a folder for pages has it, which is one at the terminal in Halter's sandbox.
pub(crate) fn show_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    workspace: &Path,
    session_folder: &Path,
) -> Option<AddedTool> {
    let sandbox = sandbox?;
    let browser = PageBrowser::of_the_session(sandbox)?;
    let store = browser.store();
    let browser = Arc::new(browser);
    show_tool(
        sandbox,
        workspace,
        session_folder,
        store,
        browser,
        SystemClock,
    )
}

/// The tool that a session which began as `manifest` says can still use, when a `person` at the
/// terminal can open pages with its key. One that began without it gets none, since its model was
/// never told of it.
pub(crate) fn show_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    manifest: &Manifest,
    session_folder: &Path,
    person: &PersonAt,
) -> Option<AddedTool> {
    let workspace = Path::new(&manifest.workspace);
    (is_offered(manifest) && *person == PersonAt::Terminal)
        .then(|| show_for_a_new_session(sandbox, workspace, session_folder))
        .flatten()
}
