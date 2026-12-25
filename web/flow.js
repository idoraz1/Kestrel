// The flow builder: blocks one under another, branches side by side, and a chat to try it in.
"use strict";

/** The flow you're changing. It stays here when you look at another page, saved or not. */
let E = null;
const ONCE = 4294967295;
const newId = () => String(Date.now() * 100 + (newId.n = ((newId.n || 0) + 1) % 100));
const block = (kind, o = {}) => ({ id: newId(), do: kind, ...o });

/** Every block you can add: [kind, icon, name, about, its fields]. */
const PALETTE = [
  [N("Say"), [["message", "chat", N("Text message"), N("Send a text"), () => ({ text: "" })],
    ["menu", "ways", N("Message box"), N("A title and options, each with its own way on"), () => ({ title: "", body: "", footer: "", style: "poll", ways: [{ text: "", steps: [] }, { text: "", steps: [] }], again: T("Please choose one of the options."), other: [], save: "" })],
    ["ask", "help", N("Question"), N("Ask something and keep the answer"), () => ({ question: "", save: "", check: "text", again: "" })],
    ["file", "image", N("Photo or file"), N("Send something from this PC"), () => ({ path: "", caption: "" })],
    ["claude", "ai", N("Claude answers"), N("AI talks with them, following your instructions"), () => ({ instructions: "", turns: 3, person: [] })]]],
  [N("Decide"), [["if", "flow", N("Condition"), N("Go different ways, by what they wrote or answered"), () => ({ cases: [{ test: { if: "says", words: [] }, steps: [] }], other: [] })],
    ["hours", "clock", N("Opening hours"), N("One way when you're open, another when closed"), () => ({ from: 9, to: 18, days: [0, 1, 2, 3, 4], open: [], closed: [] })],
    ["wait", "timer", N("Wait"), N("Go on after minutes, hours or days"), () => ({ minutes: 60, stop_if_reply: false })]]],
  [N("Do"), [["notify", "bell", N("Notify me"), N("A notification on this PC"), () => ({ text: "" })],
    ["remind", "clock", N("Remind me"), N("A reminder on the chat"), () => ({ minutes: 60, text: "", unless_reply: false })],
    ["stage", "board", N("Move on the board"), N("Put the chat in a column"), () => ({ stage: "" })],
    ["note", "note", N("Write a note"), N("Add a line to the chat's private note"), () => ({ text: "" })],
    ["list", "tag", N("WhatsApp list"), N("Add the chat to one of your lists, or take it off"), () => ({ list: "", remove: false })],
    ["react", "smile", N("React"), N("An emoji on their last message"), () => ({ emoji: "👍" })],
    ["read", "two", N("Mark as read"), N("Blue ticks for what they wrote"), () => ({})],
    ["set", "key", N("Save a value"), N("Keep a text under a name"), () => ({ name: "", value: "" })],
    ["http", "web", N("Web request"), N("Ask another system and keep its answer"), () => ({ url: "", body: "", save: "", part: "" })]]],
  [N("Go on"), [["jump", "jump", N("Go to a block"), N("Back to the menu, for example"), () => ({ to: "0" })],
    ["run_flow", "flow", N("Another flow"), N("Continue in a different flow"), () => ({ flow: "0" })],
    ["hand_over", "hand", N("Hand over to me"), N("Tells you, and leaves the chat to you"), () => ({ text: "" })],
    ["stop", "stop", N("Stop"), N("End the flow here"), () => ({})]]],
];
const FACE = Object.fromEntries(PALETTE.flatMap(([, l]) => l).map(([k, ico, name]) => [k, [ico, name]]));
const OPS = [["is", N("is")], ["not", N("is not")], ["has", N("contains")], ["more", N("is more than")], ["less", N("is less than")], ["filled", N("is filled in")], ["empty", N("is empty")]];
/** Nothing comes after these. */
const ENDS = ["stop", "hand_over", "jump", "run_flow"];

/** The lists of blocks inside a block, with the name over each. */
function branches(s) {
  if (s.do === "menu") return s.ways.length ? [...s.ways.map((w) => [w.text || "…", w.steps]), [T("Something else"), s.other]] : [];
  if (s.do === "if") return [...s.cases.map((c) => [testText(c.test), c.steps]), [T("Otherwise"), s.other]];
  if (s.do === "hours") return [[T("Open"), s.open], [T("Closed"), s.closed]];
  if (s.do === "claude") return [[T("Goes on"), null], [T("Wants a person"), s.person]];
  return [];
}
const eachBlock = (steps, f) => { for (const s of steps) { f(s); for (const [, b] of branches(s)) if (b) eachBlock(b, f); } };
/** Where a block is: the list it's in, and its place there. */
function placeOf(id, steps = E.flow.steps) {
  const i = steps.findIndex((s) => s.id === id);
  if (i >= 0) return [steps, i];
  for (const s of steps) for (const [, b] of branches(s)) { const p = b && placeOf(id, b); if (p) return p; }
  return null;
}
const answersOf = (f) => { const out = []; eachBlock(f.steps, (s) => { const n = (["ask", "menu", "http"].includes(s.do) ? s.save : s.do === "set" ? s.name : "")?.trim(); if (n && !out.includes(n)) out.push(n); }); return out; };

function testText(t) {
  if (t.if === "says") return `${T("They wrote")} ${t.words.join(", ")}`;
  if (t.if === "answer") return `${t.name} ${T(OPS.find((o) => o[0] === t.op)?.[1] || "is")} ${["empty", "filled"].includes(t.op) ? "" : t.value}`;
  if (t.if === "stage") return `${T("Board")}: ${T(t.stage)}`;
  if (t.if === "in_list") return `${T("In the list")}: ${t.list}`;
  return T(t.if === "saved" ? "In my contacts" : "I'm away from the PC");
}
const fileName = (p) => (p || "").split(/[\\/]/).pop();
/** What a block says or does, in one line. */
function blockText(s) {
  switch (s.do) {
    case "message": case "note": case "notify": case "hand_over": return s.text;
    case "menu": return s.title.trim() || s.body;
    case "ask": return s.question + (s.save.trim() ? `  → {${s.save.trim()}}` : "");
    case "file": return [fileName(s.path), s.caption].filter(Boolean).join(" · ");
    case "claude": return s.instructions;
    case "if": return s.cases.map((c) => testText(c.test)).join(" / ");
    case "hours": return `${String(s.from).padStart(2, "0")}:00–${String(s.to).padStart(2, "0")}:00`;
    case "wait": return minutesText(s.minutes) + (s.stop_if_reply ? " · " + T("ends if they answer") : "");
    case "remind": return `${T("in")} ${minutesText(s.minutes)}: ${s.text}`;
    case "stage": return T(s.stage);
    case "list": return (s.remove ? "− " : "+ ") + s.list;
    case "react": return s.emoji;
    case "set": return `{${s.name}} = ${s.value}`;
    case "http": return s.url;
    case "jump": { const p = E && placeOf(s.to); const b = p && p[0][p[1]]; return b ? `${T(FACE[b.do][1])}${b.do === "jump" ? "" : ": " + blockText(b)}` : ""; }
    case "run_flow": return E?.flows.find((f) => f.id === s.flow)?.name || "";
    default: return "";
  }
}
function triggerText(f) {
  const t = f.trigger;
  if (t.on === "keywords") return `${T("They write")} ${t.words.join(", ")}`;
  if (t.on === "first") return t.days ? `${T("First message, or after")} ${t.days} ${T("quiet days")}` : T("Their first message ever");
  return T({ any: "Any message", missed_call: "A missed call", manual: "When I start it" }[t.on] || "Any message");
}

// ------------------------------------------------------------------ opening one

const blankFlow = (o = {}) => ({ id: "0", name: "", enabled: false, trigger: { on: "any" }, scope: "private", chats: [], again_hours: 12, stop_on_me: true, trusted: false, steps: [], ...o });
function startEditing(flow, o = {}) { E = { flow, was: o.fresh ? "" : JSON.stringify(flow), names: o.names || {}, flows: (autos?.flows || []).filter((f) => f.id !== flow.id), stages: autos?.stages || [], pane: { k: "start" }, undo: [], redo: [], problems: new Map(), zoom: 1 }; }
const unsaved = () => E && JSON.stringify(E.flow) !== E.was;
addEventListener("beforeunload", (e) => { if (unsaved()) e.preventDefault(); });

/** The page at #/ai/flow/<id>; "new" is one that was never saved. */
async function flowEditor(el) {
  const id = args[1] || "new";
  if (!E || (E.flow.id === "0" ? "new" : E.flow.id) !== id) {
    el.append(spin());
    if (!autos) autos = await api("/automations");
    if (id === "new") startEditing(blankFlow({ name: T("New flow") }), { fresh: true });
    else {
      const v = await go(() => ask("flow", { id }));
      if (!v) return goTo("ai/flows");
      startEditing(v.flow, { names: Object.fromEntries(v.chats.map((c) => [c.jid, c.name])) });
    }
    if (!el.isConnected) return;
  }
  el.closest(".page").classList.add("wideflow");
  const name = h("input.fname", { value: E.flow.name, dir: "auto", maxLength: 100, placeholder: T("Name"), "aria-label": T("Name"), oninput: () => { remember("name"); E.flow.name = name.value; changed(); } });
  E.ui = { name, canvas: h("div.canvas"), pane: h("aside.fpane"), state: h("span.small.muted"), undo: ib("undo", T("Undo"), undoFlow), redo: ib("redo", T("Redo"), redoFlow) };
  const zoom = (z) => { E.zoom = Math.min(1.4, Math.max(0.35, z)); E.ui.tree.style.zoom = E.zoom; };
  const fit = () => { const c = E.ui.canvas; E.ui.tree.style.zoom = 1; zoom(Math.min(1, (c.clientWidth - 30) / E.ui.tree.scrollWidth)); };
  fresh(el, h("div.flowed", null, h("header.head", null, ib("back", T("Back"), () => goTo("ai/flows")), name, E.ui.state, h("span.grow"), h("span.wide", null, E.ui.undo, E.ui.redo), btn(T("Try it"), () => showPane({ k: "try" })), btn(T("Save"), saveFlow, "p")),
    h("div.flowbody", null, h("div.cwrap", null, E.ui.canvas, h("div.zooms", null, ib("minus", T("Zoom out"), () => zoom(E.zoom / 1.2)), ib("screen", T("Fit"), fit), ib("plus", T("Zoom in"), () => zoom(E.zoom * 1.2)))), E.ui.pane)));
  paintFlow(); showPane(E.pane.k === "try" ? { k: "start" } : E.pane, narrow.matches); checkFlow();
  const root = E.ui.canvas;
  setTimeout(() => { if (root.isConnected && E.ui.tree.scrollWidth > root.clientWidth) root.scrollLeft = ((rtl() ? -1 : 1) * (E.ui.tree.scrollWidth - root.clientWidth)) / 2; });
}
addEventListener("keydown", (e) => {
  if (view !== "ai" || args[0] !== "flow" || !E?.ui?.canvas.isConnected || document.querySelector(".over")) return;
  const typing = e.target.matches?.("input,textarea,select"), ctrl = e.ctrlKey || e.metaKey;
  if (ctrl && e.code === "KeyS") { e.preventDefault(); saveFlow(); }
  else if (!typing && ctrl && e.code === "KeyZ") { e.preventDefault(); e.shiftKey ? redoFlow() : undoFlow(); }
  else if (!typing && ctrl && e.code === "KeyY") { e.preventDefault(); redoFlow(); }
  else if (!typing && (e.key === "Delete" || e.key === "Backspace") && E.pane.k === "block") { e.preventDefault(); dropBlock(E.pane.id); }
});

// ------------------------------------------------------------------ changing it

/** Keep what it was, for Undo. Typing in one field is one step. */
function remember(key) {
  if (key && E.key === key && Date.now() - E.at < 4000) { E.at = Date.now(); return; }
  E.key = key || ""; E.at = Date.now(); E.undo.push(JSON.stringify(E.flow)); E.redo = [];
  if (E.undo.length > 80) E.undo.shift();
}
function changed(all) { paintFlow(); if (all) showPane(E.pane, true); checkFlow(); }
const change = (f, key) => { remember(key); f(); changed(!key); };
function step(from, to) { if (!from.length) return; to.push(JSON.stringify(E.flow)); E.flow = JSON.parse(from.pop()); E.key = ""; E.ui.name.value = E.flow.name; if (E.pane.k !== "start" && !(E.pane.k === "block" && placeOf(E.pane.id))) E.pane = { k: "start" }; changed(true); }
const undoFlow = () => step(E.undo, E.redo), redoFlow = () => step(E.redo, E.undo);
const checkFlow = later(async () => {
  const e = E;
  if (!e?.ui?.canvas.isConnected) return;
  try { const r = await ask("flow_check", { flow: e.flow }); if (e !== E) return; e.problems = new Map(r.problems); paintFlow(); if (e.pane.k === "block" || e.pane.k === "start") { const w = e.ui.pane.querySelector(".why"); if (w) w.textContent = whyNot(e.pane.k === "start" ? "0" : e.pane.id); } } catch {}
}, 350);
const whyNot = (id) => (E.problems.has(id) ? T(E.problems.get(id)) : "");

function dropBlock(id) { const s = placeOf(id); if (!s) return; change(() => { s[0].splice(s[1], 1); E.pane = { k: "start" }; }); toast(T("Block deleted"), false, [T("Undo"), undoFlow]); }
function copyBlock(id) {
  const s = placeOf(id); if (!s) return;
  const c = JSON.parse(JSON.stringify(s[0][s[1]]));
  eachBlock([c], (b) => { b.id = newId(); });
  change(() => { s[0].splice(s[1] + 1, 0, c); E.pane = { k: "block", id: c.id }; });
}
/** Move a block to a gap: `list` and the place in it. Not into itself. */
function moveBlock(id, list, at) {
  const s = placeOf(id); if (!s) return;
  let inside = false;
  const look = (l) => { if (l === list) inside = true; for (const b of l) for (const [, x] of branches(b)) if (x) look(x); };
  for (const [, x] of branches(s[0][s[1]])) if (x) look(x);
  if (inside || (s[0] === list && (at === s[1] || at === s[1] + 1))) return;
  change(() => { const [b] = s[0].splice(s[1], 1); list.splice(s[0] === list && at > s[1] ? at - 1 : at, 0, b); E.pane = { k: "block", id }; });
}

async function saveFlow() {
  if (!E.flow.name.trim()) { E.ui.name.focus(); return toast(T("the flow needs a name"), true); }
  const e = E, r = await go(() => ask("flow_save", { flow: e.flow }));
  if (!r || e !== E) return r;
  const first = e.flow.id === "0";
  e.flow.id = r.id; e.flow.enabled = r.enabled; e.was = JSON.stringify(e.flow); e.problems = new Map(r.problems);
  autos = null;
  if (first) history.replaceState(null, "", "#/ai/flow/" + r.id), (args = ["flow", r.id]);
  paintFlow();
  toast(T(r.problems.length ? "Saved. It isn't finished yet, so it can't be turned on." : "Saved"), false, !r.problems.length && !r.enabled && e.flow.trigger.on !== "manual" ? [T("Turn it on"), () => { e.flow.enabled = true; saveFlow(); }] : null);
  return r;
}

// ------------------------------------------------------------------ the picture

function paintFlow() {
  if (!E?.ui) return;
  const f = E.flow, u = E.ui, start = E.problems.get("0");
  const card = (ico, name, text, o) => h("div.fcard" + (o.on ? ".on" : "") + (o.bad ? ".bad" : "") + (o.start ? ".start" : ""), { tabIndex: 0, role: "button", title: o.bad ? T(o.bad) : null, onclick: o.act, onkeydown: (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); o.act(); } }, draggable: !!o.id && !touch, ondragstart: (e) => { e.dataTransfer.setData("text/plain", o.id); e.dataTransfer.effectAllowed = "move"; setTimeout(() => u.tree.classList.add("moving")); }, ondragend: () => u.tree.classList.remove("moving") }, icon(ico), h("div.grow", null, h("div.fn", null, name), text && h("div.cut.small.muted.side", { dir: "auto" }, text)));
  const gap = (list, at) => {
    const over = (on) => (e) => { e.preventDefault(); g.classList.toggle("over", on); };
    const g = h("div.gap1" + (E.pane.k === "add" && E.pane.list === list && E.pane.at === at ? ".on" : ""), { ondragover: over(true), ondragleave: over(false), ondrop: (e) => { e.preventDefault(); moveBlock(e.dataTransfer.getData("text/plain"), list, at); } }, h("button", { type: "button", title: T("Add a block"), "aria-label": T("Add a block"), onclick: () => showPane({ k: "add", list, at }) }, icon("plus", true)));
    return g;
  };
  const over1 = (l) => { const s = l?.[l.length - 1], b = s && branches(s); return !!s && (ENDS.includes(s.do) || (b.length > 0 && b.every(([, x]) => over1(x)))); }; // nothing goes on from here
  const column = (list) => h("div.col" + (over1(list) ? ".ended" : ""), null, gap(list, 0), list.map((s, i) => {
    const [ico, name] = FACE[s.do] || ["dot", "Block"], b = branches(s);
    return [card(ico, T(name), blockText(s), { id: s.id, on: E.pane.k === "block" && E.pane.id === s.id, bad: E.problems.get(s.id), act: () => showPane({ k: "block", id: s.id }) }),
      b.length > 0 && h("div.fork" + (b.every(([, x]) => over1(x)) ? ".dead" : ""), null, b.map(([t, l]) => h("div.way", null, h("div.wname", { dir: "auto", title: t }, t), l ? column(l) : h("div.col.empty1")))), !ENDS.includes(s.do) && gap(list, i + 1)];
  }));
  const tree = h("div.tree", null, card("play", T("When it starts"), triggerText(f), { start: true, on: E.pane.k === "start", bad: start, act: () => showPane({ k: "start" }) }), column(f.steps));
  tree.style.zoom = E.zoom; u.tree?.replaceWith(tree); if (!u.tree) u.canvas.append(tree); u.tree = tree;
  if (!tree.isConnected) fresh(u.canvas, tree);
  u.state.textContent = E.problems.size ? T("Not finished") : unsaved() ? T("Not saved yet") : f.id === "0" ? "" : T(f.trigger.on === "manual" ? "Ready" : f.enabled ? "On" : "Off");
  u.undo.disabled = !E.undo.length; u.redo.disabled = !E.redo.length;
}

// ------------------------------------------------------------------ the pane at the side

function showPane(p, quiet) {
  E.pane = p;
  const el = E.ui.pane, top = quiet ? el.querySelector(".scroll")?.scrollTop : 0;
  const head = (title, ...end) => h("div.head", null, h("h3.grow", null, title), end, h("span.back", null, ib("x", T("Close"), () => el.classList.remove("open"))));
  const box = h("div.scroll");
  if (p.k === "add") fresh(el, head(T("Add a block")), fresh(box, PALETTE.map(([g, list]) => [h("div.cap", null, T(g)), list.map(([k, ico, name, about, make]) => line(ico, T(name), () => { const b = block(k, make()); change(() => { p.list.splice(p.at, 0, b); E.pane = { k: "block", id: b.id }; }); }, { small: T(about) }))])));
  else if (p.k === "block") {
    const s = placeOf(p.id), b = s && s[0][s[1]];
    if (!b) return showPane({ k: "start" });
    fresh(el, head(T(FACE[b.do]?.[1] || "Block"), ib("copy", T("Duplicate"), () => copyBlock(b.id)), ib("bin", T("Delete   (Del)"), () => dropBlock(b.id))),
      fresh(box, h("div.stack", null, blockFields(b), h("p.why.danger", null, whyNot(b.id)), h("div.row.wrap", null, s[1] > 0 && btn(T("Move up"), () => moveBlock(b.id, s[0], s[1] - 1)), s[1] < s[0].length - 1 && btn(T("Move down"), () => moveBlock(b.id, s[0], s[1] + 2))))));
  } else if (p.k === "try") { fresh(el, head(T("Try it")), box); tryFlow(box, el); }
  else fresh(el, head(T("When it starts")), fresh(box, h("div.stack", null, startFields(), h("p.why.danger", null, whyNot("0")))));
  if (p.k !== "try") el.append(box);
  if (top) box.scrollTop = top;
  if (!quiet) el.classList.add("open");
  paintFlow();
}

/** A text you type into the block. Names like {name} go where the cursor is. */
function typedIn(b, key, hint, o = {}) {
  const id = (b.id || "start") + key + (o.key || ""), f = h(o.rows ? "textarea.f" : "input.f", { value: b[key] ?? "", rows: o.rows, dir: o.dir || "auto", placeholder: hint || "", "aria-label": o.name || hint || "", oninput: () => { remember(id); b[key] = f.value; o.then?.(); changed(); } });
  return o.fields ? [f, fieldChips(f, answersOf(E.flow))] : f;
}
const label1 = (t) => h("div.small.muted.lab", null, T(t));
const pickOne1 = (list, value, set) => h("div.row.wrap", null, list.map(([v, t]) => h("button.chip" + (v === value ? ".on" : ""), { type: "button", "aria-pressed": String(v === value), onclick: () => change(() => set(v)) }, t)));
const toggle1 = (text, b, key, small) => swRow(T(text), b[key], async (v) => change(() => (b[key] = v)), small && T(small));
const wordsIn = (b, key) => { const f = h("input.f", { dir: "auto", value: b[key].join(", "), placeholder: T("e.g. price, hours, address"), "aria-label": T("Words"), oninput: () => { remember(key); b[key] = f.value.split(",").map((w) => w.trim()).filter(Boolean); changed(); } }); return f; };
function numberIn(b, key, min, max, name) { const f = h("input.f.num", { type: "number", min, max, value: b[key], "aria-label": T(name), oninput: () => { const n = Math.round(+f.value); if (f.value !== "" && n >= min && n <= max) { remember(key); b[key] = n; changed(); } } }); return f; }
function duration(b) {
  const unit = b.minutes >= 1440 && b.minutes % 1440 === 0 ? 1440 : b.minutes >= 60 && b.minutes % 60 === 0 ? 60 : 1;
  const f = h("input.f.num", { type: "number", min: 1, max: 999, value: b.minutes / unit, "aria-label": T("How long"), oninput: () => { const n = Math.round(+f.value); if (n >= 1 && n <= 999) { remember("minutes"); b.minutes = n * unit; changed(); } } });
  return h("div.row.wrap", null, f, [[1, N("minutes")], [60, N("hours")], [1440, N("days")]].map(([u, t]) => h("button.chip" + (u === unit ? ".on" : ""), { type: "button", onclick: () => change(() => (b.minutes = Math.max(1, Math.round(+f.value || 1)) * u)) }, T(t))));
}

function startFields() {
  const f = E.flow, t = f.trigger;
  const radio = (on, name, make) => h("label.row.radio", null, h("input", { type: "radio", name: "trigger", checked: t.on === on, onchange: () => change(() => (f.trigger = make())) }), T(name));
  const chosen = h("div.tags", null, f.chats.map((j) => h("button.tag", { type: "button", title: T("Remove"), onclick: () => change(() => (f.chats = f.chats.filter((x) => x !== j))) }, h("bdi", null, E.names[j] || chats.find((c) => c.jid === j)?.name || "+" + j.split("@")[0]), icon("x", true))));
  return [radio("any", "Any message", () => ({ on: "any" })), radio("keywords", "A message with certain words", () => ({ on: "keywords", words: [] })), radio("first", "Their first message", () => ({ on: "first", days: 14 })), radio("missed_call", "A missed call", () => ({ on: "missed_call" })), radio("manual", "Only when I start it", () => ({ on: "manual" })),
    t.on === "keywords" && [wordsIn(t, "words"), h("p.small.muted", null, T("Separate the words with commas. One of them is enough."))],
    t.on === "first" && [swRow(T("Also after they were quiet for a while"), t.days > 0, async (v) => change(() => (t.days = v ? 14 : 0))), t.days > 0 && h("div.row", null, numberIn(t, "days", 1, 365, "days"), T("days"))],
    t.on === "manual" ? h("p.small.muted", null, T("Start it from a chat: the note button at the top, then Start a flow. Agents can start it too."))
      : [label1("Where"), pickOne1([["private", T("Private chats")], ["all", T("Groups too")], ["chats", T("Only chosen chats")]], f.scope, (v) => (f.scope = v)),
        f.scope === "chats" && [chosen, btn(T("Choose chats…"), () => pickChats(T("Only chosen chats"), { chosen: f.chats.map((j) => ({ jid: j, name: E.names[j] || chats.find((c) => c.jid === j)?.name || "+" + j.split("@")[0] })), button: T("Done"), min: 0 }, (l) => { for (const c of l) E.names[c.jid] = c.name; change(() => (f.chats = l.map((c) => c.jid))); }))],
        label1("The same chat can start it again"), pickOne1([[0, T("Every time")], [12, T("After 12 hours")], [168, T("After a week")], [ONCE, T("Never")]], f.again_hours, (v) => (f.again_hours = v))],
    toggle1("Stop when I answer the chat myself", f, "stop_on_me"), h("hr"), toggle1("Send without asking me", f, "trusted"),
    h("p.small.muted", null, T(f.trusted ? "Its messages go out right away, also when agents need your approval." : S.agent_mode === "full_control" ? "Agents have full control, so its messages go out right away." : S.agent_mode === "approve" ? "Each message waits in the chat for your approval. Message boxes go as numbered lists, and files can't be sent." : "Agents are read only, so this flow can't send anything.")),
    h("p.small.muted", null, T("It always stops when they write \"stop\", and after a day without an answer."))];
}

function blockFields(b) {
  const list = E.lists || [];
  switch (b.do) {
    case "message": return [typedIn(b, "text", T("What to send"), { rows: 5, fields: true }), autos?.quick?.length > 0 && btn(T("Use a quick reply…"), (e) => menu(e, autos.quick.map((q) => ["bolt", "/" + q.shortcut, () => change(() => (b.text = q.text))])))];
    case "menu": {
      const max = boxLimit(b.style);
      return [autos?.boxes?.length > 0 && btn(T("Use a saved box…"), (e) => menu(e, autos.boxes.map((s) => ["box", s.name, () => change(() => { Object.assign(b, { title: s.title, body: s.body, footer: s.footer, style: s.style }); const picks = s.options.filter((o) => o.trim()); let keep = 0; b.ways.forEach((w, i) => { if (w.steps.length) keep = i + 1; }); const n = Math.max(picks.length, keep); while (b.ways.length < n) b.ways.push({ text: "", steps: [] }); b.ways.length = n; picks.forEach((p, i) => (b.ways[i].text = p)); })]))),
        typedIn(b, "title", T("Title (optional)")), typedIn(b, "body", T("Text"), { rows: 3, fields: true }), label1("Options, each with its own way on"),
        b.ways.map((w, i) => h("div.row", null, typedIn(w, "text", T("Option"), { key: b.id + i }), ib("x", T(w.steps.length ? "Remove, with the blocks under it" : "Remove"), () => change(() => b.ways.splice(i, 1))))), b.ways.length < max && btn("+ " + T("Add option"), () => change(() => b.ways.push({ text: "", steps: [] }))),
        typedIn(b, "footer", T("Small print (optional)")), label1("How the options are sent"), pickOne1(boxStyles(b.style), b.style, (v) => (b.style = v)),
        label1("When the answer isn't one of them, say once"), typedIn(b, "again", T("Please choose one of the options.")), label1("Keep the choice as (optional)"), typedIn(b, "save", T("e.g. topic")), label1("Preview"), boxPreview({ ...b, options: b.ways.map((w) => w.text) })];
    }
    case "ask": return [typedIn(b, "question", T("What to ask"), { rows: 3, fields: true }), label1("Keep the answer as"), typedIn(b, "save", T("e.g. email")), b.save.trim() && h("p.small.muted", null, `${T("In later blocks, write")} {${b.save.trim()}}`), label1("The answer must be"),
      pickOne1([["text", T("Anything")], ["number", T("A number")], ["email", T("An email")], ["phone", T("A phone number")], ["date", T("A date")], ["yes_no", T("Yes or no")]], b.check, (v) => (b.check = v)), b.check !== "text" && [label1("If it isn't, say (up to twice)"), typedIn(b, "again", T({ number: "Please answer with a number.", email: "That doesn't look like an email address. Please write it again.", phone: "That doesn't look like a phone number. Please write it again.", date: "Please write a date, like 24/12/2026.", yes_no: "Please answer yes or no." }[b.check]))]];
    case "file": return [btn(T(b.path ? "Choose another…" : "Choose a file…"), () => pickFiles({}, ([f]) => go(() => keepFile(f)).then((p) => p && change(() => (b.path = p))))), b.path && h("div.file", null, icon("file"), h("span.grow.cut", { dir: "auto" }, fileName(b.path))), label1("Caption (optional)"), typedIn(b, "caption", "", { rows: 2, fields: true, name: T("Caption (optional)") })];
    case "claude": return [typedIn(b, "instructions", T("Who you are, the facts it may use, and how to answer"), { rows: 9, fields: true }), label1("Answer up to this many messages"), numberIn(b, "turns", 1, 30, "Answer up to this many messages"), h("p.small.muted", null, T("Claude sees the last 20 messages of the chat. When they ask for a person, or it can't help, the flow takes the side branch."))];
    case "if": return [b.cases.map((c, i) => h("div.card.slim", null, h("div.row", null, h("b.grow", null, `${T("Way")} ${i + 1}`), b.cases.length > 1 && ib("x", T("Remove"), () => change(() => b.cases.splice(i, 1)))), testFields(c, b.id + i))), b.cases.length < 8 && btn("+ " + T("Another way"), () => change(() => b.cases.push({ test: { if: "says", words: [] }, steps: [] }))), h("p.small.muted", null, T("The first one that's true is taken. If none is, it goes to Otherwise."))];
    case "hours": return [h("div.row", null, T("From"), numberIn(b, "from", 0, 23, "From"), T("to"), numberIn(b, "to", 0, 23, "to")), label1("Open on"), h("div.row.wrap", null, [N("Sun"), N("Mon"), N("Tue"), N("Wed"), N("Thu"), N("Fri"), N("Sat")].map((t, d) => h("button.chip" + (b.days.includes(d) ? ".on" : ""), { type: "button", "aria-pressed": String(b.days.includes(d)), onclick: () => change(() => (b.days = b.days.includes(d) ? b.days.filter((x) => x !== d) : [...b.days, d])) }, T(t))))];
    case "wait": return [duration(b), toggle1("End the flow if they write in the meantime", b, "stop_if_reply"), h("p.small.muted", null, T("For follow-ups: they only get the next message if they didn't answer."))];
    case "list": if (!E.lists) ask("marks").then((m) => { E.lists = m.lists.map((l) => l.name); if (E.pane.id === b.id) showPane(E.pane, true); }).catch(() => {}); return [pickOne1(list.map((n) => [n, n]), b.list, (v) => (b.list = v)), typedIn(b, "list", T("List name")), toggle1("Take the chat off this list instead", b, "remove")];
    case "stage": return pickOne1(E.stages.map((s) => [s, T(s)]), b.stage, (v) => (b.stage = v));
    case "note": return typedIn(b, "text", T("What to write down"), { rows: 3, fields: true });
    case "notify": return typedIn(b, "text", T("What the notification says"), { rows: 3, fields: true });
    case "hand_over": return [h("p.small.muted", null, T("The flow ends, you get a notification, and flows leave this chat alone for two hours.")), typedIn(b, "text", T("What the notification says"), { rows: 3, fields: true })];
    case "set": return [typedIn(b, "name", T("Name, e.g. plan")), typedIn(b, "value", T("Value"), { rows: 2, fields: true })];
    case "remind": return [label1("After"), duration(b), typedIn(b, "text", T("Remind me to…"), { rows: 2, fields: true }), toggle1("Only if they don't answer by then", b, "unless_reply")];
    case "react": return h("div.row", null, h("span.big2", null, b.emoji), btn(T("Choose an emoji…"), () => anyEmoji(T("React"), (x) => change(() => (b.emoji = x)))));
    case "http": return [label1("Address"), typedIn(b, "url", "https://", { dir: "ltr", fields: true }), label1("Data to send as JSON (empty: only ask)"), typedIn(b, "body", '{"name": "{name}"}', { rows: 3, dir: "ltr", fields: true }), label1("Keep the answer as"), typedIn(b, "save", T("e.g. state")), label1("Only this part of a JSON answer (optional)"), typedIn(b, "part", "order.status", { dir: "ltr" }), h("p.small.muted", null, T("What you put here goes to that address."))];
    case "jump": { const others = []; eachBlock(E.flow.steps, (s) => { if (s.id !== b.id) others.push(s); }); return others.length ? others.map((s) => line(b.to === s.id ? "check" : FACE[s.do]?.[0] || "dot", T(FACE[s.do]?.[1] || "Block"), () => change(() => (b.to = s.id)), { small: s.do === "jump" ? "" : blockText(s) })) : h("p.muted", null, T("There's no other block yet.")); }
    case "run_flow": return E.flows.length ? E.flows.map((f) => h("label.row.radio", null, h("input", { type: "radio", name: "flow", checked: b.flow === f.id, onchange: () => change(() => (b.flow = f.id)) }), h("bdi", null, f.name))) : h("p.muted", null, T("There's no other flow yet."));
    default: return h("p.muted", null, T("Nothing to set here."));
  }
}

function testFields(c, key) {
  const t = c.test, answers = answersOf(E.flow), set = (v) => { c.test = { says: { if: "says", words: [] }, answer: { if: "answer", name: answers[0] || "", op: "is", value: "" }, saved: { if: "saved" }, stage: { if: "stage", stage: "" }, in_list: { if: "in_list", list: "" }, away: { if: "away" } }[v]; };
  return [pickOne1([["says", T("They wrote")], ["answer", T("An answer")], ["saved", T("In my contacts")], ["stage", T("Board")], ["in_list", T("In a list")], ["away", T("I'm away from the PC")]], t.if, set),
    t.if === "says" && wordsIn(t, "words"), t.if === "stage" && pickOne1(E.stages.map((s) => [s, T(s)]), t.stage, (v) => (t.stage = v)), t.if === "in_list" && typedIn(t, "list", T("List name"), { key }),
    t.if === "answer" && [answers.length ? pickOne1(answers.map((a) => [a, `{${a}}`]), t.name, (v) => (t.name = v)) : h("p.small.muted", null, T("Ask a question first: its answer shows here.")), pickOne1(OPS.map(([o, n]) => [o, T(n)]), t.op, (v) => (t.op = v)), !["empty", "filled"].includes(t.op) && typedIn(t, "value", T("Value"), { key })]];
}

// ------------------------------------------------------------------ trying it

const SIM = { file: ["image", N("Sends")], claude: ["ai", N("Claude writes an answer here")], list_on: ["tag", N("Adds to the list")], list_off: ["tag", N("Takes off the list")], stage: ["board", N("Moves on the board")], note: ["note", N("Notes")], remind: ["clock", N("Reminds you")], notify: ["bell", N("Notifies you")], react: ["smile", N("Reacts")], read: ["two", N("Marks as read")], http: ["web", N("Would ask")], save: ["key", ""], flow: ["flow", N("Goes on in the other flow")], hand_over: ["hand", N("Hands the chat over to you")], missed: ["phone", N("They called, and you didn't answer")], manual: ["play", N("You start it")], answered: ["check", N("They answered, so the flow ends")], waits: ["timer", N("Waits")], over: ["check", N("The flow ends here")] };
/** A pretend chat: the same machine, but nothing is sent. */
function tryFlow(box, el) {
  const log = h("div.simlog"), foot = h("div.simfoot");
  let state = {};
  const turn = async (o = {}) => {
    const r = await go(() => ask("flow_try", { flow: E.flow, run: state.run, now: state.now, name: (S.name || "").split(" ")[0], ...o }));
    if (!r || !log.isConnected) return;
    state = r;
    for (const l of r.lines) {
      if (l.k === "info") { const [ico, t] = SIM[l.what] || ["dot", l.what], extra = l.what === "waits" ? minutesText(l.minutes) : l.what === "remind" ? `${l.text} (${minutesText(l.minutes)})` : l.text; log.append(h("div.siminfo", null, icon(ico, true), h("span", { dir: "auto" }, l.what === "waits" || l.what === "http" ? `${T(t)} ${extra}` : t && extra ? `${T(t)}: ${extra}` : t ? T(t) : extra))); }
      else log.append(h("div.r" + (l.k === "theirs" ? "" : ".me"), null, l.k === "box" ? boxPreview(l.box, (x) => state.waits === "reply" && turn({ say: x })) : h("div.m", null, h("div.txt", { dir: "auto" }, rich(l.text)))));
    }
    const t = h("input.f", { dir: "auto", placeholder: T("Write as them…"), "aria-label": T("Write as them…"), onkeydown: (e) => { if (e.key === "Enter" && t.value.trim() && !e.isComposing) { const v = t.value.trim(); t.value = ""; turn({ say: v }); } } });
    fresh(foot, r.over ? btn(T("Start again"), again, "p") : [r.waits === "time" && btn(T("Skip the wait"), () => turn({ skip: true })), t, ib("send", T("Send"), () => { if (t.value.trim()) turn({ say: t.value.trim() }); })]);
    if (!r.over && !touch) t.focus({ preventScroll: true });
    box.scrollTop = box.scrollHeight;
  };
  const again = () => { state = {}; fresh(log); turn(); };
  fresh(box, h("p.small.muted.pad", null, T("Nothing is sent. You play the other side.")), log);
  el.append(box, foot);
  if (!E.flow.steps.length) return void fresh(log, empty(T("Add the first block.")));
  again();
}

// ------------------------------------------------------------------ ready-made flows

const FLOW_TEMPLATES = [
  ["ways", N("Welcome menu"), N("Greets new people and sends each one the right way")], ["event", N("Book an appointment"), N("Asks for a day and a time, then tells you")], ["person", N("Collect details"), N("Name, email and what they need, straight to your board")],
  ["clock", N("Closed: take a message"), N("Answers outside opening hours and keeps their message")], ["ai", N("Claude answers questions"), N("AI help from your own text, and you when it's needed")], ["phone", N("Missed call"), N("Writes to people whose call you missed")],
  ["timer", N("Follow up"), N("Two friendly nudges, until they answer")], ["web", N("Order status"), N("Looks an order up in your own system")], ["star", N("Ask for feedback"), N("Good marks get a thank you, bad ones reach you")],
];
function flowTemplate(i) {
  const say = (text) => block("message", { text }), q = (question, save, check = "text") => block("ask", { question, save, check, again: "" }), tell = (text) => block("notify", { text }), over = (text) => block("hand_over", { text }), put = (stage) => block("stage", { stage });
  const ways = (title, body, save, list, other = []) => block("menu", { title, body, footer: "", style: "poll", ways: list.map(([text, steps]) => ({ text, steps })), again: T("Please choose one of the options."), other, save });
  const words = (...w) => ({ on: "keywords", words: w }), wait = (d) => block("wait", { minutes: d * 1440, stop_if_reply: true });
  const o = [
    () => ({ trigger: { on: "first", days: 14 }, steps: [ways(T("{greeting} {name}, how can we help?"), T("Choose one and we'll take it from there."), T("topic"), [[T("Prices"), [say(T("Our prices: …"))]], [T("Opening hours"), [say(T("We're open Sunday to Thursday, 9:00–18:00."))]], [T("Talk to a person"), [say(T("Of course. We'll be with you soon.")), over(T("{name} wants to talk"))]]], [over("{message}")]), say(T("Anything else? Just write here."))] }),
    () => ({ trigger: words("book", "appointment", "תור", "לקבוע"), steps: [say(T("Happy to book you in, {name}!")), q(T("Which day suits you? For example 24/12"), T("day"), "date"), ways(T("What time of day?"), "", T("time"), [[T("Morning"), []], [T("Noon"), []], [T("Evening"), []]]), say(T("Thanks! You asked for {day}, {time}. We'll confirm shortly.")), put("New"), tell(T("Appointment: {day}, {time}"))] }),
    () => ({ trigger: words("info", "details", "פרטים", "מידע"), steps: [q(T("Gladly! What's your full name?"), T("name")), q(T("Thanks {name}. What's your email?"), T("email"), "email"), q(T("What do you need?"), T("need")), say(T("Got it, {name}. We'll get back to you today.")), put("New"), tell(T("New: {name}, {email}. {need}"))] }),
    () => ({ steps: [block("hours", { from: 9, to: 18, days: [0, 1, 2, 3, 4], open: [block("stop")], closed: [q(T("Hi {name}, we're closed right now. Leave a message and we'll answer when we open."), T("message left")), say(T("Thank you, we got it.")), block("note", { text: "{message}" }), tell(T("Message left: {message}"))] })] }),
    () => ({ steps: [block("claude", { instructions: T("Answer questions about my business. Use only these facts:\n• Opening hours: …\n• Address: …\n• Prices: …\nIf the answer isn't here, a person takes over."), turns: 6, person: [say(T("Let me get someone for you.")), over("{message}")] })] }),
    () => ({ trigger: { on: "missed_call" }, steps: [say(T("Hi {name}, sorry I missed your call.")), ways(T("How would you like to go on?"), "", "", [[T("Call me back"), [say(T("I'll call you as soon as I can.")), block("remind", { minutes: 60, text: T("Call {name} back"), unless_reply: false })]], [T("I'll write here"), [say(T("Great, go ahead."))]]])] }),
    () => ({ trigger: { on: "manual" }, again_hours: 0, steps: [put("Waiting for them"), wait(2), say(T("Hi {name}, just checking you saw my last message.")), wait(4), say(T("Hi {name}, should I keep this open for you?")), wait(3), tell(T("{name} didn't answer the follow-ups"))] }),
    () => ({ trigger: words("order", "הזמנה", "משלוח"), again_hours: 0, steps: [q(T("What's your order number?"), T("order"), "number"), block("http", { url: `https://example.com/orders?id={${T("order")}}`, body: "", save: T("state"), part: "status" }), block("if", { cases: [{ test: { if: "answer", name: T("state"), op: "filled", value: "" }, steps: [say(T("Your order {order} is: {state}"))] }], other: [say(T("I couldn't find that order. Someone will check it for you.")), over(T("Order {order} not found"))] })] }),
    () => ({ trigger: { on: "manual" }, again_hours: 0, steps: [ways(T("How was it, {name}?"), T("Your answer helps us improve."), T("mark"), [[T("Great 😀"), [say(T("So happy to hear! A short review helps us a lot: …"))]], [T("Okay 🙂"), [q(T("Thanks! What could be better?"), T("feedback")), say(T("Thank you, we'll work on it."))]], [T("Not good 🙁"), [q(T("We're sorry. What went wrong?"), T("feedback")), say(T("Thank you for telling us. We'll be in touch.")), over(T("Bad feedback: {feedback}"))]]])] }),
  ][i]();
  return blankFlow({ name: T(FLOW_TEMPLATES[i][1]), ...o });
}
function newFlow() {
  const open = (f) => { close(); const start = () => { startEditing(f, { fresh: true }); goTo("ai/flow/new"); }; unsaved() && E.flow.id === "0" ? sure(T("Discard the flow you didn't save?"), E.flow.name, T("Discard"), start) : start(); };
  const close = dialog(T("New flow"), [line("plus", T("Start from scratch"), () => open(blankFlow({ name: T("New flow") }))), FLOW_TEMPLATES.map(([ico, name, about], i) => line(ico, T(name), () => open(flowTemplate(i)), { small: T(about) }))], []);
}
