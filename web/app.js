// The page itself: signing in, linking, what arrives live, and the frame around every screen.
"use strict";

let S = null; // the state from the server
let M = { lists: [] }; // the marks on the rail, and your lists
let ws, wsWait = 1000, booting = false;

async function boot() {
  if (booting) return;
  booting = true;
  try {
    const v = await (await fetch("/web/hello")).json();
    setLang(v.language);
    if (v.needs !== "nothing") { stopLive(); S = null; $main = null; return gate(v.needs); }
    S = await api("/state");
    setLang(S.language); setTheme();
    live();
    draw();
    route();
    marks();
  } catch {
    fresh($app, h("div.gate", null, h("p.muted", null, T("No connection. Trying again…"))));
    setTimeout(boot, 4000);
  } finally { booting = false; }
}

/** The colours you chose, or this device's. */
function setTheme() {
  const t = S ? (S.options.theme || "system") : localStorage.theme || "system";
  localStorage.theme = t;
  document.documentElement.dataset.theme = t === "system" ? (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark") : t;
}
matchMedia("(prefers-color-scheme: light)").addEventListener("change", setTheme);
setTheme();
const isLight = () => document.documentElement.dataset.theme === "light";

function gate(needs) {
  const head = (t) => [h("img", { src: "/icon.svg", alt: "" }), h("h1", null, t)];
  const err = h("p.danger", { role: "alert" });
  const field = (ph, o) => h("input.f", { placeholder: T(ph), "aria-label": T(ph), required: true, ...o });
  const pass = field(needs === "setup" ? "New password (at least 10 characters)" : "Password", { type: "password", autocomplete: needs === "setup" ? "new-password" : "current-password", minLength: needs === "setup" ? 10 : 1 });
  const code = field("Setup code", { autocomplete: "off", autocapitalize: "characters" });
  const send = async (e) => {
    e.preventDefault();
    const b = e.target.querySelector("button");
    b.disabled = true; err.textContent = "";
    try {
      const r = await fetch("/web/" + (needs === "setup" ? "setup" : "login"), { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ password: pass.value, code: code.value }) });
      if (r.ok) return boot();
      err.textContent = (await r.json()).error;
    } catch { err.textContent = T("No connection. Trying again…"); }
    b.disabled = false;
  };
  const body = needs === "off" ? [head(T("The web page is off")), h("p.muted", null, T("To turn it on, open AI, Always on in the Kestrel app."))]
    : [head(needs === "setup" ? T("Welcome to Kestrel") : "Kestrel"), needs === "setup" && h("p.muted", null, T("Choose a password for this page. The setup code is in the server's log.")),
      h("form.gateform", { onsubmit: send, style: { display: "grid", gap: "12px" } }, h("input", { type: "text", name: "username", autocomplete: "username", value: "kestrel", hidden: true }), needs === "setup" && code, pass, err, h("button.b.p", { type: "submit" }, needs === "setup" ? T("Start") : T("Sign in")))];
  fresh($app, h("div.gate", null, h("div", null, body)));
  $app.querySelector("input")?.focus();
}

function qr(c) {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"), p = document.createElementNS(s.namespaceURI, "path");
  s.setAttribute("viewBox", `0 0 ${c.size} ${c.size}`); s.setAttribute("shape-rendering", "crispEdges"); s.setAttribute("role", "img"); s.setAttribute("aria-label", "QR");
  let d = "";
  for (let i = 0; i < c.bits.length; i++) if (c.bits[i] === "1") d += `M${i % c.size} ${Math.floor(i / c.size)}h1v1h-1z`;
  p.setAttribute("d", d); s.append(p);
  return s;
}

let linkCode = "", linkPhone = "";
function linkPage() {
  const c = S.connection, out = h("div.code", null, linkCode);
  const phone = h("input.f", { placeholder: T("Phone number with country code"), "aria-label": T("Phone number with country code"), type: "tel", dir: "ltr", value: linkPhone, oninput: (e) => (linkPhone = e.target.value) });
  const ask = async (e) => {
    e.preventDefault();
    const b = e.target.querySelector("button"); b.disabled = true;
    const r = await go(() => api("/link", { phone: phone.value }));
    b.disabled = false;
    if (r) { linkCode = r.code; draw(); }
  };
  return h("div.gate", null, h("div", null, h("h1", null, T("Link your WhatsApp")),
    c.state === "qr" ? [h("p.muted", null, T("On your phone, open WhatsApp, then Linked devices, Link a device, and scan this.")), h("div.qr", null, qr(c)),
      h("p", null, T("On this phone? Get a code instead.")), h("form", { onsubmit: ask, style: { display: "grid", gap: "10px" } }, phone, h("button.b.p", { type: "submit" }, T("Get a code"))),
      linkCode && [out, h("p.muted.small", null, T("In WhatsApp: Linked devices, Link a device, Link with phone number instead. Then type this."))]]
      : h("p.muted", null, T("Connecting to WhatsApp…")),
    h("button.b", { onclick: signOut }, T("Sign out"))));
}
async function signOut() { await go(() => api("/logout", {})); stopLive(); boot(); }

// ------------------------------------------------------------------ live

function stopLive() { if (ws) { ws.onclose = null; ws.close(); ws = null; } }
function live() {
  stopLive();
  ws = new WebSocket(location.origin.replace(/^http/, "ws") + "/web/api/events");
  ws.onopen = () => { wsWait = 1000; offline(false); if (cur) follow(cur.jid); };
  ws.onmessage = (e) => heard(JSON.parse(e.data));
  ws.onclose = () => { offline(true); setTimeout(async () => { try { S = await api("/state"); live(); draw(); marks(); } catch { wsWait = Math.min(wsWait * 1.7, 30000); if (S) ws.onclose(); } }, wsWait); };
}
let isOffline = false;
const offline = (on) => { isOffline = on; document.querySelectorAll(".offline").forEach((el) => (el.hidden = !on)); };

/** What's on the rail: missed calls, new statuses, reminders. */
async function marks() {
  try { M = await ask("marks"); badges(); if (view === "chats") { drawChips(); drawDue(); } } catch {}
}
const reload = later(() => { PAGES[view]?.refresh?.(); if (cur) loadMessages(); marks(); }, 700);
const refreshPage = later(async () => { try { S = await api("/state"); badges(); if (view === "agents") draw(); } catch {} }, 500);
/** Read your settings and counts again. */
async function restate() { S = await api("/state"); setLang(S.language); setTheme(); badges(); }

function heard(e) {
  switch (e.type) {
    case "connection": {
      const was = S.connection.state;
      S.connection = e.connection;
      const seen = document.querySelector(".gate .qr");
      if (e.connection.state === "qr" && seen) fresh(seen, qr(e.connection)); // you may be typing below it
      else if (e.connection.state === "connected") { if ($main) reload(); else boot(); }
      else if (was !== e.connection.state && (!$main || e.connection.state !== "connecting")) draw();
      break;
    }
    case "message":
      if (cur && e.message.chat === cur.jid) gotMessage(e.message);
      if (e.tell) tell(e.message, e.chat_name);
      if (e.message.chat !== "status@broadcast" || view === "status") reload(); else marks();
      break;
    case "typing":
      if (e.typing) { typingIn[e.chat] = { who: e.who, until: Date.now() + 15000 }; } else delete typingIn[e.chat];
      if (cur?.jid === e.chat) subtitle();
      drawTyping(e.chat);
      break;
    case "presence":
      presence[e.jid] = { online: e.online, seen: e.last_seen };
      if (cur) subtitle();
      break;
    case "pending_changed": refreshPage(); break;
    case "reminder": toast(e.name + ": " + e.text, false, [T("Open chat"), () => openChat(e.chat)]); notify(e.name, e.text, e.chat); marks(); PAGES[view]?.refresh?.(); break;
    case "reaction": {
      const c = chats.find((c) => c.jid === e.chat);
      if (S.options.notify_reactions && !c?.muted) notify(c?.name || e.sender, e.emoji + " " + T("Reacted") + (S.options.notification_previews && e.text ? ": " + e.text : ""), e.chat);
      reload(); break;
    }
    case "call": heardCall(e); reload(); break;
    case "chats_changed": case "vote": reload(); break;
  }
}
const typingIn = {}, presence = {};
setInterval(() => { for (const [j, t] of Object.entries(typingIn)) if (t.until < Date.now()) { delete typingIn[j]; if (cur?.jid === j) subtitle(); drawTyping(j); } }, 3000);

/** A call rings on your phone; from here you can see who it is. */
let ringing = null;
function heardCall(e) {
  if (e.state === "ringing") {
    if (ringing?.jid === e.jid) return;
    ringing?.el.remove();
    const name = chats.find((c) => c.jid === e.jid)?.name || "+" + e.jid.split("@")[0], text = T("Incoming call");
    const el = h("div.ring", { role: "alertdialog", "aria-label": text }, avatar({ jid: e.jid, name }), h("div.grow", null, h("div.cut", { dir: "auto" }, name), h("div.small.muted", null, text + " · " + T("Answer it on your phone"))), btn(T("Open chat"), () => { end(); openChat(e.jid); }), ib("x", T("Close"), () => end()));
    const end = () => { el.remove(); clearTimeout(t); ringing = null; };
    const t = setTimeout(end, 45000);
    ringing = { jid: e.jid, el, end };
    document.body.append(el);
    notify(name, text, e.jid);
  } else if (ringing?.jid === e.jid) ringing.end();
}

function tell(m, name) {
  if (document.hasFocus() && cur?.jid === m.chat) return;
  const text = S.options.notification_previews ? (m.who && m.who.name !== name ? m.who.name + ": " : "") + (m.text || kindName(m)) : T("New message");
  notify(name, text, m.chat);
}
function notify(title, body, chat) {
  if (localStorage.notify !== "1") return;
  if (S.options.notification_sound) ping();
  if (!("Notification" in window) || Notification.permission !== "granted") return;
  try { const n = new Notification(title, { body, icon: "/icon.svg", tag: chat, silent: true }); n.onclick = () => { focus(); openChat(chat); n.close(); }; } catch {}
}
let sounds;
/** Two soft notes, made here. */
function ping() {
  try {
    sounds ||= new AudioContext();
    if (sounds.state === "suspended") return void sounds.resume().catch(() => {});
    for (const [f, at] of [[880, 0], [1175, 0.09]]) {
      const o = sounds.createOscillator(), g = sounds.createGain(), t = sounds.currentTime + at;
      o.frequency.value = f; g.gain.setValueAtTime(0, t); g.gain.linearRampToValueAtTime(0.09, t + 0.01); g.gain.exponentialRampToValueAtTime(0.0005, t + 0.35);
      o.connect(g).connect(sounds.destination); o.start(t); o.stop(t + 0.4);
    }
  } catch {}
}

// you're here: "away" rules wait
let lastHere = 0;
const here = () => { if (S && Date.now() - lastHere > 60000) { lastHere = Date.now(); api("/here", { idle: 0 }).catch(() => {}); } };
for (const e of ["pointerdown", "keydown"]) addEventListener(e, here, { passive: true });

// ------------------------------------------------------------------ the frame

let view = "chats", args = [], cur = null;
let $main, $side, $talk;

/** Each screen: `side` fills the column on the left and `main` the rest, or `full` fills both. */
const PAGES = {
  chats: { side: (el) => chatsPane(el), main: () => drawTalk(), refresh: () => loadChats() },
  calls: { side: (el) => callsPane(el), main: () => callInfo(), refresh: () => loadCalls() },
  status: { side: (el) => statusPane(el), refresh: () => loadStatus() },
  channels: { side: (el) => channelsPane(el), main: () => drawTalk(), refresh: () => loadChannels() },
  communities: { side: (el) => communitiesPane(el), main: () => communityHome(), refresh: () => {} },
  starred: { side: (el) => starredPane(el), refresh: () => {} },
  ai: { full: (el) => aiPage(el), refresh: () => aiRefresh() },
  agents: { full: (el) => agentsPage(el), refresh: () => {} },
  settings: { side: (el) => settingsPane(el), main: () => settingsMain(), refresh: () => {} },
};
const RAIL = [["chats", N("Chats"), "chat"], ["calls", N("Calls"), "phone"], ["status", N("Status"), "status"], ["channels", N("Channels"), "channel"], ["communities", N("Communities"), "community"], null, ["ai", N("AI"), "ai"], ["agents", N("Agents & MCP"), "robot"], "gap", ["starred", N("Starred messages"), "star"], ["settings", N("Settings"), "gear"]];
const badgeOf = (id) => ({ chats: S.unread, calls: M.calls, status: M.statuses ? "•" : 0, channels: M.channels, ai: M.due, agents: S.pending })[id] || 0;
const goTo = (path) => { const to = path ? "#/" + path : ""; if (location.hash === to || (!to && !location.hash)) route(); else location.hash = to; };

function rail() {
  const one = ([id, name, ico]) => h("button.ib" + (view === id ? ".on" : ""), { title: T(name), "aria-label": T(name), "aria-current": view === id ? "page" : null, "data-v": id, onclick: () => goTo(id === "chats" ? "" : id) }, icon(ico));
  if (narrow.matches) { // a phone's bar has room for five
    const more = RAIL.filter((x) => Array.isArray(x) && !["chats", "calls", "status", "ai"].includes(x[0]));
    return h("nav.rail", null, RAIL.filter((x) => ["chats", "calls", "status", "ai"].includes(x?.[0])).map(one),
      h("button.ib" + (more.some((x) => x[0] === view) ? ".on" : ""), { "data-v": "more", "aria-label": T("More"), title: T("More"), onclick: (e) => menu(e, more.map(([id, name, ico]) => [ico, T(name) + (badgeOf(id) ? `  (${badgeOf(id)})` : ""), () => goTo(id)])) }, icon("more")));
  }
  return h("nav.rail", null, RAIL.map((x) => (x === "gap" ? h("div.gap") : x ? one(x) : h("hr"))),
    h("button.ib", { title: T("Profile"), "aria-label": T("Profile"), onclick: () => goTo("settings/profile") }, avatar({ jid: "me", name: S.name }, true)));
}
narrow.addEventListener("change", () => $main && $main.querySelector(".rail").replaceWith(rail()) !== 0 && badges());

function badges() {
  if (!$main) return;
  for (const b of $main.querySelectorAll(".rail [data-v]")) {
    const n = b.dataset.v === "more" ? (S.pending || 0) + (M.channels || 0) : badgeOf(b.dataset.v);
    b.querySelector(".badge")?.remove();
    if (n) b.append(h("span.badge", null, n === "•" ? "" : n > 99 ? "99+" : n));
  }
  document.title = S.unread ? `(${S.unread}) Kestrel` : "Kestrel";
}

function draw() {
  if (!S) return;
  closeMenu();
  if (S.connection.state !== "connected" && !(S.connection.state === "connecting" && S.me)) { $main = null; return fresh($app, linkPage()); }
  const page = PAGES[view];
  $side = $talk = null;
  $main = h("div.main" + (page.full ? ".full" : ""), null, rail());
  fresh($app, $main);
  wallpaper();
  if (page.full) {
    const box = h("div");
    $main.append(h("section.page", null, h("div.offline", { hidden: !isOffline }, T("No connection. Trying again…")), box));
    Promise.resolve(page.full(box)).catch((e) => box.append(h("p.danger", null, e.message)));
  } else {
    $main.append(($side = h("aside.list")), ($talk = h("section.talk")));
    page.side($side);
    page.main?.();
  }
  badges();
}
/** Nothing is open yet. */
function idle(title, text) {
  $main.classList.remove("open", "withinfo");
  fresh($talk, h("div.empty", null, h("img", { src: "/icon.svg", alt: "", width: 56 }), h("h2", null, T(title || "Select a chat")), h("p", null, T(text || "Your chats, from any browser."))));
}
const talkOpen = (on) => $main.classList.toggle("open", !!on);

const WALLS = { Night: ["#0d1418", "#dce3e8"], Forest: ["#0f1f1a", "#d7ead9"], Ocean: ["#0e1a26", "#d3e4f0"], Plum: ["#1e1424", "#eadceb"], Sand: ["#1f1a12", "#efe6d3"], Rose: ["#24151a", "#f3dde1"], Slate: ["#161a1f", "#e1e5ea"], Teal: ["#0c1f21", "#d2ecea"] };
function wallpaper() { const w = WALLS[S.options.wallpaper]; $main?.style.setProperty("--wall", w ? w[isLight() ? 1 : 0] : "var(--bg)"); }

function route() {
  if (!S) return;
  const [, v = "", ...rest] = location.hash.split("/");
  const was = view, a = rest.map(decodeURIComponent);
  let jid = null;
  if (["", "#", "chat", "archived", "locked"].includes(v) || !PAGES[v]) {
    view = "chats";
    const next = v === "archived" || v === "locked" ? v : v === "chat" ? shelf : "";
    if (v === "chat") jid = a[0] || null;
    if (next !== shelf) { shelf = next; filter = "all"; picked = null; if (was === "chats" && $side) chatsPane($side); }
  } else view = v;
  if (view === "channels") jid = a[0] || null;
  args = a;
  const leaving = cur?.jid !== jid;
  if (leaving) { leaveChat(); cur = jid ? chatOf(jid) : null; }
  if (view !== was || !$main) return draw();
  const page = PAGES[view];
  if (page.full) return draw();
  if (view === "chats" || view === "channels") { if (view === "chats" && !$list) chatsPane($side); if (leaving) drawTalk(); markList(); } else { page.main?.(); if (view === "settings") settingsPane($side); }
}
addEventListener("hashchange", route);
const chatOf = (jid) => (isChannel(jid) ? chans : chats).find((c) => c.jid === jid) || { jid, name: "", group: jid.endsWith("@g.us") };
const openChat = (jid, id) => { if (id) hit = id; if (cur?.jid === jid && (view === "chats" || view === "channels")) { if (id) loadMessages(true); if (view === "chats" && !$list) chatsPane($side); $text?.focus(); return; } location.hash = (jid.endsWith("@newsletter") ? "#/channels/" : "#/chat/") + encodeURIComponent(jid); };
const markList = () => $side?.querySelectorAll(".chat[data-jid]").forEach((el) => el.classList.toggle("on", el.dataset.jid === cur?.jid));

// ------------------------------------------------------------------ the keyboard

/** [keys, what they do, code, with Shift, what to run]; the ones without a code live where they work. */
const chatDo = (f) => () => cur && !cur.jid.endsWith("@newsletter") && f(cur);
const SHORTCUTS = [
  ["Ctrl K", N("Search")], ["Ctrl F", N("Search in chat")],
  ["Ctrl Alt N", N("New chat"), "KeyN", 0, () => { goTo(""); setTimeout(newChat, 40); }], ["Ctrl Alt Shift N", N("New group"), "KeyN", 1, () => newGroup()],
  ["Ctrl Alt E", N("Emoji"), "KeyE", 0, () => cur && togglePanel("emoji")], ["Ctrl Alt G", N("GIFs"), "KeyG", 0, () => cur && togglePanel("gif")], ["Ctrl Alt S", N("Stickers"), "KeyS", 0, () => cur && togglePanel("sticker")],
  ["Ctrl Alt ↓", N("Next chat"), "ArrowDown", 0, () => stepChat(1)], ["Ctrl Alt ↑", N("Previous chat"), "ArrowUp", 0, () => stepChat(-1)],
  ["Ctrl Alt Shift A", N("Archive chat"), "KeyA", 1, chatDo((c) => chatAct(c, c.archived ? "unarchive" : "archive"))], ["Ctrl Alt Shift P", N("Pin chat"), "KeyP", 1, chatDo((c) => chatAct(c, c.pinned ? "unpin" : "pin"))],
  ["Ctrl Alt Shift M", N("Mute chat"), "KeyM", 1, chatDo((c) => chatAct(c, c.muted ? "unmute" : "mute"))], ["Ctrl Alt Shift U", N("Mark as unread"), "KeyU", 1, chatDo((c) => { goTo(shelf); chatAct(c, "mark_unread"); })],
  ["Ctrl Alt Backspace", N("Delete chat"), "Backspace", 0, chatDo((c) => askDelete(c))], ["Ctrl Alt L", N("Close the locked chats"), "KeyL", 0, () => shutLocked()],
  ["Ctrl Alt P", N("Profile"), "KeyP", 0, () => goTo("settings/profile")], ["Ctrl Alt ,", N("Settings"), "Comma", 0, () => goTo("settings")],
  ["Esc", N("Close chat")], ["Ctrl ↑ / Ctrl ↓", N("Choose the message to reply to")], ["↑", N("Edit your last message (when the box is empty)")], ["Ctrl B / Ctrl I", N("Bold / italic")],
  [":heart", N("Emoji by name, like :heart")], ["@", N("Mention someone in a group")], ["/", N("Quick replies")], [N("Double-click"), N("Reply to a message")], [N("Shift click"), N("Select a row of messages")],
];
function stepChat(by) {
  if (view !== "chats" || !chats.length) return;
  const i = chats.findIndex((c) => c.jid === cur?.jid), n = chats[i < 0 ? 0 : (i + by + chats.length) % chats.length];
  if (n) openChat(n.jid);
}
addEventListener("keydown", (e) => {
  if (!S || !$main || e.isComposing || document.querySelector(".over,.view,.show")) return;
  const ctrl = e.ctrlKey || e.metaKey;
  if (ctrl && e.altKey) {
    const s = SHORTCUTS.find((s) => s[2] === e.code && !!s[3] === e.shiftKey);
    if (s) { e.preventDefault(); s[4](); }
  } else if (ctrl && e.code === "KeyK") { e.preventDefault(); if (view !== "chats") goTo(""); setTimeout(() => $side?.querySelector(".search input")?.focus(), 40); }
  else if (ctrl && e.code === "KeyF" && cur && view === "chats") { e.preventDefault(); findIn(); }
  else if (e.key === "Escape" && !e.defaultPrevented && !menuEl) {
    if (picking) stopPicking(); else if ($main.classList.contains("withinfo")) closeInfo(); else if (cur) goTo(view === "channels" ? "channels" : shelf);
  }
});

boot();
