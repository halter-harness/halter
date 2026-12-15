//! A stand-in model that replays a fixed list of replies, so a test can drive the loop.
//!
//! It is public, not behind a feature, so a plain `cargo test` in any crate can use it. It adds no
//! dependency, and a feature would let a test run that forgot it skip those tests silently.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::model::{Block, DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};

/// A model that answers each call with the next entry of a script, and keeps every request it got.
///
/// Clones share one script, so a test can hand a clone to the loop and read the requests from
/// its own copy afterwards.
#[derive(Debug, Clone)]
pub struct ScriptedModel {
    script: Arc<Mutex<Script>>,
}

#[derive(Debug)]
struct Script {
    replies: VecDeque<Result<ModelReply, ModelFailure>>,
    requests: Vec<ModelRequest>,
}

impl ScriptedModel {
    /// Makes a model that gives these outcomes, one per call, in order.
    pub fn new(replies: Vec<Result<ModelReply, ModelFailure>>) -> Self {
        let script = Script {
            replies: replies.into(),
            requests: Vec::new(),
        };
        Self {
            script: Arc::new(Mutex::new(script)),
        }
    }

    /// Every request the model has been called with, oldest first.
    pub fn requests(&self) -> Vec<ModelRequest> {
        self.lock().requests.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Script> {
        // A panic while the lock was held can only come from a failing test thread. The script is
        // still whole, because each change to it is a single push or pop.
        self.script.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let reply = self.next_outcome(request)?;
        for block in &reply.blocks {
            match block {
                Block::Text { text } => deltas.push(text),
                Block::ToolCall { .. } | Block::MalformedToolCall { .. } => {}
            }
        }
        Ok(reply)
    }

    fn next_outcome(&self, request: &ModelRequest) -> Result<ModelReply, ModelFailure> {
        let mut script = self.lock();
        script.requests.push(request.clone());
        script.replies.pop_front().unwrap_or_else(|| {
            Err(ModelFailure::BadReply {
                message: format!(
                    "the scripted model has no reply left for call {}",
                    script.requests.len()
                ),
            })
        })
    }
}

impl ModelClient for ScriptedModel {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "as with a real adapter, nothing happens until the future is polled, so a call \
                  dropped unpolled uses up no reply"
    )]
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.answer(request, deltas)
    }
}
