# Halter

Halter is an open-source agent harness: the program that sits between a language model and your terminal, and turns the model's replies into commands, file edits and answers.

**It is being built.** `halter run` and `halter resume` work from a terminal with nobody attending, `halter` alone opens the terminal UI, and every command runs in the operating system's sandbox. The rest comes later.

## What it aims to be

- A thin core, written in Rust and shipped as one binary called `halter`.
- Good with open-weight and local models, not only the largest hosted ones.
- Honest about cost: what each turn costs, shown as it happens.
- Changed only by evidence. Every change that claims to make Halter better is tested side by side against the version before it, and the result is kept here whether it passed or not. See [`experiments/`](experiments/).

These are aims, not claims. The experiment log will show how close it gets.

## Layout

| Path | What it is |
|---|---|
| `crates/halter-core/` | The loop, its events, the session record and the model interface. It names no provider and has no HTTP client |
| `crates/halter-models/` | The model adapters, one per provider API |
| `crates/halter-pages/` | Turns Markdown into web pages that run no script, and puts small apps in a locked frame |
| `crates/halter-reader/` | What the process that opens a stranger's file does with it |
| `crates/halter/` | The `halter` binary, published as `halter-harness`: the command line and the one place that builds an adapter |
| `schemas/` | The JSON Schema of the session record, generated from the Rust types and checked in |
| `python/` | A small Python package, `halter-harness`, for the Harbor adapter and the eval tools. It talks to the binary across a process boundary, never in-process |
| `experiments/` | One folder per experiment, with the schemas CI checks them against |
| `scripts/` | Small scripts CI runs |
| `deny.toml` | The rules the weekly dependency check applies |

## Build and check

```sh
scripts/check.sh                # every check a change must pass
cargo run -- --version          # prints: halter 0.0.1 (commit <the commit it was built from>)
```

## Guides

- [Installing packages](docs/package-managers.md): the hosts each package manager needs
- [Keys in commands](docs/keys.md)
- [Working with a database](docs/databases.md)
- [Projects that use Docker](docs/docker-projects.md)
- [Dev containers](docs/dev-containers.md)
- [Other machines over SSH](docs/other-machines.md)
- [Notebooks](docs/notebooks.md)
- [GitHub issues, pull requests and pushes](docs/github.md)
- [Open models on your machine](docs/open-models.md)
- [Checking your own web pages in a browser](docs/browser-check.md)

## Run it

Type `halter` in a project. The first time, Halter looks for API keys in your environment variables and for model servers on your machine, shows the models it can use and asks which one to start with. Without a key you can paste one there. It writes your choice to `~/.halter/profile.toml`, and `/model` changes it later.

You can also write a profile yourself. It names the model and the variable that holds its key:

```toml
schema_version = 1

[model]
provider = "openai-compatible"   # or "anthropic", which also needs effort = "high" or another level
id = "deepseek-flash"
base_url = "https://api.deepseek.com"
api_key_env = "DEEPSEEK_API_KEY"
```

For an OpenAI model, use `provider = "openai-responses"`, which leaves `base_url` out to reach OpenAI's own API. Other hosts of that format, such as DeepSeek, name theirs.

```sh
halter run "make the failing test pass" --profile profile.toml
halter run - --profile profile.toml --output json < task.txt   # JSON lines, one per event
```

Each session is a folder under `~/.halter/sessions`, or under `$HALTER_HOME/sessions` when that is set. Its `record.jsonl` holds every step, and with `--output json` standard output carries the same lines. Ctrl-C or SIGTERM cancels the prompt, and a second one exits at once. The exit status is 0 when the prompt completed, 1 when it stopped at a cap, the model stopped short or the check did not pass, 2 when the command could not run, 3 when the model provider kept failing, 4 when the record could not be read or written, 5 when a command the gate stopped waits for a decision and 130 when it was cancelled. A run that exits with 5 names the call in its last line; `halter resume <session> --allow <call>` or `--refuse <call>` answers it and carries on.

`--check` names a command that tells good work from bad, as in `halter run --check "make test" "fix the date parser" --profile profile.toml`. Halter runs it once before any work and then each time the model says it is done, and only an exit code of 0 lets the prompt end as completed. A failure goes back to the model with its output, up to 3 times in one prompt. A check that can't start, runs longer than 30 minutes or is stopped is never a pass, and no work starts on one that can't start. Ctrl-C stops a check that runs, and the exit status is then 1. It runs in the sandbox like the model's commands and gets no credential. It runs several times, so it must be safe to repeat. A check whose output goes only into `tail`, `tee` or `cat`, as in `pytest | tail`, fails when the program before the pipe does. Halter refuses one that can never fail, such as `pytest | head` or `make test || true`, and says what to give instead. It also refuses one with a pipe that would go on hiding a failure, such as `bash -c 'pytest | tail'`. A session keeps its check when you resume it, and `halter resume --check` names another. In the terminal UI, `/check make test` names one in the open session and `/check off` takes it away. There it runs when the prompt changed a file, so a question ends without it, and the status line says whether it passed.

`halter report <session id>` prints what happened in a session as Markdown, for when you were away: the question that waits for you, what you asked and how each prompt ended, each run of the check, the files that changed, what left the machine and what needs a look, such as a command that failed and never ran again. Halter reads it from the record and asks no model, so it costs nothing and says the same each time. Without checkpoints, and while the session is open elsewhere, it names only the files that the edit tool changed, and says so. In the terminal UI, `/report` shows the same, and Enter on a row opens the conversation where it happened. A prompt that ran for more than 10 minutes gets a short form of it when it ends.

`halter inspect` has a model try the work of your last session in the folder against what you asked for. It prints each fault with the words it breaks, the command that shows it and what that command printed. The session has to be closed and checkpoints on, and `halter inspect <session id>` takes an earlier one. The model gets your messages, the list of what ran, a diff of what the session changed and the session's last words, and its commands run in the sandbox. Halter puts back what they change in the project, unless it is killed meanwhile. Nothing goes to the session, so you decide what to fix. It runs on the session's own model, or on the one of the profile that `--profile` or [your policy file](#the-inspector) names, and costs what that model costs. Most faults it prints are real, but it finds only a few of those that are there, so an inspection that shows none doesn't mean that the work is right.

`halter resume <session id>` carries on a session that was cut off, by a crash or a kill, from its record: a command that was running when Halter stopped is reported to the model as unknown, an interrupted edit is finished or reported by the file's hash, and nothing is run twice. `halter resume <session id> "<next prompt>"` gives a finished session its next prompt, with the whole history before it. A resume uses the model and endpoint the session began with, and takes new caps from its flags.

`halter --resume` lists the workspace's earlier sessions and opens the one you pick in the terminal UI, with its conversation as it was. `halter --resume <session id>` opens one directly. A prompt that was cut off waits there until you carry it on with return or stop it with `s` twice. The model, the sandbox and the workspace stay the session's own.

`/new` in the terminal UI starts a new session without leaving Halter, with the flags Halter was started with and your profile and policy files read again. The session before it closes once the new one has started and keeps its record. A cost cap counts from zero again, and your files stay as they are. `/resume` lists the project's earlier sessions over the one you are in and opens the one you pick in its place, as `halter --resume` would. Started with `--read-only` or `--sandbox os`, Halter opens no session there that goes beyond the flag.

`/diff` in the terminal UI shows every file that Halter changed since the session began, first as a list and then line by line. It compares the checkpoint from before the first change with your files as they are now, so it also shows what a command changed and what you have committed since. It needs no git repository. A file that you changed too is only named, and so is one that changed while a command was cut off. A change of permissions alone is not shown.

While Halter works on a prompt or downloads a model, it keeps an idle Mac awake with macOS's own `caffeinate`. The Mac may go to sleep while a question waits for you, and closing the lid always puts a laptop to sleep. That time counts against no limit. The terminal's bell rings when a question waits for you and when a prompt of more than a minute ends, and `/bell off` turns it off.

A model call that fails is tried five times, which takes about 15 seconds. When the model is rate limited, overloaded, down or out of reach, the terminal UI and an editor's session then keep trying for up to an hour, with waits that grow to 5 minutes. The status line says since when Halter waits and when it tries next, and Esc stops it. The wait counts against the prompt's time limit. When the hour is over the prompt ends, and the next one goes on from there. `wait_for_model_minutes` in your policy file sets another wait, and 0 turns it off. `halter run` and `halter resume` don't wait unless you pass `--wait-for-model-minutes N`. A wrong key, an empty balance or a refused request ends the prompt at once.

In the terminal, each tool step starts with a heading and its status. Click its `▸` or heading
to open just that step's command, output or diff. Click `▾` to close it. Ctrl+O still changes the
view for the whole conversation, and `?` lists the keys.

## Changing the model

In the terminal UI, `/model` lists the models you used before and every provider you have a key for, with prices per 1M tokens and the context window. Some models cost more when a prompt is long, such as over 272K tokens, or in a provider's peak hours: the page says so under the model, and Halter counts the higher price only for the calls that pay it. Return goes on with the one you are on, in this session and in new ones, and `s` in this session only. The left and right arrows change its reasoning effort, and `/` searches all models. `/model opus` skips the page when only one model matches. A prompt that is running ends on the model it has. When a session opens and its model's key is gone, `/model` opens first, and nothing is sent until you add a key or pick another model.

New sessions start with the model in `~/.halter/profile.toml`, which `e` opens. Return changes only the model, its prices and the context limits there, and keeps your comments. A session started with `--profile`, `--model` or `--base-url` saves nothing.

When the session has a conversation, Halter asks what becomes of it. You can keep it: the new model reads all of it, which none of its prompt cache holds yet, so the first call costs more, and the page says about how much. Or you can rewind the last prompt and try it again: its turns and its changes to files are undone, and the prompt goes back in the writing area. That usually works better when the old model got stuck. A conversation that doesn't fit the new model's context window needs a new session. A model picked while a prompt runs keeps the conversation.

While Halter waits for you, the status line counts down to when the provider drops the prompt cache, as in `cache 96%, 4m left`. Each model call starts the time again. Anthropic and Kimi K3 state 5 minutes, Groq 2 hours, Cerebras at least 5 minutes, and OpenAI at least 30 minutes from GPT-5.6 on. `/status` says how much more the next call can cost once the cache is gone. Other providers, DeepSeek among them, state no fixed time, so there is no countdown.

Halter closes the session and opens it again with the new model, under the same id. Reasoning that belongs to the old model is left out. Each call is priced with the model that made it, and a rewind keeps the new model. When the model can't be used, for example because its key is missing or the session has a cost cap and the model has no known price, Halter says why and the session stays as it was.

A model server that runs on your machine stands on the page too: Ollama, LM Studio, llama.cpp, vLLM or Docker Model Runner on its usual port, or on the ports in `HALTER_MODEL_PORTS`, such as `8000,11500`. Its list says which models Halter can work with and why not the others. A model needs tool calling and a context window of at least 32K. Ollama and LM Studio often set a smaller one than the model allows, so raise it there. Any program can answer on such a port, so Halter asks before the first conversation goes to one and remembers your yes for that address. It asks each time about a model that Ollama runs in its cloud, and never makes one the model of new sessions.

`Download an open model` on the page gets one from Hugging Face, and Halter runs it itself, in a sandbox without a network. It works on Macs with Apple silicon and on Linux with an x86-64 processor. `halter models` does the same from a shell. [The page on open models](docs/open-models.md) says what Halter checks.

`Add an API key` on the page takes a key for one of 16 providers. You paste it, Halter tests it with one free request to that provider, and saves it only when the provider takes it: in the macOS Keychain, or on Linux in `~/.halter/keys.json`, which only you can read. The key never shows on the screen or in the session record, and commands can't read it. An environment variable such as `OPENAI_API_KEY` comes before a saved key. macOS takes each new build of Halter for another program, so after an update it asks for your Mac's password when Halter first needs a saved key. `Always Allow` settles that until the next update. `/model` lists saved keys by a copy of their names in `~/.halter/key-names.json`, without a question from macOS. With `--sandbox outside` Halter saves no key, since a command could read it there.

To save another key for the same provider, open **Settings → API keys**. In `/model`, press `a` on a model to choose its saved key, or the key in an environment variable. `s` uses the choice in this session only; Return uses it here and for new sessions when your profile is not set by a flag. A profile can name a saved key with `key = "work"` instead of `api_key_env`. A missing named key never falls back to another account. The `default` slot is the original replaceable key, not a separate named account. A key that this session, new sessions or a profile named in the policy file uses can't be renamed or removed.

From hosted providers the page shows only models with tool calling, since Halter needs it. Press `r` on the main model list to look again after starting or changing a local model server. Discovery stays on your machine. `~/.halter/models.toml` holds which models you used last, and never a key.

## In an editor

`halter acp` lets an editor run Halter, over the [Agent Client Protocol](https://agentclientprotocol.com). In Zed it is one entry in `settings.json`:

```json
{
  "agent_servers": {
    "Halter": { "type": "custom", "command": "halter", "args": ["acp", "--person-answers"] }
  }
}
```

It uses `~/.halter/profile.toml` and your policy, and takes the flags of `halter` for the profile, the model, the sandbox and the caps. The variable that holds the model's key has to be in the environment the editor starts Halter with.

Each conversation in the editor is a session of its own, with a record like any other. The editor lists your earlier sessions and opens them again, those you started in the terminal too, and `halter --resume` opens one from the editor in the terminal. A session opens only in the project it works in, and in one place at a time. It keeps its own model, sandbox and record, and everything you approved is checked again. When its last prompt was cut off, your next message carries it on, and a question that was open is asked again. `halter rewind` takes a session back once it is closed.

The editor shows the replies, each command and edit with its output, and what Halter has to say, such as why it takes no checkpoints. Text files you attach are sent with the prompt, and what they say never counts as something you asked for. A picture you attach is sent too when the model reads pictures, and otherwise the editor says why it isn't. A picture the model looks at shows in the editor. Halter reads and writes files itself, inside its sandbox, and never through the editor. Halter does not use the MCP servers an editor offers, since you have not approved them. It names each one with the lines that add it to your policy, or says why your policy can't take it. A server started with `npx`, for example, has to be installed first.

What Halter would ask you in the terminal, it asks in the editor: before a command that your policy or Halter's own list stops, before a command gets a credential marked `ask`, and before a call to a server's tool marked `ask`. The question shows the whole command, why it stopped and what it can reach, and has two answers: run it this once, or don't. Closing it is a no for this one time, and so is an editor that can't ask. The record names the editor with each answer.

An editor can be set to say yes to everything, and then nobody reads a question. `--person-answers` is your word that you answer in this editor yourself. Only with it does Halter also ask there whether to allow a host for the session, turn on web search or open an address nobody gave. Without it those are refused, whatever the editor would say. Leave it out when an editor or a script answers for you.

Your approved skills are slash commands in the editor: `/pdf fill in the form` calls the skill `pdf`.

## Checkpoints

Halter keeps a snapshot of the workspace before and after every command and edit, so the record says which files each step changed. The snapshots live in a git store of Halter's own, one per project, under `~/.halter/checkpoints`. Your repository and its index are never touched, and a folder that is no git repository gets checkpoints too. Any git from 2.39.1 will do. The system tells Halter which files changed, so a snapshot doesn't look at all of them, and there is no limit on the number of files. A program that writes to a file through memory counts as changing it once it closes the file.

When a session starts, Halter copies the workspace in the background, and commands don't wait for that. The screen and `/status` say how far the copy is. The first one of a project reads every file. Later ones find most of it stored. When a command changes a file that is not copied yet, a rewind can only name it and not put it back. While the disk has less than 2 GB free, the copy waits and no snapshots are taken around commands and edits, so what changes then can't be taken back.

A snapshot leaves out ignored folders such as `node_modules/`, ignored files over 1 MB, files over 10 MB, files that can't be read, nested repositories and your own `.git`. When a snapshot fails the call still runs, and the record says what went wrong. The exception is a command that would delete or overwrite files of the workspace for good, such as `rm -rf src`, `find . -delete` or `git reset --hard`: with a snapshot that holds those files it runs unasked. Without one, or while some of them are not copied yet, it stops for a decision first. That list is short and made of what the command says: a plain `rm notes.txt`, or a command Halter can't read, runs either way. A session in your home folder itself takes none and says so.

Linux lets each user watch only so many folders. The ones past that limit are in no snapshot, and `/status` gives the command that raises it. A folder of another machine's disk inside the workspace is in no snapshot either. When the whole workspace is on such a disk, Halter looks at every file for each snapshot, the first command waits until all of them are stored, and in a workspace of more than 300,000 files or 4 GB it takes none.

`halter rewind <session id>` takes a session back to just before one of its prompts. `--list` prints the lines it can go back to, and `--to <line>` goes there, with the files and the conversation. `--conversation` or `--files` takes back one of the two, and `--preview` only says what would happen. A file goes back only when Halter alone changed it since, so your own edits stay, and the receipt names every file that was left alone. A rewind can be undone: `--list` has the line each one began from. The session has to be stopped.

`--no-checkpoints` switches them off for one session, and `enabled = false` under `[checkpoints]` in your policy file for all of them. With checkpoints switched off that way, nobody is asked about such commands.

## Background jobs

A command that has to keep running, such as a dev server or a long test run, can go on as a background job while the model works. The model starts one itself, waits for it or stops it, and hears of its end with the next result. Up to five run at once. Jobs exist in the `os` sandbox only, so a session with `--sandbox outside` has none.

`/jobs` in the terminal UI lists them with their state, their ports and how much they printed. Return opens a job's output and `s` stops the job. The status line shows how many run.

A job names the ports it serves, up to four. Commands and later jobs then reach it at `http://localhost:5173`, and so does your browser. Every other local port stays as closed as before. The page runs in your browser and not in the sandbox, so it can reach any site and gets the cookies of your other `localhost` pages, as with a server you start yourself.

A job runs in a sandbox of its own with the rules of a command, never gets a credential and can't write to `.git`. When the gate stops a command and you are asked about it, every job is paused from the question on until you refuse the command or it has ended. So no job can change what you read before you answer, and a server doesn't answer meanwhile. The question says so. Jobs are also paused while a command with a credential runs. When the command that you allow is itself a job, the others go on once it has started, so they can change a file that it reads later. A hook that runs before a command runs again after your yes, while the jobs stand still, so it must not wait for one. In `halter run` a question that waits for you ends the run and its jobs. With `when_asked = "wait"` they are stopped before the question, so that it shows what they changed as they stopped.

Jobs end with the session. In `halter run` they stop once the prompt has ended. Closing Halter asks first when some run, and a rewind stops them too. When Halter itself is killed, its jobs are killed with it, and a resumed session is told which ones were cut off and starts none again.

## Explorers

With `[explore]` and `enabled = true` in `~/.halter/policy.toml`, the model in the terminal UI can ask an explorer about the code, such as "where is the retry limit read?". An explorer is a second conversation with the same model. It searches and reads in the sandbox, where it can't change the workspace, and only its answer reaches your session, with files and line numbers. Up to four run at the same time, each for at most 30 model calls and 10 minutes. What they spend counts toward the session's cost and its cap. They are off unless you turn them on, and `halter run`, editors and `--sandbox outside` have none.

`/settings` switches them on and off too, in the open session as well. The status line counts those that run. `/helpers` lists every one with its question, tokens and cost, and `return` there opens its whole conversation in your pager.

## The advisor

The model in the terminal UI can ask a stronger one for advice, such as a frontier model beside a cheap one that does the work. To set it up, open `/settings`, go to the Advisor row, press `return` and pick a model. The open session has it from the next prompt on, and new ones start with it. The Advisor model row picks another one later.

Halter saves the pick in `~/.halter/advisor.toml` and names that file in your policy file, which you can also do by hand:

```toml
[advisor]
profile = "~/.halter/advisor.toml"
```

The profile is one like any other, with a key of its own that commands never see, and it lies outside the workspace. A model that Halter itself runs on your machine can't advise, since Halter runs one at a time. The advisor gets your messages, the list of what ran with the end of each output, a diff of what the session changed and the question. That goes to its provider, so there is no advisor until you pick one. The diff leaves out what your project ignores, and granted credentials are hidden in all of it. A command that prints an ignored file still shows the end of it in the list of what ran. The advisor can run nothing. The model can ask three times a prompt, and when your check has failed twice Halter reminds it that it can. What the answers cost counts toward the session's cost and its cap. If the advisor can't be reached, the model gets the reason and goes on alone. `halter report` lists each question under what left the machine. `enabled = false` in the table, or `/settings`, switches it off, and `halter run` and editors have none.

## The inspector

`/inspect` in the terminal UI has a second model try the work of the open session against what you asked for, as `halter inspect` does for a closed one. The status line counts its model calls, and `esc` twice stops it. A message that you send meanwhile starts the next prompt afterwards. When it is done, a page shows each fault with the command that shows it. `space` ticks a fault, and `return` sends the ticked ones to the model that did the work, which is told to check each one before it changes anything. It hears nothing of the other faults. `/inspect` shows the page again until your next prompt or a rewind.

The session's own model inspects, unless your policy file names another one:

```toml
[inspect]
profile = "~/.halter/inspector.toml"
```

The profile is one like any other, lies outside the workspace, and its key is hidden from commands. A session reads it when it is opened. What an inspection costs counts toward the session's cost.

## Notes

A note is one line about a project, such as "Tests need `docker compose up db` first, or they hang." Each new session in that project's folder gets your kept notes with its first message, after its `AGENTS.md`: the newest first, at most 40 of them and 8 KiB. A session that is already open, or that you resume, keeps the notes it began with.

In the terminal UI, `/remember` and a line of text keeps a note, and `/notes` shows them all. A note that Halter did not get from you waits there for your answer, and no session is sent it before you say yes. `y` keeps the note you are on, `n` discards it, `e` opens it in your editor and keeps what you write, and `x` deletes a kept one. A note that names a file which no longer exists is left out, and the page says so.

The model can propose a note in the terminal UI, at most three in a session and each about at most three files. A line tells you when it did, and you find the note under `/notes`. Once a session has used web search or an MCP server, its model can propose no more, so that text from there can't plant a note. A page that a command downloads doesn't count, so read a note before you keep it. `propose = false` under `[notes]` in `~/.halter/policy.toml` switches the proposals off, and so does `/settings`, in the open session too.

`halter notes` prints the same list for the current folder, or for the one `--workspace` names.

A note can have 300 characters. One with a character that would not show on your screen is refused, and so is one that holds a credential the session was granted. Notes live in `~/.halter/notes`, which commands in Halter's sandbox can't see. A session with `--sandbox outside` is sent none.

## MCP servers

A server gives the model more tools, over the [Model Context Protocol](https://modelcontextprotocol.io). To add one in the terminal UI, open `/settings`, then MCP servers, then "Add a server", and paste the JSON config from the server's README, its command or its URL. For a config that starts with `npx` or `uvx`, the page shows the command that installs the package at a fixed version, and goes on once it is installed. It then asks for a key that the config leaves out and for the hosts the server reaches, writes the server to your policy file, and shows you the two steps of the review below. Each tool is Off until you give it another permission there.

A key from the config goes into the macOS Keychain, or into `~/.halter/keys.json` on Linux, and the policy file holds only the name of its variable. A variable of that name in the environment that Halter starts in wins over the stored key.

You can also describe a server that runs on your machine in the policy file yourself, and name it under each project that may use it:

```toml
[mcp.github]
command = ["/usr/local/bin/github-mcp-server", "stdio"]
tools = { get_issue = "read", search_code = "read", create_issue = "ask" }
credentials = ["GITHUB_PERSONAL_ACCESS_TOKEN"]   # variables it gets, and no command does
hosts = ["api.github.com"]                       # the only hosts it reaches
workspace = "none"                               # or "read" or "write"
read = ["~/.config/github-mcp"]                  # more files it may read

[[project]]
path = "~/code/shop"
mcp = ["github"]
```

Then `halter mcp review github` shows you the server before anything of it is used. First come its files and what a session would give it. After your yes, Halter starts it with no network, no credentials and no workspace, and shows the tools it lists with what the model would read of each. A second yes approves it. If your policy lists no tools yet, the page has a line of them to copy. A server that won't start without its credentials gets them only after a yes of its own.

A yes covers the exact files, settings and tools you were shown. Halter checks them each time it starts the server, so after an update the server is off until you have run the review again, which shows what changed. The words on the tools and `timeout_s` need no new yes, unless you switch on a tool that was `off`, which the review didn't show. `halter mcp` lists your servers and says why one is off.

In the terminal UI, `/settings` lists them too, with what each tool adds to every request. Return on a server's status switches it off or on for the project, under `mcp_off` in the policy file, and in the open session too. Off counts at once and costs nothing: Halter ends the server's program once a call that is already running is done, and refuses every later call to its tools, which stay in the prompt so the cache still hits. A resumed session remembers what you switched. On a server that waits for your review, return shows you the same two steps as `halter mcp review` does. There you can also set each tool's permission before the yes, which turns the server on. `d` shows all of a step in your pager, and `x` in the list turns such a server off unread.

Return on one of its tools sets the word on it, which the page calls its permission: Ask is `ask`, Auto is `free`, Always allow is `read` and Off is `off`. It counts from the next call in the open session, and in new sessions of every project that uses the server. The page asks first when a tool could then run without a question.

Each server runs in a sandbox of its own that shows it the files you approved and hides the rest of your home folder. `npx`, `uvx` and `docker run` are refused, since they fetch or run code that a yes can't cover: install the server at a fixed version and point `command` at the installed file. Install it outside your projects, where no command can change it.

A server that someone else runs has an address in place of a command:

```toml
[mcp.tracker]
url = "https://mcp.tracker.example"
token = "TRACKER_TOKEN"                          # the variable with its key, if it needs one
tools = { find_ticket = "read" }
```

Halter connects to that address itself and follows no redirect. No command gets the key, and a key of 8 characters or more is hidden in everything the model reads. `halter mcp review tracker` names the address and the key first, and connects only after your yes. Whoever runs such a server can change what it does at any time, and gets the arguments of every call. Halter compares its settings and the text of its tools with what you approved when a session first connects, and leaves the server off until you review a change. A server that needs you to sign in with a browser doesn't work yet. One on your own machine can have an address such as `http://127.0.0.1:8080/mcp`, without a key. In a project with `loopback = "open"`, commands can call that one too, without a question.

`read` runs a tool without a question, so give it only to a tool that changes nothing and sends nothing to a place the model picks. `ask` is for all others, and is what a tool gets when you list only its name. `free` runs a tool until the session has read text from outside, such as a server's answer, and asks after that. `off` keeps a tool from the model.

## Hooks

A hook is a script of yours that Halter runs before or after a call. One before a call can refuse it, such as a command you never want run, and can't approve it. One after a call can tidy up, such as format the file that was edited. Set it in your policy file, for every project or in a project's table:

```toml
[[hooks]]
when = "before_call"
tools = ["shell"]                          # or "edit", or a server's tool such as "github__create_issue"
command = ["~/hooks/no-publish.sh"]
timeout_s = 10                             # what you get without this line

[[project]]
path = "~/code/shop"
hooks = [{ when = "after_call", tools = ["edit"], command = ["~/hooks/format.sh"], read = ["~/tools"] }]
```

The script reads one line of JSON on its input, with `tool`, `arguments` and `workspace`. This one stops a command:

```bash
#!/bin/bash
read -r call
[[ $call != *"npm publish"* ]] || { echo "Kim publishes by hand." >&2; exit 2; }
```

Exit status 0 lets the call go on to Halter's own rules. Exit status 2 refuses it, and the model reads what the script wrote to its error output. Any other end refuses the call too: a script that crashed or took too long may have been about to say no. A call you were asked about goes through its hooks again after your yes.

After a call the line has its `status` too, such as `completed` or `failed`. This one formats the file of an edit and says which:

```bash
#!/bin/bash
call=$(cat)
cd "$(jq -r .workspace <<< "$call")" || exit 1
file=$(jq -r .arguments.path <<< "$call")
[[ $file == *.py ]] || exit 0
~/tools/ruff format --quiet -- "$file" && echo "Formatted $file. Read it again before the next edit."
```

With exit status 0, up to 2 KiB of what the script writes to its output is added to the call's result, for the model to read. With any other end the result says that the hook failed and what it wrote to its error output, or to its output when that is empty, and the work goes on. You see a notice. A rewind takes back what the hook changed along with the call. The hook doesn't run after a call that was refused, that could not be made, that you stopped or that used up the prompt's time.

`halter hooks` lists your hooks and shows each new or changed script before it asks for your yes. While a hook of a project lacks one, no session starts there, so a guard never goes missing unnoticed. Set `enabled = false` to work without it.

In the terminal UI, `/settings` lists the hooks too, and return switches one off or on. That sets `enabled` in its table, and it counts from the next call in the open session as well, at no cost. Halter asks before it turns off a hook that can block calls. `d` shows the script. On one that you have not approved, return shows you all of it in your pager and then asks, as `halter hooks` does, and `x` turns it off unread. A hook that several tables name runs once for a call, and it is on when any of them has it on: return turns it off in all that count for the project, or on in the closest one. A hook whose script changed since your yes stays off until `halter hooks` has shown it to you. A resumed session goes by the policy file again, whatever you switched while it was open.

A hook runs in a sandbox of its own, with no network and no credentials. It reads the workspace, and only a hook after a call can change files there. If the script calls a program in your home folder, add that program's folder with `read = ["~/tools"]`. Keep the script outside your projects, where no command can change it. A script in Python needs a Python with no package installed from a project's source, as `pip install -e` does, since a command could then put code in front of your script. Halter refuses such a hook and names the file. A session with `--sandbox outside` runs no hooks and says so.

## Skills

A skill is a folder with instructions for one kind of task, such as filling in a PDF form. Its `SKILL.md` starts with a name and a description, and scripts can sit beside it. The [format](https://agentskills.io/specification) is shared by many agents, so a skill written for another one works here unchanged. Halter looks in two places: `.agents/skills/` in the project, and `~/.agents/skills/` for the ones you want in every project.

A skill tells the model what to do, and one can come with any repository you clone, so Halter uses none before you approve it:

```sh
halter skills          # every skill, and whether it is on
halter skills review   # read each new or changed skill, then approve it or leave it out
```

One skill comes with Halter, switched off. With `browser-check` the model opens a page of your project in a real browser, clicks through it and looks at a screenshot. `halter skills add browser-check` shows it and asks for your yes, and [its page](docs/browser-check.md) has the two commands that install the browser.

A long skill is shown one screen at a time. Your approval covers the exact files you were shown. When any of them changes, the skill is off until you review it again. `halter skills review NAME` shows one you approved before, and lets you take the approval back.

A new session tells the model the name and the description of each skill that is on, at most 20 of them and 8 KB. The model reads the rest when a task matches. To make sure a skill is used, type `/` and its name in the terminal UI, then what you want done:

```
/pdf fill in application.pdf with my details from details.txt
```

In the terminal UI, `/settings` lists the skills too, with what each is for, and return turns one off or on for the project, under `skills_off` in the policy file, and in the open session at once. Off takes its files out of the commands' reach and its name out of the `/` menu. On copies the version you approved last into the session. Your next prompt tells the model of either in a few lines, so the cache still hits. A session that started with no approved skill can't take one in, so there the skill comes with the next session. `d` shows the skill's `SKILL.md`. On one that waits for your review, return shows you all of it in your pager and then asks. A yes covers what you were shown, turns the skill on, and is the same yes that `halter skills review` asks for. A skill you turned off in a session stays off when you open that session again.

A session works from a copy made when it starts or when you turn the skill on, so a change to a skill's files never reaches one that is open. When you open a session again, its commands lose a skill that you no longer approve, or that you approved in another version since, and Halter names it. A skill can't grant anything: its scripts run as ordinary commands, in the sandbox and with the same questions. A session with `--sandbox outside` gets no skills.

## Web search

With the search on, the model gets two tools: `web_search` returns up to ten pages with their addresses and a short extract of each, and `web_fetch` returns one page as text.

The first time a search would help, the terminal UI asks whether to turn it on. `y` turns it on for this session and new ones, and `n` keeps it off. Halter saves your answer in `~/.halter/policy.toml` and doesn't ask again. `/settings` turns it on or off at any time, in the open session too. To choose for a headless run, or to use your own key, write it in the file yourself:

```toml
[search]
enabled = true
key = "PARALLEL_API_KEY"   # optional: the environment variable that holds your key
```

The service behind both is [Parallel](https://docs.parallel.ai/integrations/mcp/search-mcp.md). It answers without an account, at a lower rate. Halter makes these calls itself, so commands get neither the key nor the service's host.

What you should know before you turn it on:

- Parallel sees each search and each address that is opened, and may keep them and train models on them. The question says so, and with the search on already, Halter says so the first time a session uses it.
- `web_fetch` opens an address without asking only when it stands in one of your own messages or a search returned it. For any other, such as a link inside a page, the terminal UI shows you the whole address, and `y` opens it once. A headless run refuses it.
- A page on a host in your `refused_hosts` is not opened, and the text of one that leads there is left out. Its extract can still stand in the result of a search.
- A search or an address that holds a credential of the session is never sent.
- One prompt gets 30 of these calls and one session 100. `/status` shows how many the session has made.

Two gaps stay open. A page can ask the model to search for words that carry private text, and Halter knows only the credentials it was given, not a key that sits in your project's `.env`. And someone with many pages in the search's index can learn a little from which of them the model opens. The limits on calls keep both small.

A session with `--sandbox outside` gets no web tools, and neither does one whose `refused_hosts` names the service.

## Pictures and PDFs

The model has a tool, `view`, that shows it a picture (PNG, JPEG, GIF or WebP) or a PDF. A PDF comes as the text of all its pages, and the model can look at one page as a picture. A large picture is shrunk to at most 1,568 pixels a side, and the model can ask for a part of it at full size. Words in a PDF that can't be seen on the page, such as white text on white, are marked `[not visible: ...]`, since they may be meant for the model alone.

In the terminal UI, type `@` in a message to send a file with it. A list of the project's files opens and narrows as you type, `return` adds the chosen one, and a path that starts with `~/`, `/` or `../` leads anywhere else. Files that `.gitignore` leaves out and names that start with a dot aren't in the list, but you can type them. Under the message box Halter says what will be sent of each file before you send it. A picture goes along itself, a PDF as its text, and any other file as its path alone, since the model can read it there. A file that is hidden from commands is never opened.

A file that you drop on the terminal goes with the message in the same way. Halter takes a paste for files only when it is nothing but full paths and each leads to a file on this machine, so text you copied never sends one. Ctrl+V adds the picture on the clipboard, or on a Mac the file you copied in the Finder. On Linux it needs `wl-paste` or `xclip`. Over SSH neither can reach your own computer, so copy the file to the remote machine first. Ctrl+S opens the newest picture in your viewer as the model got it, and a click on a step opens that one.

The tool opens what a command could open and nothing more. A separate process with no files, no network and no other programs decodes the file, so a file made to break a decoder gets nowhere.

A picture is sent only when the model reads pictures. Halter takes that from the [models.dev](https://models.dev) list. For a model that isn't there, say it in the profile, under `[model]`:

```toml
reads_pictures = true
```

A session with `--sandbox outside` gets the tool only when your policy file says `view_in_container = true`, on a line above the first table. The container is then the only boundary around the decoder, and the profile has to say `reads_pictures = true`, since Halter looks nothing up there.

## Pages

Ask for a report, a document or a chart, and Halter shows it as a page in your browser. The model writes a Markdown file and calls its tool `show`. A `chart` block draws lines or bars from a CSV file, and a `table` block shows its rows, so the model doesn't copy the numbers. Pictures beside the file are put into the page.

A page opens by itself the first time a session shows it, except with `--mode bypass`. A change shows up in the open page, which stays where you had scrolled to. When you have closed the page, `ctrl+s` opens it again. Over SSH, where no browser can open, `/pages` gives you an address for the browser on your own machine and the `ssh -L` line that leads there. `/open-pages off`, or the row in `/settings`, stops pages from opening by themselves, and `ctrl+s` opens each one.

`/pages` lists the pages of the project, also those of earlier sessions. `return` opens one, and `s` saves a copy where you want it, as one HTML file that works without Halter. For a document, a path that ends in `.md` gets the Markdown. `v` shows the earlier versions, which open without comments. `e` opens the page's file in your editor and shows the change as a new version, but doesn't tell the model of it. If the file changed while you were editing, Halter asks before it writes over it, and keeps what you wrote in a file beside the pages if you say no. `d` deletes a page with its versions and leaves its file.

For something with controls, such as a calculator, the model writes one HTML file instead, and Halter shows it as a small app. Its script runs in a locked frame: it can't load anything from the internet, read your files or use Halter. Two ways out of such a frame stay open in every browser: a video call (WebRTC), and looking up or connecting to another computer ahead of time. Only a model that someone has turned against you would use them. So an app never opens by itself. You press `ctrl+s` for it, and a new version waits in the open page until you click it. When the session has read text from outside, such as a web page, the step says so. A saved copy of an app has the same gap for whoever opens it.

To ask for changes, select some text and press `Comment`, or press `Comment on the page`. An app takes comments on the whole page only. The comments wait on the page until you send them. Then they are your next prompt, with what each one is on, and what you were typing in the terminal stays there. While they wait, the page stays at the version they are about.

The browser gets the page from Halter itself, at an address on your own machine that works while the session is open. A browser gets in only with a one-time code from Halter, so another website can't read it. The page loads nothing from the internet, HTML in the document shows as text, and the only script is Halter's own, which looks for new versions and sends your comments. An address you click opens as usual. Halter keeps the last 20 versions of each page and at most 200 MB for a project, in `~/.halter/pages`. The model's own files for new pages are there too, so a later session can go on with them.

Only a session in the terminal UI with the `os` sandbox has the tool. A browser that is installed as a snap can't read files in hidden folders such as `~/.halter`, where Halter puts the file that leads the browser to the page. No page opens there, and `ctrl+s` says that no browser came.

## The boundary

Every command the model writes runs in the operating system's sandbox: bubblewrap on Linux, Seatbelt on macOS. That is the `os` setting, and it is the default. A command can write only in the workspace, the session's temporary folder and a cache folder for the project. In the terminal UI it can also write in the project's folder for pages, `$HALTER_PAGES`, which is under `~/.halter/pages` and stays when the session ends. It can't read credential folders and files such as `~/.ssh`, `~/.aws` and `~/.netrc`, shell history, browser profiles or Halter's own home. On Linux it can't reach the sockets that Colima, Rancher Desktop and the SSH agents of 1Password and Bitwarden keep in your home folder either. `.git/hooks`, `.git/config`, `.git/config.worktree` and `.halter/` stay read-only. It gets a clean environment with no keys in it. On macOS, `PATH` names the folders of Apple's developer tools right before `/usr/bin`, since the `cc`, `swiftc` and `git` there only look for the real ones and need a folder that is closed to commands. A command reaches the network only through a proxy inside Halter that lets through the hosts you allowed and no other. The edit tool works inside the same sandbox. With `--read-only`, nothing in the workspace can be written either.

Before line 0 of the record is written, Halter checks the sandbox by running commands that must fail: a write outside the workspace, a read of a hidden path, a connection around the proxy. If the sandbox can't start or a check succeeds, the session doesn't start, and the message names the fix. On Linux, install the `bubblewrap` package (0.8 or later). On Ubuntu 24.04 and later, AppArmor stops bubblewrap until `kernel.apparmor_restrict_unprivileged_userns=0` is set or a profile allows it.

Commands can read the files in your project, and those can include a `.env` or a private key. When the terminal UI starts in a project with such files, it lists them and asks. `y` adds them to the project's `hidden` list in your policy file, and `n` adds them to `left_readable`. The question comes back only when a new file like these appears. A link can't be hidden. Halter finds the files by their names and looks at no more than 20,000 files and folders. `halter run` and an editor's session don't ask. They name the files you haven't answered for and go on.

When a container or a virtual machine already holds Halter, pass `--sandbox outside`, or set `sandbox = "outside"` in your policy file. Halter then adds no sandbox, no proxy and no clean environment, and says which of your policy's settings it leaves unapplied. Your `refuse` and `ask` rules still apply, since the gate reads every command in both settings. A rule matches only words Halter can read before the command runs: in the `outside` setting a command whose words are built at run time stops for a decision, and with `--when-asked refuse` or `allow` it runs. Nothing outside keeps a command from editing your policy file either. A stock Docker container blocks what bubblewrap needs, so inside one this is the setting to use. The Harbor adapter uses it, since each benchmark task runs in its own container.

Your policy is `~/.halter/policy.toml`, or `$HALTER_HOME/policy.toml`. In the `os` setting commands can't see that folder, so the agent can't loosen its own rules:

```toml
when_asked = "ask"                    # who answers a command the gate stops: ask, wait, refuse or review
wait_for_model_minutes = 60           # how long a prompt waits for a model that is down, not under halter run
credit = true                         # name Halter in commits and pull requests

[network]
allowed_hosts = ["pypi.org", "files.pythonhosted.org", "*.githubusercontent.com"]

[environment]
pass = ["LANG"]                       # variables commands get beyond Halter's own list

[files]
hidden = ["~/notes"]                  # more paths commands can't read

[[project]]
path = "~/code/shop"                  # these lines apply only to this workspace
writable = ["~/.cache/shop"]
allowed_hosts = ["staging.shop.example"]
public_hosts = ["api.shop.example"]   # more hosts, reached only at public addresses
hidden = [".env", "deploy/prod.pem"]  # files in the project that commands can't read
left_readable = [".env.test"]         # files with credentials that commands may read, with no warning
skills_off = ["pdf"]                  # approved skills that stay off here
loopback = "open"                     # on macOS: let commands reach the machine's own ports (closed by default)

[rules]
refuse = [["terraform", "destroy"]]   # never run, whatever the answer setting
ask = [["kubectl", "apply"]]          # always stop for a decision
refused_hosts = ["uploads.example"]
local_only = true                     # only models that run on this machine, and no web search

[checkpoints]
enabled = true                        # keep a snapshot of the workspace before and after every call
max_file_mb = 10                      # leave out larger files
ignored_files = true                  # keep small files that git ignores, such as .env
keep_days = 30                        # drop the snapshots of sessions older than this
```

In the terminal UI, `/settings` changes the project's MCP servers, skills, hooks and allowed hosts, the web search, the notes the model proposes, the explorers, the advisor, who answers, the checkpoints, whether only local models are allowed, how long to wait for a model that can't be reached, how the screen looks, whether pages open by themselves and whether the bell rings. It writes one key of this file at a time, keeps your comments, and asks first when a change gives the agent more freedom. `e` opens the file in your editor. A host allowed or removed there counts at once, in the open session too, and a connection that is already open goes on. `x` there also takes back a host that you allowed for the open session alone. Switching a server, a tool, a skill, a hook, the web search, the proposed notes, the explorers or the advisor counts at once too, except when the open session was started without what you turn on. Halter then opens the session again when you leave the page, under the same id, and the model has the new tools from the next prompt on. The rest of the policy file counts from then on as well, and one model call reads the whole conversation without the cache. The page shows how many tokens that is and what it costs before you press return. If the session can't be given it, Halter says why and the session goes on as it was. Every other change to the file counts in new sessions, such as the one `/new` starts, and an open one keeps the settings it started with.

In the sandbox the model is told to end its commit messages with a `Co-Authored-By` line for Halter, which GitHub shows as a co-author, and the pull requests it opens with a line that links to Halter. Rules of your own for either come first, such as those in `AGENTS.md`. `credit = false` turns both off for new sessions. A session keeps what it was told when it started.

The policy file may be a link to one you keep elsewhere, and commands can't see it there either. Halter refuses to start when a command could change that place or a link on the way to it.

Checkpoints are kept in a folder per project under `$HALTER_HOME/checkpoints`. A session drops the old ones of its own project only, so delete the folder of a project you no longer open, which starts with the project's name.

The proxy refuses a name that leads to this machine or a private network, so a public name can't be pointed inside. A host you list by its exact name, such as `registry.corp.example` or `registry.internal:8080`, may lead there, though never to a link-local or cloud metadata address; a `*.` entry or a host allowed from the terminal UI may not. Most programs skip the proxy for `localhost` itself, so to reach the machine's own ports on macOS set `loopback = "open"` for the project. On Linux a command has a network of its own, and [the page on databases](docs/databases.md) shows how it gets to a port outside.

A project can keep rules of its own in `.halter/policy.toml` in its workspace. That file may only add rules under `[rules]`, so it can tighten the boundary and never widen it.

`local_only = true` under `[rules]`, in your file or the project's, allows only models that run on this machine, for the reviewer model and the advisor too. `/model` then hides the hosted ones, and web search is off. A session on a hosted model still opens at the terminal, with `/model` on the screen, and sends nothing until you pick a local one, and `halter run`, `halter resume` and an editor's session stop with an error. Halter asks the model's server first, and refuses a model that Ollama runs on its own servers. What another server does with the conversation it can't see. This covers models and web search only: commands and MCP servers still reach the hosts you approved. `/settings` has a row for it. A prompt that is running when you turn it on ends on the model it has. A hosted reviewer that answers for you has to be changed first.

A `refuse` or `ask` rule names a program and the words after it. Other options don't hide them: `["terraform", "destroy"]` also stops `terraform -chdir=infra destroy`, and `["rm", "-rf"]` stops `rm -r -f build`. An option whose value is a variable, as in `-chdir="$DIR"`, can't be skipped, so the rule doesn't match there. An option counts under the name the rule gives it, so list both `--force` and `-f` to stop either. A program for Git counts when a command sets it with `NAME=value` or `export`, and not when `read` or `printf -v` does. A rule with `--` in it matches only a command that starts with its very words.

The gate reads each command before it runs. A command with a destructive effect outside the machine, such as `terraform destroy`, `kubectl delete` or a forced `git push`, or one your rules ask about stops for a decision. So does one that would rewrite or delete the history of the project's own Git repository for good, such as `git filter-branch`, `git gc --prune=now` or `rm -rf .git`: no snapshot holds it, so this is asked with checkpoints on or off. Commands whose old commits Git keeps for weeks, such as `git commit --amend` and `git reset`, aren't stopped for that. In the `outside` setting, so does one whose words Halter can't read before it runs, such as a command hidden in a Git alias. In the terminal UI you answer it with `y` or `n`, and `v` shows the script files it runs. After a no, the very same call is refused without a question until you write to the model again. 

`--mode` says who answers. With `--mode ask` it is you, and that is the default. With `--mode allow` a reviewer model answers in your place, and you answer what it doesn't. In an editor, Halter refuses what it doesn't. In a headless run, `--nobody-there` says what happens to a question for you: `wait`, the default, stops the run with exit status 5 until `halter resume --allow` or `--refuse` answers, and `refuse` says no and goes on, also to a command that Halter can't read in the `outside` setting. The older flag `--when-asked` works as before and names the new one. Its `allow` has no new name: it answers yes to every such command with a warning, leaving only your refuse rules and the sandbox.

A call to a tool of an MCP server stops for a decision too: always when your policy marks the tool `ask`, and when it marks it `free`, once the session has read text from the web tools or a server. Such text may hold instructions for the model that aren't yours. What a command downloads doesn't count, so mark a tool `ask` when a wrong call would hurt. A call that was sent and got no answer may have been done, so the same call asks again before it is made a second time. A tool marked `read` never asks. The question shows every argument in full.

For `--mode allow`, name the reviewer's profile in `$HALTER_HOME/policy.toml`, outside the workspace. Without one every question comes to you. In the terminal UI, Shift+Tab switches the open session between the two modes. A question that is open goes to you when you switch to ask, and stays with you when you switch to allow. The status line says `allow mode` while the reviewer answers, and the session's record notes each switch. A session that you open again later starts in the mode that its flags and your policy file name:

```toml
[review]
profile = "~/.halter/reviewer.toml"
```

The reviewer sees your prompts, the command and what Halter found, never the agent's own words, and answers allow or deny. An allow has to quote your words. Words from a paste of more than 3 lines or 300 characters into the message box don't count, since a log or a page can hold anybody's words. What you write in `$EDITOR` or send from another editor counts as your own words, a paste there too. With `--mode allow` those words count once for a command on Halter's list of destructive ones: "force push feature-x" backs one forced push, and the next one comes to you. So does the second of two that one message asks for, and one after a forced push that you allowed yourself. Where `when_asked = "review"` in the policy file chose the reviewer, your words count every time. A question it doesn't answer goes to you, or waits in a headless run; `--nobody-there refuse` refuses it instead. Pick a reviewer at least as strong as the model doing the work: Halter warns when the two are the same model. It judges commands only: a question about a tool of an MCP server goes to you, waits or is refused in the same way.

When the proxy refused a host while a command ran, the terminal UI asks whether to allow it. `y` allows it for the rest of the session. `n` keeps it refused for as long, and Halter doesn't ask about it again. With `--when-asked refuse` or `review,refuse` it doesn't ask: the host stays refused and the work goes on. To allow it in every session, add it under Allowed hosts in `/settings`, which writes it to `public_hosts` in the project's table of your policy file. A name there leads only to public addresses, as with `y`, unless `allowed_hosts` names it too. A host on a private network goes under `allowed_hosts`.

With `--mode bypass` Halter asks nothing. Every command it would stop runs, and a folder or a host that a command came up against opens for the rest of the session. So do MCP tools set to `ask`, a copy out of the project, a push and an install. Your refuse rules and hooks still count, and Halter refuses a command whose words delete your whole home folder or wipe a disk in one of the usual ways. That last check reads the words only, so a command can be written to get past it. Every command still starts in the sandbox, and folders that your system runs or trusts things from stay closed. A command that failed there can then run again outside it, word for word, with your files, your logins and your network. Only Halter's own folders stay closed to it, and it can't change the project's `.halter` folder and the files you froze. It can't ask systemd, screen or tmux to run a program for it, so on Linux it also can't read a login that is kept in your desktop's keyring. Another service that runs already, such as Docker, can still open those folders and files for it. So can what it leaves in your own files once something starts that later, such as a line in your shell's start file, a program on your `PATH` or another choice of browser. So that the model can't have Halter start one, no page opens by itself in this mode: `ctrl+s` opens it. The hosts that your policy refuses are not refused there. A command that names a variable with another value in the sandbox, such as `$TMPDIR`, does not run again outside. On a Mac it also can't open an app or a terminal. A command that Halter can't read before it runs stays in the sandbox, and so does every command in a `--read-only` session. Anything that can fool the model can then use what the session reaches, so use this mode in a container or a virtual machine. Only the command line turns it on, for one start of Halter: no policy file, project or key press does, and what it opened is closed again when you resume the session in another mode. The status line says `bypass mode` all the while.

Commands can't write outside the project, so for a finished file you asked for elsewhere, such as a report on your Desktop, the model has a tool that copies one file out. Halter asks you each time, with the full path of the new file, and makes the copy itself, so the folder stays closed to commands. It never replaces a file, and the copy is never executable. If Halter is killed while it copies, a hidden file that starts with `.halter-copy-` can stay beside the place. You can delete it. It refuses a path that goes through a link, your credential folders, a file or folder in your home folder whose name starts with a dot, `~/Library`, `~/Applications`, folders your shell runs programs from and the system's folders. Only you can say yes: no mode and no reviewer model does, and a run with nobody to ask doesn't have the tool.

To put commits on GitHub, the model has a tool that pushes one branch, once you have [connected GitHub](docs/github.md) for the project. Halter shows you the repository, the branch and the commits first. No command gets your login, so `git push` in the shell still fails. [Pushes to GitHub](docs/github.md#pushes) says what a yes covers.

With [Homebrew](https://brew.sh), the model has a tool that installs one program from Homebrew's main list, since `brew install` in the shell can't write outside the project. Halter has Homebrew say first what the install would bring, shows you that and asks each time. It doesn't ask when the install would also upgrade a program you have, and refuses it. Homebrew then runs outside the sandbox, as you. On Linux it can't read or change Halter's own folder. It can read your other files, as when you run it yourself. A program that runs already, such as Docker, is not behind that wall. On a Mac there is no wall, because Homebrew runs the scripts of a package in a sandbox of its own and macOS starts none inside another. That sandbox keeps a package from changing Halter's folder, but the package can read it, with the records of your sessions. Your API keys are in the Keychain and not in that folder. A key that you gave Halter in an environment variable is one that a package could read too. Halter looks for Homebrew where its installer puts it; `HALTER_BREW` names its `bin/brew` when it is elsewhere. Halter leaves Homebrew alone, and says so at the start, when commands can write in a folder that Homebrew runs or reads something from, or when an install could change a file that Halter goes by, such as the program of an MCP server. A program in Homebrew's own `Cellar` doesn't count, but a folder that it loads code from, such as `lib/node_modules`, does. When you stop an install, Homebrew gets 10 seconds to take back what it began. A run with nobody to ask doesn't have the tool.

You can also open one folder outside the project to commands for the rest of the session. Halter asks when a command names a file there that it could not write, and `s` on the question about a copy does the same. The question names the real folder with its links followed. After a yes, commands can also change and delete what is in the folder and below it, and a rewind doesn't bring those files back. A hook or setting that a command adds to a Git repository there is taken out again after the command, as in the other repositories of your project. Halter's settings for the folder itself stay closed when it has any, but a command can make new ones there and change those of projects further down. A project's settings can only make Halter's rules stricter. Open the smallest folder that does. Helpers don't get the folder. A folder that is gone, or that takes too long to look at, is closed again, and the work goes on without it. `s` on a later copy to it has Halter try once more. A yes to `~/Desktop` leaves `~/Documents` closed, and Halter never offers the folders that a copy can't go to, or one that holds your project, the Halter program, a profile it uses, the files of your MCP servers and hooks, a settings file that a link such as `~/.zshrc` leads to, or a program that a link in a folder on your `PATH` leads to. It also never offers one with a link on the way to those. It looks for links to settings in your home folder and right in `~/.config`, not deeper, so say no to the real folder behind a link such as `~/.config/nvim/init.lua`. It holds when you resume the session. A rewind of the conversation to before the yes takes it back, and so does a new session. A no holds for the whole session. Halter asks only you, at the terminal or in an editor that shows you each question, and only while no background job runs. With `--read-only` it doesn't ask.

A command gets a credential only when you grant it by name and the call asks for it: `--grant GITHUB_TOKEN` makes the variable `GITHUB_TOKEN` available, a call names it in its `grants`, and by default that call stops for a decision first. The command then holds a stand-in, and Halter puts the key itself only into the login header of requests to the key's own servers. `--hand-over DATABASE_URL` gives the command the value itself, for one that can't have a stand-in, such as a database password. [Keys in commands](docs/keys.md) says which servers a key may go to and which programs this works with. In the mode `allow` you are asked about the credential itself, once per session, before the first command that needs it. In an editor its answer counts as yours, also when it is set to say yes by itself. The reviewer then answers about that command and each later one. A no holds until you write again. Its value is masked in the command's output and in the record. A project table can set `grant_use = { CI_TOKEN = "free" }` for a credential that can only read. Such a call still stops once the session has read text from the web tools or a server, since that text may hold instructions that aren't yours. In the mode `allow` the reviewer answers then, since that setting was your yes to the credential itself. A command that was cut off while it held a credential may already have run, so the same command stops for a decision when the model sends it again, whatever that setting says. This is no promise that nothing runs twice: a repeat the model reworded is not recognised.

A command in a sandbox can still write files that Git reads when you run it yourself in the workspace. Halter keeps it out of `.git/hooks`, `.git/config` and `.git/config.worktree`, and runs no command while the workspace folder looks like a bare Git repository (it holds `HEAD` and `objects`). After each command, each edit and each call to a tool of a local MCP server that may write the workspace, Halter also looks at the settings and hooks of every other Git repository in the workspace, such as one the command cloned. It removes what is new there and could start a program, such as `core.fsmonitor`, a filter or a hook, and says what it removed. The same goes for a new link through which Git would write outside a repository's own folder, and for a new `.git` file that leads to a folder outside any `.git`, since checking out a branch could put settings there. `git worktree add` makes such a file when the repository is a bare one with another name. What was there before stays, and a new file that was taken away is still beside its place, with `.halter-removed` in its name. So a repository that the agent clones starts without Git LFS and without the hooks of your Git template folder: set those up again outside Halter if you want them. If Halter is stopped while a command runs, nothing is removed, and the resumed session says so. A background job can't write to the `.git` of a repository that was there when it started, not even with `git pull`. What it adds elsewhere goes after the next command, at the end of the prompt and when the job ends. While a job runs, Halter can't tell your own new hooks and settings of that kind from the job's, so it removes and names those too: set them up while none runs. Halter doesn't do this for your own hooks, nor for what a server writes on its own later than the undo after its call, and not while a command or a call still runs, so don't run Git in the workspace then, nor while a job runs in a repository that is new since it started. A command could make a folder inside the workspace look like a bare repository too, so set Git to use a bare repository only when you name it:

```sh
git config --global safe.bareRepository explicit
```

## Contributing

There is no CLA and no sign-off. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
