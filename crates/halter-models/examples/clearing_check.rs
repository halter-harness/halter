//! Checks Anthropic's server-side clearing of old tool results against the real API, through
//! the adapter, before Halter relies on it.
//!
//! Usage: `cargo run -p halter-models --example clearing_check -- MODEL KEY_VARIABLE [BASE_URL]`
//!
//! `KEY_VARIABLE` names the environment variable that holds the API key. The key itself is never
//! printed. The run makes six calls with made-up command output and costs well under a dollar.
//!
//! It answers these questions, which the API's docs leave open:
//!
//! 1. Is the lowest trigger, one token, accepted? The first call that asks for a clear fails if
//!    not.
//! 2. Is a `keep` that grows by one each turn accepted and applied? The adapter fails a call
//!    whose server cleared a different number of results than asked.
//! 3. Does the prompt cache hold between two batches? The call after a clear should read the
//!    whole of the call before it from the cache.
//! 4. Does the reported prompt size count the prompt after the clear? Halter's clearing rule
//!    estimates the next request from it.
//! 5. Is a `keep` of 0 accepted? A profile may keep no results, and a new prompt can then clear
//!    every one.
//!
//! Whether the window itself is checked after the clear needs a request past the window, which
//! costs dollars, so this check does not make one.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line check by hand, whose output is the point"
)]

use std::fmt::Write as _;
use std::process::ExitCode;

use halter_core::model::{
    Block, DeltaSink, Effort, Message, ModelClient, ModelFailure, ModelReply, ModelRequest,
    ToolResult, Usage,
};
use halter_core::tool::ToolSpec;
use halter_models::AnthropicModel;
use serde_json::json;

const TASK: &str = "Call the shell tool with the command `echo 1`. After each result, call it \
                    again with the next number, one call at a time, until you have run `echo 5`. \
                    Then say done.";

const USAGE: &str = "usage: clearing_check MODEL KEY_VARIABLE [BASE_URL]";

/// How many results the record has cleared before each call: none, none, the first, still the
/// first, the first two, then all five.
const CLEARED_BEFORE_CALL: [usize; 6] = [0, 0, 1, 1, 2, 5];

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, key_variable, rest @ ..] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Ok(key) = std::env::var(key_variable) else {
        eprintln!("the environment variable {key_variable} is not set");
        return ExitCode::from(2);
    };
    let adapter = match AnthropicModel::new(model, rest.first().map(String::as_str), &key) {
        Ok(adapter) => adapter,
        Err(error) => {
            eprintln!("setup failed: {error}");
            return ExitCode::from(2);
        }
    };
    match run(&adapter).await {
        Ok(usages) => {
            print_verdicts(&usages);
            ExitCode::SUCCESS
        }
        Err(failure) => {
            eprintln!("the call failed: {failure:?}");
            ExitCode::FAILURE
        }
    }
}

/// Makes the calls and returns each one's usage.
async fn run(model: &AnthropicModel) -> Result<Vec<Usage>, ModelFailure> {
    let mut request = ModelRequest {
        system: "You are a careful assistant. Use tools when asked to.".to_owned(),
        tools: vec![ToolSpec {
            name: "shell".to_owned(),
            description: "Run a command and return its output.".to_owned(),
            input_schema: json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"],
            }),
        }],
        messages: vec![Message::User {
            text: TASK.to_owned(),
            pictures: Vec::new(),
        }],
        max_output_tokens: 4000,
        effort: Some(Effort::Low),
    };
    let mut usages = Vec::new();
    for (call, cleared) in CLEARED_BEFORE_CALL.into_iter().enumerate() {
        mark_cleared(&mut request, cleared);
        let reply = ask(model, &request, call + 1, cleared).await?;
        usages.push(reply.usage.unwrap_or_default());
        if call + 1 == CLEARED_BEFORE_CALL.len() {
            break;
        }
        let Some(id) = first_call_id(&reply) else {
            println!("The model called no tool, so the check stops here.");
            return Ok(usages);
        };
        let output = made_up_output(call + 1);
        request.messages.push(Message::Assistant {
            blocks: reply.blocks,
            provider_content: Some(reply.provider_content),
            earlier_changed: false,
        });
        request.messages.push(Message::ToolResults {
            results: vec![ToolResult {
                call_id: id,
                output,
                is_error: false,
                cleared: false,
                cleared_line: None,
                pictures: Vec::new(),
            }],
        });
    }
    Ok(usages)
}

/// Marks the oldest `count` results cleared, as the record would after a clear.
fn mark_cleared(request: &mut ModelRequest, count: usize) {
    let results = request
        .messages
        .iter_mut()
        .filter_map(|message| match message {
            Message::ToolResults { results } => Some(results),
            Message::User { .. } | Message::Assistant { .. } => None,
        })
        .flatten();
    for result in results.take(count) {
        result.cleared = true;
    }
}

fn first_call_id(reply: &ModelReply) -> Option<String> {
    reply.blocks.iter().find_map(|block| match block {
        Block::ToolCall { id, .. } | Block::MalformedToolCall { id, .. } => Some(id.clone()),
        Block::Text { .. } => None,
    })
}

/// About 3,800 tokens of made-up log, so the cache has a prefix long enough to keep.
fn made_up_output(number: usize) -> String {
    let mut output = format!("{number}\n");
    for line in 1..=300 {
        writeln!(
            output,
            "line {line} of a made-up test log: every check passed"
        )
        .expect("writing to a String cannot fail");
    }
    output
}

async fn ask(
    model: &AnthropicModel,
    request: &ModelRequest,
    call: usize,
    cleared: usize,
) -> Result<ModelReply, ModelFailure> {
    let (deltas, _receiver) = DeltaSink::channel();
    let reply = model.call(request, &deltas).await?;
    let usage = reply.usage.unwrap_or_default();
    println!(
        "call {call}: {cleared} result(s) asked to be cleared, and the server cleared them. \
         Prompt {} tokens: {} read from the cache, {} written to it, {} not cached.",
        prompt_tokens(&usage),
        usage.cache_read_tokens,
        usage.cache_write_tokens,
        usage.input_tokens
    );
    Ok(reply)
}

fn prompt_tokens(usage: &Usage) -> u64 {
    usage.input_tokens + usage.cache_read_tokens + usage.cache_write_tokens
}

fn print_verdicts(usages: &[Usage]) {
    if usages.len() < CLEARED_BEFORE_CALL.len() {
        println!("Not every call ran, so there are no answers.");
        return;
    }
    println!("1. The one-token trigger was accepted: yes, call 3 cleared.");
    println!("2. A keep that grew by one was accepted and applied: yes, call 4 cleared.");
    // Call 4 sends call 3's prompt and one more turn, cleared the same way, so a cache that
    // holds reads nearly all of call 3's prompt.
    let before = prompt_tokens(&usages[2]);
    let read = usages[3].cache_read_tokens;
    let held = read * 10 >= before * 9;
    println!(
        "3. The cache held between batches: {}, call 4 read {read} of call 3's {before} prompt \
         tokens from the cache.",
        yes_or_no(held)
    );
    // Call 3 adds a result of about 3,800 tokens and clears one of the same size, so counted
    // after the clear its prompt is close to call 2's, and counted before it is 3,800 more.
    let (second, third) = (prompt_tokens(&usages[1]), prompt_tokens(&usages[2]));
    println!(
        "4. The reported prompt counts it after the clear: {}, call 2 sent {second} tokens and \
         call 3 {third}.",
        yes_or_no(third < second + 1_900)
    );
    println!("5. A keep of 0 was accepted: yes, call 6 cleared every result.");
}

fn yes_or_no(answer: bool) -> &'static str {
    if answer { "yes" } else { "no" }
}
