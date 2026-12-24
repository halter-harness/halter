//! The short test of a model that runs on this machine: whether it can call a tool, and how fast it is.

use std::fmt::Write as _;
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::model::ModelFailure;
use halter_core::model_list::{ModelSpeed, ModelTest, ToolCalls};
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};

/// How long the test may take on a slow machine.
const LIMIT: Duration = Duration::from_mins(3);

/// The most tokens of one answer. A model that thinks first needs some.
const MOST_TOKENS: u32 = 2_048;

/// How often it may try. The words of a model are drawn at random.
const TRIES: u32 = 2;

/// The lines of the made-up text that the model reads, enough to measure its speed.
const LINES: u32 = 100;

/// The file whose name the call has to have.
const FILE: &str = "notes/july.txt";

/// How one answer went, and how fast it was where the program says so.
struct Answer {
    tool_calls: ToolCalls,
    speed: Option<ModelSpeed>,
}

/// Asks the llama.cpp server behind `client`, which has read its model, for one call to a made-up
/// tool, and once more when the call is missing or wrong. Fails only when the connection is lost.
/// Dropping the future ends the model's answer.
pub(crate) async fn tried(client: &Client, clock: &impl Clock) -> Result<ModelTest, ModelFailure> {
    let mut speed = None;
    let trying = async {
        let mut told = ToolCalls::Fail;
        for _ in 0..TRIES {
            let answer = answer(client).await?;
            speed = speed.or(answer.speed);
            match answer.tool_calls {
                ToolCalls::Work => return Ok(ToolCalls::Work),
                ToolCalls::Unclear => told = ToolCalls::Unclear,
                ToolCalls::Fail => {}
            }
        }
        Ok(told)
    };
    let tool_calls = tokio::select! {
        tool_calls = trying => tool_calls?,
        () = clock.sleep(LIMIT) => ToolCalls::Unclear,
    };
    Ok(ModelTest { tool_calls, speed })
}

async fn answer(client: &Client) -> Result<Answer, ModelFailure> {
    let asked = client
        .post("http://localhost/v1/chat/completions")
        .header(CONTENT_TYPE, "application/json")
        .body(question().to_string());
    let lost = |_| ModelFailure::ConnectionLost;
    let answer = asked.send().await.map_err(lost)?;
    if !answer.status().is_success() {
        // It refuses a request with tools when the template can't put them into words. Any other
        // failure, such as too little memory, tells nothing about the model.
        let tool_calls = match answer.status() {
            StatusCode::BAD_REQUEST => ToolCalls::Fail,
            _ => ToolCalls::Unclear,
        };
        return Ok(Answer {
            tool_calls,
            speed: None,
        });
    }
    let answer = answer.bytes().await.map_err(lost)?;
    Ok(read(&serde_json::from_slice(&answer).unwrap_or_default()))
}

fn question() -> Value {
    let mut text = "Here is a list of files.\n".to_owned();
    for line in 1..=LINES {
        // Writing to a String cannot fail.
        let _ = writeln!(text, "{line}. reports/part-{line}.txt");
    }
    let asks = format!("{text}Now read the file {FILE} with the tool read_file.");
    json!({
        "messages": [
            {"role": "system", "content": "You help with files. Use the tools you are given."},
            {"role": "user", "content": asks},
        ],
        "tools": [{
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Reads one file and gives its text.",
                "parameters": {
                    "type": "object",
                    "properties": {"path": {"type": "string", "description": "The file."}},
                    "required": ["path"],
                },
            },
        }],
        "max_tokens": MOST_TOKENS,
        // A second try then reads everything again, so that both measure the same.
        "cache_prompt": false,
    })
}

fn read(answer: &Value) -> Answer {
    let choice = &answer["choices"][0];
    let call = &choice["message"]["tool_calls"][0]["function"];
    let given = call["arguments"].as_str();
    let given: Option<Value> = given.and_then(|text| serde_json::from_str(text).ok());
    let is_right = call["name"] == "read_file" && given.is_some_and(|given| given["path"] == FILE);
    let tool_calls = match (is_right, choice["finish_reason"].as_str()) {
        (true, _) => ToolCalls::Work,
        (false, Some("length")) => ToolCalls::Unclear,
        (false, _) => ToolCalls::Fail,
    };
    let each_second = |name: &str| whole(answer["timings"][name].as_f64()?);
    let speed = each_second("prompt_per_second").zip(each_second("predicted_per_second"));
    Answer {
        tool_calls,
        speed: speed.map(|(prompt_processing, generation)| ModelSpeed {
            prompt_processing,
            generation,
        }),
    }
}

/// `speed` in whole tokens and at least one, or none when it is no speed.
fn whole(speed: f64) -> Option<u64> {
    if !speed.is_finite() || speed <= 0.0 {
        return None;
    }
    let digits = format!("{:.0}", speed.max(1.0));
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(name: &str, arguments: &str, finish: &str) -> ToolCalls {
        let answer = json!({"choices": [{
            "finish_reason": finish,
            "message": {"tool_calls": [{"function": {"name": name, "arguments": arguments}}]},
        }]});
        read(&answer).tool_calls
    }

    #[test]
    fn only_the_call_that_was_asked_for_counts() {
        let right = r#"{"path": "notes/july.txt"}"#;
        assert_eq!(said("read_file", right, "tool_calls"), ToolCalls::Work);
        for (name, arguments) in [
            ("write_file", right),
            ("read_file", r#"{"path": "notes/june.txt"}"#),
            ("read_file", r#"{"file": "notes/july.txt"}"#),
            ("read_file", "notes/july.txt"),
        ] {
            assert_eq!(said(name, arguments, "tool_calls"), ToolCalls::Fail);
        }
        assert_eq!(said("", "", "length"), ToolCalls::Unclear);
        let words = json!({"choices": [{"message": {"content": "<tool>read_file</tool>"}}]});
        assert_eq!(read(&words).tool_calls, ToolCalls::Fail);
        assert_eq!(read(&Value::Null).tool_calls, ToolCalls::Fail);
    }

    #[test]
    fn a_speed_is_in_whole_tokens_and_never_nothing() {
        let speed = |prompt: Value, predicted: Value| {
            let timings = json!({"prompt_per_second": prompt, "predicted_per_second": predicted});
            let speed = read(&json!({"timings": timings})).speed?;
            Some((speed.prompt_processing, speed.generation))
        };
        assert_eq!(speed(json!(290.4), json!(37.6)), Some((290, 38)));
        assert_eq!(speed(json!(12), json!(0.3)), Some((12, 1)));
        assert_eq!(speed(json!(0.0), json!(38.0)), None);
        assert_eq!(speed(json!(290.0), Value::Null), None);
    }

    #[test]
    fn the_question_asks_for_the_tool_it_offers_and_a_file_that_no_line_names() {
        let question = question();
        let asks = question["messages"][1]["content"].as_str().unwrap();
        let (list, asks) = asks.rsplit_once('\n').unwrap();
        assert!(list.lines().count() > 100 && !list.contains(FILE), "{list}");
        let tool = &question["tools"][0]["function"];
        assert!(asks.contains(FILE) && asks.contains(tool["name"].as_str().unwrap()));
        assert_eq!(tool["parameters"]["required"][0], "path");
    }
}
