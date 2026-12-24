//! A made-up Hugging Face on this machine, for tests.

use std::collections::BTreeMap;
use std::sync::Arc;

use halter_core::server_url::ServerUrl;
use halter_core::sha256::sha256_hex;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::tests::COMMIT;

/// The key of an account that accepted all terms.
pub(super) const KEY: &str = "hf_made_up_key";

/// A repository of the site with one model file.
pub(super) struct Repository {
    pub(super) id: &'static str,
    pub(super) file: Vec<u8>,
    /// What the page says the checksum of the file is, when that is wrong.
    pub(super) wrong_sha256: Option<String>,
    pub(super) asks_for_terms: bool,
    pub(super) made_from: Option<&'static str>,
    /// The template that stands beside the file.
    pub(super) template: Option<&'static str>,
}

/// The site, which ends when this is dropped.
pub(super) struct MadeUpSite {
    pub(super) address: ServerUrl,
    task: JoinHandle<()>,
}

/// What the site has at one path.
#[derive(Clone)]
struct Kept {
    bytes: Vec<u8>,
    asks_for_a_key: bool,
}

impl MadeUpSite {
    pub(super) async fn start(repositories: &[Repository]) -> MadeUpSite {
        let mut kept = BTreeMap::new();
        for repository in repositories {
            let id = repository.id;
            kept.insert(
                format!("/api/models/{id}?blobs=true"),
                Kept {
                    bytes: page(repository).to_string().into_bytes(),
                    asks_for_a_key: false,
                },
            );
            kept.insert(
                format!("/{id}/resolve/{COMMIT}/example-Q4_K_M.gguf"),
                Kept {
                    bytes: repository.file.clone(),
                    asks_for_a_key: repository.asks_for_terms,
                },
            );
            if let Some(template) = repository.template {
                kept.insert(
                    format!("/{id}/resolve/{COMMIT}/chat_template.jinja"),
                    Kept {
                        bytes: template.as_bytes().to_vec(),
                        asks_for_a_key: repository.asks_for_terms,
                    },
                );
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let kept = Arc::new(kept);
        let task = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                answer(connection, &kept).await;
            }
        });
        MadeUpSite {
            address: ServerUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
            task,
        }
    }
}

impl Drop for MadeUpSite {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn page(repository: &Repository) -> Value {
    let sha256 = repository.wrong_sha256.clone();
    let sha256 = sha256.unwrap_or_else(|| sha256_hex(&repository.file));
    let size = repository.file.len();
    json!({
        "id": repository.id,
        "sha": COMMIT,
        "gated": if repository.asks_for_terms { json!("manual") } else { json!(false) },
        "cardData": {"base_model": repository.made_from},
        "pipeline_tag": "text-generation",
        "siblings": [{
            "rfilename": "example-Q4_K_M.gguf",
            "size": size,
            "lfs": {"sha256": sha256, "size": size},
        }],
    })
}

async fn answer(mut connection: TcpStream, kept: &BTreeMap<String, Kept>) {
    let mut request = String::new();
    let mut buffer = [0; 4096];
    while !request.contains("\r\n\r\n") {
        let read = connection.read(&mut buffer).await.unwrap_or(0);
        if read == 0 {
            return;
        }
        request.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    let has_key = request.contains(&format!("Bearer {KEY}"));
    let path = request.split(' ').nth(1).unwrap_or_default();
    let (status, bytes) = match kept.get(path) {
        Some(kept) if kept.asks_for_a_key && !has_key => (401, &b""[..]),
        Some(kept) => (200, &kept.bytes[..]),
        None => (404, &b""[..]),
    };
    let head = format!(
        "HTTP/1.1 {status} Made Up\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        bytes.len()
    );
    // A reader that has seen enough of a file closes the connection.
    if connection.write_all(head.as_bytes()).await.is_ok() {
        connection.write_all(bytes).await.unwrap_or_default();
    }
}

/// A model file for conversations of `window_tokens`, with `template` and one small weight.
pub(super) fn model_file(window_tokens: u32, template: &str) -> Vec<u8> {
    let text = |text: &str| [&(text.len() as u64).to_le_bytes(), text.as_bytes()].concat();
    let number = |name: &str, value: u32| {
        [
            text(name),
            4_u32.to_le_bytes().to_vec(),
            value.to_le_bytes().to_vec(),
        ]
        .concat()
    };
    let words =
        |name: &str, value: &str| [text(name), 8_u32.to_le_bytes().to_vec(), text(value)].concat();
    let mut file = [
        b"GGUF".to_vec(),
        3_u32.to_le_bytes().to_vec(),
        1_u64.to_le_bytes().to_vec(),
        3_u64.to_le_bytes().to_vec(),
        words("general.architecture", "example"),
        number("example.context_length", window_tokens),
        words("tokenizer.chat_template", template),
        text("only.weight"),
        1_u32.to_le_bytes().to_vec(),
        1_u64.to_le_bytes().to_vec(),
        0_u32.to_le_bytes().to_vec(),
        0_u64.to_le_bytes().to_vec(),
    ]
    .concat();
    file.resize(file.len().next_multiple_of(32) + 4, 0);
    file
}
