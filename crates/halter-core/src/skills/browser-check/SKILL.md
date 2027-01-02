---
name: browser-check
description: Open the user's own web page in a real browser, click through it, and read its structure, its console errors and a screenshot. For checking a change to a web page or a local web app.
---

# Check a web page in a browser

One script does a whole check: it starts the server, opens the page, clicks, prints what it finds and saves a screenshot. The server has to start in the script, since it ends with the command that started it.

Open only pages that this project serves on `localhost`. The browser runs without a sandbox of its own, so another site's page would run with everything this session's commands can do.

## Write the script

Write it with the shell to `$TMPDIR/check.js`, so it stays out of the project. Change the marked lines to fit. The script stops when something answers at the address already or when the server ends, since the page would then be another program's.

```js
const { spawn } = require("node:child_process");
const { homedir, tmpdir } = require("node:os");
const { setTimeout: wait } = require("node:timers/promises");

process.env.PLAYWRIGHT_BROWSERS_PATH = "0";
const PLAYWRIGHT = `${homedir()}/.halter-browser/node_modules/playwright`;
const { chromium } = require(PLAYWRIGHT);

const START = ["npm", ["run", "dev"]]; // the command that starts the server
const URL = "http://localhost:3000/"; // the page

async function open(page, server) {
  for (let tries = 0; ; tries++) {
    if ((server.exitCode ?? server.signalCode) !== null) throw new Error("The server ended before the page opened.");
    try {
      return await page.goto(URL);
    } catch (error) {
      if (tries === 100 || !/ERR_CONNECTION_REFUSED/.test(error.message)) throw error;
      await wait(200);
    }
  }
}

// A page can show a button before its own script listens to it, and a click is lost until then.
async function settle(page) {
  try {
    await page.waitForLoadState("networkidle", { timeout: 5000 });
  } catch (error) {
    if (error.name !== "TimeoutError") throw error;
    console.log("still loading: the page did not go quiet within 5 seconds");
  }
}

async function check() {
  const { version } = require(`${PLAYWRIGHT}/package.json`);
  const old = version.localeCompare("1.66.1", "en", { numeric: true }) < 0;
  if (old) console.log("old browser: it came with Playwright", version);
  const taken = await fetch(URL).then(() => true, () => false);
  if (taken) throw new Error(`Something answers at ${URL} already. Give the server a free port.`);
  const server = spawn(...START, { stdio: "inherit", detached: true });
  let browser;
  try {
    const proxy = { server: process.env.HTTPS_PROXY, bypass: "localhost,127.0.0.1,[::1]" };
    browser = await chromium.launch({ chromiumSandbox: false, proxy });
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } }); // the window
    page.on("console", (said) => said.type() === "error" && console.log("console error:", said.text()));
    page.on("pageerror", (error) => console.log("page error:", error.message));
    page.on("requestfailed", (request) => request.url() !== URL && console.log("request failed:", request.url()));
    const answer = await open(page, server);
    console.log("status:", answer.status());
    await settle(page);

    // The clicks and the words to type, for example:
    // await page.getByRole("button", { name: "Add" }).click();

    console.log(await page.locator("body").ariaSnapshot());
    const picture = `${tmpdir()}/check.png`;
    await page.screenshot({ path: picture });
    console.log("screenshot:", picture);
  } finally {
    await browser?.close();
    try {
      process.kill(-server.pid);
    } catch {
      // The server ended on its own.
    }
  }
}

check().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
```

Run it with `node "$TMPDIR/check.js"`. Then look at the screenshot with the `view` tool, if you have it, by the path that the script prints. The page's structure shows what is there, and the picture shows how it looks.

- For a phone, make a second page with a viewport of 390 by 844, in the same script.
- Wait for something on the page, as `getByRole` and `getByText` do by themselves. Don't wait for a fixed time.
- Before you call it a bug that a click changed nothing, run the check again with a wait, before the click, for something that only the page's own script puts there. If nothing on the page shows that, say that the click may have come too early.
- After `old browser:`, finish the check. Then tell the user that their browser has known security holes, and give them the two install commands below.
- A page that loads and does nothing wrong prints no errors. Say what you checked, not only that it loaded.

## When it doesn't start

- `Cannot find module` with `.halter-browser` in it, or `Executable doesn't exist`: the browser is not installed. You can't install it, because commands can't write there. Give the user these two commands to run in their own terminal, and wait:

  ```sh
  npm install --prefix ~/.halter-browser playwright@1.66.1
  PLAYWRIGHT_BROWSERS_PATH=0 npm exec --prefix ~/.halter-browser -- playwright install --only-shell chromium
  ```

- `error while loading shared libraries`, on Linux: the user runs `sudo npm exec --prefix ~/.halter-browser -- playwright install-deps chromium`.
- `MachPortRendezvousServer` or `bootstrap_check_in` with `Permission denied`, on macOS: this session started without this skill. macOS gets the sandbox's rules once, when a session starts, so ask the user to start a new one with `/new`.
- `SIGSEGV` right after the browser is launched, on macOS: the browser of a Playwright before 1.64 crashes in Halter's sandbox. Give the user the two commands above.
- The server can't listen, or the page can't be reached, with `EPERM` or `Operation not permitted`, on macOS: commands can't use the machine's own ports yet. Ask the user whether they want `loopback = "open"` for this project in Halter's policy file. Tell them that commands can then reach every port on the machine, such as a database that runs there. Don't change the setting yourself. It counts from the next session, so they start one with `/new`.
