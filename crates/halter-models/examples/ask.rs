//! Asks a real model a question that needs a tool, answers its tool call with a made-up result,
//! and prints both replies. It is a check by hand that an adapter works against a provider.
//!
//! Usage: `cargo run -p halter-models --example ask -- anthropic MODEL KEY_VARIABLE [BASE_URL]`
//!
//! `KEY_VARIABLE` names the environment variable that holds the API key. The key itself is never
//! printed. Each run costs a few cents.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line check by hand, whose output is the point"
)]

use std::process::ExitCode;

use halter_core::model::{
    Block, DeltaSink, Effort, Message, ModelClient, ModelFailure, ModelReply, ModelRequest,
    ToolResult,
};
use halter_core::tool::ToolSpec;
use halter_models::AnthropicModel;
use serde_json::json;

const QUESTION: &str = "Use the list_files tool to see what is in the folder src, then say in one \
                        sentence what kind of project it is.";

/// The made-up folder listing every tool call gets back.
const LISTING: &str = "main.py\ndates.py\ntest_dates.py\nREADME.md";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [provider, model, key_variable, rest @ ..] = args.as_slice() else {
        eprintln!("usage: ask anthropic MODEL KEY_VARIABLE [BASE_URL]");
        return ExitCode::from(2);
    };
    let base_url = rest.first().map(String::as_str);
    let Ok(key) = std::env::var(key_variable) else {
        eprintln!("the environment variable {key_variable} is not set");
        return ExitCode::from(2);
    };
    let outcome = match provider.as_str() {
        "anthropic" => match AnthropicModel::new(model, base_url, &key) {
            Ok(adapter) => converse(&adapter).await,
            Err(error) => {
                eprintln!("setup failed: {error}");
                return ExitCode::from(2);
            }
        },
        other => {
            eprintln!("unknown provider {other:?}; this check knows only \"anthropic\"");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("the call failed: {failure:?}");
            ExitCode::FAILURE
        }
    }
}

/// Two turns: the question, then the tool results with the first reply sent back as it came.
async fn converse<M: ModelClient>(model: &M) -> Result<(), ModelFailure> {
    let mut request = ModelRequest {
        system: "You are a careful assistant. Use tools when asked to.".to_owned(),
        tools: vec![ToolSpec {
            name: "list_files".to_owned(),
            description: "List the files in a folder.".to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "The folder to list."}},
                "required": ["path"],
            }),
        }],
        messages: vec![Message::User {
            text: QUESTION.to_owned(),
        }],
        max_output_tokens: 4000,
        effort: Some(Effort::Low),
    };

    let first = ask(model, &request, 1).await?;
    let results: Vec<ToolResult> = first
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolCall { id, .. } | Block::MalformedToolCall { id, .. } => Some(ToolResult {
                call_id: id.clone(),
                output: LISTING.to_owned(),
                is_error: false,
            }),
            Block::Text { .. } => None,
        })
        .collect();
    if results.is_empty() {
        println!("The model called no tool, so there is no second turn to check.");
        return Ok(());
    }
    request.messages.push(Message::Assistant {
        blocks: first.blocks,
        provider_content: first.provider_content,
    });
    request.messages.push(Message::ToolResults { results });
    ask(model, &request, 2).await?;
    Ok(())
}

async fn ask<M: ModelClient>(
    model: &M,
    request: &ModelRequest,
    turn: u32,
) -> Result<ModelReply, ModelFailure> {
    let (deltas, mut receiver) = DeltaSink::channel();
    let reply = model.call(request, &deltas).await?;
    let mut pieces = 0;
    while receiver.try_recv().is_ok() {
        pieces += 1;
    }
    println!(
        "turn {turn}: {} answered, stop {:?}",
        reply.model, reply.stop
    );
    println!(
        "  usage {:?}, text streamed in {pieces} pieces",
        reply.usage
    );
    for block in &reply.blocks {
        match block {
            Block::Text { text } => println!("  text: {text}"),
            Block::ToolCall { name, input, .. } => println!("  tool call: {name} {input}"),
            Block::MalformedToolCall {
                name, arguments, ..
            } => println!("  tool call with bad JSON: {name} {arguments}"),
        }
    }
    Ok(reply)
}
