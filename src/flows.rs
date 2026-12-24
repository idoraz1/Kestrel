//! Flows: what to say and do, step by step, when someone writes. This file is the part without
//! any WhatsApp in it: the blocks, and the machine that walks through them. `flowrun.rs` feeds
//! it real messages and does what it says; the "Try it" chat in the editor feeds it yours.

use std::collections::{BTreeMap, HashSet};

use chrono::{Datelike, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};

use crate::desk::{BoxMsg, BoxStyle, expand, pick};

/// Blocks one run may go through, so a flow that jumps in circles ends.
pub const MAX_STEPS: u32 = 120;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flow {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    pub trigger: Trigger,
    /// "private" (one-to-one chats), "all" (also groups) or "chats" (only `chats`).
    pub scope: String,
    pub chats: Vec<String>,
    /// Hours before the same chat can start it again. 0 = every time, `ONCE` = never again.
    pub again_hours: u32,
    /// Stop when you answer the chat yourself.
    pub stop_on_me: bool,
    /// Send without waiting for approval, whatever the agent mode. Only the app's own editor
    /// sets this: a flow an agent wrote or changed always follows the agent mode.
    pub trusted: bool,
    pub steps: Vec<Step>,
}

pub const ONCE: u32 = u32::MAX;

impl Default for Flow {
    fn default() -> Self {
        Self { id: 0, name: String::new(), enabled: false, trigger: Trigger::default(), scope: "private".into(), chats: Vec::new(), again_hours: 12, stop_on_me: true, trusted: false, steps: Vec::new() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum Trigger {
    /// Any message.
    #[default]
    Any,
    /// A message with one of these words.
    Keywords {
        #[serde(default)]
        words: Vec<String>,
    },
    /// Their first message ever, or the first after this many quiet days (0 = only ever).
    First {
        #[serde(default)]
        days: u32,
    },
    MissedCall,
    /// Only when you, an agent or another flow starts it.
    Manual,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default)]
    pub id: u64,
    #[serde(flatten)]
    pub kind: Kind,
}

/// One option of a menu, and what happens when they choose it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Way {
    pub text: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Case {
    pub test: Test,
    pub steps: Vec<Step>,
}

/// What an answer must look like.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    #[default]
    Text,
    Number,
    Email,
    Phone,
    Date,
    YesNo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "if", rename_all = "snake_case")]
pub enum Test {
    /// Their last message has one of these words.
    Says {
        #[serde(default)]
        words: Vec<String>,
    },
    /// A saved answer. `op`: is, not, has, more, less, empty, filled.
    Answer {
        #[serde(default)]
        name: String,
        #[serde(default)]
        op: String,
        #[serde(default)]
        value: String,
    },
    /// They're in your contacts.
    Saved,
    /// The chat is in this column of the board.
    Stage {
        #[serde(default)]
        stage: String,
    },
    /// The chat is in this WhatsApp list.
    InList {
        #[serde(default)]
        list: String,
    },
    /// Nobody has touched this PC for 10 minutes.
    Away,
}

impl Default for Test {
    fn default() -> Self {
        Test::Says { words: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Kind {
    Message {
        #[serde(default)]
        text: String,
    },
    /// A message box with options, and what each one leads to.
    Menu {
        #[serde(default)]
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        footer: String,
        #[serde(default)]
        style: BoxStyle,
        #[serde(default)]
        ways: Vec<Way>,
        /// Said once when the answer isn't one of the options.
        #[serde(default)]
        again: String,
        /// When it still isn't.
        #[serde(default)]
        other: Vec<Step>,
        /// Keep the choice under this name.
        #[serde(default)]
        save: String,
    },
    File {
        #[serde(default)]
        path: String,
        #[serde(default)]
        caption: String,
    },
    /// Ask, wait for the answer and keep it as {save}.
    Ask {
        #[serde(default)]
        question: String,
        #[serde(default)]
        save: String,
        #[serde(default)]
        check: Check,
        #[serde(default)]
        again: String,
    },
    If {
        #[serde(default)]
        cases: Vec<Case>,
        #[serde(default)]
        other: Vec<Step>,
    },
    Hours {
        #[serde(default)]
        from: u32,
        #[serde(default)]
        to: u32,
        /// Open days, 0 = Sunday.
        #[serde(default)]
        days: Vec<u32>,
        #[serde(default)]
        open: Vec<Step>,
        #[serde(default)]
        closed: Vec<Step>,
    },
    Wait {
        #[serde(default)]
        minutes: u32,
        /// For follow-ups: the flow ends if they write in the meantime.
        #[serde(default)]
        stop_if_reply: bool,
    },
    /// Claude answers, for up to `turns` messages.
    Claude {
        #[serde(default)]
        instructions: String,
        #[serde(default)]
        turns: u32,
        /// When they want a person, or Claude can't help.
        #[serde(default)]
        person: Vec<Step>,
    },
    List {
        #[serde(default)]
        list: String,
        #[serde(default)]
        remove: bool,
    },
    Stage {
        #[serde(default)]
        stage: String,
    },
    Note {
        #[serde(default)]
        text: String,
    },
    Set {
        #[serde(default)]
        name: String,
        #[serde(default)]
        value: String,
    },
    Remind {
        #[serde(default)]
        minutes: u32,
        #[serde(default)]
        text: String,
        #[serde(default)]
        unless_reply: bool,
    },
    Notify {
        #[serde(default)]
        text: String,
    },
    React {
        #[serde(default)]
        emoji: String,
    },
    Read,
    Http {
        #[serde(default)]
        url: String,
        /// Sent as JSON when it isn't empty (then it's a POST).
        #[serde(default)]
        body: String,
        /// Keep the answer under this name…
        #[serde(default)]
        save: String,
        /// …or only this part of a JSON answer, like "order.status".
        #[serde(default)]
        part: String,
    },
    Jump {
        #[serde(default)]
        to: u64,
    },
    RunFlow {
        #[serde(default)]
        flow: u64,
    },
    /// Tell you, and leave the chat to you.
    HandOver {
        #[serde(default)]
        text: String,
    },
    Stop,
}

impl Default for Kind {
    fn default() -> Self {
        Kind::Message { text: String::new() }
    }
}

impl Kind {
    /// The branches under this block, in order.
    pub fn branches(&self) -> Vec<&Vec<Step>> {
        match self {
            Kind::Menu { ways, other, .. } if !ways.is_empty() => ways.iter().map(|w| &w.steps).chain([other]).collect(),
            Kind::If { cases, other } => cases.iter().map(|c| &c.steps).chain([other]).collect(),
            Kind::Hours { open, closed, .. } => vec![open, closed],
            Kind::Claude { person, .. } => vec![person],
            _ => Vec::new(),
        }
    }

    pub fn branches_mut(&mut self) -> Vec<&mut Vec<Step>> {
        match self {
            Kind::Menu { ways, other, .. } if !ways.is_empty() => ways.iter_mut().map(|w| &mut w.steps).chain([other]).collect(),
            Kind::If { cases, other } => cases.iter_mut().map(|c| &mut c.steps).chain([other]).collect(),
            Kind::Hours { open, closed, .. } => vec![open, closed],
            Kind::Claude { person, .. } => vec![person],
            _ => Vec::new(),
        }
    }

    /// What's missing before it can run.
    fn problem(&self) -> Option<&'static str> {
        let no = |s: &str| s.trim().is_empty();
        match self {
            Kind::Message { text } if no(text) => Some("Write the message."),
            Kind::Menu { title, body, .. } if no(title) && no(body) => Some("Write a title or a text."),
            Kind::Menu { ways, style: BoxStyle::Poll, .. } if ways.iter().filter(|w| !no(&w.text)).count() == 1 => Some("Add a second option."),
            Kind::Menu { ways, .. } if ways.iter().any(|w| no(&w.text) && !w.steps.is_empty()) => Some("An option has no text."),
            Kind::File { path, .. } if no(path) => Some("Choose a file."),
            Kind::File { path, .. } if !crate::sync::file(path).exists() => Some("This file isn't there any more."),
            Kind::Ask { question, .. } if no(question) => Some("Write the question."),
            Kind::Ask { save, .. } if no(save) => Some("Name the answer, so later blocks can use it."),
            Kind::If { cases, .. } if cases.is_empty() => Some("Add a condition."),
            Kind::Claude { instructions, .. } if no(instructions) => Some("Tell Claude how to answer."),
            Kind::List { list, .. } if no(list) => Some("Choose a list."),
            Kind::Stage { stage } if no(stage) => Some("Choose a column."),
            Kind::Note { text } | Kind::Remind { text, .. } if no(text) => Some("Write the text."),
            Kind::Set { name, .. } if no(name) => Some("Name the answer."),
            Kind::React { emoji } if no(emoji) => Some("Choose an emoji."),
            Kind::Http { url, .. } if !url.starts_with("https://") && !url.starts_with("http://") => Some("The address must start with https://"),
            Kind::Jump { to: 0 } => Some("Choose where to go."),
            Kind::RunFlow { flow: 0 } => Some("Choose a flow."),
            _ => None,
        }
    }
}

pub fn find(steps: &[Step], id: u64) -> Option<&Step> {
    steps.iter().find_map(|s| if s.id == id { Some(s) } else { s.kind.branches().into_iter().find_map(|b| find(b, id)) })
}

/// The list a block is in, and its place there.
pub fn place(steps: &mut Vec<Step>, id: u64) -> Option<(&mut Vec<Step>, usize)> {
    if let Some(i) = steps.iter().position(|s| s.id == id) {
        return Some((steps, i));
    }
    steps.iter_mut().find_map(|s| s.kind.branches_mut().into_iter().find_map(|b| place(b, id)))
}

/// The block after this one: the next in its list, or the one after the block it branched from.
fn follow(steps: &[Step], id: u64, after: Option<u64>) -> Option<Option<u64>> {
    steps.iter().enumerate().find_map(|(i, s)| {
        let next = steps.get(i + 1).map(|n| n.id).or(after);
        if s.id == id { Some(next) } else { s.kind.branches().into_iter().find_map(|b| follow(b, id, next)) }
    })
}

pub fn walk<'a>(steps: &'a [Step], f: &mut impl FnMut(&'a Step)) {
    for s in steps {
        f(s);
        s.kind.branches().into_iter().for_each(|b| walk(b, f));
    }
}

impl Flow {
    /// Give every block its own id (new blocks have 0; a copy repeats them).
    pub fn fix_ids(&mut self) {
        fn go(steps: &mut [Step], seen: &mut HashSet<u64>, next: &mut u64) {
            for s in steps {
                if s.id == 0 || !seen.insert(s.id) {
                    while seen.contains(next) {
                        *next += 1;
                    }
                    s.id = *next;
                    seen.insert(s.id);
                }
                s.kind.branches_mut().into_iter().for_each(|b| go(b, seen, next));
            }
        }
        let mut top = 0;
        walk(&self.steps, &mut |s| top = top.max(s.id));
        go(&mut self.steps, &mut HashSet::new(), &mut (top + 1));
    }

    /// Everything that keeps it from working: (block id, 0 = the start; what's wrong).
    pub fn problems(&self) -> Vec<(u64, &'static str)> {
        let mut out = Vec::new();
        if let Trigger::Keywords { words } = &self.trigger {
            if words.iter().all(|w| w.trim().is_empty()) {
                out.push((0, "Add a word that starts it."));
            }
        }
        if self.scope == "chats" && self.chats.is_empty() {
            out.push((0, "Choose the chats it works in."));
        }
        if self.steps.is_empty() {
            out.push((0, "Add the first block."));
        }
        walk(&self.steps, &mut |s| {
            if let Some(p) = s.kind.problem() {
                out.push((s.id, p));
            }
            if matches!(s.kind, Kind::Jump { to } if to != 0 && find(&self.steps, to).is_none()) {
                out.push((s.id, "The block it goes to was deleted."));
            }
        });
        out
    }

    /// The names answers are saved under, for the "{name}" buttons.
    pub fn answers(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        walk(&self.steps, &mut |s| {
            if let Kind::Ask { save: n, .. } | Kind::Menu { save: n, .. } | Kind::Set { name: n, .. } | Kind::Http { save: n, .. } = &s.kind {
                let n = n.trim();
                if !n.is_empty() && !v.iter().any(|x| x == n) {
                    v.push(n.to_string());
                }
            }
        });
        v
    }

    pub fn count(&self) -> usize {
        let mut n = 0;
        walk(&self.steps, &mut |_| n += 1);
        n
    }
}

/// Does a message have one of these words? Short ones must stand alone: "hi" isn't in "this".
pub fn says(text: &str, words: &[String]) -> bool {
    let t = text.to_lowercase();
    let alone: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).collect();
    words.iter().map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).any(|w| {
        if w.chars().count() <= 3 && w.chars().all(char::is_alphanumeric) { alone.contains(&w.as_str()) } else { t.contains(&w) }
    })
}

impl Check {
    /// The answer in a tidy form, or None when it isn't one.
    pub fn read(self, s: &str) -> Option<String> {
        let t = s.trim();
        if t.is_empty() {
            return None;
        }
        match self {
            Check::Text => Some(t.to_string()),
            Check::Number => {
                let n: String = t.chars().filter(|c| !matches!(c, ',' | ' ' | '₪' | '$' | '€')).collect();
                n.parse::<f64>().ok().filter(|x| x.is_finite()).map(|_| n)
            }
            Check::Email => {
                let w = t.split_whitespace().find(|w| w.contains('@'))?.trim_matches(|c: char| matches!(c, '<' | '>' | ',' | ';' | '.'));
                let (a, b) = w.split_once('@')?;
                (!a.is_empty() && !b.contains('@') && b.split('.').count() >= 2 && b.split('.').all(|p| !p.is_empty())).then(|| w.to_lowercase())
            }
            Check::Phone => {
                let d: String = t.chars().filter(char::is_ascii_digit).collect();
                let clean = t.chars().all(|c| c.is_ascii_digit() || " +-().".contains(c));
                (clean && (8..=15).contains(&d.len())).then(|| if t.starts_with('+') { format!("+{d}") } else { d })
            }
            Check::Date => {
                let today = crate::clock::now().date_naive();
                let low = t.to_lowercase();
                let d = match low.as_str() {
                    "today" | "היום" => Some(today),
                    "tomorrow" | "מחר" => today.succ_opt(),
                    _ => {
                        let n = low.replace(['.', '-', ' '], "/");
                        ["%d/%m/%Y", "%Y/%m/%d", "%d/%m/%y"].iter().find_map(|f| NaiveDate::parse_from_str(&n, f).ok().filter(|d| d.year() > 1900)).or_else(|| {
                            // "24/12": the next one
                            let d = NaiveDate::parse_from_str(&format!("{n}/{}", today.year()), "%d/%m/%Y").ok()?;
                            if d < today { d.with_year(today.year() + 1) } else { Some(d) }
                        })
                    }
                };
                d.map(|d| d.format("%d/%m/%Y").to_string())
            }
            Check::YesNo => {
                let low = t.to_lowercase();
                let first = low.split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '!')).next().unwrap_or("");
                match first {
                    "yes" | "y" | "yep" | "yeah" | "sure" | "ok" | "okay" | "כן" | "בטח" | "אוקיי" | "אוקי" | "סבבה" | "👍" => Some("yes".into()),
                    "no" | "n" | "nope" | "לא" | "👎" => Some("no".into()),
                    _ => None,
                }
            }
        }
    }
}

/// What the machine can know about the chat and the moment.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub now: i64,
    pub hour: u32,
    /// 0 = Sunday.
    pub weekday: u32,
    pub name: String,
    pub phone: String,
    pub hebrew: bool,
    pub saved: bool,
    pub away: bool,
    pub stage: String,
    pub lists: Vec<String>,
}

impl Env {
    pub fn at_now() -> Self {
        let n = crate::clock::now();
        Self { now: n.timestamp(), hour: n.hour(), weekday: n.weekday().num_days_from_sunday(), ..Default::default() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Go,
    /// It asked something and waits for their answer.
    Asked,
    /// It waits until this time.
    Until(i64),
}

/// One chat going through a flow.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: u64,
    pub flow: u64,
    pub chat: String,
    /// In a group: the person it talks with.
    pub who: String,
    /// The block it's at; None = finished.
    pub at: Option<u64>,
    pub state: State,
    pub vars: BTreeMap<String, String>,
    /// Wrong answers at this block, or Claude's answers so far.
    pub tries: u32,
    pub steps: u32,
    pub started: i64,
    /// When it last did something.
    pub moved: i64,
    /// Their last message, and its id.
    pub heard: String,
    pub heard_id: String,
    /// The poll whose votes it waits for.
    pub poll: String,
    /// What it sent (ids, and texts that wait for approval), to tell your own messages apart.
    pub sent: Vec<String>,
    /// Sends without approval. `by_me`: you started it by hand.
    pub trusted: bool,
    pub by_me: bool,
}

/// Something to do outside the machine.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Say(String),
    Choose(BoxMsg),
    File { path: String, caption: String },
    Claude(String),
    List { list: String, on: bool },
    Stage(String),
    Note(String),
    Remind { minutes: u32, text: String, unless_reply: bool },
    Notify(String),
    React(String),
    Read,
    Http { url: String, body: String, part: String },
    /// Keep an answer on the chat's card too.
    Save(String, String),
    Flow(u64),
    HandOver(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tick {
    Do(Act),
    /// Wait for their answer.
    Reply,
    Until(i64),
    Done,
}

/// What came back from an `Act`.
#[derive(Debug, Clone, PartialEq)]
pub enum Got {
    Nothing,
    Text(String),
    /// Claude says a person should take over.
    Person,
}

/// "a.b.0" in a JSON answer, as text.
pub fn json_part(raw: &str, part: &str) -> String {
    let part = part.trim();
    if part.is_empty() {
        return raw.trim().to_string();
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else { return String::new() };
    let path = format!("/{}", part.replace(['.', '/'], "/"));
    match v.pointer(&path) {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}

fn url_safe(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn json_safe(s: &str) -> String {
    let q = serde_json::Value::String(s.to_string()).to_string();
    q[1..q.len() - 1].to_string()
}

impl Run {
    pub fn new(f: &Flow, chat: &str, now: i64) -> Self {
        Self { id: crate::automation::next_id(), flow: f.id, chat: chat.into(), at: f.steps.first().map(|s| s.id), started: now, moved: now, trusted: f.trusted, ..Default::default() }
    }

    /// A text with its {fields} filled in. `safe`: how a value is written there (in a web
    /// address or JSON it must not be able to change what's around it).
    fn fill_as(&self, text: &str, env: &Env, safe: fn(&str) -> String) -> String {
        expand(text, &env.name, &env.phone, env.hebrew, &|k| {
            if k == "message" { Some(safe(&self.heard)) } else { self.vars.get(k).map(|v| safe(v)) }
        })
    }

    pub fn fill(&self, text: &str, env: &Env) -> String {
        self.fill_as(text, env, str::to_string)
    }

    fn go(&mut self, at: Option<u64>) {
        self.at = at;
        self.tries = 0;
        self.state = State::Go;
        self.poll.clear();
    }

    fn next(&mut self, f: &Flow) {
        let n = self.at.and_then(|id| follow(&f.steps, id, None)).flatten();
        self.go(n);
    }

    /// Into a branch of the block it's at; an empty one just goes on.
    fn enter(&mut self, f: &Flow, branch: &[Step]) {
        match branch.first() {
            Some(s) => self.go(Some(s.id)),
            None => self.next(f),
        }
    }

    fn test(&self, t: &Test, env: &Env) -> bool {
        match t {
            Test::Says { words } => says(&self.heard, words),
            Test::Answer { name, op, value } => {
                let have = self.vars.get(name.trim()).map(|v| v.trim().to_lowercase()).unwrap_or_default();
                let want = self.fill(value, env).trim().to_lowercase();
                let num = |s: &str| s.replace(',', "").parse::<f64>().ok();
                match op.as_str() {
                    "not" => have != want,
                    "has" => !want.is_empty() && have.contains(&want),
                    "more" => matches!((num(&have), num(&want)), (Some(a), Some(b)) if a > b),
                    "less" => matches!((num(&have), num(&want)), (Some(a), Some(b)) if a < b),
                    "empty" => have.is_empty(),
                    "filled" => !have.is_empty(),
                    _ => have == want,
                }
            }
            Test::Saved => env.saved,
            Test::Stage { stage } => !stage.is_empty() && env.stage == *stage,
            Test::InList { list } => env.lists.iter().any(|l| l.eq_ignore_ascii_case(list.trim())),
            Test::Away => env.away,
        }
    }

    /// Walk on until something has to happen outside, or it has to wait, or it's over.
    pub fn tick(&mut self, f: &Flow, env: &Env) -> Tick {
        loop {
            match self.state {
                State::Asked => return Tick::Reply,
                State::Until(t) if env.now < t => return Tick::Until(t),
                State::Until(_) => self.next(f),
                State::Go => {}
            }
            let Some(s) = self.at.and_then(|id| find(&f.steps, id)) else {
                self.at = None;
                return Tick::Done;
            };
            self.steps += 1;
            if self.steps > MAX_STEPS {
                self.at = None;
                return Tick::Done;
            }
            let fill = |t: &str| self.fill(t, env);
            let act = match &s.kind {
                Kind::Message { text } => Act::Say(fill(text)),
                Kind::Menu { title, body, footer, style, ways, .. } => {
                    Act::Choose(BoxMsg { title: fill(title), body: fill(body), footer: fill(footer), options: ways.iter().map(|w| w.text.clone()).collect(), style: *style, ..Default::default() })
                }
                Kind::File { path, caption } => Act::File { path: path.clone(), caption: fill(caption) },
                Kind::Ask { question, .. } => Act::Say(fill(question)),
                Kind::If { cases, other } => {
                    let b = cases.iter().find(|c| self.test(&c.test, env)).map_or(other, |c| &c.steps);
                    self.enter(f, b);
                    continue;
                }
                Kind::Hours { from, to, days, open, closed } => {
                    // after midnight a night shift still belongs to the day before
                    let night = from > to && env.hour < *to;
                    let day = if night { (env.weekday + 6) % 7 } else { env.weekday };
                    let is_open = crate::automation::in_hours(env.hour, *from, *to) && (days.is_empty() || days.contains(&day));
                    self.enter(f, if is_open { open } else { closed });
                    continue;
                }
                Kind::Wait { minutes, .. } => {
                    self.state = State::Until(env.now + i64::from(*minutes) * 60);
                    continue;
                }
                Kind::Claude { instructions, .. } => Act::Claude(fill(instructions)),
                Kind::List { list, remove } => Act::List { list: list.clone(), on: !remove },
                Kind::Stage { stage } => Act::Stage(stage.clone()),
                Kind::Note { text } => Act::Note(fill(text)),
                Kind::Set { name, value } => Act::Save(name.trim().to_string(), fill(value)),
                Kind::Remind { minutes, text, unless_reply } => Act::Remind { minutes: *minutes, text: fill(text), unless_reply: *unless_reply },
                Kind::Notify { text } => Act::Notify(fill(text)),
                Kind::React { emoji } => Act::React(emoji.clone()),
                Kind::Read => Act::Read,
                Kind::Http { url, body, part, .. } => Act::Http { url: self.fill_as(url, env, url_safe), body: self.fill_as(body, env, json_safe), part: part.clone() },
                Kind::Jump { to } => {
                    let to = find(&f.steps, *to).map(|s| s.id);
                    if to.is_some() { self.go(to) } else { self.next(f) }
                    continue;
                }
                Kind::RunFlow { flow } => Act::Flow(*flow),
                Kind::HandOver { text } => Act::HandOver(fill(text)),
                Kind::Stop => {
                    self.at = None;
                    return Tick::Done;
                }
            };
            return Tick::Do(act);
        }
    }

    /// The act of the block it's at happened. Go on, or wait for the answer.
    pub fn done(&mut self, f: &Flow, got: Got) {
        let Some(s) = self.at.and_then(|id| find(&f.steps, id)) else { return };
        match (&s.kind, got) {
            (Kind::Menu { ways, .. }, _) if ways.iter().any(|w| !w.text.trim().is_empty()) => self.state = State::Asked,
            (Kind::Ask { .. }, _) => self.state = State::Asked,
            (Kind::Claude { person, .. }, Got::Person) => self.enter(f, person),
            (Kind::Claude { turns, .. }, _) => {
                self.tries += 1;
                if self.tries >= (*turns).max(1) { self.next(f) } else { self.state = State::Asked }
            }
            (Kind::Set { name, .. }, Got::Text(t)) | (Kind::Http { save: name, .. }, Got::Text(t)) => {
                if !name.trim().is_empty() {
                    self.vars.insert(name.trim().to_string(), t);
                }
                self.next(f);
            }
            (Kind::HandOver { .. }, _) => self.go(None),
            _ => self.next(f),
        }
    }

    /// They answered while it waited. Gives what to do first: say "please choose one", or keep
    /// the answer on the chat's card.
    pub fn hear(&mut self, f: &Flow, text: &str, env: &Env) -> Option<Act> {
        self.heard = text.to_string();
        let s = self.at.and_then(|id| find(&f.steps, id))?;
        match &s.kind {
            Kind::Menu { ways, again, other, save, .. } => {
                let texts: Vec<String> = ways.iter().map(|w| w.text.trim().to_string()).collect();
                match pick(&texts, text) {
                    Some(i) => {
                        self.enter(f, &ways[i].steps);
                        let save = save.trim();
                        if save.is_empty() {
                            return None;
                        }
                        self.vars.insert(save.to_string(), texts[i].clone());
                        Some(Act::Save(save.to_string(), texts[i].clone()))
                    }
                    None if self.tries == 0 && !again.trim().is_empty() => {
                        self.tries += 1;
                        Some(Act::Say(self.fill(again, env)))
                    }
                    None => {
                        self.enter(f, other);
                        None
                    }
                }
            }
            Kind::Ask { save, check, again, .. } => match check.read(text) {
                Some(v) => {
                    let save = save.trim().to_string();
                    self.vars.insert(save.clone(), v.clone());
                    self.next(f);
                    (!save.is_empty()).then_some(Act::Save(save, v))
                }
                None if self.tries < 2 => {
                    self.tries += 1;
                    let t = if again.trim().is_empty() { check.hint(env.hebrew).to_string() } else { self.fill(again, env) };
                    Some(Act::Say(t))
                }
                // three times is enough: go on without it
                None => {
                    self.next(f);
                    None
                }
            },
            // Claude goes on talking
            _ => {
                self.state = State::Go;
                None
            }
        }
    }

    /// A message ends it: it only waited to follow up in case they didn't answer.
    pub fn ends_on_reply(&self, f: &Flow) -> bool {
        matches!(self.state, State::Until(_)) && matches!(self.at.and_then(|id| find(&f.steps, id)).map(|s| &s.kind), Some(Kind::Wait { stop_if_reply: true, .. }))
    }
}

impl Check {
    pub fn hint(self, hebrew: bool) -> &'static str {
        match (self, hebrew) {
            (Check::Number, false) => "Please answer with a number.",
            (Check::Email, false) => "That doesn't look like an email address. Please write it again.",
            (Check::Phone, false) => "That doesn't look like a phone number. Please write it again.",
            (Check::Date, false) => "Please write a date, like 24/12/2026.",
            (Check::YesNo, false) => "Please answer yes or no.",
            (Check::Text, false) => "Please write your answer.",
            (Check::Number, true) => "נא לענות במספר.",
            (Check::Email, true) => "זה לא נראה כמו כתובת מייל. אפשר לכתוב שוב?",
            (Check::Phone, true) => "זה לא נראה כמו מספר טלפון. אפשר לכתוב שוב?",
            (Check::Date, true) => "נא לכתוב תאריך, למשל 24/12/2026.",
            (Check::YesNo, true) => "נא לענות כן או לא.",
            (Check::Text, true) => "נא לכתוב תשובה.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(json: serde_json::Value) -> Flow {
        let mut f: Flow = serde_json::from_value(json).unwrap();
        f.fix_ids();
        f
    }

    /// Run until it waits or ends; gives what it said and did.
    fn play(f: &Flow, r: &mut Run, env: &Env) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            match r.tick(f, env) {
                Tick::Do(a) => {
                    let got = match &a {
                        Act::Say(t) => { out.push(t.clone()); Got::Nothing }
                        Act::Choose(b) => { out.push(format!("[{}]", b.picks().join("|"))); Got::Nothing }
                        Act::Save(_, v) => Got::Text(v.clone()),
                        Act::Claude(_) => { out.push("(claude)".into()); Got::Text("hi".into()) }
                        Act::Http { url, body, .. } => { out.push(format!("{url} {body}")); Got::Text(json_part(r#"{"order":{"status":"on its way"}}"#, "order.status")) }
                        x => { out.push(format!("{x:?}")); Got::Nothing }
                    };
                    r.done(f, got);
                }
                _ => return out,
            }
        }
    }

    fn menu() -> Flow {
        flow(serde_json::json!({"id": 7, "steps": [
            {"do": "menu", "title": "Hi {name}!", "again": "Please choose one.", "save": "topic", "ways": [
                {"text": "Prices", "steps": [{"do": "message", "text": "They start at 100."}]},
                {"text": "Book", "steps": [
                    {"do": "ask", "question": "Which day?", "save": "day", "check": "date"},
                    {"do": "message", "text": "See you on {day}, {name}."}]}],
             "other": [{"do": "hand_over", "text": "{message}"}]},
            {"do": "message", "text": "Bye. You asked about {topic}"}
        ]}))
    }

    #[test]
    fn a_menu_leads_down_its_branches_and_back() {
        let f = menu();
        let env = Env { name: "Maya Cohen".into(), ..Env::at_now() };
        let mut r = Run::new(&f, "x", 0);
        assert_eq!(play(&f, &mut r, &env), ["[Prices|Book]"]);
        assert_eq!(r.state, State::Asked);
        // by its number
        assert_eq!(r.hear(&f, "1", &env), Some(Act::Save("topic".into(), "Prices".into())));
        assert_eq!(play(&f, &mut r, &env), ["They start at 100.", "Bye. You asked about Prices"]);
        assert_eq!(r.at, None);

        // a wrong date is asked again; then the branch goes on and joins the rest
        let mut r = Run::new(&f, "x", 0);
        play(&f, &mut r, &env);
        r.hear(&f, "book", &env);
        assert_eq!(play(&f, &mut r, &env), ["Which day?"]);
        assert!(matches!(r.hear(&f, "whenever", &env), Some(Act::Say(_))));
        assert_eq!(r.state, State::Asked);
        r.hear(&f, "24.12.2030", &env);
        assert_eq!(play(&f, &mut r, &env), ["See you on 24/12/2030, Maya.", "Bye. You asked about Book"]);
    }

    #[test]
    fn an_answer_it_cannot_place_goes_to_a_person() {
        let f = menu();
        let env = Env::at_now();
        let mut r = Run::new(&f, "x", 0);
        play(&f, &mut r, &env);
        assert_eq!(r.hear(&f, "my order is broken", &env), Some(Act::Say("Please choose one.".into())));
        assert_eq!(r.hear(&f, "it's broken!", &env), None);
        assert_eq!(play(&f, &mut r, &env), ["HandOver(\"it's broken!\")"]);
        assert_eq!(r.at, None, "handing over ends the flow");
    }

    #[test]
    fn waits_hours_and_conditions() {
        let f = flow(serde_json::json!({"steps": [
            {"do": "hours", "from": 9, "to": 18, "days": [0, 1, 2, 3, 4], "open": [{"do": "message", "text": "open"}], "closed": [{"do": "message", "text": "closed"}]},
            {"do": "wait", "minutes": 60, "stop_if_reply": true},
            {"do": "if", "cases": [{"test": {"if": "says", "words": ["hi"]}, "steps": [{"do": "message", "text": "hello"}]}], "other": [{"do": "message", "text": "what?"}]}
        ]}));
        let mut env = Env { now: 1000, hour: 10, weekday: 1, ..Default::default() };
        let mut r = Run::new(&f, "x", 0);
        r.heard = "this one".into();
        assert_eq!(play(&f, &mut r, &env), ["open"]);
        assert_eq!(r.state, State::Until(4600));
        assert!(r.ends_on_reply(&f));
        env.now = 4600;
        assert_eq!(play(&f, &mut r, &env), ["what?"], "\"hi\" is not in \"this\"");
        // Friday, and the night after an evening shift
        env.weekday = 5;
        assert_eq!(play(&f, &mut Run::new(&f, "x", 0), &env), ["closed"]);
        let night = flow(serde_json::json!({"steps": [{"do": "hours", "from": 18, "to": 2, "days": [4], "open": [{"do": "message", "text": "open"}]}]}));
        assert_eq!(play(&night, &mut Run::new(&night, "x", 0), &Env { hour: 1, weekday: 5, ..Default::default() }), ["open"]);
        assert!(play(&night, &mut Run::new(&night, "x", 0), &Env { hour: 1, weekday: 4, ..Default::default() }).is_empty());
    }

    #[test]
    fn circles_end_and_answers_cannot_change_an_address() {
        let f = flow(serde_json::json!({"steps": [{"id": 1, "do": "message", "text": "again"}, {"id": 2, "do": "jump", "to": 1}]}));
        let mut r = Run::new(&f, "x", 0);
        assert_eq!(play(&f, &mut r, &Env::default()).len(), MAX_STEPS as usize / 2);
        assert_eq!(r.at, None);

        let f = flow(serde_json::json!({"steps": [
            {"do": "http", "url": "https://a.b/o?id={id}", "body": "{\"id\":\"{id}\"}", "save": "state", "part": "order.status"},
            {"do": "message", "text": "It is {state}"}]}));
        let mut r = Run::new(&f, "x", 0);
        r.vars.insert("id".into(), "7&x=\"1".into());
        assert_eq!(play(&f, &mut r, &Env::default()), ["https://a.b/o?id=7%26x%3D%221 {\"id\":\"7&x=\\\"1\"}", "It is on its way"]);
    }

    #[test]
    fn claude_talks_for_a_few_turns() {
        let f = flow(serde_json::json!({"steps": [
            {"do": "claude", "instructions": "help", "turns": 2, "person": [{"do": "message", "text": "One moment"}]},
            {"do": "message", "text": "end"}]}));
        let env = Env::default();
        let mut r = Run::new(&f, "x", 0);
        assert_eq!(play(&f, &mut r, &env), ["(claude)"]);
        assert_eq!(r.hear(&f, "and?", &env), None);
        assert_eq!(play(&f, &mut r, &env), ["(claude)", "end"]);
        let mut r = Run::new(&f, "x", 0);
        assert!(matches!(r.tick(&f, &env), Tick::Do(Act::Claude(_))));
        r.done(&f, Got::Person);
        assert_eq!(play(&f, &mut r, &env), ["One moment", "end"]);
    }

    #[test]
    fn answers_are_checked() {
        let ok = |c: Check, s: &str| c.read(s);
        assert_eq!(ok(Check::Email, "it's Maya@Example.com."), Some("maya@example.com".into()));
        assert_eq!(ok(Check::Email, "maya@example"), None);
        assert_eq!(ok(Check::Phone, "050-123-4567"), Some("0501234567".into()));
        assert_eq!(ok(Check::Phone, "call me"), None);
        assert_eq!(ok(Check::Number, "1,200 ₪"), Some("1200".into()));
        assert_eq!(ok(Check::Number, "ten"), None);
        assert_eq!(ok(Check::Date, "2027-01-05"), Some("05/01/2027".into()));
        assert_eq!(ok(Check::Date, "31/02/2027"), None);
        assert_eq!(ok(Check::YesNo, "Yes, please"), Some("yes".into()));
        assert_eq!(ok(Check::YesNo, "לא"), Some("no".into()));
    }

    #[test]
    fn blocks_keep_their_own_ids_and_places() {
        let mut f = menu();
        let mut ids = Vec::new();
        walk(&f.steps, &mut |s| ids.push(s.id));
        assert_eq!(ids.len(), f.count());
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        let deep = ids[2];
        let (list, i) = place(&mut f.steps, deep).unwrap();
        let copy = list[i].clone();
        list.insert(i + 1, copy);
        f.fix_ids();
        assert_eq!(f.count(), ids.len() + 1);
        assert!(f.problems().is_empty(), "{:?}", f.problems());
        assert_eq!(f.answers(), ["topic", "day"]);
        // it survives being saved
        let back: Flow = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
    }
}
