// Writing: the message box and everything that opens from it.
"use strict";

let $act, $re, $q, $cards, $panel;
let rec = null, lastTyping = 0, quick = null, panel = null, undoAi = null;
let card = null, noCard = new Set(); // the link's preview, and links that go without one
const people = new Map(); // "@Name" in the box → who it is

const EMOTICONS = { ":)": "🙂", ":-)": "🙂", ":(": "🙁", ":-(": "🙁", ":D": "😀", ":-D": "😀", ";)": "😉", ";-)": "😉", ":P": "😛", ":p": "😛", ":-P": "😛", ":O": "😮", ":o": "😮", "<3": "❤️", ":'(": "😢", ":*": "😘", ":-*": "😘", ":|": "😐", ":/": "😕", "B)": "😎", ":@": "😡", "</3": "💔" };

function setReply(m) { if (!$text) return; if (editing) $text.value = ""; editing = null; reply = m; drawRe(); $text.focus(); }
function startEdit(m) { reply = null; editing = m; for (const [n, name] of Object.entries(m.tags || {})) people.set("@" + name, n + "@s.whatsapp.net"); $text.value = m.text.replace(/@(\d{6,20})/g, (a, n) => (m.tags?.[n] ? "@" + m.tags[n] : a)); drawRe(); grow(); $text.focus(); }
function drawRe() {
  if (!$re) return;
  const m = editing || reply, stop = () => { if (editing) $text.value = ""; reply = editing = null; drawRe(); grow(); };
  fresh($re, m && h("div.re", null, icon(editing ? "edit" : "reply"), h("div.q.grow", null, h("b", { dir: "auto" }, editing ? T("Edit message") : m.me ? T("You") : m.who?.name || cur.name), h("div.cut.side", { dir: "auto" }, rich(m.text || kindName(m), m.tags, true))), m.media?.thumb && h("img.mini", { src: "data:image/jpeg;base64," + m.media.thumb, alt: "" }), ib("x", T("Cancel"), stop)));
}
function grow() {
  if (!$text) return;
  $text.style.height = "40px"; $text.style.height = Math.min($text.scrollHeight, 168) + "px";
  if ($act) fresh($act, actButton());
}

function composer() {
  const jid = cur.jid, channel = isChannel(jid);
  $text = h("textarea", { rows: 1, placeholder: T(channel ? "Write an update" : "Type a message"), "aria-label": T(channel ? "Write an update" : "Type a message"), dir: "auto", spellcheck: S.options.spell_check !== false, value: drafts[jid] || "", oninput: typed, onkeydown: keys, onselect: bar, onblur: () => setTimeout(() => document.querySelector(".fmt")?.remove(), 200),
    onpaste: (e) => { const f = [...e.clipboardData.files]; if (f.length) { e.preventDefault(); sendFiles(f); } } });
  $act = h("span"); $q = h("div.offer"); $re = h("div"); $cards = h("div"); $panel = h("div");
  card = null; undoAi = null;
  setTimeout(() => { grow(); if (!touch) $text?.focus(); fits(); });
  return h("footer.write", null, $panel, $q, $cards, $re, h("div.row", null, ib("plus", T("Attach"), attachMenu), ib("smile", T("Emoji"), () => togglePanel("emoji")), $text, !channel && h("span.wide", null, ib("ai", T("AI: rewrite or translate"), writeMenu)), $act));
}

function typed() {
  const jid = cur.jid, t = $text.value;
  if (!editing) drafts[jid] = t;
  const at = $text.selectionStart;
  if (S.options.emoji_replace !== false && / $/.test(t.slice(0, at))) { // ":) " becomes an emoji
    const m = /(^|\s)(\S{2,4}) $/.exec(t.slice(0, at)), em = m && EMOTICONS[m[2]];
    if (em) { const from = at - m[2].length - 1; $text.setRangeText(em + " ", from, at, "end"); if (!editing) drafts[jid] = $text.value; }
  }
  grow(); offer(); lookLink();
  if (S.options.send_typing !== false && !isChannel(jid) && Date.now() - lastTyping > 8000 && t) { lastTyping = Date.now(); tool("set_typing", { chat: jid, typing: true }).catch(() => {}); }
}

function keys(e) {
  const ctrl = e.ctrlKey || e.metaKey, first = $q.querySelector("button");
  if (e.isComposing) return;
  if (e.key === "Enter" && !touch) {
    if ($q.querySelector(".pick") && !e.shiftKey && !ctrl) { e.preventDefault(); ($q.querySelector(".pick.on") || first).click(); return; }
    const sends = S.options.enter_sends === false ? ctrl : !e.shiftKey && !e.altKey;
    if (sends) { e.preventDefault(); send(); }
  } else if (e.key === "Tab" && $q.querySelector(".pick")) { e.preventDefault(); ($q.querySelector(".pick.on") || first).click(); }
  else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && $q.querySelector(".pick")) { e.preventDefault(); const all = [...$q.querySelectorAll(".pick")], i = all.findIndex((x) => x.classList.contains("on")); all[i]?.classList.remove("on"); const n = all[(i + (e.key === "ArrowDown" ? 1 : all.length - 1)) % all.length]; n.classList.add("on"); n.scrollIntoView({ block: "nearest" }); }
  else if (ctrl && !e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) { // choose the message to answer
    e.preventDefault();
    const list = msgs.filter((m) => m.kind !== "system" && !m.deleted), i = reply ? list.findIndex((m) => m.id === reply.id) : list.length, n = list[i + (e.key === "ArrowUp" ? -1 : 1)];
    if (n) { setReply(n); $msgs.querySelector(`[data-id="${CSS.escape(n.id)}"]`)?.scrollIntoView({ block: "nearest" }); } else if (e.key === "ArrowDown") { reply = null; drawRe(); }
  } else if (e.key === "ArrowUp" && !$text.value && !editing) { const m = [...msgs].reverse().find((m) => m.me && m.kind === "text" && !m.deleted); if (m && now() - m.ts < 900) { e.preventDefault(); startEdit(m); } }
  else if (e.key === "Escape" && ($q.firstChild || panel || reply || editing)) { e.preventDefault(); if ($q.querySelector(".pick")) fresh($q); else if (panel) togglePanel(panel); else { if (editing) $text.value = ""; reply = editing = null; drawRe(); grow(); fresh($q); } }
  else if (ctrl && !e.altKey) { const f = { KeyB: "*", KeyI: "_" }[!e.shiftKey && e.code] || { KeyX: "~", KeyM: "`" }[e.shiftKey && e.code]; if (f) { e.preventDefault(); wrap(f); } }
}

/** Put text where the caret is. */
function insert(s) { $text.setRangeText(s, $text.selectionStart, $text.selectionEnd, "end"); typed(); $text.focus(); }
function wrap(mark) {
  const [a, b, v] = [$text.selectionStart, $text.selectionEnd, $text.value], inner = v.slice(a, b);
  if (inner.startsWith(mark) && inner.endsWith(mark) && inner.length > 2) $text.setRangeText(inner.slice(mark.length, -mark.length), a, b, "select");
  else { $text.setRangeText(mark + inner + mark, a, b, inner ? "select" : "end"); if (!inner) $text.selectionStart = $text.selectionEnd = a + mark.length; }
  typed(); $text.focus();
}
function linesWith(start) {
  const [a, b, v] = [$text.selectionStart, $text.selectionEnd, $text.value], from = v.lastIndexOf("\n", a - 1) + 1;
  $text.setRangeText(v.slice(from, b).split("\n").map((l, i) => (typeof start === "function" ? start(i) : start) + l).join("\n"), from, b, "end"); typed(); $text.focus();
}
/** Choosing words offers bold, italic and the rest. */
function bar() {
  document.querySelector(".fmt")?.remove();
  if ($text.selectionStart === $text.selectionEnd || touch) return;
  const one = (t, tip, f, cls) => h("button" + (cls || ""), { type: "button", title: tip, "aria-label": tip, onpointerdown: (e) => { e.preventDefault(); f(); } }, t);
  $text.closest(".write").append(h("div.fmt", null, one("B", T("Bold   (Ctrl+B)"), () => wrap("*"), ".fb"), one("I", T("Italic   (Ctrl+I)"), () => wrap("_"), ".fi"), one("S", T("Strikethrough   (Ctrl+Shift+X)"), () => wrap("~"), ".fs"), one("</>", T("Code"), () => wrap("`")), one("1.", T("Numbered list"), () => linesWith((i) => i + 1 + ". ")), one("•", T("Bulleted list"), () => linesWith("- ")), one("❝", T("Quote"), () => linesWith("> "))));
}

// ------------------------------------------------------------------ offers while typing

const pickRow = (i, kids, act) => h("button.pick" + (i === 0 ? ".on" : ""), { type: "button", onclick: () => { fresh($q); act(); } }, kids);
async function offer() {
  const at = $text.selectionStart, before = $text.value.slice(0, at), jid = cur.jid;
  let m;
  if ((m = /^\/(\S*)$/.exec($text.value))) {
    const list = await quickList(jid);
    if (cur?.jid !== jid || !$text?.value.startsWith("/")) return;
    const w = m[1].toLowerCase(), hits = list.filter((q) => q.shortcut.toLowerCase().includes(w)).slice(0, 8);
    return void fresh($q, h("div.picks", null, hits.map((q, i) => pickRow(i, [h("b", null, "/" + q.shortcut), h("span.cut.muted.grow", { dir: "auto" }, q.text || q.file), q.file && icon("clip", true)], () => useQuick(q))), pickRow(hits.length ? 1 : 0, [icon("plus", true), h("span", null, T("New quick reply"))], () => { $text.value = ""; typed(); quickEdit(); })));
  }
  if ((m = /(?:^|\s)@([^\s@]*)$/.exec(before)) && cur.group) {
    const w = m[1].toLowerCase(), all = (myGroup()?.people || []).filter((p) => !p.me && (p.name.toLowerCase().includes(w) || p.phone.includes(w || "-"))).slice(0, 8);
    if (all.length) return void fresh($q, h("div.picks", null, all.map((p, i) => pickRow(i, [avatar(p, true), h("span.grow.cut.side", { dir: "auto" }, p.name)], () => { $text.setRangeText("", at - w.length - 1, at, "end"); addMention(p); }))));
  }
  if ((m = /(?:^|\s):([\p{L}\d_+-]{2,})$/u.exec(before))) {
    const all = findEmoji(m[1], 8);
    if (all.length) return void fresh($q, h("div.picks", null, all.map(([e, n], i) => pickRow(i, [h("span.big2", null, e), h("span.muted", null, n)], () => { $text.setRangeText(e + " ", at - m[1].length - 1, at, "end"); usedEmoji(e); typed(); $text.focus(); }))));
  }
  if ($q.querySelector(".picks")) fresh($q);
}
function addMention(p) { people.set("@" + p.name, p.jid); insert("@" + p.name + " "); }

async function quickList(jid) {
  if (quick?.jid !== jid || Date.now() - quick.at > 20000) try { quick = { jid, at: Date.now(), list: await api("/quick?chat=" + encodeURIComponent(jid)) }; } catch { return []; }
  return quick.list;
}
function useQuick(q) {
  if (q.file) return void dialog(T("Quick reply") + " /" + q.shortcut, [h("div.file", null, icon("file"), h("span.grow.cut", { dir: "auto" }, q.file)), q.text && h("div.txt", { dir: "auto" }, q.text)], [[T("Send"), () => go(() => ask("quick_send", { chat: cur.jid, id: q.id })).then((r) => { $text.value = ""; typed(); reload(); return r; })]]);
  $text.value = q.text; typed(); $text.focus();
  ask("quick_used", { id: q.id }).catch(() => {});
}
/** Your saved answers that fit what they just wrote. */
async function fits() {
  const jid = cur?.jid, last = msgs[msgs.length - 1];
  if (!jid || isChannel(jid) || S.options.suggest_replies === false || $text?.value || (last && last.me)) return;
  const list = (await quickList(jid)).filter((q) => q.fits);
  if (cur?.jid !== jid || !$text || $text.value || $q.firstChild || !list.length) return;
  fresh($q, h("div.sugg", null, list.map((q) => h("button.chip", { type: "button", title: q.text, onclick: () => { fresh($q); useQuick(q); } }, "/" + q.shortcut, " ", h("span.muted", { dir: "auto" }, q.text.slice(0, 40)))), h("button.chip", { type: "button", "aria-label": T("Close"), onclick: () => fresh($q) }, icon("x", true))));
}

const lookLink = later(async () => {
  const jid = cur?.jid, link = linkIn($text?.value);
  if (!link || S.options.link_previews === false || noCard.has(link) || editing) { if (card) { card = null; drawCard(); } return; }
  if (card?.of === link) return;
  card = { of: link, loading: true }; drawCard();
  let p = null;
  try { p = await ask("preview", { text: link }); } catch {}
  if (cur?.jid !== jid || card?.of !== link) return;
  card = p ? { ...p, of: link } : null; drawCard();
}, 600);
function drawCard() {
  if (!$cards) return;
  fresh($cards, card && h("div.re", null, card.thumb && h("img.mini", { src: "data:image/jpeg;base64," + card.thumb, alt: "" }), h("div.grow", null, h("div.cut", { dir: "auto" }, card.loading ? T("Loading preview…") : card.title), card.description && h("div.cut.small.muted", { dir: "auto" }, card.description), h("div.cut.small.muted", { dir: "ltr" }, card.of)), ib("x", T("Send without preview"), () => { noCard.add(card.of); card = null; drawCard(); })));
}

// ------------------------------------------------------------------ sending

function actButton() {
  if (rec) return rec.bar();
  if ($text.value.trim() || editing || isChannel(cur.jid) || !navigator.mediaDevices || !window.MediaRecorder) {
    const later1 = (e) => { if (!editing && !isChannel(cur.jid)) menu(e, [["send", T("Send now"), send], ["clock", T("Schedule message…"), () => scheduleDialog(cur, $text.value)], card && ["link", T("Send without preview"), () => { noCard.add(card.of); card = null; send(); }]]); };
    return h("button.ib.on", { type: "button", title: T("Right-click to schedule"), "aria-label": T("Send"), onclick: send, oncontextmenu: later1, ...hold(later1) }, icon(editing ? "one" : "send"));
  }
  return ib("mic", T("Record a voice message"), record);
}

async function send() {
  let text = $text.value.trim();
  const jid = cur.jid, r = reply, ed = editing, raw = $text.value, tags = [], c = card;
  if (!text) return;
  if (S.options.emoji_replace !== false) text = text.replace(/(^|\s)(\S{2,4})$/, (a, s, w) => (EMOTICONS[w] ? s + EMOTICONS[w] : a));
  for (const [name, who] of [...people].sort((a, b) => b[0].length - a[0].length)) if (text.includes(name)) { text = text.split(name).join("@" + who.split("@")[0]); tags.push(who); }
  $text.value = drafts[jid] = ""; reply = editing = card = null; undoAi = null; drawRe(); drawCard(); grow(); fresh($q); $text.focus();
  const ok = await go(() => (ed ? tool("edit_message", { chat: jid, message_id: ed.id, text }) : ask("send", { to: jid, text, mentions: tags, preview: !!c || (S.options.link_previews !== false && !!linkIn(text) && !noCard.has(linkIn(text))), ...(r ? { reply: { chat: r.chat, id: r.id } } : {}) })));
  if (!ok && cur?.jid === jid && $text && !$text.value) { $text.value = drafts[jid] = raw; reply = r; editing = ed; drawRe(); grow(); }
  if (ok) unreadAt = null;
  reload();
}

function scheduleDialog(c, text) {
  const t = h("textarea.f", { value: text || "", rows: 4, dir: "auto", placeholder: T("Message"), "aria-label": T("Message") }), at = whenPick();
  dialog(`${T("Schedule message")}: ${c.name}`, [t, at, S.server && !S.runs_here ? h("p.small.muted", null, T("They stop when this PC is off or asleep.")) : null], [[T("Schedule"), async () => {
    if (!t.value.trim()) return t.focus(), false;
    if (!(at.ts() > now())) return toast(T("Pick a time in the future"), true), false;
    const r = await go(() => tool("schedule_message", { to: c.jid, text: t.value.trim(), at: at.ts() }), `${T("Scheduled for")} ${whenLong(at.ts())}`);
    if (r && $text && cur?.jid === c.jid && $text.value === text) { $text.value = ""; typed(); }
    return !!r;
  }]]);
}

// ------------------------------------------------------------------ attaching

function attachMenu(e) {
  const jid = cur.jid, channel = isChannel(jid);
  menu(e, [["image", T("Photos & videos"), () => pickFiles({ many: true, accept: "image/*,video/*" }, sendFiles)], navigator.mediaDevices && ["camera", T("Camera"), () => camera((f) => sendFiles([f]))], !channel && ["file", T("Document"), () => pickFiles({ many: true }, sendFiles)],
    !channel && ["person", T("Contact"), () => pickChats(T("Send contact"), { people: "only", button: T("Send") }, (all) => go(async () => { for (const c of all) await tool("send_contact", { to: jid, contact: c.jid }); }).then((r) => { reload(); return r; }))],
    !channel && ["place", T("Location"), locationDialog], ["poll", T("Poll"), pollDialog], !channel && ["event", T("Event"), eventDialog], !channel && ["sticker", T("New sticker"), newSticker], !channel && "-",
    !channel && ["bolt", T("Quick reply   ( / )").replace(/ {3}.*/, ""), () => { $text.value = "/"; typed(); $text.focus(); }], !channel && ["box", T("Message box…"), () => boxDialog({ to: cur })], !channel && ["flow", T("Start a flow…"), () => startFlow(cur)], !channel && ["clock", T("Schedule message…"), () => scheduleDialog(cur, $text.value)], !channel && narrow.matches && ["ai", T("AI: rewrite or translate"), () => writeMenu(spot(e))]]);
}

function pollDialog() {
  const jid = cur.jid, q = h("input.f", { dir: "auto", placeholder: T("Ask question"), "aria-label": T("Ask question"), maxLength: 255 }), box = h("div.stack"), many = sw(true, T("Allow multiple answers"), async () => {});
  const more = () => { const last = box.lastElementChild; if ((!last || last.value.trim()) && box.children.length < 12) box.append(h("input.f", { dir: "auto", placeholder: T("Add option"), "aria-label": T("Add option"), maxLength: 100, oninput: more })); };
  more(); box.append(h("input.f", { dir: "auto", placeholder: T("Add option"), "aria-label": T("Add option"), maxLength: 100, oninput: more }));
  dialog(T("Create poll"), [q, box, setRow(T("Allow multiple answers"), many)], [[T("Send"), async () => {
    const options = uniq([...box.children].map((i) => i.value.trim()).filter(Boolean), (x) => x);
    if (!q.value.trim()) return q.focus(), false;
    if (options.length < 2) return toast(T("A poll needs at least two different options."), true), false;
    const r = await go(() => tool("send_poll", { to: jid, question: q.value.trim(), options, multiple: many.getAttribute("aria-checked") === "true" }));
    reload(); return !!r;
  }]]);
}
function eventDialog() {
  const jid = cur.jid, name = h("input.f", { dir: "auto", placeholder: T("Event name"), "aria-label": T("Event name") }), about = h("textarea.f", { dir: "auto", rows: 2, placeholder: T("Description (optional)"), "aria-label": T("Description (optional)") }), place = h("input.f", { dir: "auto", placeholder: T("Location (optional)"), "aria-label": T("Location (optional)") });
  const from = whenField(), to = whenField(now() + 7200), end = h("input", { type: "checkbox", onchange: () => (to.hidden = !end.checked) }), call = select([["", T("No call link")], ["video", T("Video call link")], ["voice", T("Voice call link")]], "", () => {}, { name: T("Call link") });
  to.hidden = true;
  dialog(T("Create event"), [name, about, h("label.stack.small.muted", null, T("When"), from), h("label.row", null, end, T("End (optional)")), to, place, call], [[T("Send"), async () => {
    if (!name.value.trim()) return name.focus(), false;
    const r = await go(() => tool("send_event", { to: jid, name: name.value.trim(), start_ts: from.ts(), ...(about.value.trim() && { description: about.value.trim() }), ...(end.checked && { end_ts: to.ts() }), ...(place.value.trim() && { place: place.value.trim() }), ...(call.value && { call_link: call.value }) }));
    reload(); return !!r;
  }]]);
}
function locationDialog() {
  const jid = cur.jid, name = h("input.f", { dir: "auto", placeholder: T("Place name (optional)"), "aria-label": T("Place name (optional)") }), lat = h("input.f", { type: "number", step: "any", dir: "ltr", placeholder: T("Latitude"), "aria-label": T("Latitude") }), lon = h("input.f", { type: "number", step: "any", dir: "ltr", placeholder: T("Longitude"), "aria-label": T("Longitude") });
  // a link copied from a map works too
  lat.onpaste = (e) => { const m = /(-?\d{1,3}\.\d+)[,\s!]+(?:4d)?(-?\d{1,3}\.\d+)/.exec(e.clipboardData.getData("text")); if (m) { e.preventDefault(); lat.value = m[1]; lon.value = m[2]; } };
  dialog(T("Send location"), [navigator.geolocation && h("button.b", { type: "button", onclick: (e) => { const b = e.currentTarget; b.disabled = true; navigator.geolocation.getCurrentPosition((p) => { b.disabled = false; lat.value = p.coords.latitude.toFixed(6); lon.value = p.coords.longitude.toFixed(6); }, () => { b.disabled = false; toast(T("This device didn't share its location"), true); }, { enableHighAccuracy: true, timeout: 15000 }); } }, icon("place", true), " ", T("Where I am now")), h("div.row", null, lat, lon), name], [[T("Send"), async () => {
    if (!lat.value || !lon.value) return lat.focus(), false;
    const r = await go(() => tool("send_location", { to: jid, latitude: +lat.value, longitude: +lon.value, ...(name.value.trim() && { name: name.value.trim() }) }));
    reload(); return !!r;
  }]]);
}

// ------------------------------------------------------------------ emoji, GIFs and stickers

/** Can this computer draw it? Only the newest emoji are in doubt: one without a picture is drawn as an empty box in the text's own colour. */
const canDraw = (() => {
  const c = h("canvas", { width: 20, height: 20 }).getContext("2d", { willReadFrequently: true });
  if (!c) return () => true;
  c.font = "16px 'Segoe UI Emoji', 'Apple Color Emoji', 'Noto Color Emoji', sans-serif"; c.textBaseline = "top"; c.fillStyle = "#f0f";
  return (e) => {
    if (!/[\u{1fa70}-\u{1faff}\u{1f6d6}-\u{1f6df}]/u.test(e)) return true;
    c.clearRect(0, 0, 20, 20); c.fillText(e, 0, 1);
    const d = c.getImageData(0, 0, 20, 20).data;
    for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 200 && d[i + 1] > 40) return true;
    return false;
  };
})();
const allEmoji = EMOJI.map(([group, all]) => [group, all.split("|").map((x) => { const i = x.indexOf(" "); return [x.slice(0, i), x.slice(i + 1)]; }).filter((x) => canDraw(x[0]))]);
function findEmoji(word, n) {
  const w = word.toLowerCase().replace(/_/g, " "), out = [[], [], []];
  for (const [, all] of allEmoji) for (const e of all) {
    const he = EMOJI_HE[e[0].replace(/\ufe0f/g, "")] || "", words = (e[1] + " " + he).split(" ");
    const s = words.includes(w) ? 0 : words.some((x) => x.startsWith(w)) ? 1 : e[1].includes(w) ? 2 : -1;
    if (s >= 0) out[s].push([e[0], lang === "he" && he ? he.split(" ")[0] : e[1]]);
  }
  return out.flat().slice(0, n);
}
const saveRecent = later(() => ask("option", { key: "recent_emoji", value: S.options.recent_emoji }).catch(() => {}), 1500);
function usedEmoji(e) { S.options.recent_emoji = [e, ...(S.options.recent_emoji || []).filter((x) => x !== e)].slice(0, 32); saveRecent(); }

function emojiGrid(pick) {
  const box = h("div.scroll.emojis"), one = ([e, n]) => h("button", { type: "button", title: n, "aria-label": n, onclick: () => { usedEmoji(e); pick(e); } }, e);
  const all = () => {
    const recent = S.options.recent_emoji || [];
    fresh(box, recent.length > 0 && h("section", null, h("div.cap", null, T("Recent")), h("div.eg", null, recent.map((e) => one([e, e])))), allEmoji.map(([g, list], i) => h("section", { "data-g": i }, h("div.cap", null, T(g)), h("div.eg", null, list.map(one)))));
  };
  const q = h("input", { type: "search", placeholder: T("Search emoji"), "aria-label": T("Search emoji"), oninput: () => { const t = q.value.trim(); if (!t) return all(); const f = findEmoji(t, 200); fresh(box, f.length ? h("div.eg", null, f.map(one)) : empty(T("No emoji found"))); }, onkeydown: (e) => { if (e.key === "Enter") { e.preventDefault(); box.querySelector("button")?.click(); } } });
  all();
  return h("div.emojibox", null, h("div.search", null, icon("search", true), q), h("div.egs", null, allEmoji.map(([g, list], i) => h("button", { type: "button", title: T(g), "aria-label": T(g), onclick: () => { q.value = ""; if (!box.querySelector("section")) all(); box.querySelector(`[data-g="${i}"]`)?.scrollIntoView({ block: "start" }); } }, list[0][0]))), box);
}
function anyEmoji(title, pick) { const close = dialog(title, emojiGrid((e) => { close(); pick(e); }), []); }

function togglePanel(kind) {
  if (!$panel?.isConnected) return;
  panel = panel === kind ? null : kind;
  if (!panel) return void (fresh($panel), $text.focus());
  const box = h("div.panelbody"), tabs = chips([["emoji", T("Emoji")], ["gif", T("GIFs")], ["sticker", T("Stickers")]], panel, (k) => k !== panel && togglePanel(k));
  fresh($panel, h("div.panel", null, h("div.row", null, tabs, h("span.grow"), ib("x", T("Close"), () => togglePanel(panel))), box));
  if (panel === "emoji") { box.append(emojiGrid(insert)); if (!touch) box.querySelector("input").focus(); return; }
  const gif = panel === "gif", jid = cur.jid;
  box.append(spin());
  go(() => ask("recent", { kind: panel })).then((list) => {
    if (!box.isConnected) return;
    const again = (m) => { const r = reply; reply = null; drawRe(); go(() => ask("again", { chat: m.chat, id: m.id, to: jid, ...(r && r.chat === jid ? { reply: { chat: r.chat, id: r.id } } : {}) })).then(() => { if (narrow.matches) togglePanel(panel); reload(); }); };
    fresh(box, h("div.scroll.stks" + (gif ? ".gifs" : ""), null, !gif && h("button.newstk", { type: "button", onclick: newSticker }, icon("plus"), T("New sticker")), (list || []).map((m) => h("button", { type: "button", "aria-label": gif ? "GIF" : T("Sticker"), onclick: () => again(m) }, gif ? h("video", { src: mediaUrl(m), muted: true, loop: true, playsInline: true, preload: "metadata", onmouseenter: (e) => e.target.play().catch(() => {}), onmouseleave: (e) => e.target.pause() }) : h("img", { src: mediaUrl(m), alt: "", loading: "lazy" }))), !list?.length && empty(T(gif ? "GIFs you send and receive show up here." : "Stickers you send and receive show up here."))));
  });
}
function newSticker() { const jid = cur.jid; pickFiles({ accept: "image/*" }, ([f]) => cropPhoto(f, (b) => go(() => upload(jid, { as: "sticker", name: "sticker.png" }, b)).then(reload), { free: true, title: T("New sticker"), type: "image/png", button: T("Send") })); }

// ------------------------------------------------------------------ Claude helps writing

const HOW = [["improve", N("Improve writing")], ["fix", N("Fix spelling & grammar")], ["shorter", N("Make shorter")], ["friendly", N("Make friendlier")], ["formal", N("Make more formal")], ["en", N("Translate to English")], ["he", N("Translate to Hebrew")]];
function writeMenu(e) {
  const has = !!$text.value.trim();
  menu(e, [undoAi != null && ["undo", T("Undo AI change"), () => { $text.value = undoAi; undoAi = null; typed(); }], ["chat", T("Suggest replies"), suggest], ["bolt", T("Quick replies"), () => { $text.value = "/"; typed(); $text.focus(); }], ["box", T("Message box…"), () => boxDialog({ to: cur })], "-",
    ...(has ? HOW.map(([how, t]) => ["ai", T(t), () => rewrite(how)]) : [h("div.menuhead.small.muted", null, T("Type a message first to rewrite or translate it"))])]);
}
async function rewrite(how) {
  const was = $text.value, jid = cur.jid;
  fresh($q, h("div.sugg.muted", null, T("Working…")));
  const r = await go(() => ask("ai", { what: "rewrite", text: was, how }));
  if ($q) fresh($q);
  if (r && cur?.jid === jid && $text) { undoAi = was; $text.value = r.text; typed(); $text.focus(); toast(T("Done"), false, [T("Undo"), () => { if ($text) { $text.value = undoAi ?? was; undoAi = null; typed(); } }]); }
}
async function suggest() {
  const jid = cur.jid;
  fresh($q, h("div.sugg.muted", null, T("Writing suggestions…")));
  const r = await go(() => ask("ai", { what: "suggest", chat: jid }));
  if (cur?.jid !== jid || !$q) return;
  fresh($q, r && h("div.sugg.tall", null, h("div.row.small.muted", null, h("span.grow", null, T("Click a reply to put it in the message box")), ib("x", T("Close"), () => fresh($q))), r.replies.map((t) => h("button.reply", { type: "button", dir: "auto", onclick: () => { $text.value = t; fresh($q); typed(); $text.focus(); } }, t))));
}

// ------------------------------------------------------------------ voice messages

async function record() {
  let stream;
  try { stream = await navigator.mediaDevices.getUserMedia({ audio: true }); } catch { return toast(T("Your microphone isn't available"), true); }
  const jid = cur.jid, r = reply, parts = [], m = new MediaRecorder(stream), ctx = new AudioContext(), look = ctx.createAnalyser(), data = new Uint8Array(256), levels = [];
  ctx.createMediaStreamSource(stream).connect(look); look.fftSize = 256;
  m.ondataavailable = (e) => parts.push(e.data);
  let secs = 0, keep = false, heard = null;
  const time = h("span.rtime", { role: "timer" }, "0:00"), wave = h("div.rwave"), paint = () => fresh(wave, levels.slice(-34).map((v) => h("i", { style: { height: Math.max(8, v) + "%" } })));
  const stop = (k) => { if (rec !== mine) return; keep = k; clearInterval(timer); rec = null; m.stop(); };
  const mine = (rec = { stop, bar: () => h("span.row.recbar", null, ib("bin", T("Cancel"), () => stop(false)), h("span.dotrec" + (m.state === "paused" ? ".off" : "")), time, wave, ib(m.state === "paused" ? "mic" : "pause", T(m.state === "paused" ? "Resume" : "Pause"), () => { m.state === "paused" ? m.resume() : m.pause(); grow(); }), h("button.ib.on", { type: "button", "aria-label": T("Send"), title: T("Send"), onclick: () => stop(true) }, icon("send"))) });
  let tick = 0;
  const timer = setInterval(() => {
    if (m.state !== "recording") return;
    look.getByteTimeDomainData(data);
    levels.push(Math.min(100, (Math.max(...data) - 128) * 1.6)); paint();
    if (++tick % 8 === 0) { secs++; time.textContent = length(secs); if (secs >= 900) stop(true); }
  }, 125);
  m.onstop = async () => {
    stream.getTracks().forEach((t) => t.stop()); ctx.close(); $talk?.querySelector(".write")?.classList.remove("recording"); if ($text) grow();
    if (!keep) return;
    if (secs < 1) return toast(T("Too short. Hold on a little longer."));
    await go(async () => {
      // to what WhatsApp's voice messages are made from: 48 kHz, one channel, 16 bits
      const c = new AudioContext(), a = await c.decodeAudioData(await new Blob(parts, { type: m.mimeType }).arrayBuffer()); c.close();
      const o = new OfflineAudioContext(1, Math.ceil(a.duration * 48000), 48000), s = o.createBufferSource();
      s.buffer = a; s.connect(o.destination); s.start();
      const f = (await o.startRendering()).getChannelData(0), pcm = new Int16Array(f.length);
      for (let i = 0; i < f.length; i++) pcm[i] = Math.max(-1, Math.min(1, f[i])) * 32767;
      await upload(jid, { as: "voice", reply_to: r && r.chat === jid ? r.id : "" }, pcm.buffer);
    });
    if (cur?.jid === jid) { reply = null; drawRe(); }
    reload();
  };
  m.start(); $talk.querySelector(".write").classList.add("recording"); grow();
}
