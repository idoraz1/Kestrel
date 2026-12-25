// Kestrel in a browser. Plain JavaScript in plain files, no build step; they share one scope.
// Everything other people wrote reaches the page as text nodes (`h` never parses HTML), so a
// message can't run anything here.
//
//   base.js      elements, icons, language, the server, dialogs and menus
//   he.js        the Hebrew texts
//   emoji.js     the emoji and their names
//   list.js      the list of chats, new chats, contacts and groups
//   chat.js      one conversation
//   compose.js   writing
//   media.js     the viewer, the send screen, the camera, voice messages
//   info.js      a chat's details, and managing groups
//   pages.js     calls, status, channels, communities, starred messages
//   ai.js        Claude, quick replies, boxes, the board, rules, agents
//   flow.js      building flows
//   settings.js  settings
//   app.js       signing in, live updates, the frame; loaded last
"use strict";

// ------------------------------------------------------------------ small tools

const $app = document.getElementById("app");
const touch = matchMedia("(pointer: coarse)").matches;
const narrow = matchMedia("(max-width: 760px)");

/** An element: h("button.b.p", {onclick}, "Send") */
function h(what, props, ...kids) {
  const [tag, ...cls] = what.split(".");
  const el = document.createElement(tag || "div");
  if (cls.length) el.className = cls.join(" ");
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "style") for (const [p, x] of Object.entries(v)) p.startsWith("--") ? el.style.setProperty(p, x) : (el.style[p] = x);
    else if (k in el && !k.startsWith("aria") && k !== "list") el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  add(el, kids);
  return el;
}
function add(el, kids) {
  for (const k of [kids].flat(Infinity)) if (k != null && k !== false && k !== true && k !== "") el.append(k);
  return el;
}
const fresh = (el, ...kids) => { el.replaceChildren(); return add(el, kids); };
const uniq = (list, key) => { const seen = new Set(); return list.filter((x) => !seen.has(key(x)) && seen.add(key(x))); };
const now = () => Math.floor(Date.now() / 1000);

const ICONS = {
  chat: "M4 5h16v11H9l-5 4z", ai: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM19 16v4M17 18h4",
  robot: "M5 9h14v10H5zM12 9V5M9 13v2M15 13v2M2 13v3M22 13v3", gear: "M12 9a3 3 0 100 6 3 3 0 000-6zM12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2",
  search: "M11 4a7 7 0 100 14 7 7 0 000-14zM16 16l4.5 4.5", back: "M15 5l-7 7 7 7", next: "M9 5l7 7-7 7", more: "M12 5v.01M12 12v.01M12 19v.01", send: "M4 12L20 4l-5 16-3.5-6.5z",
  clip: "M20 11l-8.5 8.5a5 5 0 01-7-7L13 4a3.3 3.3 0 014.7 4.7l-8.5 8.4a1.7 1.7 0 01-2.4-2.4L14 7.5", mic: "M12 3a3 3 0 00-3 3v6a3 3 0 006 0V6a3 3 0 00-3-3zM5 11a7 7 0 0014 0M12 18v3",
  x: "M5 5l14 14M19 5L5 19", reply: "M10 6L4 12l6 6M4 12h10a6 6 0 016 6", copy: "M9 9h11v11H9zM5 15H4V4h11v1", forward: "M14 6l6 6-6 6M20 12H10a6 6 0 00-6 6",
  star: "M12 3l2.7 5.8 6.3.8-4.6 4.3 1.2 6.3L12 17l-5.6 3.2 1.2-6.3L3 9.6l6.3-.8z", edit: "M4 20l1-4L16 5l3 3L8 19z", bin: "M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13", save: "M12 4v11M7 11l5 5 5-5M4 20h16",
  down: "M6 9l6 6 6-6", up: "M6 15l6-6 6 6", pin: "M9 4h6l-1 6 4 4H6l4-4zM12 14v6", mute: "M4 10v4h3l5 4V6L7 10zM16 9l5 6M21 9l-5 6", archive: "M4 5h16v4H4zM5 9v10h14V9M10 13h4", dot: "M12 7a5 5 0 100 10 5 5 0 000-10z",
  play: "M8 5l11 7-11 7z", pause: "M8 5v14M16 5v14", file: "M6 3h8l4 4v14H6zM14 3v4h4", clock: "M12 3a9 9 0 100 18 9 9 0 000-18zM12 7v5l3 2", bell: "M6 17V11a6 6 0 0112 0v6l2 2H4zM10 21h4", note: "M5 4h14v12l-4 4H5zM15 20v-4h4M8 9h8M8 13h5",
  flow: "M5 4h6v5H5zM13 15h6v5h-6zM8 9v4h8v2", one: "M5 12l4 4L19 6", two: "M2 12l4 4L16 6M10 14l2 2L22 6", stop: "M7 7h10v10H7z", plus: "M12 5v14M5 12h14", minus: "M5 12h14", sound: "M4 10v4h3l5 4V6L7 10zM16 9a4 4 0 010 6",
  phone: "M6 3h3l2 5-2.500 1.500a11 11 0 006 6L16 13l5 2v3a3 3 0 01-3 3A15 15 0 013 6a3 3 0 013-3z", video: "M3 7h12v10H3zM15 11l6-3.500v9L15 13z",
  status: "M12 8a4 4 0 100 8 4 4 0 000-8zM8.500 3.700a9 9 0 017 0M19.500 7.300a9 9 0 011 7M17.500 19a9 9 0 01-6 2M7 19.500A9 9 0 013 13M3.500 9A9 9 0 015.500 6",
  channel: "M4 10v4h3l8 4V6l-8 4zM18 9.500a4 4 0 010 5M8 14l1 5h2.500", community: "M12 5a2.500 2.500 0 100 5 2.500 2.500 0 000-5zM7.500 18v-1.500a4.500 4.500 0 019 0V18zM5 8a2 2 0 100 4M19 8a2 2 0 110 4M2.500 17v-1a3 3 0 012.500-2.500M21.500 17v-1a3 3 0 00-2.500-2.500",
  person: "M12 4a4 4 0 100 8 4 4 0 000-8zM4 20a8 8 0 0116 0z", people: "M9 5a3.500 3.500 0 100 7 3.500 3.500 0 000-7zM2.500 19a6.500 6.500 0 0113 0zM16 5.500a3.200 3.200 0 010 6M18 14a6 6 0 013.500 5",
  add: "M10 5a3.500 3.500 0 100 7 3.500 3.500 0 000-7zM3.500 19a6.500 6.500 0 0113 0zM19 8v6M16 11h6", lock: "M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 017 0v3", unlock: "M6 11h12v9H6zM8.500 11V7a3.500 3.500 0 016.800-1",
  camera: "M4 8h4l1.500-2.500h5L16 8h4v11H4zM12 10a3.500 3.500 0 100 7 3.500 3.500 0 000-7z", image: "M4 5h16v14H4zM4 16l5-5 4 4 2.500-2.500L20 17M15 9v.01", poll: "M5 20V10M12 20V4M19 20v-7",
  event: "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4", place: "M12 21c-4-4.500-7-7.500-7-11a7 7 0 0114 0c0 3.500-3 6.500-7 11zM12 7.500a2.500 2.500 0 100 5 2.500 2.500 0 000-5z",
  smile: "M12 3a9 9 0 100 18 9 9 0 000-18zM8 14a4.500 4.500 0 008 0M9 9.500v.01M15 9.500v.01", sticker: "M5 4h14v10l-6 6H5zM13 20v-6h6", bolt: "M13 3L5 14h6l-1 7 8-11h-6z",
  box: "M4 5h16v14H4zM7 9h10M7 12h6M7 15.500h3M13 15.500h4", link: "M10 14a4 4 0 005.700 0l3-3a4 4 0 00-5.700-5.700L12 6.500M14 10a4 4 0 00-5.700 0l-3 3a4 4 0 005.700 5.700l1-1.200", out: "M10 4H5v16h5M14 8l4 4-4 4M18 12H9",
  block: "M12 3a9 9 0 100 18 9 9 0 000-18zM6 6l12 12", flag: "M5 21V4h11l-1.500 4L16 12H5", timer: "M12 6a7.500 7.500 0 100 15 7.500 7.500 0 000-15zM12 10v4l2.500 1.500M10 3h4",
  eye: "M2.500 12S6 5.500 12 5.500 21.500 12 21.500 12 18 18.500 12 18.500 2.500 12 2.500 12zM12 9a3 3 0 100 6 3 3 0 000-6z", check: "M5 5h14v14H5zM8.500 12l2.500 2.500 4.500-5", list: "M9 6h11M9 12h11M9 18h11M4.500 6v.01M4.500 12v.01M4.500 18v.01",
  tag: "M4 4h8l8 8-8 8-8-8zM8.500 8.500v.01", board: "M4 4h4.500v16H4zM10 4h4.500v10H10zM16 4h4v13h-4z", drag: "M9 6v.01M15 6v.01M9 12v.01M15 12v.01M9 18v.01M15 18v.01",
  web: "M12 3a9 9 0 100 18 9 9 0 000-18zM3 12h18M12 3c3 3 3.500 6 3.500 9s-.5 6-3.500 9c-3-3-3.500-6-3.500-9S9 6 12 3z", hand: "M7 12V6.500a1.500 1.500 0 013 0V11V4.500a1.500 1.500 0 013 0V11V5.500a1.500 1.500 0 013 0V12V8.500a1.500 1.500 0 013 0V15a6 6 0 01-6 6h-1.500a6 6 0 01-5-2.500L4 14.500a1.500 1.500 0 012.500-1.500L7 13.500",
  ways: "M12 3v6M12 9L6 14v6M12 9l6 5v6", crop: "M7 2v15h15M2 7h15v15", rotate: "M5 12a7 7 0 107-7H8M11 2L8 5l3 3", undo: "M8 5L4 9l4 4M4 9h10a5.500 5.500 0 010 11h-3", redo: "M16 5l4 4-4 4M20 9H10a5.500 5.500 0 000 11h3", text: "M5 6V4h14v2M12 4v16M9 20h6",
  screen: "M3 4h18v12H3zM8 20h8M12 16v4", keys: "M2.500 6h19v12h-19zM6 10v.01M10 10v.01M14 10v.01M18 10v.01M7 14h10", help: "M12 3a9 9 0 100 18 9 9 0 000-18zM9.500 9.500a2.500 2.500 0 113.500 2.300c-.7.400-1 .9-1 1.700M12 16.500v.01",
  shield: "M12 3l7.500 3v5.500c0 4.500-3 8-7.500 9.500-4.500-1.500-7.500-5-7.500-9.500V6z", disk: "M4 7c0-2 3.500-3 8-3s8 1 8 3-3.500 3-8 3-8-1-8-3zM4 7v10c0 2 3.500 3 8 3s8-1 8-3V7M4 12c0 2 3.500 3 8 3s8-1 8-3",
  key: "M8 11a4 4 0 100 8 4 4 0 000-8zM11 12.500L19 4.500M16 7.500l2.500 2.500", info: "M12 3a9 9 0 100 18 9 9 0 000-18zM12 11v5M12 8v.01", coffee: "M5 9h12v6a5 5 0 01-5 5h-2a5 5 0 01-5-5zM17 10h1.500a2.500 2.500 0 010 5H17M8 3v3M12 3v3",
  real: "M12 3l2.300 2 3-.2.7 3 2.500 1.700-1.200 2.500 1.200 2.500-2.500 1.700-.7 3-3-.2L12 21l-2.300-2-3 .2-.7-3-2.500-1.700 1.200-2.500L3.500 9.500 6 7.800l.7-3 3 .2zM8.500 12l2.500 2.500 4.500-5",
  save_mark: "M7 4h10v16l-5-4-5 4z", repeat: "M5 11a7 7 0 0112-4l2 2M19 4v5h-5M19 13a7 7 0 01-12 4l-2-2M5 20v-5h5", jump: "M5 5v8a4 4 0 004 4h10M15 13l4 4-4 4", refresh: "M19 12a7 7 0 11-2-5l2 2M19 4v5h-5", zoom: "M11 4a7 7 0 100 14 7 7 0 000-14zM16 16l4.500 4.500M11 8v6M8 11h6", away: "M12 6a7.500 7.500 0 100 15 7.500 7.500 0 000-15zM9.500 11h5l-5 5h5M3 5l3-2.500M21 5l-3-2.500",
};
const FLIP = ["back", "next", "send", "reply", "forward", "out", "jump", "undo", "redo"];
function icon(name, small) {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"), p = document.createElementNS(s.namespaceURI, "path");
  s.setAttribute("viewBox", "0 0 24 24"); s.setAttribute("class", (small ? "i s" : "i") + (FLIP.includes(name) ? " flip" : "")); s.setAttribute("aria-hidden", "true");
  p.setAttribute("d", ICONS[name] || ICONS.dot); s.append(p);
  return s;
}
const ib = (name, tip, onclick, on) => h("button.ib" + (on ? ".on" : ""), { type: "button", title: tip, "aria-label": tip, onclick }, icon(name));
const btn = (text, onclick, cls) => h("button.b" + (cls ? "." + cls : ""), { type: "button", onclick }, text);

/** Holding a finger still opens the menu (not every phone sends "contextmenu" for it). */
let tapEnds = 0;
addEventListener("click", (e) => { if (Date.now() < tapEnds) { e.preventDefault(); e.stopPropagation(); } }, true);
function hold(f) {
  let t, x, y, held;
  const stop = () => { clearTimeout(t); if (held) tapEnds = Date.now() + 300; held = false; };
  return {
    onpointerdown: (e) => {
      stop();
      if (e.pointerType !== "touch") return;
      [x, y] = [e.clientX, e.clientY];
      t = setTimeout(() => { held = true; if (!menuEl) f({ type: "contextmenu", clientX: x, clientY: y, currentTarget: null, preventDefault() {}, stopPropagation() {} }); }, 480);
    },
    onpointermove: (e) => { if (Math.hypot(e.clientX - x, e.clientY - y) > 10) stop(); },
    onpointerup: stop, onpointercancel: stop,
  };
}

const later = (f, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => f(...a), ms); }; };

// ------------------------------------------------------------------ language

let lang = "en";
const T = (s) => (lang === "he" && HE[s]) || s;
/** Marks a text that T() shows later, so its Hebrew is looked for too (see tools/web_texts.py). */
const N = (s) => s;
/** Errors come from the server in English, some as "what failed: why". */
function Tany(s) {
  if (lang !== "he" || HE[s]) return T(s);
  const i = s.indexOf(": ");
  return i > 0 && HE[s.slice(0, i)] ? T(s.slice(0, i)) + ": " + Tany(s.slice(i + 2)) : s;
}
const rtl = () => lang === "he";
function setLang(l) {
  lang = l === "he" ? "he" : "en";
  document.documentElement.lang = lang;
  document.documentElement.dir = lang === "he" ? "rtl" : "ltr";
}

const loc = () => (lang === "he" ? "he-IL" : undefined);
const day = (ts) => { const d = new Date(ts * 1000); d.setHours(0, 0, 0, 0); return d.getTime(); };
const clock = (ts) => new Date(ts * 1000).toLocaleTimeString(loc(), { hour: lang === "he" ? "2-digit" : "numeric", minute: "2-digit" });
function dayName(ts) {
  const ago = Math.round((day(Date.now() / 1000) - day(ts)) / 864e5), d = new Date(ts * 1000);
  if (ago === 0) return T("Today");
  if (ago === 1) return T("Yesterday");
  if (ago === -1) return T("Tomorrow");
  return ago > 0 && ago < 7 ? d.toLocaleDateString(loc(), { weekday: "long" }) : d.toLocaleDateString(loc());
}
const when = (ts) => (!ts ? "" : day(ts) === day(Date.now() / 1000) ? clock(ts) : dayName(ts));
const whenLong = (ts) => dayName(ts) + ", " + clock(ts);
const full = (ts) => new Date(ts * 1000).toLocaleString(loc(), { dateStyle: "medium", timeStyle: "short" });
const size = (n) => (n > 1073741824 ? (n / 1073741824).toFixed(1) + " GB" : n > 1048576 ? (n / 1048576).toFixed(1) + " MB" : Math.max(1, Math.round((n || 0) / 1024)) + " KB");
const length = (s) => (s >= 3600 ? Math.floor(s / 3600) + ":" + String(Math.floor(s / 60) % 60).padStart(2, "0") : Math.floor((s || 0) / 60)) + ":" + String(Math.floor(s || 0) % 60).padStart(2, "0");
/** 90 → "1 hour 30 minutes", for waits and reminders. */
function minutesText(m) {
  const one = (n, a, b) => (n ? `${n} ${T(n === 1 ? a : b)}` : "");
  return [one(Math.floor(m / 1440), N("day"), N("days")), one(Math.floor((m % 1440) / 60), N("hour"), N("hours")), one(m % 60, N("min"), N("min"))].filter(Boolean).join(" ") || `0 ${T("min")}`;
}

// ------------------------------------------------------------------ the server

class Err extends Error {}
async function api(path, body, more = {}) {
  let r;
  const o = { method: body === undefined ? "GET" : "POST", headers: { "X-Kestrel": "1" }, ...more };
  if (body !== undefined && !more.raw) { o.headers = { ...o.headers, "Content-Type": "application/json" }; o.body = JSON.stringify(body); }
  try { r = await fetch("/web/api" + path, o); } catch { throw new Err(T("No connection. Trying again…")); }
  const v = await r.json().catch(() => null);
  if (r.status === 401) { boot(); throw new Err(Tany(v?.error || "401")); }
  if (!r.ok) throw new Err(Tany(v?.error || r.status + ""));
  return v;
}
/** What agents can do too. */
const tool = (name, args) => api("/tool/" + name, args);
/** What only this page does (src/webmore.rs). */
const ask = (name, args) => api("/do/" + name, args || {});
/** Do it, and say so when it fails. `ok`: what to say when it worked. */
async function go(f, ok) {
  try { const r = await f(); if (ok) toast(ok); return r ?? true; } catch (e) { toast(e.message, true); return null; }
}
const mediaUrl = (m, more = "") => `/web/api/media/${encodeURIComponent(m.chat)}/${encodeURIComponent(m.id)}${more}`;
const photoUrl = (jid) => "/web/api/avatar/" + encodeURIComponent(jid) + (photoRev[jid] ? "?" + photoRev[jid] : "");
const photoRev = {};

let toastEl;
function toast(text, bad, act) {
  toastEl?.remove();
  toastEl = h("div.toast" + (bad ? ".bad" : ""), { role: "status" }, h("span", null, text), act && h("button", { onclick: () => { toastEl.remove(); act[1](); } }, act[0]));
  document.body.append(toastEl);
  const mine = toastEl;
  setTimeout(() => mine.remove(), bad || act ? 6000 : 2500);
}

// ------------------------------------------------------------------ dialogs and menus

/** buttons: [text, action, class]; the dialog closes unless the action gives false. */
function dialog(title, kids, buttons, o = {}) {
  const from = document.activeElement;
  const close = () => { if (!over.isConnected) return; over.remove(); o.onclose?.(); from?.focus?.({ preventScroll: true }); };
  const over = h("div.over", { onpointerdown: (e) => { over.down = e.target === over; }, onclick: (e) => e.target === over && over.down && !o.stay && close(), onkeydown: (e) => {
    if (e.key === "Escape") { e.stopPropagation(); close(); }
    if (e.key === "Tab") { // the keyboard stays inside
      const all = [...over.querySelectorAll("button,input,textarea,select,a[href]")].filter((x) => !x.disabled && x.offsetParent);
      const i = all.indexOf(document.activeElement);
      if (e.shiftKey ? i <= 0 : i === all.length - 1) { e.preventDefault(); all[e.shiftKey ? all.length - 1 : 0]?.focus(); }
    }
  } },
    h("div.dlg" + (o.wide ? ".wide" : ""), { role: "dialog", "aria-modal": "true", "aria-label": title }, h("h3", null, title), h("div.in", null, kids),
      buttons && h("div.end", null, o.left, h("button.b", { type: "button", onclick: close }, buttons.length ? T("Cancel") : T("Close")),
        buttons.map(([t, f, cls]) => h("button.b." + (cls || "p"), { type: "button", onclick: async (e) => { const b = e.currentTarget; b.disabled = true; let r; try { r = await f(); } catch (x) { toast(x.message, true); r = false; } if (r !== false) close(); else b.disabled = false; } }, t)))));
  document.body.append(over);
  if (!touch || o.focus) (over.querySelector("input:not([type=checkbox]):not([hidden]),textarea") || over.querySelector(".end .b.p") || over.querySelector("button"))?.focus();
  over.close = close;
  return close;
}
/** "Are you sure?" */
const sure = (title, text, button, act) => dialog(title, text ? h("p.muted", null, text) : [], [[button, act, "d"]]);

/** Ask for one text. `save(text)` gives false to stay. */
function askText(title, o, save) {
  const f = o.lines
    ? h("textarea.f", { value: o.value || "", rows: o.lines, dir: "auto", placeholder: o.hint || "", "aria-label": o.hint || title, maxLength: o.max || 60000 })
    : h("input.f", { value: o.value || "", dir: o.dir || "auto", type: o.type || "text", placeholder: o.hint || "", "aria-label": o.hint || title, maxLength: o.max || 1000, onkeydown: (e) => { if (e.key === "Enter" && !e.isComposing) { e.preventDefault(); e.target.closest(".dlg").querySelector(".end .b.p").click(); } } });
  const close = dialog(title, [o.note && h("p.muted.small", null, o.note), f, o.more], [[o.button || T("Save"), async () => (o.empty || f.value.trim() ? (await save(f.value.trim())) !== null : (f.focus(), false))]]);
  f.select?.();
  return close;
}

let menuEl;
function closeMenu() { menuEl?.remove(); menuEl = null; }
/** items: [icon, text, action, danger], an element, or "-" for a line */
function menu(e, items) {
  e.preventDefault(); e.stopPropagation(); closeMenu();
  const from = e.currentTarget;
  menuEl = h("div.menu", { role: "menu", onkeydown: (k) => {
    if (k.key === "Escape") { k.stopPropagation(); closeMenu(); from?.focus?.(); }
    const all = [...menuEl.querySelectorAll("button")], i = all.indexOf(document.activeElement);
    if (k.key === "ArrowDown" || k.key === "ArrowUp") { k.preventDefault(); all[(i + (k.key === "ArrowDown" ? 1 : all.length - 1)) % all.length].focus(); }
  } }, items.filter(Boolean).map((x) => (x === "-" ? h("hr") : x instanceof Node ? x : h("button" + (x[3] ? ".danger" : ""), { role: "menuitem", onclick: () => { closeMenu(); x[2](); } }, icon(x[0]), h("span", null, x[1])))));
  document.body.append(menuEl);
  const r = menuEl.getBoundingClientRect(), box = from?.getBoundingClientRect?.();
  const [x, y] = e.type === "contextmenu" || !box ? [rtl() ? e.clientX - r.width : e.clientX, e.clientY] : [rtl() ? box.left : box.right - r.width, box.bottom + 2 + r.height > innerHeight ? box.top - r.height - 2 : box.bottom + 2];
  menuEl.style.left = Math.max(8, Math.min(x, innerWidth - r.width - 8)) + "px";
  menuEl.style.top = Math.max(8, Math.min(y, innerHeight - r.height - 8)) + "px";
  menuEl.querySelector("button")?.focus({ preventScroll: true });
}
addEventListener("pointerdown", (e) => menuEl && !menuEl.contains(e.target) && closeMenu(), true);

// ------------------------------------------------------------------ parts of pages

const spin = () => h("div.spin", { role: "status", "aria-label": T("Loading…") });
const empty = (t) => h("p.empty", null, t);
const sw = (on, name, change) => h("button.sw", { type: "button", role: "switch", "aria-checked": String(!!on), "aria-label": name, onclick: async (e) => { e.stopPropagation(); const b = e.currentTarget, next = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(next)); if ((await go(() => change(next))) === null) b.setAttribute("aria-checked", String(!next)); } });
/** A switch with what it does next to it. */
const swRow = (text, on, change, small) => h("label.row.set", { onclick: (e) => { if (!e.target.closest("button")) { e.preventDefault(); e.currentTarget.querySelector(".sw").click(); } } }, h("div.grow", null, h("div", null, text), small && h("div.small.muted", null, small)), sw(on, text, change));
/** options: [value, text] */
const select = (options, value, change, o = {}) => h("select.f", { "aria-label": o.name, onchange: (e) => change(e.target.value), style: o.style, disabled: o.off }, options.map(([v, t]) => h("option", { value: v, selected: String(v) === String(value) }, t)));
const setRow = (text, end, small) => h("div.row.set", null, h("div.grow", null, h("div", null, text), small && h("div.small.muted", null, small)), end);
const chips = (list, on, pick) => h("div.chips", { role: "tablist" }, list.map(([id, t, n]) => h("button.chip" + (id === on ? ".on" : ""), { type: "button", role: "tab", "aria-selected": String(id === on), onclick: () => pick(id) }, t, n ? h("span.n", null, n) : null)));
/** A line that does something: icon, text, small text, and what's at its end. */
const line = (ico, text, act, o = {}) => h("button.line" + (o.danger ? ".danger" : ""), { type: "button", onclick: act, title: o.tip }, ico instanceof Node ? ico : icon(ico), h("div.grow", null, h("div.cut", { dir: "auto" }, text), o.small && h("div.small.muted.cut.side", { dir: "auto" }, o.small)), o.end);

/** A quiet colour of their own for each person, the same one the app gives them. */
const TONES = ["#8fb8a6", "#9fb2cc", "#c9b095", "#b8a5c7", "#c4a4a4", "#a9be93"];
function tone(jid) { let x = 5381; for (const b of new TextEncoder().encode(jid || "")) x = (Math.imul(x, 33) ^ b) >>> 0; return TONES[x % 6]; }
const nameColor = (jid) => `light-dark(color-mix(in srgb, ${tone(jid)} 55%, #000), ${tone(jid)})`;
function avatar(c, small) {
  const letter = [...(c.name || "?").replace(/^[~+]/, "")].find((x) => /\p{L}|\p{N}/u.test(x)) || "?";
  const img = c.jid && h("img", { src: photoUrl(c.jid), alt: "", loading: "lazy", onerror: () => img.remove() });
  return h("div.av" + (small ? ".s" : ""), { "aria-hidden": "true", style: { background: tone(c.jid || c.name) } }, c.group && !c.name ? icon("people") : letter.toUpperCase(), img);
}
const personRow = (p, act, o = {}) => h("button.chat", { type: "button", onclick: act, oncontextmenu: o.menu, "data-jid": p.jid }, avatar(p), h("div.t", null, h("div.l", null, h("div.grow.cut.side", { dir: "auto" }, p.name || "+" + p.phone), o.end), (o.small || (p.phone && !(p.name || "").includes(p.phone.slice(-4)))) && h("div.cut.muted.small.side", { dir: o.small ? "auto" : "ltr" }, o.small || "+" + p.phone)));

/** Choose chats or people. o: {one, chosen: [{jid,name}], groups, people, button, min, admin}. `done(list)`. */
function pickChats(title, o, done) {
  const on = new Map((o.chosen || []).map((c) => [c.jid, c]));
  const box = h("div.scroll.pick"), tags = h("div.tags"), q = h("input.f", { type: "search", placeholder: T("Search name or number"), "aria-label": T("Search name or number"), oninput: later(() => load(), 200) });
  const show = () => { fresh(tags, [...on.values()].map((c) => h("button.tag", { type: "button", title: T("Remove"), onclick: () => { on.delete(c.jid); show(); load(); } }, h("bdi", null, c.name), icon("x", true)))); tags.hidden = !on.size || !!o.one; };
  let turn = 0;
  const load = async () => {
    const mine = ++turn, t = q.value.trim();
    const [list, found] = await Promise.all([o.people === "only" ? [] : go(() => api(`/chats?show=${o.groups === "only" ? "groups" : "any"}&limit=80&q=${encodeURIComponent(t)}`)), o.groups === "only" ? [] : go(() => ask("people", { q: t, limit: t ? 40 : o.people === "only" ? 400 : 0 }))]);
    if (mine !== turn) return;
    let all = [...(list || []), ...(found || [])];
    if (o.people) all = all.filter((c) => !c.jid.endsWith("@g.us"));
    if (o.not) all = all.filter((c) => !o.not.includes(c.jid));
    const digits = t.replace(/[\s()+-]/g, "");
    if (/^\d{7,15}$/.test(digits) && o.groups !== "only") all.push({ jid: digits + "@s.whatsapp.net", name: "+" + digits });
    all = uniq(all, (c) => c.jid);
    fresh(box, all.length ? all.map((c) => {
      const pick = (yes) => { if (o.one) { close(); return done([c]); } yes ? on.set(c.jid, c) : on.delete(c.jid); show(); };
      return o.one ? personRow(c, () => pick(true)) : h("label.chat", null, h("input", { type: "checkbox", checked: on.has(c.jid), onchange: (e) => pick(e.target.checked) }), avatar(c, true), h("div.t", null, h("div.cut.side", { dir: "auto" }, c.name)));
    }) : empty(T("Nothing found")));
  };
  const close = dialog(title, [o.top, q, tags, box], o.one ? [] : [[o.button || T("Done"), async () => { if (on.size < (o.min ?? 1)) return toast(T("Select one or more")), false; return (await done([...on.values()])) !== null; }]]);
  show(); load();
  return close;
}

/** A date and a time to choose. Gives seconds. */
function whenField(ts) {
  const d = new Date((ts || now() + 3600) * 1000);
  const f = h("input.f", { type: "datetime-local", "aria-label": T("When"), value: new Date(d - d.getTimezoneOffset() * 6e4).toISOString().slice(0, 16) });
  f.ts = () => Math.floor(new Date(f.value).getTime() / 1000);
  return f;
}
/** "In 1 hour", "Tonight 20:00"… and a field for any other time. */
function whenPick(first) {
  const at = (days, hour) => { const d = new Date(); d.setDate(d.getDate() + days); d.setHours(hour, 0, 0, 0); return Math.floor(d / 1000); };
  const f = whenField(first || now() + 3600);
  const set = (ts) => { const d = new Date(ts * 1000); f.value = new Date(d - d.getTimezoneOffset() * 6e4).toISOString().slice(0, 16); };
  const quick = [[T("In 1 hour"), () => now() + 3600], [T("In 3 hours"), () => now() + 10800], new Date().getHours() < 20 && [T("Tonight 20:00"), () => at(0, 20)], [T("Tomorrow 09:00"), () => at(1, 9)], [T("In a week"), () => now() + 604800]].filter(Boolean);
  const box = h("div", null, h("div.row.wrap", { style: { marginBottom: "8px" } }, quick.map(([t, v]) => h("button.chip", { type: "button", onclick: () => set(v()) }, t))), f);
  box.ts = f.ts;
  return box;
}

function copy(text, said) {
  const old = () => dialog(T("Copy"), [h("textarea.f", { value: text, readOnly: true, onfocus: (e) => e.target.select() })], []);
  navigator.clipboard ? navigator.clipboard.writeText(text).then(() => toast(said || T("Copied")), old) : old();
}
const pickFiles = (o, got) => { const f = h("input", { type: "file", hidden: true, multiple: !!o.many, accept: o.accept || "", onchange: () => { if (f.files.length) got([...f.files]); f.remove(); } }); document.body.append(f); f.click(); };
const saveFile = (url, name) => { const a = h("a", { href: url, download: name || "" }); document.body.append(a); a.click(); a.remove(); };
const openLink = (url) => window.open(url, "_blank", "noopener,noreferrer");
const upload = (jid, q, blob, headers = {}) => api("/upload?" + new URLSearchParams({ chat: jid, ...q }), null, { raw: true, method: "POST", body: blob, headers: { "X-Kestrel": "1", "Content-Type": "application/octet-stream", ...headers } });
