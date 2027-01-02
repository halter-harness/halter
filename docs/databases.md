# Working with a database

Use a database with made-up data. A command can change or delete whatever it can connect to. Halter asks before a plain command that wipes a database on another machine, such as `dropdb -h db.corp.example app`. It doesn't ask for one on your own machine.

A database server is also a way out of the sandbox. A superuser of PostgreSQL can make the server run any program, and that program has the server's rights, not the sandbox's. So give commands a server that is shut in itself, as below, or a role that is no superuser and a password that commands don't have for the one that is.

## Start one inside the command, on Linux

A command can start a database, use it and stop it. The server is then in the sandbox too, and nothing else on the machine sees it. SQLite needs only its file, and works on macOS as well. For PostgreSQL:

```sh
export PGDATA="$(mktemp -d)"
initdb -A trust -U shop > /dev/null
pg_ctl -w -l "$PGDATA/log" -o "-k '$PGDATA'" start
psql -h localhost -U shop -c "select 1" postgres
pg_ctl stop
```

Put it in a script of the project, and tell the model about the script in `AGENTS.md`. PostgreSQL refuses to run as root.

## Reach one that runs on your machine, on Linux

Each command has a network of its own on Linux. Your machine's `localhost` isn't the command's, and `loopback` in the policy file changes nothing. There are two ways in.

**A socket in the project.** This is the better one. The database puts its Unix socket in a folder of the project, and needs no network at all. For PostgreSQL in Docker Compose:

```yaml
services:
  db:
    image: postgres:17-alpine
    network_mode: none
    environment: { POSTGRES_PASSWORD: example }
    volumes: ["./.db:/var/run/postgresql"]
```

Before the first start, make the folder with `mkdir .db`, add it to `.gitignore`, and freeze it:

```toml
# ~/.halter/policy.toml
[rules]
frozen = [".db"]
```

Without that, a command could put a link to your home folder in its place. The next start would then give your home folder to the server, and commands can make the server read and write files. A frozen folder can't be replaced, and commands can still connect through it, with the folder in place of a host:

```sh
psql -h "$PWD/.db" -U postgres -c "select 1"
```

Leave `network_mode: none` in. Without it, a command could reach the internet through the server, past the hosts you allowed.

**A port through Halter's proxy.** Allow exactly that port:

```toml
# ~/.halter/policy.toml
[[project]]
path = "~/code/shop"
allowed_hosts = ["localhost:5432"]
```

Database clients don't use a web proxy, so the command brings the port inside with `socat` first. After these lines the database is at `localhost:5432` for the rest of the command:

```sh
socat TCP-LISTEN:5432,bind=127.0.0.1,fork,reuseaddr \
  PROXY:127.0.0.1:localhost:5432,proxyport="${HTTP_PROXY##*:}" &
until pg_isready -q -h localhost; do sleep 0.2; done
```

`curl` can use the proxy itself, so a web service on an allowed port needs no `socat`: `curl --noproxy "" http://localhost:8080/`.

## Reach one that runs on your machine, on macOS

```toml
[[project]]
path = "~/code/shop"
loopback = "open"
```

Commands then reach every port on your machine, and not only the database. A PostgreSQL that Homebrew installed usually takes you as its superuser without a password, so a command could use it to read your `~/.ssh`. Keep such a server stopped while the port is open, or set a password. Start a new session after the change, with `/new`.

## Reach one on another machine

On Linux, allow its exact name and port, such as `db.corp.example:5432`, and use the `socat` lines with that name in place of the first `localhost`. The server then looks like one on your machine, so Halter no longer asks before a command that wipes it. Give commands a role that can only read. They can't read `~/.pgpass`, so keep the password in a variable and start Halter with `--hand-over` and its name. A database password can't have [a stand-in](keys.md).
