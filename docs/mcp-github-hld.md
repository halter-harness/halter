# MCP server picker and browser sign-in

Halter already runs MCP servers. Add a server picker and browser sign-in to **`/settings` → MCP servers → Add a server**. GitHub.com is the first built-in entry. It supports reading issues and pull requests, posting comments, creating issues and opening pull requests. Keep **Custom server** for the existing URL, command and JSON setup.

**Connect once, enable per project, and ask about actions only when a decision is needed.** GitHub sign-in uses a short code entered on GitHub’s site. Halter talks directly to GitHub; no Halter-operated sign-in service, token creation, config edits, extra install or tool-by-tool setup is needed.

## Product baseline

| Client | Setup and approval behavior |
|---|---|
| [Claude Code](https://code.claude.com/docs/en/mcp) | Registers the server and signs in through `/mcp` for supported servers. [Tool rules](https://code.claude.com/docs/en/permissions) can allow, ask or deny. Where an approval prompt can describe what a rule would cover, it can offer a way not to be asked again. |
| [Codex](https://developers.openai.com/codex/mcp) | Separates `mcp add`, `mcp login` and status. Supports [per-server approval defaults and per-tool overrides](https://developers.openai.com/codex/config-reference). Running a routine tool need not mean approving every tool from the server. |
| **Halter** | Selecting a built-in server supplies its connection details. For GitHub, enter the short code and choose repositories in the browser, then confirm the project in Halter. Known reads need no prompt. Routine writes can be approved once or remembered for the same action and repository for the current session. |

GitHub’s [Claude Code setup](https://github.com/github/github-mcp-server/blob/main/docs/installation-guides/install-claude.md) and [Codex setup](https://github.com/github/github-mcp-server/blob/main/docs/installation-guides/install-codex.md) document bearer-token configuration. Their generic OAuth support is a product baseline, not proof that GitHub will accept a browser flow from an unregistered host. GitHub’s [host integration guide](https://github.com/github/github-mcp-server/blob/main/docs/host-integration.md) requires the host to arrange authorization and does not support dynamic client registration.

## Setup flow

```mermaid
flowchart TD
    Settings["Settings / MCP servers / Add a server"] --> Pick{"Pick a server"}
    Pick -->|Custom server| Custom["Existing URL, command or JSON setup"]
    Pick -->|GitHub| SignedIn{"Already signed in?"}
    SignedIn -->|No| Device["Halter shows a short code and opens GitHub"]
    Device --> Browser["Enter the code on GitHub and authorize"]
    Browser --> Back["Halter detects approval directly from GitHub"]
    SignedIn -->|Yes| Access{"Can the signed-in user access a repository with this app?"}
    Back --> Access
    Access -->|No or not verified| Choose["Choose repositories on GitHub"]
    Choose -->|Check repository access| Access
    Access -->|Yes| Review["Review account, project and tool groups"]
    Choose -->|Cancel| Off["Leave this project unchanged"]
    Device -->|Cancel or expire| Off
    Review -->|Enable| Ready["Use GitHub from the next prompt"]
    Review -->|Cancel| Off["Leave this project unchanged"]
```

1. **Pick GitHub.** The entry says “Read issues and pull requests, post comments, and open issues and PRs.” Opening the list does not contact GitHub. Selecting **Sign in with GitHub** shows a short code and opens `https://github.com/login/device`. Halter says: “Enter this code on GitHub to authorize Halter.” Keep **Copy code**, **Copy link** and **Cancel** available. If the browser does not open, the same address and code work in a browser on another device, including when Halter runs over SSH.
2. **Authorize on GitHub.** Enter the code shown by the Halter session you just started, on GitHub only. The browser shows the Halter GitHub App. GitHub controls the account, App permissions, repository selection and any organization approval. Prefer installing on selected repositories. Halter detects approval without a browser redirect or a code pasted back into the terminal. No tools are exposed to the model yet.
3. **Choose repositories on GitHub.** Halter shows whether it verified access to at least one repository for the signed-in account and app. If not, open the app’s installation page on GitHub, select your personal account or organization, and choose **Only select repositories**. An organization owner may need to approve the app. Back in Halter, choose **Check repository access**. Offer a copyable installation link for SSH. Once access is verified, show an example repository and let the user continue or choose different repositories. This is not a checkout-specific restriction or a grant of access to any particular repository.
4. **Enable for this project.** Show the verified account, the project, and the available capabilities in plain language: “Signed in as `@octocat`. Read issues and pull requests without asking. Ask before posting, creating an issue, or opening a PR unless you’ve allowed that action for this session.” Show which service receives call arguments and that results can enter the session record and the selected model’s context. **Details** shows the exact tools, schemas and permissions. **Enable for this project** is the only setup confirmation in Halter after browser authorization. If the session’s current approval mode would automatically allow or refuse gated calls, say so here instead of promising a prompt.
5. **Use it.** Show “GitHub is on for this project” and when the tools take effect. Offer a copyable example, not an automatic tool call. Use the existing next-prompt activation and cache-cost notice. If only a new session can use the tools, say so and point to `/new`.

A different project can reuse the sign-in but still needs its own enable action. Project scope uses Halter’s existing project rules, including inheritance to subfolders; it does not limit the GitHub credential to the checkout’s repository. GitHub enforces repository access. A user who backs out before enabling a first connection leaves no new local sign-in or activation; consent or installation already granted on GitHub is separate.

## Tool permissions and repeated approvals

GitHub decides whether the credential can perform an action. Halter decides whether the model may attempt that action and whether a person must approve the attempt. Enabling the server is neither a write approval nor a grant of more GitHub access.

| Capability | Default in the guided connector |
|---|---|
| Known reads, such as issue and PR lookup | Use Halter’s existing `read` permission for verified read operations on the fixed GitHub service. No repeated prompts for reading. Do not infer this permission from a tool name or the server’s `readOnlyHint` alone. |
| Routine writes, such as adding a comment, creating an issue or opening a PR | Use `ask`. In the normal interactive approval mode, show the repository, action and exact arguments. Offer **Allow once**, **Allow this action in this repository for this session** when the scope is unambiguous, and **Deny**. |
| Higher-impact operations or a write whose target or effect cannot be bounded | No remembered allowance. Operations such as deleting a branch or merging a PR are not enabled in the starter set. If enabled separately, they remain per-call decisions under the normal approval mode. |
| Unknown, unapproved or changed tools | Do not expose or pre-approve them. Show the change through Halter’s existing review path. |

```mermaid
flowchart TD
    Call["Model requests a GitHub tool"] --> Checked{"Project enabled, tool approved and hard limits satisfied?"}
    Checked -->|No| Stop["Do not send the call"]
    Checked -->|Yes| KnownRead{"Verified read?"}
    KnownRead -->|Yes| GitHub["Send to GitHub; GitHub enforces access"]
    KnownRead -->|No| Match{"Routine write with a matching session allowance?"}
    Match -->|Yes, no other approval finding| GitHub
    Match -->|No, or another finding| Gate["Existing Halter approval policy"]
    Gate -->|Allowed| GitHub
    Gate -->|Denied or waiting| Stop
```

A remembered allowance covers one reviewed operation and one resolved GitHub repository, under the same project, running session, account, credential binding and server pin. Use the verified repository identity when matching; if the target is missing, ambiguous or cannot be verified, offer **Allow once** only. Match the operation as well as the tool name: `issue_write` with `method=create` does not authorize `method=update`. The prompt makes the scope concrete: “Allow posting comments on issues and PRs in `example/shop` for this session.” That covers future comment text and other issues or PRs in that repo, not a different write or repository.

Keep these allowances in the running session, not in global tool permissions or project policy. Show and revoke them from the GitHub settings detail. Clear them when the session ends, is resumed from disk, or when the connector, account, approval or relevant tool permission changes. A reconnect with the same grant and unchanged pin does not clear them. An allowance satisfies only the ordinary `Ask` decision for that operation; it never overrides a refusal, an unanswered-call retry check or other gate findings. Keep Halter’s existing headless wait/refuse behavior and explicit session-wide `--when-asked allow` semantics; do not silently enable that mode as part of GitHub setup.

## Architecture

| Part | Responsibility |
|---|---|
| Terminal settings | A built-in catalog entry with a fixed destination, sign-in method and reviewed capability list. Keep the current [custom server form](../crates/halter/src/ui/settings_page/add_server.rs). Use **Not connected**, **Off in this project**, **On**, **Sign in again** and **Review needed** as distinct states. |
| GitHub integration in `halter` | Ship the public ID of a Halter-owned GitHub App with device flow enabled. Start, poll and cancel sign-in locally, verify the GitHub account, manage OAuth credentials and map reviewed tools to permissions. Use the official [hosted MCP endpoint](https://github.com/github/github-mcp-server/blob/main/docs/remote-server.md) with read and write tools. No sign-in service, callback listener, shell credential, host grant, local GitHub server or model-mediated login. |
| Existing MCP runtime and review | Use [server review](../crates/halter/src/mcp_review.rs), [project activation and tool limits](../crates/halter/src/mcp_servers.rs) and [connection-time pin validation](../crates/halter-mcp/src/server_life.rs). Discovery initializes and lists tools only. Select reviewed operations such as `issue_read`, `pull_request_read`, `add_issue_comment`, `issue_write` for creation and `create_pull_request`. Expose only the eligible set and pin the definitions shown. Confirm the names, operation arguments and sizes against the hosted service. Never remove hard limits or silently switch to different tools to make the set fit. |
| Existing session engine | Apply the remembered scope as a narrow user decision at the [MCP approval gate](../crates/halter-core/src/session/added_call.rs), not as a change to a tool’s default. Record which scoped allowance a call used. Use [session additions](../crates/halter/src/additions.rs) for live activation. `halter run`, `resume` and editor sessions can reuse a valid grant and refresh it but cannot start interactive sign-in. |

### Device sign-in and credential lifecycle

Register one Halter-owned [GitHub App with device flow enabled](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app). Ship its public client ID and app slug with Halter so the picker works in a normal install. Release and test builds set `HALTER_GITHUB_CLIENT_ID` and `HALTER_GITHUB_APP_SLUG` at build time. The slug is the part after `/apps/` on the app’s public page. Users do not register an app or configure its ID, slug or a sign-in URL. Use expiring **user access tokens**. GitHub’s [App permissions](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app) are an upper bound intersected with the signed-in user’s access. Verify the minimum Issues and Pull requests permissions for the hosted tools; do not ask for contents write merely to open a PR from an existing branch. Do not use an installation token acting independently of the user or a classic OAuth App with broad `repo` scope as a substitute.

#### App registration permissions

| GitHub repository permission | Launch setting | What needs it |
|---|---|---|
| Metadata | Read-only (required by GitHub) | Identify repositories and installations. |
| [Issues](https://docs.github.com/en/rest/issues/issues#create-an-issue) | Read and write | Read issues, create or update issues, and post comments. `issue_write` can update issues as well as create them; Halter’s approval applies to both. |
| [Pull requests](https://docs.github.com/en/rest/pulls/pulls#create-a-pull-request) | Read and write | Read PRs and open a PR from an existing branch. |

Leave all other repository, organization and account permissions at **No access**. In particular, don’t grant Contents write, Actions or Administration. The hosted `pull_request_read` tool also offers CI lookups. Those are outside the launch permissions: `get_status` requires [Commit statuses: read](https://docs.github.com/en/rest/commits/statuses#get-the-combined-status-for-a-specific-reference), and `get_check_runs` requires [Checks: read](https://docs.github.com/en/rest/checks/runs#list-check-runs-for-a-git-reference) for private repositories. Verify issue and PR operations with the official app on a selected private test repository before widening access. GitHub’s [permission reference](https://docs.github.com/en/rest/authentication/permissions-required-for-github-apps) lists endpoint-specific requirements.

Register the app under the Halter organization and allow installation on **Any account**. Enable device flow and expiring user tokens. Leave webhooks off, leave callback and setup URLs blank, and don’t request user authorization during installation; Halter starts it separately. No client secret or private key is needed.

Use GitHub’s [device authorization flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app#using-the-device-flow-to-generate-a-user-access-token) and its [refresh flow for device-issued tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens). Both work without a client secret. All credential traffic goes directly between Halter and GitHub. There is no Halter service or callback URL to deploy.

```mermaid
sequenceDiagram
    actor User
    participant CLI as Halter terminal
    participant Auth as GitHub sign-in
    participant API as GitHub API
    participant MCP as GitHub hosted MCP
    User->>CLI: Sign in with GitHub
    CLI->>Auth: Start device sign-in with the public app ID
    Auth-->>CLI: User code, private device code, expiry and polling interval
    CLI-->>User: Show the user code and open GitHub in the browser
    User->>Auth: Enter the user code and authorize the Halter GitHub App
    loop While the attempt is pending
        CLI->>Auth: Poll at the interval GitHub specifies
        Auth-->>CLI: Pending or slow down
    end
    CLI->>Auth: Check for the result
    Auth-->>CLI: Expiring user access token and refresh token
    CLI->>API: Verify the signed-in account and check repository access
    opt Choose or change repositories
        CLI-->>User: Open the GitHub App installation page
        User->>API: Install or configure the app on selected repositories in GitHub
        User->>CLI: Check repository access
        CLI->>API: Verify access for the user and app
    end
    CLI->>MCP: Initialize and list tools after repository access is verified
    CLI-->>User: Show account, project and capabilities
    User->>CLI: Enable for this project
```

The short user code appears only during the attempt and can be copied by the user. The private device code is sent only to GitHub’s token endpoint. Never put either code in the browser launch arguments, prompts, session records or logs. Open only GitHub’s expected verification page. Honor GitHub’s polling interval, slow-down responses and expiry. On cancellation, stop polling and discard the attempt locally; a late result cannot save credentials or enable tools. Denial or expiry leaves the project unchanged and offers a new attempt.

Store the token pair, expiry and verified account binding in the existing Keychain or private Halter key file. Policy and pins hold only an opaque reference. The managed source cannot fall back to an environment variable, `gh` login or another server’s token. Use a credential-aware hosted start rather than changing the behavior of [fixed-token credentials](../crates/halter/src/credentials.rs). Before dispatch, resolve the current grant, refresh if needed, and reopen and revalidate the server when the token changes. Serialize refresh across processes and replace the token pair together. If GitHub rotated the pair but the replacement cannot be saved, require sign-in again. Never replay a possibly dispatched write because a response is missing or authentication has expired.

Preserve the existing HTTPS, host refusal, address checks, no-redirect and masking rules. Only designated OAuth endpoints receive refresh credentials; only the declared GitHub endpoints receive access tokens. OAuth material never enters tool arguments, prompts, session records or diagnostics. Do not offer guided sign-in from a session without Halter’s OS sandbox.

### State, recovery and disconnect

Stage first-time setup without enabling tools. On **Enable**, re-read the policy, verify scope and budget, persist the managed credential and approval, then write the project activation last. A partial save leaves no newly active connector. Preserve unrelated entries and policy comments; do not replace an existing custom GitHub setup. If it already exists, offer **Manage existing server**.

| State | Recovery |
|---|---|
| Cancelled, denied or expired sign-in | The project stays unchanged. Offer a fresh attempt. |
| Signed in but repository inaccessible | Explain the difference between user consent, installation and repository access. Link to the App on GitHub for account, selected repositories or organization approval. A tool listing is not proof of access to a repository. |
| Grant expires or is revoked | Refresh quietly where possible. Otherwise show **Sign in again**; GitHub is unavailable, but the session can continue without it. A different account does not inherit the old account’s approval or enabled projects. |
| Selected tool or reviewed settings changed | Show **Review needed** and the difference. Keep the affected tools off rather than granting access to a changed definition. |
| User turns GitHub off | Disable it for this project immediately for future calls; keep the sign-in. **Forget GitHub sign-in** separately lists affected projects, disables the managed connection and removes its local credentials. Link to GitHub for revocation there. Neither action retracts a call already sent. |

## Release criteria

- With a registered test App, prove that a device-issued user token can list the hosted MCP tools, read an issue and post a comment in a selected test repo. Refresh it directly with GitHub without a client secret, and repeat the read with the refreshed token. Check a denied private repo, organization installation restrictions, the App’s effective permissions and Halter’s existing **20 tools**, **4 KiB per tool** and **16 KiB total** limits.
- In deterministic tests, cover polling intervals, slow-down, denied and expired codes, cancellation and late responses, refused hosts, token rotation and masking, missing grants, partial saves, pin drift and existing custom setups. Cover no tool exposure before project enable, no prompts for reviewed reads, both approval choices for routine writes, isolation by action, repository, account and session, and renewed approval for a possibly dispatched write. Use no live credentials in CI.
- Install a branch build with no additional setup. Open `/settings`, choose GitHub, enter the code on GitHub, and use the installation link to select a repository. Verify access in Halter before enabling the connector. Check this flow at 100×30, 80×24 and 40×12 and over SSH without a local browser. Confirm that reads do not prompt and that an eligible write remembered for this session does not ask again for the same action and repository. A different action or repository still asks. In a new project, reuse the sign-in but require the project to be enabled separately.

A Halter-operated sign-in service, callback-based sign-in, additional catalog providers, generic OAuth setup for arbitrary URLs, GitHub Enterprise Server, cross-session write allowances and manual-server migration are outside the initial scope.
