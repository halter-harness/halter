//! Drives the scripted model through the model interface, as the loop will.

use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
    ProviderContent, StopReason, Usage,
};
use halter_core::scripted_model::ScriptedModel;
use serde_json::json;

fn request(text: &str) -> ModelRequest {
    ModelRequest {
        system: "You are a test.".to_owned(),
        tools: Vec::new(),
        messages: vec![Message::User {
            text: text.to_owned(),
            pictures: Vec::new(),
        }],
        max_output_tokens: 1000,
        effort: None,
    }
}

fn reply(blocks: Vec<Block>) -> ModelReply {
    ModelReply {
        blocks,
        stop: StopReason::EndTurn,
        usage: Some(Usage::default()),
        model: "example-model-1".to_owned(),
        backend: None,
        provider_content: ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: json!({"role": "assistant"}),
        },
    }
}

fn text(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

fn tool_call(id: &str) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "ls"}),
    }
}

fn received(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<String> {
    let mut texts = Vec::new();
    while let Ok(text) = receiver.try_recv() {
        texts.push(text);
    }
    texts
}

#[tokio::test]
async fn replies_come_back_in_script_order() {
    let first = reply(vec![text("one")]);
    let second = reply(vec![tool_call("call_1")]);
    let model = ScriptedModel::new(vec![Ok(first.clone()), Ok(second.clone())]);
    let (deltas, _receiver) = DeltaSink::channel();

    assert_eq!(model.call(&request("a"), &deltas).await, Ok(first));
    assert_eq!(model.call(&request("b"), &deltas).await, Ok(second));
}

#[tokio::test]
async fn a_scripted_failure_is_returned_as_the_failure() {
    let model = ScriptedModel::new(vec![Err(ModelFailure::Overloaded)]);
    let (deltas, _receiver) = DeltaSink::channel();

    assert_eq!(
        model.call(&request("a"), &deltas).await,
        Err(ModelFailure::Overloaded)
    );
}

#[tokio::test]
async fn each_text_block_is_pushed_as_a_delta_and_tool_calls_are_not() {
    let model = ScriptedModel::new(vec![Ok(reply(vec![
        text("Looking"),
        tool_call("call_1"),
        text(" around."),
    ]))]);
    let (deltas, mut receiver) = DeltaSink::channel();

    model.call(&request("a"), &deltas).await.unwrap();

    assert_eq!(received(&mut receiver), ["Looking", " around."]);
}

#[tokio::test]
async fn a_failure_pushes_no_text() {
    let model = ScriptedModel::new(vec![Err(ModelFailure::ConnectionLost)]);
    let (deltas, mut receiver) = DeltaSink::channel();

    model.call(&request("a"), &deltas).await.unwrap_err();

    assert_eq!(received(&mut receiver), Vec::<String>::new());
}

#[tokio::test]
async fn a_call_past_the_end_of_the_script_is_a_bad_reply_that_counts_the_calls() {
    let model = ScriptedModel::new(vec![Ok(reply(vec![text("only")]))]);
    let (deltas, _receiver) = DeltaSink::channel();
    model.call(&request("a"), &deltas).await.unwrap();

    let failure = model.call(&request("b"), &deltas).await.unwrap_err();

    assert_eq!(
        failure,
        ModelFailure::BadReply {
            message: "the scripted model has no reply left for call 2".to_owned()
        }
    );
}

#[tokio::test]
async fn a_clone_sees_every_request_in_the_order_it_was_made() {
    let model = ScriptedModel::new(vec![Ok(reply(vec![])), Err(ModelFailure::Stalled)]);
    let watcher = model.clone();
    let (deltas, _receiver) = DeltaSink::channel();

    model.call(&request("first"), &deltas).await.unwrap();
    model.call(&request("second"), &deltas).await.unwrap_err();

    assert_eq!(watcher.requests(), [request("first"), request("second")]);
}

#[tokio::test]
async fn a_push_after_the_receiver_is_gone_still_returns_the_reply() {
    let full = reply(vec![text("nobody is watching")]);
    let model = ScriptedModel::new(vec![Ok(full.clone())]);
    let (deltas, receiver) = DeltaSink::channel();
    drop(receiver);

    assert_eq!(model.call(&request("a"), &deltas).await, Ok(full));
}

// The loop runs as a task the runtime may move between threads, so it needs a call future that
// is `Send`. The call goes through a generic function, where only the trait's promise is known,
// so this fails to compile if the trait stops making it.
#[test]
fn a_call_can_move_to_another_thread() {
    fn assert_send<T: Send>(_: &T) {}
    fn check_any_model<M: ModelClient>(model: &M, request: &ModelRequest, deltas: &DeltaSink) {
        assert_send(&model.call(request, deltas));
    }
    let (deltas, _receiver) = DeltaSink::channel();
    check_any_model(&ScriptedModel::new(Vec::new()), &request("a"), &deltas);
}

#[tokio::test]
async fn a_call_dropped_before_it_is_polled_uses_up_no_reply() {
    let first = reply(vec![text("first")]);
    let model = ScriptedModel::new(vec![Ok(first.clone())]);
    let (deltas, mut receiver) = DeltaSink::channel();

    drop(model.call(&request("dropped"), &deltas));

    assert_eq!(model.requests(), []);
    assert_eq!(received(&mut receiver), Vec::<String>::new());
    assert_eq!(model.call(&request("a"), &deltas).await, Ok(first));
}
