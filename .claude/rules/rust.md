# Rust code

## Shape

- One idea per file, and the file is named after it. No `utils.rs`, `helpers.rs` or `common.rs`. No `mod.rs`: write `src/name.rs`.
- A name is made of full words and says what the thing does. `retry_budget` is a good name. `mgr2` is not, and neither is a type called `Manager` or `Handler` when a plainer word exists.
- A function does one job. If its description needs the word "and", split it. Past about 50 lines it needs a reason.
- No boolean parameter that switches between two behaviours. Write two functions.
- Items are private by default. Use `pub(crate)` inside a crate, and `pub` only for what another crate uses.
- A new trait, generic parameter or wrapper type arrives with its second real use, not its first.
- A new dependency goes in the workspace `Cargo.toml`, only when the task needs it, and the report to the owner names it.

## Failures

- A failure that can happen in normal use is a value. A library crate returns its own error enum that names each case. Only the `halter` binary turns errors into messages and exit statuses.
- A failure is handled or passed up with `?`. Never drop one with `let _ =` or `.ok()` unless a comment says why that is safe.
- `unwrap` appears only inside test functions. `expect("...")` appears only where the value cannot be missing, and its message says why.
- A panic means a bug in Halter. Bad input, a failed model call or a failed command never panics.
- A `match` on one of Halter's own enums lists every variant, with no `_ =>` arm, so a new variant does not compile until it is handled.

## Time, ids and the outside world

- No code reads the clock, sleeps or makes a random id on its own. The clock and the id source are passed in, so a test controls both.
- Only Halter's own plain data crosses a crate boundary. No type, error or field name from a provider's API or an HTTP library appears outside the adapter that talks to it.
- Library crates never print. They return values or send events, and the `halter` binary owns the terminal.
- A secret never reaches a log, an error message, an event, the session record or `Debug` output.

## Async

- No lock is held across an `.await`.
- Every spawned task and child process has an owner that waits for it or stops it. Nothing is left running by accident.
- Futures in a public interface are `Send`.

## Lints

- Never switch a lint off to get a pass. When a lint is wrong for one item, put `#[expect(lint, reason = "...")]` on that item. Never use `#[allow]`.
