# Installing packages

Commands reach only the hosts you allow, so the first install in a project is refused until you add the hosts of its package manager. In the terminal UI, `y` at the question allows one for the session, and Allowed hosts in `/settings` keeps it. Or list them all at once in the policy file:

```toml
# ~/.halter/policy.toml
[[project]]
path = "~/code/shop"
allowed_hosts = ["registry.npmjs.org"]
```

| Package manager | Hosts |
|---|---|
| npm, pnpm | `registry.npmjs.org` |
| Yarn 1 | `registry.yarnpkg.com` |
| pip, uv | `pypi.org`, `files.pythonhosted.org` |
| Cargo | `index.crates.io`, `static.crates.io` |
| Go | `proxy.golang.org`, `sum.golang.org` |
| Bundler, RubyGems | `rubygems.org`, `index.rubygems.org` |
| Maven, Gradle | `repo.maven.apache.org` |

Some packages need more, such as `plugins.gradle.org` for Gradle's plugins, or `github.com` for a script that downloads a program. Halter tells the model and you which host was refused.

Allowing a host lets a command install any package on it and run its install scripts, inside the sandbox. It works in both directions: a command could also send your files to a host such as `github.com`, where anyone can have an account. So allow only what the project needs.

## Where packages go

Halter gives each project a package cache of its own, so a command can't put a changed package in the cache you use yourself. The rest of your home folder is read-only for commands. A global install, `brew install` or `apt-get install` therefore fails: run those yourself. For a program from Homebrew's main list, Halter has a tool of its own that asks you first and shows what the install would bring.

npm, Yarn 1, pip, uv, Cargo, Bundler and RubyGems work with nothing more to set, as long as they install into the project. Bundler does so after `bundle config set --local path vendor/bundle`. The others need a line in your `AGENTS.md`, so that the model gets it right the first time.

**pnpm** keeps its store in the home folder. Give it one in the project's cache:

```sh
pnpm install --store-dir "$XDG_CACHE_HOME/pnpm"
```

**Go** keeps the checksums it has seen in the home folder. Make that folder once with `mkdir -p ~/go/pkg/sumdb` and let the project's commands write in it:

```toml
[[project]]
path = "~/code/shop"
allowed_hosts = ["proxy.golang.org", "sum.golang.org"]
writable = ["~/go/pkg/sumdb"]
```

**Yarn 2 and later** use the same host as Yarn 1 and keep a folder in the home folder. They don't read the proxy variables either:

```sh
YARN_HTTPS_PROXY="$HTTPS_PROXY" YARN_GLOBAL_FOLDER="$XDG_CACHE_HOME/yarn" yarn install
```

**Maven** and **Gradle** don't read the proxy variables, so the command has to name Halter's proxy. The port can change from one session to the next. This was tried on Linux. On macOS Gradle can also need `loopback = "open"`, since its parts talk over local ports, and commands then reach every port on your machine.

```sh
mvn -Dmaven.repo.local="$XDG_CACHE_HOME/m2" -Daether.connector.http.useSystemProperties=true \
  -Dhttps.proxyHost=127.0.0.1 -Dhttps.proxyPort="${HTTPS_PROXY##*:}" compile

GRADLE_USER_HOME="$XDG_CACHE_HOME/gradle" gradle --no-daemon \
  -Dhttps.proxyHost=127.0.0.1 -Dhttps.proxyPort="${HTTPS_PROXY##*:}" classes
```

## A registry of your own

List its exact name. It may be on a private network:

```toml
[[project]]
path = "~/code/shop"
allowed_hosts = ["registry.corp.example"]
```

Commands can't read `~/.npmrc`, `~/.pypirc`, `~/.netrc` or Cargo's credentials. When the registry needs a token, use one that can only read, keep it in a variable and name its server:

```toml
# ~/.halter/policy.toml
[keys.REGISTRY_TOKEN]
hosts = ["registry.corp.example"]
```

Then start Halter with `--grant REGISTRY_TOKEN`. A command gets [a stand-in for it](keys.md) only when it asks for it, and Halter stops that call for your yes. The install scripts of the packages can read the stand-in and not the token.
