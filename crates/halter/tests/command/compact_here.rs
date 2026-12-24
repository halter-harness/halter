//! `/compact` in the session on the screen, and the digest it leaves in the user's pager.

use std::fs;

use crate::model_server::{ModelServer, text, with_tokens};
use crate::scratch::{Scratch, last_error_line};
use crate::screen::{
    CLEAR_SCREEN, Last, PAGER_READY, start_with_saving_pager, wait_for_the_prompts_end,
};

const NOTES: &str = "The parser drops empty lines.";

#[test]
fn a_session_compacted_at_the_terminal_shows_its_digest_in_the_pager() {
    // More than the 10,000 tokens of newest turns that stay when the limit is 40,000.
    let long_reply = with_tokens(text("The parser is read."), 1_000, 11_000);
    let server = ModelServer::start(vec![
        long_reply,
        text("It is done."),
        text(NOTES),
        text("Next."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    scratch.compact_early();
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("read the parser\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press("tidy it up\r");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    // The record tells of the end before the screen does, and the end takes a note away.
    halter.press_until_a_row("/compact for the lexer\r", "before the next turn");
    halter.press("carry on\r");
    halter.written.wait_for_a_row("read the digest");
    let before_the_pager = halter.written.seen.len();
    halter.press("\r");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);
    let after_the_pager = halter.written.seen.len();
    // The terminal is back in its normal mode for the pager, so a key reaches it with Enter.
    halter.press("\r");
    halter.written.wait_for_after(CLEAR_SCREEN, after_the_pager);
    let (ended, _) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    for wanted in ["Digest 1.", NOTES, "read the parser"] {
        assert!(shown.contains(wanted), "{wanted:?} in {shown:?}");
    }
}
