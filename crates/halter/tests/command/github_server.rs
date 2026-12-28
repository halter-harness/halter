//! GitHub's own MCP server, with the sign-in that Halter keeps for it. Nothing here reaches GitHub.

use std::fs;

use crate::dialog::Dialog;
use crate::mcp_review::flat;
use crate::mcp_servers::run;
use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, last_error_line};

const CONNECTION: &str = "0123456789abcdef0123456789abcdef";

fn turn_github_on(scratch: &Scratch) {
    let folder = scratch.path().join("home/.halter");
    fs::create_dir_all(&folder).unwrap();
    let policy = format!(
        "[checkpoints]\nenabled = false\n\
         [mcp.github]\ngithub_connection = \"{CONNECTION}\"\ntools = {{ issue_read = \"read\" }}\n\
         [[project]]\npath = \"{workspace}\"\nmcp = [\"github\"]\n",
        workspace = scratch.workspace().display(),
    );
    fs::write(folder.join("policy.toml"), policy).unwrap();
}

fn review(scratch: &Scratch) -> Dialog {
    Dialog::start(scratch.halter(&["mcp", "review", "github"]))
}

#[test]
fn without_its_sign_in_github_can_not_be_approved_and_a_session_goes_on_without_it() {
    let model = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    turn_github_on(&scratch);

    let (status, end) = review(&scratch).end();
    let line = "github can't be approved: Sign in to GitHub again: open MCP servers in /settings, \
                then github";
    assert!(flat(&end).contains(line), "{end}");
    assert_eq!(status, 2);

    let done = run(&scratch);
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
}

// Another system keeps the sign-in in a store of its own.
#[cfg(target_os = "linux")]
#[test]
fn the_review_says_that_the_sign_in_is_sent_before_it_is() {
    use halter_core::key_store::{KeyOwner, KeyStore};
    use serde_json::json;

    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    turn_github_on(&scratch);
    let sign_in = json!({
        "connection": CONNECTION,
        "account": { "login": "example", "id": 42 },
        "access_token": "ghu_madeupaccess",
        "refresh_token": "ghr_madeuprefresh",
        "expires_at": 4_102_444_800_i64,
    });
    KeyStore::in_a_file(&scratch.path().join("home/.halter"))
        .add(&KeyOwner::GitHub, &sign_in.to_string())
        .unwrap();

    let mut dialog = review(&scratch);
    let page = dialog.page();
    assert!(
        page.contains("Address       https://api.githubcopilot.com/mcp/\n"),
        "{page}"
    );
    assert!(
        page.contains("Key           your GitHub sign-in\n"),
        "{page}"
    );
    assert!(
        flat(&page).contains("and sends it the value of your GitHub sign-in."),
        "{page}"
    );
    assert!(!page.contains("ghu_"), "{page}");
    dialog.end_with("n");
}
