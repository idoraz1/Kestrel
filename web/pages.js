// Calls, status, channels, communities and starred messages.
"use strict";

const paneHead = (title, ...end) => [h("div.head", null, h("h2.grow", null, T(title)), end), h("div.offline", { hidden: !isOffline }, T("No connection. Trying again…"))];

// ------------------------------------------------------------------ calls

let callLog = [], callQuery = "", callBox = null;
function callsPane(el) {
  callQuery = "";
  const q = h("input", { type: "search", placeholder: T("Search name or number"), "aria-label": T("Search name or number"), oninput: () => { callQuery = q.value.trim().toLowerCase(); drawCalls(); } });
  callBox = h("div.scroll");
  fresh(el, paneHead("Calls", ib("link", T("New call link"), callLink), ib("more", T("Menu"), (e) => menu(e, [["link", T("New call link"), callLink], callLog.length > 0 && ["bin", T("Clear call log"), () => sure(T("Clear call log?"), T("This clears your call history on this computer."), T("Clear"), () => go(() => ask("calls_forget", { all: true }), T("Call log cleared")).then(loadCalls)), true]]))), h("div.search", null, icon("search", true), q), callBox);
  callBox.append(spin()); loadCalls(true);
}
async function loadCalls(first) {
  const v = await go(() => ask("calls", { limit: 600 }));
  if (!v) return;
  callLog = v;
  if (view === "calls") { drawCalls(); if (args[0]) callInfo(); if (first || M.calls) ask("seen", { what: "calls" }).then(marks).catch(() => {}); }
}
/** Calls with the same person right after each other share a row. */
function callGroups(list) {
  const out = [];
  for (const c of list) { const g = out[out.length - 1]; if (g && g[0].jid === c.jid && (g[0].missed && !g[0].me) === (c.missed && !c.me) && day(g[0].ts) === day(c.ts)) g.push(c); else out.push([c]); }
  return out;
}
const callWord = (c) => T(c.missed ? (c.me ? "Not answered" : "Missed") : c.me ? "Outgoing" : "Incoming");
function drawCalls() {
  if (!callBox?.isConnected) return;
  const list = callLog.filter((c) => !callQuery || c.who.chat.toLowerCase().includes(callQuery) || (c.who.phone || "").includes(callQuery)), favs = callQuery ? [] : chats.filter((c) => c.favorite && !c.group);
  fresh(callBox, favs.length > 0 && [h("div.cap", null, T("Favorites")), favs.map((c) => personRow(c, () => openChat(c.jid)))], list.length > 0 && h("div.cap", null, T("Recent")), list.length ? callGroups(list).map((g) => { const c = g[0], m = (e) => callMenu(e, g); return h("button.chat" + (args[0] === c.jid ? ".on" : ""), { type: "button", "data-jid": c.jid, onclick: () => goTo("calls/" + encodeURIComponent(c.jid)), oncontextmenu: m, ...hold(m) }, avatar({ ...c.who, name: c.who.chat }), h("div.t", null, h("div.l", null, h("div.grow.cut.side" + (c.missed && !c.me ? ".danger" : ""), { dir: "auto" }, c.who.chat, g.length > 1 && ` (${g.length})`), h("time", null, when(c.ts))), h("div.l.small.muted", null, icon(c.me ? "send" : c.missed ? "x" : "reply", true), h("span.grow", null, callWord(c)), icon(c.video ? "video" : "phone", true), !touch && h("span.chev", { onclick: m }, icon("down", true))))); }) : empty(T(callQuery ? "Nothing found" : "No calls yet")));
}
function callMenu(e, g) { menu(e, [["chat", T("Message"), () => openChat(g[0].jid)], ["info", T("Call info"), () => goTo("calls/" + encodeURIComponent(g[0].jid))], ["bin", T("Remove from call log"), () => go(() => ask("calls_forget", { ids: g.map((c) => c.id) })).then(loadCalls), true]]); }
function callInfo() {
  const jid = args[0], mine = callLog.filter((c) => c.jid === jid);
  if (!jid || !mine.length) return idle("Calls", "Calls you make and get show up here. Answer and call from your phone or the Kestrel app.");
  talkOpen(true);
  const w = mine[0].who, days = new Map();
  for (const c of mine) { const k = dayName(c.ts); days.has(k) ? days.get(k).push(c) : days.set(k, [c]); }
  fresh($talk, h("header.head", null, h("span.back", null, ib("back", T("Back"), () => goTo("calls"))), h("h2.grow", null, T("Call info"))), h("div.scroll", null, h("div.narrow", null, h("section.center", null, h("button.bigav", { type: "button", onclick: () => showPhoto({ jid, name: w.chat }) }, avatar({ ...w, name: w.chat })), h("h3", { dir: "auto" }, w.chat), w.phone && h("div.muted", { dir: "ltr" }, "+" + w.phone), h("div.row.mid", null, btn(T("Message"), () => openChat(jid), "p"), h("a.b", { href: "https://wa.me/" + (w.phone || ""), target: "_blank", rel: "noopener noreferrer", hidden: !w.phone || !touch }, T("Call on this phone")))),
    [...days].map(([d, l]) => h("div.card", null, h("b", null, d), l.map((c) => h("div.row", null, h("span" + (c.missed && !c.me ? ".danger" : ".muted"), null, icon(c.video ? "video" : "phone", true)), h("div.grow", null, callWord(c), c.secs > 0 && h("div.small.muted", null, c.secs < 60 ? `${c.secs} ${T("sec")}` : length(c.secs))), h("time.muted.small", null, clock(c.ts)))))))));
}
function callLink() {
  const kind = select([["video", T("Video")], ["voice", T("Voice")]], "video", () => {}, { name: T("Call link") });
  dialog(T("New call link"), [h("p.muted", null, T("Anyone with WhatsApp can use this link to join the call. Only share it with people you trust.")), kind], [[T("Create link"), async () => {
    const r = await go(() => ask("call_link", { video: kind.value === "video" }));
    if (r) setTimeout(() => dialog(T("Call link"), [h("div.mono", null, r.link), line("copy", T("Copy link"), () => copy(r.link, T("Link copied"))), line("forward", T("Send to"), () => pickChats(T("Send to"), { button: T("Send") }, (to) => go(async () => { for (const t of to) await ask("send", { to: t.jid, text: r.link, preview: true }); }, T("Sent"))))], []));
    return !!r;
  }]]);
}

// ------------------------------------------------------------------ status

let stories = [], storyBox = null;
const STATUS_COLORS = ["#1e6e4f", "#2f4f7f", "#7a3e65", "#8a5a1e", "#374151", "#0f766e"];
function statusPane(el) {
  storyBox = h("div.scroll", null, spin());
  fresh(el, paneHead("Status", ib("plus", T("Add status"), addStatus), ib("more", T("Menu"), (e) => menu(e, [["shield", T("Status privacy"), statusPrivacy]]))), storyBox);
  idle("Status", "Click on a contact to view their status updates");
  loadStatus();
}
function addStatus(e) { menu(e, [["image", T("Photos & videos"), () => pickFiles({ many: true, accept: "image/*,video/*" }, (f) => sendFiles(f, { status: true }))], navigator.mediaDevices && ["camera", T("Camera"), () => camera((f) => sendFiles([f], { status: true }))], ["text", T("Text"), textStatus]]); }
async function loadStatus() {
  const v = await go(() => ask("statuses"));
  if (!v) return;
  stories = v;
  if (view !== "status" || !storyBox?.isConnected) return;
  const mine = v.find((p) => p.mine), rest = v.filter((p) => !p.mine), fresh1 = (p) => p.items.some((i) => !i.seen), quiet = rest.filter((p) => p.muted), recent = rest.filter((p) => !p.muted && fresh1(p)), old = rest.filter((p) => !p.muted && !fresh1(p));
  const one = (p) => { const m = (e) => menu(e, [["mute", T(p.muted ? "Unmute" : "Mute"), () => muteStatus(p)], ["chat", T("Message"), () => openChat(p.jid)]]), last = p.items[p.items.length - 1]; return h("button.chat", { type: "button", onclick: () => story(p), oncontextmenu: m, ...hold(m) }, ring(p), h("div.t", null, h("div.cut.side", { dir: "auto" }, p.who.name), h("div.small.muted", null, whenLong(last.ts)))); };
  const part = (t, l) => l.length > 0 && [h("div.cap", null, T(t)), l.map(one)];
  fresh(storyBox, h("button.chat", { type: "button", onclick: (e) => (mine ? story(mine) : addStatus(e)) }, mine ? ring({ ...mine, who: { jid: "me", name: S.name } }) : h("span.addav", null, avatar({ jid: "me", name: S.name }), icon("plus", true)), h("div.t", null, h("div", null, T("My status")), h("div.small.muted", null, mine ? whenLong(mine.items[mine.items.length - 1].ts) : T("Click to add status update")))),
    part("Recent", recent), part("Viewed", old), part("Muted", quiet), !rest.length && empty(T("No status updates in the last 24 hours")));
  if (M.statuses) ask("seen", { what: "status" }).then(marks).catch(() => {});
}
/** The photo with a piece of ring for each update; seen ones are grey. */
function ring(p) {
  const n = p.items.length, s = document.createElementNS("http://www.w3.org/2000/svg", "svg"), gap = n > 1 ? 4 : 0;
  s.setAttribute("viewBox", "0 0 52 52"); s.setAttribute("class", "ring1"); s.setAttribute("aria-hidden", "true");
  p.items.forEach((it, i) => { const c = document.createElementNS(s.namespaceURI, "circle"); for (const [k, v] of Object.entries({ cx: 26, cy: 26, r: 24.5, pathLength: 100, "stroke-dasharray": `${100 / n - gap} ${100 - 100 / n + gap}`, "stroke-dashoffset": 25 - (i * 100) / n, class: it.seen && !p.mine ? "seen" : "" })) c.setAttribute(k, v); s.append(c); });
  return h("span.ringed", null, s, avatar(p.who, true));
}
const muteStatus = (p) => go(() => ask("status_mute", { jid: p.jid, on: !p.muted }), T(p.muted ? "Status updates unmuted" : "Status updates muted")).then(loadStatus);

/** One person's updates, one after another, then the next person's. */
function story(p, from) {
  document.querySelector(".view")?.remove();
  let i = from ?? Math.max(0, p.mine ? 0 : p.items.findIndex((x) => !x.seen)), start = 0, left = 0, timer, held = false, media = null;
  const others = stories.filter((x) => !x.mine && !x.muted), end = () => { clearTimeout(timer); media?.pause?.(); box.remove(); removeEventListener("keydown", key, true); if (view === "status") loadStatus(); };
  const next = () => { if (++i < p.items.length) return show(); const n = !p.mine && others[others.indexOf(p) + 1]; end(); if (n) story(n); }, prev = () => { if (i > 0) { i--; show(); } else show(); };
  const key = (e) => { if (e.target.matches?.("textarea,input") || document.querySelector(".over") || menuEl) return; const f = { Escape: end, ArrowRight: rtl() ? prev : next, ArrowLeft: rtl() ? next : prev, " ": () => pause(!held) }[e.key]; if (f) { e.preventDefault(); e.stopPropagation(); f(); } };
  const bars = h("div.bars"), stage = h("div.stage"), foot = h("div.sfoot"), when1 = h("div.small"), pp = h("span");
  const run = (ms) => { clearTimeout(timer); start = Date.now(); left = ms; timer = setTimeout(next, ms); const b = bars.children[i]?.firstChild; if (b) { b.style.transition = "none"; const done = 1 - ms / total1; b.style.width = done * 100 + "%"; b.offsetWidth; b.style.transition = `width ${ms}ms linear`; b.style.width = "100%"; } };
  let total1 = 6000;
  const pause = (on) => { if (on === held) return; held = on; const b = bars.children[i]?.firstChild; if (on) { clearTimeout(timer); left -= Date.now() - start; if (b) { const w = getComputedStyle(b).width; b.style.transition = "none"; b.style.width = w; } media?.pause?.(); } else { media?.play?.(); run(Math.max(200, left)); } fresh(pp, ib(on ? "play" : "pause", T(on ? "Play" : "Pause"), () => pause(!held))); };
  const show = () => {
    const m = p.items[i], url = `/web/api/media/${encodeURIComponent("status@broadcast")}/${encodeURIComponent(m.id)}`;
    held = false; media = null; total1 = 6000; clearTimeout(timer);
    fresh(bars, p.items.map((_, n) => h("span", null, h("i", { style: { width: n < i ? "100%" : "0" } }))));
    fresh(pp, ib("pause", T("Pause"), () => pause(true)));
    when1.textContent = whenLong(m.ts);
    stage.style.background = m.kind === "text" ? m.color || STATUS_COLORS[0] : "";
    if (m.kind === "video") { media = h("video", { src: url, autoplay: true, playsInline: true, onloadedmetadata: () => { total1 = Math.min(90000, media.duration * 1000 || 6000); run(total1); }, onerror: () => run(3000) }); fresh(stage, media); } // it goes on when the video is over
    else if (m.kind === "image") fresh(stage, h("img", { src: url, alt: m.text || T("Photo"), onload: () => run(6000), onerror: () => { fresh(stage, empty(T("Couldn't load it"))); run(3000); } }));
    else if (m.kind === "audio") { media = h("audio", { src: url, autoplay: true, onloadedmetadata: () => { total1 = media.duration * 1000 || 6000; run(total1); } }); fresh(stage, icon("mic"), media); }
    else { fresh(stage, h("div.stext" + (m.text.length > 120 ? ".long" : ""), { dir: "auto" }, rich(m.text, m.tags))); run(Math.max(6000, m.text.length * 55)); total1 = left; }
    if (m.text && m.kind !== "text") stage.append(h("div.cap", null, rich(m.text, m.tags)));
    if (!m.seen) { m.seen = true; ask("status_seen", { id: m.id }).catch(() => {}); }
    if (p.mine) fresh(foot, h("button.b", { type: "button", onclick: () => { pause(true); dialog(T("Viewed by"), m.views?.length ? m.views.map((v) => personRow(v.who, () => { end(); openChat(v.who.jid); }, { small: whenLong(v.ts) })) : h("p.muted", null, T("No views yet")), [], { onclose: () => pause(false) }); } }, icon("eye", true), " ", m.views?.length || 0), ib("bin", T("Delete"), () => { pause(true); sure(T("Delete this update?"), "", T("Delete"), () => go(() => tool("delete_message", { chat: "status@broadcast", message_id: m.id, for_everyone: true })).then((r) => { if (r) { p.items.splice(i, 1); p.items.length ? ((i = Math.max(0, i - 1)), show()) : end(); } })); }));
    else {
      const t = h("input", { type: "text", dir: "auto", placeholder: T("Reply…"), "aria-label": T("Reply…"), onfocus: () => pause(true), onblur: () => !t.value && pause(false), onkeydown: (e) => { if (e.key === "Enter" && t.value.trim()) { const text = t.value.trim(); t.value = ""; t.blur(); go(() => ask("send", { to: p.jid, text, reply: { chat: "status@broadcast", id: m.id } }), T("Sent")).then(() => pause(false)); } } });
      fresh(foot, t, QUICK.slice(0, narrow.matches ? 3 : 6).map((x) => h("button.semo", { type: "button", onclick: () => go(() => ask("status_react", { id: m.id, emoji: x }), T("Reacted")) }, x)));
    }
  };
  const box = h("div.view.story", { role: "dialog", "aria-modal": "true" }, bars, h("div.head", null, avatar(p.mine ? { jid: "me", name: S.name } : p.who, true), h("div.grow", null, h("div.cut", { dir: "auto" }, p.mine ? T("My status") : p.who.name), when1), pp, !p.mine && ib("more", T("More"), (e) => { pause(true); menu(e, [["mute", T(p.muted ? "Unmute" : "Mute"), () => muteStatus(p)], ["chat", T("Message"), () => { end(); openChat(p.jid); }], ["save", T("Download"), () => saveFile(`/web/api/media/${encodeURIComponent("status@broadcast")}/${encodeURIComponent(p.items[i].id)}?save=true`)]]); }), ib("x", T("Close"), end)),
    stage, h("button.side1.l", { type: "button", "aria-label": T("Back"), onclick: () => (rtl() ? next() : prev()) }), h("button.side1.r", { type: "button", "aria-label": T("Next"), onclick: () => (rtl() ? prev() : next()) }), foot);
  document.body.append(box); addEventListener("keydown", key, true); show();
}
function textStatus() {
  let c = 0;
  const t = h("textarea.f", { rows: 5, dir: "auto", maxLength: 700, placeholder: T("Type text"), "aria-label": T("Type text") }), paint = () => { t.style.background = STATUS_COLORS[c]; t.style.color = "#fff"; }, dots = h("div.row", null, STATUS_COLORS.map((x, i) => h("button.pen", { type: "button", "aria-label": x, style: { background: x }, onclick: () => { c = i; paint(); } })));
  t.className = "f stextin"; paint();
  dialog(T("Text status"), [t, dots, h("p.small.muted", null, T("Your saved contacts can see it for 24 hours."))], [[T("Post"), async () => { if (!t.value.trim()) return t.focus(), false; const r = await go(() => ask("status_text", { text: t.value.trim(), color: STATUS_COLORS[c] }), T("Posted")); if (r) loadStatus(); return !!r; }]]);
}
async function statusPrivacy() {
  const v = await go(() => ask("status_people"));
  if (!v) return;
  if (v.unknown) return dialog(T("Status privacy"), h("p.muted", null, T("Your phone's setting hasn't reached Kestrel yet. Open Status privacy on the phone once, then try again.")), []);
  if (v.mode > 2) return dialog(T("Status privacy"), h("p.muted", null, T("Your status goes to close friends or a custom list. Change it on your phone.")), []);
  const save = (mode, people) => go(() => ask("status_people_set", { mode, people: people.map((p) => p.jid) }), T("Status privacy updated"));
  const pick = (mode) => pickChats(T(mode === 1 ? "Hide my status from" : "Share my status with"), { people: "only", chosen: v.mode === mode ? v.people : [], button: T("Done") }, (l) => save(mode, l));
  const one = (mode, t, small, f) => line(v.mode === mode ? "check" : "dot", T(t), () => { close(); f(); }, { small });
  const close = dialog(T("Status privacy"), [h("p.muted", null, T("Who can see my status updates")), one(2, "My contacts", "", () => save(2, [])), one(1, "My contacts except…", v.mode === 1 ? `${v.people.length} ${T("excluded")}` : "", () => pick(1)), one(0, "Only share with…", v.mode === 0 ? `${v.people.length} ${T("people")}` : "", () => pick(0)), h("p.small.muted", null, T("Changes to your privacy settings won't affect status updates that you've sent already."))], []);
}

// ------------------------------------------------------------------ channels

let chans = [], chanBox = null, posts = {};
function channelsPane(el) {
  chanBox = h("div.scroll", null, chans.length ? null : spin());
  const q = h("input", { type: "search", placeholder: T("Search"), "aria-label": T("Search"), oninput: () => { chanBox.q = q.value.trim().toLowerCase(); drawChannels(); } });
  fresh(el, paneHead("Channels", ib("plus", T("New"), (e) => menu(e, [["search", T("Find channels"), findChannel], ["channel", T("Create channel"), newChannel]]))), h("div.search", null, icon("search", true), q), chanBox);
  drawChannels(); loadChannels();
}
async function loadChannels() {
  const v = await go(() => ask("channels"));
  if (!v) return;
  chans = v.concat(chans.filter((c) => c.guest && !v.some((x) => x.jid === c.jid)));
  if (view !== "channels") return;
  drawChannels();
  if (cur && isChannel(cur.jid)) { const c = chans.find((c) => c.jid === cur.jid); if (c) { cur = { ...cur, ...c }; subtitle(); drawFoot(); } }
}
function drawChannels() {
  if (!chanBox?.isConnected) return;
  const t = chanBox.q || "", list = chans.filter((c) => !c.guest && (!t || c.name.toLowerCase().includes(t))).sort((a, b) => (b.ts || 0) - (a.ts || 0));
  fresh(chanBox, list.map((c) => { const m = (e) => channelMenu(e, c); return h("button.chat" + (cur?.jid === c.jid ? ".on" : "") + (c.unread ? ".new" : ""), { type: "button", "data-jid": c.jid, onclick: () => openChat(c.jid), oncontextmenu: m, ...hold(m) }, avatar(c), h("div.t", null, h("div.l", null, h("div.grow.cut.side", { dir: "auto" }, c.name, c.verified && h("span.real", null, icon("real", true))), h("time", null, when(c.ts))), h("div.l", null, h("div.grow.cut.small.muted.side", { dir: "auto" }, c.last ? rich(c.last, null, true) : `${c.many || 0} ${T("followers")}`), c.muted && h("span.muted", null, icon("mute", true)), c.unread ? h("span.badge.quiet", null, c.unread) : null, !touch && h("span.chev", { onclick: m }, icon("down", true))))); }),
    !list.length && h("div.empty", null, h("h3", null, T("Discover channels")), h("p", null, T("Entertainment, sports, news, lifestyle, people and more. Follow the channels that interest you."))), h("div.row.mid.pad", null, btn(T("Find channels"), findChannel), btn(T("Create channel"), newChannel)));
}
function channelMenu(e, c) {
  menu(e, [cur?.jid !== c.jid ? ["chat", T("Open"), () => openChat(c.jid)] : ["info", T("Channel info"), () => channelInfo(c)], !c.guest && ["mute", T(c.muted ? "Unmute notifications" : "Mute notifications"), () => muteChannel(c)], c.link && ["link", T("Copy link"), () => copy(c.link, T("Link copied"))], cur?.jid === c.jid && ["x", T("Close channel"), () => goTo("channels")], !c.guest && c.role !== "owner" && ["out", T("Unfollow"), () => unfollowChannel(c), true]]);
}
const muteChannel = (c) => go(() => ask("channel_mute", { jid: c.jid, on: !c.muted }), T(c.muted ? "Notifications unmuted" : "Notifications muted")).then(loadChannels);
const unfollowChannel = (c) => sure(`${T("Unfollow")} ${c.name}?`, "", T("Unfollow"), () => go(() => tool("unfollow_channel", { channel: c.jid }), T("Unfollowed")).then((r) => { chans = chans.filter((x) => x.jid !== c.jid); if (cur?.jid === c.jid) goTo("channels"); loadChannels(); return r; }));
const followChannel = (c) => go(() => tool("follow_channel", { channel: c.jid }), T("Following")).then((r) => { if (r) { c.guest = false; if (cur?.jid === c.jid) cur.guest = false; drawFoot(); loadChannels(); } });
function channelFoot() {
  const c = cur;
  return h("div.noway", null, c.guest ? btn(T("Follow"), () => followChannel(c), "p") : h("span", null, T(c.muted ? "You're following this channel · notifications are muted" : "You're following this channel")));
}
function findChannel() {
  const f = h("input.f", { dir: "ltr", placeholder: T("Paste a channel link (whatsapp.com/channel/…)."), "aria-label": T("Find a channel by its link") }), out = h("div");
  dialog(T("Find a channel"), [h("p.muted", null, T("Paste a channel's link (whatsapp.com/channel/…) to see it and follow it.")), f, out], [[T("Look up"), async () => {
    const c = await go(() => ask("channel_find", { link: f.value.trim() }));
    if (c) fresh(out, h("div.card", null, h("div.row", null, avatar(c), h("div.grow", null, h("b", { dir: "auto" }, c.name), h("div.small.muted", null, `${c.many} ${T("followers")}`))), c.description && h("div.small.txt", { dir: "auto" }, c.description.slice(0, 300)), h("div.row", null, btn(T("View"), () => { if (!chans.some((x) => x.jid === c.jid)) chans.push({ ...c, guest: true }); out.closest(".over").close(); openChat(c.jid); }), !chans.some((x) => x.jid === c.jid && !x.guest) && btn(T("Follow"), () => { out.closest(".over").close(); followChannel(c).then(() => openChat(c.jid)); }, "p"))));
    return false;
  }]]);
}
function newChannel() {
  const n = h("input.f", { dir: "auto", maxLength: 100, placeholder: T("Channel name"), "aria-label": T("Channel name") }), d = h("textarea.f", { dir: "auto", rows: 3, placeholder: T("Description (optional)"), "aria-label": T("Description (optional)") });
  dialog(T("Create channel"), [h("p.muted", null, T("Channels are one-way: you post, followers read and react. Anyone with the link can follow.")), n, d], [[T("Create"), async () => { if (!n.value.trim()) return n.focus(), false; const r = await go(() => ask("channel_new", { name: n.value.trim(), description: d.value.trim() }), T("Channel created")); if (r) { await loadChannels(); openChat(r.jid); } return !!r; }]]);
}
/** Views and reactions of the updates; reading them also brings new updates. */
async function loadPosts(jid) {
  if (loadPosts.at?.[jid] > Date.now() - 20000) return;
  (loadPosts.at ||= {})[jid] = Date.now();
  try { const v = await ask("channel", { jid, limit: 100 }); if (cur?.jid !== jid) return; Object.assign(posts, v); const had = msgs.length; if (Object.keys(v).some((id) => !msgs.some((m) => m.id === id))) { const n = await api(`/messages?chat=${encodeURIComponent(jid)}&limit=100`); if (cur?.jid !== jid) return; msgs = n.messages; moreLeft = n.messages.length >= 100; } const end = atEnd() || !had; drawMessages(); if (end) toEnd(); } catch {}
}
async function reactPost(m, emoji) {
  const p = posts[m.id];
  if (!p?.server_id) throw new Err(T("Couldn't react to this update yet. Try again in a moment."));
  await tool("react_channel", { channel: m.chat, post_id: Number(p.server_id), emoji });
  if (loadPosts.at) loadPosts.at[m.chat] = 0;
  setTimeout(() => loadPosts(m.chat), 900);
}
function channelInfo(c) {
  c = { ...(chans.find((x) => x.jid === c.jid) || {}), ...c };
  const box = h("div.scroll"), again = () => loadChannels().then(() => cur && channelInfo(cur)), photo = (b) => go(() => upload(c.jid, { as: "photo", name: "photo.jpg" }, b)).then((r) => { if (r) { photoRev[c.jid] = Date.now(); again(); } });
  const save = (o) => go(() => tool("update_channel", { channel: c.jid, ...o })).then((r) => { if (o.name) cur.name = o.name; if (o.description != null) cur.description = o.description; again(); return r; });
  showInfo(T("Channel info"), box, "channel");
  fresh(box, h("section.center", null, h("button.bigav", { type: "button", "aria-label": T("Profile photo"), onclick: (e) => (c.admin ? menu(e, [["image", T("View photo"), () => showPhoto(c)], ["save", T("Change channel photo"), () => pickFiles({ accept: "image/*" }, ([f]) => cropPhoto(f, photo))], ["bin", T("Remove photo"), () => go(() => ask("photo_remove", { jid: c.jid })).then(() => { photoRev[c.jid] = Date.now(); again(); }), true]]) : showPhoto(c)) }, avatar(c)), h("div.row.mid", null, h("h3", { dir: "auto" }, c.name), c.verified && icon("real"), c.admin && ib("edit", T("Edit name"), () => askText(T("Edit name"), { value: c.name, max: 100 }, (name) => save({ name })))), h("div.muted", null, `${T("Channel")} · ${c.many || 0} ${T("followers")}`),
    h("div.row.mid.quickacts", null, !c.guest && h("button.line", { type: "button", onclick: () => muteChannel(c).then(again) }, icon(c.muted ? "sound" : "mute"), T(c.muted ? "Unmute" : "Mute")), c.link && h("button.line", { type: "button", onclick: () => pickChats(T("Send to"), { button: T("Send") }, (to) => go(async () => { for (const t of to) await ask("send", { to: t.jid, text: c.link, preview: true }); }, T("Sent"))) }, icon("forward"), T("Share")), c.link && h("button.line", { type: "button", onclick: () => copy(c.link, T("Link copied")) }, icon("link"), T("Copy link")))),
    h("section", null, h("div.row", null, h("div.grow.txt", { dir: "auto" }, c.description ? blocks(c.description) : h("span.muted", null, T("Description"))), c.admin && ib("edit", T("Edit description"), () => askText(T("Edit description"), { value: c.description || "", lines: 5, empty: true, max: 2048 }, (description) => save({ description })))), c.created > 0 && h("div.small.muted", null, `${T("Created")} ${new Date(c.created * 1000).toLocaleDateString(loc())}`)),
    c.admin && h("section", null, line("people", T("See followers"), async () => { const l = await go(() => ask("channel_followers", { jid: c.jid })); if (l) dialog(T("Followers"), l.length ? l.map((p) => personRow(p, () => openChat(p.jid), { small: p.role !== "subscriber" ? T(p.role === "owner" ? "Owner" : "Admin") : undefined })) : h("p.muted", null, T("No followers yet")), []); })),
    h("section", null, h("div.line.still", null, icon("lock"), h("div.grow.small.muted", null, T("This channel has added privacy for your profile and phone number.")))),
    h("section", null, c.role === "owner" ? line("bin", T("Delete channel"), () => sure(T("Delete channel") + "?", T("The channel and all its updates will be gone for everyone. This can't be undone."), T("Delete channel"), () => go(() => ask("channel_delete", { jid: c.jid }), T("Channel deleted")).then((r) => { if (r) { chans = chans.filter((x) => x.jid !== c.jid); goTo("channels"); } return r; })), { danger: true }) : !c.guest && line("out", T("Unfollow channel"), () => unfollowChannel(c), { danger: true })));
}

// ------------------------------------------------------------------ communities

let comms = null, commBox = null;
function communitiesPane(el) {
  commBox = h("div.scroll", null, comms ? null : spin());
  fresh(el, paneHead("Communities", ib("plus", T("New community"), newCommunity)), commBox);
  drawCommunities(); loadCommunities();
}
async function loadCommunities() { const v = await go(() => ask("communities")); if (v) { comms = v; if (view === "communities") { drawCommunities(); communityHome(); } } }
function drawCommunities() {
  if (!commBox?.isConnected || !comms) return;
  fresh(commBox, comms.map((c) => { const mine = c.groups.filter((_, i) => c.joined[i]); return h("div.comm", null, h("button.chat" + (args[0] === c.jid ? ".on" : ""), { type: "button", "data-jid": c.jid, onclick: () => goTo("communities/" + encodeURIComponent(c.jid)) }, h("span.sq", null, avatar({ ...c, group: true })), h("div.t", null, h("b.cut.side", { dir: "auto" }, c.name), h("div.small.muted", null, `${c.groups.length + (c.announcements ? 1 : 0)} ${T("groups")}`))),
    c.announcements && h("button.chat.sub", { type: "button", onclick: () => openChat(c.announcements) }, h("span.av.s", null, icon("channel")), h("div.t", null, T("Announcements"))), mine.slice(0, 3).map(([jid, name]) => h("button.chat.sub", { type: "button", onclick: () => openChat(jid) }, avatar({ jid, name, group: true }, true), h("div.t", null, h("div.cut.side", { dir: "auto" }, name)))), h("button.line", { type: "button", onclick: () => goTo("communities/" + encodeURIComponent(c.jid)) }, h("span.muted", null, T("View all")))); }),
    !comms.length && h("div.empty", null, h("h3", null, T("Stay connected with a community")), h("p", null, T("Communities bring members together in topic-based groups, and make it easy to get admin announcements.")), btn(T("Start your community"), newCommunity, "p")));
}
async function communityHome() {
  const c = comms?.find((c) => c.jid === args[0]);
  if (!c) return idle("Communities", "Bring related groups together, with an announcements group for everyone.");
  talkOpen(true);
  const body1 = h("div.narrow"), again = () => loadCommunities();
  fresh($talk, h("header.head", null, h("span.back", null, ib("back", T("Back"), () => goTo("communities"))), h("span.sq", null, avatar({ ...c, group: true }, true)), h("div.grow", null, h("div.cut.title.side", { dir: "auto" }, c.name), h("div.small.muted", null, T("Community") + (c.members ? ` · ${c.members} ${T("members")}` : ""))), ib("more", T("More"), (e) => menu(e, [["people", T("See members"), members], g?.admin && ["gear", T("Community settings"), settings], ["out", T("Exit community"), () => sure(T("Exit community") + "?", T("You will exit this community and all of its groups."), T("Exit community"), () => go(() => ask("community_exit", { community: c.jid }), T("You exited the community")).then((r) => { goTo("communities"); again(); return r; })), true], g?.creator && isMe(g.creator) && ["bin", T("Deactivate community"), () => sure(T("Deactivate community") + "?", T("Everyone will be removed from the announcements group. The other groups stay, as ordinary groups."), T("Deactivate"), () => go(() => ask("community_off", { community: c.jid }), T("Community deactivated")).then((r) => { goTo("communities"); again(); return r; })), true]]))), h("div.scroll", null, body1));
  let g = groups[c.jid]?.group || null;
  const isMe = (p) => g.people.some((x) => x.me && x.jid === p.jid);
  const members = async () => { const l = await go(() => ask("community_members", { community: c.jid })); if (l) dialog(`${T("Members")} (${l.length})`, l.map((p) => personRow(p, () => openChat(p.jid))), []); };
  const settings = () => dialog(T("Community settings"), [swRow(T("Only admins can edit community info"), g.locked, (v) => tool("group_settings", { chat: c.jid, only_admins_edit_info: v })), swRow(T("Approve new members"), g.approval, (v) => tool("group_settings", { chat: c.jid, approve_new_members: v })), line("edit", T("Edit name"), () => askText(T("Community name"), { value: c.name, max: 100 }, (t) => go(() => tool("update_group", { chat: c.jid, subject: t })).then((r) => { again(); return r; }))), line("edit", T("Edit description"), () => askText(T("Edit description"), { value: g.description || "", lines: 4, empty: true, max: 2048 }, (t) => go(() => tool("update_group", { chat: c.jid, description: t })))), line("camera", T("Change photo"), () => pickFiles({ accept: "image/*" }, ([f]) => cropPhoto(f, (b) => go(() => upload(c.jid, { as: "photo", name: "photo.jpg" }, b)).then((r) => { if (r) { photoRev[c.jid] = Date.now(); again(); } }))))], []);
  const mine = c.groups.map((x, i) => [x[0], x[1], c.sizes[i], c.joined[i]]), row1 = ([jid, name, n, on]) => h("div.row.pad", null, avatar({ jid, name, group: true }), h("button.grow", { type: "button", onclick: () => on && openChat(jid) }, h("div.cut.side", { dir: "auto" }, name), n > 0 && h("div.small.muted", null, `${n} ${T("members")}`)), !on && btn(T("Join"), (e) => { const b = e.currentTarget; b.disabled = true; b.textContent = T("Joining…"); go(() => tool("join_community_group", { community: c.jid, group: jid })).then((r) => { b.textContent = r ? T(r.joined ? "Joined" : "Request sent to the group's admins") : T("Join"); b.disabled = !!r; if (r?.joined) again(); }); }));
  const paint = () => fresh(body1, g?.description && h("p.txt", { dir: "auto" }, blocks(g.description)), h("div.row.wrap", null, g?.admin && btn(T("Add groups"), () => addGroups(c)), h("button.b", { type: "button", onclick: () => inviteLink({ jid: c.jid, name: c.name }, g || {}) }, icon("link", true), " ", T("Invite")), btn(T("See members"), members)), c.announcements && h("button.chat", { type: "button", onclick: () => openChat(c.announcements) }, h("span.av", null, icon("channel")), h("div.t", null, T("Announcements"))),
    h("div.cap", null, T("Groups you're in")), mine.filter((x) => x[3]).map(row1), mine.some((x) => !x[3]) && [h("div.cap", null, T("Other groups in this community")), mine.filter((x) => !x[3]).map(row1), h("p.small.muted", null, T("Some groups ask an admin to approve new members."))]);
  paint();
  groupInfo(c.jid).then((v) => { if (v?.group && body1.isConnected) { g = v.group; paint(); } });
}
const addGroups = (c) => pickChats(T("Add groups"), { groups: "only", button: T("Add"), top: h("p.small.muted", null, T("You can add groups where you're an admin.")), not: c.groups.map((g) => g[0]) }, (l) => go(() => ask("community_add", { community: c.jid, groups: l.map((g) => g.jid) }), T("Groups added")).then((r) => { loadCommunities(); return r; }));
function newCommunity() {
  const n = h("input.f", { dir: "auto", maxLength: 100, placeholder: T("Community name"), "aria-label": T("Community name") }), d = h("textarea.f", { dir: "auto", rows: 3, placeholder: T("Description (optional)"), "aria-label": T("Description (optional)") });
  dialog(T("New community"), [h("p.muted", null, T("Bring related groups together, with an announcements group for everyone.")), n, d], [[T("Create"), async () => { if (!n.value.trim()) return n.focus(), false; const r = await go(() => ask("community_new", { name: n.value.trim(), description: d.value.trim() }), T("Community created")); if (r) { comms = null; goTo("communities/" + encodeURIComponent(r.jid)); loadCommunities(); } return !!r; }]]);
}

// ------------------------------------------------------------------ starred

async function starredPane(el) {
  const box = h("div.scroll", null, spin());
  fresh(el, paneHead("Starred messages"), box);
  idle("Starred messages", "Click a message to open it in its chat");
  const l = await go(() => ask("starred", { limit: 500 }));
  if (!l || !box.isConnected) return;
  fresh(box, l.length ? l.map((m) => { const c = (e) => menu(e, [["chat", T("Go to message"), () => openChat(m.chat, m.id)], m.text && ["copy", T("Copy"), () => copy(m.text)], ["forward", T("Forward"), () => forward([m])], ["star", T("Unstar"), () => star([m], false).then(() => starredPane(el))]]); return h("button.chat.tall", { type: "button", onclick: () => openChat(m.chat, m.id), oncontextmenu: c, ...hold(c) }, avatar({ jid: m.chat, name: m.chat_name }, true), h("div.t", null, h("div.l", null, h("div.grow.cut.side", { dir: "auto" }, m.chat_name), h("time", null, when(m.ts))), h("div.small.muted.two.side", { dir: "auto" }, m.me ? T("You") + ": " : isGroup(m.chat) && m.who ? m.who.name + ": " : "", rich(m.text || kindName(m), m.tags, true))), m.media?.thumb && h("img.mini", { src: "data:image/jpeg;base64," + m.media.thumb, alt: "" })); }) : empty(T("No starred messages")));
}
