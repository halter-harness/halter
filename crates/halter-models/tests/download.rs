//! Downloads text from a local server that sends stored, made-up replies.

#[path = "support/scripted_server.rs"]
mod scripted_server;

use std::time::Duration;

use halter_models::{DownloadError, download_text};
use scripted_server::{Reply, ScriptedServer};

const WAIT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn a_file_is_downloaded_as_text() {
    let body = r#"{"id": "example", "models": {}}"#;
    let server = ScriptedServer::start(vec![Reply::stream(body)]).await;
    let url = format!("{}/providers/example.json", server.base_url());

    assert_eq!(download_text(&url, WAIT, 1024).await.as_deref(), Ok(body));
    let request = &server.requests()[0];
    assert_eq!(request.path, "/providers/example.json");
    assert!(request.header("user-agent").unwrap().starts_with("halter/"));
    assert_eq!(request.body, serde_json::Value::Null);
}

#[tokio::test]
async fn a_status_other_than_200_gives_no_text() {
    let server = ScriptedServer::start(vec![
        Reply::status(404, "not here"),
        Reply::status(301, "").with_header("location", "http://127.0.0.1:1/elsewhere"),
    ])
    .await;
    let url = format!("{}/missing.json", server.base_url());

    assert_eq!(
        download_text(&url, WAIT, 1024).await,
        Err(DownloadError::Status(404))
    );
    assert_eq!(
        download_text(&url, WAIT, 1024).await,
        Err(DownloadError::Status(301))
    );
}

#[tokio::test]
async fn a_body_past_the_limit_is_refused() {
    let server = ScriptedServer::start(vec![
        Reply::stream(&"x".repeat(100)),
        Reply::stream(&"x".repeat(100)),
    ])
    .await;
    let url = format!("{}/big.json", server.base_url());

    assert_eq!(
        download_text(&url, WAIT, 99).await,
        Err(DownloadError::TooLarge)
    );
    assert_eq!(
        download_text(&url, WAIT, 100).await.map(|text| text.len()),
        Ok(100)
    );
}

#[tokio::test]
async fn a_body_that_is_not_utf8_is_refused() {
    let server = ScriptedServer::start(vec![Reply::status(200, [0xff, 0xfe])]).await;
    let url = format!("{}/odd.json", server.base_url());

    assert_eq!(
        download_text(&url, WAIT, 1024).await,
        Err(DownloadError::NotText)
    );
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_gives_no_text() {
    // Port 1 on the local machine has nothing listening.
    let text = download_text("http://127.0.0.1:1/prices.json", WAIT, 1024).await;
    assert_eq!(text, Err(DownloadError::Unreachable));
}

#[tokio::test]
async fn a_server_that_goes_quiet_runs_out_the_wait() {
    let server = ScriptedServer::start(vec![Reply::silence()]).await;
    let url = format!("{}/slow.json", server.base_url());

    let (text, _) = server
        .call_pausing_time_once_quiet(download_text(&url, WAIT, 1024))
        .await;

    assert_eq!(text, Err(DownloadError::TimedOut));
}
