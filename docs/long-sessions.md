# Keeping the terminal fast in long sessions

Halter's screen got slower with every model call. At 335 calls, the length of the session that was reported as slow, one key press cost 25 ms of work. With longer command output it cost 85 ms. A new session needed 0.4 ms.

The cause was simple. Every frame laid out the whole conversation again, from the first prompt on, and then threw away all of it but the 30 or so rows that fit in the window.

Now a frame lays out what changed or came into sight, and nothing else. A key press costs 0.12 ms at 3 calls, at 335 and at 899. No feature was removed to get there.

## What was measured

There was no real record to work from, so these are made-up sessions. Each model call has a reply and one step. Seven steps in eight are commands that print 60 lines, about 3 KB. The eighth is an edit. "Long output" is the same session with 12 KB per command.

The window was 120x40 on an Apple silicon Mac, with a release build. Each number is the median of 40 tries, or of 20 window sizes for the resize. A change of view shows the slowest of 40, since the three views differ a lot. All of it covers Halter's own work: taking the key, then drawing the frame into memory.

| Action | Calls | Before | After |
|---|---|---|---|
| Key press | 3 | 0.37 ms | 0.13 ms |
| Key press | 335 | 24.6 ms | 0.12 ms |
| Key press | 899 | 66.0 ms | 0.12 ms |
| Key press | 335, long output | 85.2 ms | 0.12 ms |
| One wheel step | 3 | 0.38 ms | 0.13 ms |
| One wheel step | 335 | 25.3 ms | 0.13 ms |
| One wheel step | 335, long output | 88.0 ms | 0.13 ms |
| A piece of a streaming reply | 335 | 24.0 ms | 0.13 ms |
| New window size | 335 | 24.0 ms | 3.2 ms |
| New window size | 899 | 65.7 ms | 8.4 ms |
| Slowest change of view | 335 | 120.6 ms | 6.1 ms |
| Slowest change of view | 335, long output | 473.9 ms | 18.2 ms |

A development build is worse, and it's what `cargo run` gives you. There a key press at 335 calls took 108 ms, or 357 ms with long output. It takes 0.80 ms now in both.

Halter draws at most 30 frames a second, so a frame has 33 ms. The long output session missed that by a factor of 2.6 on every frame, and it did so for each letter, each wheel step and each word that streamed in.

Three things are missing from these numbers. They leave out the terminal program itself, which adds [between 2 and 28 ms on average](https://tomscii.sig7.se/2021/01/Typing-latency-of-Zutty) in one comparison of seven [1]. They come from a build without the TLS library, which the screen doesn't use. And Claude Code was not timed next to Halter, so nothing here says which of the two is faster.

## Why it got slower

Follow one letter. The key itself was always cheap, since it only changes the text box. The frame after it did this:

1. It wrapped every reply, command, edit and prompt of the session into styled rows, and read the Markdown of every reply again.
2. It cleaned the full output of every command, one small allocation per character, even where the folded view shows 7 lines of it.
3. It copied the text of every prompt, reply and command, in case someone clicked a copy icon that was thousands of rows out of sight.
4. It read the whole record twice to count the running jobs and helpers for the status line.

Step 2 was the expensive one. Four times the output took a key press from 24.6 to 85.2 ms, so about 20 of the 24.6 ms went into output that was mostly folded away.

The terminal never saw any of this. Halter already sent only the cells that changed, on the alternate screen, inside a synchronized update. The bytes were fine. The work to find them was not.

## What Claude Code does

Anthropic documents the design. The [fullscreen renderer](https://code.claude.com/docs/en/fullscreen) draws on the alternate screen, sends only the cells that changed, and keeps only visible messages in its render tree, "so memory stays constant regardless of conversation length" [2]. It came out on April 1, 2026 as ["virtualized scrollback"](https://code.claude.com/docs/en/changelog) in 2.1.89 [3]. The docs still call it a research preview.

An engineer on the team described the pipeline as closer to ["a small game engine"](https://x.com/trq212/status/2014051499798831291) than to a text interface: build the scene, lay it out, turn it into a grid of cells, compare that with the last grid [4]. A [later article](https://community.benhalpern.com/gabrielanhaia/why-claude-code-flickered-dec-mode-2026-cell-diffs-and-a-16-ms-frame-budget-5abd) gives the budget as about 16 ms a frame, 5 of them for the last steps [5]. I couldn't open the original post for those two figures, so treat them as second-hand.

The changelog taught me more than the design did. Virtual scrolling shipped in April, and the fixes for long sessions kept coming for seven more months [3]:

| Version | Date | What was fixed |
|---|---|---|
| 2.1.101 | April 10, 2026 | The virtual scroller kept dozens of old copies of the message list |
| 2.1.207 | July 11, 2026 | Keys lagged while a very long list, table or code block streamed |
| 2.1.216 | July 20, 2026 | Preparing messages took quadratic time, with stalls of several seconds |
| 2.1.232 | August 13, 2026 | The whole conversation was prepared again on every update |
| 2.1.246 | August 25, 2026 | Each drawn row held a full copy of a table about the transcript |
| 2.1.257 | September 1, 2026 | Too much was drawn again for each key, and streaming slowed as a reply grew |
| 2.1.273 | September 15, 2026 | Hook and sub-agent progress went through the whole conversation |
| 2.1.326 | November 16, 2026 | Typing, streaming and resizing got faster, "especially in long sessions" |

So drawing only what's visible is where the work starts. After that, some other piece of code walks the whole history on every update, and you find it one release at a time. That is the argument for a test that fails when it happens.

Claude Code isn't perfect here either. A user reported [typing lag at an 80.7 MB transcript](https://github.com/anthropics/claude-code/issues/112011), where sessions of up to 33 MB on the same machine were fine. A bot closed the report for inactivity, and nobody from the team had answered [6].

## What the others ran into

**Codex** is the closest relative: Rust, with the same drawing library. Its full transcript view [wrapped and measured every entry](https://github.com/openai/codex/issues/21945) each time it opened. The report asks for running totals of heights, rows kept per width, and layout of the visible part alone [7]. An [earlier change](https://github.com/openai/codex/pull/8693) had kept wrapped rows and tested that adding to them gives the same result as building them from scratch [8]. Today its [layout cache](https://github.com/openai/codex/blob/main/codex-rs/tui/src/transcript_view/layout.rs) is limited to 8 MB and drops old entries [9]. The report was closed in November with a note that the long case [hadn't been benchmarked](https://github.com/openai/codex/issues/21945) [7].

**OpenCode** had a renderer that [measured all text on every update](https://github.com/anomalyco/opencode/issues/6172), with a full core busy while a reply streamed in a session of 530 messages [10]. In July 2026 a user with about 1,200 messages still saw the screen [freeze for several seconds](https://github.com/anomalyco/opencode/issues/38435) after typing [11]. Its library, OpenTUI, skips painting what is out of sight but [still computes the layout of all of it](https://opentui.com/docs/components/scrollbox/) [12].

**Gemini CLI** moved to a [virtualized list](https://github.com/google-gemini/gemini-cli/pull/12567) so that "performance should now be fine even with an enormous conversation history" [13]. It [estimates heights](https://github.com/google-gemini/gemini-cli/blob/main/packages/cli/src/ui/components/MainContent.tsx) before it knows them [14]. **Qwen Code** [ported that list](https://github.com/QwenLM/qwen-code/blob/main/docs/design/virtual-viewport/README.md) after finding that a session of 1,000 turns meant 1,000 components drawn per change [15].

Some users asked for the shortcut, [a cap on how much history is kept](https://github.com/anomalyco/opencode/issues/9930) [16]. Halter doesn't need one. You can still scroll to the first prompt.

## What Halter does now

**It remembers heights and forgets rows.** Each item of the conversation keeps two numbers, its height and where it starts. A binary search finds the items in the window. Rows are kept for those alone, so what the screen holds of them depends on the window and not on the session.

**It can't miss a change.** The usual bug with kept rows is a stale one. The conversation is now a type of its own, in `crates/halter/src/ui/items.rs`, and the only way to change an item marks it for a new layout. Code that tries to change one behind its back doesn't compile. A step that runs is never kept, because its seconds counter moves.

**It counts jobs and helpers when they change.** The status line reads two stored values. A frame no longer opens the record.

**It measures text faster.** A new window size or view does need every height again. Plain ASCII text now takes a short path, and cleaning a text no longer allocates for each character. That brought a resize at 335 calls from 24 ms to 3.2 ms.

Heights are exact and not estimated. That costs a full pass after a resize, and in return the scroll position is always right. At 899 calls the pass takes 8.4 ms, which nobody will notice.

## What stops it coming back

No test here reads a clock, because a busy machine would make it fail at random. They count work or compare screens.

- `a_frame_of_a_long_session_lays_out_no_more_than_one_of_a_short_session` goes through typing, scrolling, paging, streaming and a new command at 335 calls and at 15. The number of items laid out has to be the same at every step.
- `a_frame_shows_the_same_without_reading_the_record` takes the record away and draws again. The screen has to be identical.
- `rows_kept_from_earlier_frames_are_those_of_a_new_layout` compares the kept rows with a layout from scratch after every event, then after changes of view, width and theme.
- `only_the_rows_in_sight_are_kept` checks that memory for rows follows the window.
- `a_step_that_runs_counts_on_from_frame_to_frame` keeps the seconds counter alive.

Putting the old behaviour back makes the first one fail.

## What is still open

These are in the order I'd take them.

1. **The terminal's size is asked for on every frame.** Halter's drawing library opens `/dev/tty` each time to do it. Codex traced [stalls of up to 9 seconds](https://github.com/openai/codex/issues/24527) to that call when the machine or the terminal was busy, in new sessions too [17]. I found the same call in Halter's path and have not seen it stall. The remedy is to ask only when the window reports a new size.
2. **A letter can wait for a full frame.** After a frame, the loop sleeps up to 33 ms and not just for what is left of the 33. Fast typists get the worst of it. In a [study with 31 people](https://dl.acm.org/doi/fullHtml/10.1145/3626705.3627784), 200 ms of delay instead of 20 ms made correcting text measurably harder, and fast typists seemed likelier to notice [18]. Dan Luu cites work where people notice [as little as 2 ms](https://danluu.com/keyboard-latency) in simple tasks [19].
3. **A very long reply is read again for each piece that streams in.** This grows with the reply and not with the session. Claude Code needed two fixes for it, in 2.1.207 and 2.1.257.
4. **A resize still visits every item.** At several thousand calls it would pass 33 ms. Codex avoids that by [tying the scroll position to an entry](https://github.com/openai/codex/blob/main/codex-rs/tui/src/transcript_view.rs) and not to a row number, so it can lay out from the window outwards [20].
5. **Some work per model call still grows.** The meter reads the whole record after each reply, 0.04 ms at 899 calls. The status page took 0.7 ms a frame there. Neither can be felt.

The next measurement worth making is with a camera or a tool like [Typometer](https://github.com/pavelfatin/typometer) [21], on Halter and Claude Code in the same terminal with sessions of the same length. That would settle how close the two are.

## Sources

Read on December 28, 2026.

1. Zutty, [typing latency of terminals](https://tomscii.sig7.se/2021/01/Typing-latency-of-Zutty), 2021
2. Claude Code docs, [Fullscreen rendering](https://code.claude.com/docs/en/fullscreen)
3. Claude Code docs, [Changelog](https://code.claude.com/docs/en/changelog)
4. Thariq, Anthropic, [thread on the renderer](https://x.com/trq212/status/2014051499798831291), January 21, 2026
5. G. Anhaia, [Why Claude Code Flickered](https://community.benhalpern.com/gabrielanhaia/why-claude-code-flickered-dec-mode-2026-cell-diffs-and-a-16-ms-frame-budget-5abd), October 20, 2026, marked as AI-assisted by its author
6. Claude Code, [issue 112011](https://github.com/anthropics/claude-code/issues/112011), November 24, 2026
7. Codex, [issue 21945](https://github.com/openai/codex/issues/21945), May 9 to November 27, 2026
8. Codex, [pull request 8693](https://github.com/openai/codex/pull/8693), January 3, 2026
9. Codex, [`transcript_view/layout.rs`](https://github.com/openai/codex/blob/main/codex-rs/tui/src/transcript_view/layout.rs)
10. OpenCode, [issue 6172](https://github.com/anomalyco/opencode/issues/6172), December 25, 2025
11. OpenCode, [issue 38435](https://github.com/anomalyco/opencode/issues/38435), July 23, 2026
12. OpenTUI docs, [ScrollBox](https://opentui.com/docs/components/scrollbox/)
13. Gemini CLI, [pull request 12567](https://github.com/google-gemini/gemini-cli/pull/12567), November 5, 2025
14. Gemini CLI, [`MainContent.tsx`](https://github.com/google-gemini/gemini-cli/blob/main/packages/cli/src/ui/components/MainContent.tsx)
15. Qwen Code, [Virtual viewport for long conversations](https://github.com/QwenLM/qwen-code/blob/main/docs/design/virtual-viewport/README.md)
16. OpenCode, [issue 9930](https://github.com/anomalyco/opencode/issues/9930), January 22, 2026
17. Codex, [issue 24527](https://github.com/openai/codex/issues/24527), May 26, 2026
18. [Effects of Text Input Latency on Performance and Task Load](https://dl.acm.org/doi/fullHtml/10.1145/3626705.3627784), ACM. Copying text was not significantly affected
19. D. Luu, [Keyboard latency](https://danluu.com/keyboard-latency)
20. Codex, [`transcript_view.rs`](https://github.com/openai/codex/blob/main/codex-rs/tui/src/transcript_view.rs)
21. P. Fatin, [Typometer](https://github.com/pavelfatin/typometer)
