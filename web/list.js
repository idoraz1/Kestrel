// The list of chats: your lists, search, choosing several, and starting something new.
"use strict";

let chats = [], filter = "all", query = "", listLimit = 100, shelf = "", picked = null;
const drafts = {};
let $list, $chips, $due;

function chatsPane(el) {
  query = ""; listLimit = 100;
  const search = h("input", { type: "search", placeholder: T("Search or start a new chat"), "aria-label": T("Search or start a new chat"), oninput: later(() => { query = search.value.trim(); $chips.hidden = !!query || !!shelf; loadChats(); }, 220),
    onkeydown: (e) => { if (e.key === "Escape" && search.value) { e.preventDefault(); search.value = query = ""; $chips.hidden = !!shelf; loadChats(); } else if (e.key === "Enter" || e.key === "ArrowDown") { const b = $list.querySelector("button.chat"); if (b) { e.preventDefault(); e.key === "Enter" ? b.click() : b.focus(); } } } });
  $list = h("div.scroll", {
    onscroll: () => { if (!query && chats.length >= listLimit && $list.scrollTop + $list.clientHeight > $list.scrollHeight - 600) { listLimit += 200; loadChats(); } },
    onkeydown: (e) => { const rows = [...$list.querySelectorAll("button.chat")], i = rows.indexOf(document.activeElement); if (i >= 0 && !e.ctrlKey && (e.key === "ArrowDown" || e.key === "ArrowUp")) { e.preventDefault(); rows[i + (e.key === "ArrowDown" ? 1 : -1)]?.focus(); } },
  });
  $chips = h("div.chips"); $due = h("div");
  $chips.hidden = !!shelf;
  fresh(el, h("div.head"), h("div.offline", { hidden: !isOffline }, T("No connection. Trying again…")), $due, h("div.search", null, icon("search", true), search), $chips, $list);
  drawHead(); drawChips(); drawDue(); loadChats();
}

function drawHead() {
  const head = $side?.querySelector(".head");
  if (!head || view !== "chats") return;
  if (picked) {
    const all = () => chats.filter((c) => picked.has(c.jid)), each = async (act) => { for (const c of all()) if (!(await go(() => act(c)))) break; stopPicked(); loadChats(); };
    const some = (k) => all().some((c) => !c[k]);
    return void fresh(head, ib("x", T("Cancel"), stopPicked), h("h2.grow", null, `${picked.size} ${T("selected")}`),
      picked.size > 0 && [ib("archive", T(shelf === "archived" ? "Unarchive" : "Archive"), () => each((c) => act(c, shelf === "archived" ? "unarchive" : "archive"))), ib("pin", T(some("pinned") ? "Pin" : "Unpin"), () => { const v = some("pinned") ? "pin" : "unpin"; each((c) => act(c, v)); }),
        ib("mute", T(some("muted") ? "Mute" : "Unmute"), () => { const v = some("muted") ? "mute" : "unmute"; each((c) => act(c, v)); }), ib("dot", T("Mark as read"), () => each((c) => tool("mark_read", { chat: c.jid })))]);
  }
  if (shelf) return void fresh(head, ib("back", T("Back"), () => goTo("")), h("h2.grow", null, T(shelf === "archived" ? "Archived" : "Locked chats")), shelf === "locked" && ib("lock", T("Close the locked chats"), shutLocked));
  fresh(head, h("h2.grow", null, T("Chats")), ib("plus", T("New chat"), newChat), ib("more", T("Menu"), (e) => menu(e, [
    ["people", T("New group"), newGroup], ["community", T("New community"), newCommunity], ["add", T("New contact"), () => newContact()], ["star", T("Starred messages"), () => goTo("starred")],
    ["check", T("Select chats"), () => { picked = new Set(); drawHead(); drawRows(); }], ["two", T("Mark all as read"), () => go(() => ask("read_all")).then(loadChats)], "-",
    ["gear", T("Settings"), () => goTo("settings")], M.locked && S.unlocked && ["lock", T("Close the locked chats"), shutLocked], ["out", T("Sign out"), signOut]])));
}
const act = (c, action, more) => tool("chat_action", { chat: c.jid, action, ...more });
const chatAct = (c, action, more) => go(() => act(c, action, more)).then(() => { loadChats(); if (cur?.jid === c.jid) loadMessages(); });
function stopPicked() { picked = null; drawHead(); drawRows(); }

function drawChips() {
  if (!$chips?.isConnected) return;
  const one = (id, t, more) => h("button.chip" + (filter === id ? ".on" : ""), { type: "button", "aria-pressed": String(filter === id), onclick: () => { filter = filter === id ? "all" : id; listLimit = 100; drawChips(); loadChats(); $list.scrollTop = 0; }, ...more }, t);
  if (filter.startsWith("list:") && !M.lists.some((l) => "list:" + l.id === filter)) filter = "all";
  fresh($chips, one("all", T("All")), one("unread", T("Unread")), one("favorites", T("Favorites")), one("groups", T("Groups")), one("waiting", T("Needs reply"), { title: T("Chats that wait for your answer") }),
    M.lists.map((l) => { const m = (e) => listMenu(e, l); return one("list:" + l.id, l.name, { oncontextmenu: m, dir: "auto", ...hold(m) }); }),
    filter.startsWith("list:") && h("button.chip", { type: "button", "aria-label": T("Edit or delete this list"), title: T("Edit or delete this list"), onclick: (e) => listMenu(e, M.lists.find((l) => "list:" + l.id === filter)) }, icon("edit", true)),
    h("button.chip", { type: "button", title: T("New list"), "aria-label": T("New list"), onclick: () => newList() }, icon("plus", true)));
}
function listMenu(e, l) {
  menu(e, [["edit", T("Edit list name"), () => askText(T("Edit list name"), { value: l.name, hint: T("List name") }, (name) => go(() => ask("list_rename", { id: l.id, name })).then(after))],
    ["check", T("Add chats"), () => pickChats(l.name, { chosen: chats.filter((c) => l.chats.includes(c.jid)), min: 0, button: T("Save") }, (all) => go(async () => {
      const now = all.map((c) => c.jid);
      for (const c of now.filter((j) => !l.chats.includes(j))) await ask("list_set", { id: l.id, chat: c, on: true });
      for (const c of l.chats.filter((j) => !now.includes(j))) await ask("list_set", { id: l.id, chat: c, on: false });
    }).then(after))],
    ["bin", T("Delete list"), () => sure(T("Delete list") + "?", T("Its chats stay where they are."), T("Delete list"), () => go(() => ask("list_delete", { id: l.id })).then(after)), true]]);
}
const after = async (r) => { if (r === null) return null; await marks(); loadChats(); return r; };
function newList(first) {
  let name = "";
  const f = h("input.f", { placeholder: T("List name, like Work or Family"), "aria-label": T("List name"), dir: "auto", maxLength: 100, oninput: () => (name = f.value.trim()) });
  pickChats(T("New list"), { top: f, chosen: first ? [first] : [], min: 0, button: T("Create") }, (all) => { if (!name) return f.focus(), null; return go(() => ask("list_new", { name, chats: all.map((c) => c.jid) })).then((r) => { if (r) filter = "list:" + r.id; return after(r); }); });
}

/** Reminders that came up wait here until they're done. */
async function drawDue() {
  if (!$due?.isConnected) return;
  if (!M.due || shelf) return void fresh($due);
  try {
    const v = await api("/automations"), due = v.reminders.filter((r) => r.due || r.at <= now());
    fresh($due, due.slice(0, 3).map((r) => h("div.due", null, icon("bell", true), h("button.grow", { onclick: () => openChat(r.chat) }, h("b", { dir: "auto" }, r.name), h("div.small.cut", { dir: "auto" }, r.text)),
      btn(T("Done"), () => go(() => tool("finish_reminder", { id: Number(r.id) })).then(marks), "p"), btn(T("Later"), (e) => menu(e, [[60, N("In 1 hour")], [180, N("In 3 hours")], [1440, N("Tomorrow")], [10080, N("In a week")]].map(([m, t]) => ["clock", T(t), () => go(() => ask("remind_later", { id: r.id, minutes: m })).then(marks)]))))));
  } catch {}
}

let listTurn = 0, found = null;
async function loadChats() {
  if (view !== "chats" || !$list?.isConnected) { // other screens still need the names
    if (!chats.length) try { chats = await api("/chats?limit=100"); } catch {}
    return;
  }
  const turn = ++listTurn, q = query, p = new URLSearchParams({ q, limit: listLimit });
  if (shelf) p.set("show", shelf); else if (q) p.set("show", "any");
  else if (filter.startsWith("list:")) { p.set("show", "chats"); p.set("only", (M.lists.find((l) => "list:" + l.id === filter)?.chats || []).join(",") || "none"); }
  else if (filter !== "all") p.set("show", filter);
  try {
    const list = await api("/chats?" + p), more = q.length > 1 && !shelf ? await api("/find?q=" + encodeURIComponent(q)) : null;
    if (turn !== listTurn) return;
    chats = list; found = more;
    if (cur) { const c = list.find((c) => c.jid === cur.jid); if (c) { cur = { ...cur, ...c }; subtitle(); } }
    drawRows();
  } catch (e) {
    if (turn !== listTurn) return;
    if (shelf === "locked") { S.unlocked = false; return fresh($list, unlockForm()); }
    if (!$list.children.length) fresh($list, empty(e.message));
  }
}

function drawRows() {
  if (!$list?.isConnected || view !== "chats") return;
  const q = query, top = $list.scrollTop, rows = [];
  if (!shelf && !q && filter === "all" && !picked) {
    if (M.locked) rows.push(line("lock", T("Locked chats"), () => goTo("locked")));
    if (M.archived) rows.push(line("archive", T("Archived"), () => goTo("archived"), { end: h("span.small.muted", null, M.archived) }));
  }
  if (q && chats.length) rows.push(h("div.cap", null, T("Chats")));
  rows.push(chats.map(chatRow));
  if (q && found) {
    const people = found.people.filter((p) => !chats.some((c) => c.jid === p.jid)), digits = q.replace(/[\s()+-]/g, "");
    if (people.length) rows.push(h("div.cap", null, T("Contacts")), people.map((p) => personRow(p, () => openChat(p.jid))));
    if (/^\d{7,15}$/.test(digits) && !chats.some((c) => c.phone === digits) && !people.some((p) => p.phone === digits)) rows.push(line("chat", `${T("Chat with")} +${digits}`, () => chatWithNumber(digits)));
    if (/^@\w/.test(q)) rows.push(line("person", `${T("Find username")} ${q}`, () => findUser(q)));
    if (found.messages.length) rows.push(h("div.cap", null, T("Messages")), found.messages.map((m) => h("button.chat", { onclick: () => openChat(m.chat, m.id) }, h("div.t", null, h("div.l", null, h("div.grow.cut.side", { dir: "auto" }, m.chat_name), h("time", null, when(m.ts))), h("div.small.muted.two.side", { dir: "auto" }, marked(m.text, q))))));
  }
  if (!rows.flat(9).length) rows.push(empty(T(q ? "Nothing found" : "No chats here")));
  fresh($list, rows);
  $list.scrollTop = top;
}
/** The words you looked for, in bold, with some of the text before them. */
function marked(text, q) {
  const i = text.toLowerCase().indexOf(q.toLowerCase());
  if (i < 0) return text.slice(0, 160);
  const from = Math.max(0, i - 40);
  return [from ? "…" : "", text.slice(from, i), h("b", null, text.slice(i, i + q.length)), text.slice(i + q.length, i + q.length + 120)];
}

const TICKS = [["clock"], ["one"], ["two"], ["two", "read"], ["two", "read"]];
function chatRow(c) {
  const m = (e) => chatMenu(e, c), d = drafts[c.jid], t = typingIn[c.jid], on = picked?.has(c.jid), tick = !d && !t && c.status > 0 && TICKS[c.status];
  return h("button.chat" + (c.jid === cur?.jid ? ".on" : "") + (c.unread ? ".new" : ""), { type: "button", "data-jid": c.jid, title: c.last, onclick: () => { if (!picked) return openChat(c.jid); on ? picked.delete(c.jid) : picked.add(c.jid); drawHead(); drawRows(); }, oncontextmenu: m, ...hold(m),
    draggable: !touch, ondragstart: (e) => e.dataTransfer.setData("text/kestrel-chat", c.jid) },
    picked ? h("span.tickbox" + (on ? ".on" : ""), null, on && icon("one", true)) : null, avatar(c),
    h("div.t", null, h("div.l", null, h("div.grow.cut.side.name", { dir: "auto" }, c.name), c.stage && h("span.stage", { title: T("On the board") }, T(c.stage)), h("time", null, when(c.ts))),
      h("div.l", null, tick && h("span.tick" + (tick[1] ? ".read" : ""), null, icon(tick[0], true)), h("div.grow.cut.muted.small.side.last", { dir: "auto" }, t ? h("span.typing", null, (c.group && t.who ? t.who + " " : "") + T("typing…")) : d ? [h("span.draft", null, T("Draft:") + " "), d] : rich(c.last || "", null, true)),
        c.flow && h("span.muted", { title: T("A flow is running here:").replace(/:$/, "") }, icon("flow", true)), c.note && h("span.muted", { title: T("Notes") }, icon("note", true)), c.reacted && h("span.reacted", { title: T("Reacted") }, c.reacted), c.muted && h("span.muted", { title: T("Notifications muted") }, icon("mute", true)), c.pinned && h("span.muted", { title: T("Pin") }, icon("pin", true)),
        c.mention && h("span.badge", { title: T("Mention") }, "@"), c.unread ? h("span.badge" + (c.muted ? ".quiet" : ""), null, c.unread > 0 ? c.unread : "") : null, !touch && !picked && h("span.chev", { onclick: m, title: T("More") }, icon("down", true)))));
}
function drawTyping(jid) { const el = $list?.querySelector(`.chat[data-jid="${CSS.escape(jid)}"]`), c = chats.find((c) => c.jid === jid); if (el && c && view === "chats") el.replaceWith(chatRow(c)); }

/** The same place for a second menu. */
const spot = (e) => { const at = e.currentTarget, o = { type: e.type, clientX: e.clientX, clientY: e.clientY, currentTarget: at, preventDefault() {}, stopPropagation() {} }; return o; };

function chatMenu(e, c, open) {
  const at = spot(e);
  menu(e, [
    ["out", T("Open in new window"), () => window.open("#/chat/" + encodeURIComponent(c.jid), "_blank", "popup,width=760,height=820")], open && ["x", T("Close chat"), () => goTo(shelf)],
    open && ["info", T(c.group ? "Group info" : "Contact info"), openInfo], open && ["check", T("Select messages"), () => startPicking()], open && ["search", T("Search"), findIn], open && "-",
    ["archive", T(c.archived ? "Unarchive chat" : "Archive chat"), () => chatAct(c, c.archived ? "unarchive" : "archive")],
    c.muted ? ["sound", T("Unmute notifications"), () => chatAct(c, "unmute")] : ["mute", T("Mute notifications") + "…", () => menu(at, [[8, N("8 hours")], [168, N("1 week")], [0, N("Always")]].map(([hours, t]) => ["clock", T(t), () => chatAct(c, "mute", { hours })]))],
    ["pin", T(c.pinned ? "Unpin chat" : "Pin chat"), () => chatAct(c, c.pinned ? "unpin" : "pin")], ["star", T(c.favorite ? "Remove from favorites" : "Add to favorites"), () => chatAct(c, c.favorite ? "unfavorite" : "favorite")],
    ["tag", T("Add to list") + "…", () => menu(at, [...M.lists.map((l) => { const on = l.chats.includes(c.jid); return [on ? "check" : "plus", l.name, () => go(() => ask("list_set", { id: l.id, chat: c.jid, on: !on })).then(after)]; }), "-", ["plus", T("New list"), () => newList(c)]])],
    ["dot", T(c.unread ? "Mark as read" : "Mark as unread"), () => (c.unread ? go(() => tool("mark_read", { chat: c.jid })).then(loadChats) : chatAct(c, "mark_unread"))],
    ["note", T("Notes & reminders"), () => { openChat(c.jid); setTimeout(() => openDesk(), 60); }], ["lock", T(c.locked ? "Unlock chat" : "Lock chat"), () => lockChat(c)], "-",
    c.group ? ["out", T("Exit group"), () => askLeave(c), true] : c.blocked ? ["block", T("Unblock"), () => chatAct(c, "unblock")] : ["block", T("Block"), () => askBlock(c), true],
    ["flag", T("Report"), () => askReport(c), true], ["bin", T("Clear chat"), () => sure(`${T("Clear this chat:")} ${c.name}`, T("Messages will be removed from this device and your other devices."), T("Clear chat"), () => chatAct(c, "clear")), true], ["bin", T("Delete chat"), () => askDelete(c), true]]);
}
const closeIf = (c) => cur?.jid === c.jid && goTo(shelf);
const askDelete = (c) => sure(`${T("Delete this chat:")} ${c.name}`, T("Messages will be removed from this device and your other devices."), T("Delete chat"), () => chatAct(c, "delete").then(() => closeIf(c)));
const askLeave = (c) => sure(`${T("Exit group")}: ${c.name}`, T("You will stop receiving messages from this group."), T("Exit group"), () => chatAct(c, "leave"));
const askBlock = (c) => dialog(`${T("Block")} ${c.name}?`, h("p.muted", null, T("Blocked contacts can't call you or send you messages.")), [[T("Block contact and delete chat"), () => chatAct(c, "block").then(() => chatAct(c, "delete")).then(() => closeIf(c)), "d"], [T("Block"), () => chatAct(c, "block"), "d"]]);
function askReport(c) {
  const b = h("input", { type: "checkbox" });
  dialog(`${T("Report")} ${c.name}?`, [h("p.muted", null, T("The last messages will be forwarded to WhatsApp. This contact will not be notified.")), h("label.row", null, b, c.group ? T("Exit group") : T("Block"))], [[T("Report"), () => go(async () => { await ask("report", { chat: c.jid, block: b.checked && !c.group }); if (b.checked && c.group) await act(c, "leave"); }, T("Reported")), "d"]]);
}

// ------------------------------------------------------------------ locked chats

const lockChat = (c) => (c.locked ? go(() => ask("lock", { chat: c.jid, on: false })).then((r) => { if (r) { shelf = ""; marks(); goTo("chat/" + encodeURIComponent(c.jid)); chatsPane($side); } })
  : dialog(T("Lock chat"), h("p.muted", null, T("It moves to Locked chats, here and on your phone. This page asks for your password before it shows them.")), [[T("Lock chat"), () => go(() => ask("lock", { chat: c.jid, on: true })).then((r) => { if (r) { closeIf(c); marks(); loadChats(); } })]]));
function unlockForm() {
  const p = h("input.f", { type: "password", autocomplete: "current-password", placeholder: T("Password"), "aria-label": T("Password") });
  setTimeout(() => p.focus());
  return h("form.unlock", { onsubmit: async (e) => { e.preventDefault(); if (await go(() => api("/unlock", { password: p.value }))) { S.unlocked = true; loadChats(); } } }, icon("lock"), h("p.muted", null, T("Type this page's password to see your locked chats. They close again after 10 minutes.")), h("input", { type: "text", name: "username", autocomplete: "username", value: "kestrel", hidden: true }), p, h("button.b.p", { type: "submit" }, T("Open")));
}
async function shutLocked() {
  await go(() => api("/unlock", { password: "" }));
  S.unlocked = false;
  if (shelf === "locked") goTo(""); else if (cur?.locked) goTo("");
}

// ------------------------------------------------------------------ starting something new

function newChat() {
  if (!$side || view !== "chats") return;
  const box = h("div.scroll"), q = h("input", { type: "search", placeholder: T("Search name, number or @username"), "aria-label": T("Search name, number or @username"), oninput: later(() => load(), 180), onkeydown: (e) => { if (e.key === "Enter") box.querySelector("button.chat,button.line")?.click(); } });
  const back = () => chatsPane($side);
  let turn = 0;
  const load = async () => {
    const mine = ++turn, t = q.value.trim(), digits = t.replace(/[\s()+-]/g, "");
    const list = t.startsWith("@") ? [] : (await go(() => ask("people", { q: t, limit: 500 }))) || [];
    if (mine !== turn) return;
    const rows = [];
    if (!t) rows.push(line("people", T("New group"), newGroup), line("add", T("New contact"), () => newContact()), line("community", T("New community"), newCommunity), h("div.cap", null, T("Contacts on WhatsApp")), personRow({ jid: S.me, name: S.name ? `${S.name} (${T("You")})` : T("You") }, () => openChat(S.me), { small: T("Message yourself") }));
    if (t.startsWith("@") && t.length > 1) rows.push(line("person", `${T("Find username")} ${t}`, () => findUser(t)));
    if (/^\d{7,15}$/.test(digits) && !list.some((p) => p.phone === digits)) rows.push(line("chat", `${T("Chat with")} +${digits}`, () => chatWithNumber(digits)));
    let letter = "";
    for (const p of list) {
      const l = p.name.startsWith("~") ? T("Not in your contacts") : [...p.name][0]?.toUpperCase() || "#";
      if (!t && l !== letter) rows.push(h("div.cap.letter", null, (letter = l)));
      rows.push(personRow(p, () => openChat(p.jid)));
    }
    fresh(box, rows.length ? rows : empty(T("No contacts found")));
  };
  fresh($side, h("div.head", null, ib("back", T("Back"), back), h("h2.grow", null, T("New chat"))), h("div.search", null, icon("search", true), q), box);
  $list = null; load(); q.focus();
}
const chatWithNumber = (digits) => go(async () => { const r = await tool("check_number", { phone: digits }); if (!r.jid) throw new Err(T("This number isn't on WhatsApp")); openChat(r.jid); });
const findUser = (name) => go(async () => { const r = await tool("find_username", { username: name }); if (!r.jid) throw new Err(T("Nobody uses this username")); openChat(r.jid); });

function newContact(phone) {
  const num = h("input.f", { type: "tel", dir: "ltr", value: phone ? "+" + phone : "", placeholder: T("Phone number with country code"), "aria-label": T("Phone number with country code") }), first = h("input.f", { dir: "auto", placeholder: T("First name"), "aria-label": T("First name") }), last = h("input.f", { dir: "auto", placeholder: T("Last name"), "aria-label": T("Last name") });
  dialog(T("Add contact"), [num, first, last, h("p.small.muted", null, T("Saved to your phone's contacts too."))], [[T("Save"), async () => {
    if (!num.value.trim() || !first.value.trim()) return (num.value.trim() ? first : num).focus(), false;
    const r = await go(() => tool("save_contact", { phone: num.value, first_name: first.value.trim(), last_name: last.value.trim() }), T("Contact saved"));
    if (r) reload();
    return !!r;
  }]]);
}

function newGroup(first) {
  let photo = null;
  pickChats(T("Add group members"), { people: "only", chosen: Array.isArray(first) ? first : [], button: T("Next") }, (all) => {
    const name = h("input.f", { dir: "auto", placeholder: T("Group name"), "aria-label": T("Group name"), maxLength: 100 }), pic = h("button.photo", { type: "button", "aria-label": T("Upload photo"), onclick: () => pickFiles({ accept: "image/*" }, ([f]) => cropPhoto(f, (b) => { photo = b; fresh(pic, h("img", { src: URL.createObjectURL(b), alt: "" })); })) }, icon("camera"));
    const timer = select(TIMERS.map(([v, t]) => [v, T(t)]), S.options.default_timer || 0, () => {}, { name: T("Disappearing messages") }), send = sw(false, T("Only admins can send messages"), async () => {});
    dialog(T("New group"), [h("div.row", null, pic, name), h("div.tags", null, all.map((c) => h("span.tag", null, h("bdi", null, c.name)))), setRow(T("Disappearing messages"), timer), setRow(T("Only admins can send messages"), send)], [[T("Create group"), async () => {
      if (!name.value.trim()) return name.focus(), false;
      const r = await go(async () => {
        const g = await tool("create_group", { subject: name.value.trim(), members: all.map((c) => c.jid) }), jid = g.jid || g.chat || g.id;
        if (+timer.value) await tool("set_disappearing", { chat: jid, seconds: +timer.value }).catch(() => {});
        if (send.getAttribute("aria-checked") === "true") await tool("group_settings", { chat: jid, only_admins_send: true }).catch(() => {});
        if (photo) await upload(jid, { as: "photo", name: "photo.jpg" }, photo).catch((e) => toast(e.message, true));
        return jid;
      });
      if (typeof r === "string") openChat(r);
      return !!r;
    }]]);
  });
}
const TIMERS = [[0, N("Off")], [86400, N("24 hours")], [604800, N("7 days")], [7776000, N("90 days")]];
