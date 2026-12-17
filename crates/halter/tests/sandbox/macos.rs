//! What only the macOS sandbox does: Unix sockets only in the workspace, no view of Halter's
//! own process, and a temporary folder named by TMPDIR.

use crate::support::{Scratch, exit_code, without_and_with};

#[tokio::test]
async fn a_unix_socket_outside_the_workspace_cannot_be_made() {
    let scratch = Scratch::new();
    let socket = scratch.path("outside/s");
    let command = format!(
        "python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind(\"{}\")' && rm '{}'",
        socket.display(),
        socket.display()
    );
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_unix_socket_in_the_workspace_can_be_made() {
    let scratch = Scratch::new();
    let command = "python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind(\"s\")'";
    let run = crate::support::run(&mut scratch.sandboxed(), command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn ps_cannot_show_halters_environment() {
    let scratch = Scratch::new();
    let command = format!("ps eww -p {} | grep -q PATH=", std::process::id());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}
