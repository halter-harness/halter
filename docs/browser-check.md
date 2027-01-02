# Checking your own web pages in a browser

The skill `browser-check` comes with Halter, switched off. With it the model can open a page of your project in a real browser, click through it, read its structure and its console errors, and look at a screenshot. It writes one short Playwright script for each check, and the script starts your server, does the check and stops both.

It is for pages that your project serves on your own machine. Chromium's own sandbox is off, because Halter's sandbox allows no second one inside it, so another site's page would run with everything the session's commands can do.

## Turn it on

Read the skill and say yes to it:

```sh
halter skills add browser-check
```

Then install Playwright and its browser once, in your own terminal. Halter was tested with this version. Commands can read this folder and can't change it.

```sh
npm install --prefix ~/.halter-browser playwright@1.66.1
PLAYWRIGHT_BROWSERS_PATH=0 npm exec --prefix ~/.halter-browser -- playwright install --only-shell chromium
```

On Linux the browser can need libraries of the system: `sudo npm exec --prefix ~/.halter-browser -- playwright install-deps chromium`.

A browser installed with an older Playwright has known security holes, and the check says so. Run the two commands again to replace it.

New sessions have the skill. Ask for a check in your own words, such as "open the shop page and add two items", or start with `/browser-check`. A model that can't read pictures still gets the page's structure and its errors.

To remove it all, take your yes back with `halter skills review browser-check` and delete `~/.halter-browser`.

## On macOS

Two things differ from Linux, where each command has a network and process names of its own.

- **Local ports.** Commands can't use your machine's ports until the project's part of the policy file says `loopback = "open"`. They can then reach every port on the machine, such as a database that runs there, and not only the page. The skill asks you for the setting and never changes it. Take it out again when you are done.

  ```toml
  # ~/.halter/policy.toml
  [[project]]
  path = "~/code/shop"
  loopback = "open"
  ```

- **Two more rules in the sandbox.** Chromium's processes find each other through a named system service. In a session that starts with this skill on, commands may use names of the form `org.chromium.Chromium.MachPortRendezvousServer.<number>`, and no others. A hostile command could use that to keep another Chromium from starting, such as a test browser of yours. Chrome has another name. Commands may also read `kern.hv_vmm_present`, which says whether the Mac is a virtual machine, because Chromium ends a page when it gets no answer to that. macOS gets the sandbox's rules once, when a session starts, so after you turn the skill on or off, start a new session with `/new`.

## When it doesn't work

| What you see | What to do |
|---|---|
| `Cannot find module` with `.halter-browser` in it, or `Executable doesn't exist` | Run the two install commands |
| `error while loading shared libraries` | Run the `install-deps` command |
| `bootstrap_check_in` with `Permission denied` | Start a new session with `/new` |
| `SIGSEGV` as the browser starts, on macOS | Use Playwright 1.64 or later: run the two install commands again |
| `listen EPERM`, on macOS | Decide about `loopback = "open"`, then start a new session |
