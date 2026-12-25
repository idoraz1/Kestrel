// Photos, videos and files: looking at them, and getting them ready to send.
"use strict";

// ------------------------------------------------------------------ the viewer

/** `list`: what the arrows go through; by default the photos and videos of this chat. */
function viewer(m, list) {
  document.querySelector(".view")?.remove();
  const all = list || msgs.filter((x) => ["image", "video"].includes(x.kind) && hasMedia(x) && !x.media.gif), video = m.kind === "video", inChat = cur?.jid === m.chat && $msgs?.isConnected;
  const close = () => { box.remove(); removeEventListener("keydown", key, true); };
  const step = (d) => { const n = all[all.findIndex((x) => x.id === m.id) + d]; if (n) { close(); viewer(n, list); } };
  let z = 1, x = 0, y = 0, turn = 0;
  const pic = video ? h("video", { src: mediaUrl(m), controls: true, autoplay: true, playsInline: true, loop: !!m.media?.gif, onerror: () => toast(T("Couldn't load it"), true) }) : h("img", { src: mediaUrl(m), alt: m.text || T("Photo"), draggable: false });
  const put = () => { pic.style.transform = `translate(${x}px,${y}px) rotate(${turn}deg) scale(${z})`; stage.classList.toggle("zoomed", z > 1); };
  const zoom = (to, at) => { const was = z; z = Math.min(8, Math.max(1, to)); if (z === 1) x = y = 0; else if (at) { const r = stage.getBoundingClientRect(), cx = at.clientX - r.left - r.width / 2, cy = at.clientY - r.top - r.height / 2; x = cx - ((cx - x) * z) / was; y = cy - ((cy - y) * z) / was; } put(); };
  const key = (e) => {
    if (menuEl || document.querySelector(".over")) return;
    const f = { Escape: close, ArrowLeft: () => step(rtl() ? 1 : -1), ArrowRight: () => step(rtl() ? -1 : 1), "+": () => zoom(z * 1.3), "=": () => zoom(z * 1.3), "-": () => zoom(z / 1.3), 0: () => zoom(1) }[e.key];
    if (f) { e.preventDefault(); e.stopPropagation(); f(); }
  };
  const fingers = new Map();
  let start = null, moved = 0;
  const stage = h("div.stage", {
    onclick: (e) => { if (e.target === stage && moved < 6) close(); },
    ondblclick: (e) => !video && zoom(z > 1 ? 1 : 2.5, e), onwheel: (e) => { if (video) return; e.preventDefault(); zoom(z * (e.deltaY < 0 ? 1.15 : 1 / 1.15), e); },
    onpointerdown: (e) => { if (video) return; moved = 0; fingers.set(e.pointerId, e); stage.setPointerCapture?.(e.pointerId); const f = [...fingers.values()]; start = { x, y, z, px: e.clientX, py: e.clientY, d: f.length > 1 ? Math.hypot(f[0].clientX - f[1].clientX, f[0].clientY - f[1].clientY) : 0 }; },
    onpointermove: (e) => { if (!fingers.has(e.pointerId)) return; fingers.set(e.pointerId, e); const f = [...fingers.values()]; if (f.length > 1 && start.d) { z = Math.min(8, Math.max(1, (start.z * Math.hypot(f[0].clientX - f[1].clientX, f[0].clientY - f[1].clientY)) / start.d)); return put(); } const dx = e.clientX - start.px, dy = e.clientY - start.py; moved = Math.max(moved, Math.hypot(dx, dy)); if (z > 1) { x = start.x + dx; y = start.y + dy; put(); } },
    onpointerup: (e) => { if (fingers.size === 1 && z === 1 && e.pointerType === "touch") { const dx = e.clientX - start.px, dy = e.clientY - start.py; if (Math.abs(dx) > 70 && Math.abs(dy) < 60) step((dx < 0) !== rtl() ? 1 : -1); else if (dy > 110) close(); } fingers.delete(e.pointerId); }, onpointercancel: (e) => fingers.delete(e.pointerId),
  }, pic);
  const i = all.findIndex((x) => x.id === m.id), arrow = (d, n) => i + d >= 0 && i + d < all.length && h("button.ib.arr." + n, { type: "button", "aria-label": T(d > 0 ? "Next" : "Back"), onclick: () => step(d) }, icon(d > 0 ? "next" : "back"));
  const box = h("div.view", { role: "dialog", "aria-modal": "true" },
    h("div.head", null, avatar(m.me ? { jid: "me", name: S.name } : m.who || cur || {}, true), h("div.grow", null, h("div.cut", { dir: "auto" }, m.me ? T("You") : m.who?.name || cur?.name), h("div.small", null, whenLong(m.ts))),
      !video && h("span.wide", null, ib("minus", T("Zoom out"), () => zoom(z / 1.4)), ib("zoom", T("Zoom in"), () => zoom(z * 1.4)), ib("rotate", T("Rotate"), () => { turn -= 90; put(); })),
      ib("forward", T("Forward"), () => { close(); forward([m]); }), ib("save", T("Download"), () => saveFile(mediaUrl(m, "?save=true"))),
      ib("more", T("More"), (e) => menu(e, [inChat && !isChannel(m.chat) && ["reply", T("Reply"), () => { close(); setReply(m); }], !isChannel(m.chat) && ["smile", T("React"), () => anyEmoji(T("React"), (x) => react(m, x))], !isChannel(m.chat) && ["star", T(m.starred ? "Unstar" : "Star"), () => star([m], !m.starred).then(() => (m.starred = !m.starred))],
        !video && ["image", T("Copy image"), () => copyImage(m)], !video && ["edit", T("Edit and send"), () => go(async () => { const b = await (await fetch(mediaUrl(m))).blob(); close(); if (!inChat) openChat(m.chat); setTimeout(() => sendFiles([new File([b], "photo.jpg", { type: b.type })]), 60); })], !inChat || list ? ["chat", T("Go to message"), () => { close(); closeInfo(); openChat(m.chat, m.id); }] : null, (!isChannel(m.chat) || cur?.admin) && ["bin", T("Delete"), () => { close(); askDeleteMsgs([m]); }, true]])), ib("x", T("Close"), close)),
    stage, arrow(-1, "prev"), arrow(1, "nxt"), m.text && h("div.cap", null, rich(m.text, m.tags)),
    all.length > 1 && !narrow.matches && h("div.strip", null, all.slice(Math.max(0, i - 12), i + 13).map((x) => h("button" + (x.id === m.id ? ".on" : ""), { type: "button", "aria-label": T(x.kind === "video" ? "Video" : "Photo"), onclick: () => { close(); viewer(x, list); }, style: { backgroundImage: x.media.thumb ? `url(data:image/jpeg;base64,${x.media.thumb})` : "" } }))));
  document.body.append(box); addEventListener("keydown", key, true); box.querySelector(".head .ib").focus({ preventScroll: true });
  box.querySelector(".strip .on")?.scrollIntoView({ inline: "center", block: "nearest" });
}
/** A profile photo, large. */
function showPhoto(p) {
  const box = h("div.view", { role: "dialog", "aria-modal": "true", onclick: () => end() }, h("div.head", null, h("div.grow.cut", { dir: "auto" }, p.name), ib("x", T("Close"), () => end())), h("div.stage", null, h("img", { src: photoUrl(p.jid), alt: T("Profile photo"), onerror: () => { end(); toast(T("No photo")); } })));
  const end = () => { box.remove(); removeEventListener("keydown", key, true); }, key = (e) => { if (e.key === "Escape") { e.stopPropagation(); end(); } };
  document.body.append(box); addEventListener("keydown", key, true);
}

// ------------------------------------------------------------------ editing a photo

/** What was done to a photo, one step after another, so each can be undone. */
class Photo {
  constructor(file, bitmap) { this.file = file; this.ops = []; const k = Math.min(1, 4096 / Math.max(bitmap.width, bitmap.height)); this.base = h("canvas", { width: Math.round(bitmap.width * k), height: Math.round(bitmap.height * k) }); this.base.getContext("2d").drawImage(bitmap, 0, 0, this.base.width, this.base.height); }
  draw() {
    let c = h("canvas", { width: this.base.width, height: this.base.height });
    c.getContext("2d").drawImage(this.base, 0, 0);
    for (const o of this.ops) {
      const g = c.getContext("2d");
      if (o.t === "turn") { const n = h("canvas", { width: c.height, height: c.width }), q = n.getContext("2d"); q.translate(0, n.height); q.rotate(-Math.PI / 2); q.drawImage(c, 0, 0); c = n; }
      else if (o.t === "crop") { const n = h("canvas", { width: Math.max(1, Math.round(o.w * c.width)), height: Math.max(1, Math.round(o.h * c.height)) }); n.getContext("2d").drawImage(c, -Math.round(o.x * c.width), -Math.round(o.y * c.height)); c = n; }
      else if (o.t === "line") { g.strokeStyle = o.color; g.lineWidth = o.width * Math.max(c.width, c.height); g.lineCap = g.lineJoin = "round"; g.beginPath(); o.pts.forEach(([x, y], i) => (i ? g.lineTo(x * c.width, y * c.height) : g.moveTo(x * c.width, y * c.height))); if (o.pts.length === 1) g.lineTo(o.pts[0][0] * c.width + 0.1, o.pts[0][1] * c.height); g.stroke(); }
      else if (o.t === "text") {
        const px = o.size * Math.max(c.width, c.height);
        g.font = `600 ${px}px "Segoe UI", system-ui, sans-serif`; g.textAlign = "center"; g.textBaseline = "middle"; g.lineWidth = px / 9; g.lineJoin = "round"; g.strokeStyle = o.color === "#ffffff" ? "#0008" : "#fff9"; g.fillStyle = o.color;
        o.text.split("\n").forEach((l, i) => { const y = o.y * c.height + i * px * 1.2; g.strokeText(l, o.x * c.width, y); g.fillText(l, o.x * c.width, y); });
      }
    }
    return c;
  }
  blob(type = "image/jpeg") { if (!this.ops.length && this.file && type === "image/jpeg") return Promise.resolve(this.file); return new Promise((r) => this.draw().toBlob(r, type, 0.93)); }
}
const readPhoto = async (file) => new Photo(file, await createImageBitmap(file, { imageOrientation: "from-image" }));

/** A frame to drag over `canvas`. Gives {x,y,w,h} as parts of it. */
function cropper(canvas, square) {
  const a = canvas.width / canvas.height, r = square ? (a > 1 ? { x: (1 - 1 / a) / 2, y: 0, w: 1 / a, h: 1 } : { x: 0, y: (1 - a) / 2, w: 1, h: a }) : { x: 0.06, y: 0.06, w: 0.88, h: 0.88 };
  const el = h("div.crop"), put = () => { for (const [k, v] of [["left", r.x], ["top", r.y], ["width", r.w], ["height", r.h]]) el.style[k] = v * 100 + "%"; };
  const drag = (e, corner) => {
    e.preventDefault(); e.stopPropagation();
    const s = { ...r }, b = canvas.getBoundingClientRect(), px = e.clientX, py = e.clientY, t = e.currentTarget;
    t.setPointerCapture(e.pointerId);
    const move = (m) => {
      let dx = (m.clientX - px) / b.width, dy = (m.clientY - py) / b.height;
      if (!corner) { r.x = Math.min(1 - r.w, Math.max(0, s.x + dx)); r.y = Math.min(1 - r.h, Math.max(0, s.y + dy)); return put(); }
      const L = corner.includes("l"), U = corner.includes("t");
      let w = Math.max(0.06, Math.min(L ? s.x + s.w : 1 - s.x, s.w + (L ? -dx : dx))), hh = Math.max(0.06, Math.min(U ? s.y + s.h : 1 - s.y, s.h + (U ? -dy : dy)));
      if (square) { const side = Math.min(w * a, hh); w = side / a; hh = side; }
      r.x = L ? s.x + s.w - w : s.x; r.y = U ? s.y + s.h - hh : s.y; r.w = w; r.h = hh; put();
    };
    t.addEventListener("pointermove", move); t.addEventListener("pointerup", () => t.removeEventListener("pointermove", move), { once: true });
  };
  el.addEventListener("pointerdown", (e) => drag(e));
  for (const c of ["tl", "tr", "bl", "br"]) el.append(h("i." + c, { onpointerdown: (e) => drag(e, c) }));
  put();
  return { el, get: () => ({ t: "crop", ...r }) };
}
/** Choose the part of a photo to use: a square for profile photos. `done(blob)`. */
async function cropPhoto(file, done, o = {}) {
  const p = await go(() => readPhoto(file));
  if (!p) return;
  const box = h("div.cropbox");
  let c, cut;
  const show = () => { c = p.draw(); cut = cropper(c, !o.free); fresh(box, h("div.onpic", null, c, cut.el)); };
  show();
  dialog(o.title || T("Use this photo?"), [box, h("div", null, h("button.b", { type: "button", onclick: () => { p.ops.push({ t: "turn" }); show(); } }, icon("rotate", true), " ", T("Rotate")))], [[o.button || T("Use photo"), async () => { p.ops.push(cut.get()); done(await p.blob(o.type || "image/jpeg")); }]]);
}

// ------------------------------------------------------------------ the send screen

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
const PENS = ["#ffffff", "#111b21", "#e54242", "#ffb300", "#25d366", "#0a84ff", "#af52de"];

/** o.status: for your status instead of the open chat. */
async function sendFiles(files, o = {}) {
  if (!files.length || (!cur && !o.status)) return;
  if (o.status) files = files.filter((f) => /^(image|video)\//.test(f.type));
  if (!files.length) return toast(T("only photos and videos can be posted to status"), true);
  if (files.some((f) => f.size > 64 * 1048576)) return toast(T("That file is too big (up to 64 MB)"), true);
  const jid = cur?.jid, r = o.status ? null : reply, urls = [];
  const take = async (f) => { const it = { file: f, kind: f.type.startsWith("image/") && f.type !== "image/svg+xml" ? "image" : f.type.startsWith("video/") ? "video" : "file", caption: "" }; if (it.kind === "image") { try { it.photo = await readPhoto(f); } catch { it.kind = "file"; } } if (it.kind !== "file") urls.push((it.url = URL.createObjectURL(f))); return it; };
  const items = await Promise.all(files.map(take));
  let at = 0, mode = "", pen = PENS[2], width = 0.006, hd = !!S.options.hd_photos, cut = null, canvas = null;
  if (!o.status && $text && !editing) items[0].caption = $text.value;
  const cap = h("textarea", { rows: 1, dir: "auto", placeholder: T("Add a caption"), "aria-label": T("Add a caption"), oninput: () => { items[at].caption = cap.value; cap.style.height = "40px"; cap.style.height = Math.min(120, cap.scrollHeight) + "px"; }, onkeydown: (e) => { if (e.key === "Enter" && !e.shiftKey && !touch && !e.isComposing) { e.preventDefault(); done(); } } });
  const stage = h("div.stage"), tools = h("div.row.tools"), strip = h("div.strip"), sendB = h("button.ib.on.big", { type: "button", "aria-label": T("Send"), title: T("Send"), onclick: () => done() }, icon("send"));
  const end = () => { box.remove(); urls.forEach((u) => URL.revokeObjectURL(u)); removeEventListener("keydown", key, true); };
  const quit = () => (items.some((i) => i.photo?.ops.length) ? sure(T("Discard what you drew?"), "", T("Discard"), end) : end());
  const key = (e) => { if (document.querySelector(".over") || menuEl) return; if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); mode ? ((mode = ""), show()) : quit(); } else if ((e.ctrlKey || e.metaKey) && e.code === "KeyZ" && e.target !== cap) { e.preventDefault(); undo(); } };
  const undo = () => { items[at].photo?.ops.pop(); show(); };
  const spotOn = (e) => { const b = canvas.getBoundingClientRect(); return [(e.clientX - b.left) / b.width, (e.clientY - b.top) / b.height]; };

  const show = () => {
    const it = items[at], p = it.photo;
    cap.value = it.caption; cut = null; sendB.disabled = false;
    if (it.kind === "image") {
      canvas = p.draw();
      const pic = h("div.onpic" + (mode ? "." + mode : ""), null, canvas);
      if (mode === "cut") { cut = cropper(canvas); pic.append(cut.el); }
      if (mode === "pen") canvas.addEventListener("pointerdown", (e) => {
        e.preventDefault(); canvas.setPointerCapture(e.pointerId);
        const line = { t: "line", color: pen, width, pts: [spotOn(e)] }, g = canvas.getContext("2d"), w = canvas.width, hh = canvas.height;
        p.ops.push(line); g.strokeStyle = pen; g.lineWidth = width * Math.max(w, hh); g.lineCap = g.lineJoin = "round";
        const move = (m) => { const a = line.pts[line.pts.length - 1], b = spotOn(m); line.pts.push(b); g.beginPath(); g.moveTo(a[0] * w, a[1] * hh); g.lineTo(b[0] * w, b[1] * hh); g.stroke(); };
        canvas.addEventListener("pointermove", move); canvas.addEventListener("pointerup", () => { canvas.removeEventListener("pointermove", move); show(); }, { once: true });
      });
      if (mode === "words") canvas.addEventListener("pointerdown", (e) => {
        e.preventDefault();
        const [x, y] = spotOn(e), old = [...p.ops].reverse().find((o) => o.t === "text" && Math.abs(o.x - x) < 0.05 + (o.text.length * o.size) / 4 && Math.abs(o.y - y) < o.size * 1.5);
        if (old) { canvas.setPointerCapture(e.pointerId); const move = (m) => { [old.x, old.y] = spotOn(m); const n = p.draw(); canvas.getContext("2d").drawImage(n, 0, 0); }; canvas.addEventListener("pointermove", move); canvas.addEventListener("pointerup", () => { canvas.removeEventListener("pointermove", move); show(); }, { once: true }); return; }
        askText(T("Add text"), { lines: 2, max: 300, button: T("Add") }, (text) => { p.ops.push({ t: "text", text, x, y, size: 0.05, color: pen }); show(); });
      });
      fresh(stage, pic, mode === "words" && !p.ops.some((o) => o.t === "text") && h("div.tip", null, T("Click on the photo to add text")));
    } else if (it.kind === "video") fresh(stage, h("video", { src: it.url, controls: true, playsInline: true }));
    else fresh(stage, h("div.doc", null, icon("file"), h("div.cut", { dir: "auto" }, it.file.name), h("div.small.muted", null, size(it.file.size)), h("div.small.muted", null, T("No preview available"))));
    const set = (m) => () => { mode = mode === m ? "" : m; show(); };
    fresh(tools, it.kind === "image" && (mode === "cut" ? [btn(T("Cancel"), set("cut")), btn(T("Done"), () => { p.ops.push(cut.get()); mode = ""; show(); }, "p")] : [ib("crop", T("Crop and rotate"), set("cut")), ib("rotate", T("Rotate"), () => { p.ops.push({ t: "turn" }); show(); }), ib("edit", T("Draw"), set("pen"), mode === "pen"), ib("text", T("Add text"), set("words"), mode === "words"),
      mode && PENS.map((c) => h("button.pen" + (c === pen ? ".on" : ""), { type: "button", "aria-label": c, style: { background: c }, onclick: () => { pen = c; show(); } })), mode === "pen" && h("input", { type: "range", min: 2, max: 24, value: width * 1000, "aria-label": T("Width"), onchange: (e) => { width = e.target.value / 1000; } }),
      p.ops.length > 0 && ib("undo", T("Undo"), undo), h("button.b.hd" + (hd ? ".p" : ""), { type: "button", "aria-pressed": String(hd), title: T(hd ? "HD quality: sharper photos, larger files" : "Standard quality: faster to send"), onclick: () => { hd = !hd; show(); } }, "HD")]));
    fresh(strip, items.map((x, i) => h("button" + (i === at ? ".on" : ""), { type: "button", "aria-label": x.file.name, title: x.file.name, onclick: () => { at = i; mode = ""; show(); }, style: { backgroundImage: x.kind === "image" ? `url(${x.url})` : "" } }, x.kind !== "image" && icon(x.kind === "video" ? "play" : "file"), items.length > 1 && i === at && h("span.del", { title: T("Remove"), onclick: (e) => { e.stopPropagation(); items.splice(i, 1); at = Math.max(0, at - 1); mode = ""; show(); } }, icon("x", true)))),
      h("button.addb", { type: "button", title: T("Add file"), "aria-label": T("Add file"), onclick: () => pickFiles({ many: true, accept: o.status ? "image/*,video/*" : "" }, async (f) => { items.push(...(await Promise.all(f.map(take)))); at = items.length - 1; show(); }) }, icon("plus")));
  };

  let sending = false;
  const done = async () => {
    if (sending) return;
    sending = true; sendB.disabled = true;
    if (mode === "cut") items[at].photo.ops.push(cut.get());
    const bar = h("div.sendbar", null, h("i")); box.append(bar);
    let n = 0;
    for (const it of [...items]) {
      const v = it.kind === "video" ? await videoFacts(it.file) : {}, b = it.kind === "image" ? await it.photo.blob() : it.file, name = it.kind === "image" && it.photo.ops.length ? it.file.name.replace(/\.\w+$/, "") + ".jpg" : it.file.name;
      const ok = await go(() => upload(jid || "status", { name, hd, caption: it.caption.trim(), reply_to: !n && r && r.chat === jid ? r.id : "", ...(o.status && { as: "status" }), ...(v.q || {}) }, b, v.thumb ? { "X-Thumb": v.thumb } : {}));
      if (!ok) { bar.remove(); sending = false; at = 0; mode = ""; return show(); } // what's left can be tried again
      items.shift(); n++;
      bar.firstChild.style.width = (100 * n) / (n + items.length) + "%";
    }
    end();
    if (o.status) toast(T("Posted")); else if (cur?.jid === jid && $text) { $text.value = drafts[jid] = ""; reply = null; drawRe(); grow(); unreadAt = null; }
    reload();
  };
  const box = h("div.show", { role: "dialog", "aria-modal": "true", "aria-label": T("Send") }, h("div.head", null, ib("x", T("Close"), quit), h("div.grow.cut", { dir: "auto" }, o.status ? T("My status") : `${T("to:")} ${cur.name}`)), tools, stage, h("div.capline", null, cap, ib("smile", T("Emoji"), () => anyEmoji(T("Emoji"), (e) => { cap.setRangeText(e, cap.selectionStart, cap.selectionEnd, "end"); items[at].caption = cap.value; cap.focus(); }))), h("div.row.under", null, strip, sendB));
  document.body.append(box); addEventListener("keydown", key, true); show(); if (!touch) cap.focus();
}

// ------------------------------------------------------------------ the camera

/** Opens only when you ask for it, and closes with the window. */
async function camera(done) {
  let stream, face = "user";
  const v = h("video", { autoplay: true, playsInline: true, muted: true }), shot = h("div.cam", null, v);
  const stop = () => stream?.getTracks().forEach((t) => t.stop());
  const open = async () => { stop(); try { stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: face, width: { ideal: 1920 }, height: { ideal: 1080 } } }); v.srcObject = stream; v.classList.toggle("mirror", face === "user"); return true; } catch { toast(T("The camera isn't available"), true); return false; } };
  if (!(await open())) return;
  const grab = () => new Promise((r) => { const c = h("canvas", { width: v.videoWidth, height: v.videoHeight }), g = c.getContext("2d"); if (face === "user") { g.translate(c.width, 0); g.scale(-1, 1); } g.drawImage(v, 0, 0); c.toBlob((b) => r(new File([b], "photo.jpg", { type: "image/jpeg" })), "image/jpeg", 0.93); });
  dialog(T("Take photo"), [shot, touch && btn(T("Other camera"), () => { face = face === "user" ? "environment" : "user"; open(); })], [[T("Take photo"), async () => { const f = await grab(); setTimeout(() => done(f)); }]], { onclose: stop, wide: true });
}
