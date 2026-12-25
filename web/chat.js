// One conversation: its messages, what can be done with them, and searching in it.
"use strict";

let msgs = [], reply = null, editing = null, hit = null, moreLeft = true, info = {}, newBelow = 0;
let picking = null, lastPicked = null; // the messages you're choosing
let unreadAt = null; // [id, how many]: where the "unread messages" line goes
const groups = {}, translated = {}, opened = new Set();
let $text, $sub, $msgs, $note, $down;
const isChannel = (j) => j.endsWith("@newsletter"), isGroup = (j) => j.endsWith("@g.us");

/** Another chat, or none: keep what was typed here. */
function leaveChat() {
  if (cur && $text) drafts[cur.jid] = editing ? "" : $text.value;
  reply = editing = picking = lastPicked = null; $text = null; panel = null;
  rec?.stop(false);
}

function drawTalk() {
  talkOpen(cur); $main.classList.remove("withinfo"); $main.querySelector(".info")?.remove();
  msgs = []; moreLeft = true; info = {}; newBelow = 0; unreadAt = null;
  if (!cur) return view === "channels" ? idle("Select a channel", "Channels are one-way: you post, followers read and react. Anyone with the link can follow.") : idle();
  const channel = isChannel(cur.jid);
  $sub = h("div.small.muted.cut.side");
  $msgs = h("div.msgs", { tabIndex: -1, onscroll: () => { if ($msgs.scrollTop < 400 && moreLeft && msgs.length) older(); if (atEnd()) { newBelow = 0; $down.querySelector(".badge")?.remove(); } $down.hidden = atEnd(); }, ondblclick: (e) => { const r = e.target.closest(".r"); if (r && !channel && !picking && !e.target.closest("button,a,video,audio,.voice")) { const m = msgs.find((m) => m.id === r.dataset.id); if (m && !m.deleted) { getSelection().removeAllRanges(); setReply(m); } } } });
  $down = h("button.ib.down", { type: "button", hidden: true, "aria-label": T("New messages"), onclick: () => { newBelow = 0; $down.querySelector(".badge")?.remove(); $msgs.scrollTop = $msgs.scrollHeight; } }, icon("down"));
  $note = h("div.notes");
  const head = h("header.head", null, h("span.back", null, ib("back", T("Back"), () => goTo(channel ? "channels" : shelf))),
    h("button.who", { type: "button", onclick: openInfo, title: T(channel ? "Channel info" : cur.group ? "Group info" : "Contact info") }, avatar(cur, true), h("div.grow", null, h("div.cut.title.side", { dir: "auto" }), $sub)),
    channel ? null : [ib("ai", "AI", aiMenu), ib("note", T("Notes, reminders and flows"), () => openDesk()), h("span.wide", null, ib("search", T("Search in chat"), findIn))],
    ib("more", T("More"), (e) => (channel ? channelMenu(e, cur) : chatMenu(e, cur, true))));
  fresh($talk, head, $note, $msgs, $down, h("div.foot"));
  drawFoot(); subtitle();
  $talk.ondragover = (e) => { if ([...e.dataTransfer.types].includes("Files") && canWrite()) { e.preventDefault(); if (!$talk.querySelector(".drop")) $talk.append(h("div.drop", null, T("Drop files here to send to") + " " + cur.name)); } };
  $talk.ondragleave = (e) => { if (!$talk.contains(e.relatedTarget)) $talk.querySelector(".drop")?.remove(); };
  $talk.ondrop = (e) => { e.preventDefault(); $talk.querySelector(".drop")?.remove(); if (canWrite()) sendFiles([...e.dataTransfer.files]); };
  loadMessages(true);
  follow(cur.jid);
}

/** Who's online, and for a group who's in it. */
function follow(jid) {
  if (isChannel(jid)) return;
  ask("follow", { chat: jid }).catch(() => {});
  if (isGroup(jid)) groupInfo(jid).then(() => { if (cur?.jid === jid) { subtitle(); drawFoot(); } });
}
async function groupInfo(jid, again) {
  const g = groups[jid];
  if (g && !again && Date.now() - g.at < 300000) return g;
  try { const v = await ask("info", { chat: jid }); return (groups[jid] = { ...v, at: Date.now() }); } catch { return g || null; }
}
const myGroup = () => (cur && groups[cur.jid]?.group) || null;
const iAmAdmin = () => !!myGroup()?.admin;
const canWrite = () => { const g = myGroup(); if (!cur || cur.blocked) return false; if (isChannel(cur.jid)) return !!cur.admin; return !g?.announce || g.admin; };

function subtitle() {
  if (!cur || !$sub?.isConnected) return;
  const t = $talk.querySelector(".title"), a = $talk.querySelector(".head .av");
  if (t && t.textContent !== cur.name) { t.textContent = cur.name; a?.replaceWith(avatar(cur, true)); }
  const ty = typingIn[cur.jid], p = presence[cur.jid];
  let text, dir = "auto";
  if (ty) text = (cur.group && ty.who ? ty.who + " " : "") + T("typing…");
  else if (isChannel(cur.jid)) text = cur.many ? `${cur.many} ${T("followers")}` : "";
  else if (cur.group) { const g = myGroup(); text = g ? [...g.people].sort((x, y) => (x.me ? 1 : 0) - (y.me ? 1 : 0)).slice(0, 40).map((x) => (x.me ? T("You") : x.name)).join(", ") : T("click here for group info"); const on = g?.people.filter((x) => presence[x.jid]?.online).length; if (on) text = `${on} ${T("Online").toLowerCase()} · ${text}`; }
  else if (p?.online) text = T("Online").toLowerCase();
  else if (p?.seen > 0) text = `${T("last seen")} ${day(p.seen) === day(now()) ? T("today at") : day(p.seen) === day(now() - 86400) ? T("yesterday at") : dayName(p.seen) + ","} ${clock(p.seen)}`;
  else if (cur.phone && !cur.name.includes(cur.phone.slice(-4))) { text = "+" + cur.phone; dir = "ltr"; } else text = T("click here for contact info");
  $sub.textContent = text; $sub.dir = dir; $sub.classList.toggle("typing", !!ty);
}

/** What's under the messages: the message box, or why there is none. */
function drawFoot() {
  const foot = $talk?.querySelector(":scope > .foot");
  if (!foot || !cur) return;
  if (picking) return void fresh(foot, pickBar());
  const g = myGroup();
  if (isChannel(cur.jid) && !cur.admin) return void fresh(foot, channelFoot());
  if (cur.blocked) return void fresh(foot, h("div.noway", null, T("You blocked this contact. Unblock to send a message."), btn(T("Unblock"), () => chatAct(cur, "unblock"))));
  if (g && !canWrite()) return void fresh(foot, h("div.noway", null, T("Only admins can send messages")));
  if (!foot.querySelector(".write:not(.pickbar)")) fresh(foot, composer());
}

// ------------------------------------------------------------------ messages

const atEnd = () => $msgs.scrollHeight - $msgs.scrollTop - $msgs.clientHeight < 120;
const toEnd = () => { $msgs.scrollTop = $msgs.scrollHeight; };
let atEndSoon = false, loadingOlder = false;

async function loadMessages(first) {
  const jid = cur.jid, many = first ? Math.min(Math.max(60, (cur.unread > 0 ? cur.unread : 0) + 40), 800) : Math.min(Math.max(60, msgs.length), 400);
  try {
    const v = await api(`/messages?chat=${encodeURIComponent(jid)}&limit=${many}`);
    if (cur?.jid !== jid || !$msgs?.isConnected) return;
    const waswaiting = cur.unread;
    cur = { ...cur, ...v.chat, name: v.chat.name || cur.name }; info = v;
    subtitle(); drawNotes(); drawFoot();
    const end = first || atEnd();
    if (msgs.length > v.messages.length) { const ids = new Set(v.messages.map((m) => m.id)); msgs = msgs.filter((m) => !ids.has(m.id) && m.ts < (v.messages[0]?.ts ?? 0)).concat(v.messages); } else msgs = v.messages;
    if (first) {
      moreLeft = v.messages.length >= many;
      let n = Math.max(v.chat.unread, waswaiting || 0);
      if (n > 0) for (let i = msgs.length - 1; i >= 0 && n > 0; i--) if (!msgs[i].me && msgs[i].kind !== "system" && --n === 0) unreadAt = [msgs[i].id, Math.max(v.chat.unread, waswaiting || 0)];
    }
    drawMessages();
    const line = first && $msgs.querySelector(".unread");
    if (hit) jump(hit); else if (line) line.scrollIntoView({ block: "start" }); else if (end) toEnd();
    if (first && !line) { atEndSoon = true; setTimeout(() => (atEndSoon = false), 1500); for (const im of $msgs.querySelectorAll("img")) im.addEventListener("load", () => { if (atEndSoon && !hit) toEnd(); }, { once: true }); }
    $down.hidden = atEnd();
    if (v.chat.unread && document.hasFocus()) seen(jid);
    if (v.chat.reacted) ask("seen", { what: "reaction", chat: jid }).catch(() => {});
    if (isChannel(jid)) loadPosts(jid);
  } catch (e) { if (first && cur?.jid === jid) fresh($msgs, /locked/.test(e.message) || cur.locked ? h("div.empty", null, unlockHere()) : empty(e.message)); }
}
const unlockHere = () => { const f = unlockForm(); f.addEventListener("submit", () => setTimeout(() => loadMessages(true), 700)); return f; };
const seen = (jid) => { if (!isChannel(jid)) tool("mark_read", { chat: jid }).catch(() => {}); };
addEventListener("focus", () => { if (cur && $msgs?.isConnected && info.chat?.unread) { info.chat.unread = 0; seen(cur.jid); } });

async function older() {
  if (loadingOlder) return;
  loadingOlder = true;
  const jid = cur.jid;
  try {
    // the same second may hold more: ask for it again and leave out what's here
    const v = await api(`/messages?chat=${encodeURIComponent(jid)}&limit=80&before=${msgs[0].ts + 1}`);
    if (cur?.jid !== jid) return;
    const have = new Set(msgs.map((m) => m.id)), more = v.messages.filter((m) => !have.has(m.id));
    if (!more.length) moreLeft = false;
    const from = $msgs.scrollHeight - $msgs.scrollTop;
    msgs = more.concat(msgs);
    drawMessages();
    $msgs.scrollTop = $msgs.scrollHeight - from;
    return more.length;
  } catch { moreLeft = false; } finally { loadingOlder = false; }
}

async function jump(id) {
  hit = null;
  for (let i = 0; i < 40 && !msgs.some((m) => m.id === id) && moreLeft; i++) if (!(await older())) break;
  const el = $msgs.querySelector(`[data-id="${CSS.escape(id)}"],[data-ids~="${CSS.escape(id)}"]`);
  if (!el) return void toast(T("This message isn't on this computer"));
  el.scrollIntoView({ block: "center" }); el.classList.add("hit"); setTimeout(() => el.classList.remove("hit"), 1600);
}

function gotMessage(m) {
  if (!$msgs?.isConnected) return;
  const end = atEnd(), i = msgs.findIndex((x) => x.id === m.id);
  if (i >= 0) msgs[i] = m; else { msgs.push(m); if (m.me) unreadAt = null; }
  if (!m.me) { delete typingIn[m.chat]; subtitle(); }
  drawMessages();
  if (end || (m.me && i < 0)) toEnd();
  else if (i < 0 && !m.me && m.kind !== "system") { newBelow++; $down.querySelector(".badge")?.remove(); $down.append(h("span.badge", null, newBelow)); $down.hidden = false; }
  if (!m.me && document.hasFocus()) seen(m.chat);
}

/** Four or more photos in a row by the same person, each within two minutes: one album. */
function albumAt(i) {
  const photo = (m) => m.kind === "image" && !m.deleted && !m.text && !m.quote && !m.once && m.media;
  if (picking || !photo(msgs[i])) return 0;
  let n = 1;
  for (; i + n < msgs.length; n++) { const m = msgs[i + n], p = msgs[i + n - 1]; if (!photo(m) || m.me !== p.me || m.who?.jid !== p.who?.jid || m.ts - p.ts > 120 || day(m.ts) !== day(p.ts) || unreadAt?.[0] === m.id) break; }
  return n >= 4 ? n : 0;
}

/** Only what changed is made again, so a video keeps playing and a selection stays. */
function drawMessages() {
  if (!$msgs) return;
  const had = new Map([...$msgs.children].map((el) => [el.dataset.key, el])), out = [], pinned = info.chat?.pin?.id;
  if (!moreLeft) {
    if (!isChannel(cur.jid)) out.push(["older", "", () => h("button.day", { type: "button", onclick: () => go(() => tool("get_older_messages", { chat: cur.jid }), T("Asked your phone. They show up here once it answers.")) }, T("Get older messages from your phone"))], ["safe", "", () => h("div.sys", null, icon("lock", true), " ", T("Messages are end-to-end encrypted. No one outside of this chat can read them."))]);
    else if (!msgs.length) out.push(["none", "", () => empty(T("Nothing here yet"))]);
  }
  let d = null, prev = null;
  for (let i = 0; i < msgs.length; i++) {
    const m = msgs[i];
    if (day(m.ts) !== d) { d = day(m.ts); prev = null; const n = dayName(m.ts); out.push(["d" + d, n, () => h("div.day.stick", null, n)]); }
    if (unreadAt?.[0] === m.id) { const n = unreadAt[1]; prev = null; out.push(["unread", n, () => h("div.unread", null, h("span", null, n === 1 ? `1 ${T("unread message")}` : `${n} ${T("unread messages")}`))]); }
    const first = !prev || prev.me !== m.me || prev.who?.jid !== m.who?.jid || prev.kind === "system", album = albumAt(i);
    if (album) { const run = msgs.slice(i, i + album); out.push(["a" + m.id, JSON.stringify(run) + first, () => albumRow(run, first)]); i += album - 1; prev = msgs[i]; continue; }
    const sig = [JSON.stringify(m), first, picking?.has(m.id), !!picking, pinned === m.id, translated[m.id], opened.has(m.id), posts[m.id] && JSON.stringify(posts[m.id]), info.labels?.[m.who?.jid]].join();
    out.push([m.id, sig, () => row(m, first)]);
    prev = m;
  }
  const els = out.map(([key, sig, make]) => { const o = had.get(key); if (o && o.sig === sig) return o; const el = make(); el.dataset.key = key; el.sig = sig; return el; });
  const keep = new Set(els);
  for (const el of [...$msgs.children]) if (!keep.has(el)) el.remove();
  els.forEach((el, i) => { if ($msgs.children[i] !== el) $msgs.insertBefore(el, $msgs.children[i] || null); });
}

const KINDS = { image: N("Photo"), video: N("Video"), audio: N("Audio"), document: N("Document"), sticker: N("Sticker"), location: N("Location"), contact: N("Contact"), poll: N("Poll"), event: N("Event") };
const kindName = (m) => (m.kind === "audio" && m.media?.voice ? T("Voice message") : m.media?.gif ? "GIF" : T(KINDS[m.kind] || "Message"));
const hasMedia = (m) => !!m.media && !m.once && !m.deleted;

/** *bold*, _italic_, ~struck~, `code`, > quotes, lists, links and @people, as elements. */
function rich(text, tags, flat) {
  const out = [];
  const plain = (s) => {
    let at = 0;
    for (const m of s.matchAll(/@(\d{6,20})/g)) if (tags?.[m[1]]) { const [n, name] = [m[1], tags[m[1]]]; out.push(s.slice(at, m.index), flat ? h("b", null, "@" + name) : h("button.at", { type: "button", onclick: (e) => personMenu(e, { jid: n + "@s.whatsapp.net", name, phone: n, tag: true }) }, h("bdi", null, "@" + name))); at = m.index + m[0].length; }
    out.push(s.slice(at));
  };
  const re = /(https?:\/\/[^\s<>"]+|\bwww\.[^\s<>"]+)|```([\s\S]+?)```|`([^`\n]+)`|(?<![\p{L}\p{N}])([*_~])(?=\S)([^\n]*?\S)\4(?![\p{L}\p{N}])/gu;
  let at = 0;
  for (const m of text.matchAll(re)) {
    plain(text.slice(at, m.index));
    at = m.index + m[0].length;
    if (m[1] && flat) out.push(m[1]);
    else if (m[1]) {
      const cut = m[1].replace(/[.,;:!?)\]}'"]+$/, ""), url = cut.startsWith("www.") ? "https://" + cut : cut;
      out.push(h("a", { href: url, target: "_blank", rel: "noopener noreferrer", dir: "ltr" }, cut), m[1].slice(cut.length));
    } else if (m[2] || m[3]) out.push(h("code", null, m[2] || m[3]));
    else out.push(h({ "*": "b", _: "i", "~": "s" }[m[4]], null, rich(m[5], tags, flat)));
  }
  plain(text.slice(at));
  return out;
}
/** Lines that start with "> " or "- " get their own shape; the rest stays as it is. */
function blocks(text, tags) {
  if (!/^(> |[-*] |\d+\. )/m.test(text)) return rich(text, tags);
  const out = [];
  let plain = [];
  const flush = () => { if (plain.length) out.push(rich(plain.join("\n"), tags)); plain = []; };
  for (const l of text.split("\n")) {
    const m = /^(> |[-*] |\d+\. )(.*)$/.exec(l);
    if (!m) { plain.push(l); continue; }
    flush();
    out.push(h(m[1] === "> " ? "div.cite" : "div.li", null, m[1] !== "> " && h("span.dotty", null, /\d/.test(m[1]) ? m[1].trim() : "•"), h("div", null, rich(m[2], tags))));
  }
  flush();
  return out;
}
const onlyEmoji = (t) => t.length < 24 && /^(\p{Extended_Pictographic}|\p{Emoji_Component}|\s){1,}$/u.test(t) && !/^[\d#*\s]+$/.test(t) && [...new Intl.Segmenter().segment(t.replace(/\s/g, ""))].length <= 3;

/** A line about the chat ("Dana added Noa"): the people in it can be clicked. */
const systemRow = (m) => h("div.sys", { dir: "auto", "data-id": m.id }, m.line ? m.line.map((p) => (p.text != null ? p.text : h("button.at", { type: "button", onclick: (e) => personMenu(e, p) }, h("bdi", null, p.name || "+" + p.phone), !p.saved && p.phone && !(p.name || "").includes(p.phone.slice(-4)) ? h("bdi.muted", { dir: "ltr" }, " +" + p.phone) : null))) : m.text);

function personMenu(e, p) {
  const at = spot(e), group = cur?.group, known = p.saved ?? true;
  menu(e, [h("div.menuhead", null, h("b", { dir: "auto" }, p.name || "+" + p.phone), p.phone && h("div.small.muted", { dir: "ltr" }, "+" + p.phone)),
    p.jid && ["chat", T("Message"), () => openChat(p.jid)], p.jid && group && canWrite() && ["smile", T("Mention"), () => addMention(p)],
    p.phone && !p.tag && ["copy", T("Copy phone number"), () => copy("+" + p.phone, T("Phone number copied"))], !known && p.phone && ["add", T("Add contact"), () => newContact(p.phone)],
    p.jid && ["image", T("View photo"), () => showPhoto(p)], ...(p.more ? p.more(at) : [])]);
}

function row(m, first) {
  if (m.kind === "system") return systemRow(m);
  const channel = isChannel(m.chat), on = picking?.has(m.id);
  const pick = (e) => { e.preventDefault(); e.stopPropagation(); pickOne(m, e.shiftKey); };
  const m1 = (e) => msgMenu(e, m);
  const el = h("div.r" + (m.me ? ".me" : "") + (first ? ".first" : "") + (on ? ".on" : ""), { "data-id": m.id,
    onclick: picking ? pick : (e) => { if (e.shiftKey && !e.target.closest("a,button")) { getSelection().removeAllRanges(); startPicking(m); } } },
    picking && h("span.tickbox" + (on ? ".on" : ""), null, on && icon("one", true)), cur.group && !m.me && (first ? h("button.by", { type: "button", onclick: (e) => personMenu(e, m.who), tabIndex: -1, "aria-label": m.who?.name }, avatar(m.who || {}, true)) : h("span.by")), bubble(m, first), !picking && !m.deleted && !touch && h("button.smile", { type: "button", title: T("React"), "aria-label": T("React"), tabIndex: -1, onclick: (e) => reactMenu(e, m) }, icon("smile")));
  if (!picking) { const b = el.querySelector(".m"); for (const [k, f] of Object.entries(hold(m1))) b.addEventListener(k.slice(2), f); b.addEventListener("contextmenu", (e) => { if (!getSelection().toString() && !e.target.closest("a")) m1(e); }); if (touch && !channel) swipe(el, m); }
  return el;
}
/** Pull a message sideways to answer it. */
function swipe(el, m) {
  let x, y, dx, go;
  const b = el.querySelector(".m"), way = rtl() ? -1 : 1;
  el.addEventListener("touchstart", (e) => { [x, y] = [e.touches[0].clientX, e.touches[0].clientY]; dx = 0; go = null; }, { passive: true });
  el.addEventListener("touchmove", (e) => { dx = (e.touches[0].clientX - x) * way; const dy = Math.abs(e.touches[0].clientY - y); if (go === null && (dx > 12 || dy > 12)) go = dx > dy; if (go) b.style.transform = `translateX(${way * Math.min(Math.max(dx, 0), 80)}px)`; }, { passive: true });
  el.addEventListener("touchend", () => { b.style.transform = ""; if (go && dx > 56 && !m.deleted && canWrite()) setReply(m); });
}

function bubble(m, first) {
  const x = m.media || {}, sticker = m.kind === "sticker" && !m.deleted, w = m.who, label = info.labels?.[w?.jid];
  const el = h("div.m" + (sticker ? ".st" : "") + (m.reactions?.length || posts[m.id]?.reactions.length ? ".hasrx" : ""));
  if (w && cur.group && first) add(el, h("button.name", { type: "button", dir: "auto", style: { color: nameColor(w.jid) }, onclick: (e) => personMenu(e, w) }, h("bdi", null, w.name), !w.saved && w.phone && !(w.name || "").includes(w.phone.slice(-4)) ? h("span", { dir: "ltr" }, " +" + w.phone) : null, label && h("span.label", null, label)));
  if (m.deleted) add(el, h("div.tag", null, icon("block", true), T("This message was deleted")));
  else {
    if (m.forwarded) add(el, h("div.tag", null, icon("forward", true), T("Forwarded")));
    if (m.quote) add(el, h("button.q", { type: "button", onclick: () => (m.quote.chat ? openChat(m.quote.chat, m.quote.id) : jump(m.quote.id)) }, h("b", { dir: "auto" }, m.quote.who ? m.quote.who.name : T("You")), h("div", null, rich(m.quote.text, m.quote.tags, true))));
    add(el, body(m, x));
    if (translated[m.id]) add(el, h("div.trans", null, h("div.small.muted", null, icon("ai", true), T("Translate")), h("div.txt", null, translated[m.id])));
  }
  const tick = m.me && !m.deleted && !isChannel(m.chat) && TICKS[m.status], post = posts[m.id];
  add(el, h("div.meta", null, info.chat?.pin?.id === m.id && icon("pin", true), post?.views && h("span", { title: T("Views") }, icon("eye", true), short(post.views)), m.starred && icon("star", true), m.edited && !m.deleted && h("span", null, T("Edited")), h("span", { title: full(m.ts) }, clock(m.ts)), tick && h("span" + (tick[1] ? ".read" : ""), null, icon(tick[0], true))));
  if (!m.deleted && !picking) add(el, h("button.more", { type: "button", "aria-label": T("More"), tabIndex: -1, onclick: (e) => msgMenu(e, m) }, icon("down", true)));
  if (post?.reactions.length) add(el, h("button.rx", { type: "button", onclick: (e) => reactMenu(e, m) }, post.reactions.slice(0, 4).map((r) => r[0]).join(""), h("span.small", null, " " + short(post.reactions.reduce((n, r) => n + r[1], 0)))));
  else if (m.reactions?.length) add(el, h("button.rx" + (m.reactions.some((r) => r.mine) ? ".mine" : ""), { type: "button", onclick: () => whoReacted(m) }, uniq(m.reactions.map((r) => r.emoji), (x) => x).slice(0, 4).join(""), m.reactions.length > 1 ? h("span.small", null, " " + m.reactions.length) : null));
  return el;
}
const short = (n) => (n >= 1e6 ? (n / 1e6).toFixed(1).replace(/\.0$/, "") + "M" : n >= 1e3 ? (n / 1e3).toFixed(1).replace(/\.0$/, "") + "K" : String(n));

function albumRow(run, first) {
  const m = run[run.length - 1], w = run[0].who, many = run.length, open = (x) => viewer(x);
  return h("div.r" + (m.me ? ".me" : "") + (first ? ".first" : ""), { "data-ids": run.map((x) => x.id).join(" "), "data-id": run[0].id }, cur.group && !m.me && (first ? h("span.by", null, avatar(w || {}, true)) : h("span.by")),
    h("div.m.alb", null, w && cur.group && first && h("button.name", { type: "button", dir: "auto", style: { color: nameColor(w.jid) }, onclick: (e) => personMenu(e, w) }, h("bdi", null, w.name)),
      h("div.album", null, run.slice(0, 4).map((x, i) => h("button.pic", { type: "button", "aria-label": T("Photo"), onclick: () => open(x), oncontextmenu: (e) => msgMenu(e, x), ...hold((e) => msgMenu(e, x)), style: { backgroundImage: x.media.thumb ? `url(data:image/jpeg;base64,${x.media.thumb})` : "" } }, h("img", { src: mediaUrl(x), alt: T("Photo"), loading: "lazy" }), i === 3 && many > 4 && h("span.plus", null, "+" + (many - 3))))),
      h("div.meta", null, h("span", null, clock(m.ts)), m.me && h("span" + (TICKS[m.status][1] ? ".read" : ""), null, icon(TICKS[m.status][0], true)))),
    !touch && h("button.smile", { type: "button", title: T("Forward"), "aria-label": T("Forward"), onclick: () => forward(run) }, icon("forward")));
}

function body(m, x) {
  if (m.once) return h("div.file", null, icon("one"), h("div.grow", null, T(m.kind === "video" ? "Video" : m.kind === "audio" ? "Voice message" : "Photo"), h("div.small.muted", null, T("View once message. Open it on your phone."))));
  const long = m.text?.length > 900 && !opened.has(m.id), shown = long ? m.text.slice(0, 800) + "…" : m.text;
  const big = m.kind === "text" && S.options.big_emoji !== false && onlyEmoji(m.text || "");
  const text = m.text && !["location", "poll", "buttons", "contact", "event"].includes(m.kind) ? [h("div.txt" + (big ? ".big" : ""), null, blocks(shown, m.tags)), long && h("button.readmore", { type: "button", onclick: () => { opened.add(m.id); drawMessages(); } }, T("Read more"))] : null;
  const broken = (e) => { const p = e.target.closest(".pic,.stk"); if (p) p.replaceWith(h("button.file", { type: "button", onclick: () => { const b = $msgs.querySelector(`[data-id="${CSS.escape(m.id)}"]`); if (b) b.sig = ""; drawMessages(); } }, icon("refresh"), T("Couldn't load — click to retry"))); };
  switch (m.kind) {
    case "image": case "video": {
      const w = x.w || 4, hh = x.h || 3, k = Math.min(330 / w, 340 / hh), video = m.kind === "video";
      return [h("button.pic", { type: "button", "aria-label": T(video ? "Video" : "Photo"), onclick: () => (picking ? null : viewer(m)), style: { width: Math.max(140, w * k) + "px", aspectRatio: `${Math.max(w * k, 140)} / ${hh * k}`, backgroundImage: x.thumb ? `url(data:image/jpeg;base64,${x.thumb})` : "" } },
        video ? (x.gif ? h("video", { src: mediaUrl(m), autoplay: true, loop: true, muted: true, playsInline: true }) : [h("span.play", null, icon("play")), x.secs ? h("span.secs", null, icon("video", true), length(x.secs)) : null]) : h("img", { src: mediaUrl(m), alt: m.text || T("Photo"), loading: "lazy", onerror: broken })), text];
    }
    case "sticker": return h("div.sticker", null, h("img.stk", { src: mediaUrl(m), alt: T("Sticker"), loading: "lazy", onerror: broken }), x.sound && h("button.sound", { type: "button", title: T("Play the sound"), "aria-label": T("Play the sound"), onclick: (e) => { e.stopPropagation(); stickerSound(m, e.currentTarget); } }, icon("sound", true)));
    case "audio": return [audioBody(m, x), text];
    case "document": { const pdf = /\.pdf$/i.test(x.name || "") || x.mime === "application/pdf"; return [h("div.file", null, h("button.row.grow", { type: "button", onclick: () => (pdf ? window.open(mediaUrl(m, "?view=true"), "_blank", "noopener") : saveFile(mediaUrl(m, "?save=true"), x.name)) }, icon("file"), h("div.grow", null, h("div.cut.side", { dir: "auto" }, x.name || T("Document")), h("div.small.muted", null, [x.pages && `${x.pages === 1 ? T("1 page") : x.pages + " " + T("pages")}`, (x.name || "").split(".").pop().slice(0, 5).toUpperCase(), size(x.size)].filter(Boolean).join(" · ")))), ib("save", T("Download"), () => saveFile(mediaUrl(m, "?save=true"), x.name))), text]; }
    case "location": { const p = m.place || {}; return h("a.place", { href: `https://www.google.com/maps?q=${+p.lat},${+p.lon}`, target: "_blank", rel: "noopener noreferrer" }, p.thumb ? h("img", { src: "data:image/jpeg;base64," + p.thumb, alt: "" }) : null, h("div.row", null, icon("place"), h("div.grow", { dir: "auto" }, p.name || T(p.live ? "Live location" : "Location"), p.address && h("div.small.muted", null, p.address)))); }
    case "contact": { const c = m.contact || {}, name = c.name || m.text; return [h("div.file", null, avatar({ jid: c.jid, name }, true), h("div.grow.side", { dir: "auto" }, name)), c.jid && h("div.acts", null, h("button.tap", { type: "button", onclick: () => openChat(c.jid) }, T("Message")), h("button.tap", { type: "button", onclick: () => newContact(c.jid.split("@")[0]) }, T("Add contact")))]; }
    case "event": if (m.event) return eventBody(m); break;
    case "poll": if (m.poll) return pollBody(m); break;
    case "buttons": if (m.box) return [m.box.title && h("b", { dir: "auto" }, m.box.title), h("div.txt", null, blocks(m.box.body || "")), m.box.footer && h("div.small.muted", { dir: "auto" }, m.box.footer), m.box.options.map((o) => h("button.tap", { type: "button", onclick: () => go(() => tool("tap_button", { chat: m.chat, message_id: m.id, option: o }), T("Response sent")).then(reload) }, o))]; break;
  }
  const c = m.card;
  return [c && h("a.linkcard", { href: safeUrl(c.url), target: "_blank", rel: "noopener noreferrer" }, c.thumb && h("img", { src: "data:image/jpeg;base64," + c.thumb, alt: "" }), h("div.grow", null, h("div.t2", { dir: "auto" }, c.title), c.description && h("div.small.muted.two", { dir: "auto" }, c.description), h("div.small.muted.cut", { dir: "ltr" }, (/^https?:\/\/([^/]+)/.exec(c.url || "") || [])[1] || ""))), text || h("div.txt", null, m.text || kindName(m))];
}
const safeUrl = (u) => (/^https?:\/\//i.test(u || "") ? u : "https://" + (u || ""));

function eventBody(m) {
  const e = m.event, a = (x, t) => h("button.tap", { type: "button", onclick: () => go(() => tool("respond_event", { chat: m.chat, message_id: m.id, answer: x }), T("Response sent")) }, T(t));
  return [h("div.event", null, h("div.cal", null, h("b", null, new Date(e.start * 1000).getDate()), h("span", null, new Date(e.start * 1000).toLocaleDateString(loc(), { month: "short" }))), h("div.grow", null, h("b", { dir: "auto" }, e.name), h("div.small.muted", null, whenLong(e.start) + (e.end ? " – " + (day(e.end) === day(e.start) ? clock(e.end) : whenLong(e.end)) : "")))),
    e.canceled && h("div.danger.small", null, T("This event was canceled")), e.description && h("div.txt", null, blocks(e.description)),
    e.place && h(e.at ? "a.small.row" : "div.small.row", e.at ? { href: `https://www.google.com/maps?q=${+e.at[0]},${+e.at[1]}`, target: "_blank", rel: "noopener noreferrer" } : null, icon("place", true), h("span", { dir: "auto" }, e.place)),
    e.link && h("a.tap", { href: e.link, target: "_blank", rel: "noopener noreferrer" }, T("Join call")), !e.canceled && !m.me && h("div.acts", null, a("going", N("Going")), a("maybe", N("Maybe")), a("not_going", N("Not going")))];
}

function pollBody(m) {
  const p = m.poll, most = Math.max(1, ...p.options.map((o) => o.votes)), mine = p.options.filter((o) => o.mine).map((o) => o.text), total = p.options.reduce((n, o) => n + o.votes, 0);
  return [h("b", { dir: "auto" }, p.question), h("div.small.muted", null, T(p.one ? "Select one" : "Select one or more")), p.options.map((o) => h("button.opt", { type: "button", role: p.one ? "radio" : "checkbox", "aria-checked": String(o.mine), onclick: () => {
    if (picking) return;
    const next = o.mine ? mine.filter((t) => t !== o.text) : p.one ? [o.text] : [...mine, o.text];
    go(() => tool("vote_poll", { chat: m.chat, message_id: m.id, options: next })).then(reload);
  } }, h("div.row", null, h("span.mark" + (p.one ? ".round" : "") + (o.mine ? ".on" : ""), null, o.mine && icon("one", true)), h("span.grow", { dir: "auto" }, o.text), h("span.small", null, o.votes)), h("div.bar", null, h("i", { style: { width: (100 * o.votes) / most + "%" } })))),
    total > 0 && h("button.tap", { type: "button", onclick: () => dialog(p.question, p.options.map((o) => [h("div.cap", null, h("bdi", null, o.text), ` · ${o.votes}`), (o.by || []).map((w) => personRow(w || { jid: "me", name: T("You") }, () => w && openChat(w.jid)))]), []) }, T("View votes"))];
}

// ------------------------------------------------------------------ listening

const player = new Audio();
let playing = null, speed = +localStorage.speed || 1;
function audioBody(m, x) {
  const wave = x.wave?.length ? x.wave : null, bars = wave ? Array.from({ length: 46 }, (_, i) => wave[Math.floor((i * wave.length) / 46)]) : null, n = m.kind === "audio" && x.voice;
  const el = h("div.voice", { "data-audio": m.id }, h("button.ib.playb", { type: "button", "aria-label": T("Play"), onclick: () => playAudio(m) }, icon(playing?.id === m.id && !player.paused ? "pause" : "play")),
    h("div.grow", null, h("div.wave" + (bars ? "" : ".flat"), { onclick: (e) => { const r = e.currentTarget.getBoundingClientRect(), at = (e.clientX - r.left) / r.width; playAudio(m, rtl() ? 1 - at : at); } }, bars ? bars.map((v) => h("i", { style: { height: Math.max(12, v) + "%" } })) : h("i")), h("div.small.muted.row", null, h("span.at", null, length(x.secs)), !n && h("span.cut", null, T("Audio")))),
    h("button.speed", { type: "button", title: T("Speed"), onclick: () => { speed = speed === 1 ? 1.5 : speed === 1.5 ? 2 : 1; localStorage.speed = speed; player.playbackRate = speed; document.querySelectorAll(".speed").forEach((b) => (b.textContent = speed + "×")); } }, speed + "×"));
  return el;
}
function playAudio(m, at) {
  if (playing?.id !== m.id) {
    const was = playing;
    playing = m; player.src = mediaUrl(m); if (was) paintAudio(was.id);
    if (at != null) player.addEventListener("loadedmetadata", () => { player.currentTime = at * total(); }, { once: true });
  } else if (at != null) { player.currentTime = at * total(); } else if (!player.paused) return player.pause();
  player.playbackRate = speed;
  player.play().catch(() => toast(T("Couldn't load it"), true));
  if (!m.me && m.media?.voice && m.status < 4) ask("played", { chat: m.chat, id: m.id }).catch(() => {});
}
const total = () => (isFinite(player.duration) && player.duration > 0 ? player.duration : playing?.media?.secs || 1);
function paintAudio(id) {
  const el = document.querySelector(`[data-audio="${CSS.escape(id)}"]`), mine = playing?.id === id;
  if (!el) return;
  fresh(el.querySelector(".playb"), icon(mine && !player.paused ? "pause" : "play"));
  const part = mine ? player.currentTime / total() : 0, bars = el.querySelectorAll(".wave i"), m = mine ? playing : msgs.find((x) => x.id === id);
  if (bars.length > 1) bars.forEach((b, i) => b.classList.toggle("on", i / bars.length < part)); else bars[0].style.width = part * 100 + "%";
  el.querySelector(".at").textContent = length(mine && player.currentTime ? player.currentTime : m?.media?.secs);
}
for (const e of ["timeupdate", "play", "pause"]) player.addEventListener(e, () => playing && paintAudio(playing.id));
player.addEventListener("ended", () => { // the next voice message goes on by itself
  const was = playing, i = msgs.findIndex((m) => m.id === was.id), next = msgs[i + 1];
  playing = null; paintAudio(was.id);
  if (was.media?.voice && next?.kind === "audio" && next.media?.voice && next.me === was.me) playAudio(next);
});
let stickerAudio;
function stickerSound(m, b) {
  if (stickerAudio && !stickerAudio.paused) { stickerAudio.pause(); if (stickerAudio.of === m.id) return; }
  stickerAudio = new Audio(mediaUrl(m, "?sound=true")); stickerAudio.of = m.id;
  const paint = (on) => { fresh(b, icon(on ? "stop" : "sound", true)); b.title = T(on ? "Stop the sound" : "Play the sound"); };
  stickerAudio.onplay = () => paint(true); stickerAudio.onpause = stickerAudio.onended = () => paint(false);
  stickerAudio.play().catch(() => toast(T("this sticker has no sound"), true));
}

// ------------------------------------------------------------------ one message

const QUICK = ["👍", "❤️", "😂", "😮", "😢", "🙏"];
const react = (m, em) => { const mine = m.reactions?.find((r) => r.mine)?.emoji; go(() => (isChannel(m.chat) ? reactPost(m, em) : tool("react", { chat: m.chat, message_id: m.id, emoji: em === mine ? "" : em }))).then(reload); };
function reactRow(m) {
  const mine = m.reactions?.find((r) => r.mine)?.emoji;
  return h("div.rs", { role: "group", "aria-label": T("React") }, QUICK.map((x) => h("button" + (x === mine ? ".on" : ""), { type: "button", "aria-pressed": String(x === mine), onclick: () => { closeMenu(); react(m, x); } }, x)), h("button", { type: "button", "aria-label": T("Any emoji"), title: T("Any emoji"), onclick: () => { closeMenu(); anyEmoji(T("React"), (x) => react(m, x)); } }, icon("plus")));
}
const reactMenu = (e, m) => menu(e, [reactRow(m)]);
function whoReacted(m) {
  const mine = m.reactions.find((r) => r.mine);
  const close = dialog(T("Reactions"), m.reactions.map((r) => personRow(r.who || { jid: "me", name: T("You") }, () => { if (r.mine) { close(); react(m, r.emoji); } }, { end: h("span.big2", null, r.emoji), small: r.mine ? T("Click to remove") : undefined })), []);
  return mine;
}

const linkIn = (t) => (/https?:\/\/[^\s<>"]+/.exec(t || "") || [])[0];
function msgMenu(e, m) {
  if (m.kind === "system" || picking) return;
  const at = spot(e), del = ["bin", T("Delete"), () => askDeleteMsgs([m]), true];
  if (m.deleted) return menu(e, [del]);
  const channel = isChannel(m.chat), group = cur?.group, g = myGroup(), pinned = info.chat?.pin?.id === m.id, media = hasMedia(m), canPin = !group || !g?.locked || g.admin;
  menu(e, [reactRow(m), !channel && canWrite() && ["reply", T("Reply"), () => setReply(m)],
    group && !m.me && m.who && ["chat", `${T("Message")} ${m.who.name}`, () => openChat(m.who.jid)], group && !m.me && m.who && canWrite() && ["smile", `${T("Mention")} ${m.who.name}`, () => addMention(m.who)], group && !m.me && ["reply", T("Reply privately"), () => replyPrivately(m)],
    m.text && ["copy", T("Copy"), () => copy(m.text.replace(/@(\d{6,20})/g, (a, n) => (m.tags?.[n] ? "@" + m.tags[n] : a)))], linkIn(m.text) && ["link", T("Copy link"), () => copy(linkIn(m.text), T("Link copied"))], ["image", "sticker"].includes(m.kind) && media && ["image", T("Copy image"), () => copyImage(m)],
    ["forward", T("Forward"), () => forward([m])], media && ["save", T("Download"), () => saveFile(mediaUrl(m, "?save=true"), m.media.name)],
    !channel && canPin && (pinned ? ["pin", T("Unpin"), () => pin(m, 0)] : ["pin", T("Pin") + "…", () => menu(at, [[1, N("24 hours")], [7, N("7 days")], [30, N("30 days")]].map(([d, t]) => ["clock", T(t), () => pin(m, d)]))]),
    !channel && ["star", T(m.starred ? "Unstar" : "Star"), () => star([m], !m.starred)], m.text && ["ai", T("Translate"), () => translate(m)],
    m.me && m.kind === "text" && (channel || now() - m.ts < 900) && ["edit", T("Edit"), () => startEdit(m)], m.me && !channel && ["info", T("Message info"), () => messageInfo(m)],
    ["check", T("Select"), () => startPicking(m)], group && !m.me && g?.reports && ["flag", T("Report to admins"), () => go(() => ask("report_admins", { chat: m.chat, id: m.id }), T("Reported to the group's admins"))], !m.me && !channel && ["flag", T("Report"), () => askReport(cur)],
    (!channel || cur?.admin) && "-", (!channel || cur?.admin) && del]);
}
const pin = (m, days) => go(() => ask("pin_for", { chat: m.chat, id: m.id, days })).then(() => loadMessages());
const star = (list, on) => go(async () => { for (const m of list) await tool("star_message", { chat: m.chat, message_id: m.id, starred: on }); }).then(() => (cur ? loadMessages() : null));
const translate = (m) => { toast(T("Working…")); return go(() => ask("ai", { what: "translate", chat: m.chat, id: m.id })).then((r) => { if (r?.text) { translated[m.id] = r.text; toastEl?.remove(); drawMessages(); } }); };
const replyPrivately = (m) => { const q = m; openChat(m.who.jid); setTimeout(() => { if (cur?.jid === m.who.jid) setReply(q); }, 80); };
async function copyImage(m) {
  await go(async () => {
    const im = await createImageBitmap(await (await fetch(mediaUrl(m))).blob()), c = h("canvas", { width: im.width, height: im.height });
    c.getContext("2d").drawImage(im, 0, 0);
    await navigator.clipboard.write([new ClipboardItem({ "image/png": await new Promise((r) => c.toBlob(r, "image/png")) })]);
  }, T("Copied"));
}
function askDeleteMsgs(list) {
  const all = list.every((m) => m.me || iAmAdmin()) && list.every((m) => !m.deleted), channel = isChannel(list[0].chat);
  const del = (everyone) => async () => { const r = await go(async () => { for (const m of list) await tool("delete_message", { chat: m.chat, message_id: m.id, for_everyone: everyone }); }); if (r) { stopPicking(); reload(); } return !!r; };
  dialog(channel ? T("Delete this update?") : list.length > 1 ? `${T("Delete messages:")} ${list.length}` : T("Delete message?"), [channel && h("p.muted", null, T("It will be removed for all followers.")), all && list.some((m) => !m.me) && h("p.muted", null, T("As a group admin you can delete this message for everyone."))],
    channel ? [[T("Delete"), del(true), "d"]] : [[T("Delete for me"), del(false), "d"], ...(all ? [[T("Delete for everyone"), del(true), "d"]] : [])]);
}
async function messageInfo(m) {
  const v = await go(() => ask("receipts", { chat: m.chat, id: m.id }));
  if (!v) return;
  const part = (t, s, ico, cls) => { const l = v.filter(s); return l.length ? [h("div.cap", null, h("span.tick" + cls, null, icon(ico, true)), " ", T(t)), l.map((r) => personRow(r.who, () => openChat(r.who.jid), { small: whenLong(r.ts) }))] : null; };
  const one = !isGroup(m.chat), st = (n, t, ico, cls) => m.status >= n && h("div.row.set", null, h("span.tick" + cls, null, icon(ico, true)), h("span.grow", null, T(t)), h("span.muted.small", null, (() => { const r = v.find((r) => r.status >= n); return r ? whenLong(r.ts) : ""; })()));
  dialog(T("Message info"), [h("div.infomsg", null, h("div.r.me", null, bubble({ ...m, reactions: null }, true))), one ? [st(4, "Played", "two", ".read"), st(3, "Read", "two", ".read"), st(2, "Delivered", "two", ""), h("div.row.set", null, icon("one", true), h("span.grow", null, T("Sent")), h("span.muted.small", null, whenLong(m.ts)))]
    : [part("Played", (r) => r.status >= 4, "two", ".read"), part("Read by", (r) => r.status === 3, "two", ".read"), part("Delivered to", (r) => r.status === 2, "two", ""), !v.length && h("p.muted", null, T("Nothing here yet"))]], []);
}

function forward(list) {
  pickChats(T("Forward message to"), { button: T("Send") }, async (to) => {
    const r = await go(async () => { for (const m of list) await tool("forward", { chat: m.chat, message_id: m.id, to: to.map((c) => c.jid) }); }, T("Forwarded"));
    if (r) { stopPicking(); if (to.length === 1) openChat(to[0].jid); reload(); }
    return r;
  });
}

// ------------------------------------------------------------------ choosing several

function startPicking(m) { if ($text?.isConnected && !editing) drafts[cur.jid] = $text.value; picking = new Set(m ? [m.id] : []); lastPicked = m?.id; drawMessages(); drawFoot(); }
function stopPicking() { if (!picking) return; picking = null; if ($msgs?.isConnected) { drawMessages(); drawFoot(); $text?.focus(); } }
function pickOne(m, range) {
  if (range && lastPicked) { const a = msgs.findIndex((x) => x.id === lastPicked), b = msgs.findIndex((x) => x.id === m.id); for (const x of msgs.slice(Math.min(a, b), Math.max(a, b) + 1)) if (x.kind !== "system") picking.add(x.id); }
  else picking.has(m.id) ? picking.delete(m.id) : picking.add(m.id);
  lastPicked = m.id; drawMessages(); drawFoot();
}
function pickBar() {
  const list = msgs.filter((m) => picking.has(m.id)), ok = list.length > 0, channel = isChannel(cur.jid), live = list.filter((m) => !m.deleted);
  const text = () => copy(live.map((m) => (live.length > 1 ? `[${full(m.ts)}] ${m.me ? S.name || T("You") : m.who?.name || cur.name}: ` : "") + (m.text || kindName(m))).join("\n"));
  return h("div.write.pickbar", null, h("div.row", null, ib("x", T("Cancel"), stopPicking), h("span.grow", null, `${list.length} ${T("selected")}`),
    ok && [ib("copy", T("Copy"), text), !channel && ib("star", T(list.every((m) => m.starred) ? "Unstar" : "Star"), () => { const on = !list.every((m) => m.starred); star(live, on).then(stopPicking); }), live.some(hasMedia) && ib("save", T("Download"), () => live.filter(hasMedia).forEach((m, i) => setTimeout(() => saveFile(mediaUrl(m, "?save=true"), m.media.name), i * 400))), ib("forward", T("Forward"), () => forward(live)), (!channel || cur.admin) && ib("bin", T("Delete"), () => askDeleteMsgs(list))]));
}

// ------------------------------------------------------------------ above the messages

function drawNotes() {
  const p = info.chat?.pin, c = info.chat || {};
  fresh($note, [
    p && h("div.note.pinned", null, icon("pin", true), h("button.grow.cut.side", { type: "button", dir: "auto", onclick: () => jump(p.id) }, KINDS[p.text] || KINDS[p.kind] && p.text === p.kind ? T(KINDS[p.kind]) : p.text), ib("x", T("Unpin"), () => go(() => ask("pin_for", { chat: cur.jid, id: p.id, days: 0 })).then(() => loadMessages()))),
    info.flow && h("div.note", null, icon("flow", true), h("span.grow", { dir: "auto" }, T("A flow is running here:") + " " + info.flow), btn(T("Stop"), () => go(() => api("/flow/stop", { chat: cur.jid })).then(() => loadMessages()))),
    info.opted_out && h("div.note", null, icon("block", true), h("span.grow", null, T("They asked automatic messages to stop, so no flow starts here.")), btn(T("Allow again"), () => go(() => api("/flow/stop", { chat: cur.jid, allow_again: true })).then(() => loadMessages()))),
    !c.group && !isChannel(cur.jid) && c.saved === false && c.phone && !c.blocked && !msgs.some((m) => m.me) && msgs.length > 0 && h("div.note", null, h("span.grow", null, T("This number isn't in your contacts.")), btn(T("Add contact"), () => newContact(c.phone)), btn(T("Block"), () => askBlock(cur), "d")),
  ]);
}

// ------------------------------------------------------------------ searching in the chat

function findIn() {
  const box = h("div.scroll"), q = h("input", { type: "search", placeholder: T("Search messages"), "aria-label": T("Search messages"), oninput: later(async () => {
    const t = q.value.trim(), jid = cur.jid;
    if (t.length < 2) return fresh(box, empty(T("Search messages")));
    const v = await go(() => api(`/find?chat=${encodeURIComponent(jid)}&q=${encodeURIComponent(t)}`));
    if (!v || q.value.trim() !== t) return;
    fresh(box, v.messages.length ? v.messages.map((m) => h("button.chat", { type: "button", onclick: () => jump(m.id) }, h("div.t", null, h("div.l", null, h("div.grow.small.muted.cut.side", { dir: "auto" }, m.me ? T("You") : m.who?.name), h("time", null, when(m.ts))), h("div.small.two.side", { dir: "auto" }, marked(m.text, t))))) : empty(T("Nothing found")));
  }, 250) });
  const date = h("input.f", { type: "date", "aria-label": T("Go to a day"), title: T("Go to a day"), onchange: () => goToDay(new Date(date.value + "T00:00").getTime() / 1000) });
  showInfo(T("Search in chat"), [h("div.search", null, icon("search", true), q), h("div.row.pad.goday", null, h("span.small.muted.grow", null, T("Go to a day")), date), box]);
  q.focus();
}
async function goToDay(ts) {
  if (!ts) return;
  for (let i = 0; i < 60 && moreLeft && msgs[0]?.ts > ts; i++) if (!(await older())) break;
  const m = msgs.find((m) => m.ts >= ts);
  if (m) $msgs.querySelector(`[data-id="${CSS.escape(m.id)}"],[data-ids~="${CSS.escape(m.id)}"]`)?.scrollIntoView({ block: "start" });
}
