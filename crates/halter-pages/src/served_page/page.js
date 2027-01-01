// Keeps an open page at its newest version, says when Halter has closed it, and sends the user's
// comments to Halter.
"use strict";

const { page, version, kind } = document.body.dataset;
// Nothing here listens for messages, so what an app in the frame says to this page goes unheard.
const isApp = kind === "app";
// Only a tab that Halter opened has it, and only such a tab can send comments.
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
// The newest version, once it is another one than this.
let ready = null;

// No text of the document can carry this attribute, so what is found is Halter's own.
const part = (name) => document.querySelector(`[data-part="${name}"]`);
const [said, newer, send, unsent, list, offer, box] = [
  "said", "newer", "send", "unsent", "list", "offer", "box",
].map(part);
const quoted = box.querySelector("q");
const words = box.querySelector("textarea");
const MOST_COMMENTS = 50;
const LONGEST_QUOTE = 300;
const AT_REST = secret === null ? "To comment, open this page with ctrl+s in Halter." : "";
let comments = [];
let sending = false;

const isClosed = () => missed >= 3;
const count = () => (comments.length === 1 ? "1 comment" : `${comments.length} comments`);
const isWriting = () => !box.hidden && words.value.trim() !== "";
const hasUnsent = () => comments.length > 0 || isWriting();

function say(text) {
  said.textContent = text;
  said.hidden = text === "";
}

function showState() {
  unsent.hidden = comments.length === 0;
  send.disabled = comments.length === 0 || sending;
  if (comments.length === 0) send.textContent = "No comments yet";
  else if (isClosed()) send.textContent = `Copy ${count()}`;
  else send.textContent = `Send ${count()} to Halter`;
}

function nameWhatItIsOn(element, quote) {
  element.textContent = quote ?? "The whole page";
  element.classList.toggle("whole", quote === null);
}

function showList() {
  const rows = comments.map((comment) => {
    const row = document.createElement("li");
    const about = document.createElement("q");
    nameWhatItIsOn(about, comment.quote);
    const text = document.createElement("p");
    text.textContent = comment.words;
    const remove = document.createElement("button");
    remove.textContent = "Remove";
    remove.addEventListener("click", () => {
      comments = comments.filter((other) => other !== comment);
      showList();
    });
    row.append(about, text, remove);
    return row;
  });
  list.replaceChildren(...rows);
  showState();
}

async function look() {
  lastLook = Date.now();
  const wasClosed = isClosed();
  try {
    told += 1;
    const state = document.hidden ? "hidden" : "shown";
    const answer = await fetch(`/page/${page}/newest/${tab}/${told}/${state}`);
    if (!answer.ok) throw new Error(answer.statusText);
    const newest = await answer.json();
    missed = 0;
    if (newest > Number(version) && !left) {
      ready = newest;
      // What the user has written here would be gone. An app runs only on the user's own word, and
      // the click on this button is that.
      if (!isApp && !hasUnsent() && !sending) loadAgain();
      newer.textContent = `Version ${newest} is ready`;
      newer.hidden = false;
    }
  } catch {
    missed += 1;
  }
  // One miss can be a moment in which Halter is busy.
  if (isClosed() !== wasClosed) {
    say(isClosed() ? "Halter has closed this page. ctrl+s in Halter opens it again." : AT_REST);
    showState();
  }
}

async function lookAgain() {
  // A hidden tab only says now and then that it is still there.
  if (!document.hidden || Date.now() - lastLook >= HIDDEN_PAUSE) await look();
  // The next question waits for the answer to this one, so none pile up while Halter is busy.
  setTimeout(lookAgain, 1000);
}

function post(what, body, more) {
  return fetch(`/page/${page}/${what}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Halter": secret },
    body: JSON.stringify(body),
    ...more,
  });
}

function tell(state) {
  // A tab that did not come from Halter has no secret. Halter forgets it once it stops asking.
  if (secret === null) return;
  told += 1;
  post("tab", { tab, said: told, state }, { keepalive: true }).catch(() => {});
}

function loadAgain() {
  left = true;
  tell("loading");
  // The very version that the button names, whatever came since.
  if (isApp) location.replace(`/page/${page}/${ready}`);
  else location.reload();
}

// A place in the document to comment on: the selected text, and where it is on the screen.
function selected() {
  const selection = getSelection();
  if (selection.rangeCount === 0) return null;
  const range = selection.getRangeAt(0);
  const quote = selection.toString().replace(/\s+/g, " ").trim();
  const main = document.querySelector("main");
  if (quote === "" || main === null || !main.contains(range.commonAncestorContainer)) return null;
  // By whole characters, since Halter can't read half of one.
  const start = Array.from(quote).slice(0, LONGEST_QUOTE).join("");
  return { quote: start, place: range.getBoundingClientRect() };
}

function putBelow(element, place) {
  element.hidden = false;
  const most = document.documentElement.clientWidth - element.offsetWidth - 8;
  element.style.top = `${scrollY + place.bottom + 8}px`;
  element.style.left = `${Math.max(8, Math.min(place.left, most))}px`;
}

function write(quote, place) {
  // A comment that is half written stays on what it is on.
  if (!isWriting()) {
    nameWhatItIsOn(quoted, quote);
    box.quote = quote;
    putBelow(box, place);
  }
  offer.hidden = true;
  words.focus();
}

function add() {
  if (!isWriting()) return;
  if (comments.length === MOST_COMMENTS) {
    say(`Halter takes ${MOST_COMMENTS} comments at a time. Send these first.`);
    return;
  }
  comments.push({ quote: box.quote, words: words.value.trim() });
  closeBox();
  showList();
}

function closeBox() {
  words.value = "";
  box.hidden = true;
}

// The comments as Halter writes them in a prompt. Pasted unchanged into another session, the text of
// the page doesn't pass for the user's own words there.
function asPrompt() {
  const title = part("bar").querySelector("b").textContent;
  const own = comments.map(({ words }, index) => {
    return `[${index + 1}] ${words.replace(/\s*\n\s*/g, "\n")}\n\n`;
  });
  const places = comments.map(({ quote }, index) => {
    return `[${index + 1}] is on ${quote === null ? "the whole page" : JSON.stringify(quote)}\n`;
  });
  const page = [JSON.stringify(title), "\n", ...places].join("");
  return `${own.join("")}<commented_page version="${version}">\n${page}</commented_page>`;
}

async function sendAll() {
  if (isClosed()) {
    await navigator.clipboard.writeText(asPrompt());
    say("Copied. Halter has closed this page.");
    return;
  }
  // The user can add more while these are on their way.
  const sent = [...comments];
  sending = true;
  showState();
  let problem = "";
  try {
    const answer = await post("comments", { version: Number(version), comments: sent });
    if (answer.ok) comments = comments.filter((comment) => !sent.includes(comment));
    else problem = answer.status === 409 ? await answer.text() : "Halter didn't take them.";
  } catch {
    problem = "Halter didn't answer.";
  }
  sending = false;
  say(problem === "" ? "Halter has your comments." : `${problem} Your comments are still here.`);
  showList();
}

document.addEventListener("selectionchange", () => {
  const found = selected();
  if (found === null || secret === null) offer.hidden = true;
  else putBelow(offer, found.place);
});
// A press would take the selection away before the click comes.
offer.addEventListener("mousedown", (event) => event.preventDefault());
offer.addEventListener("click", () => {
  const found = selected();
  if (found !== null) write(found.quote, found.place);
});
part("whole").addEventListener("click", () => {
  write(null, part("bar").getBoundingClientRect());
});
part("add").addEventListener("click", add);
part("cancel").addEventListener("click", closeBox);
box.addEventListener("keydown", (event) => {
  if (event.key === "Escape") closeBox();
  if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) add();
});
send.addEventListener("click", () => {
  sendAll().catch(() => say("The browser didn't copy them."));
});
newer.addEventListener("click", () => {
  if (hasUnsent()) say(`Your comments are on version ${version}. Send or remove them first.`);
  else loadAgain();
});
// A browser prints no more of a frame than it shows.
part("print").hidden = isApp;
part("print").addEventListener("click", () => print());
addEventListener("beforeunload", (event) => {
  if (hasUnsent()) event.preventDefault();
});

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

if (secret === null) {
  send.hidden = true;
  part("whole").hidden = true;
  say(AT_REST);
}
showState();
lookAgain();
