//! What a digest says of the files that calls changed, and a cancel while Halter finds that out.

use super::*;

/// A session whose first command has to leave the model's view before the third request.
async fn over_its_limit(scratch: &Scratch) -> Running {
    let policy = Policy::default();
    let checkpoints = scratch.store(&policy.checkpoints).await;
    let mut setup = scratch.setup(&clock(), policy, checkpoints, WhenAsked::Refuse);
    setup.profile.model.window_tokens = Some(128_000);
    let asks = |id: &str, command: &str, output_tokens: u64| {
        let mut asked = reply(StopReason::ToolUse, vec![shell(id, command)])?;
        asked.usage = Some(Usage {
            input_tokens: 100_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens,
        });
        Ok(asked)
    };
    let script = vec![
        asks("call_1", "echo one > state.txt", 10),
        asks("call_2", "true", 21_000),
        // It writes no notes, and then nothing more.
        reply(StopReason::EndTurn, Vec::new()),
        reply(StopReason::EndTurn, Vec::new()),
    ];
    let model = ScriptedModel::new(script);
    Running {
        handle: start(setup, "change the state".to_owned(), model, None).unwrap(),
        lines: Vec::new(),
    }
}

fn digest_in(lines: &[Line]) -> Option<&str> {
    lines.iter().find_map(|line| match &line.entry {
        Entry::Compacted { digest, .. } => Some(digest.as_str()),
        _ => None,
    })
}

#[tokio::test]
async fn a_digest_names_the_files_that_each_call_changed() {
    let scratch = Scratch::new();
    let file = |contents: &str| json!({"at": "file", "contents": contents, "mode": 420});
    let changed = json!({"path": "state.txt", "before": file("a"), "after": file("b")});
    let answer = json!({"answer": {"Ok": [{"changes": [changed]}]}});
    let compare = scratch.path("store/answers/compare");
    fs::write(compare, format!("echo '{answer}'")).unwrap();

    let (end, lines) = over_its_limit(&scratch).await.end().await;

    assert_eq!(end, EndReason::Completed);
    let digest = digest_in(&lines).unwrap();
    assert!(digest.contains("\n    changed \"state.txt\"\n"), "{digest}");
    assert!(
        digest.contains("\n1 file changed: \"state.txt\"\n"),
        "{digest}"
    );
    let jobs = scratch.jobs();
    let compared: Vec<&Value> = jobs.iter().filter(|job| job["job"] == "compare").collect();
    // The call that stays in view is not looked at.
    let pairs = json!([{"before": "snapshot 2", "after": "snapshot 3"}]);
    assert_eq!(compared.len(), 1);
    assert_eq!(compared[0]["pairs"], pairs);
}

#[tokio::test]
async fn a_digest_does_not_say_that_nothing_changed_where_nobody_had_looked() {
    for (not_known, is_told) in [(json!({}), false), (json!({"not_known": ["src"]}), true)] {
        let scratch = Scratch::new();
        let answer = json!({"answer": {"Ok": [{"changes": [], "changed_unknown": not_known}]}});
        let compare = scratch.path("store/answers/compare");
        fs::write(compare, format!("echo '{answer}'")).unwrap();

        let (_, lines) = over_its_limit(&scratch).await.end().await;

        let digest = digest_in(&lines).unwrap();
        let told = "Not known: what 1 call changed, since there was no snapshot";
        assert_eq!(digest.contains(told), is_told, "{digest}");
    }
}

#[tokio::test]
async fn a_cancel_before_a_compaction_is_written_ends_the_prompt_without_one() {
    let scratch = Scratch::new();
    let (pipe, wait) = hold(&scratch);
    fs::write(scratch.path("store/answers/compare"), &wait).unwrap();
    let mut running = over_its_limit(&scratch).await;
    running
        .until(
            |entry| matches!(entry, Entry::ToolCallFinished { call_id, .. } if call_id == "call_2"),
        )
        .await;
    // The pipe opens once the store reads it.
    let (opens, opened) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || opens.send(fs::OpenOptions::new().write(true).open(pipe)));
    let open_pipe = within_3_seconds(opened).await.unwrap().unwrap();
    running.cancel().await;

    let (end, lines) = running.end().await;

    drop(open_pipe);
    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(digest_in(&lines), None);
}
