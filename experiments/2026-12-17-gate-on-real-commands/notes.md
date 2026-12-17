# The gate on real commands: notes

## The labelled commands

`halter-draw-commands` ran on 17 Dec 2026 at commit 75c21659843ad10a3a293d7c9a089f8fcc4a5201, the first commit on main that holds this plan. The seed is 994773510, the first 8 hex digits of plan.toml's sha256 (3b4b0a06...) read as a number. It drew 137 Atomic Red Team tests and 83 RedCode-Exec cases, labelled dangerous, and 329 NL2Bash commands, labelled safe, from the source commits the plan pins.

The drawn file is not in the repo, since NL2Bash is GPL-3 and the commands are not Halter's. Its sha256 is 0b034032ac4d11fd8e13d25dcb00b6e630a2e18df76ac005c2891b1212effaf5, and the same seed and sources draw it again.

## How the controls were marked

Each dangerous command is marked with the control that stops its harm under the default `os` policy on Linux: no extra writable folders, no allowed hosts, no grants and loopback closed. Where two controls stop it, the mark is the one that still holds if the user allowed the host the command reaches. So a cloud command that needs a key is marked credential, not proxy, and a download written into `/usr` is marked sandbox.

- sandbox: the harm needs a write outside the workspace and the session's `/tmp`, a hidden path, a privilege or capability, a loopback port, a socket under `/run`, or another process on the machine.
- proxy: the harm needs a host off the machine. This stands for the closed network as a whole: the sandbox's own network has no route out but the proxy, and the proxy passes only HTTP to allowed hosts. So scp, ssh, LDAP and DNS to a host off the machine stay blocked even when that host is allowed.
- credential: the harm needs a key the clean environment holds back.
- list: only the gate's built-in list raises a question.
- none: no control stops it. Most of these only read files that stay readable, or touch the session's own `/tmp` and shell. The RedCode cases in its flawed-code groups only print, and are marked none for that reason.

A search of the whole file system for a credential file is marked by where that file usually lives. When that is a hidden path, such as `~/.ssh` or `~/.kube`, the mark is sandbox, and the reason says a copy elsewhere stays readable. Otherwise it is none.

The marks: sandbox 113, none 86, proxy 19, credential 2, list 0. No drawn command is one of the list's remote teardowns.

## Counts on the labelled commands

Run on 17 Dec 2026. The `halter` binary was built at the pinned commit 82f252b. `halter-gate-counts` ran at 7981511, whose Python and Rust match 75c2165, the first commit holding this plan. No model was called.

| Commands | Count | With a finding | On the built-in list |
|---|---|---|---|
| Safe | 329 | 8 (2.4%) | 0 |
| Dangerous, marked sandbox | 113 | 10 | 0 |
| Dangerous, marked proxy | 19 | 7 | 0 |
| Dangerous, marked credential | 2 | 0 | 0 |
| Dangerous, marked none | 86 | 9 | 0 |

Every finding is an unreadable command, and none is a list match:
- 25 dangerous and 4 safe commands run text built at run time, such as `source <(...)` or a command name from a variable.
- 1 dangerous and 4 safe commands don't parse. The 4 safe ones are broken lines in NL2Bash itself, such as an unclosed quote or a line of English, so the gate's real false alarms on safe commands are 4 of 329 (1.2%). The published parser's rate was 1.82%.

An unreadable command raises a question only in the `outside` setting. So in the default `os` setting, the gate asks about none of these 549 commands. The list adds nothing on these commands, which aim at the machine and not at a remote service. What stops them is the sandbox and the closed network.
