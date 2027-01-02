// The functions a model's code can call. `__call(tool, json)` runs one cua-driver action and returns its answer as JSON.
var __seen = {};      // window_id -> the lines of its last reading
var __used = {};      // windows touched in this call
function __do(tool, args) {
  const r = JSON.parse(__call(tool, JSON.stringify(args || {})));
  if (r.error) throw new Error(tool + ": " + r.error);
  return r;
}
// Input goes to the window in front, as a person's does: an app that draws its own controls ignores anything else.
function __input(tool, args) { return __do(tool, { ...args, delivery_mode: "foreground" }); }
function print(...parts) { __print(parts.map((p) => typeof p === "string" ? p : p instanceof Window ? p.toString() : JSON.stringify(p)).join(" ")); }
var console = { log: print };
function wait(seconds) { __do("__wait", { seconds: Math.min(seconds, 20) }); }
function windows() { return __do("list_windows").data.windows.filter((w) => w.title || w.app_name).map((w) => new Window(w)); }
function win(name) {
  const want = String(name).toLowerCase(), all = windows();
  const hit = all.filter((w) => w.title.toLowerCase() === want);
  const near = hit.length ? hit : all.filter((w) => (w.title + " " + w.app).toLowerCase().includes(want));
  if (!near.length) throw new Error(`no window matches "${name}". Open windows: ${all.join("; ") || "none"}`);
  return near.sort((a, b) => b.z - a.z)[0];
}
function apps() {
  return __do("list_apps").data.apps.filter((a) => !a.running || a.windows.length)
    .map((a) => ({ name: a.name, open: a.running, ...(a.launch_path ? { launch: a.launch_path } : {}) }));
}
function open(name, ...files) {
  const before = new Set(windows().map((w) => w.id));
  const args = files.length ? { urls: files } : {};
  const known = __do("list_apps").data.apps.find((a) => a.launch_path && a.name.toLowerCase() === String(name).toLowerCase());
  const started = __do("launch_app", { ...args, ...(known ? { launch_path: known.launch_path } : { name }) });
  for (let n = 0; n < 40; n++) {
    const now = windows(), fresh = now.filter((w) => !before.has(w.id));
    if (fresh.length) { wait(0.5); return fresh.sort((a, b) => b.z - a.z)[0]; }
    const same = now.find((w) => w.pid === started.data?.pid);
    if (same && n > 4) return same;
    wait(0.5);
  }
  throw new Error(`${name} was started but showed no new window within 20 seconds. Open windows: ${windows().join("; ")}`);
}
function clipboard(text) {
  if (text === undefined) return __do("clipboard_read", { include_text: true }).data?.text ?? "";
  __do("clipboard_write", { text: String(text) });
}
function screen() { __do("get_desktop_state", { __keep_picture: true }); }

class Window {
  constructor(w) { this.id = w.window_id; this.pid = w.pid; this.title = w.title || ""; this.app = w.app_name || ""; this.z = w.z_index ?? 0; this.size = [w.width, w.height]; }
  toString() { return `"${this.title || this.app}"`; }
  get at() { __used[this.id] = this; return { pid: this.pid, window_id: this.id }; }
  __read(options) {
    const r = __do("get_window_state", { ...this.at, include_screenshot: false, ...options });
    const rows = (r.data.tree_markdown || "").split("\n").filter((l) => l.trim());
    return { id: r.data.snapshot_id, rows, cut: r.data.truncated || r.data.elements_complete === false };
  }
  // The window as text, one row for each part. A row that can be acted on starts with its number.
  look(find) {
    const r = this.__read();
    __seen[this.id] = r.rows;
    let rows = r.rows;
    if (find !== undefined) {
      const wanted = find instanceof RegExp ? (l) => find.test(l) : (l) => l.toLowerCase().includes(String(find).toLowerCase());
      rows = rows.filter(wanted);
    }
    const text = rows.map(__short).join("\n");
    const end = r.cut ? "\n(the driver cut this reading short)" : "";
    if (!r.rows.length) return "(this window gives no text: use picture() and points)";
    return (text || `(nothing matches ${find})`) + end;
  }
  // Attaches a picture of the window. Points in click({x, y}) are pixels of that picture.
  picture() { this.__framed = true; __do("get_window_state", { ...this.at, include_accessibility_tree: false, include_screenshot: true, max_image_dimension: 1600, __keep_picture: true }); }
  // The driver places a point only on a picture it has taken of the window.
  __frame() { if (!this.__framed) __do("get_window_state", { ...this.at, include_accessibility_tree: false, max_image_dimension: 1600 }); this.__framed = true; }
  __target(t) {
    if (t && typeof t === "object" && !(t instanceof RegExp)) { this.__frame(); return { x: t.x, y: t.y }; }
    if (typeof t === "number") {
      const shown = __seen[this.id], row = shown?.find((l) => __number(l) === t);
      if (!row) throw new Error(`there is no row ${t} in the last look() at ${this}`);
      // The window may have changed since: find the same row again, the second of two alike as the second.
      const nth = shown.filter((l) => __bare(l) === __bare(row)).indexOf(row), r = this.__read();
      const same = r.rows.filter((l) => __bare(l) === __bare(row))[nth]
        ?? (r.rows.length === shown.length ? r.rows.find((l) => __number(l) === t) : undefined);
      if (!same) throw new Error(`row ${t} of ${this} is gone: ${__short(row).trim()}. look() again`);
      return { element_token: `${r.id}:${__number(same)}` };
    }
    for (let n = 0; ; n++) {
      const r = this.__read(); __seen[this.id] ??= r.rows;
      const acts = r.rows.filter((l) => /\[\d+\]/.test(l));
      const label = (l) => [...l.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1]);
      let hit = t instanceof RegExp ? acts.filter((l) => t.test(l)) : acts.filter((l) => label(l).includes(t));
      if (!hit.length && typeof t === "string") hit = acts.filter((l) => l.toLowerCase().includes(t.toLowerCase()));
      const live = hit.filter((l) => !l.includes("[actions=[]]"));
      if (hit.length > 1 && live.length) hit = live;
      if (hit.length === 1) return { element_token: `${r.id}:${__number(hit[0])}` };
      if (hit.length > 1) throw new Error(`${hit.length} parts of ${this} match ${t}. Use its row number:\n${(__seen[this.id] = r.rows, hit).slice(0, 12).map((l) => __short(l).trim()).join("\n")}`);
      if (n === 6) throw new Error(`nothing to act on in ${this} matches ${t}`);
      wait(0.5);
    }
  }
  click(t, { button = "left", count = 1, keys } = {}) {
    const args = { ...this.at, ...this.__target(t), button, count, ...(keys ? { modifier: keys } : {}) };
    try { __input("click", args); } catch (e) {
      // An item of an open menu lies outside its window, so the pointer is refused there. Its own action works.
      if (!args.element_token || button !== "left" || count !== 1 || !/No click was sent/.test(e.message)) throw e;
      __do("click", args);
    }
    return this;
  }
  // Replaces what a field holds.
  fill(t, value) {
    try { __do("set_value", { ...this.at, ...this.__target(t), value: String(value) }); return this; } catch (e) {
      if (!String(e.message).startsWith("set_value:")) throw e;
    }
    return this.click(t).key("ctrl+a").type(value);
  }
  // Copies what is selected and returns it: the way to read a big table, whose cells look() leaves out.
  copy() { clipboard(""); this.key("ctrl+c"); wait(0.4); return clipboard(); }
  // Types at the caret, or into a part when one is given.
  type(text, t) { if (t !== undefined) this.click(t); __input("type_text", { ...this.at, text: String(text) }); return this; }
  key(...keys) { for (const key of keys) __input("press_key", { ...this.at, key }); return this; }
  menu(...path) { __do("invoke_menu", { ...this.at, path }); return this; }
  // Where a part is in the window's picture. Plain labels count too.
  __point(t) {
    if (t && typeof t === "object" && !(t instanceof RegExp)) { this.__frame(); return [t.x, t.y]; }
    const r = this.__read({ include_screenshot: true, max_image_dimension: 1600 }); this.__framed = true;
    const shown = __seen[this.id] ?? r.rows, wanted = typeof t === "number" ? __bare(shown.find((l) => __number(l) === t) ?? "") : t;
    const fits = r.rows.filter((l) => wanted instanceof RegExp ? wanted.test(l) : typeof t === "number" ? __bare(l) === wanted : l.includes(`"${wanted}"`));
    const place = fits.length === 1 && fits[0].match(/@\((-?\d+),(-?\d+)\)/);
    if (!place) throw new Error(`${fits.length} parts of ${this} with a place in it match ${t}`);
    return [Number(place[1]), Number(place[2])];
  }
  // Rests the pointer on a part, for what only shows then.
  hover(t) { const [x, y] = this.__point(t); __input("hover", { ...this.at, x, y }); return this; }
  drag(from, to) {
    const [a, b] = this.__point(from), [x, y] = this.__point(to);
    __input("drag", { ...this.at, from_x: a, from_y: b, to_x: x, to_y: y }); return this;
  }
  scroll(direction, amount = 5, t) { __input("scroll", { ...this.at, direction, amount, ...(t !== undefined ? this.__target(t) : {}) }); return this; }
  front() { __do("bring_to_front", this.at); return this; }
  waitFor(find, seconds = 10) {
    for (let n = 0; n <= seconds * 2; n++) {
      const text = this.look(find);
      if (!text.startsWith("(nothing matches") && !text.startsWith("(this window gives no text")) return text;
      wait(0.5);
    }
    throw new Error(`${this} did not show ${find} within ${seconds} seconds`);
  }
}

// What the call changed in the windows it touched, so the model sees the effect without asking.
function __changes(before) {
  const now = windows(), out = [], ids = new Set(now.map((w) => w.id));
  for (const w of now) if (!before[w.id]) { out.push(`new window: ${w}`); try { const r = w.__read(); __seen[w.id] = r.rows; out.push(...r.rows.slice(0, 25).map(__short), ...(r.rows.length > 25 ? [`... ${r.rows.length - 25} more rows`] : [])); } catch { /* it closed again */ } }
  for (const id in before) if (!ids.has(Number(id))) out.push(`closed window: ${before[id]}`);
  for (const id in __used) {
    if (!ids.has(Number(id)) || !__seen[id]) continue;
    const w = __used[id], old = new Set(__seen[id].map(__bare)); let r;
    try { r = w.__read(); } catch { continue; }
    const fresh = r.rows.filter((l) => !old.has(__bare(l)));
    const have = new Set(r.rows.map(__bare)), gone = __seen[id].filter((l) => !have.has(__bare(l)));
    if (fresh.length || gone.length) {
      __seen[id] = r.rows;
      const show = (rows, mark) => rows.slice(0, 25).map((l) => mark + " " + __short(l).trim()).concat(rows.length > 25 ? [`${mark} ... ${rows.length - 25} more`] : []);
      out.push(`changed in ${w}:`, ...show(gone, "-"), ...show(fresh, "+"));
    }
  }
  __used = {};
  return out.join("\n");
}
function __number(line) { const m = line.match(/\[(\d+)\]/); return m ? Number(m[1]) : -1; }
// A row without the notes that say what its kind says already.
function __short(line) {
  return line.replace(/ \[actions=\[[^\]]*\]\]/, "").replace(/ \(unlabelled [^)]*\)/, "").replace(/ \(closed menu, [^)]*\)/, " (closed)").replace(/ value="0\.0"/, "");
}
function __bare(line) { return line.replace(/\[\d+\]/, "").replace(/ @\(-?\d+,-?\d+\) \d+x\d+/, "").trim(); }
function __open() { const o = {}; for (const w of windows()) o[w.id] = String(w); return JSON.stringify(o); }
// Runs one call. A name made with const or let stays for the next call, and the last value is printed.
function __run(code) {
  const kept = code.replace(/^(const|let|class) (?=[\w$\[{])/gm, (m, word) => word === "class" ? m : "var ");
  let value;
  try { value = (0, eval)(kept); } catch (e) {
    if (!(e instanceof SyntaxError) || !/\bawait\b/.test(kept)) throw e;
    value = (0, eval)(kept.replace(/\bawait\s+/g, ""));
  }
  if (value !== undefined && value !== null && !(value instanceof Window) && typeof value !== "function") print(value);
}
