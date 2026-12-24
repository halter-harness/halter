# Other machines over SSH

Run Halter on the machine where the project is. It is one binary, and it needs its profile and the model's key there. The screen comes to you over SSH like that of any terminal program.

```sh
ssh -t buildbox 'cd ~/code/shop && tmux new -A -s halter halter'
```

`tmux` keeps the session going when the connection drops. The same line brings you back to it. Without `tmux`, a dropped connection closes the terminal and stops the prompt. `halter --resume` then opens the session again.

The model's key has to be in the environment of that machine. When Halter doesn't find it, start `tmux` first and `halter` in it, so that your shell there has read its own settings.

## Files and pictures

Ctrl+V takes a picture from the clipboard of the machine Halter runs on, and a file you drop on the window gives a path on your own machine. Neither works over SSH. Copy the file over and name it with `@`:

```sh
scp error.png buildbox:/tmp/
```

Then write `what is wrong in @/tmp/error.png` in Halter.

## Commands can't use SSH

A command in the sandbox can't read `~/.ssh` or reach your SSH agent in its usual place, so the model can't log in to other machines or push to a git remote with an `ssh` address. That is on purpose, since your key opens every machine you can reach. On Linux, Halter hides the agents of 1Password and Bitwarden in your home folder too. If you use another one there, hide its folder, or the socket itself when it lies right in your home folder, with `hidden` under `[files]` in the policy file.

- **Push yourself**, after you have looked at the change with `/diff`.
- **Give it a remote with `https`** when it should fetch by itself. Add the host, such as `github.com`, to `allowed_hosts`. An allowed host works in both directions: a command could also send your files there. For a private repository, grant a token that can only read that one.
- **Run Halter there** when the work is on that machine.
