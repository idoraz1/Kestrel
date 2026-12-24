//! Your own tools around a chat: quick replies ("/hours"), message boxes with options, and a
//! card per chat with a private note, a stage on the board and reminders. All of it stays in
//! desk.json on this PC. Nothing here is ever sent, except a reply or a box when you send it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{RwLock, RwLockReadGuard};

use anyhow::Result;
use chrono::Timelike;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::core::Core;

/// A value kept in one JSON file, written whenever it changes.
pub struct Saved<T> {
    path: PathBuf,
    /// There was no file, or not one that could be read, so this began empty.
    pub fresh: bool,
    data: RwLock<T>,
}

impl<T: Serialize + DeserializeOwned + Default> Saved<T> {
    pub fn open(path: PathBuf) -> Self {
        let mut fresh = false;
        let data = match std::fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|e| {
                fresh = true;
                // Never write an empty file over one we couldn't read: keep it beside the new one.
                log::error!("reading {}: {e}", path.display());
                let _ = std::fs::copy(&path, path.with_extension("unreadable.json"));
                T::default()
            }),
            Err(_) => {
                fresh = true;
                T::default()
            }
        };
        Self { path, fresh, data: RwLock::new(data) }
    }

    pub fn get(&self) -> RwLockReadGuard<'_, T> {
        self.data.read().unwrap_or_else(|p| p.into_inner())
    }

    pub fn change<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut d = self.data.write().unwrap_or_else(|p| p.into_inner());
        let r = f(&mut d);
        if let Err(e) = self.save(&d) {
            log::error!("saving {}: {e}", self.path.display());
        }
        r
    }

    fn save(&self, d: &T) -> Result<()> {
        // through a second file, so a crash half way never leaves a broken one
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(d)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

/// A saved answer, typed as "/shortcut".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickReply {
    pub id: u64,
    pub shortcut: String,
    pub text: String,
    /// A file sent along with it (a path on this PC), or "".
    pub file: String,
    /// How often it was used, so the ones you need come first.
    pub used: u32,
}

/// How a box with options reaches the other person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoxStyle {
    /// The text, then a WhatsApp poll they tap. Works for everyone.
    #[default]
    Poll,
    /// One message with numbered options; they answer with the number.
    Numbers,
    /// WhatsApp Business buttons. Not meant for personal numbers, so off unless allowed.
    Buttons,
}

/// A message laid out as a box: title, text, small print and options to choose from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxMsg {
    pub id: u64,
    pub name: String,
    pub title: String,
    pub body: String,
    pub footer: String,
    pub options: Vec<String>,
    pub style: BoxStyle,
}

const KEYCAPS: [&str; 10] = ["1️⃣", "2️⃣", "3️⃣", "4️⃣", "5️⃣", "6️⃣", "7️⃣", "8️⃣", "9️⃣", "🔟"];

impl BoxMsg {
    /// Most options a style can carry: WhatsApp allows 12 in a poll and 3 buttons.
    pub fn limit(style: BoxStyle) -> usize {
        match style {
            BoxStyle::Poll => 12,
            BoxStyle::Numbers => 10,
            BoxStyle::Buttons => 3,
        }
    }

    pub fn picks(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for o in self.options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()) {
            if !seen.iter().any(|s| s == o) {
                seen.push(o.to_string());
            }
        }
        seen.truncate(Self::limit(self.style));
        seen
    }

    /// Why it can't be sent yet, if so.
    pub fn problem(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() && self.body.trim().is_empty() {
            return Some("Write a title or a text first.");
        }
        if self.style == BoxStyle::Poll && self.picks().len() == 1 {
            return Some("A poll needs at least two different options.");
        }
        None
    }

    /// The words of the box in WhatsApp's own formatting. `numbered`: with the options.
    pub fn text(&self, numbered: bool) -> String {
        let mut parts = Vec::new();
        if !self.title.trim().is_empty() {
            parts.push(format!("*{}*", self.title.trim()));
        }
        if !self.body.trim().is_empty() {
            parts.push(self.body.trim().to_string());
        }
        if numbered {
            let list: Vec<String> = self.picks().iter().enumerate().map(|(i, o)| format!("{} {o}", KEYCAPS[i])).collect();
            if !list.is_empty() {
                parts.push(list.join("\n"));
            }
        }
        if !self.footer.trim().is_empty() {
            parts.push(format!("_{}_", self.footer.trim()));
        }
        parts.join("\n\n")
    }

    /// As a poll: the message before it (if any), and the poll's question.
    pub fn poll_parts(&self) -> (Option<String>, String) {
        let (t, b, f) = (self.title.trim(), self.body.trim(), self.footer.trim());
        // short enough: everything goes in the poll itself
        let one = [t, b].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n");
        if f.is_empty() && one.chars().count() <= 200 {
            return (None, one);
        }
        let q = if t.is_empty() { b.lines().next().unwrap_or("").to_string() } else { t.to_string() };
        (Some(self.text(false)), q.chars().take(200).collect())
    }

}

/// A chat where the last word is theirs, from the last 30 days: worth answering.
pub fn needs_reply(c: &crate::store::Chat, now: i64) -> bool {
    let person = c.jid.ends_with("@s.whatsapp.net") || c.jid.ends_with("@lid");
    person && c.last_status == 0 && !c.last_preview.is_empty() && !c.blocked && !c.is_muted() && !c.archived && !c.locked && now - c.last_ts < 30 * 86400
}

/// Which of `options` an answer means: its number, its text, or the only one it starts.
pub fn pick(options: &[String], answer: &str) -> Option<usize> {
    let a = answer.trim().trim_matches(|c: char| c == '.' || c == ')' || c == '!' || c == '"').to_lowercase();
    if a.is_empty() {
        return None;
    }
    // "2", "2." and the keycap emoji
    let digits: String = a.chars().filter(|c| *c != '\u{fe0f}' && *c != '\u{20e3}').collect();
    if a == "🔟" && options.len() >= 10 {
        return Some(9);
    }
    if let Ok(n) = digits.parse::<usize>() {
        if (1..=options.len()).contains(&n) {
            return Some(n - 1);
        }
    }
    let low: Vec<String> = options.iter().map(|o| o.trim().to_lowercase()).collect();
    if let Some(i) = low.iter().position(|o| *o == a) {
        return Some(i);
    }
    if a.chars().count() < 2 {
        return None;
    }
    let near: Vec<usize> = (0..low.len()).filter(|i| low[*i].starts_with(&a) || a.contains(low[*i].as_str())).collect();
    (near.len() == 1).then(|| near[0])
}

/// What you keep about one chat.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub note: String,
    /// Its column on the board ("" = not on it), and when it moved there.
    pub stage: String,
    pub since: i64,
    /// Things flows learned: "email" → "…".
    pub facts: BTreeMap<String, String>,
}

impl Card {
    fn is_empty(&self) -> bool {
        self.note.trim().is_empty() && self.stage.is_empty() && self.facts.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reminder {
    pub id: u64,
    pub chat: String,
    pub chat_name: String,
    pub text: String,
    /// Unix seconds.
    pub at: i64,
    pub made: i64,
    /// Forget it if they write before then.
    pub unless_reply: bool,
    /// It came up and waits for you to tick it off.
    pub due: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Desk {
    pub quick: Vec<QuickReply>,
    pub boxes: Vec<BoxMsg>,
    pub cards: BTreeMap<String, Card>,
    pub stages: Vec<String>,
    pub reminders: Vec<Reminder>,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            quick: Vec::new(),
            boxes: Vec::new(),
            cards: BTreeMap::new(),
            stages: ["New", "In progress", "Waiting for them", "Done"].map(String::from).to_vec(),
            reminders: Vec::new(),
        }
    }
}

impl Desk {
    pub fn card(&self, chat: &str) -> Card {
        self.cards.get(chat).cloned().unwrap_or_default()
    }

    pub fn edit_card(&mut self, chat: &str, f: impl FnOnce(&mut Card)) {
        let c = self.cards.entry(chat.to_string()).or_default();
        f(c);
        if c.is_empty() {
            self.cards.remove(chat);
        }
    }

    /// Put a chat in a column (making the column if it's new), or take it off the board with "".
    pub fn set_stage(&mut self, chat: &str, stage: &str) {
        let stage = stage.trim().to_string();
        if !stage.is_empty() && !self.stages.contains(&stage) {
            self.stages.push(stage.clone());
        }
        self.edit_card(chat, |c| {
            if c.stage != stage {
                c.stage = stage;
                c.since = chrono::Utc::now().timestamp();
            }
        });
    }

    pub fn rename_stage(&mut self, from: &str, to: &str) {
        let to = to.trim();
        if to.is_empty() || self.stages.iter().any(|s| s == to) {
            return;
        }
        self.stages.iter_mut().filter(|s| *s == from).for_each(|s| *s = to.to_string());
        self.cards.values_mut().filter(|c| c.stage == from).for_each(|c| c.stage = to.to_string());
    }

    /// Remove a column. Its chats leave the board (their notes stay).
    pub fn remove_stage(&mut self, name: &str) {
        self.stages.retain(|s| s != name);
        self.cards.values_mut().filter(|c| c.stage == name).for_each(|c| c.stage.clear());
        self.cards.retain(|_, c| !c.is_empty());
    }

    pub fn add_quick(&mut self, mut q: QuickReply) -> u64 {
        q.shortcut = shortcut(&q.shortcut);
        if q.id == 0 {
            q.id = crate::automation::next_id();
        }
        let id = q.id;
        match self.quick.iter_mut().find(|x| x.id == id) {
            Some(x) => *x = q,
            None => self.quick.push(q),
        }
        id
    }

    pub fn add_box(&mut self, mut b: BoxMsg) -> u64 {
        if b.id == 0 {
            b.id = crate::automation::next_id();
        }
        let id = b.id;
        match self.boxes.iter_mut().find(|x| x.id == id) {
            Some(x) => *x = b,
            None => self.boxes.push(b),
        }
        id
    }
}

/// A shortcut is one word: no slash and no spaces.
pub fn shortcut(s: &str) -> String {
    s.trim().trim_start_matches('/').split_whitespace().collect::<Vec<_>>().join("-").to_lowercase()
}

/// Quick replies for what was typed after "/": by shortcut first, then by their words.
pub fn matching(all: &[QuickReply], typed: &str) -> Vec<QuickReply> {
    let q = typed.trim().to_lowercase();
    let mut hits: Vec<(u8, &QuickReply)> = all
        .iter()
        .filter_map(|r| {
            let s = r.shortcut.to_lowercase();
            let rank = if s.starts_with(&q) {
                0
            } else if s.contains(&q) {
                1
            } else if q.chars().count() >= 2 && r.text.to_lowercase().contains(&q) {
                2
            } else {
                return None;
            };
            Some((rank, r))
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.used.cmp(&a.1.used)).then(a.1.shortcut.cmp(&b.1.shortcut)));
    hits.into_iter().map(|(_, r)| r.clone()).collect()
}

/// Quick replies whose shortcut (or a word in it) appears in a message you got, best first:
/// "what are your hours?" offers /hours. Nothing leaves the PC for this.
pub fn suggest(all: &[QuickReply], message: &str) -> Vec<QuickReply> {
    let words: Vec<String> = message.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(str::to_string).collect();
    let mut hits: Vec<(usize, &QuickReply)> = all
        .iter()
        .filter_map(|r| {
            let keys: Vec<String> = r.shortcut.to_lowercase().split(['-', '_']).filter(|k| k.chars().count() >= 3).map(str::to_string).collect();
            // "price" also answers "prices"; Hebrew puts letters like ה and ב in front
            let n = keys.iter().filter(|k| words.iter().any(|w| w == *k || (w.contains(k.as_str()) && w.chars().count() <= k.chars().count() + 2))).count();
            (n > 0).then_some((n, r))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.used.cmp(&a.1.used)));
    hits.into_iter().map(|(_, r)| r.clone()).collect()
}

/// The names `fill` knows, with what they turn into (shown in the editors).
pub const FIELDS: [(&str, &str); 6] = [
    ("{name}", "First name"),
    ("{full name}", "Full name"),
    ("{phone}", "Phone number"),
    ("{date}", "Today's date"),
    ("{time}", "The time now"),
    ("{greeting}", "Good morning, Good evening…"),
];

/// Put real values in the fields of a saved text. Unknown {words} stay as they are.
pub fn fill(text: &str, core: &Core, jid: &str) -> String {
    let card = core.desk.get().card(jid);
    expand(text, &core.display_name(jid), &phone_of(jid), core.cfg().language == "he", &|k| card.facts.get(k).cloned())
}

pub fn phone_of(jid: &str) -> String {
    jid.strip_suffix("@s.whatsapp.net").map(|p| format!("+{p}")).unwrap_or_default()
}

/// Fill a text's {fields}. `more` knows the saved answers. In one pass, so an answer that has
/// braces in it is only ever text.
pub fn expand(text: &str, name: &str, phone: &str, hebrew: bool, more: &dyn Fn(&str) -> Option<String>) -> String {
    let now = crate::clock::now();
    // a chat without a saved name shows its number: "Hi +972…" would look odd
    let name = if name.chars().any(char::is_alphabetic) { name } else { "" };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let key = rest[1..].find(['{', '}', '\n']).filter(|n| rest[1 + n..].starts_with('}')).map(|n| &rest[1..1 + n]);
        // an answer someone gave wins: "what's your name?" may be saved as {name}
        let value = key.and_then(|k| {
            Some(match k {
                k if more(k).is_some() => return more(k),
                "name" => name.split_whitespace().next().unwrap_or("").to_string(),
                "full name" => name.to_string(),
                "phone" => phone.to_string(),
                "date" => now.format("%d/%m/%Y").to_string(),
                "time" => now.format("%H:%M").to_string(),
                "greeting" => match (now.hour(), hebrew) {
                    (5..=11, false) => "Good morning",
                    (12..=17, false) => "Good afternoon",
                    (_, false) => "Good evening",
                    (5..=11, true) => "בוקר טוב",
                    (12..=17, true) => "צהריים טובים",
                    (_, true) => "ערב טוב",
                }
                .to_string(),
                _ => return None,
            })
        });
        match (value, key) {
            (Some(v), Some(k)) => {
                // "Hi {name}!" without a name is "Hi!"
                if v.is_empty() && out.ends_with(' ') {
                    out.pop();
                }
                out.push_str(&v);
                rest = &rest[k.len() + 2..];
            }
            _ => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Reminders whose time came. Marks them, and drops the ones they answered in the meantime.
pub fn due(core: &Core, now: i64) -> Vec<Reminder> {
    let ready: Vec<Reminder> = core.desk.get().reminders.iter().filter(|r| !r.due && r.at <= now).cloned().collect();
    if ready.is_empty() {
        return ready;
    }
    let answered = |r: &Reminder| r.unless_reply && core.store.messages_since(r.made, Some(&r.chat), 200).unwrap_or_default().iter().any(|m| !m.from_me && m.kind != "system");
    let (gone, show): (Vec<_>, Vec<_>) = ready.into_iter().partition(|r| answered(r));
    if crate::web::is_server() {
        // your PC marks them when it shows them; the web page says it once
        static SAID: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
        let mut said = SAID.lock().unwrap_or_else(|p| p.into_inner());
        if !gone.is_empty() {
            core.desk.change(|d| d.reminders.retain(|r| !gone.iter().any(|g| g.id == r.id)));
        }
        let new: Vec<Reminder> = show.into_iter().filter(|r| !said.contains(&r.id)).collect();
        said.extend(new.iter().map(|r| r.id));
        return new;
    }
    core.desk.change(|d| {
        d.reminders.retain(|r| !gone.iter().any(|g| g.id == r.id));
        d.reminders.iter_mut().filter(|r| show.iter().any(|s| s.id == r.id)).for_each(|r| r.due = true);
    });
    show
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick(s: &str, t: &str) -> QuickReply {
        QuickReply { shortcut: s.into(), text: t.into(), ..Default::default() }
    }

    #[test]
    fn quick_replies_are_found_by_shortcut_and_words() {
        let all = [quick("hours", "We're open 9 to 6"), quick("price-list", "Our prices"), quick("bye", "Thanks for your hours of patience"), quick("מחיר", "המחיר הוא")];
        let names = |v: Vec<QuickReply>| v.into_iter().map(|q| q.shortcut).collect::<Vec<_>>();
        assert_eq!(names(matching(&all, "ho")), ["hours", "bye"], "the shortcut comes before the text");
        assert_eq!(matching(&all, "").len(), 4, "a bare / shows them all");
        assert_eq!(names(suggest(&all, "Hi! What are your opening hours?")), ["hours"]);
        assert_eq!(names(suggest(&all, "can I get the prices")), ["price-list"]);
        assert_eq!(names(suggest(&all, "מה המחיר?")), ["מחיר"]);
        assert!(suggest(&all, "see you tomorrow").is_empty());
        assert_eq!(shortcut(" /Opening Hours "), "opening-hours");
    }

    #[test]
    fn answers_find_their_option() {
        let o = ["Prices", "Opening hours", "Talk to a person"].map(String::from).to_vec();
        for (a, want) in [("2", Some(1)), ("2️⃣", Some(1)), ("3.", Some(2)), ("prices", Some(0)), ("opening", Some(1)), ("Talk to a person please", Some(2)), ("4", None), ("hello", None), ("", None), ("o", None)] {
            assert_eq!(pick(&o, a), want, "{a:?}");
        }
        // two options start the same way: ask again rather than guess
        assert_eq!(pick(&["Blue shirt".into(), "Blue pants".into()], "blue"), None);
    }

    #[test]
    fn boxes_become_messages() {
        let mut b = BoxMsg { title: "How can we help?".into(), body: "Choose one:".into(), footer: "Sun–Thu 9–18".into(), options: vec!["Prices".into(), " Prices ".into(), "".into(), "Hours".into()], ..Default::default() };
        assert_eq!(b.picks(), ["Prices", "Hours"], "no doubles, no blanks");
        assert_eq!(b.text(true), "*How can we help?*\n\nChoose one:\n\n1️⃣ Prices\n2️⃣ Hours\n\n_Sun–Thu 9–18_");
        let (before, q) = b.poll_parts();
        assert!(before.unwrap().contains("_Sun–Thu 9–18_"));
        assert_eq!(q, "How can we help?");
        b.footer.clear();
        assert_eq!(b.poll_parts(), (None, "How can we help?\nChoose one:".into()));
        assert_eq!(b.problem(), None);
        b.options.truncate(1);
        assert!(b.problem().is_some(), "a poll with one option");
        b.style = BoxStyle::Numbers;
        assert_eq!(b.problem(), None);
    }

    #[test]
    fn fields_are_filled() {
        let none = |t: &str, name: &str, phone: &str| expand(t, name, phone, false, &|_| None);
        assert_eq!(none("Hi {name}!", "Dana Levi", ""), "Hi Dana!");
        assert_eq!(none("Hi {name}!", "+972 50-000-0000", ""), "Hi!", "a number isn't a name");
        assert_eq!(none("{full name} {phone} {other} { {", "Dana Levi", "+1"), "Dana Levi +1 {other} { {");
        let sly = |k: &str| (k == "city").then(|| "{phone}".to_string());
        assert_eq!(expand("From {city}", "Dana", "+1", false, &sly), "From {phone}", "an answer is only text");
    }

    #[test]
    fn the_board_keeps_notes_when_a_column_goes() {
        let mut d = Desk::default();
        d.set_stage("a", "New");
        d.set_stage("b", "VIP");
        assert!(d.stages.contains(&"VIP".to_string()));
        d.edit_card("b", |c| c.note = "likes tea".into());
        d.rename_stage("VIP", "Best");
        assert_eq!(d.card("b").stage, "Best");
        d.remove_stage("Best");
        d.remove_stage("New");
        assert_eq!(d.card("b").note, "likes tea");
        assert!(!d.cards.contains_key("a"), "nothing left to keep about a");
    }

    #[test]
    fn a_broken_file_is_kept_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("kestrel-desk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("desk.json");
        std::fs::write(&p, "{ not json").unwrap();
        let s: Saved<Desk> = Saved::open(p.clone());
        s.change(|d| d.set_stage("a", "New"));
        assert_eq!(std::fs::read_to_string(dir.join("desk.unreadable.json")).unwrap(), "{ not json");
        let again: Saved<Desk> = Saved::open(p);
        assert_eq!(again.get().card("a").stage, "New");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
