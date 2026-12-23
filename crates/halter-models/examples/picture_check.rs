//! Checks against a real API, through the adapter, that a model sees the pictures of a tool result.
//!
//! Usage: `cargo run -p halter-models --example picture_check -- FORMAT MODEL KEY_VARIABLE BASE_URL`
//!
//! `FORMAT` is `anthropic`, `responses`, `chat-in-result` or `chat-in-message`. The last two are
//! the chat completions format with the pictures in the tool result and in a user message after
//! it, so one run of each shows which of them a host takes. `KEY_VARIABLE` names the environment
//! variable that holds the API key, which is never printed. A run makes four calls and costs a
//! few cents at most.
//!
//! The picture shows a word and a number that stand nowhere in the request's text. The model is
//! asked for them with one picture in the result, and again with 20. The last call goes on from the reply
//! about 20: their result has a line in their place, as after a clear, and the user adds one picture.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line check by hand, whose output is the point"
)]

use std::process::ExitCode;

use halter_core::file_reader::request::{PictureFormat, PixelSize};
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, ToolResult,
};
use halter_core::picture::{Picture, SavedPicture};
use halter_core::sha256::sha256_hex;
use halter_core::tool::ToolSpec;
use halter_models::{
    AnthropicModel, OpenaiCompatibleModel, OpenaiResponsesModel, PicturePlace, SetupError,
};
use serde_json::json;

const USAGE: &str = "usage: picture_check anthropic|responses|chat-in-result|chat-in-message \
                     MODEL KEY_VARIABLE BASE_URL";

const TASK: &str = "Call the view tool once with the path sign.png. Then answer with the word and \
                    the number that the picture shows, and nothing else.";

/// Shows the text of `SHOWN`, black on white.
const PICTURE: &[u8] = include_bytes!("picture_check/word.png");

/// Shows the text of `OTHER_SHOWN`. The last call asks for it, since by then the model has written
/// what the first picture shows.
const OTHER_PICTURE: &[u8] = include_bytes!("picture_check/other_word.png");
const OTHER_SHOWN: [&str; 2] = ["HERON", "3195"];

const PICTURE_SIZE: PixelSize = PixelSize {
    width: 640,
    height: 200,
};
const SHOWN: [&str; 2] = ["KESTREL", "4827"];

/// How many pictures the result holds in the second and the third call.
const PICTURES: [usize; 2] = [1, 20];

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [format, model, key_variable, base_url] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Ok(key) = std::env::var(key_variable) else {
        eprintln!("the environment variable {key_variable} is not set");
        return ExitCode::from(2);
    };
    let chat = |place| {
        OpenaiCompatibleModel::new(model, base_url, Some(&key))
            .map(|adapter| adapter.with_pictures_in(place))
    };
    let seen = match format.as_str() {
        "anthropic" => check(AnthropicModel::new(model, Some(base_url), &key)).await,
        "responses" => check(OpenaiResponsesModel::new(model, Some(base_url), Some(&key))).await,
        "chat-in-result" => check(chat(PicturePlace::ToolResult)).await,
        "chat-in-message" => check(chat(PicturePlace::UserMessage)).await,
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if seen {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Runs the calls and prints what came of them. Returns whether the model named what the picture
/// shows each time.
async fn check(adapter: Result<impl ModelClient, SetupError>) -> bool {
    let adapter = match adapter {
        Ok(adapter) => adapter,
        Err(error) => {
            eprintln!("setup failed: {error}");
            return false;
        }
    };
    match run(&adapter).await {
        Ok(seen) => seen,
        Err(failure) => {
            eprintln!("the call failed: {failure:?}");
            false
        }
    }
}

async fn run(model: &impl ModelClient) -> Result<bool, ModelFailure> {
    let mut request = request();
    let first = ask(model, &request).await?;
    let id = first.blocks.iter().find_map(|block| match block {
        Block::ToolCall { id, .. } => Some(id.clone()),
        Block::MalformedToolCall { .. } | Block::Text { .. } => None,
    });
    let Some(call_id) = id else {
        println!("The model did not call the tool, so there is nothing to check.");
        return Ok(false);
    };
    request.messages.push(Message::Assistant {
        blocks: first.blocks,
        provider_content: Some(first.provider_content),
        earlier_changed: false,
    });
    let mut all_seen = true;
    let mut last = None;
    for count in PICTURES {
        let mut with_pictures = request.clone();
        with_pictures.messages.push(Message::ToolResults {
            results: vec![ToolResult {
                call_id: call_id.clone(),
                output: "sign.png: picture, 640x200.".to_owned(),
                is_error: false,
                cleared: false,
                cleared_line: None,
                pictures: vec![picture(PICTURE); count],
            }],
        });
        let reply = ask(model, &with_pictures).await?;
        let text = text_of(&reply);
        let seen = SHOWN.iter().all(|part| text.contains(part));
        let usage = reply.usage.unwrap_or_default();
        println!(
            "{count} picture(s): the model {} what they show. It wrote {text:?}. The request had {} \
             input tokens.",
            if seen { "named" } else { "DID NOT name" },
            usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens
        );
        all_seen &= seen;
        last = Some((with_pictures, reply));
    }
    if let Some((shown, reply)) = last {
        all_seen &= goes_on_after_a_clear(model, shown, reply).await?;
    }
    Ok(all_seen)
}

/// Goes on from `reply` to the request `shown` with the pictures of the result cleared and one of the
/// user's own. Returns whether the model named what that one shows.
async fn goes_on_after_a_clear(
    model: &impl ModelClient,
    shown: ModelRequest,
    reply: ModelReply,
) -> Result<bool, ModelFailure> {
    let mut request = shown;
    if let Some(Message::ToolResults { results }) = request.messages.last_mut() {
        for result in results {
            result.pictures.clear();
            result
                .output
                .push_str("\n[Old picture cleared to save context.]");
        }
    }
    request.messages.push(Message::Assistant {
        blocks: reply.blocks,
        provider_content: Some(reply.provider_content),
        earlier_changed: true,
    });
    request.messages.push(Message::User {
        text: "Here is a sign of mine. Which word and which number does it show?".to_owned(),
        pictures: vec![picture(OTHER_PICTURE)],
    });
    let text = text_of(&ask(model, &request).await?);
    let seen = OTHER_SHOWN.iter().all(|part| text.contains(part));
    println!(
        "After a clear, one picture of the user: the model {} what it shows. It wrote {text:?}.",
        if seen { "named" } else { "DID NOT name" }
    );
    Ok(seen)
}

fn request() -> ModelRequest {
    ModelRequest {
        system: "You are a careful assistant. Use tools when asked to.".to_owned(),
        tools: vec![ToolSpec {
            name: "view".to_owned(),
            description: "Look at a picture.".to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"],
            }),
        }],
        messages: vec![Message::User {
            text: TASK.to_owned(),
            pictures: Vec::new(),
        }],
        max_output_tokens: 4000,
        effort: None,
    }
}

/// The picture with these `bytes`.
fn picture(bytes: &[u8]) -> Picture {
    Picture {
        saved: SavedPicture {
            file: "outputs/1-1.png".to_owned(),
            sha256: sha256_hex(bytes),
            bytes: bytes.len() as u64,
            format: PictureFormat::Png,
            size: PICTURE_SIZE,
            source_sha256: sha256_hex(bytes),
        },
        bytes: bytes.to_vec().into(),
    }
}

async fn ask(model: &impl ModelClient, request: &ModelRequest) -> Result<ModelReply, ModelFailure> {
    let (deltas, _receiver) = DeltaSink::channel();
    model.call(request, &deltas).await
}

fn text_of(reply: &ModelReply) -> String {
    let texts = reply.blocks.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
    });
    texts.collect()
}
