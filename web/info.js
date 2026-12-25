// The panel next to a chat: its details, managing a group, notes and reminders, and Claude.
"use strict";

let infoKind = "";
function showInfo(title, kids, kind) {
  if (!$main || !cur) return;
  closeInfo();
  infoKind = kind || "";
  const el = h("aside.info", { "aria-label": title }, h("div.head", null, ib("x", T("Close"), closeInfo), h("h2.grow.cut", null, title)), kids);
  $main.append(el); $main.classList.add("withinfo");
  return el;
}
function closeInfo() { infoKind = ""; $main?.classList.remove("withinfo"); $main?.querySelector(".info")?.remove(); }

function openInfo() {
  if (!cur) return;
  if (isChannel(cur.jid)) return channelInfo(cur);
  const c = cur, box = h("div.scroll"), had = groups[c.jid];
  showInfo(T(c.group ? "Group info" : "Contact info"), box, "info");
  drawInfo(box, c, had);
  groupInfo(c.jid, true).then((v) => box.isConnected && cur?.jid === c.jid && (v ? drawInfo(box, { ...c, ...v.chat }, v) : box.append(empty(T("Couldn't load it")))));
}

const TIMER_NAME = (s) => T((TIMERS.find((t) => t[0] === s) || [0, s ? `${Math.round(s / 86400)} ${T("days")}` : "Off"])[1]);
function drawInfo(box, c, v) {
  const g = v?.group, top = box.scrollTop, again = () => openInfo(), edit = g && (!g.locked || g.admin);
  const media = h("div.thumbs"), pic = h("button.bigav", { type: "button", "aria-label": T("Profile photo"), onclick: (e) => (g && edit ? menu(e, [["image", T("View photo"), () => showPhoto(c)], ["camera", T("Take photo"), () => camera((f) => cropPhoto(f, setPhoto))], ["save", T("Upload photo"), () => pickFiles({ accept: "image/*" }, ([f]) => cropPhoto(f, setPhoto))], ["bin", T("Remove photo"), () => go(() => ask("photo_remove", { jid: c.jid })).then(newPhoto), true]]) : showPhoto(c)) }, avatar(c));
  const newPhoto = () => { photoRev[c.jid] = Date.now(); drawTalkHead(); reload(); again(); }, setPhoto = (b) => go(() => upload(c.jid, { as: "photo", name: "photo.jpg" }, b)).then((r) => r && newPhoto());
  const card = v?.card || {};
  fresh(box,
    h("section.center", null, pic, h("div.row.mid", null, h("h3", { dir: "auto" }, c.name), g && edit && ib("edit", T("Edit name"), () => askText(T("Group name"), { value: c.name, max: 100 }, (t) => go(() => tool("update_group", { chat: c.jid, subject: t })).then((r) => { reload(); again(); return r; })))),
      h("div.muted", { dir: g ? "auto" : "ltr" }, g ? `${T("Group")} · ${g.people.length} ${T("members")}` : c.phone ? "+" + c.phone : ""), c.group ? null : h("div.small.muted", null, presence[c.jid]?.online ? T("Online") : ""),
      h("div.row.mid.quickacts", null, h("button.line", { type: "button", onclick: () => findIn() }, icon("search"), T("Search")), g && edit && (g.members_can_add || g.admin) && h("button.line", { type: "button", onclick: () => addMembers(c, g) }, icon("add"), T("Add")), !c.group && !v?.saved && c.phone && h("button.line", { type: "button", onclick: () => newContact(c.phone) }, icon("add"), T("Add contact")), h("button.line", { type: "button", onclick: () => openDesk() }, icon("note"), T("Notes")))),
    c.group && g ? h("section", null, h("div.row", null, h("div.grow.txt", { dir: "auto" }, g.description ? blocks(g.description) : h("span.muted", null, T("Description"))), edit && ib("edit", T("Edit description"), () => askText(T("Edit description"), { value: g.description || "", lines: 5, max: 2048, empty: true }, (t) => go(() => tool("update_group", { chat: c.jid, description: t })).then((r) => { again(); return r; })))),
      h("div.small.muted", null, g.creator ? `${T("Created by")} ${g.creator.name}` : T("Created"), g.created ? ", " + new Date(g.created * 1000).toLocaleDateString(loc()) : "")) : v && !c.group && h("section", null, h("div.small.muted", null, T("About")), h("div", { dir: "auto" }, v.about || "—")),
    (card.note || card.stage) && h("section", null, line("note", T(card.stage || "Notes"), openDesk, { small: card.note })),
    h("section", null, line("image", T("Media") + ", " + T("Links") + ", " + T("Docs"), () => openFiles(c, "media"), { end: icon("next", true) }), media, line("star", T("Starred messages"), () => openFiles(c, "starred"), { end: icon("next", true) })),
    h("section", null, line(c.muted ? "mute" : "bell", T("Notifications"), (e) => (c.muted ? chatAct(c, "unmute").then(again) : menu(e, [[8, N("8 hours")], [168, N("1 week")], [0, N("Always")]].map(([n, t]) => ["clock", T(t), () => chatAct(c, "mute", { hours: n }).then(again)]))), { small: c.muted ? T("Notifications muted") + (v?.muted_until > 0 ? " · " + whenLong(v.muted_until) : "") : T("On") }),
      v && setRow(T("Notify for"), select([["", T("All messages")], ["1", T("Highlights")]], v.highlight ? "1" : "", (x) => go(() => ask("highlight", { chat: c.jid, on: !!x })), { name: T("Notify for"), style: { width: "150px" } }), T("Only mentions, replies to you and messages from your contacts.")),
      line("timer", T("Disappearing messages"), (e) => (c.group && !g?.admin && g?.locked ? toast(T("Only admins can change this setting.")) : menu(e, TIMERS.map(([s, t]) => [(v?.ephemeral || 0) === s ? "check" : "clock", T(t), () => go(() => tool("set_disappearing", { chat: c.jid, seconds: s })).then(again)]))), { small: TIMER_NAME(v?.ephemeral || c.timer || 0) }),
      line("star", T(c.favorite ? "Remove from favorites" : "Add to favorites"), () => chatAct(c, c.favorite ? "unfavorite" : "favorite").then(again)), line(c.locked ? "unlock" : "lock", T(c.locked ? "Unlock chat" : "Lock chat"), () => lockChat(c)),
      !g?.limit && setRow(T("Claude answers this chat while I'm away"), sw(v?.away_ai, T("Claude answers this chat while I'm away"), (on) => awayAi(c, on))),
      h("div.line.still", null, icon("lock"), h("div.grow", null, T("Encryption"), h("div.small.muted", null, T("Messages are end-to-end encrypted. No one outside of this chat can read them."))))),
    g && groupPart(c, g, again), !c.group && commonPart(c),
    h("section", null, !c.group && line("person", T("Share"), () => pickChats(T("Send contact"), { button: T("Send") }, (to) => go(async () => { for (const t of to) await tool("send_contact", { to: t.jid, contact: c.jid }); }, T("Sent")))),
      c.group ? line("out", T("Exit group"), () => askLeave(c), { danger: true }) : line("block", T(c.blocked ? "Unblock" : "Block"), () => (c.blocked ? chatAct(c, "unblock").then(again) : askBlock(c)), { danger: true }), line("flag", T("Report"), () => askReport(c), { danger: true }), line("bin", T("Clear chat"), () => sure(`${T("Clear this chat:")} ${c.name}`, T("Messages will be removed from this device and your other devices."), T("Clear chat"), () => chatAct(c, "clear")), { danger: true }), line("bin", T("Delete chat"), () => askDelete(c), { danger: true })));
  box.scrollTop = top;
  ask("files", { chat: c.jid, what: "media", limit: 6 }).then((l) => fresh(media, l.slice(0, 6).map((m) => thumb(m, l)))).catch(() => {});
}
const drawTalkHead = () => $talk?.querySelector(".head .av")?.replaceWith(avatar(cur, true));
const thumb = (m, l) => h("button.pic", { type: "button", "aria-label": T(m.kind === "video" ? "Video" : "Photo"), onclick: () => viewer(m, l), style: { backgroundImage: m.media?.thumb ? `url(data:image/jpeg;base64,${m.media.thumb})` : "" } }, m.kind === "image" ? h("img", { src: mediaUrl(m), alt: "", loading: "lazy" }) : h("span.secs", null, icon("video", true), length(m.media?.secs)));

function commonPart(c) {
  const box = h("section");
  ask("common", { chat: c.jid }).then((l) => l.length && fresh(box, h("div.cap", null, l.length === 1 ? T("1 group in common") : `${l.length} ${T("groups in common")}`), l.map((g) => personRow({ ...g, group: true }, () => openChat(g.jid))))).catch(() => {});
  return box;
}

/** Media, documents, voice, links and starred messages of one chat. */
function openFiles(c, tab) {
  const box = h("div.scroll"), pick = h("div");
  const show = async (t) => {
    tab = t;
    fresh(pick, chips([["media", T("Media")], ["docs", T("Docs")], ["links", T("Links")], ["audio", T("Audio")], ["starred", T("Starred messages")]], tab, show));
    fresh(box, spin());
    const l = await go(() => ask("files", { chat: c.jid, what: t, limit: 600 }));
    if (tab !== t || !l) return;
    if (!l.length) return fresh(box, empty(T("Nothing here yet")));
    if (t === "media") { const by = new Map(); for (const m of l) { const k = new Date(m.ts * 1000).toLocaleDateString(loc(), { month: "long", year: "numeric" }); by.has(k) ? by.get(k).push(m) : by.set(k, [m]); } const all = [...l].reverse(); return fresh(box, [...by].map(([k, ms]) => [h("div.cap", null, k), h("div.thumbs", null, ms.map((m) => thumb(m, all)))])); }
    fresh(box, l.map((m) => h("div.filerow", { oncontextmenu: (e) => msgMenu(e, m) }, h("button.jumpto", { type: "button", onclick: () => jump(m.id) }, h("bdi", null, m.me ? T("You") : m.who?.name || c.name), " · ", when(m.ts)), t === "links" ? h("a.cut", { href: safeUrl(linkIn(m.text) || (/\bwww\.\S+/.exec(m.text) || [""])[0]), target: "_blank", rel: "noopener noreferrer", dir: "ltr" }, linkIn(m.text) || m.text) : h("div.m.flat", null, body(m, m.media || {})))));
  };
  showInfo(c.name, [pick, box], "files"); show(tab);
}

// ------------------------------------------------------------------ groups

function groupPart(c, g, again) {
  const q = h("input", { type: "search", placeholder: T("Search members"), "aria-label": T("Search members"), oninput: () => list() }), box = h("div"), waiting = h("div"), me = g.people.find((p) => p.me);
  const list = () => {
    const t = q.value.trim().toLowerCase(), all = g.people.filter((p) => !t || p.name.toLowerCase().includes(t) || (p.phone || "").includes(t)).sort((a, b) => (b.me ? 1 : 0) - (a.me ? 1 : 0) || b.admin - a.admin || a.name.localeCompare(b.name)), many = box.many || 40;
    fresh(box, all.slice(0, many).map((p) => personRow({ ...p, name: p.me ? T("You") : p.name }, (e) => (p.me ? myLabel(c, p, again) : memberMenu(e, c, g, p, again)), { menu: (e) => !p.me && memberMenu(e, c, g, p, again), end: [p.label && h("span.label", null, p.label), p.admin > 0 && h("span.stage", null, T(p.admin > 1 ? "Owner" : "Admin"))] })), all.length > many && line("down", `${T("View all")} (${all.length})`, () => { box.many = 9999; list(); }));
  };
  list();
  if (g.admin) {
    tool("group_requests", { chat: c.jid, action: "list" }).then((r) => {
      const act = (action, members) => go(() => tool("group_requests", { chat: c.jid, action, ...(members && { members }) }), T(action === "approve" ? "Approved" : "Declined")).then(again);
      if (r.waiting?.length) fresh(waiting, h("section", null, h("div.cap.row", null, h("span.grow", null, `${T("Waiting to join")} (${r.waiting.length})`), r.waiting.length > 1 && btn(T("Approve all"), () => act("approve"))), r.waiting.map((p) => h("div.row.pad", null, avatar(p, true), h("span.grow.cut.side", { dir: "auto" }, p.name || "+" + p.jid.split("@")[0]), btn(T("Approve"), () => act("approve", [p.jid]), "p"), btn(T("Decline"), () => act("decline", [p.jid]))))));
    }).catch(() => {});
    if (g.reports) ask("group_reported", { chat: c.jid }).then((l) => l.length && waiting.append(h("section", null, h("div.cap", null, T("Reported to admins")), l.map((r) => h("div.filerow", null, h("div.small.muted", null, `${T("Reported by")} `, h("bdi", null, r.by.map((p) => p.name).join(", "))), r.message ? [h("div.txt", null, r.message.text || kindName(r.message)), h("div.row", null, btn(T("Go to message"), () => jump(r.id)), btn(T("Delete"), () => askDeleteMsgs([r.message]), "d"))] : h("div.muted", null, T("This message isn't on this computer"))))))).catch(() => {});
  }
  return [waiting, h("section", null, line("link", T("Invite via link"), () => inviteLink(c, g), { small: g.link_admins_only && !g.admin ? T("Only admins can share the invite link") : undefined }), g.admin && line("gear", T("Group settings"), () => groupSettings(c, g, again)), line("tag", T("Your tag in this group"), () => myLabel(c, me, again), { small: me?.label })),
    h("section", null, h("div.cap", null, `${g.people.length} ${T("members")}`), g.people.length > 12 && h("div.search", null, icon("search", true), q), (g.members_can_add || g.admin) && line("add", T("Add member"), () => addMembers(c, g)), box)];
}
const myLabel = (c, me, again) => askText(T("Your tag in this group"), { value: me?.label || "", max: 30, empty: true, hint: T("e.g. topic") }, (label) => go(() => ask("group_label", { chat: c.jid, label })).then((r) => { again(); return r; }));
const addMembers = (c, g) => pickChats(T("Add people"), { people: "only", not: g.people.map((p) => p.jid), button: T("Add") }, (all) => go(() => tool("group_members", { chat: c.jid, action: "add", members: all.map((p) => p.jid) })).then((r) => { delete groups[c.jid]; if (infoKind === "info") openInfo(); return r; }));
async function inviteLink(c, g) {
  if (g.link_admins_only && !g.admin) return toast(T("Only admins can share the invite link"));
  const v = await go(() => tool("group_invite_link", { chat: c.jid }));
  if (!v) return;
  const f = h("div.mono", null, v.link);
  dialog(T("Invite via link"), [h("p.muted.small", null, T("Anyone with WhatsApp can use this link to join the group. Only share it with people you trust.")), f, h("div.stack", null, line("copy", T("Copy link"), () => copy(f.textContent, T("Invite link copied"))), line("forward", T("Send to"), () => pickChats(T("Send to"), { button: T("Send") }, (to) => go(async () => { for (const t of to) await ask("send", { to: t.jid, text: f.textContent, preview: true }); }, T("Sent")))),
    g.admin && line("refresh", T("Reset invite link"), () => go(() => tool("group_invite_link", { chat: c.jid, reset: true })).then((r) => { if (r) { f.textContent = r.link; toast(T("New invite link copied. The old link no longer works.").replace(/^New invite link copied\. /, "")); } }), { danger: true }))], []);
}
function groupSettings(c, g, again) {
  const one = (k, t, on, small) => swRow(T(t), on, (v) => tool("group_settings", { chat: c.jid, [k]: v }), small && T(small));
  dialog(T("Group settings"), [one("only_admins_edit_info", N("Only admins can edit group info"), g.locked), one("only_admins_send", N("Only admins can send messages"), g.announce), one("only_admins_add", N("Only admins can add members"), !g.members_can_add), one("only_admins_share_link", N("Only admins can share the invite link"), g.link_admins_only), one("approve_new_members", N("Approve new members"), g.approval),
    one("members_can_report", N("Members can report messages to admins"), g.reports), one("advanced_privacy", N("Advanced chat privacy"), g.limit, N("This group asked that its messages aren't exported or used with AI outside the chat."))], [], { onclose: again });
}
function memberMenu(e, c, g, p, again) {
  const act = (action, ok) => go(() => tool("group_members", { chat: c.jid, action, members: [p.jid] }), ok).then(again);
  personMenu(e, { ...p, more: () => (g.admin ? ["-", p.admin === 0 ? ["shield", T("Make group admin"), () => act("promote")] : p.admin === 1 && ["shield", T("Dismiss as admin"), () => act("demote")], p.admin < 2 && ["bin", T("Remove"), () => sure(`${T("Remove")} ${p.name}?`, "", T("Remove"), () => act("remove")), true]] : []) });
}

// ------------------------------------------------------------------ notes, reminders and flows of a chat

async function openDesk() {
  if (!cur || isChannel(cur.jid)) return;
  const c = cur, box = h("div.scroll");
  showInfo(T("Notes, reminders and flows"), box, "desk");
  const v = await go(() => tool("get_chat_card", { chat: c.jid }));
  if (!v || !box.isConnected) return;
  const k = v.card || {}, stages = info.stages || [], state = { stage: k.stage || "" };
  const save = (o) => tool("update_chat_card", { chat: c.jid, ...o }).then(() => { loadChats(); }), saved = h("span.small.muted");
  const note = h("textarea.f", { value: k.note || "", rows: 5, dir: "auto", placeholder: T("Anything worth remembering about this chat"), "aria-label": T("Private note"), oninput: later(() => { save({ note: note.value }).then(() => { saved.textContent = T("Saved"); setTimeout(() => (saved.textContent = ""), 1500); }).catch((e) => toast(e.message, true)); }, 600), onblur: () => { if (note.value !== (k.note || "")) save({ note: note.value }).catch(() => {}); } });
  const cols = h("div.chips.wrap"), drawCols = () => fresh(cols, stages.map((s) => h("button.chip" + (state.stage === s ? ".on" : ""), { type: "button", dir: "auto", onclick: () => { state.stage = state.stage === s ? "" : s; drawCols(); go(() => save({ stage: state.stage || "none" })); } }, T(s))), h("button.chip", { type: "button", title: T("New column"), "aria-label": T("New column"), onclick: () => askText(T("New column"), { hint: T("Name"), max: 40 }, (t) => go(() => ask("stage_new", { name: t })).then((r) => { if (r) { stages.push(t); state.stage = t; drawCols(); go(() => save({ stage: t })); } return r; })) }, icon("plus", true)));
  drawCols();
  const facts = Object.entries(k.facts || {}), rems = h("div"), drawRems = (l) => fresh(rems, l.map((r) => h("div.card.slim", null, h("div.row", null, icon("bell", true), h("div.grow", null, h("div.side", { dir: "auto" }, r.text), h("div.small.muted", null, whenLong(r.at), r.unless_reply && " · " + T("if they don't answer"))), btn(T("Done"), () => go(() => tool("finish_reminder", { id: Number(r.id) })).then(() => { drawRems(l.filter((x) => x !== r)); marks(); }))))));
  drawRems(v.reminders || []);
  const answers = Object.entries(v.flow?.answers || {});
  fresh(box, h("section", null, h("div.cap", null, T("On the board")), cols),
    h("section", null, h("div.cap.row", null, h("span.grow", null, T("Private note")), saved), note, h("p.small.muted", null, T("Only you and the agents you connect see this."))),
    facts.length > 0 && h("section", null, h("div.cap", null, T("What they answered")), facts.map(([a, b]) => h("div.row.pad", null, h("span.muted", null, h("bdi", null, a)), h("span.grow.side", { dir: "auto" }, b), ib("copy", T("Copy"), () => copy(b)), ib("x", T("Remove"), (e) => { const row = e.currentTarget.parentElement; go(() => ask("fact_delete", { chat: c.jid, key: a })).then((r) => r && row.remove()); })))),
    h("section", null, h("div.cap", null, T("Reminders")), rems, line("plus", T("Remind me to…"), () => remindDialog(c, () => openDesk()))),
    h("section", null, h("div.cap", null, T("Flow")), v.flow ? h("div.card.slim", null, h("div.row", null, icon("flow", true), h("span.grow", { dir: "auto" }, T("A flow is running here:") + " " + (v.flow.name || "")), btn(T("Stop"), () => go(() => api("/flow/stop", { chat: c.jid })).then(() => { loadMessages(); openDesk(); }))), answers.map(([a, b]) => h("div.small.muted", null, h("bdi", null, a + ": " + b)))) : v.asked_to_stop ? h("div.card.slim", null, h("p", null, T("They asked automatic messages to stop, so no flow starts here.")), btn(T("Allow again"), () => go(() => api("/flow/stop", { chat: c.jid, allow_again: true })).then(() => { loadMessages(); openDesk(); }))) : line("play", T("Start a flow…"), () => startFlow(c))),
    h("section", null, h("div.cap", null, T("Scheduled messages")), line("clock", T("Schedule message…"), () => scheduleDialog(c, ""))));
}
function remindDialog(c, after1) {
  const t = h("input.f", { dir: "auto", placeholder: T("Remind me to…"), "aria-label": T("Remind me to…"), value: "" }), at = whenPick(), unless = h("input", { type: "checkbox" });
  dialog(`${T("Remind me")}: ${c.name}`, [t, at, h("label.row", null, unless, T("Only if they don't answer by then"))], [[T("Save"), async () => {
    if (!(at.ts() > now())) return toast(T("Pick a time in the future"), true), false;
    const r = await go(() => tool("add_reminder", { chat: c.jid, text: t.value.trim() || T("Get back to them"), at: at.ts(), unless_reply: unless.checked }), T("I'll remind you"));
    if (r) { marks(); after1?.(); }
    return !!r;
  }]]);
}
async function startFlow(c) {
  const v = await go(() => api("/automations"));
  if (!v) return;
  const ok = v.flows.filter((f) => !f.missing);
  const close = dialog(T("Start a flow…"), ok.length ? ok.map((f) => line("flow", f.name || "—", async () => { if (await go(() => api("/flow/start", { id: f.id, chat: c.jid }), T("Flow started"))) { close(); reload(); if (infoKind === "desk") setTimeout(openDesk, 500); } })) : [h("p.muted", null, T("No flow is ready")), btn(T("New flow"), () => { close(); goTo("ai/flows"); })], []);
}

// ------------------------------------------------------------------ Claude on a chat

function aiMenu(e) {
  const c = cur, g = myGroup(), n = unreadAt?.[1] || info.chat?.unread || 0;
  if (g?.limit) return menu(e, [h("div.menuhead.small", null, T("Advanced chat privacy is on")), h("div.menuhead.small.muted", null, T("This group asked that its messages aren't exported or used with AI outside the chat."))]);
  menu(e, [["list", T("Summarize this chat"), () => summary("summary")], n > 0 && ["two", `${T("Catch me up on unread")} (${n})`, () => summary("catchup", n)], ["chat", T("Suggest replies"), suggest], "-",
    ["away", T("Claude answers this chat while I'm away"), () => { openInfo(); }], ["bolt", T("Auto-replies…"), () => goTo("ai/rules")], ["flow", T("Start a flow…"), () => startFlow(c)], ["ai", T("AI settings"), () => goTo("ai/claude")]]);
}
async function summary(what, unread) {
  const c = cur, box = h("div.scroll");
  showInfo(T("Summary"), box, "ai");
  fresh(box, h("section", null, spin(), h("p.muted", null, T("Reading the chat…"))));
  const r = await go(() => ask("ai", { what, chat: c.jid, unread }));
  if (!box.isConnected) return;
  fresh(box, r ? h("section", null, h("div.txt", null, blocks(r.text)), h("div.row", null, btn(T("Copy"), () => copy(r.text)), btn(T("Suggest replies"), suggest))) : empty(T("Couldn't load it")), h("p.small.muted.pad", null, T("Only what you ask about is sent to Claude (Anthropic).")));
}
async function awayAi(c, on) {
  const v = await api("/automations"), mine = v.rules.find((r) => r.scope === "chats" && r.action === "ai" && r.chats.length === 1 && r.chats[0].jid === c.jid);
  if (mine) return api("/rule/" + mine.id, { on });
  if (on) await ask("rule_save", { rule: { ...ruleFrom("ai"), name: `${T("AI assistant")} · ${c.name}`, scope: "chats", chats: [c.jid], enabled: true } });
  return true;
}
