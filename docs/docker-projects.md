# Projects that use Docker

Commands shouldn't use Docker. Whoever can talk to it can start a container with your whole disk in it, which would undo everything else the sandbox does. Halter keeps `~/.docker` and the usual place of Docker's socket out of reach, on Linux also the sockets of Colima and Rancher Desktop, and `docker ps` in a session says that it can't connect. Don't open the socket with `writable` in the policy file.

On Linux, another setup can keep the socket elsewhere in your home folder, where commands could find it. `docker context ls` shows where it is. Hide its folder:

```toml
# ~/.halter/policy.toml
[files]
hidden = ["~/.lima"]
```

You run the containers, and the model works with what is in them.

## Services that the tests need

Start them in your own terminal:

```sh
docker compose up -d --wait
```

Then let commands reach them, as [the page on databases](databases.md) shows. The model can still read and change `compose.yaml` and your Dockerfiles. After such a change, run `docker compose up` again yourself.

Read what changed in those files before you do. Compose runs outside Halter's sandbox, and a line such as `/:/host` under `volumes` gives a container your disk.

Tell the model how it is set up, so that it doesn't try to start anything. Type this in Halter:

```text
/remember The database runs already. Ask me when compose.yaml has to be applied.
```

## Tests that run in a container

When the tests need the container itself, run Halter in it. [The page on dev containers](dev-containers.md) has both ways to do that.
