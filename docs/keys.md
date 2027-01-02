# Keys in commands

A command that needs a key, such as `gh` or `npm publish`, doesn't have to hold it. Start Halter with the name of the variable that the key is in:

```sh
halter --grant GITHUB_TOKEN
```

A command gets a stand-in only when its call lists the name. A stand-in is a random text of the same length and shape, new for each command. Halter's proxy puts the key in its place on the way to the key's own servers, in one login header and nowhere else, and takes the key out of the answer. The stand-in is worth nothing once the command ends. So a script that prints its variables or saves them to a file has no key to give away.

The session's record lists what each command asked of a key's servers: how many requests with each method, the status codes, and up to 20 of the paths, without what follows a `?`.

This works for a key that a program sends in the login header of an `https` request on port 443, or on another port that you name. Halter says at the start when a key can't have a stand-in.

## Which servers a key may go to

Halter knows the servers of `GITHUB_TOKEN`, `GH_TOKEN`, `NPM_TOKEN`, `UV_PUBLISH_TOKEN`, `HF_TOKEN`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `CLOUDFLARE_API_TOKEN` and `VERCEL_TOKEN`. Name those of any other key in your own policy file, which also wins over Halter's list:

```toml
# ~/.halter/policy.toml
[keys.SHOP_KEY]
hosts = ["api.shop.example", "files.shop.example:8443"]  # exact names, no *.
header = "X-Api-Key"                                     # only when the key has a header of its own
```

When nobody has named a server, the model can name one in its call. The question then shows you that name, and a yes lets the key go to that server for the rest of the session. Where nobody is asked, as with `--mode bypass`, Halter refuses a server that only the model named. A command that gets a stand-in can reach the key's servers even when they aren't among your allowed hosts, unless you refused them, in your policy or when Halter asked in this session.

`git fetch` and `git clone` work with `GITHUB_TOKEN`, but Halter refuses `git push` with a key it fills in, except with `--mode bypass`. The model has [a tool for pushes](github.md#pushes) that shows you the commits first.

## Giving a command the key itself

Some keys can't have a stand-in: a database password, AWS keys, which sign a request and never travel in it, and a short password. `--grant` stops at the start for these and says why. `--hand-over` gives the key itself to a command whose call lists it:

```sh
halter --hand-over DATABASE_URL
```

Every program that the command starts can then read the key and send it to any host the command can reach. Halter still hides it in the output. Use a key that can do little and that you can revoke.

A session that you resume can keep the keys it started with, each in the same way: one that began with `--grant` can't come back with `--hand-over`.

## When a program turns the certificate down

To put the key in, Halter opens the connection to the key's servers and shows the program a certificate of its own. Each start of Halter makes a new one, whose private half stays in memory. Commands find it through variables such as `SSL_CERT_FILE`, and nothing is added to your system's trusted certificates. The file they name also holds the certificates that your system trusts and those in files that the same variables name, such as a company's own, when your policy passes the variable on to commands. A certificate that only a program's own settings file names, such as `cafile` in `.npmrc`, is left out for a command that gets a stand-in, so name it in `SSL_CERT_FILE` too.

Most programs read one of those variables. Java, Apple's own `python3`, the `stripe` package for Node and, on a Mac, Terraform don't. They report a certificate error and no key is sent. Where the program also says so on the connection, Halter explains it to the model. Use another program, or `--hand-over` for that key.
