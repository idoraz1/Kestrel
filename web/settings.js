// Settings, and the page for agents: what they may do and how they connect.
"use strict";

async function setOption(key, value) { await ask("option", { key, value }); S.options[key] = value; if (key === "theme") setTheme(); if (key === "theme" || key === "wallpaper") wallpaper(); return true; }
const optRow = (text, key, small) => swRow(T(text), S.options[key], (on) => setOption(key, on), small && T(small));

/** [id, icon, name, what's inside, texts the search finds] */
const SET_TABS = [
  ["profile", "person", N("Profile"), N("Name, about, photo"), []],
  ["account", "key", N("Account"), N("Sign-ins, password, security notifications"), [N("Where you're signed in"), N("Change password"), N("Unlink WhatsApp"), N("Refresh from WhatsApp"), N("Show security notifications"), N("Time zone")]],
  ["privacy", "lock", N("Privacy"), N("Who sees what, blocked contacts, disappearing messages"), [N("Last seen"), N("Online"), N("Profile photo"), N("About"), N("Read receipts"), N("Blocked contacts"), N("Status privacy"), N("Default message timer")]],
  ["chats", "chat", N("Chats"), N("Theme, wallpaper, spell check, emoji"), [N("Theme"), N("Chat wallpaper"), N("Enter is send (Shift+Enter for a new line)"), N("Show emoji-only messages large"), N("Show others when I'm typing"), N("Keep chats archived when new messages arrive"), N("Link previews (also when you send a link)"), N("Replace text with emoji (:) becomes 🙂)"), N("Check spelling while typing"), N("Suggest my quick replies when a message fits one"), N("Allow WhatsApp Business buttons in message boxes")]],
  ["notifications", "bell", N("Notifications"), N("Messages, groups, sounds"), [N("Notifications in this browser"), N("Show message previews"), N("Notifications for groups"), N("Play a sound for new messages"), N("Notify me when someone reacts to my messages")]],
  ["storage", "disk", N("Storage and data"), N("Automatic downloads, upload quality"), [N("Download photos automatically"), N("Download videos and documents automatically"), N("Photo upload quality"), N("Downloaded media")]],
  ["ai", "ai", N("AI"), N("Claude: summaries, replies, translation"), [N("API key"), N("Model")]],
  ["language", "web", N("Language"), "English, עברית", []],
  ["shortcuts", "keys", N("Keyboard shortcuts"), N("Quick actions"), []],
  ["help", "help", N("Help"), N("Report a bug, support Kestrel"), [N("Report a bug"), N("Suggest a feature"), N("Buy me a coffee"), N("Source code")]],
];

let setQuery = "", myself = null;
function settingsPane(el) {
  const list = h("div.scroll"), tab = args[0] || (narrow.matches ? "" : "profile");
  const show = () => {
    const t = setQuery.toLowerCase(), hits = t ? SET_TABS.flatMap(([id, ico, name, , finds]) => [name, ...finds].filter((x) => T(x).toLowerCase().includes(t) || x.toLowerCase().includes(t)).map((x) => [id, ico, x, name])) : null;
    fresh(list, hits ? (hits.length ? hits.map(([id, ico, x, name]) => line(ico, T(x), () => goTo("settings/" + id), { small: x === name ? "" : T(name) })) : empty(T("Nothing found"))) : [h("button.chat.me1", { type: "button", onclick: () => goTo("settings/profile") }, avatar({ jid: "me", name: S.name }), h("div.t", null, h("div.cut.side", { dir: "auto" }, S.name || T("Profile")), h("div.small.muted.cut", null, T("Name, about, photo")))),
      SET_TABS.slice(1).map(([id, ico, name, about]) => h("button.line" + (tab === id ? ".on" : ""), { type: "button", onclick: () => goTo("settings/" + id) }, icon(ico), h("div.grow", null, h("div", null, T(name)), h("div.small.muted.cut", null, T(about))))), line("robot", T("Agents & MCP"), () => goTo("agents")), line("out", T("Sign out of this browser"), signOut, { danger: true })]);
  };
  const q = h("input", { type: "search", value: setQuery, placeholder: T("Search settings"), "aria-label": T("Search settings"), oninput: () => { setQuery = q.value.trim(); show(); } });
  fresh(el, h("div.head", null, h("h2.grow", null, T("Settings"))), h("div.search", null, icon("search", true), q), list);
  show();
}
async function settingsMain() {
  const id = args[0] || (narrow.matches ? "" : "profile"), tab = SET_TABS.find((t) => t[0] === id);
  if (!tab) return idle("Settings", " ");
  talkOpen(!!args[0]);
  const box = h("div.narrow.stack.big");
  fresh($talk, h("header.head", null, h("span.back", null, ib("back", T("Back"), () => goTo("settings"))), h("h2.grow", null, T(tab[2]))), h("div.scroll", null, box));
  box.append(spin());
  const kids = await go(() => Promise.resolve(SET_PAGE[id](box)));
  if (kids && box.isConnected) fresh(box, kids);
}
const settingsAgain = (r) => { if (view === "settings") settingsMain(); return r; };

const ABOUTS = [N("Available"), N("Busy"), N("At school"), N("At work"), N("In a meeting"), N("At the gym"), N("Sleeping"), N("Urgent calls only")];
const PRIVACY = [["last", N("Last seen"), ["all", "contacts", "contact_blacklist", "none"]], ["online", N("Online"), ["all", "match_last_seen"]], ["profile", N("Profile photo"), ["all", "contacts", "contact_blacklist", "none"]], ["status", N("About"), ["all", "contacts", "contact_blacklist", "none"]], ["groupadd", N("Who can add me to groups"), ["all", "contacts", "contact_blacklist"]], ["readreceipts", N("Read receipts"), ["all", "none"]], ["calladd", N("Who can call me"), ["all", "known"]]];
const SEEN_BY = { all: N("Everyone"), contacts: N("My contacts"), contact_blacklist: N("My contacts except…"), none: N("Nobody"), match_last_seen: N("Same as last seen"), known: N("Known contacts") };

const SET_PAGE = {
  async profile() {
    const v = (myself = await ask("me")), me = { jid: "me", name: v.name || S.name }, newPhoto = () => { photoRev.me = Date.now(); settingsAgain(); settingsPane($side); $main.querySelector(".rail").replaceWith(rail()); badges(); };
    const put = (b) => go(() => upload("me", { as: "photo", name: "photo.jpg" }, b), T("Photo updated")).then((r) => r && newPhoto());
    return [h("section.center", null, h("button.bigav", { type: "button", "aria-label": T("Profile photo"), onclick: (e) => menu(e, [["image", T("View photo"), () => showPhoto(me)], navigator.mediaDevices && ["camera", T("Take photo"), () => camera((f) => cropPhoto(f, put))], ["save", T("Upload photo"), () => pickFiles({ accept: "image/*" }, ([f]) => cropPhoto(f, put))], ["bin", T("Remove photo"), () => sure(T("Remove your profile photo?"), "", T("Remove"), () => go(() => ask("photo_remove", { jid: "me" })).then(newPhoto)), true]]) }, avatar(me), h("span.camb", null, icon("camera", true)))),
      setRow(T("Your name"), ib("edit", T("Edit"), () => askText(T("Your name"), { value: v.name, max: 25, note: T("People who don't have your number saved see this name.") }, (name) => go(() => tool("set_profile", { name }), T("Saved")).then((r) => { if (r) S.name = name; return settingsAgain(r); }))), v.name || "—"), setRow(T("About"), ib("edit", T("Edit"), () => aboutDialog(v.about || "")), v.about || "—"), setRow(T("Phone"), h("bdi.muted", { dir: "ltr" }, v.phone ? "+" + v.phone : "—"))];
  },
  async account() {
    const dev = await api("/devices"), pass = (hint, auto) => h("input.f", { type: "password", placeholder: hint, "aria-label": hint, autocomplete: auto, required: true }), old = pass(T("Current password"), "current-password"), neu = pass(T("New password (at least 10 characters)"), "new-password");
    neu.minLength = 10;
    return [h("h3", null, "WhatsApp"), setRow(T("Connected as"), h("span.muted", null, S.name || "—")), h("div.row.wrap", null, btn(T("Unlink WhatsApp"), () => sure(T("Unlink WhatsApp"), T("Kestrel stops getting messages here until you link it again."), T("Unlink WhatsApp"), () => go(() => api("/unlink", {}))), "d")),
      optRow("Show security notifications", "security_notices", "Get a notice in the chat when a contact's security code changes (for example, they moved to a new phone)."), h("h3", null, T("Contacts")), h("p.small.muted", null, T("Ask WhatsApp again for saved contact names, muted, pinned and archived chats, and starred messages.")), h("div", null, btn(T("Refresh from WhatsApp"), (e) => { const b = e.currentTarget; b.disabled = true; b.textContent = T("Refreshing…"); go(() => ask("resync"), T("Refreshed")).then(() => { b.disabled = false; b.textContent = T("Refresh from WhatsApp"); reload(); }); })),
      h("h3", null, T("Where you're signed in")), h("div.card", null, dev.map((d) => h("div.row", null, h("div.grow", null, d.name, d.me && h("span.muted", null, "  · " + T("this one")), h("div.small.muted", null, full(d.used))), !d.me && btn(T("Sign out"), () => go(() => api("/devices/" + d.id, undefined, { method: "DELETE" })).then(settingsAgain))))),
      h("h3", null, T("Change password")), h("form.stack", { onsubmit: (e) => { e.preventDefault(); go(() => api("/password", { old: old.value, new: neu.value }), T("Changed. Every other device was signed out.")).then((r) => r && settingsMain()); } }, h("input", { type: "text", name: "username", autocomplete: "username", value: "kestrel", hidden: true }), old, neu, h("div", null, h("button.b", { type: "submit" }, T("Save")))),
      S.server && setRow(T("Time zone"), h("span.muted", null, S.time_zone || T("Not set. Connect the Kestrel app, or set TZ on the server.")))];
  },
  async privacy() {
    const [now1, blocked, st] = await Promise.all([ask("privacy").catch(() => null), ask("blocked").catch(() => []), ask("status_people").catch(() => null)]), is = Object.fromEntries(now1 || []);
    const who1 = !st || st.unknown ? T("My contacts (your phone's setting hasn't synced yet)") : st.mode === 1 ? `${T("My contacts except…")} (${st.people.length})` : st.mode === 0 ? `${T("Only share with…")} (${st.people.length})` : T("My contacts");
    return [h("h3", null, T("Who can see my info")), !now1 && h("p.muted", null, T("Couldn't load it")), PRIVACY.filter(([c]) => is[c]).map(([c, name, vals]) => setRow(T(name), select(vals.filter((x) => x !== "contact_blacklist" || is[c] === x).map((x) => [x, T(SEEN_BY[x])]), is[c], (value) => go(() => ask("privacy_set", { what: c, value }), T("Saved")).then((r) => r || settingsMain()), { name: T(name), style: { width: "190px" } }))),
      setRow(T("Status privacy"), btn(T("Change"), statusPrivacy), who1), setRow(T("Default message timer"), select(TIMERS.map(([s, t]) => [s, T(t)]), S.options.default_timer, (s) => go(() => setOption("default_timer", +s), T("Saved")), { name: T("Default message timer"), style: { width: "150px" } }), T("New chats you start will have disappearing messages with this timer.")),
      h("h3", null, `${T("Blocked contacts")} · ${blocked.length}`), blocked.length ? blocked.map((p) => h("div.row.pad", null, avatar(p, true), h("span.grow.cut.side", { dir: "auto" }, p.name), btn(T("Unblock"), () => go(() => tool("chat_action", { chat: p.jid, action: "unblock" })).then(settingsAgain)))) : h("p.muted", null, T("Nobody is blocked."))];
  },
  chats() {
    const o = S.options, walls = [["Default", null], ...Object.entries(WALLS)];
    return [setRow(T("Theme"), h("div.row", null, [["light", N("Light")], ["dark", N("Dark")], ["system", N("System")]].map(([v, t]) => h("button.chip" + ((o.theme || "dark") === v ? ".on" : ""), { type: "button", onclick: () => go(() => setOption("theme", v)).then(settingsAgain) }, T(t))))),
      h("div", null, T("Chat wallpaper")), h("div.row.wrap", null, walls.map(([name, c]) => h("button.wallb" + ((o.wallpaper || "Default") === name ? ".on" : ""), { type: "button", title: T(name), "aria-label": T(name), style: { background: c ? c[isLight() ? 1 : 0] : "var(--bg)" }, onclick: () => go(() => setOption("wallpaper", name)).then(settingsAgain) }))),
      optRow("Enter is send (Shift+Enter for a new line)", "enter_sends"), optRow("Show emoji-only messages large", "big_emoji"), optRow("Show others when I'm typing", "send_typing"), optRow("Link previews (also when you send a link)", "link_previews"), optRow("Replace text with emoji (:) becomes 🙂)", "emoji_replace"), optRow("Check spelling while typing", "spell_check"), optRow("Suggest my quick replies when a message fits one", "suggest_replies"),
      setRow(T("Keep chats archived when new messages arrive"), h("div.row", null, btn(T("On"), () => go(() => ask("keep_archived", { on: true }), T("Saved"))), btn(T("Off"), () => go(() => ask("keep_archived", { on: false }), T("Saved")))), T("This is a setting of your WhatsApp account. It can't be read, only changed.")),
      optRow("Allow WhatsApp Business buttons in message boxes", "biz_buttons", "These are made for business accounts. From a personal number they may not show on every phone, and WhatsApp may limit numbers that use them. Polls and numbered lists always work.")];
  },
  notifications() {
    const allow = async (on) => { if (on && (!("Notification" in window) || (await Notification.requestPermission()) !== "granted")) throw new Err(T("Your browser blocks them. Allow notifications for this site first.")); localStorage.notify = on ? "1" : ""; };
    return [swRow(T("Notifications in this browser"), localStorage.notify === "1", allow, T("They come while this page is open.")), optRow("Show message previews", "notification_previews"), optRow("Notifications for groups", "notify_groups"), optRow("Notify me when someone reacts to my messages", "notify_reactions"), optRow("Play a sound for new messages", "notification_sound"), h("div", null, btn(T("Hear it"), ping)),
      !S.server && [h("h3", null, T("On the PC")), optRow("Desktop notifications for new messages", "notifications"), optRow("Notify while I'm away from the PC", "notify_when_away")]];
  },
  async storage() {
    const v = await ask("storage");
    return [optRow("Download photos automatically", "auto_download"), optRow("Download videos and documents automatically", "auto_download_other"), setRow(T("Photo upload quality"), h("div.row", null, [[false, N("Standard")], [true, "HD"]].map(([x, t]) => h("button.chip" + (!!S.options.hd_photos === x ? ".on" : ""), { type: "button", onclick: () => go(() => setOption("hd_photos", x)).then(settingsAgain) }, T(t)))), T("HD photos are sharper but larger and slower to send. You can switch per photo on the send screen.")),
      h("h3", null, T("Kept here")), setRow(T("Downloaded media"), h("span.muted", null, `${size(v.bytes)} · ${v.files} ${T("files")}`)), setRow(T("Chats"), h("span.muted", null, v.chats.toLocaleString(loc()))), setRow(T("Messages"), h("span.muted", null, v.messages.toLocaleString(loc())))];
  },
  async ai() { if (!autos) autos = await api("/automations"); return claudeTab().concat(h("div", null, btn(T("Flows, replies and the board"), () => goTo("ai")))); },
  language() {
    const set = (l) => go(async () => { await api("/settings", { language: l }); setLang(l); S.language = l; draw(); });
    return [h("p.muted", null, T("Kestrel's language and direction. It doesn't depend on your phone's settings.")), h("div.row", null, [["en", "English"], ["he", "עברית"]].map(([l, t]) => h("button.chip" + (lang === l ? ".on" : ""), { type: "button", onclick: () => set(l) }, t)))];
  },
  shortcuts() { return h("div.card", null, SHORTCUTS.map(([keys, text]) => h("div.row.set", null, h("span.grow", null, T(text)), h("kbd", { dir: "ltr" }, T(keys))))); },
  help() {
    const go1 = (url) => () => openLink(url), repo = "https://github.com/idoraz1/Kestrel";
    return [h("div.row", null, h("img", { src: "/icon.svg", alt: "", width: 44 }), h("div", null, h("b", null, "Kestrel " + S.version), h("div.small.muted", null, T("Free and open source. Not made by or connected to WhatsApp.")))), h("div.card", null, h("b", null, T("Something wrong or missing?")), h("div.row.wrap", null, btn(T("Report a bug"), go1(`${repo}/issues/new?template=bug_report.yml&version=${encodeURIComponent(S.version)}`)), btn(T("Suggest a feature"), go1(repo + "/issues/new?template=feature_request.yml"))), h("p.small.muted", null, T("Opens GitHub in your browser. Everyone can read what you write there, so leave out names, numbers and messages."))),
      h("div.card", null, h("b", null, T("Support Kestrel")), h("p.muted", null, T("Kestrel is free. If it helps you, you can buy its maker a coffee.")), h("div", null, h("button.b", { type: "button", onclick: go1("https://ko-fi.com/kestrelapp") }, icon("coffee", true), " ", T("Buy me a coffee")))), h("div.row.wrap", null, btn(T("What's new"), go1(repo + "/releases")), btn(T("Source code"), go1(repo))), !S.server && optRow("Get updates automatically", "auto_update", "Kestrel asks GitHub for new versions and downloads them. They install only when you click Restart.")];
  },
};
function aboutDialog(old) {
  let emoji = "", secs = 0;
  const t = h("input.f", { value: old, dir: "auto", maxLength: 139, placeholder: T("About"), "aria-label": T("About") }), box = h("div.stack");
  const paint = () => fresh(box, h("div.row.wrap", null, ["", "💬", "💼", "📚", "🎮", "🏋️", "✈️", "🌙"].map((x) => h("button.chip" + (emoji === x ? ".on" : ""), { type: "button", onclick: () => { emoji = x; paint(); } }, x || T("No emoji")))), h("div.row.wrap", null, ABOUTS.map((a) => h("button.chip", { type: "button", onclick: () => (t.value = T(a)) }, T(a)))),
    h("div.small.muted", null, T("Show it for")), h("div.row.wrap", null, [[0, N("Until I change it")], [3600, N("1 hour")], [28800, N("8 hours")], [86400, N("24 hours")], [604800, N("7 days")]].map(([s, x]) => h("button.chip" + (secs === s ? ".on" : ""), { type: "button", onclick: () => { secs = s; paint(); } }, T(x)))));
  paint();
  dialog(T("About"), [t, box], [[T("Save"), () => go(() => ask("about_set", { text: t.value.trim(), emoji, secs }), T("Saved")).then((r) => settingsAgain(!!r))]]);
}

// ------------------------------------------------------------------ agents

async function agentsPage(el) {
  const [wait, log] = await Promise.all([api("/pending"), api("/log")]), all = h("div.stack.big");
  const set = (o) => go(async () => { await api("/settings", o); S = await api("/state"); draw(); }), mode = (id, t, d) => h("button.mode" + (S.agent_mode === id ? ".on" : ""), { type: "button", "aria-pressed": String(S.agent_mode === id), onclick: () => set({ agent_mode: id }) }, h("div", null, T(t)), h("div.small.muted", null, T(d)));
  const mcp = location.origin + "/mcp", tok = h("div.mono", null, "••••••••"), hook = h("input.f", { type: "url", placeholder: "https://…", "aria-label": T("Webhooks"), dir: "ltr" }), token = async () => (await api("/token")).token, answer = (p, approve) => go(() => api("/pending/" + p.id, { approve })).then(() => { restate(); draw(); });
  const step = (n, t, ...k) => h("div.stepq", null, h("b", null, n), h("div.grow", null, h("div", null, t), k));
  add(el, [h("h1", null, T("Agents & MCP")), h("p.muted", null, T("What AI agents can see and do on your WhatsApp.")), all]);
  add(all, [h("h3", null, T("Waiting for your approval")), wait.length ? wait.map((p) => h("div.card", null, h("div.small.muted", null, h("bdi", null, p.agent), ` ${T("to")} `, h("bdi", null, p.to_name)), h("div.txt", { dir: "auto" }, p.text), h("div.row", null, btn(T("Send"), () => answer(p, true), "p"), btn(T("Discard"), () => answer(p, false))))) : h("p.muted", null, T("Nothing is waiting.")),
    h("h3", null, T("What agents may do")), h("div.modes", null, mode("full_control", "Full control", "They read, send and react on their own, within the send limit."), mode("approve", "Approve sends", "Every message they write waits for you."), mode("read_only", "Read only", "They can read and search, nothing else.")),
    setRow(T("Messages a minute, at most"), h("input.f.num", { type: "number", min: 1, max: 120, value: S.sends, "aria-label": T("Messages a minute, at most"), onchange: (e) => set({ sends: +e.target.value || 1 }) })),
    h("h3", null, T("Connect an agent")), h("div.card", null, step("1", T("Claude Code"), h("div.row.wrap", null, btn(T("Copy Claude Code setup"), () => go(async () => copy(`claude mcp add --transport http kestrel ${mcp} --header "Authorization: Bearer ${await token()}"`, T("Copied. Paste it in a terminal.")))))), step("2", T("Another app with MCP"), h("div.mono", null, mcp)), step("3", T("Your own code, n8n, Zapier or Make"), h("div.mono", null, "REST  " + location.origin + "/api"), h("div.mono", null, "WS    " + location.origin.replace(/^http/, "ws") + "/api/events")),
      h("div.small.muted", null, T("Token")), tok, h("p.small.muted", null, T("Anyone with this token can use your WhatsApp. Give it only to agents you trust.")), h("div.row.wrap", null, btn(T("Show token"), () => go(async () => { tok.textContent = await token(); })), btn(T("Copy"), () => go(async () => copy(await token()))), btn(T("New token"), () => sure(T("New token"), T("Every agent you connected stops working until it gets the new one."), T("New token"), async () => { const r = await go(() => api("/token", {})); if (r) tok.textContent = r.token; }), "d"))),
    h("h3", null, T("Webhooks")), h("p.small.muted", null, T("These addresses get every new message.")), S.webhooks.map((w) => h("div.row", null, h("span.mono.grow", null, w), btn(T("Remove"), () => set({ webhooks: S.webhooks.filter((x) => x !== w) })))), h("form.row", { onsubmit: (e) => { e.preventDefault(); if (hook.value.trim()) set({ webhooks: [...S.webhooks, hook.value.trim()] }); } }, hook, h("button.b", { type: "submit" }, T("Add"))),
    h("h3", null, T("Activity")), log.length ? h("div.card", null, log.slice(0, 100).map((a) => h("div.row.small", null, h("span.muted.nowrap", null, when(a.ts)), h("span.cut", null, h("bdi", null, a.actor === "you" ? T("You") : a.actor.replace(/^agent:/, "")), " · ", h("bdi", null, a.action), a.detail && [" · ", h("bdi", null, a.detail)])))) : h("p.muted", null, T("No activity yet."))]);
}
