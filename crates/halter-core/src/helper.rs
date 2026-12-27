//! What a session is given to run a helper with: a second conversation that works for the first.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::added_tool::{AddedTool, OwnTool, ToolRunner};
use crate::helper_run::HelperRole;
use crate::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use crate::profile::Profile;
use crate::tool::ToolSpec;
use crate::tool_word::ToolWord;

/// A helper as a session is given it.
///
/// Each time it is asked something, the session starts a conversation of its own for it, which
/// knows these instructions and the question and nothing of the session's. An advisor also gets the
/// user's messages, the list of what ran and a diff of what changed. A caller can rely on
/// this:
/// - The conversation has a record of its own inside the session's folder.
/// - Its commands run where the session's do and under the same rules, with no credential and with
///   the repository read-only in the sandbox. One that would need a yes is refused, and nobody is
///   asked. So is one that would delete files of the workspace in a way that needs a snapshot.
/// - An explorer can't change the workspace in the sandbox. Without one, the session takes a
///   snapshot before and after it, as it does for every other helper.
/// - The user's hooks see its commands as they see the session's, and one that is switched on or off
///   meanwhile is so for the helper too.
/// - It has the shell, but for an advisor, which has no tool. None can start a helper itself.
/// - What it spends counts toward the session's limit while it runs, and stops it there.
/// - No command, the session's own included, gets the variable that holds its model's API key.
#[derive(Debug, Clone, PartialEq)]
pub struct Helper {
    /// What it is there for.
    pub role: HelperRole,
    /// The profile of its model.
    pub profile: Profile,
    /// The client for that model.
    pub model: SharedModel,
    /// What it is told before the question.
    pub instructions: String,
    /// The most model calls it may make for one question. They don't count as the session's.
    pub max_turns: u32,
}

/// How a tool that asks a helper is offered to a session's model.
#[derive(Debug, Clone)]
pub struct HelperTool {
    /// The name the model calls it by.
    pub name: String,
    /// What it does, written for the model.
    pub description: String,
    /// What its question has to hold, written for the model.
    pub question: String,
    /// How long the helper may take for one question. The prompt's time can cut it shorter.
    pub limit: Duration,
}

impl HelperTool {
    /// What the session's model is told of the tool. Its input is a `question`.
    pub(crate) fn spec(&self) -> ToolSpec {
        let mut input_schema = json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": self.question
                }
            },
            "required": ["question"],
            "additionalProperties": false
        });
        input_schema.sort_all_objects();
        ToolSpec {
            name: self.name.clone(),
            description: self.description.clone(),
            input_schema,
        }
    }

    /// The tool that asks `helper`.
    #[must_use]
    pub fn asking(self, helper: Helper) -> AddedTool {
        AddedTool {
            spec: self.spec(),
            server: None,
            own: Some(OwnTool::Helper),
            // What the helper runs meets the gate itself.
            word: ToolWord::Read,
            writes_workspace: helper.role.writes_workspace(),
            limit: self.limit,
            runner: ToolRunner::Helper(Arc::new(helper)),
        }
    }
}

/// The question in a call's `input`, or what is wrong with it.
pub(crate) fn question_in(input: &Value) -> Result<&str, String> {
    let question = input.get("question").and_then(Value::as_str);
    match question.filter(|question| !question.trim().is_empty()) {
        Some(question) => Ok(question),
        None => Err("The call has no question, so no helper was started.".to_owned()),
    }
}

/// A client for a model that several conversations share.
///
/// It hides which client it is. So a helper's session is of one kind whatever the session's own
/// client is.
#[derive(Clone)]
pub struct SharedModel(Arc<dyn CallModel>);

impl SharedModel {
    /// Shares `model`.
    pub fn new(model: impl ModelClient + Send + Sync + 'static) -> SharedModel {
        SharedModel(Arc::new(model))
    }
}

impl PartialEq for SharedModel {
    /// Whether both share one client.
    fn eq(&self, other: &SharedModel) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for SharedModel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SharedModel")
    }
}

impl ModelClient for SharedModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.0.call_model(request, deltas).await
    }
}

/// A model call under way.
type ModelCall<'a> = Pin<Box<dyn Future<Output = Result<ModelReply, ModelFailure>> + Send + 'a>>;

/// `ModelClient` in a form whose client can be chosen while the program runs.
trait CallModel: Send + Sync {
    fn call_model<'a>(&'a self, request: &'a ModelRequest, deltas: &'a DeltaSink) -> ModelCall<'a>;
}

impl<M: ModelClient + Send + Sync> CallModel for M {
    fn call_model<'a>(&'a self, request: &'a ModelRequest, deltas: &'a DeltaSink) -> ModelCall<'a> {
        Box::pin(self.call(request, deltas))
    }
}
