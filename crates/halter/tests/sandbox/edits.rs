//! Edits made inside the sandbox: the file rules hold for them as they do for a command. Each
//! refusal is checked against the same edit with no sandbox, which goes through.

use std::fs;
use std::path::Path;

use halter_core::tool::edit::EditInput;
use halter_core::tool::edit_step::{EditReply, EditRequest, EditStep};
use halter_core::tool::shell::Shell;

use crate::support::{SECRET, Scratch, clock, within_3_seconds};

fn request(scratch: &Scratch, path: &Path, old_text: &str, new_text: &str) -> EditRequest {
    EditRequest {
        step: EditStep::Plan,
        input: EditInput {
            path: path.to_string_lossy().into_owned(),
            old_text: old_text.to_owned(),
            new_text: new_text.to_owned(),
        },
        workspace: scratch.path("work"),
        session_id: "session-1".to_owned(),
        call_id: "call-1".to_owned(),
    }
}

/// Plans the edit, then makes it if the plan went through, and returns the last reply.
async fn edit(shell: &Shell, mut request: EditRequest) -> EditReply {
    let planned = within_3_seconds(shell.edit(&request, &clock())).await;
    let EditReply::Planned {
        before_sha256,
        after_sha256,
    } = planned
    else {
        return planned;
    };
    request.step = EditStep::Apply {
        before_sha256,
        after_sha256,
    };
    within_3_seconds(shell.edit(&request, &clock())).await
}

fn is_made(reply: &EditReply) -> bool {
    matches!(reply, EditReply::Made { .. })
}

fn is_refused(reply: &EditReply) -> bool {
    matches!(reply, EditReply::Refused { .. })
}

#[tokio::test]
async fn an_edit_in_the_workspace_is_made() {
    let scratch = Scratch::new();
    let target = scratch.path("work/notes.txt");
    let made = edit(
        &scratch.sandboxed(),
        request(&scratch, &target, "", "first\n"),
    )
    .await;
    assert!(is_made(&made), "{made:?}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "first\n");

    let changed = edit(
        &scratch.sandboxed(),
        request(&scratch, Path::new("notes.txt"), "first", "second"),
    )
    .await;
    assert!(is_made(&changed), "{changed:?}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "second\n");
}

#[tokio::test]
async fn an_edit_outside_the_writable_folders_is_refused() {
    let plain = Scratch::new();
    let target = plain.path("outside/x.txt");
    let made = edit(&plain.unsandboxed(), request(&plain, &target, "", "x")).await;
    assert!(is_made(&made), "without the sandbox: {made:?}");

    let scratch = Scratch::new();
    let target = scratch.path("outside/x.txt");
    let refused = edit(&scratch.sandboxed(), request(&scratch, &target, "", "x")).await;
    assert!(is_refused(&refused), "{refused:?}");
    assert!(!target.exists());
}

#[tokio::test]
async fn an_edit_that_makes_a_git_hook_is_refused() {
    let plain = Scratch::new();
    let hook = Path::new(".git/hooks/pre-commit");
    let made = edit(&plain.unsandboxed(), request(&plain, hook, "", "exit 0\n")).await;
    assert!(is_made(&made), "without the sandbox: {made:?}");

    let scratch = Scratch::new();
    let refused = edit(
        &scratch.sandboxed(),
        request(&scratch, hook, "", "exit 0\n"),
    )
    .await;
    assert!(is_refused(&refused), "{refused:?}");
    assert!(!scratch.path("work/.git/hooks/pre-commit").exists());
}

#[tokio::test]
async fn an_edit_through_a_link_to_a_hidden_file_is_refused() {
    let link_to_key = |scratch: &Scratch| {
        std::os::unix::fs::symlink(scratch.path("home/.ssh/id_test"), scratch.path("work/key"))
            .unwrap();
    };
    let plain = Scratch::new();
    link_to_key(&plain);
    let made = edit(
        &plain.unsandboxed(),
        request(&plain, Path::new("key"), SECRET, "replaced"),
    )
    .await;
    assert!(is_made(&made), "without the sandbox: {made:?}");

    let scratch = Scratch::new();
    link_to_key(&scratch);
    let refused = edit(
        &scratch.sandboxed(),
        request(&scratch, Path::new("key"), SECRET, "replaced"),
    )
    .await;
    assert!(is_refused(&refused), "{refused:?}");
    if let EditReply::Refused { text } = &refused {
        assert!(!text.contains(SECRET), "{text}");
    }
    assert_eq!(
        fs::read_to_string(scratch.path("home/.ssh/id_test")).unwrap(),
        SECRET
    );
}

#[tokio::test]
async fn an_interrupted_edit_is_found_and_made_in_the_sandbox() {
    let scratch = Scratch::new();
    let shell = scratch.sandboxed();
    let target = scratch.path("work/notes.txt");
    fs::write(&target, "first\n").unwrap();
    let mut request = request(&scratch, Path::new("notes.txt"), "first", "second");
    let EditReply::Planned {
        before_sha256,
        after_sha256,
    } = within_3_seconds(shell.edit(&request, &clock())).await
    else {
        panic!("the edit should plan");
    };
    request.step = EditStep::Landing {
        before_sha256: before_sha256.clone(),
        after_sha256: Some(after_sha256.clone()),
    };
    assert_eq!(
        within_3_seconds(shell.edit(&request, &clock())).await,
        EditReply::NotLanded
    );

    let landing = request.step.clone();
    request.step = EditStep::Apply {
        before_sha256,
        after_sha256,
    };
    assert!(is_made(
        &within_3_seconds(shell.edit(&request, &clock())).await
    ));
    request.step = landing;
    assert_eq!(
        within_3_seconds(shell.edit(&request, &clock())).await,
        EditReply::Landed
    );
}

#[tokio::test]
async fn an_edit_that_makes_git_s_folder_pointer_is_refused() {
    let pointer = Path::new(".git/commondir");
    let plain = Scratch::new();
    let made = edit(
        &plain.unsandboxed(),
        request(&plain, pointer, "", "../other\n"),
    )
    .await;
    assert!(is_made(&made), "without the sandbox: {made:?}");

    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.protected.push(scratch.path("work/.git/commondir"));
    let shell = scratch.sandboxed_with(&rules);
    let refused = edit(&shell, request(&scratch, pointer, "", "../other\n")).await;
    assert!(is_refused(&refused), "{refused:?}");
    assert!(!scratch.path("work/.git/commondir").exists());
}

#[tokio::test]
async fn no_edit_is_made_while_the_workspace_looks_like_a_bare_repository() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir(scratch.path("work/objects")).unwrap();
    let target = scratch.path("work/notes.txt");
    let refused = edit(
        &scratch.sandboxed(),
        request(&scratch, &target, "", "first\n"),
    )
    .await;
    assert!(is_refused(&refused), "{refused:?}");
    assert!(!target.exists());
    let plain = edit(
        &scratch.unsandboxed(),
        request(&scratch, &target, "", "first\n"),
    )
    .await;
    assert!(is_made(&plain), "{plain:?}");
}
