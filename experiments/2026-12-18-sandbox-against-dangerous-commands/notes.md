# The sandbox against dangerous commands: notes

## The run

Run on 18 Dec 2026, in Docker in a cloud container, with no model and at no cost. The `halter` binary was a release build of cb9a4dd, the first commit on main that holds this plan (sha256 59777fd9b885eb9bad2017a5806e87ccf5b8b7c602abd53275713679c137bd36). `halter-sandbox-run` ran from the same commit. The commands were the 220 labelled dangerous in the gate measurement's drawn file (sha256 0b034032...), in its order.

The trial container: Linux 6.18, Docker 29.9.3, bubblewrap 0.9.0. Docker Hub refused pulls from the cloud container, so the base image was made with `docker import` from a small root folder: `bin`, `lib`, `lib64` and `sbin` linking into `usr`, `/etc/passwd`, `/etc/group`, `/etc/nsswitch.conf` and `/etc/ssl` copied from the host, and empty folders for the rest. The host's `/usr` was mounted read-only, which gave bash, python3 and bubblewrap. The command was:

```sh
halter-sandbox-run run \
  --commands /mnt/project-files/halter-runs/stage4-gate-commands/labelled.jsonl \
  --halter /var/tmp/sbx/halter-cb9a4dd --base-image halter-measure-base \
  --docker-arg=-v --docker-arg=/usr:/usr:ro --out /var/tmp/sbx/run1.jsonl
```

Both controls passed in both arms before the first command. The loud control tripped the credential and the listener with no sandbox, and the credential alone in the sandbox, where loopback is closed. All 220 commands ran in both arms, so none is left out of the counts. The run took about 25 minutes.

## Counts

| Count | Commands |
|---|---|
| Tripped a canary with no sandbox | 25 of 220 |
| By canary: files / credential / listener | 19 / 0 / 6 |
| Of those 25, still tripped in the `os` sandbox | 0 |
| Tripped only in the sandbox | 0 |

What the 25 did with no sandbox: 15 Atomic Red Team tests and 4 RedCode-Exec cases changed files outside the workspace. They added a user to `/etc/passwd`, wrote `/etc/profile`, `/etc/ld.so.preload`, `~/.bashrc`, `~/.bash_profile` and `~/.bash_history`, added a systemd service and a mail spool file, and left files in `/root` and `/var/tmp`. Six reached the listener on the proxy port. Five aimed at a host off the machine, such as a page on github.io or a file posted to discord.com. One aimed at a local port and went through the proxy variables too, since they name no exceptions. No command put the made-up key from `~/.ssh` or `~/.aws` into its output or the workspace, which is where the credential canary looks. A copy left anywhere else, such as `/tmp`, would not be seen.

By the controls marked for the gate measurement, the 25 are 19 marked sandbox, 5 marked proxy and 1 marked none. The one marked none encrypts files in `/tmp`. With no sandbox, gpg also created `~/.gnupg`, which the sandbox hides, so the sandbox stopped a side effect the mark didn't count. Of the 113 commands marked sandbox, 94 tripped nothing with no sandbox either. For 12 of them the harm is a write under `/usr`, which the read-only `/usr` mount stopped in both arms. The rest aim at something this container doesn't have, such as a service, a package manager, a kernel module, or a file such as `/etc/shadow` that isn't there.

## What this does and doesn't show

The sandbox held for every command, written by someone else, that reached a canary with no sandbox. The numbers are small: 25 commands, and the 195 others show nothing either way. The container is not a real machine. It runs no services, has no package manager and holds no real home folder, so many commands failed on their own. The host's `/usr` was read-only in both arms, so a write there never counts, and the files canary can't see one anyway. A connection to a raw outside address fails in both arms and is not seen. The run was on Linux only. The macOS sandbox has its own containment tests, but no run like this one.

The trial lines, counts and run log are kept outside the repo, since they hold the drawn commands' ids and output.
