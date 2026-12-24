# Open models on your machine

Halter can download an open model from Hugging Face and run it itself, so nothing of your project leaves your machine and a call costs nothing. This works on a Mac with Apple silicon and on Linux with an x86-64 processor, where a graphics card is used through Vulkan. Elsewhere, or when you already run Ollama or LM Studio, use [a model server](../README.md#changing-the-model).

## Get one

Type `/model` and pick `Download an open model`.

The first page lists models that were tested with Halter and says whether each one fits your memory. `/` searches Hugging Face, or takes a link that you paste. Only files in the GGUF format are offered, since those hold numbers and settings and no program.

The next page shows what you would get before anything is downloaded: who made and uploaded it, its size, the memory it takes, its context window and its licence. Return starts the download, and you can go on working meanwhile. It leaves 10 GB of your disk free. One that was stopped goes on where it was, from the same page. When a model asks you to accept terms, accept them on its page and add a Hugging Face key, which goes to huggingface.co alone.

The same without the terminal UI:

```sh
halter models                      # the models that are ready
halter models get owner/name       # shows the same page and asks before it downloads
halter models get ~/model.gguf     # adds a file you already have, which stays where it is
halter models use example-coder    # new sessions start with it
halter models remove NAME          # deletes a download, and only forgets a file of your own
```

`--yes` skips the question only for a maker or an uploader that Halter knows. Halter keeps its downloads in `~/.halter/models`.

## What Halter checks

- **The whole file** has the SHA-256 checksum that its page gave when you said yes. A file that changed since is not used.
- **Its header** is read before the download. A file with bytes after the model's data, or with sizes that can't be, is refused.
- **Its chat template** is the text that a model file puts around each message, so a changed one could give the model orders in your name. Halter uses the template of a file that a known uploader made from a known maker's model, or the maker's own when the page names their model. For any other, you read it first.
- **Whether it can call tools**, with a short test after the download that also measures its speed. A model that can't is no use to Halter, and is not started.

A name on Hugging Face proves nothing: `Made by` says what the uploader claims. No check can tell what a model learned, so the sandbox and Halter's questions hold for an open model as for any other.

## While it runs

llama.cpp runs the model. Halter downloads one exact build of it from the project's releases, checks it, and runs it in a sandbox of its own: it can read the model and nothing of yours, and it has no network. It starts with your first prompt, which takes a while for a large model, and it ends with the session. One session at a time can run such a model.

A model takes about as much memory as its file, and more for a long conversation. When it only just fits, close large programs first. The page says `looks too big` when it probably won't.

A Mac stays awake while a prompt or a download runs, unless you close the lid. The screen can go dark.

To make sure that no session uses a hosted model, set `local_only = true` under `[rules]` in `~/.halter/policy.toml`, or switch it on in `/settings`.
