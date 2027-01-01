// Keeps an open page at its newest version, and says when Halter has closed it.
"use strict";

const { page, version } = document.body.dataset;
const closed = document.querySelector('[data-part="closed"]');
const secret = sessionStorage.getItem("halter");
const bytes = crypto.getRandomValues(new Uint8Array(16));
const tab = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
// How often a tab that nobody sees asks, in milliseconds.
const HIDDEN_PAUSE = 60000;
let missed = 0;
// How many times this tab has told Halter something.
let told = 0;
let lastLook = 0;
let left = false;

async function look() {
  lastLook = Date.now();
  try {
    told += 1;
    const state = document.hidden ? "hidden" : "shown";
    const answer = await fetch(`/page/${page}/newest/${tab}/${told}/${state}`);
    if (!answer.ok) throw new Error(answer.statusText);
    const newest = await answer.json();
    missed = 0;
    if (newest > Number(version) && !left) {
      left = true;
      tell("loading");
      location.reload();
    }
  } catch {
    missed += 1;
  }
  // One miss can be a moment in which Halter is busy.
  closed.hidden = missed < 3;
}

async function lookAgain() {
  // A hidden tab only says now and then that it is still there.
  if (!document.hidden || Date.now() - lastLook >= HIDDEN_PAUSE) await look();
  // The next question waits for the answer to this one, so none pile up while Halter is busy.
  setTimeout(lookAgain, 1000);
}

function tell(state) {
  // A tab that did not come from Halter has no secret. Halter forgets it once it stops asking.
  if (secret === null) return;
  told += 1;
  fetch(`/page/${page}/tab`, {
    method: "POST",
    keepalive: true,
    headers: { "Content-Type": "application/json", "X-Halter": secret },
    body: JSON.stringify({ tab, said: told, state }),
  }).catch(() => {});
}

// A browser hides a page right after it left it, and that is no news.
document.addEventListener("visibilitychange", () => {
  if (!left) look();
});
addEventListener("pagehide", () => {
  if (!left) tell("closed");
  left = true;
});
addEventListener("pageshow", () => {
  left = false;
});

lookAgain();
