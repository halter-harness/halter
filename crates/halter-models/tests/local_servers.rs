//! Looks for model servers on ports of this machine that made-up servers answer on.

#![expect(
    clippy::unwrap_used,
    reason = "the made-up server belongs to the tests, where a panic is a failed test"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::server_url::ServerUrl;
use halter_models::{
    CannotUse, LocalModel, LocalServer, LocalServerKind, SetupError, local_server_at, local_servers,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const WAIT: Duration = Duration::from_secs(10);

/// A server that answers each path with stored JSON and any other path with 404. A path can be
/// followed by the model that a request asks about. A stored address is answered as a redirect.
struct MadeUpServer {
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl MadeUpServer {
    async fn start(answers: &[(&str, Value)]) -> MadeUpServer {
        let answers = answers
            .iter()
            .map(|(path, answer)| ((*path).to_owned(), answer.to_string()));
        let answers: Arc<HashMap<String, String>> = Arc::new(answers.collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&asked);
        let task = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                tokio::spawn(answer(connection, Arc::clone(&answers), Arc::clone(&noted)));
            }
        });
        MadeUpServer { port, asked, task }
    }

    /// The servers found when only this one's port is looked at.
    async fn found(&self) -> Vec<LocalServer> {
        local_servers(&[self.port], WAIT).await.unwrap()
    }
}

impl Drop for MadeUpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Answers one request on `connection`, and notes what it asked and any key it carried.
async fn answer(
    mut connection: TcpStream,
    answers: Arc<HashMap<String, String>>,
    noted: Arc<Mutex<Vec<String>>>,
) {
    let mut request = String::new();
    let mut buffer = [0; 4096];
    // The one body a search sends is a small JSON object that ends its request.
    while !request.contains("\r\n\r\n") || (request.starts_with("POST") && !request.ends_with('}'))
    {
        let read = connection.read(&mut buffer).await.unwrap();
        if read == 0 {
            return;
        }
        request.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let mut asked = head.split(' ').nth(1).unwrap().to_owned();
    if let Ok(body) = serde_json::from_str::<Value>(body) {
        asked = format!("{asked} {}", body["model"].as_str().unwrap());
    }
    let (status, text) = match answers.get(&asked).map(String::as_str) {
        Some(text) if text.starts_with("\"http") => {
            let target = text.trim_matches('"');
            (format!("302 Found\r\nlocation: {target}"), "{}")
        }
        Some(text) => ("200 OK".to_owned(), text),
        None => ("404 Not Found".to_owned(), "{}"),
    };
    if head.to_lowercase().contains("authorization") {
        asked.push_str(" with a key");
    }
    noted.lock().unwrap().push(asked);
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    connection.write_all(reply.as_bytes()).await.unwrap();
}

fn model(id: &str) -> LocalModel {
    LocalModel {
        id: id.to_owned(),
        size_bytes: None,
        window_tokens: None,
        calls_tools: None,
        leaves_this_machine: None,
    }
}

/// A model that the server says it runs itself.
fn here(id: &str) -> LocalModel {
    LocalModel {
        leaves_this_machine: Some(false),
        ..model(id)
    }
}

#[tokio::test]
async fn ollama_tells_each_models_tools_its_window_and_where_it_runs() {
    let server = MadeUpServer::start(&[
        ("/api/version", json!({"version": "1.2.3"})),
        // The first model's publisher took another program's name.
        (
            "/v1/models",
            json!({"data": [{"id": "vllm/example", "owned_by": "vllm"}, {"id": "big:cloud"}]}),
        ),
        (
            "/api/tags",
            json!({"models": [
                {"name": "loaded:8b", "size": 5_000},
                {"name": "set:8b", "size": 6_000},
                {"name": "served:8b"},
                {"name": "not-loaded:8b"},
                {"name": "big:cloud", "size": 300, "remote_host": "https://ollama.example"},
                {"name": "embeds", "size": 100},
                {"name": "says-nothing"},
            ]}),
        ),
        (
            "/api/ps",
            json!({"models": [
                {"name": "loaded:8b", "context_length": 65_536},
                {"name": "set:8b", "context_length": 131_072},
            ]}),
        ),
        (
            "/api/show loaded:8b",
            json!({
                "capabilities": ["completion", "tools"],
                "model_info": {"example.context_length": 262_144},
            }),
        ),
        (
            "/api/show set:8b",
            json!({
                "capabilities": ["completion"],
                "parameters": "temperature 0.7\nnum_ctx      4096",
            }),
        ),
        (
            "/api/show served:8b",
            json!({"capabilities": ["completion", "tools"], "serving_context_length": 32_768}),
        ),
        (
            "/api/show not-loaded:8b",
            json!({
                "capabilities": ["completion", "tools"],
                "model_info": {"example.context_length": 262_144},
            }),
        ),
        (
            "/api/show big:cloud",
            json!({"capabilities": ["completion", "tools"]}),
        ),
        ("/api/show embeds", json!({"capabilities": ["embedding"]})),
    ])
    .await;

    let found = server.found().await;

    let port = server.port;
    let with_tools = |id: &str| LocalModel {
        calls_tools: Some(true),
        ..here(id)
    };
    assert_eq!(
        found,
        [LocalServer {
            kind: Some(LocalServerKind::Ollama),
            port,
            base_url: format!("http://127.0.0.1:{port}/v1"),
            models: vec![
                LocalModel {
                    size_bytes: Some(5_000),
                    window_tokens: Some(65_536),
                    ..with_tools("loaded:8b")
                },
                // Another program loaded it with a larger window than Halter would get.
                LocalModel {
                    size_bytes: Some(6_000),
                    window_tokens: Some(4096),
                    calls_tools: Some(false),
                    ..here("set:8b")
                },
                LocalModel {
                    window_tokens: Some(32_768),
                    ..with_tools("served:8b")
                },
                // What the model could do says nothing about the window Ollama gives it.
                with_tools("not-loaded:8b"),
                LocalModel {
                    size_bytes: Some(300),
                    leaves_this_machine: Some(true),
                    ..with_tools("big:cloud")
                },
                model("says-nothing"),
            ],
        }]
    );
    let asked = server.asked.lock().unwrap();
    assert!(
        asked.iter().all(|asked| !asked.contains("key")),
        "{asked:?}"
    );
}

#[tokio::test]
async fn lm_studio_tells_the_window_of_a_loaded_model_alone() {
    let server = MadeUpServer::start(&[(
        "/api/v1/models",
        json!({"models": [
            {
                "type": "llm",
                "key": "example/loaded",
                "size_bytes": 7_000,
                "max_context_length": 262_144,
                "loaded_instances": [{"id": "one", "config": {"context_length": 40_000}}],
                "capabilities": {"trained_for_tool_use": true},
            },
            {
                "type": "llm",
                "key": "example/on-disk",
                "size_bytes": 8_000,
                "max_context_length": 262_144,
                "loaded_instances": [],
                "capabilities": {"trained_for_tool_use": false},
            },
            {"type": "embedding", "key": "example/embeds", "loaded_instances": []},
        ]}),
    )])
    .await;

    let found = server.found().await;

    assert_eq!(found[0].kind, Some(LocalServerKind::LmStudio));
    assert_eq!(
        found[0].models,
        [
            LocalModel {
                size_bytes: Some(7_000),
                window_tokens: Some(40_000),
                calls_tools: Some(true),
                ..here("example/loaded")
            },
            LocalModel {
                size_bytes: Some(8_000),
                calls_tools: Some(false),
                ..here("example/on-disk")
            },
        ]
    );
}

#[tokio::test]
async fn llama_cpp_tells_the_window_and_tools_of_the_model_it_runs() {
    let list = json!({"data": [{"id": "example.gguf", "owned_by": "llamacpp"}]});
    let props = json!({
        "default_generation_settings": {"n_ctx": 65_536},
        "chat_template_caps": {"supports_tools": true},
    });
    let as_ollama = json!({"models": [{"name": "example.gguf", "capabilities": ["completion"]}]});
    let server = MadeUpServer::start(&[
        ("/v1/models", list),
        ("/props", props),
        ("/api/tags", as_ollama),
    ])
    .await;
    let found = server.found().await;
    assert_eq!(found[0].kind, Some(LocalServerKind::LlamaCpp));
    assert_eq!(
        found[0].models,
        [LocalModel {
            window_tokens: Some(65_536),
            calls_tools: Some(true),
            ..here("example.gguf")
        }]
    );
}

#[tokio::test]
async fn vllm_and_docker_add_the_window_to_openais_list() {
    let vllm = MadeUpServer::start(&[(
        "/v1/models",
        json!({"data": [{"id": "example/large", "owned_by": "vllm", "max_model_len": 131_072}, {"id": "says-zero", "max_model_len": 0}]}),
    )])
    .await;
    let found = vllm.found().await;
    assert_eq!(found[0].kind, Some(LocalServerKind::Vllm));
    assert_eq!(found[0].models[0].window_tokens, Some(131_072));
    assert_eq!(found[0].models[1].window_tokens, None);

    let docker = MadeUpServer::start(&[(
        "/engines/v1/models",
        json!({"data": [
            {"id": "ai/example", "owned_by": "docker", "dmr": {"context_window": 40_960}},
        ]}),
    )])
    .await;
    let found = docker.found().await;
    assert_eq!(found[0].kind, Some(LocalServerKind::Docker));
    assert_eq!(found[0].models[0].window_tokens, Some(40_960));
    assert_eq!(
        found[0].base_url,
        format!("http://127.0.0.1:{}/engines/v1", docker.port)
    );

    let list = json!({"data": [{"id": "ai/example", "owned_by": "docker"}]});
    let docker = MadeUpServer::start(&[("/v1/models", list)]).await;
    assert_eq!(docker.found().await[0].kind, Some(LocalServerKind::Docker));
}

#[tokio::test]
async fn a_server_that_cannot_be_told_is_found_by_its_port_alone() {
    let list = json!({"data": [{"id": "example", "owned_by": "somebody"}]});
    let server = MadeUpServer::start(&[("/v1/models", list)]).await;
    let found = server.found().await;
    assert_eq!(found[0].kind, None);
    assert_eq!(found[0].port, server.port);
    // Nor can it be told whether such a server passes the conversation on.
    assert_eq!(found[0].models, [model("example")]);
}

#[tokio::test]
async fn a_port_where_nothing_lists_models_gives_no_server() {
    let web_page = MadeUpServer::start(&[("/v1/models", json!("a web page"))]).await;
    let model_server = MadeUpServer::start(&[("/v1/models", json!({"data": []}))]).await;
    // Nobody listens on the port that a connection comes from, so it refuses. While the connection
    // is open, no server of another test gets that port.
    let open = TcpStream::connect(("127.0.0.1", web_page.port))
        .await
        .unwrap();
    let nobody = open.local_addr().unwrap().port();
    let ports = [nobody, web_page.port, model_server.port];

    let found = local_servers(&ports, WAIT).await.unwrap();

    let ports: Vec<u16> = found.iter().map(|server| server.port).collect();
    assert_eq!(ports, [model_server.port]);
}

#[tokio::test]
async fn a_publisher_named_like_another_program_does_not_make_a_model_local() {
    let list = json!({"data": [{"id": "vllm/example", "owned_by": "vllm"}]});
    let version = json!({"version": "1.2.3"});
    let server = MadeUpServer::start(&[("/api/version", version), ("/v1/models", list)]).await;
    let found = server.found().await;
    assert_eq!(found[0].kind, Some(LocalServerKind::Ollama));
    assert_eq!(found[0].models, [model("vllm/example")]);
}

#[tokio::test]
async fn an_ollama_that_lists_nothing_is_still_known_to_be_one() {
    let version = json!({"version": "1.2.3"});
    let server = MadeUpServer::start(&[("/api/version", version)]).await;
    let found = server.found().await;
    assert_eq!(found[0].kind, Some(LocalServerKind::Ollama));
    assert_eq!(found[0].models, []);
}

#[tokio::test]
async fn a_server_is_asked_at_the_very_address_it_was_named_by() {
    let named = |host: &str, port| ServerUrl::parse(&format!("http://{host}:{port}/v1")).unwrap();
    let server = MadeUpServer::start(&[("/v1/models", json!({"data": [{"id": "example"}]}))]).await;
    let port = server.port;

    for host in ["127.0.0.1", "localhost"] {
        let found = local_server_at(&named(host, port), WAIT).await.unwrap();
        let found = found.unwrap();
        assert_eq!(found.port, port);
        assert_eq!(found.base_url, format!("http://{host}:{port}/v1"));
        assert_eq!(found.models, [model("example")]);
    }

    // Nothing answers on this one, though the port is the same.
    let other = named("[::1]", port);
    assert_eq!(local_server_at(&other, WAIT).await, Ok(None));
    let elsewhere = ServerUrl::parse("https://models.example/v1").unwrap();
    let refused = local_server_at(&elsewhere, WAIT).await;
    assert_eq!(refused, Err(SetupError::InvalidBaseUrl));
}

#[tokio::test]
async fn a_server_that_answers_without_a_list_is_told_from_none() {
    let server = MadeUpServer::start(&[]).await;
    let address = ServerUrl::parse(&format!("http://127.0.0.1:{}/v1", server.port)).unwrap();
    let found = local_server_at(&address, WAIT).await.unwrap().unwrap();
    assert_eq!((found.kind, found.models), (None, Vec::new()));
}

#[tokio::test]
async fn a_search_does_not_follow_a_server_to_another_address() {
    let elsewhere = MadeUpServer::start(&[("/v1/models", json!({"data": []}))]).await;
    let target = format!("http://127.0.0.1:{}/v1/models", elsewhere.port);
    let server = MadeUpServer::start(&[("/v1/models", json!(target))]).await;
    assert_eq!(server.found().await, []);
    assert!(elsewhere.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_id_that_a_screen_cannot_show_is_left_out() {
    let list = json!({"data": [{"id": "\u{1b}[2Jexample"}, {"id": "ex\u{202e}ample"}, {"id": ""}, {"id": "example"}]});
    let server = MadeUpServer::start(&[("/v1/models", list)]).await;
    let found = server.found().await;
    assert_eq!(found[0].models, [model("example")]);
}

#[tokio::test]
async fn a_list_that_never_ends_is_cut_off() {
    let many: Vec<Value> = (0..300)
        .map(|n| json!({"id": format!("example-{n}")}))
        .collect();
    let server = MadeUpServer::start(&[("/v1/models", json!({"data": many}))]).await;
    assert_eq!(server.found().await[0].models.len(), 200);

    let large = json!({"data": [{"id": "example", "about": "x".repeat(3 * 1024 * 1024)}]});
    let server = MadeUpServer::start(&[("/v1/models", large)]).await;
    assert_eq!(server.found().await[0].models, [model("example")]);

    let huge = json!({"data": [{"id": "example", "about": "x".repeat(5 * 1024 * 1024)}]});
    let server = MadeUpServer::start(&[("/v1/models", huge)]).await;
    assert_eq!(server.found().await, []);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_stays_silent_is_given_up_on() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let started = tokio::time::Instant::now();
    let wait = Duration::from_millis(300);

    assert_eq!(local_servers(&[port], wait).await, Ok(Vec::new()));

    assert_eq!(started.elapsed().as_millis(), wait.as_millis());
}

#[test]
fn a_model_without_tools_or_with_a_small_window_cannot_be_used() {
    let small = LocalModel {
        window_tokens: Some(32_767),
        ..model("example")
    };
    assert_eq!(
        small.cannot_use(),
        Some(CannotUse::SmallWindow { tokens: 32_767 })
    );
    let large_enough = LocalModel {
        window_tokens: Some(32_768),
        calls_tools: Some(true),
        ..model("example")
    };
    assert_eq!(large_enough.cannot_use(), None);
    let without_tools = LocalModel {
        calls_tools: Some(false),
        ..large_enough
    };
    assert_eq!(without_tools.cannot_use(), Some(CannotUse::NoToolCalling));
    // What a server doesn't say is asked before the first use, and speaks against nothing here.
    assert_eq!(model("example").cannot_use(), None);
}
