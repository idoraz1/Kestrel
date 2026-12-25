// The AI page: flows, quick replies and message boxes, the board, auto-replies, scheduled
// messages and Claude.
"use strict";

let autos = null, aiBox = null, newCards = null;
const AI_TABS = [["flows", N("Flows")], ["quick", N("Quick replies")], ["board", N("Board & reminders")], ["rules", N("Auto-replies")], ["scheduled", N("Scheduled")], ["claude", "Claude"], ["on", N("Always on")]];
async function aiPage(el) {
  aiBox = null;
  if (args[0] === "flow") return flowEditor(el);
  const tab = AI_TABS.some((t) => t[0] === args[0]) ? args[0] : "flows", box = h("div.stack.big");
  el.classList.toggle("widest", tab === "board");
  add(el, [h("h1", null, T("AI & automation")), chips(AI_TABS.map(([id, t]) => [id, T(t), id === "board" ? M.due : 0]), tab, (t) => goTo("ai/" + t)), box]);
  box.append(spin()); aiBox = { el: box, tab };
  await aiRefresh();
}
async function aiRefresh() {
  const b = aiBox;
  if (!b?.el.isConnected) return;
  const v = await go(() => api("/automations"));
  if (!v || !b.el.isConnected || b !== aiBox) return;
  autos = v;
  const page = { flows: flowsTab, quick: quickTab, board: boardTab, rules: rulesTab, scheduled: scheduledTab, claude: claudeTab, on: alwaysTab }[b.tab];
  const kids = await go(() => Promise.resolve(page(v)));
  if (kids && b === aiBox) fresh(b.el, kids);
}
const again = (r) => { aiRefresh(); return r; };
/** Some things run on the PC and stop with it; say so where it matters. */
const whereRuns = () => S.server && !autos.runs_here && h("div.card.slim", null, h("p", null, T("These run on your PC right now, so they stop when it's off. To run them here, open AI, Always on in the Kestrel app.")), h("div", null, btn(T("Run them here"), () => go(() => api("/run", { on: true })).then(again))));

// ------------------------------------------------------------------ flows

function flowsTab(v) {
  const one = (f) => {
    const m = (e) => menu(e, [["edit", T("Edit"), () => goTo("ai/flow/" + f.id)], ["play", T("Start it in a chat…"), () => pickChats(f.name, { one: true }, async ([c]) => { if (await go(() => api("/flow/start", { id: f.id, chat: c.jid }), T("Flow started"))) openChat(c.jid); })],
      ["copy", T("Duplicate"), () => go(async () => { const r = await ask("flow", { id: f.id }); await ask("flow_save", { flow: { ...r.flow, id: "0", enabled: false, name: r.flow.name + " 2" } }); }).then(again)], f.running.length > 0 && ["stop", T("Stop where it's running"), () => go(async () => { for (const c of f.running) await api("/flow/stop", { chat: c.jid }); }).then(again)],
      ["bin", T("Delete"), () => sure(`${T("Delete")} ${f.name}?`, f.running.length ? T("It stops in the chats where it's running.") : "", T("Delete"), () => go(() => tool("set_flow", { id: Number(f.id), action: "delete" })).then(again)), true]]);
    return h("div.card.click", { oncontextmenu: m, ...hold(m) }, h("div.row", null, h("span" + (f.enabled ? ".real" : ".muted"), null, icon("flow")), h("button.grow", { type: "button", onclick: () => goTo("ai/flow/" + f.id) }, h("div.cut.side", { dir: "auto" }, f.name), h("div.small.cut.side" + (f.missing ? ".danger" : ".muted"), { dir: "auto" }, [f.missing && T("Not finished"), f.blocks === 1 ? T("1 block") : `${f.blocks} ${T("blocks")}`, f.started > 0 && `${T("started")} ${f.started}×`, f.running.length > 0 && `${T("running now:")} ${f.running.map((c) => c.name).join(", ")}`, triggerText(f)].filter(Boolean).join(" · "))),
      f.trigger.on !== "manual" && sw(f.enabled, f.name, async (on) => { if (on && f.missing) { goTo("ai/flow/" + f.id); throw new Err(T("Finish the flow first: the red marks show what's missing.")); } await tool("set_flow", { id: Number(f.id), action: on ? "enable" : "disable" }); setTimeout(aiRefresh, 100); }), ib("more", T("More"), m)));
  };
  return [h("p.muted", null, T("Build a conversation out of blocks: greet people, offer options, ask questions, let Claude answer, and get told when it's your turn. No code.")), whereRuns(), S.agent_mode !== "full_control" && v.flows.some((f) => f.enabled) && h("p.small.muted", null, T(S.agent_mode === "approve" ? "Agents need your approval to send, so a flow's messages wait for you in the chat. To let one flow send by itself, open it and turn that on at its start." : "Agents are read only, so this flow can't send anything.")),
    unsaved() && h("div.card.slim", null, h("div.row", null, h("span.grow", null, T("Not saved yet"), ": ", h("bdi", null, E.flow.name)), btn(T("Continue"), () => goTo("ai/flow/" + (E.flow.id === "0" ? "new" : E.flow.id)), "p"), btn(T("Discard"), () => { E = null; aiRefresh(); }))),
    v.flows.map(one), h("div", null, h("button.b.p", { type: "button", onclick: newFlow }, icon("plus", true), " ", T("New flow"))), !v.flows.length && [h("div.cap", null, T("Start from a ready-made one")), h("div.gridcards", null, FLOW_TEMPLATES.map(([ico, name, about], i) => h("button.card", { type: "button", onclick: () => { startEditing(flowTemplate(i), { fresh: true }); goTo("ai/flow/new"); } }, h("div.row", null, icon(ico), h("b", null, T(name))), h("div.small.muted", null, T(about)))))]];
}

// ------------------------------------------------------------------ quick replies and message boxes

const FIELDS = [["{name}", N("First name")], ["{full name}", N("Full name")], ["{phone}", N("Phone number")], ["{date}", N("Today's date")], ["{time}", N("The time now")], ["{greeting}", N("Good morning, Good evening…")]];
/** Buttons that put a field like {name} where the cursor is. */
const fieldChips = (f, extra = []) => h("div.fields", null, [...FIELDS.map(([x, t]) => [x, T(t)]), ...extra.map((x) => [`{${x}}`, T("Saved answer")])].map(([x, t]) => h("button", { type: "button", title: t, onpointerdown: (e) => e.preventDefault(), onclick: () => { f.setRangeText(x, f.selectionStart, f.selectionEnd, "end"); f.dispatchEvent(new Event("input")); f.focus(); } }, x)));
const keepFile = async (f) => (await upload("keep", { as: "keep", name: f.name }, f)).id;

const QUICK_STARTERS = [["hello", N("{greeting} {name}! How can I help?")], ["hours", N("We're open Sunday to Thursday, 9:00–18:00.")], ["address", N("Our address: …")], ["price", N("Hi {name}! Here are our prices: …")], ["later", N("Thanks for your message! I'll get back to you today.")], ["thanks", N("Thank you, {name}! Have a great day.")]];
function quickTab(v) {
  return [h("p.muted", null, T("Answers you type often. Write / in a chat and pick one, or let Kestrel offer the ones that fit what they wrote.")),
    v.quick.map((q) => h("div.card.click", null, h("div.row", null, h("button.grow", { type: "button", onclick: () => quickEdit(q) }, h("b", null, "/" + q.shortcut), h("div.small.muted.two.side", { dir: "auto" }, q.text), q.file_name && h("div.small.muted", null, icon("clip", true), " ", h("bdi", null, q.file_name))), ib("edit", T("Edit"), () => quickEdit(q)), ib("bin", T("Delete"), () => sure(`${T("Delete")} /${q.shortcut}?`, "", T("Delete"), () => go(() => ask("quick_delete", { id: q.id })).then(again)))))),
    h("div.row.wrap", null, h("button.b.p", { type: "button", onclick: () => quickEdit() }, icon("plus", true), " ", T("New quick reply"))), !v.quick.length && h("div.row.wrap", null, QUICK_STARTERS.map(([s, t]) => h("button.chip", { type: "button", title: T(t), onclick: () => quickEdit({ shortcut: s, text: T(t) }) }, "/" + s))),
    swRow(T("Offer quick replies that fit a message"), S.options.suggest_replies, (on) => setOption("suggest_replies", on)), h("h3", null, T("Message boxes")), h("p.muted", null, T("Tidy messages with a title and options to tap. Send one from the + button in a chat, or use it in a flow.")),
    h("div.gridcards", null, v.boxes.map((b) => h("div.card", null, h("div.row", null, h("b.grow.cut", { dir: "auto" }, b.name), ib("edit", T("Edit"), () => boxDialog({ box: b })), ib("bin", T("Delete"), () => sure(`${T("Delete")} ${b.name}?`, "", T("Delete"), () => go(() => ask("box_delete", { id: b.id })).then(again)))), boxPreview(b), btn(T("Send"), () => pickChats(b.name, { one: true }, ([c]) => boxDialog({ box: b, to: c }))))),
      h("button.card.addcard", { type: "button", onclick: () => boxDialog({}) }, icon("plus"), T("New message box")))];
}
function quickEdit(q = {}) {
  const s = h("input.f", { value: q.shortcut || "", dir: "auto", maxLength: 40, placeholder: T("Shortcut, e.g. hours"), "aria-label": T("Shortcut, e.g. hours") }), t = h("textarea.f", { value: q.text || "", rows: 5, dir: "auto", placeholder: T("What it writes"), "aria-label": T("What it writes") }), files = h("div");
  let file = q.file || "", name = q.file_name || (file && fileName(file));
  const show = () => fresh(files, file ? h("div.file", null, icon("clip"), h("span.grow.cut", { dir: "auto" }, name), ib("x", T("Remove"), () => { file = ""; show(); })) : btn(T("Attach a photo or file…"), () => pickFiles({}, ([f]) => go(() => keepFile(f)).then((p) => { if (p) { file = p; name = f.name; show(); } }))));
  show();
  dialog(T(q.id ? "Quick reply" : "New quick reply"), [h("div.row", null, h("b", null, "/"), s), t, fieldChips(t), files], [[T("Save"), async () => { if (!s.value.trim()) return s.focus(), false; const r = await go(() => ask("quick_save", { id: q.id || "0", shortcut: s.value.trim().replace(/^\//, ""), text: t.value.trim(), file }), T("Saved")); quick = null; if (r) aiRefresh(); return !!r; }]]);
}

const boxLimit = (style) => ({ poll: 12, numbers: 10, buttons: 3 }[style] || 12);
const BOX_ABOUT = { poll: N("Sent as a WhatsApp poll, so they answer with one tap. Works for everyone."), numbers: N("Sent as one message. They answer with the number."), buttons: N("WhatsApp's own buttons. They are meant for business accounts, so a personal number that sends them could be restricted.") };
const boxStyles = (now1) => [["poll", T("Tap to choose")], ["numbers", T("Numbered list")], (S.options.biz_buttons || now1 === "buttons") && ["buttons", T("Business buttons")]].filter(Boolean);
/** How a box looks on their phone. */
function boxPreview(b, pick) {
  const picks = b.options.map((o) => o.trim()).filter(Boolean), text = h("div.txt", { dir: "auto" }, b.title.trim() && h("b.block", null, b.title), b.body.trim() && blocks(b.body)), one = (o, kids, cls) => h((pick ? "button" : "div") + (cls || ""), { type: pick ? "button" : null, onclick: pick ? () => pick(o) : null }, kids);
  const empty1 = !b.title.trim() && !b.body.trim() && !b.footer.trim() && !(b.style === "numbers" && picks.length);
  return h("div.boxp", null, !empty1 && h("div.m", null, text, b.style === "numbers" && picks.length > 0 && h("div.txt", null, picks.map((o, i) => one(o, [h("span.muted", null, `${i + 1}. `), h("bdi", null, o)], ".numopt"))), b.footer.trim() && h("div.small.muted", { dir: "auto" }, b.footer)),
    b.style === "poll" && picks.length > 0 && h("div.m.poll", null, picks.map((o) => one(o, [h("span.tickc"), h("bdi", null, o)], ".popt"))), b.style === "buttons" && picks.length > 0 && h("div.acts", null, picks.map((o) => one(o, h("bdi", null, o), ".b"))));
}
const BOX_STARTERS = [
  [N("Welcome menu"), N("Hi {name}, how can we help?"), N("Choose one and we'll take it from there."), N("We answer Sun–Thu, 9:00–18:00"), [N("Prices"), N("Opening hours"), N("Book a time"), N("Talk to a person")]],
  [N("Pick a time"), N("When works for you?"), N("Choose the time that suits you best."), "", [N("Morning"), N("Noon"), N("Evening")]],
  [N("Confirm"), N("Please confirm"), N("Your appointment is tomorrow at 10:00."), "", [N("Confirmed"), N("Another time"), N("Cancel")]],
  [N("Feedback"), N("How was it?"), N("Your answer helps us improve."), N("Thank you!"), [N("⭐⭐⭐⭐⭐ Great"), N("⭐⭐⭐ Okay"), N("⭐ Not good")]],
  [N("Price quote"), N("Your quote"), N("Service: …\nPrice: …\nReady by: …"), N("Valid for 14 days"), [N("I accept"), N("I have a question")]],
  [N("Payment details"), N("Payment details"), N("Amount: …\nBank transfer to: …\nPlease send a photo of the receipt here."), N("Thank you!"), []],
];
/** The box editor. o.to: a chat to send it to; o.box: one you saved. */
async function boxDialog(o) {
  const b = { id: "0", name: "", title: "", body: "", footer: "", options: [], style: "poll", ...JSON.parse(JSON.stringify(o.box || {})) };
  if (o.to && !autos) try { autos = await api("/automations"); } catch {}
  const el = h("div.boxed"), view1 = h("div.boxview"), paint = () => fresh(view1, h("div.small.muted", null, T("Preview")), boxPreview(b));
  const typed1 = (k, hint, rows) => { const f = h(rows ? "textarea.f" : "input.f", { value: b[k], rows, dir: "auto", placeholder: hint, "aria-label": hint, oninput: () => { b[k] = f.value; paint(); } }); return f; };
  const form = () => {
    const body1 = typed1("body", T("Text"), 4), opts = h("div.stack"), max = boxLimit(b.style);
    const rows = () => { if (b.options.length < max && (!b.options.length || b.options[b.options.length - 1].trim())) b.options.push(""); fresh(opts, b.options.map((x, i) => h("div.row", null, h("input.f", { value: x, dir: "auto", maxLength: 100, placeholder: T("Add option"), "aria-label": `${T("Option")} ${i + 1}`, oninput: (e) => { const last = i === b.options.length - 1; b.options[i] = e.target.value; if (last && e.target.value.trim() && b.options.length < max) { b.options.push(""); const at = e.target.selectionStart; rows(); const f = opts.querySelectorAll("input")[i]; f.focus(); f.setSelectionRange(at, at); } paint(); } }), (x.trim() || i < b.options.length - 1) && ib("x", T("Remove"), () => { b.options.splice(i, 1); rows(); paint(); })))); };
    rows();
    const saved = [...(autos?.boxes || []).map((s) => ["box", s.name, () => { Object.assign(b, JSON.parse(JSON.stringify(s)), o.to ? {} : { id: b.id }); form(); paint(); }]), autos?.boxes?.length > 0 && "-", ...BOX_STARTERS.map(([name, title, body, footer, options]) => ["plus", T(name), () => { Object.assign(b, { name: b.name || T(name), title: T(title), body: T(body), footer: T(footer), options: options.map(T), style: "poll" }); form(); paint(); }])];
    fresh(el, h("div.stack.grow", null, h("div", null, btn(T("Start from…"), (e) => menu(e, saved))), !o.to && typed1("name", T("Name, so you find it again")), typed1("title", T("Title (optional)")), body1, fieldChips(body1), h("div.small.muted", null, T("Options they can choose")), opts, typed1("footer", T("Small print (optional)")),
      h("div.small.muted", null, T("How the options are sent")), h("div.row.wrap", null, boxStyles(b.style).map(([v, t]) => h("button.chip" + (b.style === v ? ".on" : ""), { type: "button", onclick: () => { b.style = v; form(); paint(); } }, t))), h("p.small." + (b.style === "buttons" ? "danger" : "muted"), null, T(BOX_ABOUT[b.style]))), view1);
  };
  form(); paint();
  const out = () => ({ ...b, options: b.options.map((x) => x.trim()).filter(Boolean) });
  const save = async (name) => { const r = await go(() => ask("box_save", { box: { ...out(), name } }), T("Saved. You'll find it under AI → Quick replies.")); if (r) { autos = null; aiRefresh(); } return r; };
  dialog(o.to ? `${T("Message box")}: ${o.to.name}` : T(o.box ? "Message box" : "New message box"), el, o.to
    ? [[T("Send"), async () => { const x = out(), r = await go(() => tool("send_box", { to: o.to.jid, title: x.title, body: x.body, footer: x.footer, options: x.options, style: x.style }), cur?.jid === o.to.jid ? null : T("Sent")); reload(); return !!r; }]]
    : [[T("Save"), async () => { if (!b.name.trim()) return toast(T("Name, so you find it again"), true), false; return !!(await save(b.name.trim())); }]], { wide: true, left: o.to && btn(T("Save for later"), () => (b.name.trim() ? save(b.name.trim()) : askText(T("Save for later"), { hint: T("Name, so you find it again"), max: 60 }, (n) => { b.name = n; return save(n); }))) });
}

// ------------------------------------------------------------------ the board and reminders

async function boardTab(v) {
  const b = await ask("board"), stages = b.stages, put = (chat, stage) => go(() => tool("update_chat_card", { chat, stage: stage || "none" })).then(again);
  newCards = b.cards;
  const due = [...v.reminders].sort((a, b) => b.due - a.due || a.at - b.at);
  const card = (c) => {
    const m = (e) => menu(e, [["chat", T("Open chat"), () => openChat(c.chat.jid)], ["note", T("Notes"), () => { openChat(c.chat.jid); setTimeout(openDesk, 250); }], ["bell", T("Remind me…"), () => remindDialog(c.chat, aiRefresh)], "-", ...stages.filter((s) => s !== c.stage).map((s) => ["board", `${T("Move to")} ${T(s)}`, () => put(c.chat.jid, s)]), ["x", T("Take off the board"), () => put(c.chat.jid, ""), true]]);
    return h("div.card.bcard", { draggable: !touch, ondragstart: (e) => { e.dataTransfer.setData("text/plain", c.chat.jid); e.dataTransfer.effectAllowed = "move"; }, oncontextmenu: m, ...hold(m) }, h("div.row", null, avatar(c.chat, true), h("button.grow", { type: "button", onclick: () => openChat(c.chat.jid) }, h("div.cut.side", { dir: "auto" }, c.chat.name), h("div.small.muted.cut", null, c.since ? dayName(c.since) : "")), c.chat.unread > 0 && h("span.badge", null, c.chat.unread), ib("more", T("More"), m)), c.note && h("div.small.two.side", { dir: "auto" }, c.note), Object.entries(c.facts || {}).slice(0, 4).map(([a, x]) => h("div.small.muted.cut.side", { dir: "auto" }, `${a}: ${x}`)));
  };
  const col = (s) => { const mine = b.cards.filter((c) => c.stage === s); const el = h("div.bcol", { ondragover: (e) => { e.preventDefault(); el.classList.add("over"); }, ondragleave: (e) => { if (!el.contains(e.relatedTarget)) el.classList.remove("over"); }, ondrop: (e) => { e.preventDefault(); el.classList.remove("over"); const j = e.dataTransfer.getData("text/plain"); if (b.cards.some((c) => c.chat.jid === j && c.stage !== s)) put(j, s); } }, h("div.row", null, h("b.grow.cut", { dir: "auto" }, T(s)), h("span.muted.small", null, mine.length), ib("more", T("More"), (e) => menu(e, [["edit", T("Rename"), () => askText(T("Rename"), { value: s, max: 40 }, (to) => go(() => ask("stage_rename", { from: s, to })).then(again))], ["bin", T("Delete column"), () => sure(`${T("Delete column")}: ${T(s)}?`, T("Its chats leave the board. Notes stay."), T("Delete column"), () => go(() => ask("stage_delete", { name: s })).then(again)), true]]))), mine.map(card), h("button.line", { type: "button", onclick: () => pickChats(s, { not: mine.map((c) => c.chat.jid), button: T("Add") }, (l) => go(async () => { for (const c of l) await tool("update_chat_card", { chat: c.jid, stage: s }); }).then(again)) }, icon("plus", true), T("Add a chat"))); return el; };
  return [due.length > 0 && [h("h3", null, T("Reminders")), due.map((r) => h("div.card.slim", null, h("div.row", null, h("span" + (r.due ? ".real" : ".muted"), null, icon("bell")), h("button.grow", { type: "button", onclick: () => openChat(r.chat) }, h("div.cut.side", { dir: "auto" }, `${r.name}: ${r.text}`), h("div.small.muted", null, r.due ? T("Now") + " · " + whenLong(r.at) : whenLong(r.at))), r.due && btn(T("In an hour"), () => go(() => ask("remind_later", { id: r.id, minutes: 60 })).then(again)), btn(T("Done"), () => go(() => tool("finish_reminder", { id: Number(r.id) })).then((x) => { marks(); return again(x); })))))],
    h("div.row", null, h("div.grow", null, h("h3", null, T("Board")), h("p.small.muted", null, T("Follow what's open: put chats in columns and drag them along. Only you see it."))), btn(T("New column"), () => askText(T("New column"), { hint: T("Name"), max: 40 }, (name) => go(() => ask("stage_new", { name })).then(again)))), h("div.board", null, stages.map(col))];
}

// ------------------------------------------------------------------ auto-replies

function ruleFrom(kind) {
  const r = { id: "0", name: "", enabled: true, scope: "private", chats: [], keywords: [], when: "always", from_hour: 18, to_hour: 9, action: "reply", text: "", cooldown_min: 60 };
  if (kind === "away") Object.assign(r, { name: T("Away message"), when: "away", text: T("Hi {name}, I'm away from my computer right now. I'll get back to you soon."), cooldown_min: 180 });
  if (kind === "keyword") Object.assign(r, { name: T("Keyword reply"), keywords: ["price", "מחיר"], text: T("Hi {name}! Here's our price list: …") });
  if (kind === "ai") Object.assign(r, { name: T("AI assistant"), action: "ai", when: "away", text: T("I'm away. Answer friendly and short. If it's urgent, say I'll call back within the hour."), cooldown_min: 5 });
  return r;
}
function ruleSummary(r) {
  const h2 = (n) => String(n).padStart(2, "0") + ":00";
  return [T({ all: "All chats", chats: "Chosen chats" }[r.scope] || "Private chats"), r.when === "away" ? T("when I'm away") : r.when === "hours" ? `${h2(r.from_hour)}–${h2(r.to_hour)}` : T("always"), T(r.action === "ai" ? "Claude replies" : "fixed reply"), r.keywords.length > 0 && r.keywords.map((k) => `"${k}"`).join(", ")].filter(Boolean).join(" · ");
}
function rulesTab(v) {
  return [h("p.muted", null, T("Answer messages automatically: an away message, replies to keywords, or Claude writing the reply for you. They answer only new messages, at most once per chat per cooldown, and never in groups unless you choose to.")), whereRuns(),
    h("p.small.muted", null, T(S.agent_mode === "full_control" ? "Agent mode is Full control: automations send right away." : S.agent_mode === "approve" ? "Agent mode is Approve sends: each automatic reply waits for you under Agents & MCP." : "Agent mode is Read only: automations can't send. Change it under Agents.")),
    v.rules.map((r) => h("div.card.click", null, h("div.row", null, icon(r.action === "ai" ? "ai" : "bolt"), h("button.grow", { type: "button", onclick: () => ruleEdit(r) }, h("div.cut.side", { dir: "auto" }, r.name || T("Untitled rule")), h("div.small.muted.cut.side", { dir: "auto" }, ruleSummary(r)), h("div.small.muted.two.side", { dir: "auto" }, r.text)), sw(r.enabled, r.name, (on) => api("/rule/" + r.id, { on })), ib("bin", T("Delete"), () => sure(`${T("Delete")} ${r.name || T("Untitled rule")}?`, "", T("Delete"), () => go(() => ask("rule_delete", { id: r.id })).then(again)))))),
    !v.rules.length && h("p.muted", null, T("No rules yet. Start from a template:")), h("div.row.wrap", null, h("button.b.p", { type: "button", onclick: () => ruleEdit(ruleFrom("")) }, icon("plus", true), " ", T("New rule")), [["away", N("Away message")], ["keyword", N("Keyword reply")], ["ai", N("AI assistant")]].map(([k, t]) => btn(T(t), () => ruleEdit(ruleFrom(k)))))];
}
function ruleEdit(rule) {
  const r = { ...rule, chats: (rule.chats || []).map((c) => (typeof c === "string" ? { jid: c, name: c } : c)) }, box = h("div.stack");
  const paint = () => {
    const pick1 = (list, k) => h("div.row.wrap", null, list.map(([v, t]) => h("button.chip" + (r[k] === v ? ".on" : ""), { type: "button", onclick: () => { r[k] = v; paint(); } }, T(t)))), num = (k, min, max, name) => h("input.f.num", { type: "number", min, max, value: r[k], "aria-label": T(name), oninput: (e) => { r[k] = Math.min(max, Math.max(min, Math.round(+e.target.value) || 0)); } }), lab = (t) => h("div.small.muted.lab", null, T(t));
    const text = h("textarea.f", { rows: 5, dir: "auto", value: r.text, placeholder: T(r.action === "ai" ? "Instructions for Claude, e.g. I'm a hairdresser; opening hours Sun–Thu 9–18; book via the link…" : "Reply text. {name} becomes the sender's first name."), "aria-label": T("Reply with"), oninput: () => (r.text = text.value) });
    fresh(box, h("input.f", { value: r.name, dir: "auto", maxLength: 80, placeholder: T("Name"), "aria-label": T("Name"), oninput: (e) => (r.name = e.target.value) }), lab("Answer messages in"), pick1([["private", N("Private chats")], ["all", N("All chats")], ["chats", N("Chosen chats")]], "scope"),
      r.scope === "chats" && [h("div.tags", null, r.chats.map((c) => h("button.tag", { type: "button", title: T("Remove"), onclick: () => { r.chats = r.chats.filter((x) => x !== c); paint(); } }, h("bdi", null, c.name), icon("x", true)))), h("div", null, btn(T("Choose chats…"), () => pickChats(T("Chosen chats"), { chosen: r.chats }, (l) => { r.chats = l; paint(); })))],
      lab("Only when the message contains (comma-separated; empty = any message)"), h("input.f", { dir: "auto", value: r.keywords.join(", "), placeholder: T("e.g. price, hours, address"), "aria-label": T("Words"), oninput: (e) => (r.keywords = e.target.value.split(",").map((w) => w.trim()).filter(Boolean)) }),
      lab("When"), pick1([["always", N("Always")], ["away", N("When I'm away")], ["hours", N("Between hours")]], "when"), r.when === "hours" && h("div.row", null, T("From"), num("from_hour", 0, 23, "From"), T("to"), num("to_hour", 0, 24, "to")), r.when === "away" && S.server && h("p.small.muted", null, T("Away means nobody touched your PC for 10 minutes, or it's off.")),
      lab("Reply with"), pick1([["reply", N("A fixed text")], ["ai", N("Claude (AI)")]], "action"), text, r.action === "ai" ? h("p.small.muted", null, T("Claude sees the last 20 messages of that chat. It won't invent prices or promises, and skips messages that need no answer.")) : h("div.fields", null, h("button", { type: "button", title: T("First name"), onclick: () => { text.setRangeText("{name}", text.selectionStart, text.selectionEnd, "end"); r.text = text.value; text.focus(); } }, "{name}")),
      h("div.row", null, h("span.grow", null, T("Answer the same chat at most once every")), num("cooldown_min", 0, 10080, "minutes"), T("minutes")), swRow(T("Rule is on"), r.enabled, async (on) => { r.enabled = on; }));
  };
  paint();
  dialog(T("Rule"), box, [[T("Save"), async () => { const x = await go(() => ask("rule_save", { rule: { ...r, chats: r.chats.map((c) => c.jid) } }), T("Saved")); if (x) aiRefresh(); return !!x; }]]);
}

// ------------------------------------------------------------------ scheduled messages

const scheduledTab = (v) => [h("p.muted", null, T(touch ? "Hold the send button in a chat to schedule a message." : "Right-click the send button in a chat to schedule a message.")), whereRuns(),
  v.scheduled.length ? [...v.scheduled].sort((a, b) => a.at - b.at).map((s) => h("div.card", null, h("div.row", null, icon("clock"), h("button.grow", { type: "button", onclick: () => openChat(s.chat) }, h("div.cut.side", { dir: "auto" }, s.name), h("div.small.muted", null, whenLong(s.at))), btn(T("Cancel"), () => sure(T("Cancel this message?"), s.text.slice(0, 200), T("Don't send it"), () => go(() => tool("cancel_scheduled", { id: Number(s.id) })).then(again)))), h("div.small.two.side", { dir: "auto" }, s.text))) : h("p.muted", null, T("Nothing scheduled")),
  h("div", null, h("button.b.p", { type: "button", onclick: () => pickChats(T("Schedule message"), { one: true }, ([c]) => { scheduleDialog(c, ""); }) }, icon("plus", true), " ", T("Schedule message…")))];

// ------------------------------------------------------------------ Claude, and where things run

function claudeTab() {
  const o = S.options, key = h("input.f", { type: "password", autocomplete: "off", placeholder: S.ai_key ? "••••••••" : T("Paste a key"), "aria-label": T("API key") }), save = (k) => go(async () => { await api("/settings", { ai_key: k }); S = await api("/state"); }, k ? T("Saved. It's never shown again.") : null).then(again);
  return [h("p.muted", null, T("Kestrel uses Claude for summaries, reply suggestions, translation, rewriting and AI auto-replies. What you ask about is sent to Claude (Anthropic), nothing else.")),
    h("form.row", { onsubmit: (e) => { e.preventDefault(); if (key.value.trim()) save(key.value.trim()); } }, key, h("button.b", { type: "submit" }, T("Save")), S.ai_key && btn(T("Remove"), () => save(""), "d")), h("p.small.muted", null, T("Make a key at"), " ", h("a", { href: "https://platform.claude.com/settings/keys", target: "_blank", rel: "noopener noreferrer" }, "platform.claude.com"), ". ", T("It stays on this server and is never shown again.")),
    setRow(T("Model"), select((o.models || []).map((m) => [m[0], m[1]]), o.ai_model, (v) => setOption("ai_model", v), { name: T("Model"), style: { width: "220px" } })),
    h("div", null, btn(T("Test connection"), (e) => { const b = e.currentTarget; b.disabled = true; go(() => ask("ai", { what: "test" }), T("Claude is connected")).then(() => (b.disabled = false)); })),
    h("h3", null, T("Where you'll find it")), h("ul.muted.small", null, [N("In a chat: the ✨ button at the top sums it up, catches you up, and suggests replies."), N("While you write: the ✨ button next to the box fixes, shortens or translates your text."), N("On a message: Translate, in its menu."), N("In a flow: the Claude answers block.")].map((t) => h("li", null, T(t))))];
}
function alwaysTab(v) {
  return S.server ? [h("div.card", null, h("div.row", null, h("span" + (v.runs_here ? ".real" : ".muted"), null, icon("away")), h("div.grow", null, h("b", null, T(v.runs_here ? "Always on" : "Not running here")), h("div.small.muted", null, T(v.runs_here ? "Flows, auto-replies and scheduled messages keep running while your PC is off." : "These run on your PC right now, so they stop when it's off. To run them here, open AI, Always on in the Kestrel app."))), sw(v.runs_here, T("Run them here"), (on) => api("/run", { on }).then(again)))), v.runs_here && h("p.small.muted", null, T("If you turn it off here, turn it on in the Kestrel app, or nothing answers.")), setRow(T("Time zone"), h("span.muted", null, S.time_zone || T("Not set. Connect the Kestrel app, or set TZ on the server.")))]
    : [h("p.muted", null, T("Flows, auto-replies and scheduled messages run on this PC, so they stop when it's off. A small server keeps them running all the time, and lets you open your chats in any browser.")), h("p", null, T("You set it up in the Kestrel app, under AI → Always on.")), h("div", null, h("a.b", { href: "https://github.com/idoraz1/Kestrel/blob/main/docs/SERVER.md", target: "_blank", rel: "noopener noreferrer" }, T("How it works")))];
}
