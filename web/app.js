// Kestrel in a browser. Plain JavaScript, no build step. Everything other people wrote reaches the
// page as text nodes (`h` never parses HTML), so a message can't run anything here.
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
    else if (k === "style") Object.assign(el.style, v);
    else if (k in el && !k.startsWith("aria")) el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  add(el, kids);
  return el;
}
function add(el, kids) {
  for (const k of kids.flat(Infinity)) if (k != null && k !== false) el.append(k);
  return el;
}

const ICONS = {
  chat: "M4 5h16v11H9l-5 4z", ai: "M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM19 16v4M17 18h4",
  robot: "M5 9h14v10H5zM12 9V5M9 13v2M15 13v2M2 13v3M22 13v3", gear: "M12 9a3 3 0 100 6 3 3 0 000-6zM12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2",
  search: "M11 4a7 7 0 100 14 7 7 0 000-14zM16 16l4.5 4.5", back: "M15 5l-7 7 7 7", more: "M12 5v.01M12 12v.01M12 19v.01", send: "M4 12L20 4l-5 16-3.5-6.5z",
  clip: "M20 11l-8.5 8.5a5 5 0 01-7-7L13 4a3.3 3.3 0 014.7 4.7l-8.5 8.4a1.7 1.7 0 01-2.4-2.4L14 7.5", mic: "M12 3a3 3 0 00-3 3v6a3 3 0 006 0V6a3 3 0 00-3-3zM5 11a7 7 0 0014 0M12 18v3",
  x: "M5 5l14 14M19 5L5 19", reply: "M10 6L4 12l6 6M4 12h10a6 6 0 016 6", copy: "M9 9h11v11H9zM5 15H4V4h11v1", forward: "M14 6l6 6-6 6M20 12H10a6 6 0 00-6 6",
  star: "M12 3l2.7 5.8 6.3.8-4.6 4.3 1.2 6.3L12 17l-5.6 3.2 1.2-6.3L3 9.6l6.3-.8z", edit: "M4 20l1-4L16 5l3 3L8 19z", bin: "M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13", save: "M12 4v11M7 11l5 5 5-5M4 20h16",
  down: "M6 9l6 6 6-6", pin: "M9 4h6l-1 6 4 4H6l4-4zM12 14v6", mute: "M4 10v4h3l5 4V6L7 10zM16 9l5 6M21 9l-5 6", archive: "M4 5h16v4H4zM5 9v10h14V9M10 13h4", dot: "M12 7a5 5 0 100 10 5 5 0 000-10z",
  play: "M8 5l11 7-11 7z", file: "M6 3h8l4 4v14H6zM14 3v4h4", clock: "M12 3a9 9 0 100 18 9 9 0 000-18zM12 7v5l3 2", bell: "M6 17V11a6 6 0 0112 0v6l2 2H4zM10 21h4", note: "M5 4h14v12l-4 4H5zM15 20v-4h4M8 9h8M8 13h5",
  flow: "M5 4h6v5H5zM13 15h6v5h-6zM8 9v4h8v2", one: "M5 12l4 4L19 6", two: "M2 12l4 4L16 6M10 14l2 2L22 6", stop: "M7 7h10v10H7z", plus: "M12 5v14M5 12h14", sound: "M4 10v4h3l5 4V6L7 10zM16 9a4 4 0 010 6",
};
const FLIP = ["back", "send", "reply", "forward"];
function icon(name, small) {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"), p = document.createElementNS(s.namespaceURI, "path");
  s.setAttribute("viewBox", "0 0 24 24"); s.setAttribute("class", (small ? "i s" : "i") + (FLIP.includes(name) ? " flip" : "")); s.setAttribute("aria-hidden", "true");
  p.setAttribute("d", ICONS[name]); s.append(p);
  return s;
}
const ib = (name, tip, onclick, on) => h("button.ib" + (on ? ".on" : ""), { title: tip, "aria-label": tip, onclick }, icon(name));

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

const later = (f, ms) => { let t; return () => { clearTimeout(t); t = setTimeout(f, ms); }; };

// ------------------------------------------------------------------ language

let lang = "en";
const HE = {
  "Password": "סיסמה", "Sign in": "כניסה", "Welcome to Kestrel": "ברוך הבא ל-Kestrel", "Choose a password for this page. The setup code is in the server's log.": "צריך לבחור סיסמה לעמוד הזה. קוד ההגדרה מופיע ביומן של השרת.",
  "Setup code": "קוד הגדרה", "New password (at least 10 characters)": "סיסמה חדשה (לפחות 10 תווים)", "Start": "התחלה", "The web page is off": "עמוד האינטרנט כבוי",
  "To turn it on, open AI, Always on in the Kestrel app.": "כדי להפעיל אותו, יש לפתוח AI, עובד תמיד באפליקציית Kestrel.", "Connecting to WhatsApp…": "מתחבר ל-WhatsApp…", "Link your WhatsApp": "קישור ה-WhatsApp שלך",
  "On your phone, open WhatsApp, then Linked devices, Link a device, and scan this.": "בטלפון: WhatsApp, מכשירים מקושרים, קישור מכשיר, ואז לסרוק את הקוד.", "On this phone? Get a code instead.": "גולשים מהטלפון עצמו? אפשר לקבל קוד במקום.",
  "Phone number with country code": "מספר טלפון עם קידומת מדינה", "Get a code": "קבלת קוד", "In WhatsApp: Linked devices, Link a device, Link with phone number instead. Then type this.": "ב-WhatsApp: מכשירים מקושרים, קישור מכשיר, קישור באמצעות מספר טלפון. ואז להקליד את הקוד.",
  "Chats": "צ'אטים", "AI": "AI", "Flows & automations": "תהליכים ואוטומציות", "Agents": "סוכנים", "Settings": "הגדרות", "Search or start a new chat": "חיפוש או התחלת צ'אט חדש", "All": "הכול", "Unread": "לא נקראו", "Favorites": "מועדפים", "Groups": "קבוצות", "Archived": "בארכיון",
  "No chats here": "אין כאן צ'אטים", "People": "אנשים", "Messages": "הודעות", "Message": "הודעה", "Type a message": "כתיבת הודעה", "Select a chat": "בחירת צ'אט", "Your chats, from any browser.": "הצ'אטים שלך, מכל דפדפן.",
  "Today": "היום", "Yesterday": "אתמול", "You": "את/ה", "Photo": "תמונה", "Video": "סרטון", "Voice message": "הודעה קולית", "Audio": "שמע", "Document": "מסמך", "Sticker": "סטיקר", "Location": "מיקום", "Contact": "איש קשר", "Poll": "סקר", "This message was deleted": "הודעה זו נמחקה",
  "Forwarded": "הועברה", "Edited": "נערכה", "Reply": "תשובה", "Copy": "העתקה", "Forward": "העברה", "Star": "סימון בכוכב", "Unstar": "הסרת הכוכב", "Edit": "עריכה", "Save": "שמירה", "Delete": "מחיקה", "Delete for me": "מחיקה אצלי", "Delete for everyone": "מחיקה אצל כולם", "Cancel": "ביטול", "Delete this message?": "למחוק את ההודעה?",
  "Copied": "הועתק", "Send": "שליחה", "Send to": "שליחה אל", "Attach": "צירוף", "Record": "הקלטה", "Caption": "כיתוב", "HD quality": "איכות HD", "Drop files to send": "שחררו קבצים לשליחה", "Sending…": "שולח…", "That file is too big (up to 64 MB)": "הקובץ גדול מדי (עד 64 MB)",
  "Back": "חזרה", "More": "עוד", "Pin": "הצמדה", "Unpin": "ביטול הצמדה", "Mute": "השתקה", "Unmute": "ביטול השתקה", "Archive": "ארכיון", "Unarchive": "הוצאה מהארכיון", "Mark as unread": "סימון כלא נקרא", "Mark as read": "סימון כנקרא", "Add to favorites": "הוספה למועדפים", "Remove from favorites": "הסרה מהמועדפים",
  "Notes": "הערות", "Private notes about this chat. Only you see them.": "הערות פרטיות על הצ'אט. רק את/ה רואה אותן.", "Column on the board": "עמודה בלוח", "Schedule a message": "תזמון הודעה", "Remind me": "תזכורת", "What about?": "על מה?", "When": "מתי", "Scheduled": "תוזמן", "I'll remind you": "תישלח תזכורת", "Choose a time in the future": "צריך לבחור זמן בעתיד",
  "Start a flow…": "התחלת תהליך…", "No flow is ready": "אין תהליך מוכן", "Flow started": "התהליך התחיל", "A flow is running here:": "תהליך רץ כאן:", "Stop": "עצירה", "They asked automatic messages to stop.": "ביקשו כאן להפסיק הודעות אוטומטיות.", "Allow again": "לאפשר שוב", "Older messages from your phone": "הודעות ישנות יותר מהטלפון", "Asked your phone. They arrive in a moment if it's online.": "הבקשה נשלחה לטלפון. ההודעות יגיעו בעוד רגע אם הוא מחובר.",
  "Flows": "תהליכים", "Auto-replies": "מענה אוטומטי", "Scheduled messages": "הודעות מתוזמנות", "Reminders": "תזכורות", "Done": "בוצע", "None yet. Flows are built in the Kestrel app, or by an AI agent you connect.": "עדיין אין. תהליכים בונים באפליקציית Kestrel, או בעזרת סוכן AI שמחברים.", "None yet.": "עדיין אין.", "Nothing scheduled": "אין הודעות מתוזמנות", "No reminders": "אין תזכורות",
  "blocks": "שלבים", "started": "התחילו", "finished": "הסתיימו", "Running in": "רץ אצל", "When someone writes": "כשמישהו כותב", "On certain words": "על מילים מסוימות", "On a first message": "בהודעה ראשונה", "On a missed call": "בשיחה שלא נענתה", "Started by hand": "מופעל ידנית",
  "These run on your PC right now, so they stop when it's off. To run them here, open AI, Always on in the Kestrel app.": "כרגע הם רצים במחשב שלך, ולכן נעצרים כשהוא כבוי. כדי להריץ אותם כאן, יש לפתוח AI, עובד תמיד באפליקציית Kestrel.", "Run them here": "להריץ כאן",
  "This keeps running while your PC is off.": "זה ממשיך לרוץ גם כשהמחשב כבוי.", "Waiting for your approval": "ממתין לאישור שלך", "Nothing is waiting.": "שום דבר לא ממתין.", "Discard": "ביטול ההודעה", "to": "אל",
  "What agents may do": "מה מותר לסוכנים", "Full control": "שליטה מלאה", "Approve sends": "אישור שליחה", "Read only": "קריאה בלבד", "They read, send and react on their own, within the send limit.": "הם קוראים, שולחים ומגיבים לבד, עד מגבלת השליחה.", "Every message they write waits for you.": "כל הודעה שהם כותבים מחכה לך.", "They can read and search, nothing else.": "הם יכולים לקרוא ולחפש, ולא יותר.",
  "Messages a minute, at most": "הודעות בדקה, לכל היותר", "Connect an agent": "חיבור סוכן", "Anyone with this token can use your WhatsApp. Give it only to agents you trust.": "כל מי שמחזיק באסימון הזה יכול להשתמש ב-WhatsApp שלך. לתת אותו רק לסוכנים שסומכים עליהם.", "Show token": "הצגת האסימון", "Copy Claude Code setup": "העתקת ההגדרה ל-Claude Code", "New token": "אסימון חדש", "Every agent you connected stops working until it gets the new one.": "כל סוכן שחובר יפסיק לעבוד עד שיקבל את החדש.",
  "Webhooks": "Webhooks", "These addresses get every new message.": "הכתובות האלה מקבלות כל הודעה חדשה.", "Add": "הוספה", "Remove": "הסרה", "Activity": "פעילות", "No activity yet.": "עדיין אין פעילות.",
  "Language": "שפה", "Notifications in this browser": "התראות בדפדפן הזה", "They come while this page is open.": "הן מגיעות כל עוד העמוד פתוח.", "Your browser blocks them. Allow notifications for this site first.": "הדפדפן חוסם אותן. צריך קודם לאפשר התראות לאתר הזה.", "Claude key, for AI replies": "מפתח Claude, לתשובות AI", "Saved. It's never shown again.": "נשמר. הוא לא יוצג שוב.", "Paste a key": "הדבקת מפתח",
  "Where you're signed in": "איפה את/ה מחובר/ת", "this one": "המכשיר הזה", "Sign out": "יציאה", "Change password": "החלפת סיסמה", "Current password": "הסיסמה הנוכחית", "New password": "סיסמה חדשה", "Changed. Every other device was signed out.": "הוחלפה. כל שאר המכשירים נותקו.",
  "Unlink WhatsApp": "ניתוק WhatsApp", "Kestrel stops getting messages here until you link it again.": "Kestrel יפסיק לקבל כאן הודעות עד שיקושר שוב.", "Time zone": "אזור זמן", "Not set. Connect the Kestrel app, or set TZ on the server.": "לא הוגדר. אפשר לחבר את אפליקציית Kestrel, או להגדיר TZ בשרת.",
  "No connection. Trying again…": "אין חיבור. מנסה שוב…", "typing…": "מקליד/ה…", "Couldn't load it": "הטעינה נכשלה", "Open": "פתיחה", "Yes": "כן", "Close": "סגירה", "Votes": "קולות", "Your microphone isn't available": "המיקרופון לא זמין", "Mute notifications": "השתקה", "Nothing found": "לא נמצאו תוצאות", "Save to device": "שמירה במכשיר", "React": "תגובה", "Download": "הורדה",
};
const T = (s) => (lang === "he" && HE[s]) || s;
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
  return ago > 0 && ago < 7 ? d.toLocaleDateString(loc(), { weekday: "long" }) : d.toLocaleDateString(loc());
}
const when = (ts) => (!ts ? "" : day(ts) === day(Date.now() / 1000) ? clock(ts) : dayName(ts));
const full = (ts) => new Date(ts * 1000).toLocaleString(loc(), { dateStyle: "medium", timeStyle: "short" });
const size = (n) => (n > 1048576 ? (n / 1048576).toFixed(1) + " MB" : Math.max(1, Math.round((n || 0) / 1024)) + " KB");
const length = (s) => Math.floor((s || 0) / 60) + ":" + String((s || 0) % 60).padStart(2, "0");

// ------------------------------------------------------------------ the server

class Err extends Error {}
async function api(path, body, more = {}) {
  let r;
  const o = { method: body === undefined ? "GET" : "POST", headers: { "X-Kestrel": "1" }, ...more };
  if (body !== undefined && !more.raw) { o.headers = { ...o.headers, "Content-Type": "application/json" }; o.body = JSON.stringify(body); }
  try { r = await fetch("/web/api" + path, o); } catch { throw new Err(T("No connection. Trying again…")); }
  const v = await r.json().catch(() => null);
  if (r.status === 401) { boot(); throw new Err(v?.error || "401"); }
  if (!r.ok) throw new Err(v?.error || r.status + "");
  return v;
}
const tool = (name, args) => api("/tool/" + name, args);
/** Do it, and say so when it fails. */
async function go(f, ok) {
  try { const r = await f(); if (ok) toast(T(ok)); return r ?? true; } catch (e) { toast(e.message, true); return null; }
}
const mediaUrl = (m, more = "") => `/web/api/media/${encodeURIComponent(m.chat)}/${encodeURIComponent(m.id)}${more}`;

let toastEl;
function toast(text, bad) {
  toastEl?.remove();
  toastEl = h("div.toast" + (bad ? ".bad" : ""), { role: "status" }, text);
  document.body.append(toastEl);
  const mine = toastEl;
  setTimeout(() => mine.remove(), bad ? 6000 : 2500);
}

function dialog(title, kids, buttons) {
  const close = () => { over.remove(); from?.focus?.(); };
  const from = document.activeElement;
  const over = h("div.over", { onclick: (e) => e.target === over && close(), onkeydown: (e) => e.key === "Escape" && (e.stopPropagation(), close()) },
    h("div.dlg", { role: "dialog", "aria-modal": "true", "aria-label": title }, h("h3", null, title), kids,
      h("div.end", null, h("button.b", { onclick: close }, T(buttons.length ? "Cancel" : "Close")),
        buttons.map(([t, f, cls]) => h("button.b." + (cls || "p"), { onclick: async (e) => { e.target.disabled = true; if ((await f()) !== false) close(); else e.target.disabled = false; } }, t)))));
  document.body.append(over);
  (over.querySelector("input,textarea,select") || over.querySelector("button")).focus();
  return close;
}

let menuEl;
function closeMenu() { menuEl?.remove(); menuEl = null; }
/** items: [icon, text, action] or an element */
function menu(e, items) {
  e.preventDefault(); e.stopPropagation(); closeMenu();
  const from = e.currentTarget;
  menuEl = h("div.menu", { role: "menu", onkeydown: (k) => {
    if (k.key === "Escape") { closeMenu(); from?.focus?.(); }
    const all = [...menuEl.querySelectorAll("button")], i = all.indexOf(document.activeElement);
    if (k.key === "ArrowDown" || k.key === "ArrowUp") { k.preventDefault(); all[(i + (k.key === "ArrowDown" ? 1 : all.length - 1)) % all.length].focus(); }
  } }, items.filter(Boolean).map((x) => (x instanceof Node ? x : h("button" + (x[3] ? ".danger" : ""), { role: "menuitem", onclick: () => { closeMenu(); x[2](); } }, icon(x[0]), x[1]))));
  document.body.append(menuEl);
  const r = menuEl.getBoundingClientRect(), box = from?.getBoundingClientRect?.();
  const [x, y] = e.type === "contextmenu" || !box ? [e.clientX, e.clientY] : [lang === "he" ? box.left : box.right - r.width, box.bottom + 2];
  menuEl.style.left = Math.max(8, Math.min(x, innerWidth - r.width - 8)) + "px";
  menuEl.style.top = Math.max(8, Math.min(y, innerHeight - r.height - 8)) + "px";
  menuEl.querySelector("button")?.focus({ preventScroll: true });
}
addEventListener("pointerdown", (e) => menuEl && !menuEl.contains(e.target) && closeMenu(), true);

// ------------------------------------------------------------------ signing in

let S = null; // the state from the server
let ws, wsWait = 1000, booting = false;

async function boot() {
  if (booting) return;
  booting = true;
  try {
    const v = await (await fetch("/web/hello")).json();
    setLang(v.language);
    if (v.needs !== "nothing") { stopLive(); return gate(v.needs); }
    S = await api("/state");
    setLang(S.language);
    live();
    draw();
    route();
  } catch {
    $app.replaceChildren(h("div.gate", null, h("p.muted", null, T("No connection. Trying again…"))));
    setTimeout(boot, 4000);
  } finally { booting = false; }
}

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
  $app.replaceChildren(h("div.gate", null, h("div", null, body)));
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
  ws.onopen = () => { wsWait = 1000; offline(false); };
  ws.onmessage = (e) => heard(JSON.parse(e.data));
  ws.onclose = () => { offline(true); setTimeout(async () => { try { S = await api("/state"); live(); draw(); } catch { wsWait = Math.min(wsWait * 1.7, 30000); if (S) ws.onclose(); } }, wsWait); };
}
const offline = (on) => { const el = document.querySelector(".offline"); if (el) el.hidden = !on; };

const reload = later(() => { loadChats(); if (cur) loadMessages(); }, 700);
const refreshPage = later(async () => { try { S = await api("/state"); badges(); if (view !== "chats") draw(); } catch {} }, 500);

function heard(e) {
  switch (e.type) {
    case "connection": {
      const was = S.connection.state;
      S.connection = e.connection;
      const seen = document.querySelector(".qr");
      if (e.connection.state === "qr" && seen) seen.replaceChildren(qr(e.connection)); // you may be typing below it
      else if (e.connection.state === "connected") { if ($main) reload(); else boot(); }
      else if (was !== e.connection.state && (!$main || e.connection.state !== "connecting")) draw();
      break;
    }
    case "message":
      if (cur && e.message.chat === cur.jid) { gotMessage(e.message); }
      if (!e.message.me && e.message.kind !== "system") tell(e.message, e.chat_name);
      reload();
      break;
    case "typing":
      if (cur?.jid === e.chat) { typing = e.typing ? (cur.group ? e.who + " " : "") + T("typing…") : ""; subtitle(); clearTimeout(typingEnd); typingEnd = setTimeout(() => { typing = ""; subtitle(); }, 15000); }
      break;
    case "pending_changed": refreshPage(); break;
    case "reminder": toast(e.name + ": " + e.text); notify(e.name, e.text, e.chat); refreshPage(); break;
    case "chats_changed": case "reaction": case "vote": reload(); if (view === "auto") refreshPage(); break;
  }
}
let typing = "", typingEnd;

const muted = (jid) => chats.find((c) => c.jid === jid)?.muted;
function tell(m, name) {
  if (localStorage.notify !== "1" || muted(m.chat) || (document.hasFocus() && cur?.jid === m.chat)) return;
  notify(name, (m.who && m.who.name !== name ? m.who.name + ": " : "") + (m.text || kindName(m)), m.chat);
}
function notify(title, body, chat) {
  if (localStorage.notify !== "1" || !("Notification" in window) || Notification.permission !== "granted") return;
  try { const n = new Notification(title, { body, icon: "/icon.svg", tag: chat }); n.onclick = () => { focus(); openChat(chat); n.close(); }; } catch {}
}

// you're here: "away" rules wait
let lastHere = 0;
const here = () => { if (S && Date.now() - lastHere > 60000) { lastHere = Date.now(); api("/here", { idle: 0 }).catch(() => {}); } };
for (const e of ["pointerdown", "keydown"]) addEventListener(e, here, { passive: true });

// ------------------------------------------------------------------ the frame

let view = "chats", chats = [], filter = "all", query = "", listLimit = 100, cur = null;
let $list, $talk, $msgs, $main;

function draw() {
  if (!S) return;
  closeMenu();
  if (S.connection.state !== "connected" && !(S.connection.state === "connecting" && S.me)) { $main = null; return $app.replaceChildren(linkPage()); }
  const rail = (id, name, ico, badge) => h("button.ib" + (view === id ? ".on" : ""), { title: T(name), "aria-label": T(name), "aria-current": view === id ? "page" : null, "data-v": id, onclick: () => { location.hash = id === "chats" ? "" : "#/" + id; } }, icon(ico), badge ? h("span.badge", null, badge > 99 ? "99+" : badge) : null);
  $main = h("div.main", null,
    h("nav.rail", null, rail("chats", "Chats", "chat", S.unread), rail("auto", "Flows & automations", "flow"), rail("agents", "Agents", "robot", S.pending), h("div.gap", { style: { flex: 1 } }), rail("settings", "Settings", "gear")));
  $app.replaceChildren($main);
  if (view === "chats") {
    $main.append(listPane(), ($talk = h("section.talk")));
    drawTalk(); loadChats();
    if (cur) loadMessages(true);
  } else {
    const box = h("div");
    $main.append(h("section.page", null, box));
    ({ auto: autoPage, agents: agentsPage, settings: settingsPage })[view](box).catch((e) => box.append(h("p.danger", null, e.message)));
  }
}
function badges() {
  for (const [v, n] of [["chats", S.unread], ["agents", S.pending]]) {
    const b = document.querySelector(`.rail [data-v=${v}]`);
    if (!b) continue;
    b.querySelector(".badge")?.remove();
    if (n) b.append(h("span.badge", null, n > 99 ? "99+" : n));
  }
}
function route() {
  const [, v, id] = location.hash.split("/");
  const was = view;
  view = ["auto", "agents", "settings"].includes(v) ? v : "chats";
  const jid = v === "chat" && id ? decodeURIComponent(id) : null;
  if (view !== was || !$main) { cur = jid ? chatOf(jid) : null; reply = editing = null; return draw(); }
  if (view === "chats" && jid !== cur?.jid) { cur = jid ? chatOf(jid) : null; reply = editing = null; typing = ""; drawTalk(); markList(); if (cur) loadMessages(true); }
}
addEventListener("hashchange", route);
const chatOf = (jid) => chats.find((c) => c.jid === jid) || { jid, name: "", group: jid.endsWith("@g.us") };
const openChat = (jid) => { location.hash = "#/chat/" + encodeURIComponent(jid); };

// ------------------------------------------------------------------ the list

function avatar(c, small) {
  const letter = [...(c.name || "?").replace(/^[~+]/, "")].find((x) => /\p{L}|\p{N}/u.test(x)) || "?";
  const img = h("img", { src: "/web/api/avatar/" + encodeURIComponent(c.jid), alt: "", loading: "lazy", onerror: () => img.remove() });
  return h("div.av" + (small ? ".s" : ""), { "aria-hidden": "true" }, letter.toUpperCase(), img);
}

function listPane() {
  const search = h("input", { placeholder: T("Search or start a new chat"), "aria-label": T("Search or start a new chat"), value: query, oninput: later(() => { query = search.value.trim(); loadChats(); }, 250), onkeydown: (e) => { if (e.key === "Escape") { search.value = query = ""; loadChats(); } } });
  $list = h("div.scroll", { onscroll: () => { if (!query && chats.length >= listLimit && $list.scrollTop + $list.clientHeight > $list.scrollHeight - 600) { listLimit += 200; loadChats(); } } });
  const chip = (id, t) => h("button.chip" + (filter === id ? ".on" : ""), { "aria-pressed": String(filter === id), onclick: () => { filter = id; listLimit = 100; $list.parentElement.replaceWith(listPane()); loadChats(); } }, T(t));
  return h("aside.list", null, h("div.head", null, h("h2.grow", null, T("Chats"))), h("div.offline", { hidden: true }, T("No connection. Trying again…")),
    h("div.search", null, icon("search", true), search), h("div.chips", null, chip("all", "All"), chip("unread", "Unread"), chip("favorites", "Favorites"), chip("groups", "Groups"), chip("archived", "Archived")), $list);
}

let listTurn = 0;
async function loadChats() {
  if (view !== "chats" || !$list) return;
  const turn = ++listTurn, q = query;
  try {
    const list = await api(`/chats?q=${encodeURIComponent(q)}&show=${q ? "" : filter}&limit=${listLimit}`);
    const found = q.length > 1 ? await api("/find?q=" + encodeURIComponent(q)) : null;
    if (turn !== listTurn) return;
    chats = list;
    if (cur) { const c = list.find((c) => c.jid === cur.jid); if (c) { cur = c; subtitle(); } }
    const top = $list.scrollTop, rows = list.map(chatRow);
    if (found) {
      const people = found.people.filter((p) => !list.some((c) => c.jid === p.jid)), digits = q.replace(/[\s()+-]/g, "");
      if (/^\d{7,15}$/.test(digits)) people.push({ jid: digits + "@s.whatsapp.net", name: "+" + digits });
      if (people.length) rows.push(h("div.head.muted", null, T("People")), people.map((p) => h("button.chat", { onclick: () => openChat(p.jid) }, avatar(p), h("div.t", null, h("div.cut", null, p.name), p.phone && h("div.cut.muted.small", { dir: "ltr" }, "+" + p.phone)))));
      if (found.messages.length) rows.push(h("div.head.muted", null, T("Messages")), found.messages.map((m) => h("button.chat", { onclick: () => { hit = m.id; openChat(m.chat); if (cur?.jid === m.chat) loadMessages(true); } }, h("div.t", null, h("div.l", null, h("div.grow.cut", null, m.chat_name), h("time", null, when(m.ts))), h("div.cut.muted.small.side", { dir: "auto" }, m.text)))));
    }
    $list.replaceChildren(...(rows.length ? rows.flat(3) : [h("p.empty", null, T(q ? "Nothing found" : "No chats here"))]));
    $list.scrollTop = top;
  } catch (e) { if (S && turn === listTurn && !$list.children.length) $list.replaceChildren(h("p.empty", null, e.message)); }
}

function chatRow(c) {
  const acts = (e) => menu(e, [
    ["pin", T(c.pinned ? "Unpin" : "Pin"), () => chatAct(c, c.pinned ? "unpin" : "pin")], ["mute", T(c.muted ? "Unmute" : "Mute"), () => chatAct(c, c.muted ? "unmute" : "mute")],
    ["star", T(c.favorite ? "Remove from favorites" : "Add to favorites"), () => chatAct(c, c.favorite ? "unfavorite" : "favorite")],
    ["dot", T(c.unread ? "Mark as read" : "Mark as unread"), () => (c.unread ? go(() => tool("mark_read", { chat: c.jid })) : chatAct(c, "mark_unread"))],
    ["archive", T(c.archived ? "Unarchive" : "Archive"), () => chatAct(c, c.archived ? "unarchive" : "archive")]]);
  return h("button.chat" + (c.jid === cur?.jid ? ".on" : "") + (c.unread ? ".new" : ""), { "data-jid": c.jid, onclick: () => openChat(c.jid), oncontextmenu: acts }, avatar(c),
    h("div.t", null, h("div.l", null, h("div.grow.cut.side", { dir: "auto" }, c.name), h("time", null, when(c.ts))),
      h("div.l", null, h("div.grow.cut.muted.small.side", { dir: "auto" }, c.last), c.muted && h("span.muted", null, icon("mute", true)), c.pinned && h("span.muted", null, icon("pin", true)), c.unread ? h("span.badge", null, c.unread > 0 ? c.unread : "") : null)));
}
const chatAct = (c, action) => go(() => tool("chat_action", { chat: c.jid, action })).then(loadChats);
const markList = () => $list?.querySelectorAll(".chat[data-jid]").forEach((el) => el.classList.toggle("on", el.dataset.jid === cur?.jid));

// ------------------------------------------------------------------ one chat

let msgs = [], reply = null, editing = null, hit = null, moreLeft = true, info = {}, drafts = {}, rec = null;
let $text, $sub, $re, $note;

function drawTalk() {
  $main.classList.toggle("open", !!cur);
  msgs = []; moreLeft = true; info = {};
  if (!cur) return $talk.replaceChildren(h("div.empty", null, h("img", { src: "/icon.svg", alt: "", width: 56 }), h("h2", null, T("Select a chat")), h("p", null, T("Your chats, from any browser."))));
  $sub = h("div.small.muted.cut.side");
  $msgs = h("div.msgs", { onscroll: () => { if ($msgs.scrollTop < 300 && moreLeft && msgs.length) older(); $down.hidden = atEnd(); }, tabIndex: -1 });
  const $down = h("button.ib.down", { hidden: true, "aria-label": "↓", onclick: () => ($msgs.scrollTop = $msgs.scrollHeight) }, icon("down"));
  $note = h("div"); $re = h("div");
  $talk.replaceChildren(h("header.head", null, h("span.back", null, ib("back", T("Back"), () => (location.hash = ""))), avatar(cur, true), h("div.grow", null, h("div.cut.title.side", { dir: "auto" }), $sub), ib("more", T("More"), talkMenu)),
    $note, $msgs, $down, composer());
  subtitle();
  $talk.ondragover = (e) => { if ([...e.dataTransfer.types].includes("Files")) { e.preventDefault(); if (!$talk.querySelector(".drop")) $talk.append(h("div.drop", null, T("Drop files to send"))); } };
  $talk.ondragleave = (e) => { if (!$talk.contains(e.relatedTarget)) $talk.querySelector(".drop")?.remove(); };
  $talk.ondrop = (e) => { e.preventDefault(); $talk.querySelector(".drop")?.remove(); sendFiles([...e.dataTransfer.files]); };
}
function subtitle() {
  if (!cur || !$sub) return;
  const t = $talk.querySelector(".title"), a = $talk.querySelector(".head .av");
  if (t && t.textContent !== cur.name) { t.textContent = cur.name; a?.replaceWith(avatar(cur, true)); }
  $sub.textContent = typing || (cur.phone && !cur.name.includes(cur.phone.slice(-4)) ? "+" + cur.phone : "");
  $sub.dir = typing ? "auto" : "ltr";
}
const atEnd = () => $msgs.scrollHeight - $msgs.scrollTop - $msgs.clientHeight < 120;

async function loadMessages(first) {
  const jid = cur.jid;
  try {
    const v = await api(`/messages?chat=${encodeURIComponent(jid)}&limit=${first ? 60 : Math.min(Math.max(60, msgs.length), 300)}`);
    if (cur?.jid !== jid) return;
    cur = { ...cur, ...v.chat }; info = v;
    subtitle(); drawNote();
    const end = first || atEnd();
    if (msgs.length > v.messages.length) { const ids = new Set(v.messages.map((m) => m.id)); msgs = msgs.filter((m) => !ids.has(m.id) && m.ts < (v.messages[0]?.ts ?? 0)).concat(v.messages); } else msgs = v.messages;
    if (first) moreLeft = v.messages.length >= 60;
    drawMessages();
    if (hit) jump(hit); else if (end) $msgs.scrollTop = $msgs.scrollHeight;
    if (first) for (const im of $msgs.querySelectorAll("img")) im.addEventListener("load", () => { if (!hit && atEndSoon) $msgs.scrollTop = $msgs.scrollHeight; }, { once: true });
    atEndSoon = true; setTimeout(() => (atEndSoon = false), 1500);
    if (v.chat.unread && document.hasFocus()) tool("mark_read", { chat: jid }).catch(() => {});
  } catch (e) { if (first && cur?.jid === jid) $msgs.replaceChildren(h("p.empty", null, e.message)); }
}
let atEndSoon = false, loadingOlder = false;
addEventListener("focus", () => { if (view === "chats" && cur && info.chat?.unread) { info.chat.unread = 0; tool("mark_read", { chat: cur.jid }).catch(() => {}); } });

async function older() {
  if (loadingOlder) return;
  loadingOlder = true;
  const jid = cur.jid;
  try {
    // the same second may hold more: ask for it again and leave out what's here
    const v = await api(`/messages?chat=${encodeURIComponent(jid)}&limit=60&before=${msgs[0].ts + 1}`);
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
  for (let i = 0; i < 25 && !msgs.some((m) => m.id === id) && moreLeft; i++) if (!(await older())) break;
  const el = $msgs.querySelector(`[data-id="${CSS.escape(id)}"]`);
  if (!el) return;
  el.scrollIntoView({ block: "center" }); el.classList.add("hit"); setTimeout(() => el.classList.remove("hit"), 1600);
}

function gotMessage(m) {
  const end = atEnd(), i = msgs.findIndex((x) => x.id === m.id);
  if (i >= 0) msgs[i] = m; else msgs.push(m);
  if (!m.me) { typing = ""; subtitle(); }
  drawMessages();
  if (end || m.me) $msgs.scrollTop = $msgs.scrollHeight;
  if (!m.me && document.hasFocus()) tool("mark_read", { chat: m.chat }).catch(() => {});
}

/** Only what changed is made again, so a video keeps playing and a selection stays. */
function drawMessages() {
  const had = new Map([...$msgs.children].map((el) => [el.dataset.key, el]));
  const out = [];
  if (!moreLeft && msgs.length) out.push(["older", "", () => h("button.day", { onclick: () => go(() => tool("get_older_messages", { chat: cur.jid }), "Asked your phone. They arrive in a moment if it's online.") }, T("Older messages from your phone"))]);
  let d = null, prev = null;
  for (const m of msgs) {
    if (day(m.ts) !== d) { d = day(m.ts); prev = null; const n = dayName(m.ts); out.push(["d" + d, n, () => h("div.day", null, n)]); }
    const first = !prev || prev.me !== m.me || prev.who?.jid !== m.who?.jid || prev.kind === "system";
    out.push([m.id, JSON.stringify(m) + first, () => bubble(m, first)]);
    prev = m;
  }
  const els = out.map(([key, sig, make]) => { const o = had.get(key); if (o && o.sig === sig) return o; const el = make(); el.dataset.key = key; el.sig = sig; return el; });
  const keep = new Set(els);
  for (const el of [...$msgs.children]) if (!keep.has(el)) el.remove();
  els.forEach((el, i) => { if ($msgs.children[i] !== el) $msgs.insertBefore(el, $msgs.children[i] || null); });
}

const KINDS = { image: "Photo", video: "Video", audio: "Audio", document: "Document", sticker: "Sticker", location: "Location", contact: "Contact", poll: "Poll" };
const kindName = (m) => (m.kind === "audio" && m.media?.voice ? T("Voice message") : T(KINDS[m.kind] || "Message"));

/** *bold*, _italic_, ~struck~, `code`, links and @people, as elements. */
function rich(text, tags, flat) {
  const out = [];
  const plain = (s) => {
    let at = 0;
    for (const m of s.matchAll(/@(\d{6,20})/g)) if (tags?.[m[1]]) { out.push(s.slice(at, m.index), h("b", null, "@" + tags[m[1]])); at = m.index + m[0].length; }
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
      out.push(h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, cut), m[1].slice(cut.length));
    } else if (m[2] || m[3]) out.push(h("code", null, m[2] || m[3]));
    else out.push(h({ "*": "b", _: "i", "~": "s" }[m[4]], null, rich(m[5], tags, flat)));
  }
  plain(text.slice(at));
  return out;
}
const onlyEmoji = (t) => t.length < 24 && /^(\p{Extended_Pictographic}|\p{Emoji_Component}|\s){1,}$/u.test(t) && !/^[\d#*\s]+$/.test(t) && [...new Intl.Segmenter().segment(t.replace(/\s/g, ""))].length <= 3;

function bubble(m, first) {
  if (m.kind === "system") return h("div.sys", { dir: "auto" }, m.text);
  const x = m.media || {}, sticker = m.kind === "sticker" && !m.deleted;
  const el = h("div.m" + (m.me ? ".me" : "") + (first ? ".first" : "") + (sticker ? ".st" : "") + (m.reactions?.length ? ".hasrx" : ""), { "data-id": m.id, ondblclick: (e) => { if (!m.deleted && !e.target.closest("button,a,video,audio")) { getSelection().removeAllRanges(); setReply(m); } }, oncontextmenu: (e) => { if (!getSelection().toString() && !e.target.closest("a")) msgMenu(e, m); }, ...hold((e) => msgMenu(e, m)) });
  if (m.who && cur.group && first) add(el, [h("div.who", { dir: "auto" }, m.who.name, !m.who.saved && m.who.phone && m.who.name !== "+" + m.who.phone ? h("span", { dir: "ltr" }, "  +" + m.who.phone) : null)]);
  if (m.deleted) add(el, [h("div.tag", null, T("This message was deleted"))]);
  else {
    if (m.forwarded) add(el, [h("div.tag", null, T("Forwarded"))]);
    if (m.quote) add(el, [h("button.q", { onclick: () => { if (!m.quote.chat) return jump(m.quote.id); hit = m.quote.id; openChat(m.quote.chat); } }, h("b", { dir: "auto" }, m.quote.who ? m.quote.who.name : T("You")), h("div", null, rich(m.quote.text, m.quote.tags, true)))]);
    add(el, [body(m, x)]);
  }
  const tick = m.me && !m.deleted && [["clock"], ["one"], ["two"], ["two", "read"], ["two", "read"]][m.status];
  add(el, [h("div.foot", null, m.starred && icon("star", true), m.edited && !m.deleted && h("span", null, T("Edited")), h("span", { title: full(m.ts) }, clock(m.ts)), tick && h("span" + (tick[1] ? ".read" : ""), null, icon(tick[0], true)))]);
  if (!m.deleted) add(el, [h("button.more", { "aria-label": T("More"), onclick: (e) => msgMenu(e, m) }, icon("down", true))]);
  if (m.reactions?.length) {
    add(el, [h("div.rx", null, [...new Set(m.reactions.map((r) => r.emoji))].slice(0, 4).join(""), m.reactions.length > 1 ? h("span.small", null, " " + m.reactions.length) : null)]);
  }
  return el;
}

function body(m, x) {
  const text = m.text && !["location", "poll", "buttons"].includes(m.kind) ? h("div.txt" + (m.kind === "text" && onlyEmoji(m.text) ? ".big" : ""), null, rich(m.text, m.tags)) : null;
  const broken = (e) => e.target.closest(".pic,.stk")?.replaceWith(h("button.file", { onclick: () => window.open(mediaUrl(m, "?save=true")) }, icon("file"), T("Couldn't load it")));
  switch (m.kind) {
    case "image": case "video": {
      const w = x.w || 4, hh = x.h || 3, k = Math.min(330 / w, 340 / hh), video = m.kind === "video";
      const box = h("button.pic", { "aria-label": T(video ? "Video" : "Photo"), onclick: () => viewer(m), style: { width: Math.max(140, w * k) + "px", aspectRatio: `${Math.max(w * k, 140)} / ${hh * k}`, backgroundImage: x.thumb ? `url(data:image/jpeg;base64,${x.thumb})` : "" } },
        video ? [x.gif ? h("video", { src: mediaUrl(m), autoplay: true, loop: true, muted: true, playsInline: true, onerror: () => {} }) : h("span.play", null, icon("play"))] : h("img", { src: mediaUrl(m), alt: m.text || T("Photo"), loading: "lazy", onerror: broken }));
      return [box, text];
    }
    case "sticker": return h("img.stk", { src: mediaUrl(m), alt: T("Sticker"), loading: "lazy", onerror: broken });
    case "audio": return h("audio", { controls: true, preload: "none", src: mediaUrl(m), "aria-label": kindName(m) + " " + length(x.secs) });
    case "document": return [h("a.file", { href: mediaUrl(m, "?save=true"), download: x.name || "" }, icon("file"), h("div.grow", null, h("div.cut", { dir: "auto" }, x.name || T("Document")), h("div.small.muted", null, size(x.size))), icon("save", true)), text];
    case "location": { const p = m.place || {}; return h("a.file", { href: `https://www.google.com/maps?q=${+p.lat},${+p.lon}`, target: "_blank", rel: "noopener noreferrer" }, icon("pin"), h("div.grow", { dir: "auto" }, p.name || T("Location"), p.address && h("div.small.muted", null, p.address))); }
    case "poll": if (m.poll) return pollBody(m); break;
    case "buttons": if (m.box) return [m.box.title && h("b", { dir: "auto" }, m.box.title), h("div.txt", null, rich(m.box.body || "")), m.box.footer && h("div.small.muted", { dir: "auto" }, m.box.footer), m.box.options.map((o) => h("button.tap", { onclick: () => go(() => tool("tap_button", { chat: m.chat, message_id: m.id, option: o })) }, o))]; break;
  }
  return text || h("div.txt", null, m.text || kindName(m));
}

function pollBody(m) {
  const p = m.poll, most = Math.max(1, ...p.options.map((o) => o.votes)), mine = p.options.filter((o) => o.mine).map((o) => o.text);
  return [h("b", { dir: "auto" }, p.question), p.options.map((o) => h("button.opt", { "aria-pressed": String(o.mine), onclick: () => {
    const next = o.mine ? mine.filter((t) => t !== o.text) : p.one ? [o.text] : [...mine, o.text];
    go(() => tool("vote_poll", { chat: m.chat, message_id: m.id, options: next })).then(reload);
  } }, h("div.row", null, h("span", null, o.mine ? "●" : "○"), h("span.grow", { dir: "auto" }, o.text), h("span.small", null, o.votes)), h("div.bar", null, h("i", { style: { width: (100 * o.votes) / most + "%" } }))))];
}

function viewer(m) {
  const close = () => { box.remove(); removeEventListener("keydown", key); };
  const all = msgs.filter((x) => ["image", "video"].includes(x.kind) && !x.deleted && !x.media?.gif), step = (d) => { const n = all[all.findIndex((x) => x.id === m.id) + d]; if (n) { close(); viewer(n); } };
  const key = (e) => { if (e.key === "Escape") close(); else if (e.key === "ArrowLeft") step(lang === "he" ? 1 : -1); else if (e.key === "ArrowRight") step(lang === "he" ? -1 : 1); };
  const box = h("div.view", { role: "dialog", "aria-modal": "true" },
    h("div.head", null, h("div.grow", null, h("div.cut", { dir: "auto" }, m.me ? T("You") : m.who?.name || cur.name), h("div.small", null, full(m.ts))), ib("forward", T("Forward"), () => { close(); forward(m); }), h("a.ib", { href: mediaUrl(m, "?save=true"), download: "", title: T("Save"), "aria-label": T("Save") }, icon("save")), ib("x", T("Close"), close)),
    h("div.stage", { onclick: (e) => e.target.classList.contains("stage") && close() }, m.kind === "video" ? h("video", { src: mediaUrl(m), controls: true, autoplay: true, playsInline: true, onerror: () => toast(T("Couldn't load it"), true) }) : h("img", { src: mediaUrl(m), alt: m.text || T("Photo") })),
    m.text && h("div.cap", null, rich(m.text, m.tags)));
  document.body.append(box); addEventListener("keydown", key); box.querySelector("button").focus();
}

function msgMenu(e, m) {
  if (m.deleted || m.kind === "system") return;
  const mineNow = m.reactions?.find((r) => r.mine)?.emoji;
  const react = (em) => { closeMenu(); go(() => tool("react", { chat: m.chat, message_id: m.id, emoji: em === mineNow ? "" : em })).then(reload); };
  menu(e, [h("div.rs", { role: "group", "aria-label": T("React") }, ["👍", "❤️", "😂", "😮", "😢", "🙏"].map((x) => h("button" + (x === mineNow ? ".on" : ""), { "aria-pressed": String(x === mineNow), onclick: () => react(x) }, x))),
    ["reply", T("Reply"), () => setReply(m)], m.text && ["copy", T("Copy"), () => copy(m.text)], ["forward", T("Forward"), () => forward(m)],
    ["star", T(m.starred ? "Unstar" : "Star"), () => go(() => tool("star_message", { chat: m.chat, message_id: m.id, starred: !m.starred })).then(reload)],
    m.media && ["save", T("Save to device"), () => h("a", { href: mediaUrl(m, "?save=true"), download: "" }).click()],
    m.kind === "sticker" && m.media?.sound && ["sound", "♪", () => new Audio(mediaUrl(m, "?sound=true")).play()],
    m.me && m.kind === "text" && Date.now() / 1000 - m.ts < 900 && ["edit", T("Edit"), () => { reply = null; editing = m; $text.value = m.text; drawRe(); grow(); $text.focus(); }],
    ["bin", T("Delete"), () => { const del = (all) => async () => (await go(() => tool("delete_message", { chat: m.chat, message_id: m.id, for_everyone: all }))) && void reload(); dialog(T("Delete this message?"), [], [[T("Delete for me"), del(false), "d"], ...(m.me ? [[T("Delete for everyone"), del(true), "d"]] : [])]); }, true]]);
}
function copy(text) { navigator.clipboard ? navigator.clipboard.writeText(text).then(() => toast(T("Copied")), (e) => toast(e.message, true)) : dialog(T("Copy"), [h("textarea.f", { value: text, readOnly: true, onfocus: (e) => e.target.select() })], []); }

function forward(m) {
  const to = new Set(), box = h("div.scroll", { style: { minHeight: "240px" } });
  const load = async () => {
    const list = await go(() => api("/chats?limit=60&q=" + encodeURIComponent(q.value.trim())));
    if (list) box.replaceChildren(...list.map((c) => h("label.row", { style: { padding: "6px 2px", cursor: "pointer" } }, h("input", { type: "checkbox", checked: to.has(c.jid), onchange: (e) => (e.target.checked ? to.add(c.jid) : to.delete(c.jid)) }), avatar(c, true), h("span.cut", { dir: "auto" }, c.name))));
  };
  const q = h("input.f", { placeholder: T("Search or start a new chat"), "aria-label": T("Search or start a new chat"), oninput: later(load, 250) });
  dialog(T("Send to"), [q, box], [[T("Send"), async () => to.size > 0 && !!(await go(() => tool("forward", { chat: m.chat, message_id: m.id, to: [...to] })))]]);
  load();
}

function drawNote() {
  $note.replaceChildren(...[
    info.flow && h("div.note", null, icon("flow", true), h("span.grow", { dir: "auto" }, T("A flow is running here:") + " " + info.flow), h("button.b", { onclick: () => go(() => api("/flow/stop", { chat: cur.jid })).then(() => loadMessages()) }, T("Stop"))),
    info.opted_out && h("div.note", null, h("span.grow", null, T("They asked automatic messages to stop.")), h("button.b", { onclick: () => go(() => api("/flow/stop", { chat: cur.jid, allow_again: true })).then(() => loadMessages()) }, T("Allow again"))),
  ].filter(Boolean));
}

function talkMenu(e) {
  const c = cur;
  menu(e, [["flow", T("Start a flow…"), () => startFlow(c)], ["clock", T("Schedule a message"), () => askTime(T("Schedule a message"), T("Message"), $text.value, (text, at) => tool("schedule_message", { to: c.jid, text, at }), "Scheduled", () => { $text.value = ""; grow(); })],
    ["bell", T("Remind me"), () => askTime(T("Remind me"), T("What about?"), "", (text, at) => tool("add_reminder", { chat: c.jid, text, at }), "I'll remind you")], ["note", T("Notes"), () => notes(c)],
    ["star", T(c.favorite ? "Remove from favorites" : "Add to favorites"), () => chatAct(c, c.favorite ? "unfavorite" : "favorite")], ["mute", T(c.muted ? "Unmute" : "Mute"), () => chatAct(c, c.muted ? "unmute" : "mute")]]);
}
async function startFlow(c) {
  const v = await go(() => api("/automations"));
  if (!v) return;
  const ok = v.flows.filter((f) => !f.missing);
  if (!ok.length) return toast(T("No flow is ready"));
  const close = dialog(T("Start a flow…"), ok.map((f) => h("button.b", { onclick: async () => { if (await go(() => api("/flow/start", { id: f.id, chat: c.jid }), "Flow started")) { close(); reload(); } } }, f.name || "—")), []);
}
function askTime(title, hint, text, save, ok, after) {
  const d = new Date(Date.now() + 36e5); d.setMinutes(0, 0, 0);
  const t = h("textarea.f", { value: text, placeholder: hint, "aria-label": hint, dir: "auto" }), at = h("input.f", { type: "datetime-local", "aria-label": T("When"), value: new Date(d - d.getTimezoneOffset() * 6e4).toISOString().slice(0, 16) });
  dialog(title, [t, at], [[T("Save"), async () => {
    const ts = Math.floor(new Date(at.value).getTime() / 1000);
    if (!t.value.trim()) return t.focus(), false;
    if (!(ts > Date.now() / 1000)) return toast(T("Choose a time in the future"), true), false;
    const r = await go(() => save(t.value.trim(), ts), ok);
    if (r) after?.();
    return !!r;
  }]]);
}
async function notes(c) {
  const v = await go(() => tool("get_chat_card", { chat: c.jid }));
  if (!v) return;
  const card = v.card, columns = info.stages || [];
  const t = h("textarea.f", { value: card.note || "", rows: 6, dir: "auto", "aria-label": T("Notes") }), st = h("select.f", { "aria-label": T("Column on the board") }, h("option", { value: "none" }, "—"), columns.map((s) => h("option", { value: s, selected: s === card.stage }, s)));
  dialog(T("Notes"), [h("p.muted.small", null, T("Private notes about this chat. Only you see them.")), t, columns.length ? h("label.small.muted", null, T("Column on the board"), st) : null], [[T("Save"), async () => !!(await go(() => tool("update_chat_card", { chat: c.jid, note: t.value, stage: st.value })))]]);
}

// ------------------------------------------------------------------ writing

const setReply = (m) => { editing = null; reply = m; drawRe(); $text.focus(); };
function drawRe() {
  const m = editing || reply;
  $re.replaceChildren(...(m ? [h("div.re", null, h("div.q.grow", { style: { margin: 0 } }, h("b", { dir: "auto" }, editing ? T("Edit") : m.me ? T("You") : m.who?.name || cur.name), h("div.cut.side", { dir: "auto" }, m.text || kindName(m))), ib("x", T("Cancel"), () => { if (editing) $text.value = ""; reply = editing = null; drawRe(); grow(); }))] : []));
}
function grow() { $text.style.height = "40px"; $text.style.height = Math.min($text.scrollHeight, 160) + "px"; $act?.replaceChildren(actButton()); }

let $act, quick = null, lastTyping = 0;
function composer() {
  const jid = cur.jid;
  $text = h("textarea", { rows: 1, placeholder: T("Type a message"), "aria-label": T("Type a message"), dir: "auto", value: drafts[jid] || "", oninput: () => { drafts[jid] = $text.value; grow(); quickOffer(); if (Date.now() - lastTyping > 8000 && $text.value) { lastTyping = Date.now(); tool("set_typing", { chat: jid, typing: true }).catch(() => {}); } },
    onkeydown: (e) => { if (e.key === "Enter" && !e.shiftKey && !touch && !e.isComposing) { e.preventDefault(); $q.firstChild ? $q.querySelector("button").click() : send(); } else if (e.key === "Escape") { if ($q.firstChild) $q.replaceChildren(); else if (reply || editing) { if (editing) $text.value = ""; reply = editing = null; drawRe(); grow(); } } },
    onpaste: (e) => { const f = [...e.clipboardData.files]; if (f.length) { e.preventDefault(); sendFiles(f); } } });
  const pick = h("input", { type: "file", multiple: true, hidden: true, onchange: () => { sendFiles([...pick.files]); pick.value = ""; } });
  $act = h("span"); $q = h("div");
  setTimeout(() => { grow(); if (!touch) $text.focus(); });
  return h("footer.write", null, $q, $re, h("div.row", null, ib("clip", T("Attach"), () => pick.click()), pick, $text, $act));
}
let $q;
function actButton() {
  if (rec) return h("span.row", null, h("span.danger", { role: "timer" }, "● " + length(rec.secs)), ib("x", T("Cancel"), () => rec.stop(false)), ib("send", T("Send"), () => rec.stop(true), true));
  return $text.value.trim() || editing || !navigator.mediaDevices || !window.MediaRecorder ? ib("send", T("Send"), send) : ib("mic", T("Record"), record);
}
/** "/price" offers your saved answers. */
async function quickOffer() {
  const m = /^\/(\S*)$/.exec($text.value);
  if (!m) return $q.replaceChildren();
  const jid = cur.jid;
  if (quick?.jid !== jid) { try { quick = { jid, list: await api("/quick?chat=" + encodeURIComponent(jid)) }; } catch { return; } }
  if (cur?.jid !== jid || !$text.value.startsWith("/")) return;
  const w = m[1].toLowerCase();
  $q.replaceChildren(...quick.list.filter((q) => q.shortcut.toLowerCase().includes(w)).slice(0, 6).map((q) => h("button.row", { style: { padding: "7px 8px", width: "100%" }, onclick: () => { $text.value = q.text; $q.replaceChildren(); grow(); $text.focus(); } }, h("b", null, "/" + q.shortcut), h("span.cut.muted.grow", { dir: "auto" }, q.text))));
}

async function send() {
  const text = $text.value.trim(), jid = cur.jid, r = reply, ed = editing;
  if (!text) return;
  $text.value = drafts[jid] = ""; reply = editing = null; drawRe(); grow(); $text.focus();
  const ok = await go(() => (ed ? tool("edit_message", { chat: jid, message_id: ed.id, text }) : tool("send_message", { to: jid, text, ...(r ? { reply_to: r.id } : {}) })));
  if (!ok && cur?.jid === jid && !$text.value) { $text.value = drafts[jid] = text; reply = r; editing = ed; drawRe(); grow(); }
  reload();
}

const upload = (jid, q, blob, headers = {}) => api("/upload?" + new URLSearchParams({ chat: jid, ...q }), null, { raw: true, method: "POST", body: blob, headers: { "X-Kestrel": "1", "Content-Type": "application/octet-stream", ...headers } });

/** A video's size, length and a small picture of it: the server can't look inside. */
function videoFacts(file) {
  return new Promise((done) => {
    const v = h("video", { muted: true, preload: "auto", src: URL.createObjectURL(file) }), end = (r) => { clearTimeout(t); URL.revokeObjectURL(v.src); done(r); }, t = setTimeout(() => end({}), 6000);
    v.onerror = () => end({});
    v.onloadeddata = () => { v.currentTime = Math.min(0.1, v.duration / 2 || 0); };
    v.onseeked = () => {
      const k = Math.min(1, 96 / Math.max(v.videoWidth, v.videoHeight)), c = h("canvas", { width: Math.round(v.videoWidth * k), height: Math.round(v.videoHeight * k) });
      let thumb = ""; try { c.getContext("2d").drawImage(v, 0, 0, c.width, c.height); thumb = c.toDataURL("image/jpeg", 0.6).split(",")[1]; } catch {}
      end({ q: { w: v.videoWidth, h: v.videoHeight, secs: Math.round(v.duration) || 0 }, thumb });
    };
  });
}

function sendFiles(files) {
  if (!files.length || !cur) return;
  if (files.some((f) => f.size > 64 * 1048576)) return toast(T("That file is too big (up to 64 MB)"), true);
  const jid = cur.jid, r = reply, urls = [];
  const cap = h("input.f", { placeholder: T("Caption"), "aria-label": T("Caption"), dir: "auto", value: $text.value, onkeydown: (e) => { if (e.key === "Enter") e.target.closest(".dlg").querySelector(".b.p").click(); } }), hd = h("input", { type: "checkbox" });
  const pics = files.filter((f) => f.type.startsWith("image/"));
  dialog(`${T("Send to")} ${cur.name}`, [h("div.pics", null, pics.map((f) => { const u = URL.createObjectURL(f); urls.push(u); return h("img", { src: u, alt: f.name }); })), files.filter((f) => !pics.includes(f)).map((f) => h("div.file", null, icon(f.type.startsWith("video/") ? "play" : "file"), h("span.grow.cut", { dir: "auto" }, f.name), h("span.small.muted", null, size(f.size)))), cap, pics.length ? h("label.row", null, hd, T("HD quality")) : null],
    [[T("Send"), async () => {
      toast(T("Sending…"));
      let first = true;
      for (const f of files) {
        const v = f.type.startsWith("video/") ? await videoFacts(f) : {};
        const ok = await go(() => upload(jid, { name: f.name, hd: hd.checked, caption: first ? cap.value : "", reply_to: first && r ? r.id : "", ...(v.q || {}) }, f, v.thumb ? { "X-Thumb": v.thumb } : {}));
        if (!ok) return false;
        first = false;
      }
      urls.forEach((u) => URL.revokeObjectURL(u));
      if (cur?.jid === jid) { $text.value = drafts[jid] = ""; reply = null; drawRe(); grow(); }
      reload();
    }]]);
}

async function record() {
  let stream;
  try { stream = await navigator.mediaDevices.getUserMedia({ audio: true }); } catch { return toast(T("Your microphone isn't available"), true); }
  const jid = cur.jid, r = reply, parts = [], m = new MediaRecorder(stream);
  m.ondataavailable = (e) => parts.push(e.data);
  const mine = (rec = { secs: 0, stop: (keep) => { mine.keep = keep; clearInterval(timer); m.stop(); } });
  const timer = setInterval(() => { mine.secs++; if ($act.isConnected) $act.replaceChildren(actButton()); if (mine.secs >= 900) mine.stop(true); }, 1000);
  m.onstop = async () => {
    stream.getTracks().forEach((t) => t.stop()); rec = null; grow();
    if (!mine.keep) return;
    await go(async () => {
      // to what WhatsApp's voice messages are made from: 48 kHz, one channel, 16 bits
      const a = await new AudioContext().decodeAudioData(await new Blob(parts, { type: m.mimeType }).arrayBuffer());
      const o = new OfflineAudioContext(1, Math.ceil(a.duration * 48000), 48000), s = o.createBufferSource();
      s.buffer = a; s.connect(o.destination); s.start();
      const f = (await o.startRendering()).getChannelData(0), pcm = new Int16Array(f.length);
      for (let i = 0; i < f.length; i++) pcm[i] = Math.max(-1, Math.min(1, f[i])) * 32767;
      await upload(jid, { as: "voice", reply_to: r ? r.id : "" }, pcm.buffer);
    });
    if (cur?.jid === jid) { reply = null; drawRe(); }
    reload();
  };
  m.start(); $act.replaceChildren(actButton());
}

// ------------------------------------------------------------------ the other pages

const sw = (on, name, change) => h("button.sw", { role: "switch", "aria-checked": String(on), "aria-label": name, onclick: async (e) => { const b = e.currentTarget, next = b.getAttribute("aria-checked") !== "true"; b.setAttribute("aria-checked", String(next)); if (!(await go(() => change(next)))) b.setAttribute("aria-checked", String(!next)); } });
const TRIG = { any: "When someone writes", keywords: "On certain words", first: "On a first message", missed_call: "On a missed call", manual: "Started by hand" };

async function autoPage(box) {
  const v = await api("/automations"), again = () => draw();
  const row = (text, small, ...end) => h("div.card", null, h("div.row", null, h("div.grow", null, h("div.side", { dir: "auto" }, text), small && h("div.small.muted", null, small)), end));
  add(box, [h("h1", null, T("Flows & automations")),
    S.server && (v.runs_here ? h("p.muted", null, T("This keeps running while your PC is off.")) : h("div.card", null, h("p", null, T("These run on your PC right now, so they stop when it's off. To run them here, open AI, Always on in the Kestrel app.")), h("div", null, h("button.b", { onclick: () => go(() => api("/run", { on: true })).then(again) }, T("Run them here"))))),
    h("h3", null, T("Flows")), v.flows.length ? v.flows.map((f) => h("div.card", null, h("div.row", null, sw(f.enabled, f.name, (on) => tool("set_flow", { id: Number(f.id), action: on ? "enable" : "disable" })), h("div.grow", null, h("div.side", { dir: "auto" }, f.name || "—"), h("div.small.muted", null, [T(TRIG[f.trigger.on] || "Started by hand"), f.blocks + " " + T("blocks"), f.started + " " + T("started"), f.finished + " " + T("finished")].join(" · ")), f.missing && h("div.small.danger", null, f.missing))),
      f.running.map((c) => h("div.row.small", null, h("span.muted", null, T("Running in")), h("button.grow.cut.side", { onclick: () => openChat(c.jid), dir: "auto" }, c.name), h("button.b", { onclick: () => go(() => api("/flow/stop", { chat: c.jid })).then(again) }, T("Stop")))))) : h("p.muted", null, T("None yet. Flows are built in the Kestrel app, or by an AI agent you connect.")),
    h("h3", null, T("Auto-replies")), v.rules.length ? v.rules.map((r) => row(r.name || "—", r.text, sw(r.enabled, r.name, (on) => api("/rule/" + r.id, { on })))) : h("p.muted", null, T("None yet.")),
    h("h3", null, T("Scheduled messages")), v.scheduled.length ? v.scheduled.map((s) => row(s.text, [h("bdi", null, s.name), " · ", h("bdi", null, full(s.at))], h("button.b", { onclick: () => go(() => tool("cancel_scheduled", { id: Number(s.id) })).then(again) }, T("Cancel")))) : h("p.muted", null, T("Nothing scheduled")),
    h("h3", null, T("Reminders")), v.reminders.length ? v.reminders.map((r) => row(r.text, [h("bdi", null, r.name), " · ", h("bdi", null, full(r.at))], h("button.b", { onclick: () => openChat(r.chat) }, T("Open")), h("button.b" + (r.due ? ".p" : ""), { onclick: () => go(() => tool("finish_reminder", { id: Number(r.id) })).then(again) }, T("Done")))) : h("p.muted", null, T("No reminders"))]);
}

async function agentsPage(box) {
  const [wait, log] = await Promise.all([api("/pending"), api("/log")]);
  const set = (o) => go(async () => { await api("/settings", o); S = await api("/state"); draw(); });
  const mode = (id, t, d) => h("button.mode" + (S.agent_mode === id ? ".on" : ""), { "aria-pressed": String(S.agent_mode === id), onclick: () => set({ agent_mode: id }) }, h("div", null, T(t)), h("div.small.muted", null, T(d)));
  const mcp = location.origin + "/mcp", tok = h("div.mono", null, "••••••••"), hook = h("input.f", { type: "url", placeholder: "https://…", "aria-label": T("Webhooks"), dir: "ltr" });
  const token = async () => (await api("/token")).token;
  add(box, [h("h1", null, T("Agents")), h("h3", null, T("Waiting for your approval")),
    wait.length ? wait.map((p) => h("div.card", null, h("div.small.muted", null, h("bdi", null, p.agent), ` ${T("to")} `, h("bdi", null, p.to_name)), h("div.side", { dir: "auto", style: { whiteSpace: "pre-wrap", overflowWrap: "anywhere" } }, p.text), h("div.row", null, h("button.b.p", { onclick: () => go(() => api("/pending/" + p.id, { approve: true })).then(refreshPage) }, T("Send")), h("button.b", { onclick: () => go(() => api("/pending/" + p.id, { approve: false })).then(refreshPage) }, T("Discard"))))) : h("p.muted", null, T("Nothing is waiting.")),
    h("h3", null, T("What agents may do")), h("div.modes", null, mode("full_control", "Full control", "They read, send and react on their own, within the send limit."), mode("approve", "Approve sends", "Every message they write waits for you."), mode("read_only", "Read only", "They can read and search, nothing else.")),
    h("label.row", null, h("span.grow", null, T("Messages a minute, at most")), h("input.f", { type: "number", min: 1, max: 120, value: S.sends, style: { width: "90px" }, onchange: (e) => set({ sends: +e.target.value || 1 }) })),
    h("h3", null, T("Connect an agent")), h("div.card", null, h("div.mono", null, "MCP  " + mcp), h("div.mono", null, "REST " + location.origin + "/api"), tok, h("p.small.muted", null, T("Anyone with this token can use your WhatsApp. Give it only to agents you trust.")),
      h("div.row.wrap", null, h("button.b", { onclick: () => go(async () => { tok.textContent = await token(); }) }, T("Show token")), h("button.b", { onclick: () => go(async () => copy(`claude mcp add --transport http kestrel ${mcp} --header "Authorization: Bearer ${await token()}"`)) }, T("Copy Claude Code setup")),
        h("button.b.d", { onclick: () => dialog(T("New token"), [h("p", null, T("Every agent you connected stops working until it gets the new one."))], [[T("New token"), async () => { const r = await go(() => api("/token", {})); if (r) tok.textContent = r.token; }, "d"]]) }, T("New token")))),
    h("h3", null, T("Webhooks")), h("p.small.muted", null, T("These addresses get every new message.")), S.webhooks.map((w) => h("div.row", null, h("span.mono.grow", null, w), h("button.b", { onclick: () => set({ webhooks: S.webhooks.filter((x) => x !== w) }) }, T("Remove")))),
    h("form.row", { onsubmit: (e) => { e.preventDefault(); if (hook.value.trim()) set({ webhooks: [...S.webhooks, hook.value.trim()] }); } }, hook, h("button.b", { type: "submit" }, T("Add"))),
    h("h3", null, T("Activity")), log.length ? h("div.card", null, log.slice(0, 80).map((a) => h("div.row.small", null, h("span.muted", { style: { flex: "none" } }, when(a.ts)), h("span.cut", null, h("bdi", null, a.actor === "you" ? T("You") : a.actor.replace(/^agent:/, "")), " · ", h("bdi", null, a.action), a.detail && [" · ", h("bdi", null, a.detail)])))) : h("p.muted", null, T("No activity yet."))]);
}

async function settingsPage(box) {
  const dev = await api("/devices");
  const old = h("input.f", { type: "password", placeholder: T("Current password"), "aria-label": T("Current password"), autocomplete: "current-password", required: true }), neu = h("input.f", { type: "password", placeholder: T("New password (at least 10 characters)"), "aria-label": T("New password"), autocomplete: "new-password", minLength: 10, required: true });
  const key = h("input.f", { type: "password", placeholder: S.ai_key ? "••••••••" : T("Paste a key"), "aria-label": T("Claude key, for AI replies"), autocomplete: "off" });
  const setKey = (k) => go(async () => { await api("/settings", { ai_key: k }); S = await api("/state"); draw(); }, k ? "Saved. It's never shown again." : null);
  const allow = async (on) => {
    if (on && (!("Notification" in window) || (await Notification.requestPermission()) !== "granted")) throw new Err(T("Your browser blocks them. Allow notifications for this site first."));
    localStorage.notify = on ? "1" : "";
  };
  add(box, [h("h1", null, T("Settings")),
    h("label.row", null, h("span.grow", null, T("Language")), h("select.f", { style: { width: "150px" }, onchange: (e) => go(async () => { await api("/settings", { language: e.target.value }); setLang(e.target.value); S.language = lang; draw(); }) }, h("option", { value: "en", selected: lang === "en" }, "English"), h("option", { value: "he", selected: lang === "he" }, "עברית"))),
    h("div.row", null, h("div.grow", null, T("Notifications in this browser"), h("div.small.muted", null, T("They come while this page is open."))), sw(localStorage.notify === "1", T("Notifications in this browser"), allow)),
    S.server && h("div.row", null, h("span.grow", null, T("Time zone")), h("span.muted", null, S.time_zone || T("Not set. Connect the Kestrel app, or set TZ on the server."))),
    h("h3", null, T("Claude key, for AI replies")), h("form.row", { onsubmit: (e) => { e.preventDefault(); if (key.value) setKey(key.value); } }, key, h("button.b", { type: "submit" }, T("Save")), S.ai_key && h("button.b.d", { type: "button", onclick: () => setKey("") }, T("Remove"))),
    h("h3", null, T("Where you're signed in")), h("div.card", null, dev.map((d) => h("div.row", null, h("div.grow", null, d.name, d.me && h("span.muted", null, "  · " + T("this one")), h("div.small.muted", null, full(d.used))), !d.me && h("button.b", { onclick: () => go(() => api("/devices/" + d.id, undefined, { method: "DELETE" })).then(draw) }, T("Sign out"))))),
    h("h3", null, T("Change password")), h("form", { style: { display: "grid", gap: "10px" }, onsubmit: (e) => { e.preventDefault(); go(() => api("/password", { old: old.value, new: neu.value }), "Changed. Every other device was signed out.").then((r) => r && draw()); } }, h("input", { type: "text", name: "username", autocomplete: "username", value: "kestrel", hidden: true }), old, neu, h("div", null, h("button.b", { type: "submit" }, T("Save")))),
    h("div.row.wrap", { style: { marginTop: "16px" } }, h("button.b", { onclick: signOut }, T("Sign out")), h("button.b.d", { onclick: () => dialog(T("Unlink WhatsApp"), [h("p", null, T("Kestrel stops getting messages here until you link it again."))], [[T("Unlink WhatsApp"), () => go(() => api("/unlink", {})), "d"]]) }, T("Unlink WhatsApp"))),
    h("p.small.muted", null, "Kestrel " + S.version)]);
}

boot();
