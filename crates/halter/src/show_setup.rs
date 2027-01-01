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

/// The tool, and what opens its pages. The screen opens them with the same one, so both know which
/// pages are open.
pub(crate) type ShowSetup = (AddedTool, Arc<PageBrowser>);

/// The tool for a new session in `session_folder` whose commands start in `workspace`. Only a session
/// with a folder for pages has it, which is one at the terminal in Halter's sandbox.
pub(crate) fn show_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    workspace: &Path,
    session_folder: &Path,
) -> Option<ShowSetup> {
    let sandbox = sandbox?;
    let browser = Arc::new(PageBrowser::of_the_session(sandbox)?);
    show_with(browser, sandbox, workspace, session_folder)
}

fn show_with(
    browser: Arc<PageBrowser>,
    sandbox: &SessionSandbox,
    workspace: &Path,
    session_folder: &Path,
) -> Option<ShowSetup> {
    let store = browser.store();
    let tool = show_tool(
        sandbox,
        workspace,
        session_folder,
        store,
        browser.clone(),
        SystemClock,
    )?;
    Some((tool, browser))
}

/// The tool that a session which began as `manifest` says can still use, when a `person` at the
/// terminal can open pages with its key. One that began without it gets none, since its model was
/// never told of it. `browser` is the one that opened the session's pages until now, if any.
pub(crate) fn show_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    manifest: &Manifest,
    session_folder: &Path,
    person: &PersonAt,
    browser: Option<Arc<PageBrowser>>,
) -> Option<ShowSetup> {
    if !is_offered(manifest) || *person != PersonAt::Terminal {
        return None;
    }
    let (sandbox, workspace) = (sandbox?, Path::new(&manifest.workspace));
    match browser {
        Some(browser) => show_with(browser, sandbox, workspace, session_folder),
        None => show_for_a_new_session(Some(sandbox), workspace, session_folder),
    }
}
