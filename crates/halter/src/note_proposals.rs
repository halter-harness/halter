//! The tool with which the model of a session at the terminal proposes notes about the project.

use std::fmt::Debug;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::{
    AddedTool, CallEnding, OwnTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use halter_core::clock::{Clock, SystemClock};
use halter_core::manifest::Manifest;
use halter_core::notes::{PROPOSE_NOTE, Proposal};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::tool_word::ToolWord;
use serde_json::Value;

use crate::notes_setup::granted_values;
use crate::project_notes::ProjectNotes;

/// How long one proposal may take, which is far more than a line in a file needs.
const CALL_LIMIT: Duration = Duration::from_secs(10);

/// What the model is told of a note that was written.
const PROPOSED: &str = "The note waits for the user, who reads it in /notes and keeps it or \
    discards it. Until they keep it, no session is sent it.";

/// The tool for the session `session_id` in `workspace`, or none when the user switched it off,
/// when Halter adds no sandbox, or when nobody is at the terminal, where notes are read.
pub(crate) fn note_proposals(
    policy: &Policy,
    workspace: &Path,
    sandbox: Option<&SessionSandbox>,
    session_id: &str,
    person: &PersonAt,
) -> Option<AddedTool> {
    let is_read_there = match person {
        PersonAt::Terminal => true,
        PersonAt::Nowhere | PersonAt::Editor(_) | PersonAt::PerhapsEditor(_) => false,
    };
    if !is_read_there || !policy.extensions.notes.propose || sandbox.is_none() {
        return None;
    }
    // With no home folder for Halter there is nowhere to keep a note.
    let notes = ProjectNotes::new(workspace, granted_values(sandbox)).ok()?;
    Some(tool(NoteProposals {
        notes: Arc::new(notes),
        session_id: session_id.to_owned(),
        clock: SystemClock,
    }))
}

/// The tool that the session `session_id`, which began as `manifest` says, can still use. One that
/// began without the tool gets none, since the model was never told of it.
pub(crate) fn note_proposals_for_a_resume(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    manifest: &Manifest,
    session_id: &str,
    person: &PersonAt,
) -> Option<AddedTool> {
    let workspace = Path::new(&manifest.workspace);
    let mut offered = manifest.tools.iter();
    let had_it = offered.any(|spec| spec.name == PROPOSE_NOTE);
    note_proposals(policy, workspace, sandbox, session_id, person).filter(|_| had_it)
}

fn tool<C: Clock + Debug + 'static>(proposals: NoteProposals<C>) -> AddedTool {
    AddedTool {
        spec: Proposal::tool_spec(),
        server: None,
        own: Some(OwnTool::ProposeNote),
        // The question comes later, in /notes, where the user has the time to read it.
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Tool(Arc::new(proposals)),
    }
}

/// Writes the notes that one session's model proposes.
#[derive(Debug)]
struct NoteProposals<C> {
    notes: Arc<ProjectNotes>,
    session_id: String,
    clock: C,
}

impl<C: Clock + Debug> RunTool for NoteProposals<C> {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        input: &'a Value,
        _limit: Duration,
        _stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let ending = match Proposal::read(input) {
                Err(why) => CallEnding::NotSent { why },
                Ok(proposal) => self.written(proposal).await,
            };
            ToolAnswer {
                ending,
                files: Vec::new(),
                outside_text: false,
                addresses: Vec::new(),
                network: None,
            }
        })
    }
}

impl<C: Clock> NoteProposals<C> {
    /// Writes `proposal` and says what came of it. It is a line on the local disk and waits for no
    /// other process, so nothing cuts it short: a write given up on could still be there later.
    async fn written(&self, proposal: Proposal) -> CallEnding {
        let (notes, session_id) = (Arc::clone(&self.notes), self.session_id.clone());
        let now = self.clock.now();
        let writing =
            tokio::task::spawn_blocking(move || notes.propose(proposal, &session_id, now));
        match writing.await {
            Ok(Ok(())) => CallEnding::Answered {
                text: PROPOSED.to_owned(),
                is_error: false,
            },
            Ok(Err(ending)) => ending,
            Err(error) => CallEnding::NoAnswer {
                why: format!("Writing the note stopped part way: {error}."),
            },
        }
    }
}
