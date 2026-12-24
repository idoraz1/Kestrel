//! Local message store: SQLite (WAL) + FTS5 full-text search.
//!
//! Everything the UI and the agent API read comes from here, so reads never
//! touch the network and stay sub-millisecond even with large histories.

use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Chat {
    pub jid: String,
    pub name: String,
    pub is_group: bool,
    pub last_ts: i64,
    pub last_preview: String,
    pub unread: i64,
    pub archived: bool,
    pub pinned: bool,
    /// Unix seconds the chat is muted until; -1 = forever, 0 = not muted.
    pub muted_until: i64,
    pub favorite: bool,
    pub locked: bool,
    pub blocked: bool,
    /// Disappearing-message timer in seconds (0 = off).
    pub ephemeral: i64,
    /// Id of the message pinned at the top of the chat.
    pub pinned_msg: String,
    /// Status of our own last message (see `Message::status`), 0 if theirs.
    pub last_status: i64,
}

impl Chat {
    pub fn is_muted(&self) -> bool {
        self.muted_until == -1 || self.muted_until > chrono::Utc::now().timestamp()
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Message {
    pub chat_jid: String,
    pub id: String,
    pub sender: String,
    pub sender_name: String,
    pub from_me: bool,
    pub ts: i64,
    pub kind: String,
    pub text: String,
    /// The original WhatsApp message (protobuf), needed for media, forwarding and replies.
    #[serde(skip)]
    pub raw: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quoted_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quoted_text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quoted_sender: String,
    pub forwarded: bool,
    pub edited: bool,
    pub deleted: bool,
    pub starred: bool,
    /// Reactions as "emoji emoji …" (one per person).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reactions: String,
    /// Local file once the media has been downloaded.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub media_path: String,
    /// Own messages: 0 pending, 1 sent, 2 delivered, 3 read, 4 played.
    pub status: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Receipt {
    pub who: String,
    pub name: String,
    pub status: i64,
    pub ts: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Call {
    pub id: String,
    pub jid: String,
    pub name: String,
    pub ts: i64,
    pub missed: bool,
    pub video: bool,
    pub from_me: bool,
    /// How long it lasted, in seconds (0 if never answered or unknown).
    pub secs: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Contact {
    pub jid: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditEntry {
    pub ts: i64,
    pub actor: String,
    pub action: String,
    pub detail: String,
}

/// A message about to be written. Borrowed so batch inserts don't clone.
#[derive(Default)]
pub struct NewMessage<'a> {
    pub chat_jid: &'a str,
    pub id: &'a str,
    pub sender: &'a str,
    pub sender_name: &'a str,
    pub from_me: bool,
    pub ts: i64,
    pub kind: &'a str,
    pub text: &'a str,
    pub raw: &'a [u8],
    pub quoted_id: &'a str,
    pub quoted_text: &'a str,
    pub quoted_sender: &'a str,
    pub forwarded: bool,
    /// What the phone knows about its ticks (see `Message::status`), 0 if it didn't say.
    pub status: i64,
}

pub struct Store {
    conn: Mutex<Connection>,
    /// Goes up whenever someone's name may have changed (`Core::person` keeps names).
    names: std::sync::atomic::AtomicU64,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA temp_store = MEMORY;

CREATE TABLE IF NOT EXISTS chats (
    jid          TEXT PRIMARY KEY,
    name         TEXT NOT NULL DEFAULT '',
    last_ts      INTEGER NOT NULL DEFAULT 0,
    last_preview TEXT NOT NULL DEFAULT '',
    unread       INTEGER NOT NULL DEFAULT 0,
    archived     INTEGER NOT NULL DEFAULT 0,
    pinned       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS chats_by_ts ON chats(last_ts DESC);

CREATE TABLE IF NOT EXISTS messages (
    rowid       INTEGER PRIMARY KEY,
    chat_jid    TEXT NOT NULL,
    id          TEXT NOT NULL,
    sender      TEXT NOT NULL DEFAULT '',
    sender_name TEXT NOT NULL DEFAULT '',
    from_me     INTEGER NOT NULL DEFAULT 0,
    ts          INTEGER NOT NULL DEFAULT 0,
    kind        TEXT NOT NULL DEFAULT 'text',
    text        TEXT NOT NULL DEFAULT '',
    UNIQUE(chat_jid, id)
);
CREATE INDEX IF NOT EXISTS messages_by_chat_ts ON messages(chat_jid, ts DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    text, content='messages', content_rowid='rowid', tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, text) VALUES('delete', old.rowid, old.text);
END;
CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF text ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, text) VALUES('delete', old.rowid, old.text);
    INSERT INTO messages_fts(rowid, text) VALUES (new.rowid, new.text);
END;

CREATE TABLE IF NOT EXISTS contacts (
    jid       TEXT PRIMARY KEY,
    name      TEXT NOT NULL DEFAULT '',
    push_name TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS lid_map (
    lid TEXT PRIMARY KEY,
    pn  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS reactions (
    chat_jid TEXT NOT NULL,
    msg_id   TEXT NOT NULL,
    sender   TEXT NOT NULL,
    emoji    TEXT NOT NULL,
    PRIMARY KEY (chat_jid, msg_id, sender)
);

CREATE TABLE IF NOT EXISTS receipts (
    chat_jid TEXT NOT NULL,
    msg_id   TEXT NOT NULL,
    who      TEXT NOT NULL,
    status   INTEGER NOT NULL,
    ts       INTEGER NOT NULL,
    PRIMARY KEY (chat_jid, msg_id, who)
);

-- the chats in WhatsApp's own Favorites, in its order; `id` exactly as WhatsApp wrote it
CREATE TABLE IF NOT EXISTS favorites (
    pos INTEGER PRIMARY KEY,
    id  TEXT NOT NULL,
    jid TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS poll_votes (
    chat_jid TEXT NOT NULL,
    poll_id  TEXT NOT NULL,
    voter    TEXT NOT NULL,
    options  TEXT NOT NULL,
    PRIMARY KEY (chat_jid, poll_id, voter)
);

CREATE TABLE IF NOT EXISTS calls (
    id      TEXT PRIMARY KEY,
    jid     TEXT NOT NULL,
    ts      INTEGER NOT NULL,
    missed  INTEGER NOT NULL DEFAULT 0,
    video   INTEGER NOT NULL DEFAULT 0,
    from_me INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS abouts (
    jid   TEXT PRIMARY KEY,
    about TEXT NOT NULL,
    ts    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS status_views (
    id TEXT PRIMARY KEY,
    ts INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS member_labels (
    chat_jid TEXT NOT NULL,
    jid      TEXT NOT NULL,
    label    TEXT NOT NULL,
    PRIMARY KEY (chat_jid, jid)
);

CREATE TABLE IF NOT EXISTS audit (
    rowid  INTEGER PRIMARY KEY,
    ts     INTEGER NOT NULL,
    actor  TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL
);
"#;

/// A chat's display name. For people: saved contact name first (the name history
/// sync puts on a chat is often just their number, so a numeric chat name is
/// skipped), then push name, the name they last used in the chat, then +phone.
/// Groups use their subject. Unresolved hidden IDs (LIDs) never show as a raw number.
const CHAT_NAME_SQL: &str = "COALESCE(CASE WHEN c.jid NOT LIKE '%@g.us' THEN NULLIF(ct.name,'') END, \
     CASE WHEN c.jid LIKE '%@g.us' OR NOT (length(replace(replace(replace(replace(replace(c.name,'+',''),' ',''),'-',''),'(',''),')','')) >= 5 \
          AND replace(replace(replace(replace(replace(c.name,'+',''),' ',''),'-',''),'(',''),')','') NOT GLOB '*[^0-9]*') THEN NULLIF(c.name,'') END, \
     NULLIF(ct.name,''), NULLIF(ct.push_name,''), \
     CASE WHEN c.jid NOT LIKE '%@g.us' THEN (SELECT m.sender_name FROM messages m WHERE m.chat_jid = c.jid \
       AND m.from_me = 0 AND m.sender_name <> '' ORDER BY m.ts DESC LIMIT 1) END, \
     CASE WHEN c.jid LIKE '%@s.whatsapp.net' THEN '+' || substr(c.jid, 1, instr(c.jid, '@') - 1) \
          WHEN c.jid LIKE '%@g.us' THEN 'Group' ELSE 'Unknown contact' END)";

/// Columns added after the first release; created on open when missing.
const MIGRATIONS: &[&str] = &[
    "ALTER TABLE messages ADD COLUMN raw BLOB",
    "ALTER TABLE messages ADD COLUMN quoted_id TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN quoted_text TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN quoted_sender TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN starred INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN media_path TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE chats ADD COLUMN muted_until INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE messages ADD COLUMN status INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE chats ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE chats ADD COLUMN locked INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE chats ADD COLUMN blocked INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE chats ADD COLUMN ephemeral INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE chats ADD COLUMN pinned_msg TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE chats ADD COLUMN status_muted INTEGER NOT NULL DEFAULT 0",
    "ALTER TABLE chats ADD COLUMN reacted TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE calls ADD COLUMN secs INTEGER NOT NULL DEFAULT 0",
    // a group: how many are in it, me included (0 = not known yet)
    "ALTER TABLE chats ADD COLUMN members INTEGER NOT NULL DEFAULT 0",
    // the ticks here are a guess: ask the phone when the chat is opened
    "ALTER TABLE chats ADD COLUMN recheck INTEGER NOT NULL DEFAULT 0",
    // my message in a group: how many others were in it when it was sent
    "ALTER TABLE messages ADD COLUMN audience INTEGER NOT NULL DEFAULT 0",
    "CREATE INDEX IF NOT EXISTS messages_by_id ON messages(id)",
    "CREATE INDEX IF NOT EXISTS receipts_by_who ON receipts(who)",
    // learning who a hidden id is renames their messages: without this, every person met scans them all
    "CREATE INDEX IF NOT EXISTS messages_by_sender ON messages(sender)",
];

/// Stands for "read on another device of mine" among the receipts, for a message that isn't here yet.
const MYSELF: &str = "self";

/// What the receipts of one of my messages add up to: in a group everyone has to have got
/// (or read) it, like WhatsApp's ticks. 0 = nothing yet, or the group's size isn't known.
fn ticks(c: &Connection, chat: &str, id: &str) -> rusqlite::Result<i64> {
    let mut st = c.prepare_cached(
        "SELECT COALESCE(MAX(status),0), COALESCE(SUM(status>=2),0), COALESCE(SUM(status>=3),0), COALESCE(SUM(status>=4),0)
         FROM receipts WHERE chat_jid=?1 AND msg_id=?2 AND who<>'self'",
    )?;
    let (top, got, read, played): (i64, i64, i64, i64) = st.query_row(params![chat, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    if !chat.ends_with("@g.us") {
        return Ok(top);
    }
    let need: i64 = c
        .prepare_cached(
            "SELECT CASE WHEN m.audience > 0 THEN m.audience ELSE COALESCE((SELECT members FROM chats WHERE jid=m.chat_jid),0) - 1 END
             FROM messages m WHERE m.chat_jid=?1 AND m.id=?2",
        )?
        .query_row(params![chat, id], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    Ok(match need {
        n if n <= 0 => 0,
        n if played >= n => 4,
        n if read >= n => 3,
        n if got >= n => 2,
        _ => 0,
    })
}

fn add_receipt_in(c: &Connection, chat: &str, id: &str, who: &str, status: i64, ts: i64) -> rusqlite::Result<()> {
    c.prepare_cached(
        "INSERT INTO receipts(chat_jid,msg_id,who,status,ts) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(chat_jid,msg_id,who) DO UPDATE SET status=MAX(receipts.status, excluded.status),
           ts = CASE WHEN excluded.status > receipts.status THEN excluded.ts ELSE receipts.ts END",
    )?
    .execute(params![chat, id, who, status, ts])?;
    Ok(())
}

/// The person a name or number in an old group line stands for, if there's only one it can be.
fn who_is(c: &Connection, said: &str) -> Option<String> {
    let digits: String = said.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= 7 && said.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')')) {
        let hidden = format!("{digits}@lid");
        let phone = c.query_row("SELECT pn FROM lid_map WHERE lid=?1", [&hidden], |r| r.get(0)).optional().ok().flatten();
        // no phone number is longer than this
        return phone.or(Some(if digits.len() > 13 { hidden } else { format!("{digits}@s.whatsapp.net") }));
    }
    for column in ["name", "push_name"] {
        let mut st = c.prepare_cached(&format!("SELECT jid FROM contacts WHERE {column}=?1 LIMIT 2")).ok()?;
        let found: Vec<String> = st.query_map([said], |r| r.get(0)).ok()?.flatten().collect();
        if let [one] = found.as_slice() {
            return Some(one.clone());
        }
    }
    None
}

/// Everything up to `ts` has been read: only what came later still counts as unread.
fn read_until_in(c: &Connection, chat: &str, ts: i64) -> rusqlite::Result<usize> {
    c.prepare_cached(
        "UPDATE chats SET unread = MIN(MAX(unread,0), (SELECT COUNT(*) FROM messages m WHERE m.chat_jid=?1 AND m.from_me=0 AND m.kind<>'system' AND m.ts>?2))
         WHERE jid=?1 AND unread<>0",
    )?
    .execute(params![chat, ts])
}

/// Chat columns after the display name, shared by every chat query.
const CHAT_COLS: &str = "c.last_ts, c.last_preview, c.unread, c.archived, c.pinned, c.muted_until, \
     c.favorite, c.locked, c.blocked, c.ephemeral, c.pinned_msg, \
     COALESCE((SELECT CASE WHEN m.from_me THEN m.status ELSE 0 END FROM messages m WHERE m.chat_jid = c.jid \
               ORDER BY m.ts DESC, m.rowid DESC LIMIT 1), 0)";

fn row_to_chat(r: &rusqlite::Row<'_>) -> rusqlite::Result<Chat> {
    let jid: String = r.get(0)?;
    Ok(Chat {
        is_group: jid.ends_with("@g.us"),
        jid,
        name: r.get(1)?,
        last_ts: r.get(2)?,
        last_preview: r.get(3)?,
        unread: r.get(4)?,
        archived: r.get(5)?,
        pinned: r.get(6)?,
        muted_until: r.get(7)?,
        favorite: r.get(8)?,
        locked: r.get(9)?,
        blocked: r.get(10)?,
        ephemeral: r.get(11)?,
        pinned_msg: r.get(12)?,
        last_status: r.get(13)?,
    })
}

/// Message columns, with the sender's saved contact name preferred over their push name.
const MSG_COLS: &str = "m.chat_jid, m.id, m.sender, \
     COALESCE(NULLIF(ct.name,''), NULLIF(m.sender_name,''), NULLIF(ct.push_name,''), '') , \
     m.from_me, m.ts, m.kind, m.text, m.raw, m.quoted_id, m.quoted_text, \
     COALESCE((SELECT CASE WHEN q.from_me THEN 'You' ELSE NULLIF(q.sender_name,'') END FROM messages q \
                WHERE q.chat_jid = m.chat_jid AND q.id = m.quoted_id AND m.quoted_id <> ''), \
              NULLIF(qc.name,''), NULLIF(qc.push_name,''), ''), m.forwarded, m.edited, m.deleted, m.starred, \
     COALESCE((SELECT group_concat(r.emoji, ' ') FROM reactions r WHERE r.chat_jid = m.chat_jid AND r.msg_id = m.id), ''), \
     m.media_path, m.quoted_sender, m.status";
const MSG_JOINS: &str = "LEFT JOIN contacts ct ON ct.jid = m.sender LEFT JOIN contacts qc ON qc.jid = m.quoted_sender";

fn msg_select() -> String {
    format!("SELECT {MSG_COLS} FROM messages m {MSG_JOINS}")
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        for m in MIGRATIONS {
            // "duplicate column" once applied: fine.
            let _ = conn.execute(m, []);
        }
        let store = Self { conn: Mutex::new(conn), names: Default::default() };
        store.fix_old_ticks()?;
        store.fix_old_names()?;
        Ok(store)
    }

    /// Once: the names people sent with their messages become their contact's name when it has
    /// none, and group lines ("972… left"), which had names and bare numbers written into them,
    /// say who it was instead.
    fn fix_old_names(&self) -> Result<()> {
        self.with(|conn| {
            if conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? >= 2 {
                return Ok(());
            }
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO contacts(jid,push_name)
                   SELECT sender, sender_name FROM (
                     SELECT sender, sender_name, MAX(ts) FROM messages
                     WHERE from_me=0 AND kind<>'system' AND (sender LIKE '%@s.whatsapp.net' OR sender LIKE '%@lid')
                       AND sender_name GLOB '*[^0-9+ ()-]*' GROUP BY sender) WHERE true
                 ON CONFLICT(jid) DO UPDATE SET push_name=excluded.push_name WHERE contacts.push_name=''",
                [],
            )?;
            let lines: Vec<(i64, String, String)> =
                tx.prepare("SELECT rowid, chat_jid, text FROM messages WHERE kind='system'")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
            for (row, chat, old) in lines {
                let Some(new) = crate::notice::upgraded(&old, &|n| who_is(&tx, n)) else { continue };
                tx.execute("UPDATE messages SET text=?2 WHERE rowid=?1", params![row, new])?;
                tx.execute("UPDATE chats SET last_preview=?3 WHERE jid=?1 AND last_preview=?2", params![chat, old, new])?;
            }
            tx.execute_batch("PRAGMA user_version = 2")?;
            tx.commit()
        })
    }

    /// Once: earlier versions never took over what the phone knew about my messages, so they all
    /// showed the clock of a message that isn't sent yet. Put right what can be told from here;
    /// the rest is asked from the phone when a chat is opened (`recheck`).
    fn fix_old_ticks(&self) -> Result<()> {
        self.with(|conn| {
            if conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? >= 1 {
                return Ok(());
            }
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE chats SET recheck=1 WHERE jid NOT LIKE '%@newsletter' AND jid NOT LIKE '%@broadcast'
                 AND EXISTS (SELECT 1 FROM messages m WHERE m.chat_jid=chats.jid AND m.from_me=1 AND (m.status=0 OR m.chat_jid LIKE '%@g.us'))",
                [],
            )?;
            // It's here, so it was sent. In a group the first one to read it used to count for all.
            tx.execute("UPDATE messages SET status=1 WHERE from_me=1 AND (status=0 OR (status>1 AND chat_jid LIKE '%@g.us'))", [])?;
            let chats: Vec<String> = {
                let mut st = tx.prepare("SELECT DISTINCT chat_jid FROM messages WHERE from_me=1")?;
                st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
            };
            for c in chats {
                if c.ends_with("@s.whatsapp.net") || c.ends_with("@lid") {
                    // they wrote after it, so it got there; they read a later one, so they read it
                    tx.execute(
                        "UPDATE messages SET status=2 WHERE chat_jid=?1 AND from_me=1 AND status=1
                         AND ts <= (SELECT MAX(ts) FROM messages WHERE chat_jid=?1 AND from_me=0 AND kind<>'system')",
                        [&c],
                    )?;
                    tx.execute(
                        "UPDATE messages SET status=3 WHERE chat_jid=?1 AND from_me=1 AND status IN (1,2)
                         AND ts <= (SELECT MAX(ts) FROM messages WHERE chat_jid=?1 AND from_me=1 AND status>=3)",
                        [&c],
                    )?;
                }
                // I wrote here from another device: what came before that isn't unread
                let last: Option<i64> = tx.query_row("SELECT MAX(ts) FROM messages WHERE chat_jid=?1 AND from_me=1", [&c], |r| r.get(0))?;
                if let Some(t) = last {
                    tx.execute(
                        "UPDATE chats SET unread = MIN(unread, (SELECT COUNT(*) FROM messages m WHERE m.chat_jid=?1 AND m.from_me=0 AND m.kind<>'system' AND m.ts>?2))
                         WHERE jid=?1 AND unread>0 AND last_ts IS NOT NULL AND EXISTS (SELECT 1 FROM messages m WHERE m.chat_jid=?1 AND m.from_me=1
                           AND m.ts >= (SELECT MIN(ts) FROM (SELECT ts FROM messages WHERE chat_jid=?1 AND from_me=0 AND kind<>'system' ORDER BY ts DESC LIMIT (SELECT unread FROM chats WHERE jid=?1))))",
                        params![c, t],
                    )?;
                }
            }
            tx.execute_batch("PRAGMA user_version = 1")?;
            tx.commit()
        })
    }

    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<T> {
        let mut conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        Ok(f(&mut conn)?)
    }

    // ---------- writes ----------

    /// Insert messages (ignoring duplicates) and bump each chat's last
    /// message / unread counters. One transaction for the whole batch.
    /// `count_unread` is false for history sync, which carries its own counts.
    pub fn insert_messages(&self, msgs: &[NewMessage<'_>], count_unread: bool) -> Result<usize> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let mut inserted = 0;
            {
                let mut ins = tx.prepare_cached(
                    "INSERT INTO messages(chat_jid,id,sender,sender_name,from_me,ts,kind,text,raw,quoted_id,quoted_text,quoted_sender,forwarded,status,audience)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,
                       CASE WHEN ?5 AND ?15 THEN MAX(0, COALESCE((SELECT members FROM chats WHERE jid=?1),0) - 1) ELSE 0 END)
                     ON CONFLICT(chat_jid,id) DO UPDATE SET raw = COALESCE(messages.raw, excluded.raw), status = MAX(messages.status, excluded.status)
                     WHERE messages.deleted=0 AND ((messages.raw IS NULL AND excluded.raw IS NOT NULL) OR excluded.status > messages.status)",
                )?;
                let mut chat = tx.prepare_cached(
                    "INSERT INTO chats(jid,last_ts,last_preview,unread) VALUES (?1,?2,?3,?4)
                     ON CONFLICT(jid) DO UPDATE SET
                       last_preview = CASE WHEN excluded.last_ts >= chats.last_ts THEN excluded.last_preview ELSE chats.last_preview END,
                       last_ts = MAX(chats.last_ts, excluded.last_ts),
                       unread = chats.unread + excluded.unread",
                )?;
                let mut exists = tx.prepare_cached("SELECT 1 FROM messages WHERE chat_jid=?1 AND id=?2")?;
                let mut seen = tx.prepare_cached("DELETE FROM receipts WHERE chat_jid=?1 AND msg_id=?2 AND who='self'")?;
                let now = chrono::Utc::now().timestamp();
                for m in msgs {
                    let existed = exists.exists(params![m.chat_jid, m.id])?;
                    let raw = (!m.raw.is_empty()).then_some(m.raw);
                    // Mine: it's here, so it was sent. Of others' messages only "played" means something.
                    let status = if m.from_me { m.status.max(1) } else if m.status >= 4 { 4 } else { 0 };
                    // the group's size now is only right for a message sent now
                    let fresh = m.ts > now - 600;
                    ins.execute(params![
                        m.chat_jid, m.id, m.sender, m.sender_name, m.from_me, m.ts, m.kind, m.text,
                        raw, m.quoted_id, m.quoted_text, m.quoted_sender, m.forwarded, status, fresh
                    ])?;
                    if existed {
                        continue;
                    }
                    // receipts can get here before the message does
                    if m.from_me {
                        let known = ticks(&tx, m.chat_jid, m.id)?;
                        if known > status {
                            tx.execute("UPDATE messages SET status=?3 WHERE chat_jid=?1 AND id=?2", params![m.chat_jid, m.id, known])?;
                        }
                    }
                    inserted += 1;
                    let preview = preview_of(m);
                    let unread = i64::from(count_unread && !m.from_me);
                    chat.execute(params![m.chat_jid, m.ts, preview, unread])?;
                    // I answered on another device, or already read it there
                    if count_unread && (m.from_me || seen.execute(params![m.chat_jid, m.id])? > 0) {
                        read_until_in(&tx, m.chat_jid, m.ts)?;
                    }
                }
            }
            tx.commit()?;
            Ok(inserted)
        })
    }

    pub fn upsert_chat_meta(
        &self,
        jid: &str,
        name: Option<&str>,
        last_ts: Option<i64>,
        unread: Option<i64>,
        archived: Option<bool>,
        pinned: Option<bool>,
    ) -> Result<()> {
        self.with(|conn| {
            conn.execute(
                "INSERT INTO chats(jid,name,last_ts,unread,archived,pinned)
                 VALUES (?1, COALESCE(?2,''), COALESCE(?3,0), COALESCE(?4,0), COALESCE(?5,0), COALESCE(?6,0))
                 ON CONFLICT(jid) DO UPDATE SET
                   name     = COALESCE(NULLIF(?2,''), chats.name),
                   last_ts  = MAX(chats.last_ts, COALESCE(?3, 0)),
                   unread   = COALESCE(?4, chats.unread),
                   archived = COALESCE(?5, chats.archived),
                   pinned   = COALESCE(?6, chats.pinned)",
                params![jid, name, last_ts, unread, archived, pinned],
            )?;
            Ok(())
        })?;
        if name.is_some_and(|n| !n.is_empty()) {
            self.names_changed();
        }
        Ok(())
    }

    /// Everything up to `ts` was read on another device; later messages stay unread.
    pub fn read_until(&self, jid: &str, ts: i64) -> Result<()> {
        self.with(|c| read_until_in(c, jid, ts))?;
        Ok(())
    }

    /// These messages were read on another device of mine, and so was everything before them.
    pub fn read_elsewhere(&self, chat: &str, ids: &[String], at: i64) -> Result<()> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let mut upto = None;
            for id in ids {
                let ts: Option<i64> = tx.prepare_cached("SELECT ts FROM messages WHERE chat_jid=?1 AND id=?2")?.query_row(params![chat, id], |r| r.get(0)).optional()?;
                match ts {
                    Some(t) => upto = upto.max(Some(t)),
                    // not here yet: remember it for when it comes
                    None => drop(tx.execute("INSERT OR IGNORE INTO receipts(chat_jid,msg_id,who,status,ts) VALUES (?1,?2,?3,3,?4)", params![chat, id, MYSELF, at])?),
                }
            }
            if let Some(t) = upto {
                read_until_in(&tx, chat, t)?;
            }
            tx.commit()
        })
    }

    /// How many are in a group. Its messages' ticks need everyone's receipts.
    pub fn set_members(&self, chat: &str, members: i64) -> Result<bool> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            if members < 2 || tx.execute("UPDATE chats SET members=?2 WHERE jid=?1 AND members<>?2", params![chat, members])? == 0 {
                return Ok(false);
            }
            let ids: Vec<String> = tx
                .prepare_cached("SELECT id FROM messages m WHERE chat_jid=?1 AND from_me=1 AND status BETWEEN 1 AND 3 AND EXISTS (SELECT 1 FROM receipts r WHERE r.chat_jid=?1 AND r.msg_id=m.id) ORDER BY ts DESC LIMIT 300")?
                .query_map([chat], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let mut n = 0;
            for id in ids {
                let s = ticks(&tx, chat, &id)?;
                n += tx.execute("UPDATE messages SET status=?3 WHERE chat_jid=?1 AND id=?2 AND status<?3", params![chat, id, s])?;
            }
            tx.commit()?;
            Ok(n > 0)
        })
    }

    /// Groups with messages of mine: the ones where ticks matter.
    pub fn groups_i_write_in(&self) -> Result<Vec<String>> {
        self.with(|c| {
            c.prepare_cached("SELECT DISTINCT chat_jid FROM messages WHERE from_me=1 AND deleted=0 AND chat_jid LIKE '%@g.us'")?
                .query_map([], |r| r.get(0))?
                .collect()
        })
    }

    /// Should the phone be asked for this chat's real ticks? True once, then not again.
    pub fn take_recheck(&self, chat: &str) -> bool {
        self.with(|c| c.execute("UPDATE chats SET recheck=0 WHERE jid=?1 AND recheck=1", [chat])).is_ok_and(|n| n > 0)
    }

    pub fn want_recheck(&self, chat: &str) {
        let _ = self.with(|c| c.execute("UPDATE chats SET recheck=1 WHERE jid=?1", [chat]));
    }

    /// The newest or the oldest message kept of a chat: (id, mine, seconds).
    pub fn edge(&self, chat: &str, oldest: bool) -> Result<Option<(String, bool, i64)>> {
        let dir = if oldest { "ASC" } else { "DESC" };
        self.with(|c| {
            c.query_row(
                &format!("SELECT id, from_me, ts FROM messages WHERE chat_jid=?1 AND kind<>'system' AND ts>0 ORDER BY ts {dir} LIMIT 1"),
                [chat],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
    }

    /// How many messages there are from this one to the newest (0: it isn't here).
    pub fn depth_of(&self, chat: &str, id: &str) -> usize {
        self.with(|c| {
            c.query_row("SELECT COUNT(*) FROM messages WHERE chat_jid=?1 AND ts >= (SELECT ts FROM messages WHERE chat_jid=?1 AND id=?2)", [chat, id], |r| r.get::<_, i64>(0))
        })
        .unwrap_or(0) as usize
    }

    /// The chat a message is in, when only its id is known (a quote in a private reply points to
    /// a group). Not for locked chats: a quote shouldn't open those.
    pub fn chat_of(&self, id: &str) -> Option<String> {
        self.with(|c| c.query_row("SELECT m.chat_jid FROM messages m JOIN chats c ON c.jid=m.chat_jid WHERE m.id=?1 AND c.locked=0", [id], |r| r.get(0)).optional()).ok().flatten()
    }

    // ---------- WhatsApp's Favorites ----------

    /// The whole list as WhatsApp has it now, in its order: (id as written there, chat here).
    pub fn set_favorites(&self, list: &[(String, String)]) -> Result<()> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM favorites", [])?;
            tx.execute("UPDATE chats SET favorite=0 WHERE favorite<>0", [])?;
            for (i, (id, jid)) in list.iter().enumerate() {
                tx.execute("INSERT INTO favorites(pos,id,jid) VALUES (?1,?2,?3)", params![i as i64, id, jid])?;
                tx.execute("INSERT INTO chats(jid,favorite) VALUES (?1,1) ON CONFLICT(jid) DO UPDATE SET favorite=1", [jid])?;
            }
            tx.commit()
        })
    }

    pub fn favorites(&self) -> Result<Vec<(String, String)>> {
        self.with(|c| c.prepare_cached("SELECT id, jid FROM favorites ORDER BY pos")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
    }

    pub fn set_unread(&self, jid: &str, unread: i64) -> Result<()> {
        self.with(|c| c.execute("UPDATE chats SET unread=?2 WHERE jid=?1", params![jid, unread]))?;
        Ok(())
    }

    pub fn upsert_contact(&self, jid: &str, name: Option<&str>, push_name: Option<&str>) -> Result<()> {
        self.with(|conn| {
            conn.execute(
                "INSERT INTO contacts(jid,name,push_name) VALUES (?1, COALESCE(?2,''), COALESCE(?3,''))
                 ON CONFLICT(jid) DO UPDATE SET
                   name = COALESCE(NULLIF(?2,''), contacts.name),
                   push_name = COALESCE(NULLIF(?3,''), contacts.push_name)",
                params![jid, name, push_name],
            )?;
            Ok(())
        })?;
        self.names_changed();
        Ok(())
    }

    /// Names people gave themselves, seen in passing: only for those we have none of.
    pub fn learn_push_names<'a>(&self, names: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<()> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            {
                let mut st = tx.prepare_cached(
                    "INSERT INTO contacts(jid,push_name) VALUES (?1,?2)
                     ON CONFLICT(jid) DO UPDATE SET push_name=excluded.push_name WHERE contacts.push_name=''",
                )?;
                for (jid, name) in names {
                    if !name.trim().is_empty() && (jid.ends_with("@s.whatsapp.net") || jid.ends_with("@lid")) {
                        st.execute([jid, name])?;
                    }
                }
            }
            tx.commit()
        })?;
        self.names_changed();
        Ok(())
    }

    pub fn names_changed(&self) {
        self.names.fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    pub fn names_rev(&self) -> u64 {
        self.names.load(std::sync::atomic::Ordering::Acquire)
    }

    /// What someone is called: (as you saved them, as they call themselves, as their chat is
    /// called). The phone sends some saved names only with the chat.
    pub fn names_of(&self, jid: &str) -> (String, String, String) {
        self.with(|c| {
            c.prepare_cached(
                "SELECT COALESCE((SELECT name FROM contacts WHERE jid=?1),''), COALESCE((SELECT push_name FROM contacts WHERE jid=?1),''),
                        COALESCE((SELECT name FROM chats WHERE jid=?1),'')",
            )?
            .query_row([jid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        })
        .unwrap_or_default()
    }

    pub fn audit(&self, actor: &str, action: &str, detail: &str) {
        let ts = chrono::Utc::now().timestamp();
        let _ = self.with(|c| {
            c.execute(
                "INSERT INTO audit(ts,actor,action,detail) VALUES (?1,?2,?3,?4)",
                params![ts, actor, action, detail],
            )
        });
    }

    // ---------- reads ----------

    pub fn list_chats(&self, query: &str, unread_only: bool, groups_only: bool, limit: usize) -> Result<Vec<Chat>> {
        self.list_chats_ext(query, unread_only, groups_only, None, limit)
    }

    /// In the order of WhatsApp's own list.
    pub fn favorite_chats(&self, limit: usize) -> Result<Vec<Chat>> {
        let order: Vec<String> = self.favorites()?.into_iter().map(|(_, j)| j).collect();
        let mut v: Vec<Chat> = self.list_chats_ext("", false, false, None, limit)?.into_iter().filter(|c| c.favorite).collect();
        v.sort_by_key(|c| order.iter().position(|j| *j == c.jid).unwrap_or(usize::MAX));
        Ok(v)
    }

    /// `archived`: Some(false) = inbox only, Some(true) = archive only, None = both.
    pub fn list_chats_ext(
        &self,
        query: &str,
        unread_only: bool,
        groups_only: bool,
        archived: Option<bool>,
        limit: usize,
    ) -> Result<Vec<Chat>> {
        let like = format!("%{}%", query.trim());
        self.with(|conn| {
            let sql = format!(
                "SELECT c.jid, {CHAT_NAME_SQL} AS dname, {CHAT_COLS}
                 FROM chats c LEFT JOIN contacts ct ON ct.jid = c.jid
                 WHERE (?1 = '%%' OR dname LIKE ?1 OR c.jid LIKE ?1)
                   AND (?2 = 0 OR c.unread <> 0)
                   AND (?3 = 0 OR c.jid LIKE '%@g.us')
                   AND (?5 IS NULL OR c.archived = ?5)
                   AND c.jid NOT LIKE '%@broadcast' AND c.jid NOT LIKE '%@newsletter'
                 ORDER BY c.pinned DESC, c.last_ts DESC LIMIT ?4"
            );
            let mut st = conn.prepare_cached(&sql)?;
            let rows = st.query_map(params![like, unread_only, groups_only, limit as i64, archived], row_to_chat)?;
            rows.collect()
        })
    }

    pub fn get_chat(&self, jid: &str) -> Result<Option<Chat>> {
        self.with(|conn| {
            let sql = format!(
                "SELECT c.jid, {CHAT_NAME_SQL}, {CHAT_COLS}
                 FROM chats c LEFT JOIN contacts ct ON ct.jid = c.jid WHERE c.jid = ?1"
            );
            conn.query_row(&sql, [jid], row_to_chat).optional()
        })
    }

    /// Newest `limit` messages before `before_ts` (exclusive), returned oldest first.
    pub fn messages(&self, chat: &str, limit: usize, before_ts: Option<i64>) -> Result<Vec<Message>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!(
                "{} WHERE m.chat_jid=?1 AND m.ts < ?2 ORDER BY m.ts DESC, m.rowid DESC LIMIT ?3", msg_select()
            ))?;
            let mut v: Vec<Message> = st
                .query_map(params![chat, before_ts.unwrap_or(i64::MAX), limit as i64], row_to_msg)?
                .collect::<rusqlite::Result<_>>()?;
            v.reverse();
            Ok(v)
        })
    }

    /// Incoming messages newer than `since_ts` across all chats (or one chat).
    pub fn messages_since(&self, since_ts: i64, chat: Option<&str>, limit: usize) -> Result<Vec<Message>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!(
                "{} WHERE m.ts > ?1 AND (?2 IS NULL OR m.chat_jid = ?2) ORDER BY m.ts ASC LIMIT ?3", msg_select()
            ))?;
            st.query_map(params![since_ts, chat, limit as i64], row_to_msg)?.collect()
        })
    }

    pub fn unread_incoming(&self, chat: &str, limit: usize) -> Result<Vec<Message>> {
        self.with(|conn| {
            let unread: i64 = conn
                .query_row("SELECT unread FROM chats WHERE jid=?1", [chat], |r| r.get(0))
                .optional()?
                .unwrap_or(0);
            let n = unread.max(1).min(limit as i64);
            let mut st = conn.prepare_cached(&format!(
                "{} WHERE m.chat_jid=?1 AND m.from_me=0 AND m.kind<>'system' ORDER BY m.ts DESC LIMIT ?2", msg_select()
            ))?;
            st.query_map(params![chat, n], row_to_msg)?.collect()
        })
    }

    pub fn find_message(&self, chat: &str, id: &str) -> Result<Option<Message>> {
        self.with(|conn| {
            conn.query_row(
                &format!("{} WHERE m.chat_jid=?1 AND m.id=?2", msg_select()),
                params![chat, id],
                row_to_msg,
            )
            .optional()
        })
    }

    /// Full-text search. Each word is matched as a prefix, so "meet" finds "meeting".
    pub fn search(&self, query: &str, chat: Option<&str>, limit: usize) -> Result<Vec<Message>> {
        let fts: String = query
            .split_whitespace()
            .map(|w| format!("\"{}\"*", w.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");
        if fts.is_empty() {
            return Ok(Vec::new());
        }
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!(
                "SELECT {MSG_COLS} FROM messages_fts f JOIN messages m ON m.rowid = f.rowid {MSG_JOINS}
                 WHERE messages_fts MATCH ?1 AND (?2 IS NULL OR m.chat_jid = ?2) AND m.deleted = 0
                 ORDER BY m.ts DESC LIMIT ?3"
            ))?;
            st.query_map(params![fts, chat, limit as i64], row_to_msg)?.collect()
        })
    }

    pub fn find_contacts(&self, query: &str, limit: usize) -> Result<Vec<Contact>> {
        let like = format!("%{}%", query.trim());
        self.with(|conn| {
            let mut st = conn.prepare_cached(
                "SELECT jid, COALESCE(NULLIF(name,''), NULLIF(push_name,''), '') AS n FROM contacts
                 WHERE n LIKE ?1 OR jid LIKE ?1 ORDER BY (name = '') , n LIMIT ?2",
            )?;
            st.query_map(params![like, limit as i64], |r| Ok(Contact { jid: r.get(0)?, name: r.get(1)? }))?
                .collect()
        })
    }

    pub fn contact_name(&self, jid: &str) -> Option<String> {
        self.with(|conn| {
            conn.query_row(
                "SELECT COALESCE(NULLIF(name,''), NULLIF(push_name,'')) FROM contacts WHERE jid=?1",
                [jid],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .flatten()
    }

    // ---------- hidden IDs (LID) -> phone numbers ----------

    pub fn lid_map(&self) -> Result<Vec<(String, String)>> {
        self.with(|conn| {
            let mut st = conn.prepare("SELECT lid, pn FROM lid_map")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }

    /// Every LID that still appears as a chat, sender or contact.
    pub fn unresolved_lids(&self) -> Result<Vec<String>> {
        self.with(|conn| {
            let mut st = conn.prepare(
                "SELECT jid FROM chats WHERE jid LIKE '%@lid'
                 UNION SELECT DISTINCT sender FROM messages WHERE sender LIKE '%@lid'
                 UNION SELECT jid FROM contacts WHERE jid LIKE '%@lid'",
            )?;
            st.query_map([], |r| r.get(0))?.collect()
        })
    }

    /// Record LID -> phone mappings and fold everything stored under each LID
    /// into the phone-number identity, so a person is one chat with one name.
    pub fn merge_lids(&self, pairs: &[(String, String)]) -> Result<()> {
        if pairs.is_empty() {
            return Ok(());
        }
        self.with(|conn| {
            let tx = conn.transaction()?;
            for (lid, pn) in pairs {
                tx.execute("INSERT INTO lid_map(lid,pn) VALUES (?1,?2) ON CONFLICT(lid) DO UPDATE SET pn=excluded.pn", params![lid, pn])?;
                tx.execute("UPDATE OR IGNORE messages SET chat_jid=?2 WHERE chat_jid=?1", params![lid, pn])?;
                tx.execute("DELETE FROM messages WHERE chat_jid=?1", params![lid])?;
                tx.execute("UPDATE messages SET sender=?2 WHERE sender=?1", params![lid, pn])?;
                // one person, one receipt: a group's ticks count people
                tx.execute("UPDATE OR IGNORE receipts SET who=?2 WHERE who=?1", params![lid, pn])?;
                tx.execute("DELETE FROM receipts WHERE who=?1", params![lid])?;
                tx.execute("UPDATE OR IGNORE receipts SET chat_jid=?2 WHERE chat_jid=?1", params![lid, pn])?;
                tx.execute("DELETE FROM receipts WHERE chat_jid=?1", params![lid])?;
                tx.execute("UPDATE favorites SET jid=?2 WHERE jid=?1", params![lid, pn])?;
                tx.execute(
                    "INSERT INTO chats(jid,name,last_ts,last_preview,unread,archived,pinned,favorite)
                       SELECT ?2,name,last_ts,last_preview,unread,archived,pinned,favorite FROM chats WHERE jid=?1
                     ON CONFLICT(jid) DO UPDATE SET
                       favorite = MAX(chats.favorite, excluded.favorite),
                       name = COALESCE(NULLIF(chats.name,''), excluded.name),
                       last_preview = CASE WHEN excluded.last_ts > chats.last_ts THEN excluded.last_preview ELSE chats.last_preview END,
                       last_ts = MAX(chats.last_ts, excluded.last_ts),
                       unread = chats.unread + excluded.unread,
                       archived = CASE WHEN excluded.last_ts > chats.last_ts THEN excluded.archived ELSE chats.archived END,
                       pinned = MAX(chats.pinned, excluded.pinned)",
                    params![lid, pn],
                )?;
                tx.execute("DELETE FROM chats WHERE jid=?1", params![lid])?;
                tx.execute(
                    "INSERT INTO contacts(jid,name,push_name) SELECT ?2,name,push_name FROM contacts WHERE jid=?1
                     ON CONFLICT(jid) DO UPDATE SET
                       name = COALESCE(NULLIF(contacts.name,''), excluded.name),
                       push_name = COALESCE(NULLIF(contacts.push_name,''), excluded.push_name)",
                    params![lid, pn],
                )?;
                tx.execute("DELETE FROM contacts WHERE jid=?1", params![lid])?;
            }
            tx.commit()
        })?;
        self.names_changed();
        Ok(())
    }

    // ---------- message & chat actions ----------

    pub fn set_deleted(&self, chat: &str, id: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE messages SET deleted=1, text='', raw=NULL WHERE chat_jid=?1 AND id=?2", params![chat, id]))?;
        Ok(())
    }

    pub fn set_edited(&self, chat: &str, id: &str, text: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE messages SET edited=1, text=?3 WHERE chat_jid=?1 AND id=?2", params![chat, id, text]))?;
        Ok(())
    }

    pub fn set_starred(&self, chat: &str, id: &str, starred: bool) -> Result<()> {
        self.with(|c| c.execute("UPDATE messages SET starred=?3 WHERE chat_jid=?1 AND id=?2", params![chat, id, starred]))?;
        Ok(())
    }

    pub fn set_media_path(&self, chat: &str, id: &str, path: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE messages SET media_path=?3 WHERE chat_jid=?1 AND id=?2", params![chat, id, path]))?;
        Ok(())
    }

    /// One reaction per person; an empty emoji removes theirs.
    /// Who reacted to a message and with what: (sender, emoji).
    pub fn reactions_for(&self, chat: &str, id: &str) -> Result<Vec<(String, String)>> {
        self.with(|c| {
            let mut st = c.prepare_cached("SELECT sender, emoji FROM reactions WHERE chat_jid=?1 AND msg_id=?2 AND emoji<>'' ORDER BY rowid")?;
            st.query_map(params![chat, id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }

    pub fn set_reaction(&self, chat: &str, id: &str, sender: &str, emoji: &str) -> Result<()> {
        self.with(|c| {
            if emoji.is_empty() {
                c.execute("DELETE FROM reactions WHERE chat_jid=?1 AND msg_id=?2 AND sender=?3", params![chat, id, sender])
            } else {
                c.execute(
                    "INSERT INTO reactions(chat_jid,msg_id,sender,emoji) VALUES (?1,?2,?3,?4)
                     ON CONFLICT(chat_jid,msg_id,sender) DO UPDATE SET emoji=excluded.emoji",
                    params![chat, id, sender, emoji],
                )
            }
        })?;
        Ok(())
    }

    pub fn delete_message(&self, chat: &str, id: &str) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM messages WHERE chat_jid=?1 AND id=?2", params![chat, id]))?;
        Ok(())
    }

    /// Removes every message; `drop_chat` also removes the chat itself.
    pub fn clear_chat(&self, chat: &str, drop_chat: bool) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM messages WHERE chat_jid=?1", [chat])?;
            c.execute("DELETE FROM reactions WHERE chat_jid=?1", [chat])?;
            if drop_chat {
                c.execute("DELETE FROM chats WHERE jid=?1", [chat])?;
            } else {
                c.execute("UPDATE chats SET last_preview='', unread=0 WHERE jid=?1", [chat])?;
            }
            Ok(())
        })
    }

    /// A clear or delete done on another device: only what existed then goes. WhatsApp replays
    /// old ones when it syncs again, and newer messages must survive that.
    pub fn clear_chat_until(&self, chat: &str, until: i64, drop_chat: bool, keep_starred: bool) -> Result<()> {
        self.with(|c| {
            c.execute("DELETE FROM messages WHERE chat_jid=?1 AND ts<=?2 AND (?3=0 OR starred=0)", params![chat, until, keep_starred])?;
            c.execute("DELETE FROM reactions WHERE chat_jid=?1 AND msg_id NOT IN (SELECT id FROM messages WHERE chat_jid=?1)", [chat])?;
            let newer: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE chat_jid=?1 AND ts>?2)", params![chat, until], |r| r.get(0))?;
            if newer {
                return Ok(());
            }
            if drop_chat {
                c.execute("DELETE FROM chats WHERE jid=?1 AND last_ts<=?2", params![chat, until])?;
            } else {
                c.execute("UPDATE chats SET last_preview='', unread=0 WHERE jid=?1 AND last_ts<=?2", params![chat, until])?;
            }
            Ok(())
        })
    }

    pub fn set_muted(&self, chat: &str, until: i64) -> Result<()> {
        self.with(|c| c.execute("UPDATE chats SET muted_until=?2 WHERE jid=?1", params![chat, until]))?;
        Ok(())
    }

    /// Starred messages across all chats, newest first.
    pub fn starred(&self, limit: usize) -> Result<Vec<Message>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!("{} WHERE m.starred = 1 ORDER BY m.ts DESC LIMIT ?1", msg_select()))?;
            st.query_map([limit as i64], row_to_msg)?.collect()
        })
    }

    /// Raise our own messages' delivery status (never lowers it).
    pub fn set_status(&self, chat: &str, ids: &[String], status: i64) -> Result<bool> {
        self.with(|c| {
            let mut n = 0;
            for id in ids {
                n += c.execute(
                    "UPDATE messages SET status=?3 WHERE chat_jid=?1 AND id=?2 AND status < ?3",
                    params![chat, id, status],
                )?;
            }
            Ok(n > 0)
        })
    }

    /// `who` got, read or played these messages of mine: keep that, and raise the ticks it adds up
    /// to. True if any tick changed.
    pub fn receive(&self, chat: &str, ids: &[String], who: &str, status: i64, ts: i64) -> Result<bool> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let mut n = 0;
            for id in ids {
                add_receipt_in(&tx, chat, id, who, status, ts)?;
                let s = ticks(&tx, chat, id)?;
                if s == 0 {
                    continue;
                }
                n += tx.execute("UPDATE messages SET status=?3 WHERE chat_jid=?1 AND id=?2 AND from_me=1 AND status<?3", params![chat, id, s])?;
                if chat.ends_with("@g.us") || chat.ends_with("@broadcast") {
                    continue;
                }
                let at: Option<i64> = tx.query_row("SELECT ts FROM messages WHERE chat_jid=?1 AND id=?2", params![chat, id], |r| r.get(0)).optional()?;
                match at {
                    // whoever got or read this one also got or read what I wrote before it
                    Some(at) => n += tx.execute("UPDATE messages SET status=?3 WHERE chat_jid=?1 AND from_me=1 AND ts<=?2 AND status BETWEEN 1 AND ?3-1", params![chat, at, s.min(3)])?,
                    // the same person under their other id
                    None => n += tx.execute("UPDATE messages SET status=?2 WHERE id=?1 AND from_me=1 AND status<?2 AND chat_jid NOT LIKE '%@g.us'", params![id, s])?,
                }
            }
            tx.commit()?;
            Ok(n > 0)
        })
    }

    /// The phone's own record of who got what: (message, who, status, when).
    pub fn add_receipts(&self, chat: &str, list: &[(String, String, i64, i64)]) -> Result<()> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            for (id, who, status, ts) in list {
                add_receipt_in(&tx, chat, id, who, *status, *ts)?;
            }
            tx.commit()
        })
    }

    /// Someone joined or left a group whose size is known.
    pub fn bump_members(&self, chat: &str, by: i64) {
        let _ = self.with(|c| c.execute("UPDATE chats SET members=MAX(2, members+?2) WHERE jid=?1 AND members>0", params![chat, by]));
    }

    pub fn receipts(&self, chat: &str, id: &str) -> Result<Vec<Receipt>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(
                "SELECT r.who, COALESCE(NULLIF(ct.name,''), NULLIF(ct.push_name,''), ''), r.status, r.ts
                 FROM receipts r LEFT JOIN contacts ct ON ct.jid = r.who
                 WHERE r.chat_jid=?1 AND r.msg_id=?2 AND r.who<>'self' ORDER BY r.status DESC, r.ts DESC",
            )?;
            st.query_map(params![chat, id], |r| Ok(Receipt { who: r.get(0)?, name: r.get(1)?, status: r.get(2)?, ts: r.get(3)? }))?
                .collect()
        })
    }

    /// Messages of one kind (or several) in a chat, newest first.
    pub fn media_in_chat(&self, chat: &str, kinds: &[&str], limit: usize) -> Result<Vec<Message>> {
        let list = kinds.iter().map(|k| format!("'{}'", k.replace('\'', ""))).collect::<Vec<_>>().join(",");
        self.with(|conn| {
            let mut st = conn.prepare(&format!(
                "{} WHERE m.chat_jid=?1 AND m.kind IN ({list}) AND m.deleted=0 ORDER BY m.ts DESC LIMIT ?2",
                msg_select()
            ))?;
            st.query_map(params![chat, limit as i64], row_to_msg)?.collect()
        })
    }

    /// Text messages with a link in a chat, newest first.
    pub fn links_in_chat(&self, chat: &str, limit: usize) -> Result<Vec<Message>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!(
                "{} WHERE m.chat_jid=?1 AND (m.text LIKE '%http://%' OR m.text LIKE '%https://%' OR m.text LIKE '%www.%')
                   AND m.deleted=0 ORDER BY m.ts DESC LIMIT ?2",
                msg_select()
            ))?;
            st.query_map(params![chat, limit as i64], row_to_msg)?.collect()
        })
    }

    pub fn starred_in(&self, chat: &str, limit: usize) -> Result<Vec<Message>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!("{} WHERE m.chat_jid=?1 AND m.starred=1 ORDER BY m.ts DESC LIMIT ?2", msg_select()))?;
            st.query_map(params![chat, limit as i64], row_to_msg)?.collect()
        })
    }

    pub fn set_chat_flag(&self, chat: &str, column: &str, value: i64) -> Result<()> {
        let col = match column {
            "favorite" | "locked" | "blocked" | "ephemeral" | "status_muted" => column,
            _ => return Ok(()),
        };
        self.with(|c| {
            c.execute(
                &format!("INSERT INTO chats(jid,{col}) VALUES (?1,?2) ON CONFLICT(jid) DO UPDATE SET {col}=?2"),
                params![chat, value],
            )
        })?;
        Ok(())
    }

    /// The chats you locked.
    pub fn locked_chats(&self) -> Result<Vec<String>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT jid FROM chats WHERE locked<>0 ORDER BY jid")?;
            st.query_map([], |r| r.get(0))?.collect()
        })
    }

    pub fn set_pinned_msg(&self, chat: &str, id: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE chats SET pinned_msg=?2 WHERE jid=?1", params![chat, id]))?;
        Ok(())
    }

    /// Replace the set of blocked chats.
    pub fn set_blocked_all(&self, jids: &[String]) -> Result<()> {
        self.with(|c| {
            let tx = c.transaction()?;
            tx.execute("UPDATE chats SET blocked=0", [])?;
            for j in jids {
                tx.execute("UPDATE chats SET blocked=1 WHERE jid=?1", [j])?;
            }
            tx.commit()
        })
    }

    pub fn blocked(&self) -> Result<Vec<Chat>> {
        Ok(self.list_chats_ext("", false, false, None, 100_000)?.into_iter().filter(|c| c.blocked).collect())
    }

    pub fn set_vote(&self, chat: &str, poll: &str, voter: &str, options: &[String]) -> Result<()> {
        let joined = options.join("\n");
        self.with(|c| {
            c.execute(
                "INSERT INTO poll_votes(chat_jid,poll_id,voter,options) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(chat_jid,poll_id,voter) DO UPDATE SET options=excluded.options",
                params![chat, poll, voter, joined],
            )
        })?;
        Ok(())
    }

    /// (voter, chosen options) for a poll.
    pub fn votes(&self, chat: &str, poll: &str) -> Result<Vec<(String, Vec<String>)>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT voter, options FROM poll_votes WHERE chat_jid=?1 AND poll_id=?2")?;
            st.query_map(params![chat, poll], |r| {
                let o: String = r.get(1)?;
                Ok((r.get(0)?, o.split('\n').filter(|s| !s.is_empty()).map(String::from).collect()))
            })?
            .collect()
        })
    }

    /// Take calls off the call log (all of them when `ids` is empty).
    pub fn delete_calls(&self, ids: &[String]) -> Result<()> {
        self.with(|c| {
            if ids.is_empty() {
                c.execute("DELETE FROM calls", [])?;
            } else {
                for id in ids {
                    c.execute("DELETE FROM calls WHERE id=?1", [id])?;
                }
            }
            Ok(())
        })
    }

    pub fn add_call(&self, call: &Call) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO calls(id,jid,ts,missed,video,from_me,secs) VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(id) DO UPDATE SET missed = MAX(calls.missed, excluded.missed), secs = MAX(calls.secs, excluded.secs)",
                params![call.id, call.jid, call.ts, call.missed, call.video, call.from_me, call.secs],
            )
        })?;
        Ok(())
    }

    /// A call from the phone's own log: the phone knows best whether it was missed.
    pub fn sync_call(&self, call: &Call) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO calls(id,jid,ts,missed,video,from_me,secs) VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(id) DO UPDATE SET jid = excluded.jid, ts = excluded.ts, missed = excluded.missed, video = excluded.video,
                     from_me = excluded.from_me, secs = MAX(calls.secs, excluded.secs)",
                params![call.id, call.jid, call.ts, call.missed, call.video, call.from_me, call.secs],
            )
        })?;
        Ok(())
    }

    /// A member's tag in a group ("Treasurer"); empty removes it.
    pub fn set_member_label(&self, chat: &str, jid: &str, label: &str) -> Result<()> {
        self.with(|c| {
            if label.trim().is_empty() {
                c.execute("DELETE FROM member_labels WHERE chat_jid=?1 AND jid=?2", params![chat, jid])
            } else {
                c.execute("INSERT INTO member_labels(chat_jid,jid,label) VALUES (?1,?2,?3) ON CONFLICT(chat_jid,jid) DO UPDATE SET label=?3", params![chat, jid, label.trim()])
            }
        })?;
        Ok(())
    }

    pub fn member_labels(&self, chat: &str) -> std::collections::HashMap<String, String> {
        self.with(|c| {
            let mut st = c.prepare_cached("SELECT jid, label FROM member_labels WHERE chat_jid=?1")?;
            st.query_map([chat], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
        .unwrap_or_default()
    }

    /// One call by its id: (chat, was it video).
    pub fn call(&self, id: &str) -> Option<(String, bool)> {
        self.with(|c| c.query_row("SELECT jid, video FROM calls WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))).ok()
    }

    pub fn calls(&self, limit: usize) -> Result<Vec<Call>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(
                "SELECT k.id, k.jid, COALESCE(NULLIF(ct.name,''), NULLIF(ct.push_name,''), ''), k.ts, k.missed, k.video, k.from_me, k.secs
                 FROM calls k LEFT JOIN contacts ct ON ct.jid = k.jid ORDER BY k.ts DESC LIMIT ?1",
            )?;
            st.query_map([limit as i64], |r| {
                Ok(Call { id: r.get(0)?, jid: r.get(1)?, name: r.get(2)?, ts: r.get(3)?, missed: r.get(4)?, video: r.get(5)?, from_me: r.get(6)?, secs: r.get(7)? })
            })?
            .collect()
        })
    }

    pub fn set_about(&self, jid: &str, about: &str) -> Result<()> {
        let ts = chrono::Utc::now().timestamp();
        self.with(|c| {
            c.execute(
                "INSERT INTO abouts(jid,about,ts) VALUES (?1,?2,?3) ON CONFLICT(jid) DO UPDATE SET about=?2, ts=?3",
                params![jid, about, ts],
            )
        })?;
        Ok(())
    }

    /// Cached "about" text and when it was fetched.
    pub fn about(&self, jid: &str) -> Option<(String, i64)> {
        self.with(|c| c.query_row("SELECT about, ts FROM abouts WHERE jid=?1", [jid], |r| Ok((r.get(0)?, r.get(1)?))).optional())
            .ok()
            .flatten()
    }

    /// Status updates (stories) of the last 24 hours, grouped by poster, newest first.
    pub fn statuses(&self) -> Result<Vec<Message>> {
        let since = chrono::Utc::now().timestamp() - 24 * 3600;
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!(
                "{} WHERE m.chat_jid='status@broadcast' AND m.ts > ?1 AND m.deleted=0 ORDER BY m.ts ASC",
                msg_select()
            ))?;
            st.query_map([since], row_to_msg)?.collect()
        })
    }

    /// Remember that I opened a status update, for the Recent / Viewed split.
    pub fn mark_status_viewed(&self, id: &str) -> Result<()> {
        self.with(|c| {
            c.execute("INSERT OR IGNORE INTO status_views(id, ts) VALUES (?1, strftime('%s','now'))", [id])?;
            // statuses last a day; keep a week of views at most
            c.execute("DELETE FROM status_views WHERE ts < strftime('%s','now') - 7 * 86400", [])?;
            Ok(())
        })
    }

    pub fn viewed_statuses(&self) -> Result<std::collections::HashSet<String>> {
        self.with(|c| {
            let mut st = c.prepare_cached("SELECT id FROM status_views")?;
            let ids = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?;
            Ok(ids)
        })
    }

    /// Your latest messages of one kind (stickers, videos…), newest first.
    pub fn recent_kind(&self, kind: &str, limit: usize) -> Result<Vec<Message>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached(&format!(
                "{} WHERE m.kind=?1 AND m.deleted=0 AND m.chat_jid <> 'status@broadcast' ORDER BY m.ts DESC LIMIT ?2",
                msg_select()
            ))?;
            st.query_map(params![kind, limit as i64], row_to_msg)?.collect()
        })
    }

    /// People whose status updates you muted.
    /// Missed calls after `ts` (for the badge on the Calls button).
    pub fn missed_calls_since(&self, ts: i64) -> Result<i64> {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM calls WHERE missed=1 AND from_me=0 AND ts>?1", [ts], |r| r.get(0)))
    }

    /// Others' status updates after `ts` and within the last day, from people not muted.
    pub fn new_statuses_since(&self, ts: i64) -> Result<i64> {
        let since = ts.max(chrono::Utc::now().timestamp() - 24 * 3600);
        self.with(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM messages m WHERE m.chat_jid='status@broadcast' AND m.ts>?1 AND m.from_me=0 AND m.deleted=0
                   AND m.sender NOT IN (SELECT jid FROM chats WHERE status_muted=1)",
                [since],
                |r| r.get(0),
            )
        })
    }

    /// Channels with unread updates.
    pub fn unread_channels(&self) -> Result<i64> {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM chats WHERE jid LIKE '%@newsletter' AND unread>0 AND (muted_until=0 OR (muted_until>0 AND muted_until<strftime('%s','now')))", [], |r| r.get(0)))
    }

    pub fn status_muted_jids(&self) -> Result<Vec<String>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT jid FROM chats WHERE status_muted=1")?;
            st.query_map([], |r| r.get(0))?.collect()
        })
    }

    /// Chats with an unread message that @mentions one of `me` (phone number and LID user parts).
    pub fn mention_chats(&self, me: &[String]) -> Result<Vec<String>> {
        if me.is_empty() {
            return Ok(Vec::new());
        }
        self.with(|conn| {
            let chats: Vec<(String, i64)> = conn
                .prepare_cached("SELECT jid, unread FROM chats WHERE unread > 0 AND jid LIKE '%@g.us'")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let mut rows: Vec<(String, String)> = Vec::new();
            let mut st = conn.prepare_cached("SELECT text FROM messages WHERE chat_jid=?1 AND from_me=0 ORDER BY ts DESC LIMIT ?2")?;
            for (jid, n) in chats {
                for t in st.query_map(params![jid, n.min(200)], |r| r.get::<_, String>(0))? {
                    rows.push((jid.clone(), t?));
                }
            }
            let mut out: Vec<String> = Vec::new();
            for (jid, text) in rows {
                if !out.contains(&jid) && me.iter().any(|n| !n.is_empty() && text.contains(&format!("@{n}"))) {
                    out.push(jid);
                }
            }
            Ok(out)
        })
    }

    /// Mark (or clear) "someone reacted to your message" on a chat.
    pub fn set_reacted(&self, chat: &str, emoji: &str) -> Result<()> {
        self.with(|c| c.execute("UPDATE chats SET reacted=?2 WHERE jid=?1", params![chat, emoji]))?;
        Ok(())
    }

    /// Chats with a new reaction to one of your messages: (chat, emoji).
    pub fn reacted_chats(&self) -> Result<Vec<(String, String)>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT jid, reacted FROM chats WHERE reacted <> ''")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }

    /// Known people (saved or with a push name), for pickers.
    pub fn people(&self, query: &str, limit: usize) -> Result<Vec<Contact>> {
        let like = format!("%{}%", query.trim());
        self.with(|conn| {
            let mut st = conn.prepare_cached(
                "SELECT jid, COALESCE(NULLIF(name,''), push_name) AS n FROM contacts
                 WHERE jid LIKE '%@s.whatsapp.net' AND n <> '' AND (n LIKE ?1 OR jid LIKE ?1)
                 ORDER BY (name = '') ASC, n COLLATE NOCASE LIMIT ?2",
            )?;
            st.query_map(params![like, limit as i64], |r| Ok(Contact { jid: r.get(0)?, name: r.get(1)? }))?.collect()
        })
    }

    /// Whether `jid` (a phone JID or a hidden @lid ID) is in your address book.
    pub fn is_saved_contact(&self, jid: &str) -> bool {
        self.with(|c| {
            c.query_row(
                "SELECT 1 FROM contacts WHERE name <> '' AND (jid=?1 OR jid=(SELECT pn FROM lid_map WHERE lid=?1))",
                [jid],
                |_| Ok(()),
            )
            .optional()
        })
        .ok()
        .flatten()
        .is_some()
    }

    /// Saved contacts (phone JIDs), used as the audience of a status update.
    pub fn saved_contact_jids(&self) -> Result<Vec<String>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT jid FROM contacts WHERE name <> '' AND jid LIKE '%@s.whatsapp.net'")?;
            st.query_map([], |r| r.get(0))?.collect()
        })
    }

    /// Channels stored locally (from history sync or earlier sessions), newest
    /// first: JID, name, muted. Shown before WhatsApp answers, or offline.
    pub fn channel_chats(&self) -> Result<Vec<(String, String, bool)>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT jid, name, muted_until FROM chats WHERE jid LIKE '%@newsletter' ORDER BY last_ts DESC")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))?.collect()
        })
    }

    /// Whether there is a chat with this JID (system notices shouldn't create one).
    pub fn has_chat(&self, jid: &str) -> bool {
        self.with(|c| c.query_row("SELECT 1 FROM chats WHERE jid=?1", [jid], |_| Ok(())).optional())
            .ok()
            .flatten()
            .is_some()
    }

    pub fn insert_system(&self, chat: &str, id: &str, ts: i64, text: &str) -> Result<()> {
        let m = NewMessage { chat_jid: chat, id, ts, kind: "system", text, ..Default::default() };
        self.insert_messages(&[m], false)?;
        Ok(())
    }

    pub fn named_contacts(&self) -> Result<i64> {
        self.with(|conn| conn.query_row("SELECT COUNT(*) FROM contacts WHERE name <> ''", [], |r| r.get(0)))
    }

    pub fn recent_audit(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        self.with(|conn| {
            let mut st = conn.prepare_cached("SELECT ts,actor,action,detail FROM audit ORDER BY rowid DESC LIMIT ?1")?;
            st.query_map([limit as i64], |r| {
                Ok(AuditEntry { ts: r.get(0)?, actor: r.get(1)?, action: r.get(2)?, detail: r.get(3)? })
            })?
            .collect()
        })
    }

    /// Chats with unread messages, as the Chats badge counts them: inbox only,
    /// not archived, locked, channels or status.
    pub fn unread_chats(&self) -> Result<i64> {
        self.with(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM chats WHERE unread <> 0 AND archived = 0 AND locked = 0
                   AND jid NOT LIKE '%@broadcast' AND jid NOT LIKE '%@newsletter'",
                [],
                |r| r.get(0),
            )
        })
    }

    pub fn stats(&self) -> Result<(i64, i64, i64)> {
        self.with(|conn| {
            let chats = conn.query_row("SELECT COUNT(*) FROM chats", [], |r| r.get(0))?;
            let msgs = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
            let unread = conn.query_row("SELECT COALESCE(SUM(MAX(unread,0)),0) FROM chats", [], |r| r.get(0))?;
            Ok((chats, msgs, unread))
        })
    }
}

fn row_to_msg(r: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        chat_jid: r.get(0)?,
        id: r.get(1)?,
        sender: r.get(2)?,
        sender_name: r.get(3)?,
        from_me: r.get(4)?,
        ts: r.get(5)?,
        kind: r.get(6)?,
        text: r.get(7)?,
        raw: r.get(8)?,
        quoted_id: r.get(9)?,
        quoted_text: r.get(10)?,
        quoted_sender: {
            let name: String = r.get(11)?;
            if name.is_empty() { r.get(18)? } else { name }
        },
        forwarded: r.get(12)?,
        edited: r.get(13)?,
        deleted: r.get(14)?,
        starred: r.get(15)?,
        reactions: r.get(16)?,
        media_path: r.get(17)?,
        status: r.get(19)?,
    })
}

fn preview_of(m: &NewMessage<'_>) -> String {
    let mut s: String = m.text.chars().take(120).collect();
    if s.is_empty() {
        s = format!("[{}]", m.kind);
    }
    // In groups, say who wrote it, as WhatsApp does.
    if m.chat_jid.ends_with("@g.us") && !m.from_me && m.kind != "system" && !m.sender_name.is_empty() {
        let who = m.sender_name.split_whitespace().next().unwrap_or(m.sender_name);
        s = format!("{who}: {s}");
    }
    s.replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg<'a>(chat: &'a str, id: &'a str, from_me: bool, ts: i64, text: &'a str) -> NewMessage<'a> {
        NewMessage { chat_jid: chat, id, sender: chat, sender_name: "Dana", from_me, ts, kind: "text", text, ..Default::default() }
    }

    fn store() -> Store {
        let dir = std::env::temp_dir().join(format!("kestrel-test-{}-{}", std::process::id(), rand_suffix()));
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(&dir.join("t.db")).unwrap()
    }

    fn rand_suffix() -> String {
        // A counter as well as the time: parallel tests can see the same clock tick on Windows.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{}-{n}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())
    }

    #[test]
    fn replayed_clear_keeps_newer_messages() {
        let s = store();
        let a = "111@s.whatsapp.net";
        s.insert_messages(&[msg(a, "1", false, 100, "old"), msg(a, "2", false, 200, "starred"), msg(a, "3", false, 300, "new")], true).unwrap();
        s.set_starred(a, "2", true).unwrap();
        // cleared elsewhere at 250, starred messages kept: only "1" goes
        s.clear_chat_until(a, 250, false, true).unwrap();
        let ids = |s: &Store| s.messages(a, 10, None).unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(&s), ["2", "3"]);
        assert_eq!(s.get_chat(a).unwrap().unwrap().last_preview, "new");
        // an old "delete chat" replayed: the chat stays, because it has newer messages
        s.clear_chat_until(a, 250, true, false).unwrap();
        assert_eq!(ids(&s), ["3"]);
        // deleted after its last message: gone
        s.clear_chat_until(a, 300, true, false).unwrap();
        assert!(ids(&s).is_empty() && s.get_chat(a).unwrap().is_none());
    }

    #[test]
    fn phone_log_and_member_tags() {
        let s = store();
        let mut c = Call { id: "X".into(), jid: "1@s.whatsapp.net".into(), name: String::new(), ts: 10, missed: true, video: false, from_me: false, secs: 0 };
        s.add_call(&c).unwrap();
        // answered on the phone: no longer a missed call, and still one row
        (c.missed, c.secs) = (false, 60);
        s.sync_call(&c).unwrap();
        let v = s.calls(10).unwrap();
        assert_eq!((v.len(), v[0].missed, v[0].secs), (1, false, 60));
        s.set_member_label("g@g.us", "1@s.whatsapp.net", " Treasurer ").unwrap();
        assert_eq!(s.member_labels("g@g.us")["1@s.whatsapp.net"], "Treasurer");
        s.set_member_label("g@g.us", "1@s.whatsapp.net", "").unwrap();
        assert!(s.member_labels("g@g.us").is_empty());
    }

    #[test]
    fn insert_dedupes_and_counts_unread() {
        let s = store();
        let a = "111@s.whatsapp.net";
        let n = s.insert_messages(&[msg(a, "1", false, 100, "hello"), msg(a, "2", false, 101, "world"), msg(a, "3", true, 102, "mine")], true).unwrap();
        assert_eq!(n, 3);
        // Redelivery of the same ids must not double count.
        assert_eq!(s.insert_messages(&[msg(a, "1", false, 100, "hello")], true).unwrap(), 0);
        let c = s.get_chat(a).unwrap().unwrap();
        assert_eq!(c.last_preview, "mine");
        assert_eq!(c.last_ts, 102);
        // I answered from the phone: nothing before that is unread any more
        assert_eq!(c.unread, 0);
        s.insert_messages(&[msg(a, "4", false, 103, "more"), msg(a, "5", false, 104, "and more")], true).unwrap();
        s.insert_system(a, "left-1", 105, "Dana left").unwrap();
        assert_eq!(s.get_chat(a).unwrap().unwrap().unread, 2);
        // notices can't be read: they must not be sent as read receipts, or take a place among the two
        let ids: Vec<String> = s.unread_incoming(a, 50).unwrap().into_iter().map(|m| m.id).collect();
        assert!(ids.len() == 2 && ids.contains(&"4".to_string()) && ids.contains(&"5".to_string()));
        s.set_unread(a, 0).unwrap();
        assert_eq!(s.get_chat(a).unwrap().unwrap().unread, 0);
    }

    fn status(s: &Store, chat: &str, id: &str) -> i64 {
        s.find_message(chat, id).unwrap().unwrap().status
    }
    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn my_messages_show_how_far_they_got() {
        let s = store();
        let a = "111@s.whatsapp.net";
        // whatever is here was sent: never the clock
        s.insert_messages(&[msg(a, "1", true, 100, "one"), msg(a, "2", true, 200, "two"), msg(a, "3", true, 300, "three")], false).unwrap();
        assert_eq!(status(&s, a, "1"), 1);
        // reading the second means having read the first, but not the third
        assert!(s.receive(a, &ids(&["2"]), a, 3, 210).unwrap());
        assert_eq!((status(&s, a, "1"), status(&s, a, "2"), status(&s, a, "3")), (3, 3, 1));
        // a late "delivered" takes nothing back
        assert!(!s.receive(a, &ids(&["2"]), a, 2, 205).unwrap());
        assert_eq!(status(&s, a, "2"), 3);
        // the receipt came first, then the message
        s.receive(a, &ids(&["9"]), a, 2, 400).unwrap();
        s.insert_messages(&[msg(a, "9", true, 390, "nine")], true).unwrap();
        assert_eq!(status(&s, a, "9"), 2);
        // the phone's history knows more than what's here
        s.insert_messages(&[NewMessage { status: 4, ..msg(a, "3", true, 300, "three") }], false).unwrap();
        assert_eq!(status(&s, a, "3"), 4);
        // someone else's message has no ticks
        s.insert_messages(&[NewMessage { status: 3, ..msg(a, "t", false, 500, "theirs") }], false).unwrap();
        assert_eq!(status(&s, a, "t"), 0);
        // a receipt that names the same person by their other id still finds the message
        assert!(s.receive("777@lid", &ids(&["9"]), "777@lid", 3, 600).unwrap());
        assert_eq!(status(&s, a, "9"), 3);
    }

    #[test]
    fn group_ticks_need_everyone() {
        let s = store();
        let (g, now) = ("1@g.us", chrono::Utc::now().timestamp());
        s.upsert_chat_meta(g, Some("Group"), None, None, None, None).unwrap();
        // four people: me and three others
        s.set_members(g, 4).unwrap();
        s.insert_messages(&[msg(g, "m", true, now, "hi all")], true).unwrap();
        for who in ["a", "b"] {
            assert!(!s.receive(g, &ids(&["m"]), who, 3, now).unwrap());
        }
        assert_eq!(status(&s, g, "m"), 1);
        assert!(s.receive(g, &ids(&["m"]), "c", 2, now).unwrap());
        assert_eq!(status(&s, g, "m"), 2);
        assert!(s.receive(g, &ids(&["m"]), "c", 3, now).unwrap());
        assert_eq!(status(&s, g, "m"), 3);
        // a group whose size becomes known later catches up
        let g2 = "2@g.us";
        s.upsert_chat_meta(g2, Some("Two"), None, None, None, None).unwrap();
        s.insert_messages(&[msg(g2, "n", true, now, "hi")], true).unwrap();
        s.receive(g2, &ids(&["n"]), "a", 3, now).unwrap();
        assert_eq!(status(&s, g2, "n"), 1);
        assert!(s.set_members(g2, 2).unwrap());
        assert_eq!(status(&s, g2, "n"), 3);
        // two ids of one person are one reader
        s.receive(g, &ids(&["k"]), "5@lid", 3, now).unwrap();
        s.receive(g, &ids(&["k"]), "5@s.whatsapp.net", 2, now).unwrap();
        s.merge_lids(&[("5@lid".into(), "5@s.whatsapp.net".into())]).unwrap();
        assert_eq!(s.receipts(g, "k").unwrap().len(), 1);
    }

    #[test]
    fn read_on_the_phone_is_read_here() {
        let s = store();
        let a = "111@s.whatsapp.net";
        let unread = |s: &Store| s.get_chat(a).unwrap().unwrap().unread;
        s.insert_messages(&[msg(a, "1", false, 100, "a"), msg(a, "2", false, 200, "b"), msg(a, "3", false, 300, "c")], true).unwrap();
        assert_eq!(unread(&s), 3);
        // read up to the second there: the third is still new
        s.read_elsewhere(a, &ids(&["2"]), 250).unwrap();
        assert_eq!(unread(&s), 1);
        // the phone's "read" can arrive before the message itself
        s.read_elsewhere(a, &ids(&["4"]), 450).unwrap();
        assert_eq!(unread(&s), 1);
        s.insert_messages(&[msg(a, "4", false, 400, "d")], true).unwrap();
        assert_eq!(unread(&s), 0);
        assert!(s.receipts(a, "4").unwrap().is_empty());
        // "marked as unread" goes away too
        s.set_unread(a, -1).unwrap();
        s.read_until(a, 400).unwrap();
        assert_eq!(unread(&s), 0);
    }

    #[test]
    fn old_clocks_are_put_right_once() {
        let dir = std::env::temp_dir().join(format!("kestrel-test-{}-{}", std::process::id(), rand_suffix()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let (a, g) = ("111@s.whatsapp.net", "1@g.us");
        {
            let s = Store::open(&path).unwrap();
            s.insert_messages(&[msg(a, "1", true, 100, "x"), msg(a, "2", true, 200, "x"), msg(a, "3", false, 300, "x"), msg(a, "4", true, 400, "x"), msg(g, "g", true, 100, "x")], false).unwrap();
            // as an older version left it
            s.with(|c| c.execute_batch("UPDATE messages SET status=0; UPDATE messages SET status=3 WHERE id='1' OR id='g'; UPDATE chats SET unread=5 WHERE jid LIKE '111@%'; PRAGMA user_version=0")).unwrap();
        }
        let s = Store::open(&path).unwrap();
        // read; answered after it, so delivered; the last one is only known to be sent
        assert_eq!((status(&s, a, "1"), status(&s, a, "2"), status(&s, a, "4"), status(&s, g, "g")), (3, 2, 1, 1));
        // I wrote last, so nothing is unread
        assert_eq!(s.get_chat(a).unwrap().unwrap().unread, 0);
        // the phone gets asked once per chat
        assert!(s.take_recheck(a) && !s.take_recheck(a) && s.take_recheck(g));
        // and it isn't done again
        s.with(|c| c.execute("UPDATE messages SET status=0 WHERE id='4'", [])).unwrap();
        drop(s);
        assert_eq!(status(&Store::open(&path).unwrap(), a, "4"), 0);
    }

    /// By hand, on a copy of a real database: KESTREL_TEST_DB=copy.db cargo test old_database -- --ignored --nocapture
    #[test]
    #[ignore]
    fn old_database_is_put_right() {
        let Ok(p) = std::env::var("KESTREL_TEST_DB") else { return };
        let t = std::time::Instant::now();
        let s = Store::open(std::path::Path::new(&p)).unwrap();
        println!("opened in {} ms", t.elapsed().as_millis());
        s.with(|c| {
            for q in [
                "SELECT 'mine, status '||status, COUNT(*) FROM messages WHERE from_me=1 GROUP BY status",
                "SELECT 'mine to people, status '||status, COUNT(*) FROM messages WHERE from_me=1 AND chat_jid NOT LIKE '%@g.us' GROUP BY status",
                "SELECT 'unread chats, '||SUM(unread)||' messages', COUNT(*) FROM chats WHERE unread>0",
                "SELECT 'chats to ask the phone about', COUNT(*) FROM chats WHERE recheck=1",
            ] {
                let mut st = c.prepare(q)?;
                for r in st.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)))? {
                    println!("{:?}", r?);
                }
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_phone_brings_back_what_a_message_lacks() {
        let s = store();
        let a = "111@s.whatsapp.net";
        let mut m = msg(a, "1", false, 100, "photo");
        (m.kind, m.raw) = ("image", b"");
        s.insert_messages(&[m], true).unwrap();
        assert!(s.messages(a, 10, None).unwrap()[0].raw.is_none());
        let mut m = msg(a, "1", false, 100, "photo");
        (m.kind, m.raw) = ("image", b"data");
        s.insert_messages(&[m], false).unwrap();
        let v = s.messages(a, 10, None).unwrap();
        assert_eq!((v.len(), v[0].raw.as_deref()), (1, Some(&b"data"[..])));
        assert_eq!(s.get_chat(a).unwrap().unwrap().unread, 1);
    }

    #[test]
    fn favorites_keep_whatsapps_order() {
        let s = store();
        for (i, j) in ["1@s.whatsapp.net", "2@s.whatsapp.net", "3@g.us"].iter().enumerate() {
            s.insert_messages(&[msg(j, "x", false, i as i64 + 1, "hi")], false).unwrap();
        }
        let f = |a: &str, b: &str| (a.to_string(), b.to_string());
        s.set_favorites(&[f("3@g.us", "3@g.us"), f("9@lid", "1@s.whatsapp.net")]).unwrap();
        let jids = |s: &Store| s.favorite_chats(50).unwrap().into_iter().map(|c| c.jid).collect::<Vec<_>>();
        assert_eq!(jids(&s), ["3@g.us", "1@s.whatsapp.net"]);
        // the list comes whole each time: what isn't in it any more is no favorite
        s.set_favorites(&[f("2@s.whatsapp.net", "2@s.whatsapp.net")]).unwrap();
        assert_eq!(jids(&s), ["2@s.whatsapp.net"]);
        assert_eq!(s.favorites().unwrap().len(), 1);
    }

    #[test]
    fn older_message_does_not_replace_preview() {
        let s = store();
        let a = "111@s.whatsapp.net";
        s.insert_messages(&[msg(a, "2", false, 200, "newest")], false).unwrap();
        s.insert_messages(&[msg(a, "1", false, 100, "older history")], false).unwrap();
        let c = s.get_chat(a).unwrap().unwrap();
        assert_eq!(c.last_preview, "newest");
        assert_eq!(c.last_ts, 200);
    }

    #[test]
    fn chat_names_fall_back_through_contacts() {
        let s = store();
        let a = "972500000000@s.whatsapp.net";
        s.insert_messages(&[msg(a, "1", false, 1, "x")], false).unwrap();
        assert_eq!(s.get_chat(a).unwrap().unwrap().name, "Dana", "falls back to the push name used in the chat");
        s.upsert_contact(a, None, Some("Dani push")).unwrap();
        assert_eq!(s.get_chat(a).unwrap().unwrap().name, "Dani push");
        s.upsert_contact(a, Some("Dani Saved"), None).unwrap();
        assert_eq!(s.get_chat(a).unwrap().unwrap().name, "Dani Saved");
        // An empty push name must not wipe the saved name.
        s.upsert_contact(a, None, Some("")).unwrap();
        assert_eq!(s.list_chats("saved", false, false, 10).unwrap().len(), 1);
    }

    #[test]
    fn full_text_search_prefix_and_hebrew() {
        let s = store();
        let a = "1@s.whatsapp.net";
        let g = "2@g.us";
        s.insert_messages(&[msg(a, "1", false, 1, "Let's schedule the meeting tomorrow"), msg(g, "2", false, 2, "נפגשים מחר בשמונה"), msg(a, "3", false, 3, "unrelated")], true).unwrap();
        assert_eq!(s.search("meet", None, 10).unwrap().len(), 1);
        assert_eq!(s.search("מחר", None, 10).unwrap()[0].chat_jid, g);
        assert_eq!(s.search("meet", Some(g), 10).unwrap().len(), 0);
        assert!(s.search("\"", None, 10).is_ok(), "quotes must not break the FTS query");
        assert_eq!(s.list_chats("", false, true, 10).unwrap().len(), 1, "groups filter");
        assert_eq!(s.list_chats("", true, false, 10).unwrap().len(), 2, "unread filter");
    }

    #[test]
    fn lid_chats_merge_into_phone_identity() {
        let s = store();
        let lid = "555000111@lid";
        let pn = "972501111111@s.whatsapp.net";
        s.upsert_contact(pn, Some("Maya Cohen"), None).unwrap();
        s.insert_messages(&[msg(lid, "1", false, 10, "from lid chat")], true).unwrap();
        s.insert_messages(&[msg(pn, "2", false, 20, "from pn chat")], true).unwrap();
        assert_eq!(s.get_chat(lid).unwrap().unwrap().name, "Dana", "falls back to the sender's push name");
        s.merge_lids(&[(lid.into(), pn.into())]).unwrap();
        assert!(s.get_chat(lid).unwrap().is_none());
        let c = s.get_chat(pn).unwrap().unwrap();
        assert_eq!(c.name, "Maya Cohen");
        assert_eq!(c.unread, 2);
        assert_eq!(s.messages(pn, 10, None).unwrap().len(), 2);
        assert_eq!(s.messages(pn, 10, None).unwrap()[0].sender, pn, "senders are remapped too");
        assert_eq!(s.messages(pn, 10, None).unwrap()[0].sender_name, "Maya Cohen", "saved name wins over push name");
        assert!(s.unresolved_lids().unwrap().is_empty());
        assert_eq!(s.search("lid", None, 5).unwrap().len(), 1, "FTS still finds moved messages");
    }

    #[test]
    fn unknown_ids_never_show_raw_numbers() {
        let s = store();
        s.upsert_chat_meta("123456789@lid", None, Some(1), None, None, None).unwrap();
        s.upsert_chat_meta("972500000000@s.whatsapp.net", None, Some(1), None, None, None).unwrap();
        assert_eq!(s.get_chat("123456789@lid").unwrap().unwrap().name, "Unknown contact");
        assert_eq!(s.get_chat("972500000000@s.whatsapp.net").unwrap().unwrap().name, "+972500000000");
    }

    #[test]
    fn paging_returns_oldest_first() {
        let s = store();
        let a = "1@s.whatsapp.net";
        let ids: Vec<String> = (0..10).map(|i| i.to_string()).collect();
        let msgs: Vec<_> = ids.iter().enumerate().map(|(i, id)| msg(a, id, false, i as i64, "m")).collect();
        s.insert_messages(&msgs, false).unwrap();
        let page = s.messages(a, 3, None).unwrap();
        assert_eq!(page.iter().map(|m| m.ts).collect::<Vec<_>>(), vec![7, 8, 9]);
        let older = s.messages(a, 3, Some(7)).unwrap();
        assert_eq!(older.iter().map(|m| m.ts).collect::<Vec<_>>(), vec![4, 5, 6]);
        assert_eq!(s.messages_since(8, None, 10).unwrap().len(), 1);
    }
}
