# Dev containers

Halter runs in a dev container like any other command. The image needs three things: a build of `halter` for Linux, `git`, and the `ca-certificates` package, which slim images leave out.

A stock container doesn't allow what Halter's sandbox on Linux is made of. Halter says so and doesn't start. You have two choices.

## Keep Halter's sandbox

Install `bubblewrap` 0.8 or later in the image, and lift the three limits of Docker that stop it:

```json
{
  "build": { "dockerfile": "Dockerfile" },
  "remoteUser": "vscode",
  "runArgs": [
    "--security-opt=seccomp=unconfined",
    "--security-opt=apparmor=unconfined",
    "--security-opt=systempaths=unconfined"
  ],
  "mounts": ["source=halter-home,target=/home/vscode/.halter,type=volume"],
  "remoteEnv": { "DEEPSEEK_API_KEY": "${localEnv:DEEPSEEK_API_KEY}" }
}
```

The volume keeps your profile, policy and sessions when the container is built again. Make its folder in the Dockerfile, or it belongs to root:

```dockerfile
RUN mkdir -p /home/vscode/.halter && chown vscode /home/vscode/.halter
```

The model's commands then have the same limits as on your own machine: the hosts you allow, no keys and no credential folders. Everything else in the container is held less well than before. With these three options, a program that runs as root in the container can take over the machine under it. So don't work as root in it, and use an image and extensions you trust.

## Let the container be the boundary

```sh
halter --sandbox outside
```

This needs no change to the container. Halter then adds no sandbox, no proxy and no clean environment. A command can read everything in the container, the model's key included, and reach every host the container reaches. Four things can lead out of it:

- **Your project's folder**, which is usually your own machine's. A command can change `.git/hooks`, `.git/config`, `.git/config.worktree`, `.devcontainer/` and `.devcontainer.json`, and those can run programs on your machine when you use Git there or build the container again. Look at them first.
- **Your SSH agent.** VS Code passes it into the container, and then a command can log in wherever you can.
- **Your Git sign-in.** VS Code also lets Git in the container use the sign-ins stored on your machine, so a command can ask Git for your GitHub token. A container started with `devcontainer up`, as below, gets neither this nor the agent.
- **Docker's socket.** Never mount it in such a container.

## In both cases

`devcontainer.json` can run a program on your machine, with `initializeCommand`. Keep commands from changing it when Halter's sandbox is on:

```toml
# ~/.halter/policy.toml
[rules]
frozen = [".devcontainer", ".devcontainer.json"]
```

Open the container in your editor and run `halter` in its terminal, or do both from outside:

```sh
devcontainer up --workspace-folder .
devcontainer exec --workspace-folder . halter
```
