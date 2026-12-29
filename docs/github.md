# GitHub issues and pull requests

Halter can give the model GitHub's own MCP server, which reads issues and pull requests, comments, creates issues and opens pull requests. You sign in once with a short code. There is no token to make and nothing else to install.

## Set it up

1. In a session, type `/settings` and choose **MCP servers**, **Add a server**, **GitHub**.
2. Halter shows a code and opens `https://github.com/login/device`. Enter the code there. Over SSH no browser opens: copy the address with `l` and the code with `c`, and use any browser.
3. Choose the repositories the app may reach on GitHub, then choose **Check repository access**. An organization's owner may have to approve the app.
4. Halter shows the account and what each tool may do. **Enable for this project** turns GitHub on in this project alone.

Issues and pull requests are read without a question. Each comment, new issue and new pull request asks first. Choose a tool on the page **MCP servers**, **github** to change that. A new word on a tool holds in every project.

What GitHub returns goes to your model, and the arguments of each call go to GitHub. GitHub decides which repositories the account and the app reach, so a project can reach more than its own repository.

## The sign-in

- It is stored where your API keys are: the Keychain on macOS, a file that only you can read on Linux. No command of a session can read it.
- It is one sign-in for all projects. Another project uses it once you enable GitHub there.
- Halter renews it when it runs out, which is every 8 hours. GitHub drops one that nobody used for 6 months.
- A small file `github-sign-in` in Halter's home folder says which sign-in is stored, so macOS asks for the Keychain less often. It holds no secret.
- When GitHub no longer takes it, choose **Sign in again** on the page of the server. The same row changes the account, which all projects then use.
- **Forget GitHub sign-in** deletes it from your machine. To take the app's access away too, remove it at `https://github.com/settings/installations`.

A `policy.toml` with GitHub in it has a line `github_connection`, which only this page writes. A Halter from before this feature doesn't know the line and stops with "unknown field".

## An app of your own

Halter signs in through its own GitHub App, [Halter Harness](https://github.com/apps/halter-harness). To use another, register a GitHub App with read and write access to issues and pull requests, and turn on the device flow and expiring user tokens. Then build Halter with the app's public client ID and the name in the app's address. Neither is a secret, and a build needs both.

```sh
HALTER_GITHUB_CLIENT_ID=<client ID> HALTER_GITHUB_APP_SLUG=<name> cargo build --release
```
