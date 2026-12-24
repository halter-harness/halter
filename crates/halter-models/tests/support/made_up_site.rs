//! A made-up server that answers as Hugging Face does.

#![expect(
    clippy::unwrap_used,
    reason = "this file only belongs to tests, where a panic is a failed test"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use halter_core::server_url::ServerUrl;
use halter_models::HuggingFace;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// The version that every repository on the site is at.
pub(crate) const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// A server that answers each path with a stored status and text, and any other with 401, as the
/// site does. The text of a redirect is where it leads.
pub(crate) struct MadeUpSite {
    pub(crate) address: ServerUrl,
    pub(crate) site: HuggingFace,
    asked: Arc<Mutex<Vec<String>>>,
    pub(crate) task: JoinHandle<()>,
}

impl MadeUpSite {
    pub(crate) async fn start(answers: Vec<(String, u16, String)>) -> MadeUpSite {
        let answers = answers
            .into_iter()
            .map(|(path, status, text)| (path, (status, text)));
        let answers: Arc<HashMap<_, _>> = Arc::new(answers.collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let address = ServerUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&asked);
        let task = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                tokio::spawn(answer(connection, Arc::clone(&answers), Arc::clone(&noted)));
            }
        });
        MadeUpSite {
            site: HuggingFace::at(&address).unwrap(),
            address,
            asked,
            task,
        }
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Drop for MadeUpSite {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn answer(
    mut connection: TcpStream,
    answers: Arc<HashMap<String, (u16, String)>>,
    noted: Arc<Mutex<Vec<String>>>,
) {
    let mut request = String::new();
    let mut buffer = [0; 4096];
    while !request.contains("\r\n\r\n") {
        let read = connection.read(&mut buffer).await.unwrap();
        if read == 0 {
            return;
        }
        request.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    let path = request.split(' ').nth(1).unwrap().to_owned();
    let missing = (401, "{}".to_owned());
    let (status, text) = answers.get(&path).unwrap_or(&missing);
    noted.lock().unwrap().push(path);
    let location = if (300..400).contains(status) {
        format!("location: {text}\r\n")
    } else {
        String::new()
    };
    let reply = format!(
        "HTTP/1.1 {status} Made Up\r\n{location}content-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    connection.write_all(reply.as_bytes()).await.unwrap();
}

/// What the site answers about the model `id` with these files.
pub(crate) fn page_answer(id: &str, files: &[Value]) -> Value {
    json!({
        "_id": "0123456789abcdef01234567",
        "id": id,
        "sha": COMMIT,
        "gated": false,
        "pipeline_tag": "text-generation",
        "downloads": 1200,
        "cardData": {"license": "apache-2.0", "base_model": ["example-lab/example-8b"]},
        "siblings": files,
    })
}

pub(crate) fn path_of(id: &str) -> String {
    format!("/api/models/{id}?blobs=true")
}
