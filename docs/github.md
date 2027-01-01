# GitHub issues, pull requests and pushes

Halter can give the model GitHub's own MCP server, which reads issues and pull requests, comments, creates issues and opens pull requests. You sign in once with a short code. There is no token to make and nothing else to install.

## Set it up

1. In a session, type `/settings` and choose **MCP servers**, **Add a server**, **GitHub**.
2. Halter shows a code and opens `https://github.com/login/device`. Enter the code there. Over SSH no browser opens: copy the address with `l` and the code with `c`, and use any browser.
3. Choose the repositories the app may reach on GitHub, then choose **Check repository access**. An organization's owner may have to approve the app.
4. Halter shows the account and what each tool may do. **Enable for this project** turns GitHub on in this project alone.

Issues and pull requests are read without a question. Each comment, new issue and new pull request asks first. Choose a tool on the page **MCP servers**, **github** to change that. A new word on a tool holds in every project.

What GitHub returns goes to your model, and the arguments of each call go to GitHub. GitHub decides which repositories the account and the app reach, so a project can reach more than its own repository.

## Pushes

With GitHub on in a project, the model can also push a branch. Only you can say yes to that: no mode and no reviewer model does, and a run with nobody to ask doesn't have the tool.

Halter's app needs one more permission for this, **Contents: Read and write**, and **Workflows: Read and write** too for a push that changes a file in `.github/workflows`. GitHub asks you to accept them once the app wants them: open `https://github.com/settings/installations`, choose the app and accept. Until then a push fails and says so, and issues and pull requests work as before.

The question names the repository, the branch and the new commits. After a yes, later pushes to the same repository in this session go through without a question. These ask each time:

- a push to the project's main branch, or to one named `main` or `master`
- a forced push that takes commits off a branch, with their titles and who else wrote them
- one in which any commit changes a file GitHub Actions or another CI service runs, even if a later commit changes it back
- one that may hold a key or a password, or a file too large to search for one

A no holds for that branch until you write again. While GitHub is switched off in a session, nothing is pushed.

Halter does not trust the project's own `.git` here, since commands can write in it. In the sandbox and without a network, it copies the new commits to a clean repository, where Git works out the id of each file again from its bytes. What you are shown comes from that copy, and Halter sends those same bytes. So `git replace` can't hide a commit, and a hook or a setting in the project starts nothing. Halter sends them itself, so no Git process and no command ever gets your sign-in. GitHub takes the push only while the branch is where Halter saw it.

What it does not do:

- It runs no `pre-push` hook.
- It sends no Git LFS contents, and says so when a commit has such files. GitHub takes those only once it has their contents, so run `git lfs push` yourself first.
- It pushes no tags and deletes no branch.
- It pushes nothing from a clone that lacks older commits which GitHub may need. Run `git fetch --unshallow` first.
- It pushes to `github.com` alone, and at most 100 MB at once.
- It knows the common forms of keys, not every password. Read what you push.

## The sign-in

- It is stored where your API keys are: the Keychain on macOS, a file that only you can read on Linux. No command of a session can read it.
- It is one sign-in for all projects. Another project uses it once you enable GitHub there.
- Halter renews it when it runs out, which is every 8 hours. GitHub drops one that nobody used for 6 months.
- A small file `github-sign-in` in Halter's home folder says which sign-in is stored, so macOS asks for the Keychain less often. It holds no secret.
- When GitHub no longer takes it, choose **Sign in again** on the page of the server. The same row changes the account, which all projects then use.
- **Forget GitHub sign-in** deletes it from your machine. To take the app's access away too, remove it at `https://github.com/settings/installations`.

A `policy.toml` with GitHub in it has a line `github_connection`, which only this page writes. A Halter from before this feature doesn't know the line and stops with "unknown field".

## An app of your own

Halter signs in through its own GitHub App, [Halter Harness](https://github.com/apps/halter-harness). To use another, register a GitHub App with read and write access to issues, pull requests, contents and workflows, and turn on the device flow and expiring user tokens. Then build Halter with the app's public client ID and the name in the app's address. Neither is a secret, and a build needs both.

```sh
HALTER_GITHUB_CLIENT_ID=<client ID> HALTER_GITHUB_APP_SLUG=<name> cargo build --release
```
