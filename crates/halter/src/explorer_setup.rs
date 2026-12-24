//! The tool with which the model of a session at the terminal asks explorers about the code.

use halter_core::added_tool::AddedTool;
use halter_core::explorer::{EXPLORE, explore_tool};
use halter_core::helper::SharedModel;
use halter_core::manifest::Manifest;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::Profile;
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::sandbox_choice::setting_of;

/// The tool for a new session, or none unless `policy` switches it on. It is there only at the
/// terminal, and only in the sandbox, which is what keeps an explorer from changing files. Its
/// explorers call the session's model, which `profile` names.
///
/// Fails when that model can't be set up.
pub(crate) fn explorer(
    policy: &Policy,
    profile: &Profile,
    model: &Adapter,
    sandbox: Option<&SessionSandbox>,
    session: &ForSession<'_>,
    person: &PersonAt,
) -> Result<Option<AddedTool>, Outcome> {
    if !policy.explore || !matches!(person, PersonAt::Terminal) || sandbox.is_none() {
        return Ok(None);
    }
    let own = model
        .another(&profile.model, session, person)
        .map_err(Outcome::CannotRun)?;
    Ok(Some(explore_tool(profile.clone(), SharedModel::new(own))))
}

/// The tool that the session of `manifest` can still use, by the policy as it is now. One that
/// began without the tool gets none, since its model was never told of it.
pub(crate) fn explorer_for_a_resume(
    policy: &Policy,
    manifest: &Manifest,
    model: &Adapter,
    sandbox: Option<&SessionSandbox>,
    person: &PersonAt,
) -> Result<Option<AddedTool>, Outcome> {
    let had_it = manifest.tools.iter().any(|spec| spec.name == EXPLORE);
    if !had_it {
        return Ok(None);
    }
    let session = ForSession::of(&manifest.session_id, setting_of(sandbox));
    explorer(policy, &manifest.profile, model, sandbox, &session, person)
}
